//! Point editing of vector nodes: a path as anchors with optional Bézier handles, the edits
//! of vector edit mode (move, insert, delete, corner/smooth) and the editor commands that
//! store an edited path while keeping the shape where it is on screen.

use kurbo::{Affine, BezPath, CubicBez, ParamCurve, ParamCurveNearest, PathEl, Point, Shape, Size, Vec2};
use rf_model::{Color, NewNode, NodeId, NodeKind, NodeProps, Paint, Stroke};

use crate::{invertible, set_geometry, Editor, Op};

/// Two points closer than this are the same point.
const SAME: f64 = 1e-9;

/// One point of a path with its handles (absent = the segment on that side is straight
/// there). `smooth` points keep their two handles opposite each other.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Anchor {
    pub p: Point,
    pub h_in: Option<Point>,
    pub h_out: Option<Point>,
    pub smooth: bool,
}

impl Anchor {
    pub fn corner(p: Point) -> Self {
        Anchor { p, h_in: None, h_out: None, smooth: false }
    }
}

/// A run of anchors joined by segments; a closed one also joins the last to the first.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct SubPath {
    pub anchors: Vec<Anchor>,
    pub closed: bool,
}

/// A vector node's path as editable anchors. Quadratic segments become cubic ones.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct VectorPath {
    pub subpaths: Vec<SubPath>,
}

/// An anchor: subpath and index within it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct PointRef {
    pub sub: usize,
    pub index: usize,
}

/// What of an anchor is grabbed.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Part {
    Anchor,
    In,
    Out,
}

/// A segment: subpath, index of its first anchor and the curve parameter of a point on it.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct SegmentHit {
    pub sub: usize,
    pub index: usize,
    pub t: f64,
}

fn same(a: Point, b: Point) -> bool {
    (a - b).hypot() <= SAME
}

/// A handle on its anchor's point is no handle.
fn handle(h: Point, p: Point) -> Option<Point> {
    (!same(h, p)).then_some(h)
}

/// Both handles present and pointing in opposite directions.
fn opposite(a: &Anchor) -> bool {
    let (Some(i), Some(o)) = (a.h_in, a.h_out) else { return false };
    let (u, v) = (i - a.p, o - a.p);
    let (lu, lv) = (u.hypot(), v.hypot());
    u.cross(v).abs() <= 1e-6 * lu * lv && u.dot(v) < 0.0
}

impl SubPath {
    /// The segments as (first anchor, second anchor) index pairs, in order.
    pub fn segments(&self) -> impl Iterator<Item = (usize, usize)> + '_ {
        let n = self.anchors.len();
        let last = if self.closed && n > 1 { n } else { n.saturating_sub(1) };
        (0..last).map(move |i| (i, (i + 1) % n))
    }

    /// Segment `i → j` as a cubic (a straight one has its handles on its ends).
    pub fn cubic(&self, i: usize, j: usize) -> CubicBez {
        let (a, b) = (&self.anchors[i], &self.anchors[j]);
        CubicBez::new(a.p, a.h_out.unwrap_or(a.p), b.h_in.unwrap_or(b.p), b.p)
    }

    fn straight(&self, i: usize, j: usize) -> bool {
        self.anchors[i].h_out.is_none() && self.anchors[j].h_in.is_none()
    }
}

impl VectorPath {
    pub fn from_bez(path: &BezPath) -> Self {
        let mut subs: Vec<SubPath> = Vec::new();
        let mut last = Point::ZERO;
        for el in path.elements() {
            match *el {
                PathEl::MoveTo(p) => subs.push(SubPath { anchors: vec![Anchor::corner(p)], closed: false }),
                PathEl::ClosePath => {
                    if let Some(s) = subs.last_mut() {
                        s.closed = true;
                        // An explicit segment back to the start: the start takes its handle.
                        if s.anchors.len() > 1 && same(s.anchors[s.anchors.len() - 1].p, s.anchors[0].p) {
                            let end = s.anchors.pop().map(|a| a.h_in);
                            s.anchors[0].h_in = end.flatten();
                        }
                    }
                    // A path may go on after a close without a move.
                    let start = subs.last().and_then(|s| s.anchors.first()).map_or(last, |a| a.p);
                    last = start;
                    continue;
                }
                PathEl::LineTo(p) | PathEl::QuadTo(_, p) | PathEl::CurveTo(_, _, p) => {
                    if subs.last().is_none_or(|s| s.closed) {
                        subs.push(SubPath { anchors: vec![Anchor::corner(last)], closed: false });
                    }
                    let Some(s) = subs.last_mut() else { continue };
                    let prev = s.anchors.len() - 1;
                    let a = s.anchors[prev].p;
                    let (c1, c2) = match *el {
                        PathEl::QuadTo(c, _) => (Some(a + (c - a) * (2.0 / 3.0)), Some(p + (c - p) * (2.0 / 3.0))),
                        PathEl::CurveTo(c1, c2, _) => (Some(c1), Some(c2)),
                        _ => (None, None),
                    };
                    s.anchors[prev].h_out = c1.and_then(|c| handle(c, a));
                    s.anchors.push(Anchor { p, h_in: c2.and_then(|c| handle(c, p)), h_out: None, smooth: false });
                }
            }
            if let Some(a) = subs.last().and_then(|s| s.anchors.last()) {
                last = a.p;
            }
        }
        for a in subs.iter_mut().flat_map(|s| s.anchors.iter_mut()) {
            a.smooth = opposite(a);
        }
        VectorPath { subpaths: subs }
    }

    pub fn to_bez(&self) -> BezPath {
        let mut out = BezPath::new();
        for s in &self.subpaths {
            let Some(first) = s.anchors.first() else { continue };
            out.move_to(first.p);
            for (i, j) in s.segments() {
                let closing = j == 0;
                if s.straight(i, j) {
                    if !closing {
                        out.line_to(s.anchors[j].p);
                    }
                } else {
                    let c = s.cubic(i, j);
                    out.curve_to(c.p1, c.p2, c.p3);
                }
            }
            if s.closed {
                out.close_path();
            }
        }
        out
    }

    /// Number of anchors.
    pub fn len(&self) -> usize {
        self.subpaths.iter().map(|s| s.anchors.len()).sum()
    }

    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }

    pub fn anchor(&self, r: PointRef) -> Option<&Anchor> {
        self.subpaths.get(r.sub)?.anchors.get(r.index)
    }

    fn anchor_mut(&mut self, r: PointRef) -> Option<&mut Anchor> {
        self.subpaths.get_mut(r.sub)?.anchors.get_mut(r.index)
    }

    /// Every anchor, in order.
    pub fn refs(&self) -> impl Iterator<Item = PointRef> + '_ {
        self.subpaths.iter().enumerate().flat_map(|(sub, s)| (0..s.anchors.len()).map(move |index| PointRef { sub, index }))
    }

    /// The same path with every point mapped by `a`.
    pub fn transformed(&self, a: Affine) -> Self {
        let mut out = self.clone();
        for x in out.subpaths.iter_mut().flat_map(|s| s.anchors.iter_mut()) {
            x.p = a * x.p;
            x.h_in = x.h_in.map(|h| a * h);
            x.h_out = x.h_out.map(|h| a * h);
        }
        out
    }

    /// The anchors next to `r` along its subpath (previous, next).
    fn neighbours(&self, r: PointRef) -> (Option<usize>, Option<usize>) {
        let Some(s) = self.subpaths.get(r.sub) else { return (None, None) };
        let n = s.anchors.len();
        let prev = if r.index > 0 { Some(r.index - 1) } else { (s.closed && n > 2).then(|| n - 1) };
        let next = if r.index + 1 < n { Some(r.index + 1) } else { (s.closed && n > 2).then_some(0) };
        (prev, next)
    }

    /// The handles shown for the selected anchors: their own and those of their neighbours
    /// on the segments joining them, as (anchor, which, handle position).
    pub fn shown_handles(&self, selected: &[PointRef]) -> Vec<(PointRef, Part, Point)> {
        let mut out = Vec::new();
        let mut add = |r: PointRef, part: Part| {
            let Some(a) = self.anchor(r) else { return };
            let h = if part == Part::In { a.h_in } else { a.h_out };
            if let Some(h) = h.filter(|_| !out.iter().any(|(q, p, _)| *q == r && *p == part)) {
                out.push((r, part, h));
            }
        };
        for &r in selected {
            add(r, Part::In);
            add(r, Part::Out);
            let (prev, next) = self.neighbours(r);
            if let Some(i) = prev {
                add(PointRef { sub: r.sub, index: i }, Part::Out);
            }
            if let Some(i) = next {
                add(PointRef { sub: r.sub, index: i }, Part::In);
            }
        }
        out
    }

    /// The handle (of `shown`) or anchor within `tol` of `p`; handles first, then the
    /// nearest anchor.
    pub fn hit(&self, p: Point, tol: f64, shown: &[(PointRef, Part, Point)]) -> Option<(PointRef, Part)> {
        if let Some((r, part, _)) = shown.iter().find(|(_, _, h)| (*h - p).hypot() <= tol) {
            return Some((*r, *part));
        }
        self.refs()
            .filter_map(|r| Some((r, (self.anchor(r)?.p - p).hypot())))
            .filter(|(_, d)| *d <= tol)
            .min_by(|a, b| a.1.total_cmp(&b.1))
            .map(|(r, _)| (r, Part::Anchor))
    }

    /// The segment within `tol` of `p` (the nearest), with the parameter of the nearest point.
    pub fn hit_segment(&self, p: Point, tol: f64) -> Option<SegmentHit> {
        let mut best: Option<(SegmentHit, f64)> = None;
        for (sub, s) in self.subpaths.iter().enumerate() {
            for (i, j) in s.segments() {
                let near = s.cubic(i, j).nearest(p, 1e-6);
                if near.distance_sq <= tol * tol && best.is_none_or(|(_, d)| near.distance_sq < d) {
                    best = Some((SegmentHit { sub, index: i, t: near.t }, near.distance_sq));
                }
            }
        }
        best.map(|(h, _)| h)
    }

    /// Splits the segment after anchor `hit.index` at `hit.t` without changing its shape; the
    /// new anchor (smooth on a curve, a corner on a straight segment).
    pub fn insert(&mut self, hit: SegmentHit) -> Option<PointRef> {
        let s = self.subpaths.get_mut(hit.sub)?;
        let n = s.anchors.len();
        let (i, j) = s.segments().find(|(i, _)| *i == hit.index)?;
        let t = hit.t.clamp(0.0, 1.0);
        let at = i + 1;
        let new = if s.straight(i, j) {
            Anchor::corner(s.anchors[i].p.lerp(s.anchors[j].p, t))
        } else {
            let c = s.cubic(i, j);
            let (l, r) = (c.subsegment(0.0..t), c.subsegment(t..1.0));
            s.anchors[i].h_out = handle(l.p1, l.p0);
            s.anchors[j].h_in = handle(r.p2, r.p3);
            Anchor { p: l.p3, h_in: handle(l.p2, l.p3), h_out: handle(r.p1, r.p0), smooth: true }
        };
        s.anchors.insert(at.min(n), new);
        Some(PointRef { sub: hit.sub, index: at.min(n) })
    }

    /// Moves the anchors (with their handles) by `d`.
    pub fn move_anchors(&mut self, refs: &[PointRef], d: Vec2) {
        for &r in refs {
            if let Some(a) = self.anchor_mut(r) {
                a.p += d;
                a.h_in = a.h_in.map(|h| h + d);
                a.h_out = a.h_out.map(|h| h + d);
            }
        }
    }

    /// Puts a handle at `to`. A smooth anchor's other handle mirrors it (same length,
    /// opposite direction) unless `break_symmetry`, which makes the anchor a corner.
    pub fn move_handle(&mut self, r: PointRef, part: Part, to: Point, break_symmetry: bool) {
        let Some(a) = self.anchor_mut(r) else { return };
        let mirror = (a.smooth && !break_symmetry).then_some(a.p + (a.p - to));
        match part {
            Part::In => {
                a.h_in = handle(to, a.p);
                a.h_out = mirror.or(a.h_out);
            }
            Part::Out => {
                a.h_out = handle(to, a.p);
                a.h_in = mirror.or(a.h_in);
            }
            Part::Anchor => {}
        }
        if break_symmetry {
            a.smooth = false;
        }
    }

    /// Removes the anchors; a subpath left with fewer than two anchors goes too. The
    /// segments either side of a removed anchor become one, keeping the outer handles.
    pub fn delete(&mut self, refs: &[PointRef]) {
        for (sub, s) in self.subpaths.iter_mut().enumerate() {
            let mut index = 0;
            s.anchors.retain(|_| {
                let keep = !refs.contains(&PointRef { sub, index });
                index += 1;
                keep
            });
        }
        self.subpaths.retain(|s| s.anchors.len() >= 2);
    }

    /// Double-click on an anchor: a smooth one becomes a corner (no handles); a corner gets
    /// opposite handles along the line between its neighbours, a third of the way to each.
    pub fn toggle_smooth(&mut self, r: PointRef) {
        let (prev, next) = self.neighbours(r);
        let Some(s) = self.subpaths.get(r.sub) else { return };
        let Some(a) = s.anchors.get(r.index).copied() else { return };
        let pp = prev.map(|i| s.anchors[i].p);
        let np = next.map(|i| s.anchors[i].p);
        let Some(x) = self.anchor_mut(r) else { return };
        if a.smooth || a.h_in.is_some() || a.h_out.is_some() {
            (x.h_in, x.h_out, x.smooth) = (None, None, false);
            return;
        }
        let dir = match (pp, np) {
            (Some(p), Some(n)) => n - p,
            (None, Some(n)) => n - a.p,
            (Some(p), None) => a.p - p,
            (None, None) => return,
        };
        let len = dir.hypot();
        if len <= SAME {
            return;
        }
        let u = dir / len;
        let back = pp.map_or(len, |p| (a.p - p).hypot()) / 3.0;
        let fwd = np.map_or(len, |n| (n - a.p).hypot()) / 3.0;
        (x.h_in, x.h_out, x.smooth) = (Some(a.p - u * back), Some(a.p + u * fwd), true);
    }
}

/// Black, for strokes of new open paths.
const BLACK: Color = Color { r: 0.0, g: 0.0, b: 0.0, a: 1.0 };
/// Grey, the fill of new shapes.
const GREY: Color = Color { r: 0.5, g: 0.5, b: 0.5, a: 1.0 };

/// `path` moved so its bounds start at the origin, with those bounds.
fn normalised(path: &BezPath) -> (BezPath, kurbo::Rect) {
    let bb = path.bounding_box();
    (Affine::translate(-bb.origin().to_vec2()) * path, bb)
}

fn finite_path(path: &BezPath) -> bool {
    let ok = |p: Point| p.x.is_finite() && p.y.is_finite();
    path.elements().iter().all(|el| match *el {
        PathEl::MoveTo(a) | PathEl::LineTo(a) => ok(a),
        PathEl::QuadTo(a, b) => ok(a) && ok(b),
        PathEl::CurveTo(a, b, c) => ok(a) && ok(b) && ok(c),
        PathEl::ClosePath => true,
    })
}

impl Editor {
    /// Adds a vector node drawn with the pen (`world` in world space) on the artboard under
    /// its first point, else on the page, as one undo step, and selects it. A closed path gets
    /// the grey fill of new shapes, an open one the 2-unit black stroke of new lines. None for
    /// fewer than two points, non-finite points, or while busy.
    pub fn add_vector(&mut self, world: &BezPath) -> Option<NodeId> {
        if self.busy() || VectorPath::from_bez(world).len() < 2 || !finite_path(world) {
            return None;
        }
        let closed = world.elements().contains(&PathEl::ClosePath);
        let (path, bb) = normalised(world);
        let mut new = NewNode::new(NodeKind::Vector, self.next_default_name("Vector"), Size::new(bb.width(), bb.height()));
        new.transform = Affine::translate(bb.origin().to_vec2());
        new.props = NodeProps::Vector { path };
        if closed {
            new.fills.push(Paint::Solid(GREY));
        } else {
            new.strokes.push(Stroke { paint: Paint::Solid(BLACK), width: 2.0, ..Default::default() });
        }
        let anchor = world.elements().first().and_then(|el| el.end_point()).unwrap_or_default();
        self.insert_new(anchor, new)
    }

    /// Stores `path` (in the local space given by `frame`, a transform relative to the
    /// node's parent) as vector node `id`'s path. The node's origin moves to the path's
    /// top-left and its size becomes the path's, so its bounds stay tight while the shape
    /// stays where it is on screen. One undo step, or part of an open property-edit session
    /// (`begin_paint_edit`: one step per drag). False (nothing changed) when `id` is not a
    /// vector, the path or `frame` is not finite or `frame` cannot be inverted, or while busy.
    pub fn set_vector_path(&mut self, id: NodeId, frame: Affine, path: &BezPath) -> bool {
        let frame_ok = frame.as_coeffs().iter().all(|v| v.is_finite()) && invertible(frame);
        if self.busy() || !frame_ok || !finite_path(path) {
            return false;
        }
        let Some(n) = self.doc.get(id).filter(|n| n.kind == NodeKind::Vector) else { return false };
        let (local, bb) = normalised(path);
        let old_props = n.props.clone();
        let old_geometry = (n.transform, n.size);
        let new_props = NodeProps::Vector { path: local };
        let new_geometry = (frame * Affine::translate(bb.origin().to_vec2()), Size::new(bb.width(), bb.height()));
        if old_props == new_props && old_geometry == new_geometry {
            return false;
        }
        crate::set_props(&mut self.doc, id, &new_props);
        set_geometry(&mut self.doc, id, new_geometry);
        self.commit_property(vec![
            Op::SetProps { node: id, old: old_props, new: new_props },
            Op::SetGeometry { node: id, old: old_geometry, new: new_geometry },
        ]);
        true
    }

    /// Vector node `id`'s path as editable anchors (in its local space), with its local
    /// transform. None for any other node.
    pub fn vector_path(&self, id: NodeId) -> Option<(VectorPath, Affine)> {
        let n = self.doc.get(id)?;
        match &n.props {
            NodeProps::Vector { path } if n.kind == NodeKind::Vector => Some((VectorPath::from_bez(path), n.transform)),
            _ => None,
        }
    }
}

#[cfg(test)]
#[path = "vector_edit_tests.rs"]
mod tests;
