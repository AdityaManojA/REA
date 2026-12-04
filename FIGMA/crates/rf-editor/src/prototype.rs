//! Prototyping edits (wave 6): a layer's interactions, a frame's overflow, a child's scroll
//! behaviour, a page's flows and presenter settings. Each change is one undo step through
//! the generic whole-node op.
//!
//! Destinations are checked against the document: navigate and overlays go to a top-level
//! frame of the same page, change to goes to another variant of the set holding the layer,
//! scroll to goes to a layer inside a scrolling frame. A destination that no longer exists
//! (its frame was deleted) is kept as it was, so editing the rest of such an interaction
//! still works; it is skipped when the prototype plays. Flows whose starting frame leaves
//! its page are removed in the same undo step (settle, `drop_lost_flows`).

use std::fmt;
use std::sync::Arc;

use rf_model::{
    valid_flow_name, ComponentLink, Document, Flow, Interaction, Node, NodeId, NodeKind, Overflow,
    PresentSettings, Proto, ProtoAction as Action, ScrollBehavior, Transition, Trigger, VarKind,
    MAX_FLOWS, MAX_FLOW_DESCRIPTION_CHARS, MAX_INTERACTIONS,
};
use rf_scene::{is_page_or_root, page_of};

use crate::{Editor, Op, TextMeasure};

/// Why a prototype edit did nothing.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ProtoError {
    /// A drag or text edit is in progress.
    Busy,
    /// No such layer (or it is the document root or a page where a layer is needed).
    NoLayer,
    NotAPage,
    /// Past a limit, a number out of range, a bad key, link, expression text or
    /// conditional (`Proto::is_valid`).
    Invalid,
    /// Navigate, overlays and flow starts need a top-level frame of the same page.
    NotTopLevelFrame,
    /// Change to needs another variant of the set holding the layer.
    NotVariant,
    /// Scroll to needs a layer inside a frame that scrolls.
    NotScrollable,
    /// Overflow is set on frames only.
    NotAFrame,
    /// Scroll behaviour is set on children of frames only.
    NotInFrame,
    UnknownVariable,
    /// The collection does not exist or has no such mode.
    UnknownMode,
    /// An expression does not parse (the message says where).
    Expression(String),
    /// No flow, interaction or action at that index.
    BadIndex,
}

impl fmt::Display for ProtoError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            ProtoError::Busy => "Finish the current drag or text edit first",
            ProtoError::NoLayer => "No such layer",
            ProtoError::NotAPage => "That is not a page",
            ProtoError::Invalid => {
                "Invalid prototype data (a limit, number, key, link, expression or conditional)"
            }
            ProtoError::NotTopLevelFrame => {
                "The destination must be a top-level frame on the same page"
            }
            ProtoError::NotVariant => {
                "The destination must be another variant of the same component set"
            }
            ProtoError::NotScrollable => {
                "Scroll to needs a layer inside a frame that scrolls (overflow set)"
            }
            ProtoError::NotAFrame => "Only frames scroll",
            ProtoError::NotInFrame => "Scroll behaviour applies to layers directly inside a frame",
            ProtoError::UnknownVariable => "No such variable",
            ProtoError::UnknownMode => "No such variable collection or mode",
            ProtoError::Expression(e) => return write!(f, "Expression: {e}"),
            ProtoError::BadIndex => "No such flow, interaction or action",
        })
    }
}

impl std::error::Error for ProtoError {}

type Result<T> = std::result::Result<T, ProtoError>;

/// True for a frame directly on page `page`.
fn top_level_frame_of(doc: &Document, id: NodeId, page: Option<NodeId>) -> bool {
    doc.get(id)
        .is_some_and(|n| n.kind == NodeKind::Frame && n.parent.is_some() && n.parent == page)
}

/// True for a top-level frame: a frame directly on a page (a destination of navigate and
/// overlays, a flow's start).
pub fn is_screen(doc: &Document, id: NodeId) -> bool {
    doc.get(id)
        .is_some_and(|n| n.kind == NodeKind::Frame && n.parent.is_some_and(|p| doc.is_page(p)))
}

/// A variant name: "Prop=Value" pairs separated by commas, none empty.
fn is_variant_name(name: &str) -> bool {
    name.split(',').all(|part| {
        part.split_once('=')
            .is_some_and(|(k, v)| !k.trim().is_empty() && !v.trim().is_empty())
    })
}

/// The variants of the set main component `main` belongs to: the main components beside
/// it in its parent frame named as variants, in order; empty unless there are two or more
/// and `main` is one of them.
pub fn variant_set(doc: &Document, main: NodeId) -> Vec<NodeId> {
    let Some(parent) = doc
        .get(main)
        .and_then(|n| n.parent)
        .filter(|p| !doc.is_page(*p))
    else {
        return Vec::new();
    };
    let set: Vec<NodeId> = doc
        .children(parent)
        .iter()
        .copied()
        .filter(|c| {
            doc.get(*c)
                .is_some_and(|n| n.link == Some(ComponentLink::Main) && is_variant_name(&n.name))
        })
        .collect();
    if set.len() < 2 || !set.contains(&main) {
        return Vec::new();
    }
    set
}

/// The main component whose variants a layer's "change to" may show: that of the nearest
/// instance or main component holding `id` (itself included).
pub fn change_to_source(doc: &Document, id: NodeId) -> Option<NodeId> {
    let mut cur = doc.get(id);
    while let Some(n) = cur {
        match n.link {
            Some(ComponentLink::Main) => return Some(n.id),
            Some(ComponentLink::Instance { main }) => return Some(main),
            None => cur = n.parent.and_then(|p| doc.get(p)),
        }
    }
    None
}

/// The variants layer `id` can change to: the others of its set.
pub fn change_to_targets(doc: &Document, id: NodeId) -> Vec<NodeId> {
    let Some(src) = change_to_source(doc, id) else {
        return Vec::new();
    };
    variant_set(doc, src)
        .into_iter()
        .filter(|v| *v != src)
        .collect()
}

/// True when `id` is inside a frame whose content scrolls (a scroll-to destination).
pub fn in_scrolling_frame(doc: &Document, id: NodeId) -> bool {
    let mut cur = doc.get(id).and_then(|n| n.parent);
    while let Some(p) = cur.and_then(|p| doc.get(p)) {
        if p.kind == NodeKind::Frame && p.proto.overflow != Overflow::None {
            return true;
        }
        cur = p.parent;
    }
    false
}

/// The destination of an action that has one.
pub fn destination(a: &Action) -> Option<NodeId> {
    match a {
        Action::Navigate { to, .. }
        | Action::ScrollTo { to, .. }
        | Action::OpenOverlay { to, .. }
        | Action::SwapOverlay { to, .. }
        | Action::ChangeTo { to, .. } => Some(*to),
        _ => None,
    }
}

fn destination_mut(a: &mut Action) -> Option<&mut NodeId> {
    match a {
        Action::Navigate { to, .. }
        | Action::ScrollTo { to, .. }
        | Action::OpenOverlay { to, .. }
        | Action::SwapOverlay { to, .. }
        | Action::ChangeTo { to, .. } => Some(to),
        _ => None,
    }
}

/// Calls `f` on every action of `actions`, those inside conditionals included, depth first.
pub fn walk_actions<'a>(actions: &'a [Action], f: &mut impl FnMut(&'a Action)) {
    for a in actions {
        f(a);
        if let Action::Conditional { branches } = a {
            for b in branches {
                walk_actions(&b.actions, f);
            }
        }
    }
}

fn walk_actions_mut(actions: &mut [Action], f: &mut impl FnMut(&mut Action)) {
    for a in actions {
        f(a);
        if let Action::Conditional { branches } = a {
            for b in branches {
                walk_actions_mut(&mut b.actions, f);
            }
        }
    }
}

/// The destinations of `i`'s actions in depth-first order (the order connections are
/// numbered in, see `set_destination`).
pub fn destinations(i: &Interaction) -> Vec<NodeId> {
    let mut out = Vec::new();
    walk_actions(&i.actions, &mut |a| out.extend(destination(a)));
    out
}

/// Points destination `k` (as `destinations` numbers them) of `i` at `to`, or removes its
/// action when `to` is `None`. False when there is no destination `k`.
pub fn set_destination(i: &mut Interaction, k: usize, to: Option<NodeId>) -> bool {
    fn go(actions: &mut Vec<Action>, k: &mut usize, to: Option<NodeId>) -> bool {
        for idx in 0..actions.len() {
            if let Some(d) = destination_mut(&mut actions[idx]) {
                if *k == 0 {
                    match to {
                        Some(t) => *d = t,
                        None => _ = actions.remove(idx),
                    }
                    return true;
                }
                *k -= 1;
            }
            if let Action::Conditional { branches } = &mut actions[idx] {
                for b in branches {
                    if go(&mut b.actions, k, to) {
                        return true;
                    }
                }
            }
        }
        false
    }
    go(&mut i.actions, &mut k.clone(), to)
}

/// Copies keep their links between each other: in the copies listed in `map` (original ->
/// copy), destinations and flow starts that point at a copied node point at its copy.
pub(crate) fn retarget(n: &mut Node, map: &crate::arrange::IdMap) {
    if n.proto.is_empty() {
        return;
    }
    for i in &mut n.proto.interactions {
        walk_actions_mut(&mut i.actions, &mut |a| {
            if let Some(to) = destination_mut(a) {
                if let Some(c) = map.get(to) {
                    *to = *c;
                }
            }
        });
    }
    for f in &mut n.proto.flows {
        if let Some(c) = map.get(&f.start) {
            f.start = *c;
        }
    }
}

/// Parses and type-checks an expression against a document's variables, returning the kind
/// of its value (the presenter's `rf_proto::kind_of`; this crate cannot depend on it, so the
/// app and the MCP layer install it with `Editor::set_expr_check`).
pub type ExprCheck =
    Arc<dyn Fn(&str, &Document) -> std::result::Result<VarKind, String> + Send + Sync>;

/// Checks an expression's text (set variable values and conditions) with `check`, which must
/// give a value of kind `want` when one is given. Without a checker, any non-blank text of
/// the allowed length passes.
fn check_expr(
    doc: &Document,
    check: Option<&ExprCheck>,
    text: &str,
    want: Option<VarKind>,
) -> Result<()> {
    if !rf_model::valid_expr_text(text) {
        return Err(ProtoError::Invalid);
    }
    let Some(check) = check else { return Ok(()) };
    let kind = check(text, doc).map_err(ProtoError::Expression)?;
    match want {
        Some(w) if w != kind => Err(ProtoError::Expression(format!(
            "gives a {} value; a {} one is needed",
            kind_name(kind),
            kind_name(w)
        ))),
        _ => Ok(()),
    }
}

fn kind_name(k: VarKind) -> &'static str {
    match k {
        VarKind::Color => "colour",
        VarKind::Number => "number",
        VarKind::String => "text",
        VarKind::Boolean => "true/false",
    }
}

/// Checks `new` as the interactions of layer `id` (replacing `old`): structure (see
/// `Proto::is_valid`), destinations, variables, modes and expressions (with `check`, see
/// `ExprCheck`). A destination that does not exist is accepted only when `old` already had
/// it (it was deleted since).
pub fn check_interactions(
    doc: &Document,
    check: Option<&ExprCheck>,
    id: NodeId,
    old: &[Interaction],
    new: &[Interaction],
) -> Result<()> {
    if is_page_or_root(doc, id) || doc.get(id).is_none() {
        return Err(ProtoError::NoLayer);
    }
    if new.len() > MAX_INTERACTIONS || !new.iter().all(Interaction::is_valid) {
        return Err(ProtoError::Invalid);
    }
    let mut kept = Vec::new();
    for i in old {
        walk_actions(&i.actions, &mut |a| kept.extend(destination(a)));
    }
    let page = page_of(doc, id);
    let mut err = Ok(());
    for i in new {
        walk_actions(&i.actions, &mut |a| {
            if err.is_ok() {
                err = check_action(doc, check, id, page, a, &kept);
            }
        });
    }
    err
}

fn check_action(
    doc: &Document,
    check: Option<&ExprCheck>,
    id: NodeId,
    page: Option<NodeId>,
    a: &Action,
    kept: &[NodeId],
) -> Result<()> {
    if let Some(to) = destination(a) {
        if doc.get(to).is_none() && kept.contains(&to) {
            return Ok(());
        }
    }
    match a {
        Action::Navigate { to, .. }
        | Action::OpenOverlay { to, .. }
        | Action::SwapOverlay { to, .. } => {
            if !top_level_frame_of(doc, *to, page) {
                return Err(ProtoError::NotTopLevelFrame);
            }
        }
        Action::ChangeTo { to, .. } => {
            if !change_to_targets(doc, id).contains(to) {
                return Err(ProtoError::NotVariant);
            }
        }
        Action::ScrollTo { to, .. } => {
            if page_of(doc, *to) != page || !in_scrolling_frame(doc, *to) {
                return Err(ProtoError::NotScrollable);
            }
        }
        Action::SetVariable { variable, value } => {
            let Some((_, v)) = doc.data().variable(*variable) else {
                return Err(ProtoError::UnknownVariable);
            };
            check_expr(doc, check, &value.0, Some(v.kind))?;
        }
        Action::SetVariableMode { collection, mode } => {
            if !doc
                .data()
                .collection(*collection)
                .is_some_and(|c| c.has_mode(*mode))
            {
                return Err(ProtoError::UnknownMode);
            }
        }
        Action::Conditional { branches } => {
            for c in branches.iter().filter_map(|b| b.condition.as_ref()) {
                check_expr(doc, check, &c.0, Some(VarKind::Boolean))?;
            }
        }
        Action::Back | Action::CloseOverlay | Action::OpenLink { .. } => {}
    }
    Ok(())
}

/// A new interaction for a connection dragged from `id` to `to`: on click, change to `to`
/// when it is another variant of the layer's set, else navigate to it; instant.
pub fn connection_to(doc: &Document, id: NodeId, to: NodeId) -> Interaction {
    let transition = Transition::default();
    let action = if change_to_targets(doc, id).contains(&to) {
        Action::ChangeTo { to, transition }
    } else {
        Action::Navigate {
            to,
            transition,
            preserve_scroll: false,
        }
    };
    Interaction {
        trigger: Trigger::Click,
        actions: vec![action],
    }
}

impl Editor {
    /// Installs the expression checker prototype edits use (see [`ExprCheck`]).
    pub fn set_expr_check(&mut self, check: ExprCheck) {
        self.expr_check = Some(check);
    }

    /// The installed expression checker, if any.
    pub fn expr_check(&self) -> Option<&ExprCheck> {
        self.expr_check.as_ref()
    }

    /// Writes each `(id, proto)` (one undo step, selection kept). Ok(false) when nothing
    /// changes. The caller has checked the values.
    fn write_protos(&mut self, edits: Vec<(NodeId, Proto)>) -> Result<bool> {
        if self.busy() {
            return Err(ProtoError::Busy);
        }
        let mut ops = Vec::new();
        for (id, proto) in edits {
            let Some(old) = self.doc.get(id).cloned() else {
                return Err(ProtoError::NoLayer);
            };
            if old.proto == proto || ops.iter().any(|op: &Op| op.node() == Some(id)) {
                continue;
            }
            let mut new = old.clone();
            new.proto = proto;
            ops.push(Op::SetNode {
                old: Box::new(old),
                new: Box::new(new),
            });
        }
        if ops.is_empty() {
            return Ok(false);
        }
        for op in &ops {
            op.apply(&mut self.doc);
        }
        let sel = self.selection.clone();
        self.commit(ops, sel.clone(), sel);
        Ok(true)
    }

    fn proto_of(&self, id: NodeId) -> Result<&Proto> {
        self.doc
            .get(id)
            .map(|n| &n.proto)
            .ok_or(ProtoError::NoLayer)
    }

    /// Replaces the interactions of each listed layer (one undo step for all). Ok(false)
    /// when nothing changes. Checked with `check_interactions`.
    pub fn set_interactions_of(&mut self, edits: Vec<(NodeId, Vec<Interaction>)>) -> Result<bool> {
        let mut out = Vec::new();
        for (id, list) in edits {
            let mut p = self.proto_of(id)?.clone();
            check_interactions(
                &self.doc,
                self.expr_check.as_ref(),
                id,
                &p.interactions,
                &list,
            )?;
            p.interactions = list;
            out.push((id, p));
        }
        self.write_protos(out)
    }

    /// Replaces layer `id`'s interactions (one undo step).
    pub fn set_interactions(&mut self, id: NodeId, list: Vec<Interaction>) -> Result<bool> {
        self.set_interactions_of(vec![(id, list)])
    }

    /// Appends `i` to layer `id`'s interactions; its index.
    pub fn add_interaction(&mut self, id: NodeId, i: Interaction) -> Result<usize> {
        let mut list = self.proto_of(id)?.interactions.clone();
        list.push(i);
        let at = list.len() - 1;
        self.set_interactions(id, list).map(|_| at)
    }

    /// Replaces interaction `index` of layer `id` (its trigger and actions).
    pub fn set_interaction(&mut self, id: NodeId, index: usize, i: Interaction) -> Result<bool> {
        let mut list = self.proto_of(id)?.interactions.clone();
        *list.get_mut(index).ok_or(ProtoError::BadIndex)? = i;
        self.set_interactions(id, list)
    }

    pub fn remove_interaction(&mut self, id: NodeId, index: usize) -> Result<bool> {
        let mut list = self.proto_of(id)?.interactions.clone();
        if index >= list.len() {
            return Err(ProtoError::BadIndex);
        }
        list.remove(index);
        self.set_interactions(id, list)
    }

    /// Moves interaction `from` of layer `id` to position `to` (counted after it is taken out).
    pub fn move_interaction(&mut self, id: NodeId, from: usize, to: usize) -> Result<bool> {
        let mut list = self.proto_of(id)?.interactions.clone();
        if from >= list.len() || to >= list.len() {
            return Err(ProtoError::BadIndex);
        }
        let i = list.remove(from);
        list.insert(to, i);
        self.set_interactions(id, list)
    }

    /// Adds "on click → navigate to `to`, instant" to layer `id` ("change to" when `to` is
    /// another variant of its set): a connection dragged on the canvas. Its index.
    pub fn connect(&mut self, id: NodeId, to: NodeId) -> Result<usize> {
        let i = connection_to(&self.doc, id, to);
        self.add_interaction(id, i)
    }

    /// Points destination `k` of interaction `index` of layer `id` at `to`, or removes that
    /// action when `to` is `None` (and the interaction when no action is left).
    pub fn set_connection(
        &mut self,
        id: NodeId,
        index: usize,
        k: usize,
        to: Option<NodeId>,
    ) -> Result<bool> {
        let mut list = self.proto_of(id)?.interactions.clone();
        let i = list.get_mut(index).ok_or(ProtoError::BadIndex)?;
        if !set_destination(i, k, to) {
            return Err(ProtoError::BadIndex);
        }
        if i.actions.is_empty() {
            list.remove(index);
        }
        self.set_interactions(id, list)
    }

    /// Sets how the content of each frame in `ids` scrolls (one undo step).
    pub fn set_overflow(&mut self, ids: &[NodeId], overflow: Overflow) -> Result<bool> {
        let mut out = Vec::new();
        for &id in ids {
            let n = self.doc.get(id).ok_or(ProtoError::NoLayer)?;
            if n.kind != NodeKind::Frame || is_page_or_root(&self.doc, id) {
                return Err(ProtoError::NotAFrame);
            }
            out.push((
                id,
                Proto {
                    overflow,
                    ..n.proto.clone()
                },
            ));
        }
        self.write_protos(out)
    }

    /// Sets how each layer in `ids` (children of frames) moves when its frame scrolls.
    pub fn set_scroll_behavior(&mut self, ids: &[NodeId], scroll: ScrollBehavior) -> Result<bool> {
        let mut out = Vec::new();
        for &id in ids {
            let n = self.doc.get(id).ok_or(ProtoError::NoLayer)?;
            let in_frame = n
                .parent
                .and_then(|p| self.doc.get(p))
                .is_some_and(|p| p.kind == NodeKind::Frame);
            if !in_frame || is_page_or_root(&self.doc, id) {
                return Err(ProtoError::NotInFrame);
            }
            out.push((
                id,
                Proto {
                    scroll,
                    ..n.proto.clone()
                },
            ));
        }
        self.write_protos(out)
    }

    fn page_proto(&self, page: NodeId) -> Result<Proto> {
        if !self.doc.is_page(page) {
            return Err(ProtoError::NotAPage);
        }
        self.proto_of(page).cloned()
    }

    /// Writes page `page`'s flows after checking them (limits, names, starts).
    fn write_flows(&mut self, page: NodeId, flows: Vec<Flow>) -> Result<bool> {
        let mut p = self.page_proto(page)?;
        if flows.len() > MAX_FLOWS || !flows.iter().all(Flow::is_valid) {
            return Err(ProtoError::Invalid);
        }
        if !flows
            .iter()
            .all(|f| top_level_frame_of(&self.doc, f.start, Some(page)))
        {
            return Err(ProtoError::NotTopLevelFrame);
        }
        p.flows = flows;
        self.write_protos(vec![(page, p)])
    }

    /// Page `page`'s flows (starting points of its prototype).
    pub fn flows(&self, page: NodeId) -> &[Flow] {
        self.doc.get(page).map_or(&[], |n| &n.proto.flows)
    }

    /// Adds a flow starting at top-level frame `start` of `page`, named `name` or else
    /// "Flow N" (the next free number). Its index.
    pub fn add_flow(&mut self, page: NodeId, start: NodeId, name: Option<String>) -> Result<usize> {
        let mut flows = self.page_proto(page)?.flows;
        let name = name.unwrap_or_else(|| {
            (1..)
                .map(|k| format!("Flow {k}"))
                .find(|n| !flows.iter().any(|f| f.name == *n))
                .unwrap_or_default()
        });
        flows.push(Flow {
            name,
            start,
            description: String::new(),
        });
        let at = flows.len() - 1;
        self.write_flows(page, flows).map(|_| at)
    }

    fn edit_flow(&mut self, page: NodeId, index: usize, f: impl FnOnce(&mut Flow)) -> Result<bool> {
        let mut flows = self.page_proto(page)?.flows;
        f(flows.get_mut(index).ok_or(ProtoError::BadIndex)?);
        self.write_flows(page, flows)
    }

    pub fn rename_flow(&mut self, page: NodeId, index: usize, name: String) -> Result<bool> {
        if !valid_flow_name(&name) {
            return Err(ProtoError::Invalid);
        }
        self.edit_flow(page, index, |f| f.name = name)
    }

    /// Sets a flow's description (empty: none).
    pub fn describe_flow(
        &mut self,
        page: NodeId,
        index: usize,
        description: String,
    ) -> Result<bool> {
        if description.chars().count() > MAX_FLOW_DESCRIPTION_CHARS {
            return Err(ProtoError::Invalid);
        }
        self.edit_flow(page, index, |f| f.description = description)
    }

    pub fn set_flow_start(&mut self, page: NodeId, index: usize, start: NodeId) -> Result<bool> {
        self.edit_flow(page, index, |f| f.start = start)
    }

    pub fn remove_flow(&mut self, page: NodeId, index: usize) -> Result<bool> {
        let mut flows = self.page_proto(page)?.flows;
        if index >= flows.len() {
            return Err(ProtoError::BadIndex);
        }
        flows.remove(index);
        self.write_flows(page, flows)
    }

    /// Sets page `page`'s presenter settings (`None`: the presenter's defaults).
    pub fn set_present_settings(
        &mut self,
        page: NodeId,
        settings: Option<PresentSettings>,
    ) -> Result<bool> {
        let mut p = self.page_proto(page)?;
        if !settings.as_ref().is_none_or(PresentSettings::is_valid) {
            return Err(ProtoError::Invalid);
        }
        p.settings = settings;
        self.write_protos(vec![(page, p)])
    }
}

/// Settle stage 5: after an edit that removed layers, the flows of each page whose start is
/// no longer on that page are removed (the ops are applied).
pub(crate) fn drop_lost_flows(
    doc: &mut Document,
    _measure: Option<&TextMeasure>,
    ops: &[Op],
) -> Vec<Op> {
    if !ops.iter().any(|op| matches!(op, Op::Remove { .. })) {
        return Vec::new();
    }
    let mut out = Vec::new();
    for page in doc.pages() {
        let Some(old) = doc.get(page).filter(|p| !p.proto.flows.is_empty()) else {
            continue;
        };
        let keep: Vec<Flow> = old
            .proto
            .flows
            .iter()
            .filter(|f| page_of(doc, f.start) == Some(page))
            .cloned()
            .collect();
        if keep.len() == old.proto.flows.len() {
            continue;
        }
        let old = old.clone();
        let mut new = old.clone();
        new.proto.flows = keep;
        let op = Op::SetNode {
            old: Box::new(old),
            new: Box::new(new),
        };
        op.apply(doc);
        out.push(op);
    }
    out
}

#[cfg(test)]
#[path = "prototype_tests.rs"]
mod tests;
