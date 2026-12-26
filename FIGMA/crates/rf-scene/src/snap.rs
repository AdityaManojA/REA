//! Snapping, spacing and measuring geometry for pointer drags, and ruler tick spacing.
//! Pure functions over world-space rectangles; the app decides when to use them.
//!
//! Every function works on the X axis; the Y axis is the same code run on transposed
//! rectangles (x and y swapped), so both axes behave identically.

use kurbo::{Line, Point, Rect, Vec2};
use rf_model::{Document, GridKind, Guide, GuideAxis, LayoutGrid, NodeId, NodeKind};

use crate::{is_artboard, is_page_or_root, node_bounds};

/// Snap distance in screen pixels.
pub const SNAP_PX: f64 = 5.0;
const EPS: f64 = 1e-6;

/// Snap distance in world units at `zoom`.
pub fn snap_threshold(zoom: f64) -> f64 {
    if zoom.is_finite() && zoom > 0.0 {
        SNAP_PX / zoom
    } else {
        0.0
    }
}

/// One line something can snap to: its position on the axis and, for a node, the extent
/// of that node on the other axis (for drawing the alignment line). Guides have no extent.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Target {
    pub pos: f64,
    pub span: Option<(f64, f64)>,
}

/// Lines to snap to: `x` holds vertical lines (x positions), `y` horizontal ones. `boxes`
/// are the sibling boxes that equal spacing is measured between.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct SnapTargets {
    pub x: Vec<Target>,
    pub y: Vec<Target>,
    pub boxes: Vec<Rect>,
}

impl SnapTargets {
    /// A sibling: its six lines, and its box for equal spacing.
    pub fn add_box(&mut self, r: Rect) {
        self.add_edges(r);
        self.boxes.push(r);
    }

    /// A container: the six lines of its edges and centres (not used for spacing).
    pub fn add_edges(&mut self, r: Rect) {
        for x in [r.x0, r.center().x, r.x1] {
            self.x.push(Target { pos: x, span: Some((r.y0, r.y1)) });
        }
        for y in [r.y0, r.center().y, r.y1] {
            self.y.push(Target { pos: y, span: Some((r.x0, r.x1)) });
        }
    }

    pub fn add_guide(&mut self, g: Guide) {
        let t = Target { pos: g.position, span: None };
        match g.axis {
            GuideAxis::X => self.x.push(t),
            GuideAxis::Y => self.y.push(t),
        }
    }

    /// Lines of a layout grid on `frame`: square cells fill it; columns and rows add both
    /// edges of each track.
    pub fn add_grid(&mut self, frame: Rect, grid: &LayoutGrid) {
        if grid.kind != GridKind::Cells {
            let (tracks, out) = match grid.kind {
                GridKind::Columns => (grid.tracks(frame.x0, frame.width()), &mut self.x),
                _ => (grid.tracks(frame.y0, frame.height()), &mut self.y),
            };
            out.extend(tracks.into_iter().flat_map(|(a, b)| [a, b]).map(|pos| Target { pos, span: None }));
            return;
        }
        let cell = grid.cell;
        if !(cell.is_finite() && cell > 0.0) {
            return;
        }
        let (nx, ny) = (frame.width() / cell, frame.height() / cell);
        if nx > 10_000.0 || ny > 10_000.0 {
            return; // far too dense to be useful
        }
        let mut x = frame.x0 + cell;
        while x < frame.x1 - EPS {
            self.x.push(Target { pos: x, span: None });
            x += cell;
        }
        let mut y = frame.y0 + cell;
        while y < frame.y1 - EPS {
            self.y.push(Target { pos: y, span: None });
            y += cell;
        }
    }

    pub fn len(&self) -> usize {
        self.x.len() + self.y.len()
    }

    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }

    fn transposed(&self) -> SnapTargets {
        SnapTargets { x: self.y.clone(), y: self.x.clone(), boxes: self.boxes.iter().map(|r| t(*r)).collect() }
    }
}

/// True when `id` or one of its ancestors is in `set`.
fn under(doc: &Document, id: NodeId, set: &[NodeId]) -> bool {
    let mut cur = Some(id);
    while let Some(c) = cur {
        if set.contains(&c) {
            return true;
        }
        cur = doc.get(c).and_then(|n| n.parent);
    }
    false
}

/// Snap targets for a drag inside `parent`: the boxes of its visible children (minus the
/// dragged nodes and anything inside them) that meet `visible` (world; `None` = no limit),
/// and, when `parent` is a frame, its own edges and centre lines. Rotated nodes count by
/// their world bounding box. Guides are added by the caller (`add_guide`).
pub fn collect_targets(doc: &Document, parent: NodeId, dragged: &[NodeId], visible: Option<Rect>) -> SnapTargets {
    let mut t = SnapTargets::default();
    let Some(p) = doc.get(parent) else { return t };
    if !is_page_or_root(doc, parent) && matches!(p.kind, NodeKind::Frame | NodeKind::Section) {
        if let Some(b) = node_bounds(doc, parent) {
            t.add_edges(b);
        }
    }
    for &c in &p.children {
        if !doc.get(c).is_some_and(|n| n.visible) || under(doc, c, dragged) {
            continue;
        }
        let Some(b) = node_bounds(doc, c) else { continue };
        if visible.is_some_and(|v| b.x0 > v.x1 || b.x1 < v.x0 || b.y0 > v.y1 || b.y1 < v.y0) {
            continue;
        }
        t.add_box(b);
    }
    t
}

/// [`artboard_at_in`] the first page.
pub fn artboard_at(doc: &Document, world: Point) -> Option<NodeId> {
    artboard_at_in(doc, doc.first_page(), world)
}

/// The top-most visible artboard of `page` containing `world`, if any (where a new shape
/// will go).
pub fn artboard_at_in(doc: &Document, page: NodeId, world: Point) -> Option<NodeId> {
    crate::draw_order_in(doc, page).into_iter().rev().find(|id| {
        doc.get(*id).is_some_and(|n| n.visible) && is_artboard(doc, *id) && crate::world_bounds(doc, *id).is_some_and(|b| b.contains(world))
    })
}

/// Which of a box's three lines on one axis take part in snapping: low edge, centre, high edge.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Edges {
    pub lo: bool,
    pub mid: bool,
    pub hi: bool,
}

impl Edges {
    pub const ALL: Edges = Edges { lo: true, mid: true, hi: true };
    pub const NONE: Edges = Edges { lo: false, mid: false, hi: false };
    pub const LO: Edges = Edges { lo: true, mid: false, hi: false };
    pub const HI: Edges = Edges { lo: false, mid: false, hi: true };
}

/// A gap marker of equal spacing: the gap's segment and its length.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Gap {
    pub line: Line,
    pub value: f64,
}

/// Result of `snap_rect`: the offset to add to the dragged box, which axes snapped, the
/// alignment lines to draw and the equal-spacing gap markers (all world space).
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Snap {
    pub offset: Vec2,
    pub x: bool,
    pub y: bool,
    pub lines: Vec<Line>,
    pub gaps: Vec<Gap>,
}

/// Snaps box `m` to `targets`: per axis independently, the participating lines of `m`
/// (`ex`, `ey`) move to the nearest target line within `threshold` (world units). With
/// `spacing`, equal gaps to the sibling boxes in the same row or column are candidates
/// too (an alignment wins a tie).
pub fn snap_rect(m: Rect, ex: Edges, ey: Edges, targets: &SnapTargets, threshold: f64, spacing: bool) -> Snap {
    let mut out = Snap::default();
    let (dx, lines_x, gaps_x) = snap_axis(m, ex, &targets.x, &targets.boxes, threshold, spacing);
    let tt = targets.transposed();
    let (dy, lines_y, gaps_y) = snap_axis(t(m), ey, &tt.x, &tt.boxes, threshold, spacing);
    out.x = dx.is_some();
    out.y = dy.is_some();
    out.offset = Vec2::new(dx.unwrap_or(0.0), dy.unwrap_or(0.0));
    // Lines are drawn against the snapped box, extended to the matched nodes.
    let fit_x = |l: Line| Line::new((l.p0.x, l.p0.y.min(m.y0 + out.offset.y)), (l.p1.x, l.p1.y.max(m.y1 + out.offset.y)));
    let fit_y = |l: Line| Line::new((l.p0.x.min(m.x0 + out.offset.x), l.p0.y), (l.p1.x.max(m.x1 + out.offset.x), l.p1.y));
    out.lines.extend(lines_x.into_iter().map(fit_x));
    out.lines.extend(lines_y.into_iter().map(|l| fit_y(tl(l))));
    out.gaps = gaps_x;
    out.gaps.extend(gaps_y.into_iter().map(|g| Gap { line: tl(g.line), value: g.value }));
    out
}

fn t(r: Rect) -> Rect {
    Rect::new(r.y0, r.x0, r.y1, r.x1)
}

fn tl(l: Line) -> Line {
    Line::new((l.p0.y, l.p0.x), (l.p1.y, l.p1.x))
}

/// X axis of `snap_rect`: the offset, vertical lines (x fixed, y spanning only the matched
/// nodes; the caller extends them over the dragged box) and gap markers.
fn snap_axis(m: Rect, e: Edges, targets: &[Target], boxes: &[Rect], thr: f64, spacing: bool) -> (Option<f64>, Vec<Line>, Vec<Gap>) {
    let own: Vec<f64> = [(e.lo, m.x0), (e.mid, m.center().x), (e.hi, m.x1)].iter().filter(|(on, _)| *on).map(|(_, v)| *v).collect();
    let mut best: Option<f64> = None;
    for v in &own {
        for tg in targets {
            let d = tg.pos - v;
            if d.abs() <= thr && best.is_none_or(|b| d.abs() < b.abs()) {
                best = Some(d);
            }
        }
    }
    let gap = if spacing && e == Edges::ALL { equal_spacing(m, boxes, thr) } else { None };
    if let Some((d, gaps)) = gap {
        if best.is_none_or(|b| d.abs() < b.abs() - EPS) {
            return (Some(d), Vec::new(), gaps);
        }
    }
    let Some(d) = best else { return (None, Vec::new(), Vec::new()) };
    // Every target line that one of the moved lines now sits on, merged per position.
    let mut lines: Vec<Line> = Vec::new();
    for v in &own {
        for tg in targets.iter().filter(|tg| (tg.pos - (v + d)).abs() < EPS) {
            let (a, b) = tg.span.unwrap_or((f64::INFINITY, f64::NEG_INFINITY));
            match lines.iter_mut().find(|l| (l.p0.x - tg.pos).abs() < EPS) {
                Some(l) => {
                    l.p0.y = l.p0.y.min(a);
                    l.p1.y = l.p1.y.max(b);
                }
                None => lines.push(Line::new((tg.pos, a), (tg.pos, b))),
            }
        }
    }
    (Some(d), lines, Vec::new())
}

/// Equal-spacing snap of `m` on X among the `boxes` that share its row (overlap it on Y):
/// between two neighbours with equal gaps on both sides, or after / before a pair at the
/// pair's gap. The nearest candidate within `thr`: its offset and gap markers.
fn equal_spacing(m: Rect, boxes: &[Rect], thr: f64) -> Option<(f64, Vec<Gap>)> {
    let mut row: Vec<Rect> = boxes.iter().copied().filter(|b| b.y0 < m.y1 && b.y1 > m.y0).collect();
    row.sort_by(|a, b| a.x0.total_cmp(&b.x0));
    let w = m.width();
    // Height at which a gap marker between `a` and `b` is drawn: the middle of the span
    // the two boxes and the dragged box share, else the dragged box's middle.
    let y_of = |a: Rect, b: Rect, dy: f64| {
        let (lo, hi) = (a.y0.max(b.y0), a.y1.min(b.y1));
        let (lo, hi) = (lo.max(m.y0 + dy), hi.min(m.y1 + dy));
        if lo <= hi { (lo + hi) / 2.0 } else { m.center().y }
    };
    let gap = |x0: f64, x1: f64, y: f64| Gap { line: Line::new((x0, y), (x1, y)), value: x1 - x0 };
    let mut best: Option<(f64, Vec<Gap>)> = None;
    let mut consider = |x0: f64, gaps: Vec<Gap>| {
        let d = x0 - m.x0;
        if d.abs() <= thr && best.as_ref().is_none_or(|(b, _)| d.abs() < b.abs()) {
            best = Some((d, gaps));
        }
    };
    let free = |lo: f64, hi: f64| !row.iter().any(|r| r.x0 < hi - EPS && r.x1 > lo + EPS);
    for pair in row.windows(2) {
        let (a, b) = (pair[0], pair[1]);
        let g = b.x0 - a.x1;
        if g < -EPS {
            continue;
        }
        let y = y_of(a, b, 0.0);
        // Between: equal gaps either side.
        let inner = (g - w) / 2.0;
        if inner >= 0.0 {
            let x0 = a.x1 + inner;
            consider(x0, vec![gap(a.x1, x0, y), gap(x0 + w, b.x0, y)]);
        }
        // After b, at the pair's gap (only if nothing is in the way).
        let x0 = b.x1 + g;
        if free(b.x1, x0 + w) {
            consider(x0, vec![gap(a.x1, b.x0, y), gap(b.x1, x0, y)]);
        }
        // Before a.
        let x0 = a.x0 - g - w;
        if free(x0, a.x0) {
            consider(x0, vec![gap(x0 + w, a.x0, y), gap(a.x1, b.x0, y)]);
        }
    }
    best
}

/// A measurement: a segment between two boxes and its length (world units).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Measure {
    pub line: Line,
    pub value: f64,
}

/// Distances between the selection box `sel` and another box `other`, as drawn while Alt is
/// held. Apart on an axis: the gap between the facing edges, at the middle of the span both
/// boxes share on the other axis (else at `sel`'s middle). Overlapping on both axes (one
/// inside the other, or intersecting): the distance between each pair of matching edges.
pub fn measure(sel: Rect, other: Rect) -> Vec<Measure> {
    let mut out = measure_x(sel, other);
    out.extend(measure_x(t(sel), t(other)).into_iter().map(|m| Measure { line: tl(m.line), value: m.value }));
    out
}

fn measure_x(s: Rect, o: Rect) -> Vec<Measure> {
    let seg = |x0: f64, x1: f64, y: f64| Measure { line: Line::new((x0.min(x1), y), (x0.max(x1), y)), value: (x1 - x0).abs() };
    let (lo, hi) = (s.y0.max(o.y0), s.y1.min(o.y1));
    let y = if lo <= hi { (lo + hi) / 2.0 } else { s.center().y };
    if s.x1 <= o.x0 {
        return vec![seg(s.x1, o.x0, y)];
    }
    if o.x1 <= s.x0 {
        return vec![seg(o.x1, s.x0, y)];
    }
    if lo > hi {
        return Vec::new(); // apart vertically only: the Y pass measures that
    }
    [seg(o.x0, s.x0, y), seg(s.x1, o.x1, y)].into_iter().filter(|m| m.value > EPS).collect()
}

/// Spacing of labelled ruler ticks: the smallest 1, 2, 5 × 10^k world step that is at
/// least `min_px` screen pixels apart at `zoom`.
pub fn ruler_step(zoom: f64, min_px: f64) -> f64 {
    let raw = min_px / zoom;
    if !(raw.is_finite() && raw > 0.0) {
        return 1.0;
    }
    let e = 10f64.powf(raw.log10().floor());
    [1.0, 2.0, 5.0, 10.0, 20.0].into_iter().map(|k| k * e).find(|s| *s >= raw * (1.0 - 1e-9)).unwrap_or(10.0 * e)
}

#[cfg(test)]
mod tests;
