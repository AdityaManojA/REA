//! Editing layer: selection, interactive drags, one-shot commands and undo/redo.
//!
//! While a drag is in progress every other mutating call (selection, commands, undo/redo)
//! is ignored, so the drag always finishes against the state it started from.

use kurbo::{Affine, Point, Rect, Size, Vec2};
use rf_model::{Color, Document, NewNode, Node, NodeId, NodeKind, Paint, Stroke};
use rf_scene::{draw_order, hit_test, world_bounds, world_transform};

const MIN_SIZE: f64 = 1.0;
const EPS: f64 = 1e-9;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Handle {
    TopLeft,
    Top,
    TopRight,
    Right,
    BottomRight,
    Bottom,
    BottomLeft,
    Left,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ShapeKind {
    Rectangle,
    Ellipse,
    Line,
}

/// The eight handles of a selection box, in clockwise order from the top-left corner.
pub fn handle_positions(bounds: Rect) -> [(Handle, Point); 8] {
    let (x0, y0, x1, y1) = (bounds.x0, bounds.y0, bounds.x1, bounds.y1);
    let (mx, my) = ((x0 + x1) / 2.0, (y0 + y1) / 2.0);
    [
        (Handle::TopLeft, Point::new(x0, y0)),
        (Handle::Top, Point::new(mx, y0)),
        (Handle::TopRight, Point::new(x1, y0)),
        (Handle::Right, Point::new(x1, my)),
        (Handle::BottomRight, Point::new(x1, y1)),
        (Handle::Bottom, Point::new(mx, y1)),
        (Handle::BottomLeft, Point::new(x0, y1)),
        (Handle::Left, Point::new(x0, my)),
    ]
}

/// The handle closest to `world` within `tolerance` (world units), if any.
pub fn handle_at(bounds: Rect, world: Point, tolerance: f64) -> Option<Handle> {
    let tol = if tolerance.is_finite() { tolerance.max(0.0) } else { 0.0 };
    handle_positions(bounds)
        .into_iter()
        .map(|(h, p)| (h, (p - world).hypot()))
        .filter(|(_, d)| *d <= tol)
        .min_by(|a, b| a.1.total_cmp(&b.1))
        .map(|(h, _)| h)
}

type Geometry = (Affine, Size);
type PaintState = (Vec<Paint>, Vec<Stroke>);

enum Op {
    SetGeometry { node: NodeId, old: Geometry, new: Geometry },
    SetPaint { node: NodeId, old: PaintState, new: PaintState },
    /// `nodes` is a whole subtree (root first) as returned by `Document::remove`.
    Insert { nodes: Vec<Node>, index: usize },
    Remove { nodes: Vec<Node>, index: usize },
}

impl Op {
    fn apply(&self, doc: &mut Document) {
        match self {
            Op::SetGeometry { node, new, .. } => set_geometry(doc, *node, *new),
            Op::SetPaint { node, new, .. } => set_paint(doc, *node, new),
            Op::Insert { nodes, index } => restore(doc, nodes, *index),
            Op::Remove { nodes, .. } => remove(doc, nodes[0].id),
        }
    }

    fn revert(&self, doc: &mut Document) {
        match self {
            Op::SetGeometry { node, old, .. } => set_geometry(doc, *node, *old),
            Op::SetPaint { node, old, .. } => set_paint(doc, *node, old),
            Op::Insert { nodes, .. } => remove(doc, nodes[0].id),
            Op::Remove { nodes, index } => restore(doc, nodes, *index),
        }
    }
}

fn set_geometry(doc: &mut Document, id: NodeId, g: Geometry) {
    if let Some(n) = doc.get_mut(id) {
        n.transform = g.0;
        n.size = g.1;
    } else {
        debug_assert!(false, "history refers to a missing node");
    }
}

fn set_paint(doc: &mut Document, id: NodeId, p: &PaintState) {
    if let Some(n) = doc.get_mut(id) {
        n.fills = p.0.clone();
        n.strokes = p.1.clone();
    } else {
        debug_assert!(false, "history refers to a missing node");
    }
}

fn restore(doc: &mut Document, nodes: &[Node], index: usize) {
    let r = doc.restore(nodes.to_vec(), index);
    debug_assert!(r.is_ok(), "history restore failed: {r:?}");
}

fn remove(doc: &mut Document, id: NodeId) {
    let r = doc.remove(id);
    debug_assert!(r.is_ok(), "history remove failed: {r:?}");
}

struct Step {
    ops: Vec<Op>,
    selection_before: Vec<NodeId>,
    selection_after: Vec<NodeId>,
}

#[derive(Clone, Copy)]
enum DragKind {
    Move,
    Resize(Handle),
}

struct DragTarget {
    id: NodeId,
    /// World transform of the node's parent at drag start (invertible).
    parent_world: Affine,
    orig: Geometry,
}

struct Drag {
    kind: DragKind,
    targets: Vec<DragTarget>,
    /// Selection bounds at drag start.
    bounds: Rect,
    /// Exactly one node is selected, so resizing may change its size instead of its transform.
    single: bool,
}

pub struct Editor {
    doc: Document,
    selection: Vec<NodeId>,
    undo: Vec<Step>,
    redo: Vec<Step>,
    drag: Option<Drag>,
}

fn invertible(a: Affine) -> bool {
    let d = a.determinant();
    d.is_finite() && d.abs() > EPS
}

/// Scale factor and fixed anchor coordinate for one axis of a resize.
/// `dir` is -1 when the low edge moves, 1 when the high edge moves, 0 when the axis is untouched.
fn axis_scale(dir: i8, lo: f64, hi: f64, delta: f64) -> (f64, f64) {
    let len = hi - lo;
    if dir == 0 || len < EPS {
        return (1.0, lo);
    }
    let (new_len, anchor) = if dir > 0 { (len + delta, lo) } else { (len - delta, hi) };
    (new_len.max(MIN_SIZE) / len, anchor)
}

/// The scale-about-anchor affine for dragging `handle` by `delta`, with its x/y factors.
fn resize_affine(handle: Handle, b: Rect, delta: Vec2) -> (Affine, f64, f64) {
    let (hx, hy) = match handle {
        Handle::TopLeft => (-1, -1),
        Handle::Top => (0, -1),
        Handle::TopRight => (1, -1),
        Handle::Right => (1, 0),
        Handle::BottomRight => (1, 1),
        Handle::Bottom => (0, 1),
        Handle::BottomLeft => (-1, 1),
        Handle::Left => (-1, 0),
    };
    let (sx, ax) = axis_scale(hx, b.x0, b.x1, delta.x);
    let (sy, ay) = axis_scale(hy, b.y0, b.y1, delta.y);
    let anchor = Vec2::new(ax, ay);
    let s = Affine::translate(anchor) * Affine::scale_non_uniform(sx, sy) * Affine::translate(-anchor);
    (s, sx, sy)
}

impl Editor {
    pub fn new(doc: Document) -> Self {
        Editor { doc, selection: Vec::new(), undo: Vec::new(), redo: Vec::new(), drag: None }
    }

    pub fn doc(&self) -> &Document {
        &self.doc
    }

    pub fn selection(&self) -> &[NodeId] {
        &self.selection
    }

    /// Union of the world bounds of the selected nodes.
    pub fn selection_bounds(&self) -> Option<Rect> {
        self.selection
            .iter()
            .filter_map(|id| world_bounds(&self.doc, *id))
            .reduce(|a, b| a.union(b))
    }

    // ---- selection ----

    pub fn click(&mut self, world: Point, tolerance: f64, additive: bool) {
        if self.drag.is_some() {
            return;
        }
        match hit_test(&self.doc, world, tolerance) {
            Some(id) if additive => {
                if let Some(i) = self.selection.iter().position(|s| *s == id) {
                    self.selection.remove(i);
                } else {
                    self.selection.push(id);
                }
            }
            Some(id) => self.selection = vec![id],
            None if additive => {}
            None => self.selection.clear(),
        }
    }

    /// Selects every visible, unlocked node whose world bounds touch `world`.
    pub fn select_in_rect(&mut self, world: Rect, additive: bool) {
        if self.drag.is_some() {
            return;
        }
        let r = world.abs();
        let hits: Vec<NodeId> = draw_order(&self.doc)
            .into_iter()
            .filter(|id| self.doc.get(*id).is_some_and(|n| !n.locked))
            .filter(|id| {
                world_bounds(&self.doc, *id).is_some_and(|b| {
                    b.x0 <= r.x1 && r.x0 <= b.x1 && b.y0 <= r.y1 && r.y0 <= b.y1
                })
            })
            .collect();
        if additive {
            for id in hits {
                if !self.selection.contains(&id) {
                    self.selection.push(id);
                }
            }
        } else {
            self.selection = hits;
        }
    }

    pub fn clear_selection(&mut self) {
        if self.drag.is_none() {
            self.selection.clear();
        }
    }

    /// Selected nodes that have no selected ancestor; never the root.
    fn top_level_selection(&self) -> Vec<NodeId> {
        let root = self.doc.root();
        self.selection
            .iter()
            .copied()
            .filter(|id| *id != root && self.doc.get(*id).is_some())
            .filter(|id| {
                let mut cur = self.doc.get(*id).and_then(|n| n.parent);
                while let Some(p) = cur {
                    if self.selection.contains(&p) {
                        return false;
                    }
                    cur = self.doc.get(p).and_then(|n| n.parent);
                }
                true
            })
            .collect()
    }

    // ---- drags ----

    pub fn begin_move(&mut self) {
        self.begin(DragKind::Move);
    }

    pub fn begin_resize(&mut self, handle: Handle) {
        self.begin(DragKind::Resize(handle));
    }

    fn begin(&mut self, kind: DragKind) {
        if self.drag.is_some() {
            return;
        }
        let Some(bounds) = self.selection_bounds() else { return };
        let mut targets = Vec::new();
        for id in self.top_level_selection() {
            let Some(n) = self.doc.get(id) else { continue };
            let Some(parent_world) = n.parent.and_then(|p| world_transform(&self.doc, p)) else {
                continue;
            };
            if invertible(parent_world) {
                targets.push(DragTarget { id, parent_world, orig: (n.transform, n.size) });
            }
        }
        if targets.is_empty() {
            return;
        }
        let single = self.selection.len() == 1 && targets.len() == 1;
        self.drag = Some(Drag { kind, targets, bounds, single });
    }

    /// `delta` is the total world-space movement since `begin_*`.
    pub fn update_drag(&mut self, world_delta_from_start: Vec2) {
        let delta = world_delta_from_start;
        if !delta.x.is_finite() || !delta.y.is_finite() {
            return;
        }
        let Some(drag) = self.drag.as_ref() else { return };
        let resize = match drag.kind {
            DragKind::Move => None,
            DragKind::Resize(h) => Some(resize_affine(h, drag.bounds, delta)),
        };
        for t in &drag.targets {
            let (transform, size) = t.orig;
            let world = t.parent_world * transform;
            let to_local = t.parent_world.inverse();
            let geometry = match resize {
                None => (to_local * Affine::translate(delta) * world, size),
                Some((s, sx, sy)) => {
                    let single_node = drag.single
                        && self.doc.get(t.id).is_some_and(|n| n.kind != NodeKind::Vector);
                    let c = world.as_coeffs();
                    let axis_aligned =
                        c[1].abs() < EPS && c[2].abs() < EPS && c[0].abs() > EPS && c[3].abs() > EPS;
                    if single_node && axis_aligned {
                        // Keep the linear part (so strokes and radii are not scaled); scale
                        // the size and move the origin to where the scaled world puts it.
                        let moved = (s * world).as_coeffs();
                        let w = Affine::new([c[0], c[1], c[2], c[3], moved[4], moved[5]]);
                        (to_local * w, Size::new(size.width * sx, size.height * sy))
                    } else {
                        (to_local * (s * world), size)
                    }
                }
            };
            set_geometry(&mut self.doc, t.id, geometry);
        }
    }

    pub fn end_drag(&mut self) {
        let Some(drag) = self.drag.take() else { return };
        let mut ops = Vec::new();
        for t in drag.targets {
            if let Some(n) = self.doc.get(t.id) {
                let new = (n.transform, n.size);
                if new != t.orig {
                    ops.push(Op::SetGeometry { node: t.id, old: t.orig, new });
                }
            }
        }
        let sel = self.selection.clone();
        self.commit(ops, sel.clone(), sel);
    }

    pub fn cancel_drag(&mut self) {
        let Some(drag) = self.drag.take() else { return };
        for t in drag.targets {
            set_geometry(&mut self.doc, t.id, t.orig);
        }
    }

    pub fn is_dragging(&self) -> bool {
        self.drag.is_some()
    }

    // ---- commands ----

    fn commit(&mut self, ops: Vec<Op>, selection_before: Vec<NodeId>, selection_after: Vec<NodeId>) {
        if ops.is_empty() {
            return;
        }
        self.undo.push(Step { ops, selection_before, selection_after });
        self.redo.clear();
    }

    pub fn delete_selection(&mut self) {
        if self.drag.is_some() {
            return;
        }
        let mut ops = Vec::new();
        for id in self.top_level_selection() {
            // Index is read after earlier removals, matching the reverse-order undo.
            let Some(parent) = self.doc.get(id).and_then(|n| n.parent) else { continue };
            let Some(index) = self.doc.children(parent).iter().position(|c| *c == id) else {
                continue;
            };
            if let Ok(nodes) = self.doc.remove(id) {
                ops.push(Op::Remove { nodes, index });
            }
        }
        let before = std::mem::take(&mut self.selection);
        self.commit(ops, before, Vec::new());
    }

    pub fn set_fill(&mut self, color: Color) {
        self.set_paint(|n| (vec![Paint::Solid(color)], n.strokes.clone()));
    }

    pub fn set_stroke(&mut self, stroke: Option<Stroke>) {
        self.set_paint(|n| (n.fills.clone(), stroke.clone().into_iter().collect()));
    }

    fn set_paint(&mut self, f: impl Fn(&Node) -> PaintState) {
        if self.drag.is_some() {
            return;
        }
        let root = self.doc.root();
        let mut ops = Vec::new();
        for id in self.selection.clone() {
            if id == root {
                continue;
            }
            let Some(n) = self.doc.get(id) else { continue };
            let old = (n.fills.clone(), n.strokes.clone());
            let new = f(n);
            if new != old {
                set_paint(&mut self.doc, id, &new);
                ops.push(Op::SetPaint { node: id, old, new });
            }
        }
        let sel = self.selection.clone();
        self.commit(ops, sel.clone(), sel);
    }

    pub fn add_shape(&mut self, kind: ShapeKind, world_rect: Rect) -> Option<NodeId> {
        if self.drag.is_some() {
            return None;
        }
        let r = world_rect.abs();
        if ![r.x0, r.y0, r.x1, r.y1].iter().all(|v| v.is_finite()) {
            return None;
        }
        if r.width() < MIN_SIZE && r.height() < MIN_SIZE {
            return None;
        }
        let (node_kind, name) = match kind {
            ShapeKind::Rectangle => (NodeKind::RoundedRectangle, "Rectangle"),
            ShapeKind::Ellipse => (NodeKind::Ellipse, "Ellipse"),
            ShapeKind::Line => (NodeKind::Line, "Line"),
        };
        let mut new = NewNode::new(node_kind, name, Size::new(r.width(), r.height()));
        new.transform = Affine::translate((r.x0, r.y0));
        let black = Color { r: 0.0, g: 0.0, b: 0.0, a: 1.0 };
        match kind {
            ShapeKind::Line => new.strokes.push(Stroke { paint: Paint::Solid(black), width: 2.0 }),
            _ => new.fills.push(Paint::Solid(Color { r: 0.5, g: 0.5, b: 0.5, a: 1.0 })),
        }
        let root = self.doc.root();
        let index = self.doc.children(root).len();
        let id = self.doc.insert(root, index, new).ok()?;
        let node = self.doc.get(id)?.clone();
        let before = std::mem::replace(&mut self.selection, vec![id]);
        self.commit(vec![Op::Insert { nodes: vec![node], index }], before, vec![id]);
        Some(id)
    }

    pub fn nudge(&mut self, world_delta: Vec2) {
        if self.drag.is_some() {
            return;
        }
        self.begin_move();
        self.update_drag(world_delta);
        self.end_drag();
    }

    // ---- history ----

    fn live(&self, ids: &[NodeId]) -> Vec<NodeId> {
        ids.iter().copied().filter(|id| self.doc.get(*id).is_some()).collect()
    }

    pub fn undo(&mut self) -> bool {
        if self.drag.is_some() {
            return false;
        }
        let Some(step) = self.undo.pop() else { return false };
        for op in step.ops.iter().rev() {
            op.revert(&mut self.doc);
        }
        self.selection = self.live(&step.selection_before);
        self.redo.push(step);
        true
    }

    pub fn redo(&mut self) -> bool {
        if self.drag.is_some() {
            return false;
        }
        let Some(step) = self.redo.pop() else { return false };
        for op in &step.ops {
            op.apply(&mut self.doc);
        }
        self.selection = self.live(&step.selection_after);
        self.undo.push(step);
        true
    }

    pub fn can_undo(&self) -> bool {
        !self.undo.is_empty()
    }

    pub fn can_redo(&self) -> bool {
        !self.redo.is_empty()
    }
}

#[cfg(test)]
mod tests;
