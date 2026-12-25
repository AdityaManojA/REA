//! Wave-4 references across copy and paste: the styles and variable collections a clipboard
//! carries, and how pasted nodes' references are resolved against the target document.

use std::collections::BTreeMap;

use rf_model::{
    CollectionId, ComponentLink, ProtoAction, DocData, Document, ModeId, Node, NodeId, StyleId, VariableCollection, VariableId, MAX_COLLECTIONS,
    MAX_STYLES, MAX_VARIABLES,
};

use crate::arrange::IdMap;
use crate::Op;

/// Every node of `doc`'s tree.
pub(crate) fn all_nodes(doc: &Document) -> impl Iterator<Item = &Node> {
    let mut stack = vec![doc.root()];
    std::iter::from_fn(move || {
        let n = doc.get(stack.pop()?)?;
        stack.extend(n.children.iter().rev());
        Some(n)
    })
}

/// The collections `n` refers to (through bindings, modes and prototype actions) in `data`.
fn collections_of(data: &DocData, n: &Node) -> Vec<CollectionId> {
    let bound = n.bindings.values().filter_map(|v| data.variable(*v).map(|(c, _)| c.id));
    let mut out: Vec<CollectionId> = bound.chain(n.var_modes.keys().copied()).collect();
    for i in &n.proto.interactions {
        crate::walk_actions(&i.actions, &mut |a| match a {
            ProtoAction::SetVariable { variable, .. } => out.extend(data.variable(*variable).map(|(c, _)| c.id)),
            ProtoAction::SetVariableMode { collection, .. } => out.push(*collection),
            _ => {}
        });
    }
    out
}

/// Points the variables and modes `actions` set at their pasted counterparts; an action
/// whose variable or mode did not come along is dropped.
fn remap_actions(actions: &mut Vec<ProtoAction>, remap: &Remap) {
    actions.retain_mut(|a| match a {
        ProtoAction::SetVariable { variable, .. } => remap.variables.get(variable).map(|v| *variable = *v).is_some(),
        ProtoAction::SetVariableMode { collection, mode } => match (remap.collections.get(collection), remap.modes.get(mode)) {
            (Some(c), Some(m)) => {
                (*collection, *mode) = (*c, *m);
                true
            }
            _ => false,
        },
        ProtoAction::Conditional { branches } => {
            for b in branches {
                remap_actions(&mut b.actions, remap);
            }
            true
        }
        _ => true,
    });
}

/// The styles and whole variable collections of `src` that the nodes of `clip` use: what a
/// clipboard carries so a paste into another document keeps them.
pub(crate) fn used_data(src: &Document, clip: &Document) -> DocData {
    let mut out = DocData::default();
    for n in all_nodes(clip) {
        for (id, _) in n.style_refs.iter() {
            if let Some(s) = src.data().style(id) {
                out.styles.insert(id, s.clone());
            }
        }
        for c in collections_of(src.data(), n) {
            if let Some(col) = src.data().collection(c).filter(|_| out.collection(c).is_none()) {
                out.variables.push(col.clone());
            }
        }
    }
    out
}

/// Where a clipboard's style and variable ids land in the target document; a missing entry
/// drops the reference.
#[derive(Default)]
pub(crate) struct Remap {
    pub(crate) styles: BTreeMap<StyleId, StyleId>,
    pub(crate) collections: BTreeMap<CollectionId, CollectionId>,
    modes: BTreeMap<ModeId, ModeId>,
    variables: BTreeMap<VariableId, VariableId>,
}

/// After pasting `clip`'s nodes (`map`: clipboard id -> pasted id, links between them
/// already retargeted), makes their references valid in `dst`:
/// - a style or collection the target already has (same id and name, same style kind) is
///   used as it is; otherwise it is added from the clipboard with fresh ids, or the
///   reference is dropped when the clipboard lacks it or the target is full;
/// - bindings to a variable (of the same kind) and modes the target collection lacks are
///   dropped;
/// - an instance whose main component is not a main component in `dst`, or is one of its
///   ancestors, becomes a plain frame; an origin is kept only when it exists in `dst` and
///   the node is inside an instance; overrides only on nodes that keep a link or origin.
///
/// Returns the op recording added styles or collections, already applied.
pub(crate) fn resolve_paste(dst: &mut Document, clip: &Document, map: &IdMap) -> Option<Op> {
    let pasted: Vec<NodeId> = map.values().copied().filter(|id| dst.get(*id).is_some_and(|n| n.has_refs() || !n.proto.interactions.is_empty())).collect();
    if pasted.is_empty() {
        return None;
    }
    let mut data = dst.data().clone();
    let mut remap = Remap::default();
    for id in &pasted {
        let Some(n) = dst.get(*id) else { continue };
        let (styles, cols): (Vec<StyleId>, Vec<CollectionId>) = (n.style_refs.iter().map(|(s, _)| s).collect(), collections_of(clip.data(), n));
        let var_cols: Vec<CollectionId> = n.var_modes.keys().copied().collect();
        for s in styles {
            map_style(dst, clip, &mut data, &mut remap, s);
        }
        for c in cols.into_iter().chain(var_cols) {
            map_collection(dst, clip, &mut data, &mut remap, c);
        }
    }
    for id in &pasted {
        let Some(n) = dst.get_mut(*id) else { continue };
        n.style_refs.retain_map(|s| remap.styles.get(&s).copied());
        n.bindings = n.bindings.iter().filter_map(|(f, v)| Some((*f, *remap.variables.get(v)?))).collect();
        n.var_modes = n.var_modes.iter().filter_map(|(c, m)| Some((*remap.collections.get(c)?, *remap.modes.get(m)?))).collect();
        for i in &mut n.proto.interactions {
            remap_actions(&mut i.actions, &remap);
        }
    }
    // Instance roots first (pasted ids grow in document order), then their descendants.
    for id in &pasted {
        let Some(n) = dst.get(*id) else { continue };
        if let Some(ComponentLink::Instance { main }) = n.link {
            let is_main = dst.get(main).is_some_and(|m| m.link == Some(ComponentLink::Main));
            if !is_main || ancestors(dst, *id).any(|a| a == main) {
                if let Some(n) = dst.get_mut(*id) {
                    n.link = None;
                }
            }
        }
    }
    for id in &pasted {
        let in_instance = std::iter::once(*id).chain(ancestors(dst, *id)).any(|a| matches!(dst.get(a).and_then(|n| n.link), Some(ComponentLink::Instance { .. })));
        let keep_origin = dst.get(*id).and_then(|n| n.origin).is_some_and(|o| in_instance && dst.get(o).is_some());
        let Some(n) = dst.get_mut(*id) else { continue };
        if !keep_origin {
            n.origin = None;
        }
        if n.origin.is_none() && !matches!(n.link, Some(ComponentLink::Instance { .. })) {
            n.overrides.clear();
        }
    }
    if data == *dst.data() {
        return None;
    }
    let old = std::mem::replace(dst.data_mut(), data.clone());
    Some(Op::SetDocData { old: Box::new(old), new: Box::new(data) })
}

/// The ancestors of `id`, nearest first.
fn ancestors(doc: &Document, id: NodeId) -> impl Iterator<Item = NodeId> + '_ {
    std::iter::successors(doc.get(id).and_then(|n| n.parent), move |p| doc.get(*p).and_then(|n| n.parent))
}

fn map_style(dst: &mut Document, clip: &Document, data: &mut DocData, remap: &mut Remap, s: StyleId) {
    if remap.styles.contains_key(&s) {
        return;
    }
    let Some(theirs) = clip.data().style(s) else { return };
    let same = data.style(s).is_some_and(|ours| ours.name == theirs.name && ours.value.kind() == theirs.value.kind());
    if same {
        remap.styles.insert(s, s);
    } else if data.styles.len() < MAX_STYLES {
        let id = StyleId(dst.alloc_id());
        data.styles.insert(id, rf_model::Style { id, bindings: Default::default(), ..theirs.clone() });
        remap.styles.insert(s, id);
    }
}

pub(crate) fn map_collection(dst: &mut Document, clip: &Document, data: &mut DocData, remap: &mut Remap, c: CollectionId) {
    if remap.collections.contains_key(&c) {
        return;
    }
    let Some(theirs) = clip.data().collection(c) else { return };
    if let Some(ours) = data.collection(c).filter(|ours| ours.name == theirs.name) {
        remap.collections.insert(c, c);
        for m in theirs.modes.iter().filter(|m| ours.has_mode(m.id)) {
            remap.modes.insert(m.id, m.id);
        }
        for v in &theirs.variables {
            if ours.variable(v.id).is_some_and(|o| o.kind == v.kind) {
                remap.variables.insert(v.id, v.id);
            }
        }
        return;
    }
    let total: usize = data.variables.iter().map(|c| c.variables.len()).sum();
    if data.variables.len() >= MAX_COLLECTIONS || total + theirs.variables.len() > MAX_VARIABLES {
        return;
    }
    let id = CollectionId(dst.alloc_id());
    remap.collections.insert(c, id);
    let mut col = VariableCollection { id, ..theirs.clone() };
    for m in &mut col.modes {
        let new = ModeId(dst.alloc_id());
        remap.modes.insert(m.id, new);
        m.id = new;
    }
    for v in &mut col.variables {
        let new = VariableId(dst.alloc_id());
        remap.variables.insert(v.id, new);
        v.id = new;
        v.values = std::mem::take(&mut v.values).into_iter().filter_map(|(m, val)| Some((*remap.modes.get(&m)?, val))).collect();
    }
    // Aliases inside the collection follow; those into other collections are dropped (the
    // stored values stay).
    for v in &mut col.variables {
        v.aliases = std::mem::take(&mut v.aliases).into_iter().filter_map(|(m, t)| Some((*remap.modes.get(&m)?, *remap.variables.get(&t)?))).collect();
    }
    data.variables.push(col);
}
