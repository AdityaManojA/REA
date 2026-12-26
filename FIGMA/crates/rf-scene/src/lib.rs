//! Scene queries over an `rf_model::Document`: transforms, bounds, hit-testing, viewport.

use kurbo::{Affine, ParamCurveNearest, Point, Rect, Shape, Vec2};
use rf_model::{local_path, stroke_contains, strokes_bounds, Document, Node, NodeId, NodeKind, NodeProps};

pub mod snap;
pub mod measure;
mod mask;
pub use mask::{masked_out, masks_of};

const MIN_ZOOM: f64 = 0.02;
const MAX_ZOOM: f64 = 256.0;
const NEAREST_ACCURACY: f64 = 1e-3;

/// Product of the local transforms from the root down to `id` (inclusive).
pub fn world_transform(doc: &Document, id: NodeId) -> Option<Affine> {
    let mut t = Affine::IDENTITY;
    let mut cur = doc.get(id)?;
    loop {
        t = cur.transform * t;
        match cur.parent {
            Some(p) => cur = doc.get(p)?,
            None => return Some(t),
        }
    }
}

/// Bounding box in world space of the node's own outline (children excluded). An ellipse cut
/// to an arc keeps its whole ellipse's box (as in Figma), so its size reads and edits as the
/// ellipse's.
pub fn world_bounds(doc: &Document, id: NodeId) -> Option<Rect> {
    let t = world_transform(doc, id)?;
    let n = doc.get(id)?;
    if matches!(n.props, NodeProps::EllipseArc { .. }) {
        return Some(t.transform_rect_bbox(Rect::from_origin_size(Point::ZERO, n.size)));
    }
    Some((t * local_path(n)).bounding_box())
}

/// World bounds of everything the node itself draws: its outline plus the full extent of
/// its visible strokes (alignment, caps, joins, arrowheads), grown by its drop shadows and
/// layer blur (which also cover its visible children's drawing). Children excluded otherwise.
/// Used for export regions; layout and selection use the geometric [`world_bounds`].
pub fn visual_bounds(doc: &Document, id: NodeId) -> Option<Rect> {
    let t = world_transform(doc, id)?;
    let node = doc.get(id)?;
    let local = local_path(node).bounding_box();
    let mut local = strokes_bounds(node).map_or(local, |b| b.union(local));
    if node.effects.iter().any(|e| e.reach(local).is_some()) && invertible(t) {
        let kids = node.children.iter().filter(|c| doc.get(**c).is_some_and(|c| c.visible));
        if let Some(k) = kids.filter_map(|c| subtree_visual_bounds(doc, *c)).reduce(|a, b| a.union(b)) {
            local = local.union(t.inverse().transform_rect_bbox(k));
        }
        local = rf_model::effects_bounds(&node.effects, local);
    }
    Some(t.transform_rect_bbox(local))
}

/// [`visual_bounds`] of `id` and its visible descendants together.
pub fn subtree_visual_bounds(doc: &Document, id: NodeId) -> Option<Rect> {
    let own = visual_bounds(doc, id)?;
    let kids = doc.get(id)?.children.iter().filter(|c| doc.get(**c).is_some_and(|c| c.visible));
    Some(kids.filter_map(|c| subtree_visual_bounds(doc, *c)).fold(own, |a, b| a.union(b)))
}

fn invertible(t: Affine) -> bool {
    let d = t.determinant();
    d.is_finite() && d.abs() > 1e-12
}

/// True when `id` is a page (a direct child of the document root holding layers).
pub fn is_page(doc: &Document, id: NodeId) -> bool {
    doc.is_page(id)
}

/// True for the document root and for pages: the levels above every layer. Layers whose
/// parent is one of these sit at the top level of their page.
pub fn is_page_or_root(doc: &Document, id: NodeId) -> bool {
    id == doc.root() || doc.is_page(id)
}

/// The page `id` is on (`id` itself for a page); `None` for the root and unknown ids.
pub fn page_of(doc: &Document, id: NodeId) -> Option<NodeId> {
    let mut cur = doc.get(id)?;
    loop {
        if cur.kind == NodeKind::Page {
            return Some(cur.id);
        }
        cur = doc.get(cur.parent?)?;
    }
}

/// An artboard: a `Frame` or a section directly on a page, or a frame directly in a section.
/// Its interior is canvas, not a target. The single definition of the rule; everything else
/// asks here.
pub fn is_artboard(doc: &Document, id: NodeId) -> bool {
    let Some(n) = doc.get(id) else { return false };
    let parent = n.parent.and_then(|p| doc.get(p));
    match n.kind {
        NodeKind::Section => parent.is_some_and(|p| p.kind == NodeKind::Page),
        NodeKind::Frame => parent.is_some_and(|p| matches!(p.kind, NodeKind::Page | NodeKind::Section)),
        _ => false,
    }
}

/// Same as [`is_artboard`] (its older name).
pub fn is_top_level_frame(doc: &Document, id: NodeId) -> bool {
    is_artboard(doc, id)
}

/// [`draw_order_in`] the first page.
pub fn draw_order(doc: &Document) -> Vec<NodeId> {
    draw_order_in(doc, doc.first_page())
}

/// Visible nodes of `page` back to front, depth-first, the page itself excluded. Invisible
/// subtrees are skipped.
pub fn draw_order_in(doc: &Document, page: NodeId) -> Vec<NodeId> {
    let mut out = Vec::new();
    let mut stack: Vec<NodeId> = doc.children(page).iter().rev().copied().collect();
    while let Some(id) = stack.pop() {
        let Some(n) = doc.get(id) else { continue };
        if !n.visible {
            continue;
        }
        out.push(id);
        stack.extend(n.children.iter().rev());
    }
    out
}

/// Front-most visible, unlocked node hit by `world_point`. A node is hit when it has a visible fill
/// (or is text: glyphs count as filled) and its outline contains the point, or when the point is
/// within `tolerance` (world units) of a stroke's drawn region (`rf_model::stroke_contains`:
/// alignment, caps, dashes' envelope excluded, arrowheads), or of the outline itself when the node
/// has strokes. Lines count as stroked even with no stroke. Parts outside a clipping frame
/// (see [`clipped_out`]) are not hit.
/// Top-level frames (artboards) are hit only on their outline, never by their interior, so
/// pressing on an artboard's empty area reaches the canvas. Searches the first page; see
/// [`hit_test_in`].
pub fn hit_test(doc: &Document, world_point: Point, tolerance: f64) -> Option<NodeId> {
    hit_test_in(doc, doc.first_page(), world_point, tolerance)
}

/// [`hit_test`] among the layers of `page` only. The page and the root are never returned.
pub fn hit_test_in(doc: &Document, page: NodeId, world_point: Point, tolerance: f64) -> Option<NodeId> {
    let tolerance = if tolerance.is_finite() { tolerance.max(0.0) } else { 0.0 };
    let mut hit = None;
    front_to_back(doc, page, world_point, tolerance, |id| {
        hit = Some(id).filter(|id| hits(doc, *id, world_point, tolerance));
        hit.is_some()
    });
    hit
}

/// Every layer of `page` that [`hit_test_in`] could return at `world_point`, front-most first.
pub fn hit_all_in(doc: &Document, page: NodeId, world_point: Point, tolerance: f64) -> Vec<NodeId> {
    let tolerance = if tolerance.is_finite() { tolerance.max(0.0) } else { 0.0 };
    let mut all = Vec::new();
    front_to_back(doc, page, world_point, tolerance, |id| {
        if hits(doc, id, world_point, tolerance) {
            all.push(id);
        }
        false
    });
    all
}

/// Visits the visible layers of `page` front-most first (the reverse of `draw_order_in`) that
/// `world_point` may hit, until `visit` returns true. Left out: layers whose box, grown by
/// their strokes' reach and `tolerance`, is far from the point (see `near`), and everything
/// inside a clipping frame whose box is (`clipped_out` for all of it). So a large page is
/// searched without building its draw order or each layer's outline.
fn front_to_back(doc: &Document, page: NodeId, world_point: Point, tolerance: f64, mut visit: impl FnMut(NodeId) -> bool) {
    enum Item {
        /// A node and its parent's world transform: its children come first (they are in front).
        Open(NodeId, Affine),
        /// The node itself, after its children.
        Visit(NodeId),
    }
    let base = world_transform(doc, page).unwrap_or(Affine::IDENTITY);
    let mut stack: Vec<Item> = doc.children(page).iter().map(|c| Item::Open(*c, base)).collect();
    while let Some(item) = stack.pop() {
        match item {
            Item::Open(id, parent) => {
                let Some(n) = doc.get(id).filter(|n| n.visible) else { continue };
                let t = parent * n.transform;
                if near(n, t, world_point, tolerance, true) {
                    stack.push(Item::Visit(id));
                }
                if !clips(n) || near(n, t, world_point, 0.0, false) {
                    stack.extend(n.children.iter().map(|c| Item::Open(*c, t)));
                }
            }
            Item::Visit(id) => {
                if visit(id) {
                    return;
                }
            }
        }
    }
}

/// False only when `world_point` is surely outside `node`'s box (world transform `t`), grown
/// by `tolerance` and, with `strokes`, by its strokes' reach: then [`hits`] is false for it,
/// and with no growth nothing inside it is drawn there. Half a unit is added for curves
/// flattened beyond the box and for rounding (the exact tests compose transforms in another
/// order); a transform that cannot be inverted leaves the answer to the exact tests.
fn near(node: &Node, t: Affine, world_point: Point, tolerance: f64, strokes: bool) -> bool {
    let det = t.determinant();
    if !det.is_finite() || det.abs() < 1e-9 {
        return true;
    }
    let reach = if strokes { stroke_reach(node) } else { 0.0 };
    let m = reach + tolerance / det.abs().sqrt() + 0.5;
    local_box(node).inflate(m, m).contains(t.inverse() * world_point)
}

/// A box in local coordinates that holds the node's outline (`local_path`): its size's box,
/// or a vector's path bounds.
pub fn local_box(node: &Node) -> Rect {
    match &node.props {
        NodeProps::Vector { path } => path.bounding_box(),
        _ => Rect::from_origin_size(Point::ZERO, node.size),
    }
}

/// How far beyond the outline a stroke of `node` may reach (arrowheads reach 3 widths + 6,
/// miter spikes `miter_limit` widths); 0 without strokes.
pub fn stroke_reach(node: &Node) -> f64 {
    node.strokes.iter().map(|s| s.width.max(s.sides.map_or(0.0, |d| d.max())) * s.miter_limit.max(4.0) + 6.0).fold(0.0_f64, f64::max)
}

/// True when `world_point` is inside the outline of `id` where its fills are drawn (strokes
/// and lines not counted; clipping and masks applied).
pub fn fill_covers(doc: &Document, id: NodeId, world_point: Point) -> bool {
    let (Some(node), Some(world)) = (doc.get(id), world_transform(doc, id)) else { return false };
    let det = world.determinant();
    !matches!(node.props, NodeProps::Line)
        && det.is_finite()
        && det.abs() >= 1e-12
        && !clipped_out(doc, id, world_point)
        && local_path(node).contains(world.inverse() * world_point)
}

/// True when a click at `world_point` lands on layer `id` itself.
fn hits(doc: &Document, id: NodeId, world_point: Point, tolerance: f64) -> bool {
    let Some(node) = doc.get(id) else { return false };
    if node.locked || node.kind == NodeKind::Group && node.fills.is_empty() && node.strokes.is_empty() {
        return false;
    }
    if clipped_out(doc, id, world_point) {
        return false;
    }
    let Some(world) = world_transform(doc, id) else { return false };
    let det = world.determinant();
    if !det.is_finite() || det.abs() < 1e-12 {
        return false;
    }
    let p = world.inverse() * world_point;
    let path = local_path(node);
    let is_line = matches!(node.props, NodeProps::Line);
    let artboard = is_artboard(doc, id);
    // Hidden fills do not count; layer opacity does not matter.
    let filled = node.fills.iter().any(|f| f.visible()) || matches!(node.props, NodeProps::Text(_));

    if !is_line && !artboard && filled && path.contains(p) {
        return true;
    }
    // Distance is measured in local space; convert the world tolerance to it.
    let slack = tolerance / det.abs().sqrt();
    // Cheap reject before stroking: no stroke reaches further than this from the box.
    let far = stroke_reach(node);
    let near_box = path.bounding_box().inflate(far + slack, far + slack).contains(p);
    if near_box && node.strokes.iter().any(|s| stroke_contains(node, s, p, slack)) {
        return true;
    }
    if is_line || artboard || !node.strokes.is_empty() {
        let reach = slack;
        let dist_sq = path
            .segments()
            .map(|s| s.nearest(p, NEAREST_ACCURACY).distance_sq)
            .fold(f64::INFINITY, f64::min);
        if dist_sq <= reach * reach {
            return true;
        }
    }
    false
}

/// True when `node` clips its children to its outline: a frame with `clips_content`.
pub fn clips(node: &Node) -> bool {
    node.kind == NodeKind::Frame && node.clips_content
}

/// True when `world_point` lies outside the outline of an ancestor of `id` that clips its
/// content (or of one whose transform cannot be inverted), or outside a mask that clips `id`
/// (see [`masked_out`]): that part of `id` is not drawn.
pub fn clipped_out(doc: &Document, id: NodeId, world_point: Point) -> bool {
    if masked_out(doc, id, world_point) {
        return true;
    }
    let mut cur = doc.get(id).and_then(|n| n.parent);
    while let Some(a) = cur.and_then(|c| doc.get(c)) {
        if clips(a) {
            let Some(w) = world_transform(doc, a.id) else { return true };
            let det = w.determinant();
            if !det.is_finite() || det.abs() < 1e-12 || !local_path(a).contains(w.inverse() * world_point) {
                return true;
            }
        }
        cur = a.parent;
    }
    false
}

/// World bounds as seen on the canvas: for a group, the union of its visible children's
/// (a group's own box is not drawn); for any other node, its own outline (`world_bounds`).
/// An empty group falls back to its own box.
pub fn node_bounds(doc: &Document, id: NodeId) -> Option<Rect> {
    let n = doc.get(id)?;
    if n.kind == NodeKind::Group && !is_page_or_root(doc, id) {
        let kids = n.children.iter().filter(|c| doc.get(**c).is_some_and(|c| c.visible));
        if let Some(b) = kids.filter_map(|c| node_bounds(doc, *c)).reduce(|a, b| a.union(b)) {
            return Some(b);
        }
    }
    world_bounds(doc, id)
}

/// A node whose children are selected by stepping into it: a group or a frame that is not an
/// artboard (the children of artboards are selectable directly).
pub fn is_container(doc: &Document, id: NodeId) -> bool {
    !is_page_or_root(doc, id)
        && !is_artboard(doc, id)
        && doc.get(id).is_some_and(|n| matches!(n.kind, NodeKind::Group | NodeKind::Frame))
}

/// True when `id` sits at the selection level of `scope`: a direct child of the entered
/// container `scope`, or with `None` a direct child of a page or of an artboard, or an
/// artboard itself. Pages are never in scope.
pub fn in_scope(doc: &Document, id: NodeId, scope: Option<NodeId>) -> bool {
    let Some(parent) = doc.get(id).and_then(|n| n.parent) else { return false };
    match scope {
        Some(s) => parent == s,
        None => doc.is_page(parent) || is_artboard(doc, parent),
    }
}

/// The node a click at `world_point` selects. `deep` (Ctrl+click): the front-most node hit
/// (`hit_test`). Otherwise the hit node's ancestor at the selection level of `scope` (see
/// `in_scope`), so a group is selected as a whole; when the hit lies outside `scope`, the
/// top level is used; a hit on `scope`'s own fill selects `scope`. A locked node on the way is skipped in favour of the next one down.
/// Searches the first page; see [`select_target_in`].
pub fn select_target(doc: &Document, world_point: Point, tolerance: f64, scope: Option<NodeId>, deep: bool) -> Option<NodeId> {
    select_target_in(doc, doc.first_page(), world_point, tolerance, scope, deep)
}

/// [`select_target`] among the layers of `page` only.
pub fn select_target_in(doc: &Document, page: NodeId, world_point: Point, tolerance: f64, scope: Option<NodeId>, deep: bool) -> Option<NodeId> {
    let hit = hit_test_in(doc, page, world_point, tolerance)?;
    if deep || scope == Some(hit) {
        return Some(hit);
    }
    // Path from the hit up to (not including) its page.
    let mut chain = vec![hit];
    while let Some(p) = doc.get(*chain.last()?).and_then(|n| n.parent).filter(|p| !is_page_or_root(doc, *p)) {
        chain.push(p);
    }
    let inside = scope.filter(|s| chain[1..].contains(s));
    let level = chain.iter().position(|id| in_scope(doc, *id, inside)).unwrap_or(chain.len() - 1);
    chain[..=level].iter().rev().copied().find(|id| doc.get(*id).is_some_and(|n| !n.locked))
}

/// screen = world * zoom + pan
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Viewport {
    pub pan: Vec2,
    pub zoom: f64,
}

impl Viewport {
    pub fn to_affine(&self) -> Affine {
        Affine::translate(self.pan) * Affine::scale(self.zoom)
    }

    pub fn screen_to_world(&self, p: Point) -> Point {
        Point::new((p.x - self.pan.x) / self.zoom, (p.y - self.pan.y) / self.zoom)
    }

    /// Multiplies zoom by `factor` (result clamped to 0.02..=256), keeping the world point
    /// under `screen_anchor` fixed. Non-finite or non-positive factors are ignored.
    pub fn zoom_about(&mut self, screen_anchor: Point, factor: f64) {
        if !factor.is_finite() || factor <= 0.0 {
            return;
        }
        let world = self.screen_to_world(screen_anchor);
        self.zoom = (self.zoom * factor).clamp(MIN_ZOOM, MAX_ZOOM);
        self.pan = Vec2::new(
            screen_anchor.x - world.x * self.zoom,
            screen_anchor.y - world.y * self.zoom,
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use rf_model::{Color, NewNode, Paint, Stroke};

    fn fill() -> Paint {
        Paint::Solid(Color { r: 0.0, g: 0.0, b: 0.0, a: 1.0 })
    }

    fn rect(name: &str, w: f64, h: f64) -> NewNode {
        // Not a Frame: top-level frames are artboards with edge-only hits.
        let mut n = NewNode::new(NodeKind::RoundedRectangle, name, kurbo::Size::new(w, h));
        n.fills.push(fill());
        n
    }

    fn close(a: Point, b: Point) -> bool {
        (a - b).hypot() < 1e-9
    }

    #[test]
    fn hidden_fills_hit_only_on_the_stroke_and_layer_opacity_is_ignored() {
        let mut d = Document::new(1);
        let mut r = rect("r", 100.0, 100.0);
        r.fills = vec![fill().with_style(1.0, false)];
        r.strokes = vec![Stroke { paint: fill(), width: 2.0, ..Default::default() }];
        let r = d.insert(d.first_page(), 0, r).unwrap();
        assert_eq!(hit_test(&d, Point::new(50.0, 50.0), 0.0), None, "interior of a hidden fill");
        assert_eq!(hit_test(&d, Point::new(0.5, 50.0), 0.0), Some(r), "on the stroke");
        d.get_mut(r).unwrap().fills.push(fill().with_style(0.0, true));
        assert_eq!(hit_test(&d, Point::new(50.0, 50.0), 0.0), Some(r), "a visible fill, even at 0% paint opacity");
        d.get_mut(r).unwrap().opacity = 0.0;
        assert_eq!(hit_test(&d, Point::new(50.0, 50.0), 0.0), Some(r), "layer opacity does not affect hits");
    }

    #[test]
    fn nested_world_transform() {
        let mut d = Document::new(1);
        let mut a = rect("a", 10.0, 10.0);
        a.transform = Affine::translate((100.0, 0.0)) * Affine::rotate(std::f64::consts::FRAC_PI_2);
        let a = d.insert(d.first_page(), 0, a).unwrap();
        let mut b = rect("b", 10.0, 10.0);
        b.transform = Affine::translate((10.0, 0.0)) * Affine::scale(2.0);
        let b = d.insert(a, 0, b).unwrap();
        // b local (1,0) -> scale/translate (12,0) -> rotate 90deg (0,12) -> translate (100,12)
        let w = world_transform(&d, b).unwrap() * Point::new(1.0, 0.0);
        assert!(close(w, Point::new(100.0, 12.0)), "{w:?}");
        assert!(world_transform(&d, NodeId { session: 5, seq: 5 }).is_none());
        let wb = world_bounds(&d, b).unwrap();
        assert!((wb.width() - 20.0).abs() < 1e-9 && (wb.x0 - 80.0).abs() < 1e-9);
    }

    #[test]
    fn hit_rotated_nested_and_z_order() {
        let mut d = Document::new(1);
        let mut a = rect("a", 10.0, 10.0);
        a.transform = Affine::translate((50.0, 50.0)) * Affine::rotate(std::f64::consts::FRAC_PI_2);
        let a = d.insert(d.first_page(), 0, a).unwrap();
        // child spans local x 20..30 (a's coords), y 0..10 -> world x 40..50, y 70..80
        let mut c = rect("c", 10.0, 10.0);
        c.transform = Affine::translate((20.0, 0.0));
        let c = d.insert(a, 0, c).unwrap();
        assert_eq!(hit_test(&d, Point::new(45.0, 75.0), 0.0), Some(c));
        assert_eq!(hit_test(&d, Point::new(75.0, 45.0), 0.0), None); // unrotated location misses
        assert_eq!(hit_test(&d, Point::new(45.0, 55.0), 0.0), Some(a)); // inside parent only
        assert_eq!(hit_test(&d, Point::new(-5.0, -5.0), 0.0), None);

        // z-order: later sibling is in front
        let front = d.insert(d.first_page(), 1, rect("front", 100.0, 100.0)).unwrap();
        assert_eq!(hit_test(&d, Point::new(45.0, 75.0), 0.0), Some(front));
        d.get_mut(front).unwrap().locked = true;
        assert_eq!(hit_test(&d, Point::new(45.0, 75.0), 0.0), Some(c));
        d.get_mut(front).unwrap().locked = false;
        d.get_mut(front).unwrap().visible = false;
        assert_eq!(hit_test(&d, Point::new(45.0, 75.0), 0.0), Some(c));
        // invisible parent hides its subtree
        d.get_mut(a).unwrap().visible = false;
        assert_eq!(hit_test(&d, Point::new(45.0, 75.0), 0.0), None);
    }

    #[test]
    fn locked_parent_does_not_block_children() {
        let mut d = Document::new(1);
        let a = d.insert(d.first_page(), 0, rect("a", 10.0, 10.0)).unwrap();
        let c = d.insert(a, 0, rect("c", 4.0, 4.0)).unwrap();
        d.get_mut(a).unwrap().locked = true;
        assert_eq!(hit_test(&d, Point::new(2.0, 2.0), 0.0), Some(c));
        assert_eq!(hit_test(&d, Point::new(8.0, 8.0), 0.0), None);
    }

    #[test]
    fn line_hit_within_tolerance() {
        let mut d = Document::new(1);
        let mut l = NewNode::new(NodeKind::Line, "l", kurbo::Size::new(100.0, 0.0));
        l.transform = Affine::translate((0.0, 10.0));
        let l = d.insert(d.first_page(), 0, l).unwrap();
        assert_eq!(hit_test(&d, Point::new(50.0, 13.0), 4.0), Some(l));
        assert_eq!(hit_test(&d, Point::new(50.0, 15.0), 4.0), None);
        assert_eq!(hit_test(&d, Point::new(120.0, 10.0), 4.0), None);
        // stroke width widens the target
        d.get_mut(l).unwrap().strokes.push(Stroke { paint: fill(), width: 10.0, ..Default::default() });
        assert_eq!(hit_test(&d, Point::new(50.0, 15.0), 0.0), Some(l));
    }

    #[test]
    fn steep_line_hit() {
        let mut d = Document::new(1);
        // From (10,10) to (20,110): about 84 degrees.
        let v = Vec2::new(10.0, 100.0);
        let mut l = NewNode::new(NodeKind::Line, "l", kurbo::Size::new(v.hypot(), 0.0));
        l.transform = Affine::translate((10.0, 10.0)) * Affine::rotate(v.atan2());
        let l = d.insert(d.first_page(), 0, l).unwrap();
        assert_eq!(hit_test(&d, Point::new(15.0, 60.0), 2.0), Some(l));
        assert_eq!(hit_test(&d, Point::new(20.0, 60.0), 2.0), None);
        assert_eq!(hit_test(&d, Point::new(60.0, 60.0), 2.0), None); // old diagonal reading
        let wb = world_bounds(&d, l).unwrap();
        assert!((wb.x1 - 20.0).abs() < 1e-9 && (wb.y1 - 110.0).abs() < 1e-9, "{wb:?}");
    }

    #[test]
    fn artboard_interior_is_not_hit_but_children_and_edge_are() {
        let mut d = Document::new(1);
        let mut f = NewNode::new(NodeKind::Frame, "artboard", kurbo::Size::new(100.0, 100.0));
        f.fills.push(fill());
        let f = d.insert(d.first_page(), 0, f).unwrap();
        let c = d.insert(f, 0, rect("c", 10.0, 10.0)).unwrap();
        let mut nf = NewNode::new(NodeKind::Frame, "nested", kurbo::Size::new(20.0, 20.0));
        nf.transform = Affine::translate((50.0, 50.0));
        nf.fills.push(fill());
        let nf = d.insert(f, 1, nf).unwrap();
        assert!(is_top_level_frame(&d, f) && !is_top_level_frame(&d, nf) && !is_top_level_frame(&d, c));
        assert_eq!(hit_test(&d, Point::new(30.0, 30.0), 2.0), None, "empty artboard area");
        assert_eq!(hit_test(&d, Point::new(5.0, 5.0), 2.0), Some(c));
        assert_eq!(hit_test(&d, Point::new(60.0, 60.0), 2.0), Some(nf), "nested frame keeps fill hits");
        assert_eq!(hit_test(&d, Point::new(30.0, 1.0), 2.0), Some(f), "edge within tolerance");
        assert_eq!(hit_test(&d, Point::new(30.0, -1.5), 2.0), Some(f));
        assert_eq!(hit_test(&d, Point::new(30.0, 4.0), 2.0), None);
    }

    #[test]
    fn fillless_shapes_and_groups_are_not_hit_inside() {
        let mut d = Document::new(1);
        let g = d.insert(d.first_page(), 0, NewNode::new(NodeKind::Group, "g", kurbo::Size::new(50.0, 50.0))).unwrap();
        let mut e = NewNode::new(NodeKind::Ellipse, "e", kurbo::Size::new(20.0, 20.0));
        e.strokes.push(Stroke { paint: fill(), width: 2.0, ..Default::default() });
        let e = d.insert(g, 0, e).unwrap();
        assert_eq!(hit_test(&d, Point::new(10.0, 10.0), 0.0), None); // hollow center
        assert_eq!(hit_test(&d, Point::new(0.5, 10.0), 0.0), Some(e)); // on the ring
    }

    #[test]
    fn arcs_are_hit_inside_their_outline_and_keep_the_ellipse_box() {
        let mut d = Document::new(1);
        let mut e = NewNode::new(NodeKind::Ellipse, "e", kurbo::Size::new(40.0, 40.0));
        e.props = rf_model::ellipse_props(0.0, 270.0, 0.5);
        e.fills.push(fill());
        let e = d.insert(d.first_page(), 0, e).unwrap();
        assert_eq!(hit_test(&d, Point::new(35.0, 20.0), 0.0), Some(e), "on the ring");
        assert_eq!(hit_test(&d, Point::new(20.0, 20.0), 0.0), None, "the donut's hole");
        assert_eq!(hit_test(&d, Point::new(30.0, 8.0), 0.0), None, "the missing quarter");
        assert_eq!(world_bounds(&d, e), Some(Rect::new(0.0, 0.0, 40.0, 40.0)));
    }

    #[test]
    fn text_box_is_hit_anywhere_even_without_fill() {
        let mut d = Document::new(1);
        let mut t = NewNode::new(NodeKind::Text, "t", kurbo::Size::new(100.0, 30.0));
        t.transform = Affine::translate((10.0, 20.0));
        let t = d.insert(d.first_page(), 0, t).unwrap();
        assert!(d.get(t).unwrap().fills.is_empty());
        assert_eq!(hit_test(&d, Point::new(105.0, 45.0), 0.0), Some(t), "blank area inside the box");
        assert_eq!(hit_test(&d, Point::new(60.0, 21.0), 0.0), Some(t));
        assert_eq!(hit_test(&d, Point::new(115.0, 45.0), 0.0), None);
        assert_eq!(hit_test(&d, Point::new(60.0, 55.0), 0.0), None);
    }

    #[test]
    fn draw_order_back_to_front_skips_invisible() {
        let mut d = Document::new(1);
        let a = d.insert(d.first_page(), 0, rect("a", 1.0, 1.0)).unwrap();
        let a1 = d.insert(a, 0, rect("a1", 1.0, 1.0)).unwrap();
        let b = d.insert(d.first_page(), 1, rect("b", 1.0, 1.0)).unwrap();
        let b1 = d.insert(b, 0, rect("b1", 1.0, 1.0)).unwrap();
        assert_eq!(draw_order(&d), vec![a, a1, b, b1]);
        d.get_mut(a).unwrap().visible = false;
        assert_eq!(draw_order(&d), vec![b, b1]);
    }

    #[test]
    fn the_pruned_search_finds_what_a_full_scan_finds() {
        let mut d = Document::new(1);
        let page = d.first_page();
        // A clipping artboard with a stroked child poking out of it, a rotated clipping frame
        // inside holding an ellipse, a mask, a line and a vector drawn outside its box.
        let mut a = NewNode::new(NodeKind::Frame, "A", kurbo::Size::new(120.0, 100.0));
        a.transform = Affine::translate((10.0, 10.0));
        a.strokes = vec![Stroke { paint: fill(), width: 3.0, ..Default::default() }];
        let a = d.insert(page, 0, a).unwrap();
        let mut out = rect("out", 60.0, 30.0);
        out.transform = Affine::translate((90.0, 80.0));
        out.strokes = vec![Stroke { paint: fill(), width: 6.0, ..Default::default() }];
        d.insert(a, 0, out).unwrap();
        let mut f = NewNode::new(NodeKind::Frame, "F", kurbo::Size::new(50.0, 40.0));
        f.transform = Affine::translate((30.0, 20.0)) * Affine::rotate(0.4) * Affine::scale_non_uniform(1.5, 0.75);
        f.fills.push(fill().with_style(0.5, true));
        let f = d.insert(a, 1, f).unwrap();
        let mut e = NewNode::new(NodeKind::Ellipse, "e", kurbo::Size::new(70.0, 30.0));
        e.fills.push(fill());
        e.transform = Affine::translate((-10.0, 5.0));
        d.insert(f, 0, e).unwrap();
        let g = d.insert(page, 1, NewNode::new(NodeKind::Group, "g", kurbo::Size::ZERO)).unwrap();
        let mut m = rect("m", 40.0, 40.0);
        m.transform = Affine::translate((140.0, 0.0));
        let m = d.insert(g, 0, m).unwrap();
        d.get_mut(m).unwrap().is_mask = true;
        let mut under = rect("under", 80.0, 20.0);
        under.transform = Affine::translate((130.0, 20.0));
        d.insert(g, 1, under).unwrap();
        let mut line = NewNode::new(NodeKind::Line, "l", kurbo::Size::new(90.0, 0.0));
        line.transform = Affine::translate((0.0, 130.0)) * Affine::rotate(-0.3);
        d.insert(page, 2, line).unwrap();
        let mut v = NewNode::new(NodeKind::Vector, "v", kurbo::Size::new(10.0, 10.0));
        let mut path = kurbo::BezPath::new();
        path.move_to((40.0, 40.0));
        path.curve_to((80.0, 10.0), (90.0, 70.0), (60.0, 60.0));
        path.close_path();
        v.props = NodeProps::Vector { path };
        v.fills.push(fill());
        v.transform = Affine::translate((100.0, 100.0));
        d.insert(page, 3, v).unwrap();
        let mut found = std::collections::BTreeSet::new();
        for x in (-10..240).step_by(3) {
            for y in (-10..240).step_by(3) {
                let p = Point::new(f64::from(x) + 0.5, f64::from(y) + 0.25);
                for tol in [0.0, 4.0] {
                    let full: Vec<NodeId> = draw_order_in(&d, page).into_iter().rev().filter(|id| hits(&d, *id, p, tol)).collect();
                    assert_eq!(hit_all_in(&d, page, p, tol), full, "{p:?} {tol}");
                    assert_eq!(hit_test_in(&d, page, p, tol), full.first().copied());
                    found.extend(full);
                }
            }
        }
        assert_eq!(found.len(), d.len() - 3, "every layer but the group is hit somewhere");
    }

    /// Artboard A (0,0 200x200) > group G (two rects, one inside nested group N) and a loose
    /// rect R; plus a frame F (nested, filled) inside A holding rect FR.
    fn grouped() -> (Document, [NodeId; 8]) {
        let mut d = Document::new(1);
        let mut a = NewNode::new(NodeKind::Frame, "A", kurbo::Size::new(200.0, 200.0));
        a.fills.push(fill());
        let a = d.insert(d.first_page(), 0, a).unwrap();
        let g = d.insert(a, 0, NewNode::new(NodeKind::Group, "G", kurbo::Size::ZERO)).unwrap();
        let g1 = d.insert(g, 0, rect("g1", 10.0, 10.0)).unwrap();
        let n = d.insert(g, 1, NewNode::new(NodeKind::Group, "N", kurbo::Size::ZERO)).unwrap();
        let mut n1 = rect("n1", 10.0, 10.0);
        n1.transform = Affine::translate((20.0, 0.0));
        let n1 = d.insert(n, 0, n1).unwrap();
        let mut r = rect("R", 10.0, 10.0);
        r.transform = Affine::translate((50.0, 0.0));
        let r = d.insert(a, 1, r).unwrap();
        let mut f = NewNode::new(NodeKind::Frame, "F", kurbo::Size::new(50.0, 50.0));
        f.transform = Affine::translate((100.0, 100.0));
        f.fills.push(fill());
        let f = d.insert(a, 2, f).unwrap();
        let mut fr = rect("FR", 10.0, 10.0);
        fr.transform = Affine::translate((5.0, 5.0));
        let fr = d.insert(f, 0, fr).unwrap();
        (d, [a, g, g1, n, n1, r, f, fr])
    }

    #[test]
    fn click_selects_groups_as_a_whole_and_steps_in_with_a_scope() {
        let (mut d, [a, g, g1, n, n1, r, f, fr]) = grouped();
        let at = |x: f64, y: f64| Point::new(x, y);
        // Top level: the outermost non-artboard ancestor.
        assert_eq!(select_target(&d, at(5.0, 5.0), 0.0, None, false), Some(g));
        assert_eq!(select_target(&d, at(25.0, 5.0), 0.0, None, false), Some(g));
        assert_eq!(select_target(&d, at(55.0, 5.0), 0.0, None, false), Some(r));
        assert_eq!(select_target(&d, at(110.0, 110.0), 0.0, None, false), Some(f));
        assert_eq!(select_target(&d, at(130.0, 130.0), 0.0, None, false), Some(f), "nested frame fill");
        assert_eq!(select_target(&d, at(100.0, 1.0), 1.0, None, false), Some(a), "artboard edge");
        assert_eq!(select_target(&d, at(100.0, 50.0), 0.0, None, false), None, "empty artboard area");
        // Entered G: its direct children; entered N: the deepest.
        assert_eq!(select_target(&d, at(5.0, 5.0), 0.0, Some(g), false), Some(g1));
        assert_eq!(select_target(&d, at(25.0, 5.0), 0.0, Some(g), false), Some(n));
        assert_eq!(select_target(&d, at(25.0, 5.0), 0.0, Some(n), false), Some(n1));
        assert_eq!(select_target(&d, at(110.0, 110.0), 0.0, Some(f), false), Some(fr));
        assert_eq!(select_target(&d, at(130.0, 130.0), 0.0, Some(f), false), Some(f), "the entered frame's own fill");
        // A hit outside the entered container falls back to the top level.
        assert_eq!(select_target(&d, at(55.0, 5.0), 0.0, Some(g), false), Some(r));
        assert_eq!(select_target(&d, at(110.0, 110.0), 0.0, Some(g), false), Some(f));
        // Ctrl: the deepest node, whatever the scope.
        assert_eq!(select_target(&d, at(25.0, 5.0), 0.0, None, true), Some(n1));
        assert_eq!(select_target(&d, at(110.0, 110.0), 0.0, Some(g), true), Some(fr));
        // A locked group is skipped for the next level down.
        d.get_mut(g).unwrap().locked = true;
        assert_eq!(select_target(&d, at(25.0, 5.0), 0.0, None, false), Some(n));
    }

    #[test]
    fn scope_levels_and_containers() {
        let (d, [a, g, g1, n, n1, r, f, fr]) = grouped();
        for id in [a, g, r, f] {
            assert!(in_scope(&d, id, None), "{id:?}");
        }
        for id in [g1, n, n1, fr] {
            assert!(!in_scope(&d, id, None), "{id:?}");
        }
        assert!(in_scope(&d, g1, Some(g)) && in_scope(&d, n, Some(g)) && !in_scope(&d, n1, Some(g)));
        assert!(!in_scope(&d, d.root(), None));
        assert!(is_container(&d, g) && is_container(&d, n) && is_container(&d, f));
        assert!(!is_container(&d, a) && !is_container(&d, r) && !is_container(&d, d.root()));
    }

    #[test]
    fn group_bounds_are_the_union_of_visible_children() {
        let (mut d, [a, g, g1, n, n1, ..]) = grouped();
        assert_eq!(node_bounds(&d, g), Some(Rect::new(0.0, 0.0, 30.0, 10.0)));
        assert_eq!(node_bounds(&d, n), Some(Rect::new(20.0, 0.0, 30.0, 10.0)));
        assert_eq!(node_bounds(&d, g1), world_bounds(&d, g1));
        assert_eq!(node_bounds(&d, a), world_bounds(&d, a), "frames keep their own box");
        d.get_mut(n1).unwrap().visible = false;
        assert_eq!(node_bounds(&d, g), Some(Rect::new(0.0, 0.0, 10.0, 10.0)));
        assert_eq!(node_bounds(&d, n), world_bounds(&d, n), "no visible child: own box");
    }

    #[test]
    fn sections_are_artboards_that_hold_artboards_and_layers() {
        let mut d = Document::new(1);
        let page = d.first_page();
        let mut s = NewNode::new(NodeKind::Section, "S", kurbo::Size::new(300.0, 300.0));
        s.fills.push(fill());
        let s = d.insert(page, 0, s).unwrap();
        let mut f = NewNode::new(NodeKind::Frame, "F", kurbo::Size::new(100.0, 100.0));
        f.fills.push(fill());
        let f = d.insert(s, 0, f).unwrap();
        let r = d.insert(f, 0, rect("r", 10.0, 10.0)).unwrap();
        let loose = d.insert(s, 1, rect("loose", 10.0, 10.0)).unwrap();
        assert!(is_artboard(&d, s) && is_artboard(&d, f) && !is_artboard(&d, r) && !is_artboard(&d, loose));
        assert!(!is_container(&d, s) && !is_container(&d, f) && !clips(d.get(s).unwrap()));
        assert!(in_scope(&d, f, None) && in_scope(&d, loose, None) && in_scope(&d, r, None));
        // The interior is canvas: only a stroked outline would be hit; layers inside are.
        assert_eq!(hit_test(&d, Point::new(250.0, 250.0), 0.0), None);
        assert_eq!(hit_test(&d, Point::new(5.0, 5.0), 0.0), Some(loose));
        assert_eq!(select_target(&d, Point::new(5.0, 5.0), 0.0, None, false), Some(loose));
        assert_eq!(snap::artboard_at(&d, Point::new(50.0, 50.0)), Some(f), "a new shape goes into the frame in the section");
        assert_eq!(snap::artboard_at(&d, Point::new(250.0, 250.0)), Some(s));
    }

    #[test]
    fn pages_artboards_and_page_of() {
        let (mut d, [a, g, g1, ..]) = grouped();
        let p1 = d.first_page();
        let p2 = d.insert(d.root(), 1, NewNode::new(NodeKind::Page, "P2", kurbo::Size::ZERO)).unwrap();
        let mut b = NewNode::new(NodeKind::Frame, "B", kurbo::Size::new(200.0, 200.0));
        b.fills.push(fill());
        let b = d.insert(p2, 0, b).unwrap();
        let x = d.insert(p2, 1, rect("x", 10.0, 10.0)).unwrap();
        assert!(is_page(&d, p1) && is_page(&d, p2) && !is_page(&d, a) && !is_page(&d, d.root()));
        assert!(is_page_or_root(&d, d.root()) && is_page_or_root(&d, p2) && !is_page_or_root(&d, g));
        assert!(is_artboard(&d, a) && is_artboard(&d, b) && !is_artboard(&d, x) && !is_artboard(&d, p2));
        assert_eq!([page_of(&d, g1), page_of(&d, a), page_of(&d, x), page_of(&d, p2)], [Some(p1), Some(p1), Some(p2), Some(p2)]);
        assert_eq!(page_of(&d, d.root()), None);
        assert!(!is_container(&d, p2) && !in_scope(&d, p2, None) && in_scope(&d, x, None));
        // Each page is hit-tested on its own: the same point finds different layers.
        assert_eq!(hit_test_in(&d, p2, Point::new(5.0, 5.0), 0.0), Some(x));
        assert_eq!(hit_test_in(&d, p1, Point::new(5.0, 5.0), 0.0), Some(g1));
        assert_eq!(hit_test(&d, Point::new(5.0, 5.0), 0.0), Some(g1), "the first page by default");
        assert_eq!(select_target_in(&d, p2, Point::new(100.0, 1.0), 1.0, None, false), Some(b));
        assert_eq!(draw_order_in(&d, p2), vec![b, x]);
        assert!(!draw_order(&d).contains(&x));
        // Snapping: only the page's own artboards and layers.
        assert_eq!(snap::artboard_at_in(&d, p2, Point::new(50.0, 50.0)), Some(b));
        assert_eq!(snap::artboard_at(&d, Point::new(50.0, 50.0)), Some(a));
        let t = snap::collect_targets(&d, p2, &[], None);
        assert_eq!(t.boxes.len(), 2, "B and x only");
    }

    #[test]
    fn zoom_about_keeps_anchor() {
        let mut v = Viewport { pan: Vec2::new(30.0, -20.0), zoom: 1.5 };
        let anchor = Point::new(200.0, 120.0);
        let before = v.screen_to_world(anchor);
        v.zoom_about(anchor, 2.0);
        assert!((v.zoom - 3.0).abs() < 1e-12);
        assert!(close(v.screen_to_world(anchor), before));
        assert!(close(v.to_affine() * before, anchor));
        // clamping still keeps the anchor fixed
        v.zoom_about(anchor, 1e9);
        assert_eq!(v.zoom, 256.0);
        assert!(close(v.screen_to_world(anchor), before));
        v.zoom_about(anchor, 1e-12);
        assert_eq!(v.zoom, 0.02);
        assert!(close(v.screen_to_world(anchor), before));
        // invalid factors are ignored
        let snap = v;
        v.zoom_about(anchor, f64::NAN);
        v.zoom_about(anchor, -1.0);
        v.zoom_about(anchor, 0.0);
        assert_eq!(v, snap);
    }
}

#[cfg(test)]
mod stroke_hit_tests;
#[cfg(test)]
mod effect_bounds_tests;

#[cfg(test)]
mod structure_tests;
