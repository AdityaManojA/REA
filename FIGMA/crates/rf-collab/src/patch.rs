//! What travels between the people of a shared session, and how it is merged.
//!
//! - [`diff`]: what one person changed since their last change, as a [`Change`] for the host:
//!   nodes created (their whole `.rf` JSON), the top-level fields that changed on others,
//!   moves (a node, its parent and the sibling it goes right before, so moves by different
//!   people interleave instead of overwriting whole children lists), removals, styles and
//!   variable collections by id, library data and scripts, and image blobs the host may not
//!   have (once, by content hash).
//! - [`apply_change`]: how the host merges a change into the shared document (last writer
//!   wins per field; a removal wins over edits inside what it removes; layers added on top
//!   at the same time stay on top in the order they arrive; a move whose neighbour is gone
//!   goes on top). The host then validates the whole document with
//!   rf-io's checks and keeps the result only when it passes.
//! - [`apply_patch`]: how everyone applies the host's result, a [`Patch`] of whole nodes and
//!   whole children lists, while keeping their own changes the host has not acknowledged yet
//!   ([`PendingView`]).

use std::collections::{BTreeMap, HashMap, HashSet};

use rf_editor::Touched;
use rf_model::{CollectionId, DocData, Document, ImageBlob, ImageId, LibraryData, Node, NodeId, Script, Style, StyleId, VariableCollection};
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};

/// Node fields that only the tree structure sets (moves and children lists), never a field
/// change.
const STRUCTURE: [&str; 3] = ["id", "parent", "children"];

/// A node's changed top-level fields, as they are in the `.rf` JSON.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct FieldSet {
    pub id: NodeId,
    /// New values.
    #[serde(default, skip_serializing_if = "Map::is_empty")]
    pub set: Map<String, Value>,
    /// Fields back at their default (absent from the JSON).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub unset: Vec<String>,
}

/// `node` goes under `parent`, right before sibling `before` in its children list (back to
/// front: right below it); `None`: last, on top.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct Move {
    pub node: NodeId,
    pub parent: NodeId,
    pub before: Option<NodeId>,
}

/// Document data: styles and variable collections by id, library data and scripts whole.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct DataChange {
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub styles: Vec<Style>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub styles_removed: Vec<StyleId>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub collections: Vec<VariableCollection>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub collections_removed: Vec<CollectionId>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub library: Option<LibraryData>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub scripts: Option<Vec<Script>>,
}

impl DataChange {
    pub fn is_empty(&self) -> bool {
        self.styles.is_empty()
            && self.styles_removed.is_empty()
            && self.collections.is_empty()
            && self.collections_removed.is_empty()
            && self.library.is_none()
            && self.scripts.is_none()
    }
}

/// One person's edits since their previous change, sent to the host.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct Change {
    /// The sender's number for it; the host's patch acknowledges it.
    pub id: u64,
    /// New nodes, whole. Their children lists are ignored: moves place every node.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub created: Vec<Node>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub updated: Vec<FieldSet>,
    /// In the order they are made (a move's `before` is in place by then).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub moves: Vec<Move>,
    /// Removed nodes, subtrees included.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub removed: Vec<NodeId>,
    #[serde(default, skip_serializing_if = "DataChange::is_empty")]
    pub data: DataChange,
    /// Image blobs the host may not have yet, by content hash.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub images: BTreeMap<ImageId, ImageBlob>,
}

impl Change {
    pub fn is_empty(&self) -> bool {
        self.created.is_empty() && self.updated.is_empty() && self.moves.is_empty() && self.removed.is_empty() && self.data.is_empty()
    }

    /// Ids of the nodes whose fields it sets.
    pub(crate) fn field_nodes(&self) -> impl Iterator<Item = NodeId> + '_ {
        self.created.iter().map(|n| n.id).chain(self.updated.iter().map(|f| f.id))
    }
}

/// The host's result of a change: whole nodes and whole children lists as the host has them.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct Patch {
    /// Nodes created or changed (their `parent` and `children` aside: lists place nodes).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub nodes: Vec<Node>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub children: Vec<(NodeId, Vec<NodeId>)>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub removed: Vec<NodeId>,
    #[serde(default, skip_serializing_if = "DataChange::is_empty")]
    pub data: DataChange,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub images: BTreeMap<ImageId, ImageBlob>,
}

impl Patch {
    pub fn is_empty(&self) -> bool {
        self.nodes.is_empty() && self.children.is_empty() && self.removed.is_empty() && self.data.is_empty() && self.images.is_empty()
    }

    /// Images the patch's nodes use.
    pub fn image_refs(&self) -> impl Iterator<Item = &ImageId> {
        self.nodes.iter().flat_map(Node::image_refs)
    }
}

// ---- diff ----

/// Every node of `doc` reachable from the root, parents before children.
pub fn tree(doc: &Document) -> Vec<NodeId> {
    let mut out = Vec::with_capacity(doc.len());
    let mut stack = vec![doc.root()];
    while let Some(id) = stack.pop() {
        out.push(id);
        stack.extend(doc.children(id).iter().rev());
    }
    out
}

/// True when `a` and `b` differ only in their place in the tree (or not at all).
fn same_fields(a: &Node, b: &Node) -> bool {
    if a == b {
        return true;
    }
    if a.parent == b.parent && a.children == b.children {
        return false;
    }
    let mut x = a.clone();
    x.parent = b.parent;
    x.children.clone_from(&b.children);
    x == *b
}

fn node_json(n: &Node) -> Map<String, Value> {
    match serde_json::to_value(n) {
        Ok(Value::Object(m)) => m,
        _ => Map::new(),
    }
}

/// The fields of `new` that differ from `old`, structure aside; `None` when none do.
pub fn field_diff(old: &Node, new: &Node) -> Option<FieldSet> {
    if same_fields(old, new) {
        return None;
    }
    let (o, n) = (node_json(old), node_json(new));
    let set: Map<String, Value> = n.iter().filter(|(k, v)| !STRUCTURE.contains(&k.as_str()) && o.get(*k) != Some(v)).map(|(k, v)| (k.clone(), v.clone())).collect();
    let unset: Vec<String> = o.keys().filter(|k| !STRUCTURE.contains(&k.as_str()) && !n.contains_key(*k)).cloned().collect();
    (!set.is_empty() || !unset.is_empty()).then_some(FieldSet { id: new.id, set, unset })
}

/// `cur` with `f` applied; its id and place in the tree stay.
pub fn apply_fields(cur: &Node, f: &FieldSet) -> Result<Node, String> {
    let mut m = node_json(cur);
    for (k, v) in &f.set {
        if !STRUCTURE.contains(&k.as_str()) {
            m.insert(k.clone(), v.clone());
        }
    }
    for k in &f.unset {
        if !STRUCTURE.contains(&k.as_str()) {
            m.remove(k);
        }
    }
    let mut n: Node = serde_json::from_value(Value::Object(m)).map_err(|e| format!("node {:?}: {e}", cur.id))?;
    (n.id, n.parent) = (cur.id, cur.parent);
    n.children.clone_from(&cur.children);
    Ok(n)
}

/// Positions (into `seq`) of a longest run of `seq` whose values increase.
fn longest_increasing(seq: &[usize]) -> HashSet<usize> {
    // Patience sorting: `tails[k]` = position of the smallest tail of a run of length k + 1.
    let mut tails: Vec<usize> = Vec::new();
    let mut prev: Vec<Option<usize>> = vec![None; seq.len()];
    for (i, v) in seq.iter().enumerate() {
        let k = tails.partition_point(|&t| seq[t] < *v);
        prev[i] = k.checked_sub(1).map(|j| tails[j]);
        if k == tails.len() {
            tails.push(i);
        } else {
            tails[k] = i;
        }
    }
    let mut keep = HashSet::new();
    let mut cur = tails.last().copied();
    while let Some(i) = cur {
        keep.insert(i);
        cur = prev[i];
    }
    keep
}

/// The moves that turn `parent`'s children `old` into `new`: nodes new to it, and those
/// that changed order outside a longest run that kept it. Top first, so that each move's
/// `before` is in place when it is made.
pub fn moves_for(parent: NodeId, old: &[NodeId], new: &[NodeId]) -> Vec<Move> {
    if old == new {
        return Vec::new();
    }
    let pos: HashMap<NodeId, usize> = old.iter().enumerate().map(|(i, id)| (*id, i)).collect();
    let common: Vec<(usize, usize)> = new.iter().enumerate().filter_map(|(i, id)| pos.get(id).map(|p| (i, *p))).collect();
    let olds: Vec<usize> = common.iter().map(|c| c.1).collect();
    let stable: HashSet<usize> = longest_increasing(&olds).into_iter().map(|k| common[k].0).collect();
    new.iter()
        .enumerate()
        .rev()
        .filter(|(i, _)| !stable.contains(i))
        .map(|(i, id)| Move { node: *id, parent, before: new.get(i + 1).copied() })
        .collect()
}

fn diff_data(old: &DocData, new: &DocData) -> DataChange {
    DataChange {
        styles: new.styles.values().filter(|s| old.styles.get(&s.id) != Some(*s)).cloned().collect(),
        styles_removed: old.styles.keys().filter(|id| !new.styles.contains_key(id)).copied().collect(),
        collections: new.variables.iter().filter(|c| old.collection(c.id) != Some(*c)).cloned().collect(),
        collections_removed: old.variables.iter().map(|c| c.id).filter(|id| new.collection(*id).is_none()).collect(),
        library: (old.library != new.library).then(|| new.library.clone()),
        scripts: (old.scripts != new.scripts).then(|| new.scripts.clone()),
    }
}

/// What `doc` changed since `base` (the state the host has, as far as this person knows),
/// with the blobs of the images it uses that are not in `known` (the images the host has).
pub fn diff(base: &Document, doc: &Document, known: &HashSet<ImageId>) -> Change {
    let mut c = Change::default();
    for id in tree(doc) {
        let Some(n) = doc.get(id) else { continue };
        match base.get(id) {
            // Moves place it and its children.
            None => c.created.push(Node { children: Vec::new(), ..n.clone() }),
            Some(b) => c.updated.extend(field_diff(b, n)),
        }
        let old = base.get(id).map_or(&[][..], |b| &b.children[..]);
        c.moves.extend(moves_for(id, old, &n.children));
    }
    c.removed = tree(base).into_iter().filter(|id| doc.get(*id).is_none()).collect();
    c.data = diff_data(base.data(), doc.data());
    for id in c.field_nodes().collect::<Vec<_>>() {
        for i in doc.get(id).into_iter().flat_map(Node::image_refs) {
            if !known.contains(i) {
                if let Some(blob) = doc.image(i) {
                    c.images.insert(i.clone(), blob.clone());
                }
            }
        }
    }
    c
}

// ---- applying ----

/// Takes `id` out of its parent's children list; returns the parent.
fn detach(doc: &mut Document, id: NodeId) -> Option<NodeId> {
    let p = doc.get(id)?.parent?;
    if let Some(pn) = doc.get_mut(p) {
        pn.children.retain(|c| *c != id);
    }
    Some(p)
}

/// Where a node goes in `list`: right before `before`, else last (on top).
fn slot(list: &[NodeId], before: Option<NodeId>) -> usize {
    before.and_then(|b| list.iter().position(|c| *c == b)).unwrap_or(list.len())
}

/// True when `node` is `ancestor` or inside it (or the walk up meets a loop).
fn within(doc: &Document, node: NodeId, ancestor: NodeId) -> bool {
    let mut cur = Some(node);
    for _ in 0..=doc.len() {
        match cur {
            Some(c) if c == ancestor => return true,
            Some(c) => cur = doc.get(c).and_then(|n| n.parent),
            None => return false,
        }
    }
    true
}

/// True when `id` hangs from the root.
fn rooted(doc: &Document, id: NodeId) -> bool {
    let mut cur = id;
    for _ in 0..=doc.len() {
        if cur == doc.root() {
            return true;
        }
        match doc.get(cur).and_then(|n| n.parent) {
            Some(p) if doc.get(p).is_some_and(|pn| pn.children.contains(&cur)) => cur = p,
            _ => return false,
        }
    }
    false
}

/// Puts `id` under `parent` right before `before` (last, on top, for `None` or a node that
/// is not a child of it). Returns the old parent, or `None` when nothing happened.
fn place(doc: &mut Document, id: NodeId, parent: NodeId, before: Option<NodeId>) -> Option<Option<NodeId>> {
    if id == parent || doc.get(id).is_none() || doc.get(parent).is_none() || id == doc.root() {
        return None;
    }
    let from = detach(doc, id);
    let p = doc.get_mut(parent)?;
    let at = slot(&p.children, before);
    p.children.insert(at, id);
    doc.get_mut(id)?.parent = Some(parent);
    Some(from)
}

/// Creates `todo` (node, parent) under their parents, parents first, at the bottom (moves or
/// lists place them after). A node whose parent never appears, or whose id exists, is left
/// out. Returns the ids made.
fn create(doc: &mut Document, mut todo: Vec<(Node, NodeId)>) -> Vec<NodeId> {
    let mut made = Vec::new();
    while !todo.is_empty() {
        let before = todo.len();
        let mut rest = Vec::new();
        for (mut n, parent) in todo {
            if doc.get(parent).is_none() {
                rest.push((n, parent));
                continue;
            }
            n.parent = Some(parent);
            n.children.clear();
            let id = n.id;
            if doc.restore(vec![n], 0).is_ok() {
                made.push(id);
            }
        }
        todo = rest;
        if todo.len() == before {
            break;
        }
    }
    made
}

/// Removes `id` with its subtree, recording what went.
fn remove(doc: &mut Document, id: NodeId, t: &mut Touched) {
    let parent = doc.get(id).and_then(|n| n.parent);
    if let Ok(gone) = doc.remove(id) {
        t.removed.extend(gone.iter().map(|n| n.id));
        if let Some(p) = parent.filter(|p| doc.get(*p).is_some()) {
            t.parents.insert(p);
            t.lost.insert(p);
        }
    }
}

/// What parts of the document data a person changed and the host has not acknowledged.
#[derive(Debug, Clone, Default)]
pub struct PendingData {
    pub styles: HashSet<StyleId>,
    pub collections: HashSet<CollectionId>,
    pub library: bool,
    pub scripts: bool,
}

/// Writes `d` into `doc`, leaving out what `skip` holds. True when anything was written.
fn apply_data(doc: &mut Document, d: &DataChange, skip: &PendingData) -> bool {
    let mut changed = false;
    let data = doc.data_mut();
    for s in d.styles.iter().filter(|s| !skip.styles.contains(&s.id)) {
        changed |= data.styles.insert(s.id, s.clone()).as_ref() != Some(s);
    }
    for id in d.styles_removed.iter().filter(|id| !skip.styles.contains(id)) {
        changed |= data.styles.remove(id).is_some();
    }
    for c in d.collections.iter().filter(|c| !skip.collections.contains(&c.id)) {
        match data.variables.iter_mut().find(|x| x.id == c.id) {
            Some(x) if x == c => {}
            Some(x) => {
                *x = c.clone();
                changed = true;
            }
            None => {
                data.variables.push(c.clone());
                changed = true;
            }
        }
    }
    for id in d.collections_removed.iter().filter(|id| !skip.collections.contains(id)) {
        let n = data.variables.len();
        data.variables.retain(|c| c.id != *id);
        changed |= data.variables.len() != n;
    }
    if let Some(l) = d.library.as_ref().filter(|l| !skip.library && **l != data.library) {
        (data.library, changed) = (l.clone(), true);
    }
    if let Some(s) = d.scripts.as_ref().filter(|s| !skip.scripts && **s != data.scripts) {
        (data.scripts, changed) = (s.clone(), true);
    }
    changed
}

/// Adds image blobs whose bytes match their hash; the first that does not, or that the
/// document refuses (too large, too many), is an error.
fn add_images(doc: &mut Document, images: &BTreeMap<ImageId, ImageBlob>) -> Result<(), String> {
    for (id, blob) in images {
        if doc.image(id).is_some() {
            continue;
        }
        if ImageId::of(&blob.bytes) != *id {
            return Err(format!("image {id} does not match its content"));
        }
        doc.add_image(blob.clone()).map_err(|e| format!("image {id}: {e:?}"))?;
    }
    Ok(())
}

/// What [`apply_change`] did: what it touched and the document data as written.
#[derive(Debug, Clone, Default)]
pub struct Applied {
    pub touched: Touched,
    /// Nodes created or whose fields were set.
    pub fields: HashSet<NodeId>,
    pub data: DataChange,
}

impl Applied {
    /// The host's patch for this result (images are added per recipient).
    pub fn patch(&self, doc: &Document) -> Patch {
        let mut nodes: Vec<Node> = self.fields.iter().filter_map(|id| doc.get(*id).cloned()).collect();
        nodes.sort_by_key(|n| n.id);
        let mut children: Vec<(NodeId, Vec<NodeId>)> = self.touched.parents.iter().filter_map(|p| Some((*p, doc.get(*p)?.children.clone()))).collect();
        children.sort_by_key(|c| c.0);
        let mut removed: Vec<NodeId> = self.touched.removed.iter().copied().collect();
        removed.sort();
        Patch { nodes, children, removed, data: self.data.clone(), images: BTreeMap::new() }
    }
}

/// Merges change `c` into `doc` (the host's working copy; validate it before keeping it).
/// A node created again (a deleted layer brought back by an undo that crossed someone
/// else's, or a change sent twice around a reconnection) has its fields set instead.
pub fn apply_change(doc: &mut Document, c: &Change) -> Result<Applied, String> {
    let mut a = Applied::default();
    let mut seen = HashSet::new();
    if let Some(dup) = c.created.iter().map(|n| n.id).find(|id| !seen.insert(*id)) {
        return Err(format!("node {dup:?} is created twice"));
    }
    let parent_of: HashMap<NodeId, NodeId> = c.moves.iter().map(|m| (m.node, m.parent)).collect();
    let mut todo = Vec::new();
    for n in &c.created {
        if let Some(cur) = doc.get(n.id) {
            let mut whole = n.clone();
            (whole.parent, whole.children) = (cur.parent, cur.children.clone());
            *doc.get_mut(n.id).ok_or("unknown node")? = whole;
            a.fields.insert(n.id);
        } else if let Some(p) = parent_of.get(&n.id) {
            todo.push((n.clone(), *p));
        }
    }
    for id in create(doc, todo) {
        a.fields.insert(id);
        a.touched.nodes.insert(id);
    }
    for f in &c.updated {
        let Some(cur) = doc.get(f.id) else { continue };
        let n = apply_fields(cur, f)?;
        *doc.get_mut(f.id).ok_or("unknown node")? = n;
        a.fields.insert(f.id);
    }
    for m in &c.moves {
        if doc.get(m.node).is_some() && within(doc, m.parent, m.node) {
            // Two people put two layers inside each other at once: the first one stands.
            return Err(format!("moving {:?} into {:?} would put it inside itself", m.node, m.parent));
        }
        if let Some(from) = place(doc, m.node, m.parent, m.before) {
            a.touched.nodes.insert(m.node);
            a.touched.parents.insert(m.parent);
            if let Some(f) = from {
                a.touched.parents.insert(f);
                if f != m.parent {
                    a.touched.lost.insert(f);
                }
            }
        }
    }
    for id in &c.removed {
        if doc.get(*id).is_some() {
            remove(doc, *id, &mut a.touched);
        }
    }
    a.fields.retain(|id| doc.get(*id).is_some());
    a.touched.nodes.extend(a.fields.iter().copied());
    a.touched.parents.retain(|p| doc.get(*p).is_some());
    add_images(doc, &c.images)?;
    if apply_data(doc, &c.data, &PendingData::default()) {
        a.touched.data = true;
        a.data = c.data.clone();
    }
    Ok(a)
}

/// What this person sent the host that the host has not acknowledged yet: kept when the
/// host's patches for other people's changes arrive, as the host will apply it after them.
#[derive(Debug, Clone, Default)]
pub struct PendingView {
    pub fields: HashSet<NodeId>,
    pub removed: HashSet<NodeId>,
    /// Every pending move, in order.
    pub moves: Vec<Move>,
    /// The parent of each node's last pending move.
    pub last_parent: HashMap<NodeId, NodeId>,
    pub data: PendingData,
}

impl PendingView {
    pub fn of<'a>(changes: impl IntoIterator<Item = &'a Change>) -> PendingView {
        let mut v = PendingView::default();
        for c in changes {
            v.fields.extend(c.field_nodes());
            v.removed.extend(c.removed.iter().copied());
            for m in &c.moves {
                v.last_parent.insert(m.node, m.parent);
                v.moves.push(*m);
            }
            v.data.styles.extend(c.data.styles.iter().map(|s| s.id).chain(c.data.styles_removed.iter().copied()));
            v.data.collections.extend(c.data.collections.iter().map(|c| c.id).chain(c.data.collections_removed.iter().copied()));
            v.data.library |= c.data.library.is_some();
            v.data.scripts |= c.data.scripts.is_some();
        }
        v
    }

    /// `list` (the host's children of `parent`) with this person's pending moves and
    /// removals applied again.
    fn rebase(&self, parent: NodeId, list: &[NodeId]) -> Vec<NodeId> {
        let mut out: Vec<NodeId> = list
            .iter()
            .copied()
            .filter(|x| !self.removed.contains(x) && self.last_parent.get(x).is_none_or(|p| *p == parent))
            .collect();
        for m in self.moves.iter().filter(|m| m.parent == parent && self.last_parent.get(&m.node) == Some(&parent)) {
            out.retain(|x| *x != m.node);
            let at = slot(&out, m.before);
            out.insert(at, m.node);
        }
        out
    }
}

/// Applies the host's patch `p` to `doc`, keeping what `pending` holds. A node left without
/// a place in the tree (its new parent was removed here and not yet at the host) is removed.
pub fn apply_patch(doc: &mut Document, p: &Patch, pending: &PendingView) -> Result<Touched, String> {
    // First, so that a refused image leaves the document as it was.
    add_images(doc, &p.images)?;
    let mut t = Touched::default();
    for id in &p.removed {
        if doc.get(*id).is_some() {
            remove(doc, *id, &mut t);
        }
    }
    let mut todo = Vec::new();
    for n in p.nodes.iter().filter(|n| !pending.fields.contains(&n.id) && !pending.removed.contains(&n.id)) {
        match doc.get(n.id) {
            Some(cur) if same_fields(cur, n) => {}
            Some(cur) => {
                let mut whole = n.clone();
                (whole.parent, whole.children) = (cur.parent, cur.children.clone());
                *doc.get_mut(n.id).ok_or("unknown node")? = whole;
                t.nodes.insert(n.id);
            }
            None => {
                if let Some(parent) = n.parent {
                    todo.push((n.clone(), parent));
                }
            }
        }
    }
    for id in create(doc, todo) {
        t.nodes.insert(id);
        if let Some(parent) = doc.get(id).and_then(|n| n.parent) {
            t.parents.insert(parent);
        }
    }
    let mut unplaced = Vec::new();
    for (parent, list) in &p.children {
        let Some(old) = doc.get(*parent).map(|n| n.children.clone()) else { continue };
        let mut seen = HashSet::new();
        let new: Vec<NodeId> =
            pending.rebase(*parent, list).into_iter().filter(|x| x != parent && *x != doc.root() && doc.get(*x).is_some() && seen.insert(*x)).collect();
        if new == old {
            continue;
        }
        for x in &new {
            if doc.get(*x).and_then(|n| n.parent) != Some(*parent) {
                if let Some(from) = detach(doc, *x) {
                    t.parents.insert(from);
                    t.lost.insert(from);
                }
                if let Some(n) = doc.get_mut(*x) {
                    n.parent = Some(*parent);
                }
                t.nodes.insert(*x);
            }
        }
        if old.iter().any(|x| !seen.contains(x)) {
            t.lost.insert(*parent);
            unplaced.extend(old.into_iter().filter(|x| !seen.contains(x)));
        }
        if let Some(n) = doc.get_mut(*parent) {
            n.children = new;
        }
        t.parents.insert(*parent);
    }
    for x in unplaced {
        let placed = doc.get(x).and_then(|n| n.parent).and_then(|p| doc.get(p)).is_some_and(|p| p.children.contains(&x));
        if doc.get(x).is_some() && !placed {
            remove(doc, x, &mut t);
        }
    }
    t.data = apply_data(doc, &p.data, &pending.data);
    t.parents.retain(|p| doc.get(*p).is_some());
    t.lost.retain(|p| doc.get(*p).is_some());
    t.nodes.retain(|n| doc.get(*n).is_some());
    // The host's structure and this person's pending moves can be at odds (two people put
    // two frames inside each other at once): the host refuses the pending move, but this
    // copy cannot show both.
    if let Some(id) = t.nodes.iter().chain(&t.parents).find(|id| !rooted(doc, **id)) {
        return Err(format!("layer {id:?} would end up inside itself"));
    }
    Ok(t)
}

/// The highest session number any id in the `.rf` JSON `v` uses (ids are
/// `{"session": s, "seq": n}`), or the document's own.
pub fn max_session(v: &Value) -> u32 {
    let mut max = 0;
    let mut stack = vec![v];
    while let Some(v) = stack.pop() {
        match v {
            Value::Object(m) => {
                if let Some(s) = m.get("session").and_then(Value::as_u64) {
                    max = max.max(u32::try_from(s).unwrap_or(u32::MAX));
                }
                stack.extend(m.values());
            }
            Value::Array(a) => stack.extend(a),
            _ => {}
        }
    }
    max
}

#[cfg(test)]
#[path = "patch_tests.rs"]
mod tests;
