//! Settle stage 1: instance sync (wave 4, part 3).
//!
//! 1. Override detection: an instance node whose overridable field an edit changed, and
//!    that now differs from the node it mirrors, records that `OverrideField`.
//! 2. Instances whose main component is gone (deleted, cut, no longer a main) are detached.
//! 3. Every outer instance of a main component the edit touched (a node inside it changed,
//!    was added, removed or moved), on every page, and every instance the edit touched, is
//!    rebuilt from its main: children added, removed and reordered to match (matched by
//!    `origin`, fresh ids for new nodes), then every field the node has not overridden is
//!    copied from its source and the descendants follow the instance's size by their
//!    constraints. Mains holding instances of other mains are handled after those (an
//!    instance inside a main is rebuilt before that main's own instances copy it).
//!
//! Only fields are copied: style refs, bindings, modes, auto layout and layout items come
//! along, and the later stages (styles, variables, layout) resolve them in the instance.

use std::collections::{BTreeMap, BTreeSet};

use rf_model::{enclosing_mains, is_instance, outer_instance, source_of, ComponentLink, Document, Node, NodeId, NodeProps, OverrideField};

use crate::{arrange, structure, subtree, Op, TextMeasure};

use OverrideField as F;

/// Every override field.
pub(crate) const ALL: [OverrideField; 11] =
    [F::Text, F::Fills, F::Strokes, F::Effects, F::Opacity, F::Blend, F::Visible, F::CornerRadius, F::Layout, F::Bindings, F::Size];

pub(super) fn sync(doc: &mut Document, _measure: Option<&TextMeasure>, ops: &[Op]) -> Vec<Op> {
    let mut out = detect(doc, ops);
    let (mut dirty, mut extra) = (BTreeSet::new(), BTreeSet::new());
    let mark = |doc: &Document, id: NodeId, dirty: &mut BTreeSet<NodeId>, extra: &mut BTreeSet<NodeId>| {
        dirty.extend(enclosing_mains(doc, id));
        extra.extend(outer_instance(doc, id));
    };
    let mut lost_main = false;
    for op in ops {
        match op {
            Op::Insert { nodes, .. } => {
                mark(doc, nodes[0].id, &mut dirty, &mut extra);
                extra.extend(nodes.iter().filter(|n| is_instance(n) && n.origin.is_none()).map(|n| n.id));
            }
            Op::Remove { nodes, .. } => {
                lost_main |= nodes.iter().any(|n| n.link == Some(ComponentLink::Main));
                if let Some(p) = nodes[0].parent.filter(|p| doc.get(*p).is_some()) {
                    mark(doc, p, &mut dirty, &mut extra);
                }
            }
            Op::SetNode { old, new } => {
                lost_main |= old.link == Some(ComponentLink::Main) && new.link != Some(ComponentLink::Main);
                mark(doc, new.id, &mut dirty, &mut extra);
            }
            _ => {
                if let Some(id) = op.node().filter(|id| doc.get(*id).is_some()) {
                    mark(doc, id, &mut dirty, &mut extra);
                }
            }
        }
    }
    if dirty.is_empty() && extra.is_empty() && !lost_main {
        return out;
    }
    let (instances, order) = scan(doc);
    for (inst, main) in &instances {
        if !doc.get(*main).is_some_and(|m| m.link == Some(ComponentLink::Main)) {
            out.extend(detach(doc, *inst));
        }
    }
    // Rebuilding an instance changes every main it sits in.
    loop {
        let before = dirty.len();
        for (inst, main) in &instances {
            if dirty.contains(main) || extra.contains(inst) {
                dirty.extend(enclosing_mains(doc, *inst));
            }
        }
        if dirty.len() == before {
            break;
        }
    }
    for m in order {
        for (inst, _) in instances.iter().filter(|(i, main)| *main == m && (dirty.contains(&m) || extra.contains(i))) {
            out.extend(rebuild(doc, *inst));
        }
    }
    out
}

/// The outer instances in document order with their mains, and the mains ordered so that a
/// main comes after every main whose instances it holds.
fn scan(doc: &Document) -> (Vec<(NodeId, NodeId)>, Vec<NodeId>) {
    let (mut instances, mut mains) = (Vec::new(), Vec::new());
    let mut stack = vec![doc.root()];
    while let Some(id) = stack.pop() {
        let Some(n) = doc.get(id) else { continue };
        match n.link {
            Some(ComponentLink::Main) => mains.push(id),
            Some(ComponentLink::Instance { main }) if n.origin.is_none() => instances.push((id, main)),
            _ => {}
        }
        stack.extend(n.children.iter().rev());
    }
    // main -> the mains it holds instances of.
    let mut deps: BTreeMap<NodeId, Vec<NodeId>> = BTreeMap::new();
    for (inst, main) in &instances {
        for e in enclosing_mains(doc, *inst) {
            deps.entry(e).or_default().push(*main);
        }
    }
    fn visit(m: NodeId, deps: &BTreeMap<NodeId, Vec<NodeId>>, seen: &mut BTreeSet<NodeId>, order: &mut Vec<NodeId>) {
        if !seen.insert(m) {
            return;
        }
        for d in deps.get(&m).into_iter().flatten() {
            visit(*d, deps, seen, order);
        }
        order.push(m);
    }
    let (mut seen, mut order) = (BTreeSet::new(), Vec::new());
    for m in mains {
        visit(m, &deps, &mut seen, &mut order);
    }
    (instances, order)
}

/// The override fields `op` changed on its node (all of them for an op kind this stage
/// does not know).
fn changed(op: &Op) -> Option<(NodeId, Vec<OverrideField>)> {
    let (id, fields) = match op {
        Op::SetPaint { node, old, new } => (*node, [(F::Fills, old.0 != new.0), (F::Strokes, old.1 != new.1)].into_iter().filter(|f| f.1).map(|f| f.0).collect()),
        Op::SetLayer { node, old, new } => (*node, [(F::Opacity, old.0 != new.0), (F::Blend, old.1 != new.1)].into_iter().filter(|f| f.1).map(|f| f.0).collect()),
        Op::SetText { node, .. } => (*node, vec![F::Text]),
        Op::SetProps { node, old, new } => {
            let text = matches!(old, NodeProps::Text(_)) || matches!(new, NodeProps::Text(_));
            (*node, vec![if text { F::Text } else { F::CornerRadius }])
        }
        Op::SetFlags { node, old, new } => (*node, if old.0 != new.0 { vec![F::Visible] } else { Vec::new() }),
        Op::SetEffects { node, .. } => (*node, vec![F::Effects]),
        Op::SetGeometry { node, old, new } => (*node, if old.1 != new.1 { vec![F::Size] } else { Vec::new() }),
        Op::SetNode { old, new } => (new.id, ALL.into_iter().filter(|f| !same(old, new, *f)).collect()),
        Op::SetName { .. } | Op::SetExport { .. } | Op::SetGrid { .. } | Op::SetStructure { .. } => return None,
        Op::Insert { .. } | Op::Remove { .. } | Op::SetGuides { .. } | Op::SetDocData { .. } => return None,
        other => (other.node()?, ALL.to_vec()),
    };
    Some((id, fields))
}

/// Detection: overrides gained by the instance nodes the edit changed.
fn detect(doc: &mut Document, ops: &[Op]) -> Vec<Op> {
    let mut found: BTreeMap<NodeId, BTreeSet<OverrideField>> = BTreeMap::new();
    for (id, fields) in ops.iter().filter_map(changed) {
        let Some(n) = doc.get(id) else { continue };
        let Some(src) = source_of(doc, id).and_then(|s| doc.get(s)) else { continue };
        let root = is_instance(n) && n.origin.is_none();
        let new = fields.into_iter().filter(|f| (*f != F::Size || root) && !n.overrides.contains(f) && !same(n, src, *f));
        found.entry(id).or_default().extend(new);
    }
    let mut out = Vec::new();
    for (id, fields) in found.into_iter().filter(|(_, f)| !f.is_empty()) {
        let Some(old) = doc.get(id).cloned() else { continue };
        let mut new = old.clone();
        new.overrides.extend(fields);
        new.overrides.sort();
        new.overrides.dedup();
        out.push(set(doc, old, new));
    }
    out
}

/// Writes `new` (all fields but parent and children) and returns the op.
fn set(doc: &mut Document, old: Node, new: Node) -> Op {
    crate::set_node(doc, &new);
    Op::SetNode { old: Box::new(old), new: Box::new(new) }
}

/// A rounded rectangle or a frame: corner radii are an override, not structure.
fn corners(n: &Node) -> bool {
    structure::has_corners(n)
}

fn is_text(n: &Node) -> bool {
    matches!(n.props, NodeProps::Text(_))
}

/// True when `a` and `b` agree on override field `f`.
pub(crate) fn same(a: &Node, b: &Node, f: OverrideField) -> bool {
    match f {
        F::Text => a.style_refs.text == b.style_refs.text && (!(is_text(a) || is_text(b)) || a.props == b.props),
        F::Fills => a.fills == b.fills && a.style_refs.fill == b.style_refs.fill,
        F::Strokes => a.strokes == b.strokes && a.style_refs.stroke == b.style_refs.stroke,
        F::Effects => a.effects == b.effects && a.style_refs.effect == b.style_refs.effect,
        F::Opacity => a.opacity == b.opacity,
        F::Blend => a.blend_mode == b.blend_mode,
        F::Visible => a.visible == b.visible,
        F::CornerRadius => !(corners(a) || corners(b)) || a.props == b.props,
        F::Layout => a.layout == b.layout && a.item == b.item,
        F::Bindings => a.bindings == b.bindings && a.var_modes == b.var_modes,
        F::Size => a.size == b.size,
    }
}

/// `cur` with every field it mirrors taken from `src`, except the overridden ones. An outer
/// instance root keeps its own place, name, visibility and constraints; descendants take
/// geometry and structure from their source too (adjusted afterwards, see `rebuild`).
fn merged(cur: &Node, src: &Node, root: bool) -> Node {
    let mut n = cur.clone();
    let keep = |f| cur.overrides.contains(&f);
    if !keep(F::Text) {
        n.style_refs.text = src.style_refs.text;
        if is_text(cur) && is_text(src) {
            n.props = src.props.clone();
        }
    }
    if !keep(F::Fills) {
        (n.fills, n.style_refs.fill) = (src.fills.clone(), src.style_refs.fill);
    }
    if !keep(F::Strokes) {
        (n.strokes, n.style_refs.stroke) = (src.strokes.clone(), src.style_refs.stroke);
    }
    if !keep(F::Effects) {
        (n.effects, n.style_refs.effect) = (src.effects.clone(), src.style_refs.effect);
    }
    if !keep(F::Opacity) {
        n.opacity = src.opacity;
    }
    if !keep(F::Blend) {
        n.blend_mode = src.blend_mode;
    }
    if !keep(F::CornerRadius) && corners(cur) && corners(src) {
        n.props = src.props.clone();
    }
    if !keep(F::Layout) {
        (n.layout, n.item) = (src.layout.clone(), src.item);
    }
    if !keep(F::Bindings) {
        (n.bindings, n.var_modes) = (src.bindings.clone(), src.var_modes.clone());
    }
    (n.clips_content, n.layout_grid) = (src.clips_content, src.layout_grid);
    if root {
        if !keep(F::Size) {
            n.size = src.size;
        }
        return n;
    }
    if !keep(F::Visible) {
        n.visible = src.visible;
    }
    if !(is_text(src) || corners(src)) {
        n.props = src.props.clone();
    }
    n.name.clone_from(&src.name);
    (n.transform, n.size, n.constraints, n.is_mask) = (src.transform, src.size, src.constraints, src.is_mask);
    n.link = src.link.filter(|l| matches!(l, ComponentLink::Instance { .. }));
    n
}

/// Brings outer instance `inst` up to date with its main component; the ops are applied.
fn rebuild(doc: &mut Document, inst: NodeId) -> Vec<Op> {
    let Some(main) = doc.get(inst).and_then(|n| n.link).and_then(ComponentLink::main) else { return Vec::new() };
    let Some(main_size) = doc.get(main).map(|m| m.size) else { return Vec::new() };
    let mut ops = Vec::new();
    reconcile(doc, inst, main, &mut ops);
    // Fields: everything from the sources (geometry as in the main) ...
    let before = subtree(doc, inst);
    for n in &before {
        let src = if n.id == inst { Some(main) } else { n.origin };
        if let Some(s) = src.and_then(|s| doc.get(s)) {
            let new = merged(n, s, n.id == inst);
            crate::set_node(doc, &new);
        }
    }
    // ... then the descendants follow the instance's own size by their constraints.
    if doc.get(inst).is_some_and(|n| n.size != main_size) {
        structure::follow_resize(doc, inst, main_size);
    }
    for n in before.iter().filter(|n| n.id != inst && is_text(n) && n.overrides.contains(&F::Text)) {
        if let Some(cur) = doc.get_mut(n.id) {
            // An overridden text keeps the box of its own content.
            cur.size = n.size;
        }
    }
    for old in before {
        if let Some(new) = doc.get(old.id).filter(|n| **n != old).cloned() {
            ops.push(Op::SetNode { old: Box::new(old), new: Box::new(new) });
        }
    }
    ops
}

/// Makes the children of instance node `p` match those of its source `s` (by origin and
/// kind, in order), recursively. Adds, removes and moves only; fields are left alone.
fn reconcile(doc: &mut Document, p: NodeId, s: NodeId, ops: &mut Vec<Op>) {
    let want: Vec<NodeId> = doc.children(s).to_vec();
    let kind = |doc: &Document, id: NodeId| doc.get(id).map(|n| n.kind);
    let mut seen = BTreeSet::new();
    for c in doc.children(p).to_vec() {
        let o = doc.get(c).and_then(|n| n.origin);
        let keep = o.is_some_and(|o| want.contains(&o) && kind(doc, o) == kind(doc, c) && seen.insert(o));
        if !keep {
            remove(doc, c, ops);
        }
    }
    for (i, sc) in want.iter().enumerate() {
        let at = doc.children(p).iter().position(|c| doc.get(*c).and_then(|n| n.origin) == Some(*sc));
        match at {
            Some(j) if j == i => {}
            Some(j) => {
                let c = doc.children(p)[j];
                let Ok(nodes) = doc.remove(c) else { continue };
                ops.push(Op::Remove { nodes: nodes.clone(), index: j });
                if doc.restore(nodes.clone(), i).is_ok() {
                    ops.push(Op::Insert { nodes, index: i });
                }
            }
            None => copy_source(doc, *sc, p, i, ops),
        }
    }
    let pairs: Vec<(NodeId, NodeId)> = doc.children(p).iter().copied().zip(want).collect();
    for (c, sc) in pairs {
        reconcile(doc, c, sc, ops);
    }
}

fn remove(doc: &mut Document, id: NodeId, ops: &mut Vec<Op>) {
    let Some(p) = doc.get(id).and_then(|n| n.parent) else { return };
    let Some(index) = doc.children(p).iter().position(|c| *c == id) else { return };
    if let Ok(nodes) = doc.remove(id) {
        ops.push(Op::Remove { nodes, index });
    }
}

/// Inserts a copy of `src`'s subtree as child `index` of `parent`: fresh ids, each node's
/// origin its source, no overrides; a main component inside becomes a plain frame.
fn copy_source(doc: &mut Document, src: NodeId, parent: NodeId, index: usize, ops: &mut Vec<Op>) {
    let nodes = subtree(doc, src);
    let mut map = arrange::IdMap::new();
    let Some(top) = arrange::clone_tree(doc, &nodes, parent, index, nodes[0].transform, &mut map) else { return };
    for (from, copy) in &map {
        if let Some(n) = doc.get_mut(*copy) {
            n.origin = Some(*from);
            n.overrides.clear();
            n.link = n.link.filter(|l| matches!(l, ComponentLink::Instance { .. }));
        }
    }
    ops.push(Op::Insert { nodes: subtree(doc, top), index });
}

/// Turns outer instance `inst` into a plain frame; the ops are applied. Its nodes stop
/// mirroring the main, except inside nested instances, which become outer instances of
/// their own mains (their nodes then mirror those mains directly, overrides recomputed).
pub(crate) fn detach(doc: &mut Document, inst: NodeId) -> Vec<Op> {
    let before = subtree(doc, inst);
    for n in &before {
        let Some(cur) = doc.get(n.id) else { continue };
        let mut new = cur.clone();
        if n.id == inst {
            new.link = None;
        } else {
            new.origin = n.origin.and_then(|o| doc.get(o)).and_then(|o| o.origin);
        }
        crate::set_node(doc, &new);
    }
    for n in &before {
        let Some(cur) = doc.get(n.id) else { continue };
        let mut new = cur.clone();
        new.overrides = match source_of(doc, n.id).and_then(|s| doc.get(s)) {
            Some(src) if rf_model::in_instance(doc, n.id) => {
                let root = is_instance(cur) && cur.origin.is_none();
                ALL.into_iter().filter(|f| (*f != F::Size || root) && !same(cur, src, *f)).collect()
            }
            _ => Vec::new(),
        };
        crate::set_node(doc, &new);
    }
    let mut ops = Vec::new();
    for old in before {
        if let Some(new) = doc.get(old.id).filter(|n| **n != old).cloned() {
            ops.push(set(doc, old, new));
        }
    }
    ops
}
