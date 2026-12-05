//! Arranging commands: align, distribute, flip, stacking order, group / ungroup, and the
//! clipboard's copy and paste. Each mutating command is one undo step and works on the
//! top-level selection (a node whose ancestor is also selected moves with that ancestor).

use std::collections::{BTreeMap, HashMap};
use std::fmt;

use kurbo::{Affine, Point, Rect, Vec2};
use rf_model::{ComponentLink, Document, NewNode, Node, NodeId, NodeKind, NodeProps};
use rf_scene::{is_artboard, is_page_or_root, node_bounds, world_transform};

use crate::{invertible, numbered_suffix, subtree, Editor, Op, EPS};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AlignMode {
    Left,
    /// Horizontal centres.
    HCenter,
    Right,
    Top,
    /// Vertical middles.
    VMiddle,
    Bottom,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Axis {
    Horizontal,
    Vertical,
}

/// Stacking moves within the parent.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ZOrder {
    /// One step towards the front.
    Forward,
    /// One step towards the back.
    Backward,
    Front,
    Back,
}

/// Why `group_selection` refused.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum GroupError {
    NothingSelected,
    DifferentParents,
    Artboards,
    /// A drag or text edit is in progress, or the parent cannot be inverted.
    Unavailable,
}

impl fmt::Display for GroupError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            GroupError::NothingSelected => "Nothing to group",
            GroupError::DifferentParents => "Can only group layers that share a parent",
            GroupError::Artboards => "Artboards cannot be grouped",
            GroupError::Unavailable => "Cannot group right now",
        })
    }
}

/// Original id -> id of its copy, for the nodes copied by `clone_tree` calls.
pub(crate) type IdMap = BTreeMap<NodeId, NodeId>;

/// Copies `src_id`'s subtree from `src` into `dst` (see `clone_tree`).
pub(crate) fn clone_into(dst: &mut Document, src: &Document, src_id: NodeId, parent: NodeId, index: usize, top: Affine, map: &mut IdMap) -> Option<NodeId> {
    clone_tree(dst, &subtree(src, src_id), parent, index, top, map)
}

/// Copies the subtree `nodes` (root first, as `subtree` lists it) into `dst` as child
/// `index` of `parent`: every field, fresh ids; the copy's root gets transform `top`. Records
/// each copy in `map`; references between nodes are not changed here (see `retarget`).
pub(crate) fn clone_tree(dst: &mut Document, nodes: &[Node], parent: NodeId, index: usize, top: Affine, map: &mut IdMap) -> Option<NodeId> {
    let by_id: HashMap<NodeId, &Node> = nodes.iter().map(|n| (n.id, n)).collect();
    copy_node(dst, &by_id, nodes.first()?.id, parent, index, Some(top), map)
}

fn copy_node(dst: &mut Document, src: &HashMap<NodeId, &Node>, src_id: NodeId, parent: NodeId, index: usize, top: Option<Affine>, map: &mut IdMap) -> Option<NodeId> {
    let n = *src.get(&src_id)?;
    let id = dst.insert(parent, index, NewNode::new(n.kind, n.name.clone(), n.size)).ok()?;
    if let Some(c) = dst.get_mut(id) {
        *c = Node { id, parent: Some(parent), children: Vec::new(), transform: top.unwrap_or(n.transform), ..n.clone() };
    }
    map.insert(src_id, id);
    for (i, child) in n.children.iter().enumerate() {
        // Cannot fail for a valid source; a lost child would still be recorded consistently.
        let _ = copy_node(dst, src, *child, id, i, None, map);
    }
    Some(id)
}

/// In the copies listed in `map`, component links, origins and prototype destinations that
/// point at a copied node point at its copy instead (others are left as they are).
pub(crate) fn retarget(dst: &mut Document, map: &IdMap) {
    for copy in map.values() {
        let Some(n) = dst.get_mut(*copy) else { continue };
        if let Some(ComponentLink::Instance { main }) = &mut n.link {
            if let Some(m) = map.get(main) {
                *main = *m;
            }
        }
        if let Some(o) = n.origin.as_mut() {
            if let Some(m) = map.get(o) {
                *o = *m;
            }
        }
        crate::prototype::retarget(n, map);
    }
}

/// The images used by the nodes of `doc`'s tree, each once.
pub(crate) fn image_refs(doc: &Document) -> Vec<rf_model::ImageId> {
    let mut out = Vec::new();
    let mut stack = vec![doc.root()];
    while let Some(id) = stack.pop() {
        if let Some(n) = doc.get(id) {
            out.extend(n.image_refs().cloned());
            stack.extend(n.children.iter().copied());
        }
    }
    out.sort();
    out.dedup();
    out
}

/// Adds to `dst` each of the images `want` that it lacks, from `src`. False (and `dst`'s
/// images unchanged) when one is missing from `src` or they would not fit.
pub(crate) fn copy_images(dst: &mut Document, src: &Document, want: Vec<rf_model::ImageId>) -> bool {
    let want: Vec<_> = want.into_iter().filter(|i| dst.image(i).is_none()).collect();
    let Some(blobs) = want.iter().map(|i| src.image(i).cloned()).collect::<Option<Vec<_>>>() else { return false };
    let extra: u64 = blobs.iter().map(rf_model::ImageBlob::decoded_bytes).sum();
    if rf_model::decoded_total(dst.images()) + extra > rf_model::MAX_DECODED_BYTES {
        return false;
    }
    blobs.into_iter().all(|b| dst.add_image(b).is_ok())
}

/// Child indices from the root down to `id`: sorts nodes in document (back to front) order.
fn path(doc: &Document, id: NodeId) -> Vec<usize> {
    let mut out = Vec::new();
    let mut cur = id;
    while let Some(p) = doc.get(cur).and_then(|n| n.parent) {
        out.push(doc.children(p).iter().position(|c| *c == cur).unwrap_or(0));
        cur = p;
    }
    out.reverse();
    out
}

impl Editor {
    /// Moves `id` by `d` in world space; applied, returned as an op. None when `d` is
    /// negligible or the parent cannot be inverted.
    fn translate_world(&mut self, id: NodeId, d: Vec2) -> Option<Op> {
        if d.hypot() < EPS {
            return None;
        }
        let n = self.doc.get(id)?;
        let parent_world = world_transform(&self.doc, n.parent?).filter(|a| invertible(*a))?;
        let world = parent_world * n.transform;
        let old = (n.transform, n.size);
        let new = (parent_world.inverse() * Affine::translate(d) * world, n.size);
        crate::set_geometry(&mut self.doc, id, new);
        Some(Op::SetGeometry { node: id, old, new })
    }

    /// Moves `id` (with its subtree) to child `index` of `parent` with local transform
    /// `local`; applied, returned as a remove and an insert op.
    pub(crate) fn relocate(&mut self, id: NodeId, parent: NodeId, index: usize, local: Affine) -> Vec<Op> {
        let Some(old_parent) = self.doc.get(id).and_then(|n| n.parent) else { return Vec::new() };
        let Some(old_index) = self.doc.children(old_parent).iter().position(|c| *c == id) else { return Vec::new() };
        let Ok(removed) = self.doc.remove(id) else { return Vec::new() };
        let mut moved = removed.clone();
        moved[0].parent = Some(parent);
        moved[0].transform = local;
        if self.doc.restore(moved.clone(), index).is_err() {
            crate::restore(&mut self.doc, &removed, old_index);
            return Vec::new();
        }
        vec![Op::Remove { nodes: removed, index: old_index }, Op::Insert { nodes: moved, index }]
    }

    /// Commits `ops` keeping the selection; true when there were any.
    fn commit_same_selection(&mut self, ops: Vec<Op>) -> bool {
        let changed = !ops.is_empty();
        let sel = self.selection.clone();
        self.commit(ops, sel.clone(), sel);
        changed
    }

    /// The box `align` aligns to: the parent container's bounds for one node (none at the
    /// page), else the union of the selection.
    fn align_target(&self, ids: &[NodeId]) -> Option<Rect> {
        match ids {
            [] => None,
            [one] => {
                let parent = self.doc.get(*one)?.parent.filter(|p| !is_page_or_root(&self.doc, *p))?;
                node_bounds(&self.doc, parent)
            }
            _ => ids.iter().filter_map(|id| node_bounds(&self.doc, *id)).reduce(|a, b| a.union(b)),
        }
    }

    /// True when `align` can do something: two or more top-level selected nodes, or one
    /// inside a container (artboard, frame or group).
    pub fn can_align(&self) -> bool {
        !self.busy() && self.align_target(&self.top_level_selection()).is_some()
    }

    /// True when `distribute` can do something: three or more top-level selected nodes.
    pub fn can_distribute(&self) -> bool {
        !self.busy() && self.top_level_selection().len() >= 3
    }

    /// Aligns the selection's world bounds: one node to its parent container, several to
    /// their union. One undo step; false when nothing moved.
    pub fn align(&mut self, mode: AlignMode) -> bool {
        if self.busy() {
            return false;
        }
        let ids = self.top_level_selection();
        let Some(t) = self.align_target(&ids) else { return false };
        let mut ops = Vec::new();
        for id in ids {
            let Some(b) = node_bounds(&self.doc, id) else { continue };
            let d = match mode {
                AlignMode::Left => Vec2::new(t.x0 - b.x0, 0.0),
                AlignMode::HCenter => Vec2::new(t.center().x - b.center().x, 0.0),
                AlignMode::Right => Vec2::new(t.x1 - b.x1, 0.0),
                AlignMode::Top => Vec2::new(0.0, t.y0 - b.y0),
                AlignMode::VMiddle => Vec2::new(0.0, t.center().y - b.center().y),
                AlignMode::Bottom => Vec2::new(0.0, t.y1 - b.y1),
            };
            ops.extend(self.translate_world(id, d));
        }
        self.commit_same_selection(ops)
    }

    /// Spaces three or more nodes evenly along `axis` between the outermost edges of their
    /// world bounds (ordered by centre). One undo step; false when nothing moved.
    pub fn distribute(&mut self, axis: Axis) -> bool {
        if !self.can_distribute() {
            return false;
        }
        let along = |r: Rect| match axis {
            Axis::Horizontal => (r.x0, r.x1),
            Axis::Vertical => (r.y0, r.y1),
        };
        let mut boxes: Vec<(NodeId, f64, f64)> = self
            .top_level_selection()
            .into_iter()
            .filter_map(|id| node_bounds(&self.doc, id).map(|b| (id, along(b).0, along(b).1)))
            .collect();
        if boxes.len() < 3 {
            return false;
        }
        boxes.sort_by(|a, b| (a.1 + a.2).total_cmp(&(b.1 + b.2)));
        let lo = boxes.iter().map(|b| b.1).fold(f64::INFINITY, f64::min);
        let hi = boxes.iter().map(|b| b.2).fold(f64::NEG_INFINITY, f64::max);
        let total: f64 = boxes.iter().map(|b| b.2 - b.1).sum();
        let gap = (hi - lo - total) / (boxes.len() - 1) as f64;
        let mut at = lo;
        let mut ops = Vec::new();
        for (id, a, b) in boxes {
            let d = at - a;
            at += b - a + gap;
            let v = match axis {
                Axis::Horizontal => Vec2::new(d, 0.0),
                Axis::Vertical => Vec2::new(0.0, d),
            };
            ops.extend(self.translate_world(id, v));
        }
        self.commit_same_selection(ops)
    }

    /// Mirrors the selection about the centre of its bounds (`Horizontal` = left/right).
    /// Text is never mirrored: a text node, also one inside a flipped group, only moves to
    /// its mirrored place. One undo step; false when nothing changed.
    pub fn flip(&mut self, axis: Axis) -> bool {
        if self.busy() {
            return false;
        }
        let Some(c) = self.selection_bounds().map(|b| b.center().to_vec2()) else { return false };
        let (sx, sy) = match axis {
            Axis::Horizontal => (-1.0, 1.0),
            Axis::Vertical => (1.0, -1.0),
        };
        let m = Affine::translate(c) * Affine::scale_non_uniform(sx, sy) * Affine::translate(-c);
        let is_text = |doc: &Document, id: NodeId| doc.get(id).is_some_and(|n| matches!(n.props, NodeProps::Text(_)));
        let mut ops = Vec::new();
        for id in self.top_level_selection() {
            let Some(n) = self.doc.get(id) else { continue };
            let Some(parent_world) = n.parent.and_then(|p| world_transform(&self.doc, p)).filter(|a| invertible(*a)) else {
                continue;
            };
            // Text nodes in the subtree: (id, world transform and bounds centre before).
            let texts: Vec<(NodeId, Affine, Point)> = subtree(&self.doc, id)
                .iter()
                .filter(|t| is_text(&self.doc, t.id))
                .filter_map(|t| Some((t.id, world_transform(&self.doc, t.id)?, node_bounds(&self.doc, t.id)?.center())))
                .collect();
            if !is_text(&self.doc, id) {
                let old = (n.transform, n.size);
                let new = (parent_world.inverse() * m * parent_world * n.transform, n.size);
                crate::set_geometry(&mut self.doc, id, new);
                ops.push(Op::SetGeometry { node: id, old, new });
            }
            // Parents are final now (text has no children): place each text unmirrored.
            for (t, world, centre) in texts {
                let Some(tn) = self.doc.get(t) else { continue };
                let Some(pw) = tn.parent.and_then(|p| world_transform(&self.doc, p)).filter(|a| invertible(*a)) else { continue };
                let old = (tn.transform, tn.size);
                let new = (pw.inverse() * Affine::translate(m * centre - centre) * world, tn.size);
                if new != old {
                    crate::set_geometry(&mut self.doc, t, new);
                    ops.push(Op::SetGeometry { node: t, old, new });
                }
            }
        }
        self.commit_same_selection(ops)
    }

    /// Restacks the selected nodes within each parent, keeping their order among
    /// themselves. One undo step; false when nothing moved.
    pub fn reorder(&mut self, z: ZOrder) -> bool {
        if self.busy() {
            return false;
        }
        let ids = self.top_level_selection();
        let mut parents: Vec<NodeId> = ids.iter().filter_map(|id| self.doc.get(*id)?.parent).collect();
        parents.sort();
        parents.dedup();
        let mut ops = Vec::new();
        for p in parents {
            let order = self.doc.children(p).to_vec();
            let sel = |id: &NodeId| ids.contains(id);
            let mut target = order.clone();
            match z {
                ZOrder::Forward => {
                    for i in (0..target.len().saturating_sub(1)).rev() {
                        if sel(&target[i]) && !sel(&target[i + 1]) {
                            target.swap(i, i + 1);
                        }
                    }
                }
                ZOrder::Backward => {
                    for i in 1..target.len() {
                        if sel(&target[i]) && !sel(&target[i - 1]) {
                            target.swap(i, i - 1);
                        }
                    }
                }
                ZOrder::Front => target.sort_by_key(sel),
                ZOrder::Back => target.sort_by_key(|id| !sel(id)),
            }
            for (i, id) in target.iter().enumerate() {
                if self.doc.children(p).get(i) != Some(id) {
                    let local = self.doc.get(*id).map_or(Affine::IDENTITY, |n| n.transform);
                    ops.extend(self.relocate(*id, p, i, local));
                }
            }
        }
        self.commit_same_selection(ops)
    }

    /// Wraps the selected nodes (all with the same parent, no artboards) in a new group just
    /// where the front-most of them was; world positions are kept; the group is selected.
    /// One undo step.
    pub fn group_selection(&mut self) -> Result<NodeId, GroupError> {
        if self.busy() {
            return Err(GroupError::Unavailable);
        }
        let mut ids = self.top_level_selection();
        let parent = match ids.first().and_then(|id| self.doc.get(*id)?.parent) {
            None => return Err(GroupError::NothingSelected),
            Some(p) if ids.iter().all(|id| self.doc.get(*id).and_then(|n| n.parent) == Some(p)) => p,
            Some(_) => return Err(GroupError::DifferentParents),
        };
        if ids.iter().any(|id| is_artboard(&self.doc, *id)) {
            return Err(GroupError::Artboards);
        }
        let pw = world_transform(&self.doc, parent).filter(|a| invertible(*a)).ok_or(GroupError::Unavailable)?;
        let pos = |id: &NodeId| self.doc.children(parent).iter().position(|c| c == id).unwrap_or(0);
        ids.sort_by_key(pos);
        let top = ids.iter().map(pos).max().unwrap_or(0);
        // The group's box: the children's bounds in the parent's space.
        let local = ids
            .iter()
            .filter_map(|id| node_bounds(&self.doc, *id))
            .map(|b| pw.inverse().transform_rect_bbox(b))
            .reduce(|a, b| a.union(b))
            .unwrap_or_default();
        let mut new = NewNode::new(NodeKind::Group, self.next_default_name("Group"), local.size());
        new.transform = Affine::translate(local.origin().to_vec2());
        let group = self.doc.insert(parent, top + 1, new).map_err(|_| GroupError::Unavailable)?;
        let mut ops = vec![Op::Insert { nodes: subtree(&self.doc, group), index: top + 1 }];
        let shift = Affine::translate(-local.origin().to_vec2());
        for (k, id) in ids.iter().enumerate() {
            let t = self.doc.get(*id).map_or(Affine::IDENTITY, |n| n.transform);
            ops.extend(self.relocate(*id, group, k, shift * t));
        }
        let before = std::mem::replace(&mut self.selection, vec![group]);
        self.commit(ops, before, vec![group]);
        Ok(group)
    }

    /// Dissolves every selected group into its parent, children in its place with their world
    /// transforms kept; they join the selection. One undo step; false when no group was
    /// selected.
    pub fn ungroup_selection(&mut self) -> bool {
        if self.busy() {
            return false;
        }
        let (mut ops, mut after, mut dissolved) = (Vec::new(), Vec::new(), false);
        for id in self.top_level_selection() {
            let Some(g) = self.doc.get(id).filter(|n| n.kind == NodeKind::Group).cloned() else {
                after.push(id);
                continue;
            };
            let Some(parent) = g.parent else { continue };
            let Some(index) = self.doc.children(parent).iter().position(|c| *c == id) else { continue };
            for (k, c) in g.children.iter().enumerate() {
                let t = self.doc.get(*c).map_or(Affine::IDENTITY, |n| n.transform);
                ops.extend(self.relocate(*c, parent, index + 1 + k, g.transform * t));
                after.push(*c);
            }
            if let Ok(nodes) = self.doc.remove(id) {
                ops.push(Op::Remove { nodes, index });
                dissolved = true;
            }
        }
        if !dissolved {
            return false;
        }
        let before = std::mem::replace(&mut self.selection, after.clone());
        self.commit(ops, before, after);
        true
    }

    /// The top-level selected subtrees as a clipboard document: copies (fresh ids) on its
    /// only page in document order, each top node with its world transform. None when nothing is
    /// selected.
    pub fn copy_selection(&self) -> Option<Document> {
        let mut ids = self.top_level_selection();
        if ids.is_empty() {
            return None;
        }
        ids.sort_by_cached_key(|id| path(&self.doc, *id));
        let mut clip = Document::new(0);
        let root = clip.first_page();
        let mut map = IdMap::new();
        for id in ids {
            let world = world_transform(&self.doc, id)?;
            let index = clip.children(root).len();
            clone_into(&mut clip, &self.doc, id, root, index, world, &mut map)?;
        }
        retarget(&mut clip, &map);
        *clip.data_mut() = crate::refs::used_data(&self.doc, &clip);
        let used = image_refs(&clip);
        copy_images(&mut clip, &self.doc, used).then_some(clip)
    }

    /// `copy_selection`, then deletes the selection (one undo step).
    pub fn cut_selection(&mut self) -> Option<Document> {
        if self.busy() {
            return None;
        }
        let clip = self.copy_selection()?;
        self.delete_selection();
        Some(clip)
    }

    /// Pastes the subtrees on `clip`'s first page (top nodes in world space, as from
    /// `copy_selection` or a validated clipboard) moved by `world_delta`, on top of the
    /// current page's artboard under the centre of where they land (else the current page). Fresh ids;
    /// default-numbered names get the next free number. One undo step; the pasted nodes are
    /// selected and returned (empty when nothing was pasted).
    pub fn paste(&mut self, clip: &Document, world_delta: Vec2) -> Vec<NodeId> {
        if self.busy() || !(world_delta.x.is_finite() && world_delta.y.is_finite()) {
            return Vec::new();
        }
        let tops = clip.children(clip.first_page()).to_vec();
        let Some(b) = tops.iter().filter_map(|id| node_bounds(clip, *id)).reduce(|a, b| a.union(b)) else {
            return Vec::new();
        };
        // The images first: content-addressed, outside history (undo keeps them).
        if !copy_images(&mut self.doc, clip, image_refs(clip)) {
            return Vec::new();
        }
        // A section only goes on the page.
        let parent = if tops.iter().any(|t| clip.get(*t).is_some_and(|n| n.kind == NodeKind::Section)) { self.page } else { self.drop_target(b.center() + world_delta) };
        let Some(pw) = world_transform(&self.doc, parent).filter(|a| invertible(*a)) else { return Vec::new() };
        let (mut placed, mut pasted, mut map) = (Vec::new(), Vec::new(), IdMap::new());
        for top in tops {
            let Some(world) = world_transform(clip, top) else { continue };
            let renamed = clip.get(top).and_then(|n| {
                let base = n.name.rsplit_once(' ')?.0;
                numbered_suffix(&n.name, base).map(|_| self.next_default_name(base))
            });
            let index = self.doc.children(parent).len();
            let local = pw.inverse() * Affine::translate(world_delta) * world;
            let Some(id) = clone_into(&mut self.doc, clip, top, parent, index, local, &mut map) else { continue };
            if let (Some(name), Some(n)) = (renamed, self.doc.get_mut(id)) {
                n.name = name;
            }
            placed.push(index);
            pasted.push(id);
        }
        retarget(&mut self.doc, &map);
        // Styles, variables and component links resolved against this document.
        let mut ops: Vec<Op> = crate::refs::resolve_paste(&mut self.doc, clip, &map).into_iter().collect();
        ops.extend(pasted.iter().zip(placed).map(|(id, index)| Op::Insert { nodes: subtree(&self.doc, *id), index }));
        let before = std::mem::replace(&mut self.selection, pasted.clone());
        self.commit(ops, before, pasted.clone());
        pasted
    }
}

#[cfg(test)]
mod tests;
