//! Boolean operations (union, subtract, intersect, exclude), flatten and outline stroke.
//! Destructive: the result replaces the inputs as one vector node (one undo step).
//!
//! The path maths uses `linesweeper` directly on the Bezier outlines: the result keeps the
//! inputs' curves (cut where they cross), so it stays exact and editable with few points.

use std::fmt;

use kurbo::{Affine, BezPath, PathEl, Shape, Size};
use linesweeper::{BinaryOp, FillRule};
use rf_model::{local_path, stroke_outline, NewNode, Node, NodeId, NodeKind, NodeProps, StrokeAlign};
use rf_scene::{is_artboard, is_page_or_root, world_transform};

use crate::{invertible, subtree, Editor, Op};

/// Lines shorter than this many world units are crossing snap artefacts, not geometry.
const SLIVER: f64 = 1e-6;
/// Stroke outlines are offset within this many world units.
const FLATTEN: f64 = 0.01;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum BoolOp {
    /// Everything any input covers.
    Union,
    /// The bottom-most input minus everything above it.
    Subtract,
    /// Only what every input covers.
    Intersect,
    /// What an odd number of inputs covers.
    Exclude,
}

impl BoolOp {
    pub const ALL: [BoolOp; 4] = [BoolOp::Union, BoolOp::Subtract, BoolOp::Intersect, BoolOp::Exclude];

    /// "Union", also the result's name.
    pub fn label(self) -> &'static str {
        match self {
            BoolOp::Union => "Union",
            BoolOp::Subtract => "Subtract",
            BoolOp::Intersect => "Intersect",
            BoolOp::Exclude => "Exclude",
        }
    }

    fn op(self) -> BinaryOp {
        match self {
            BoolOp::Union => BinaryOp::Union,
            BoolOp::Subtract => BinaryOp::Difference,
            BoolOp::Intersect => BinaryOp::Intersection,
            BoolOp::Exclude => BinaryOp::Xor,
        }
    }
}

/// Why a shape command (boolean, flatten, outline stroke, mask) refused.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ShapeError {
    NothingSelected,
    /// Boolean operations need at least two layers.
    NeedTwo,
    /// Text has no outline yet.
    Text,
    Artboard,
    /// The result would cover nothing.
    Empty,
    /// Outline stroke: no visible stroke.
    NoStroke,
    /// Masks: groups, frames and lines have no outline to mask with yet.
    NotAShape,
    /// A drag or text edit is in progress, or a transform cannot be inverted.
    Unavailable,
}

impl fmt::Display for ShapeError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            ShapeError::NothingSelected => "Nothing selected",
            ShapeError::NeedTwo => "Select at least two layers",
            ShapeError::Text => "Text cannot be combined or flattened yet",
            ShapeError::Artboard => "Artboards cannot be combined, flattened or used as masks",
            ShapeError::Empty => "The result would be empty",
            ShapeError::NoStroke => "Nothing selected has a visible stroke",
            ShapeError::NotAShape => "Only shapes, vectors and images can be masks (not groups, frames, lines or text)",
            ShapeError::Unavailable => "Not possible right now",
        })
    }
}

/// `path` with every subpath closed (open subpaths are closed, as when filled) and
/// subpaths that draw nothing dropped.
fn closed(path: &BezPath) -> BezPath {
    let mut out = BezPath::new();
    let mut cur = BezPath::new();
    let mut flush = |cur: &mut BezPath| {
        if cur.elements().len() > 1 {
            cur.close_path();
            out.extend(cur.elements().iter().copied());
        }
        *cur = BezPath::new();
    };
    for el in path.elements() {
        match *el {
            PathEl::MoveTo(_) => {
                flush(&mut cur);
                cur.push(*el);
            }
            PathEl::ClosePath => flush(&mut cur),
            el => cur.push(el),
        }
    }
    flush(&mut cur);
    out
}

/// The area `a` covers combined with `b` by `op` (non-zero winding), as a path: outer
/// boundaries and holes of the exact curve pieces, trimmed where the inputs cross. `None`
/// if the sweep refuses the input (NaN or infinite coordinates).
fn overlay(a: &BezPath, b: &BezPath, op: BinaryOp) -> Option<BezPath> {
    let contours = linesweeper::binary_op(&closed(a), &closed(b), FillRule::NonZero, op).ok()?;
    let mut out = BezPath::new();
    for c in contours.into_contours() {
        // The sweep snaps crossings, which can leave a lone line of ~1e-10 between two
        // curves; it would only be a stray point to edit.
        let mut last = kurbo::Point::ZERO;
        for el in c.path.elements() {
            match *el {
                PathEl::LineTo(p) if p.distance(last) < SLIVER => {}
                el => out.push(el),
            }
            if let Some(p) = el.end_point() {
                last = p;
            }
        }
    }
    Some(out)
}

/// The area `path` fills (non-zero), cleaned up.
fn area(path: &BezPath) -> Option<BezPath> {
    overlay(path, &BezPath::new(), BinaryOp::Union)
}

/// The result of `op` on the areas filled by `paths` (world space, bottom-most first), or
/// `None` when it covers nothing. Curves stay curves: pieces of the inputs are kept as they
/// were, so the result has no more points than the crossings add.
pub fn boolean_path(op: BoolOp, paths: &[BezPath]) -> Option<BezPath> {
    let mut paths = paths.iter();
    let mut acc = area(paths.next()?)?;
    for p in paths {
        acc = overlay(&acc, p, op.op())?;
    }
    (!acc.elements().is_empty()).then_some(acc)
}

/// The world outline of `id` and everything inside it: a group's is its children's (each
/// filled on its own). Text is refused.
fn world_outline(doc: &rf_model::Document, id: NodeId) -> Result<BezPath, ShapeError> {
    let n = doc.get(id).ok_or(ShapeError::Unavailable)?;
    if matches!(n.props, NodeProps::Text(_)) {
        return Err(ShapeError::Text);
    }
    let mut all = BezPath::new();
    if n.kind != NodeKind::Group {
        let t = world_transform(doc, id).ok_or(ShapeError::Unavailable)?;
        all.extend(area(&(t * local_path(n))).ok_or(ShapeError::Unavailable)?.elements().iter().copied());
    }
    for c in n.children.iter().filter(|c| doc.get(**c).is_some_and(|c| c.visible)) {
        all.extend(area(&world_outline(doc, *c)?).ok_or(ShapeError::Unavailable)?.elements().iter().copied());
    }
    area(&all).ok_or(ShapeError::Unavailable)
}

/// The first node in `id`'s subtree (back to front) that paints something: the source of a
/// result's fills and strokes.
fn paint_source(doc: &rf_model::Document, id: NodeId) -> Option<&Node> {
    let n = doc.get(id)?;
    if !n.fills.is_empty() || !n.strokes.is_empty() || n.children.is_empty() {
        return Some(n);
    }
    n.children.iter().find_map(|c| paint_source(doc, *c)).or(Some(n))
}

impl Editor {
    /// The selected layers (top-level only), back to front, checked for a shape command.
    fn shape_inputs(&self) -> Result<Vec<NodeId>, ShapeError> {
        if self.busy() {
            return Err(ShapeError::Unavailable);
        }
        let mut ids = self.top_level_selection();
        if ids.is_empty() {
            return Err(ShapeError::NothingSelected);
        }
        if ids.iter().any(|id| is_artboard(&self.doc, *id) || is_page_or_root(&self.doc, *id)) {
            return Err(ShapeError::Artboard);
        }
        let order = rf_scene::draw_order_in(&self.doc, self.page);
        ids.sort_by_key(|id| order.iter().position(|o| o == id).unwrap_or(usize::MAX));
        Ok(ids)
    }

    /// Replaces `inputs` (back to front) with one vector node whose outline is `world`, in
    /// the front-most input's parent where that input was, painted like the bottom one.
    /// One undo step; the result is selected.
    fn replace_with_vector(&mut self, inputs: &[NodeId], world: &BezPath, name: String) -> Result<NodeId, ShapeError> {
        let (&bottom, &front) = (inputs.first().ok_or(ShapeError::NothingSelected)?, inputs.last().ok_or(ShapeError::NothingSelected)?);
        let parent = self.doc.get(front).and_then(|n| n.parent).ok_or(ShapeError::Unavailable)?;
        let pw = world_transform(&self.doc, parent).filter(|a| invertible(*a)).ok_or(ShapeError::Unavailable)?;
        let src = paint_source(&self.doc, bottom).ok_or(ShapeError::Unavailable)?.clone();
        let local = pw.inverse() * world.clone();
        let bb = local.bounding_box();
        let mut new = NewNode::new(NodeKind::Vector, name, Size::new(bb.width(), bb.height()));
        new.transform = Affine::translate(bb.origin().to_vec2());
        new.props = NodeProps::Vector { path: Affine::translate(-bb.origin().to_vec2()) * local };
        (new.fills, new.strokes) = (src.fills.clone(), src.strokes.clone());
        let siblings = self.doc.children(parent);
        let pos = siblings.iter().position(|c| *c == front).ok_or(ShapeError::Unavailable)?;
        // Where the front-most input was, once the inputs before it in its parent are gone.
        let gone = inputs.iter().filter(|id| siblings.iter().position(|c| c == *id).is_some_and(|i| i < pos)).count();
        let index = pos - gone;
        let mut ops = Vec::new();
        for id in inputs.iter().rev() {
            let Some(p) = self.doc.get(*id).and_then(|n| n.parent) else {
                continue;
            };
            let Some(at) = self.doc.children(p).iter().position(|c| c == id) else {
                continue;
            };
            if let Ok(nodes) = self.doc.remove(*id) {
                ops.push(Op::Remove { nodes, index: at });
            }
        }
        let id = match self.doc.insert(parent, index, new) {
            Ok(id) => id,
            Err(_) => {
                for op in ops.iter().rev() {
                    op.revert(&mut self.doc);
                }
                return Err(ShapeError::Unavailable);
            }
        };
        if let Some(n) = self.doc.get_mut(id) {
            (n.opacity, n.blend_mode, n.effects, n.constraints) = (src.opacity, src.blend_mode, src.effects.clone(), src.constraints);
        }
        ops.push(Op::Insert { nodes: subtree(&self.doc, id), index });
        let before = std::mem::replace(&mut self.selection, vec![id]);
        self.commit(ops, before, vec![id]);
        Ok(id)
    }

    /// Combines the selected layers (two or more; groups count as their contents) with `op`
    /// into one vector node that replaces them, painted like the bottom one. One undo step;
    /// the result is selected. Nothing changes on an error.
    pub fn boolean_selection(&mut self, op: BoolOp) -> Result<NodeId, ShapeError> {
        let ids = self.shape_inputs()?;
        if ids.len() < 2 {
            return Err(ShapeError::NeedTwo);
        }
        let paths = ids.iter().map(|id| world_outline(&self.doc, *id)).collect::<Result<Vec<_>, _>>()?;
        let world = boolean_path(op, &paths).ok_or(ShapeError::Empty)?;
        self.replace_with_vector(&ids, &world, op.label().to_string())
    }

    /// Flatten: the selected layers become one vector node with their outlines (each layer's
    /// filled area kept as it was; overlaps are merged), painted like the bottom one. One
    /// undo step; the result is selected.
    pub fn flatten_selection(&mut self) -> Result<NodeId, ShapeError> {
        let ids = self.shape_inputs()?;
        let paths = ids.iter().map(|id| world_outline(&self.doc, *id)).collect::<Result<Vec<_>, _>>()?;
        let world = boolean_path(BoolOp::Union, &paths).ok_or(ShapeError::Empty)?;
        let name = self.doc.get(ids[0]).map_or_else(|| "Vector".to_string(), |n| n.name.clone());
        self.replace_with_vector(&ids, &world, name)
    }

    /// Outline stroke: each visible stroke of the selected layers becomes a vector node
    /// filled with the stroke's paint, just above its layer; the layer keeps its fills (and
    /// goes when it has none). One undo step; the new nodes are selected.
    pub fn outline_stroke_selection(&mut self) -> Result<Vec<NodeId>, ShapeError> {
        let ids = self.shape_inputs()?;
        let mut jobs = Vec::new();
        for &id in &ids {
            let n = self.doc.get(id).ok_or(ShapeError::Unavailable)?;
            if matches!(n.props, NodeProps::Text(_)) {
                return Err(ShapeError::Text);
            }
            let strokes: Vec<_> = n.strokes.iter().filter(|s| s.paint.visible() && s.width > 0.0).cloned().collect();
            if strokes.is_empty() || n.kind == NodeKind::Group {
                continue;
            }
            let t = world_transform(&self.doc, id).ok_or(ShapeError::Unavailable)?;
            let shape = area(&(t * local_path(n))).ok_or(ShapeError::Unavailable)?;
            let mut outlines = Vec::new();
            for s in strokes {
                let band = area(&(t * stroke_outline(n, &s, FLATTEN))).ok_or(ShapeError::Unavailable)?;
                let kept = match rf_model::effective_align(n, &s) {
                    StrokeAlign::Inside => overlay(&band, &shape, BinaryOp::Intersection),
                    StrokeAlign::Outside => overlay(&band, &shape, BinaryOp::Difference),
                    StrokeAlign::Center => Some(band),
                }
                .ok_or(ShapeError::Unavailable)?;
                if !kept.elements().is_empty() {
                    outlines.push((kept, s.paint));
                }
            }
            jobs.push((id, outlines, n.fills.is_empty()));
        }
        if jobs.iter().all(|(_, o, _)| o.is_empty()) {
            return Err(ShapeError::NoStroke);
        }
        let mut ops = Vec::new();
        let mut made = Vec::new();
        for (id, outlines, remove) in jobs {
            let Some(parent) = self.doc.get(id).and_then(|n| n.parent) else {
                continue;
            };
            let Some(pw) = world_transform(&self.doc, parent).filter(|a| invertible(*a)) else {
                continue;
            };
            let Some(mut index) = self.doc.children(parent).iter().position(|c| *c == id) else {
                continue;
            };
            let name = self.doc.get(id).map_or_else(String::new, |n| n.name.clone());
            let old_strokes = self.doc.get(id).map_or_else(Vec::new, |n| n.strokes.clone());
            for (world, paint) in outlines {
                let local = pw.inverse() * world;
                let bb = local.bounding_box();
                let mut new = NewNode::new(NodeKind::Vector, name.clone(), Size::new(bb.width(), bb.height()));
                new.transform = Affine::translate(bb.origin().to_vec2());
                new.props = NodeProps::Vector { path: Affine::translate(-bb.origin().to_vec2()) * local };
                new.fills = vec![paint];
                index += 1;
                if let Ok(nid) = self.doc.insert(parent, index, new) {
                    ops.push(Op::Insert { nodes: subtree(&self.doc, nid), index });
                    made.push(nid);
                }
            }
            let at = self.doc.children(parent).iter().position(|c| *c == id).unwrap_or(0);
            if remove {
                if let Ok(nodes) = self.doc.remove(id) {
                    ops.push(Op::Remove { nodes, index: at });
                }
            } else if let Some(n) = self.doc.get_mut(id) {
                let fills = n.fills.clone();
                n.strokes.clear();
                ops.push(Op::SetPaint { node: id, old: (fills.clone(), old_strokes), new: (fills, Vec::new()) });
            }
        }
        let before = std::mem::replace(&mut self.selection, made.clone());
        self.commit(ops, before, made.clone());
        Ok(made)
    }
}

#[cfg(test)]
#[path = "boolean_tests.rs"]
mod tests;
