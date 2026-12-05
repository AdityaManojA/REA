//! Frame structure: clip content, constraints (children following a frame's resize) and
//! moving layers between frames when they are dropped.

use crate::{invertible, set_geometry, Editor, Geometry, Op, EPS, MIN_SIZE};
use kurbo::{Affine, Point, Rect, Shape, Size};
use rf_model::{local_path, Constraints, Document, NodeId, NodeKind, NodeProps, TextAutoResize, TextProps};
use rf_scene::{clipped_out, draw_order_in, is_artboard, is_page_or_root, world_transform};

/// (clip content, constraints, used as a mask)
pub(crate) type Structure = (bool, Constraints, bool);

pub(crate) fn set_structure(doc: &mut Document, id: NodeId, s: Structure) {
    if let Some(n) = doc.get_mut(id) {
        (n.clips_content, n.constraints, n.is_mask) = s;
    } else {
        debug_assert!(false, "history refers to a missing node");
    }
}

/// A rounded rectangle, or a frame (square until a radius is set).
pub(crate) fn has_corners(n: &rf_model::Node) -> bool {
    matches!(n.props, NodeProps::RoundedRect { .. }) || n.kind == NodeKind::Frame && n.props == NodeProps::None
}

/// A node's geometry (and a text node's props) before a frame resize moved it.
pub(crate) struct Saved {
    id: NodeId,
    geometry: Geometry,
    text: Option<TextProps>,
}

/// The state of every node inside `frame` (it excluded), for [`follow_resize`].
pub(crate) fn snapshot(doc: &Document, frame: NodeId) -> Vec<Saved> {
    let mut out = Vec::new();
    let mut stack = doc.children(frame).to_vec();
    while let Some(id) = stack.pop() {
        let Some(n) = doc.get(id) else { continue };
        let text = match &n.props {
            NodeProps::Text(p) => Some(p.clone()),
            _ => None,
        };
        out.push(Saved { id, geometry: (n.transform, n.size), text });
        stack.extend(n.children.iter().copied());
    }
    out
}

/// Puts every saved node back as it was.
pub(crate) fn restore_saved(doc: &mut Document, saved: &[Saved]) {
    for s in saved {
        set_geometry(doc, s.id, s.geometry);
        if let (Some(p), Some(n)) = (&s.text, doc.get_mut(s.id)) {
            n.props = NodeProps::Text(p.clone());
        }
    }
}

/// The undo ops for the saved nodes that changed since `snapshot`.
pub(crate) fn changed_ops(doc: &Document, saved: Vec<Saved>) -> Vec<Op> {
    let mut ops = Vec::new();
    for s in saved {
        let Some(n) = doc.get(s.id) else { continue };
        let new = (n.transform, n.size);
        if new != s.geometry {
            ops.push(Op::SetGeometry { node: s.id, old: s.geometry, new });
        }
        if let (Some(old), NodeProps::Text(p)) = (s.text, &n.props) {
            if *p != old {
                ops.push(Op::SetProps { node: s.id, old: NodeProps::Text(old), new: n.props.clone() });
            }
        }
    }
    ops
}

/// Moves and resizes the children of `frame` by their constraints for a resize of the frame
/// from `old` to its current size: through groups (which keep their own transform) and,
/// for nested frames whose size changes, into their children too. The children must be in
/// the state they had at size `old` (see `restore_saved`), so the result never drifts.
pub(crate) fn follow_resize(doc: &mut Document, frame: NodeId, old: Size) {
    let Some(new) = doc.get(frame).map(|n| n.size) else { return };
    if new == old {
        return;
    }
    // An auto-layout frame places the children in its flow itself; only the others follow.
    let layout = doc.get(frame).is_some_and(|n| n.layout.is_some());
    for c in doc.children(frame).to_vec() {
        if layout && doc.get(c).is_some_and(|n| n.visible && !n.item.absolute) {
            continue;
        }
        follow(doc, c, Affine::IDENTITY, old, new);
    }
}

/// `id` follows a frame resize from `old` to `new`; `to_frame` maps `id`'s parent's space
/// to the frame's.
fn follow(doc: &mut Document, id: NodeId, to_frame: Affine, old: Size, new: Size) {
    let Some(n) = doc.get(id) else { return };
    let w = to_frame * n.transform;
    if n.kind == NodeKind::Group {
        for c in n.children.clone() {
            follow(doc, c, w, old, new);
        }
        return;
    }
    if !invertible(to_frame) {
        return;
    }
    let (size, kind, c) = (n.size, n.kind, n.constraints);
    let is_line = matches!(n.props, NodeProps::Line);
    let b = w.transform_rect_bbox(Rect::from_origin_size(Point::ORIGIN, size));
    let (x0, x1) = c.horizontal.apply(b.x0, b.x1, old.width, new.width);
    let (y0, y1) = c.vertical.apply(b.y0, b.y1, old.height, new.height);
    // A side never shrinks below one unit (or its own length when shorter).
    let (bw, bh) = (b.width(), b.height());
    let (nw, nh) = ((x1 - x0).max(MIN_SIZE.min(bw)), (y1 - y0).max(MIN_SIZE.min(bh)));
    let (sx, sy) = (if bw > EPS { nw / bw } else { 1.0 }, if bh > EPS { nh / bh } else { 1.0 });
    let m = Affine::translate((x0, y0)) * Affine::scale_non_uniform(sx, sy) * Affine::translate((-b.x0, -b.y0));
    if m.as_coeffs().iter().zip(Affine::IDENTITY.as_coeffs()).all(|(a, b)| (a - b).abs() < EPS) {
        return;
    }
    let to_parent = to_frame.inverse();
    let k = w.as_coeffs();
    let axis_aligned = k[1].abs() < EPS && k[2].abs() < EPS;
    let resized = (sx - 1.0).abs() > EPS || (sy - 1.0).abs() > EPS;
    let geometry = if is_line {
        // Both ends follow; the line stays a plain segment.
        let a = to_parent * (m * (w * Point::ORIGIN));
        let e = to_parent * (m * (w * Point::new(size.width, 0.0)));
        let v = e - a;
        (Affine::translate(a.to_vec2()) * Affine::rotate(v.atan2()), Size::new(v.hypot(), 0.0))
    } else if axis_aligned && kind != NodeKind::Vector {
        // The box changes size; strokes, radii and glyphs are not scaled.
        let o = m * (w * Point::ORIGIN);
        let moved = Affine::new([k[0], k[1], k[2], k[3], o.x, o.y]);
        // Exact sizes from the new span (no rounding through the scale factor).
        let side = |n: f64, old: f64, sz: f64, k: f64| if old > EPS { n / k.abs() } else { sz };
        (to_parent * moved, Size::new(side(nw, bw, size.width, k[0]), side(nh, bh, size.height, k[3])))
    } else {
        (to_parent * m * w, size)
    };
    set_geometry(doc, id, geometry);
    if let Some(NodeProps::Text(p)) = doc.get_mut(id).map(|n| &mut n.props).filter(|_| resized) {
        // A text box resized by its frame keeps that size.
        p.auto_resize = TextAutoResize::Fixed;
    }
    if kind == NodeKind::Frame && geometry.1 != size {
        follow_resize(doc, id, size);
    }
}

impl Editor {
    /// Turns clip content of frame `id` on or off as one undo step. False (no step) when
    /// `id` is not a frame, nothing changes, or while busy.
    pub fn set_clips_content(&mut self, id: NodeId, on: bool) -> bool {
        let Some(n) = self.doc.get(id).filter(|n| n.kind == NodeKind::Frame) else { return false };
        let old = (n.clips_content, n.constraints, n.is_mask);
        self.set_structure(id, old, (on, old.1, old.2))
    }

    /// Sets the constraints of layer `id` (how it follows its parent frame's resize) as one
    /// undo step. False (no step) for the root, a page or an unknown id, when nothing changes,
    /// or while busy.
    pub fn set_constraints(&mut self, id: NodeId, constraints: Constraints) -> bool {
        if is_page_or_root(&self.doc, id) {
            return false;
        }
        let Some(n) = self.doc.get(id) else { return false };
        let old = (n.clips_content, n.constraints, n.is_mask);
        self.set_structure(id, old, (old.0, constraints, old.2))
    }

    pub(crate) fn set_structure(&mut self, id: NodeId, old: Structure, new: Structure) -> bool {
        if self.busy() || old == new {
            return false;
        }
        set_structure(&mut self.doc, id, new);
        let sel = self.selection.clone();
        self.commit(vec![Op::SetStructure { node: id, old, new }], sel.clone(), sel);
        true
    }

    /// The frame (or artboard) a layer dropped at `world` goes into: the front-most visible
    /// frame of the current page whose outline holds the point (and does not clip it away),
    /// leaving out `moving` and everything inside them; else the page.
    pub fn drop_parent_at(&self, world: Point, moving: &[NodeId]) -> NodeId {
        let doc = &self.doc;
        let inside_moving = |id: NodeId| {
            let mut cur = Some(id);
            while let Some(c) = cur {
                if moving.contains(&c) {
                    return true;
                }
                cur = doc.get(c).and_then(|n| n.parent);
            }
            false
        };
        draw_order_in(doc, self.page)
            .into_iter()
            .rev()
            .find(|id| {
                let Some(n) = doc.get(*id).filter(|n| matches!(n.kind, NodeKind::Frame | NodeKind::Section)) else { return false };
                let Some(w) = world_transform(doc, *id).filter(|w| invertible(*w)) else { return false };
                !inside_moving(*id) && !rf_model::in_instance(doc, *id) && local_path(n).contains(w.inverse() * world) && !clipped_out(doc, *id, world)
            })
            .unwrap_or(self.page)
    }

    /// Ops moving each of `ids` (just dragged, released at `world`) into the frame under the
    /// pointer, or out to the page, keeping their place on screen; on top of the new parent.
    /// A layer stays when its nearest frame (or page) is already that one, so layers in a
    /// group stay in it while dropped inside the group's frame. Artboards are never moved.
    pub(crate) fn drop_ops(&mut self, ids: &[NodeId], world: Point) -> Vec<Op> {
        let target = self.drop_parent_at(world, ids);
        let mut ops = Vec::new();
        for &id in ids {
            // Artboards stay on the page; a frame artboard may also go into a section.
            let kind = self.doc.get(id).map(|n| n.kind);
            let target_kind = self.doc.get(target).map(|n| n.kind);
            if is_artboard(&self.doc, id) && (kind != Some(NodeKind::Frame) || target_kind == Some(NodeKind::Frame)) {
                continue;
            }
            let mut container = self.doc.get(id).and_then(|n| n.parent);
            while let Some(c) = container.filter(|c| !is_page_or_root(&self.doc, *c) && self.doc.get(*c).is_some_and(|n| !matches!(n.kind, NodeKind::Frame | NodeKind::Section))) {
                container = self.doc.get(c).and_then(|n| n.parent);
            }
            if container == Some(target) {
                continue;
            }
            let index = self.doc.children(target).len();
            ops.extend(self.reparent_ops(id, target, index).unwrap_or_default());
        }
        ops
    }

    /// Moves `id` (with its subtree) to child `index` of `parent` keeping its world position
    /// and returns the undo ops, without committing them. `None` (nothing changed) when `id`
    /// is the root, a page or unknown, `parent` is the root, unknown, inside `id` or not
    /// invertible, `index` is out of range, or the place is the same.
    pub(crate) fn reparent_ops(&mut self, id: NodeId, parent: NodeId, index: usize) -> Option<Vec<Op>> {
        if is_page_or_root(&self.doc, id) || parent == self.doc.root() || self.doc.get(parent).is_none() {
            return None;
        }
        let old_parent = self.doc.get(id)?.parent?;
        // A section stays on a page.
        if self.doc.get(id)?.kind == NodeKind::Section && !self.doc.is_page(parent) {
            return None;
        }
        let mut cur = Some(parent);
        while let Some(c) = cur {
            if c == id {
                return None;
            }
            cur = self.doc.get(c).and_then(|n| n.parent);
        }
        let old_index = self.doc.children(old_parent).iter().position(|c| *c == id)?;
        let len = self.doc.children(parent).len() - usize::from(parent == old_parent);
        if index > len || (parent == old_parent && index == old_index) {
            return None;
        }
        let world = world_transform(&self.doc, id)?;
        let parent_world = world_transform(&self.doc, parent).filter(|a| invertible(*a))?;
        let removed = self.doc.remove(id).ok()?;
        let mut moved = removed.clone();
        moved[0].parent = Some(parent);
        moved[0].transform = parent_world.inverse() * world;
        if self.doc.restore(moved.clone(), index).is_err() {
            crate::restore(&mut self.doc, &removed, old_index);
            return None;
        }
        Some(vec![Op::Remove { nodes: removed, index: old_index }, Op::Insert { nodes: moved, index }])
    }
}
