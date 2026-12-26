//! Editor overlay: selection outline and handles, marquee, in-progress shape, ruler guides,
//! layout grids, snapping lines, Alt distance measurements, Inspect mode's hover outline
//! and spacing bands, and auto layout's padding and gap handles. Never part of an export.
//!
//! Inputs are in world space; everything is drawn in screen space so line widths and
//! handle sizes stay constant at any zoom.

use kurbo::{Affine, Ellipse, Line, Point, Rect, Stroke, Vec2};
use rf_model::GuideAxis;
use rf_scene::Viewport;
use vello::peniko::{Color, Fill};
use vello::Scene;

pub const SELECTION_BLUE: Color = Color::from_rgba8(24, 119, 242, 255);
const MARQUEE_FILL: Color = Color::from_rgba8(24, 119, 242, 40);
const WHITE: Color = Color::from_rgba8(255, 255, 255, 255);
/// Handle side length, screen pixels.
pub const HANDLE_PX: f64 = 8.0;
/// Ruler guides.
pub const GUIDE_COLOR: Color = Color::from_rgba8(242, 72, 34, 255);
/// The guide being dragged or the selected guide.
pub const GUIDE_ACTIVE: Color = Color::from_rgba8(255, 140, 0, 255);
/// Smart guides: alignment lines and equal-spacing markers while snapping.
pub const SNAP_COLOR: Color = Color::from_rgba8(255, 0, 170, 255);
/// Alt distance measurements.
pub const MEASURE_COLOR: Color = Color::from_rgba8(242, 72, 34, 255);
/// Inspect mode's padding and gap bands.
const SPACING_FILL: Color = Color::from_rgba8(242, 72, 34, 56);
/// Half-length of the end ticks on gap and measurement lines, screen pixels.
const TICK_PX: f64 = 3.0;
/// Guides are drawn this far either side of the origin, screen pixels (past any window).
const GUIDE_REACH_PX: f64 = 1.0e5;
/// Layout grid lines are drawn up to this far from the window's corner, screen pixels.
const GRID_SCREEN_PX: f64 = 16_384.0;

/// A shape being drawn with a shape tool, in world space.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Draft {
    Rectangle(Rect),
    Ellipse(Rect),
    Line(Point, Point),
}

/// A ruler guide to draw: `position` in world units on `axis`.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct GuideMark {
    pub axis: GuideAxis,
    pub position: f64,
    /// Being dragged or selected.
    pub active: bool,
}

/// What a layout grid draws over a frame.
#[derive(Debug, Clone, PartialEq)]
pub enum GridShape {
    /// Lines every `cell` world units.
    Cells(f64),
    /// Filled bands: the (start, end) of each column, or of each row, in world units.
    Columns(Vec<(f64, f64)>),
    Rows(Vec<(f64, f64)>),
}

/// A layout grid over a frame's world bounds.
#[derive(Debug, Clone, PartialEq)]
pub struct GridMark {
    pub frame: Rect,
    pub shape: GridShape,
    pub color: Color,
}

/// What to draw on top of the document. All geometry is in world space.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Overlay {
    pub selection: Option<Rect>,
    /// The rotation origin handle (world).
    pub origin: Option<Point>,
    pub marquee: Option<Rect>,
    pub draft: Option<Draft>,
    pub guides: Vec<GuideMark>,
    pub grids: Vec<GridMark>,
    /// Smart-guide alignment lines.
    pub snap_lines: Vec<Line>,
    /// Equal-spacing gap markers (drawn with end ticks).
    pub gaps: Vec<Line>,
    /// Alt distance measurements (drawn with end ticks).
    pub measures: Vec<Line>,
    /// The pen's path in progress or vector edit mode's points.
    pub vector: Option<crate::vector_overlay::VectorMarks>,
    /// Inspect mode: the hovered layer's outline.
    pub hover: Option<Rect>,
    /// Inspect mode, or a padding or gap handle hovered or dragged: an auto-layout frame's
    /// padding and gaps, as translucent bands.
    pub spacing: Vec<Rect>,
    /// The selected auto-layout frame's padding and gap handles: short bars.
    pub spacing_handles: Vec<Line>,
    /// Prototype editing: connections, the connect handle, a connection being dragged.
    pub proto: Option<crate::proto_overlay::ProtoMarks>,
}

/// A world segment in screen space; horizontal and vertical ones sit on pixel centres so
/// 1 px lines stay crisp.
fn screen_line(view: &Viewport, l: Line) -> Line {
    let t = view.to_affine();
    let (mut a, mut b) = (t * l.p0, t * l.p1);
    let c = |v: f64| v.round() + 0.5;
    if (a.x - b.x).abs() < 1e-9 {
        (a.x, b.x) = (c(a.x), c(a.x));
    }
    if (a.y - b.y).abs() < 1e-9 {
        (a.y, b.y) = (c(a.y), c(a.y));
    }
    Line::new(a, b)
}

/// A segment with short perpendicular ticks at both ends, in screen space.
fn ticked(out: &mut Scene, view: &Viewport, l: Line, color: Color) {
    let s = screen_line(view, l);
    let line = Stroke::new(1.0);
    out.stroke(&line, Affine::IDENTITY, color, None, &s);
    let d = s.p1 - s.p0;
    let len = d.hypot();
    if len < 1e-9 {
        return;
    }
    let n = Vec2::new(-d.y, d.x) / len * TICK_PX;
    for p in [s.p0, s.p1] {
        out.stroke(&line, Affine::IDENTITY, color, None, &Line::new(p - n, p + n));
    }
}

/// A frame's layout grid, in screen space: bands for columns and rows, lines for square cells
/// (skipped when they are under 4 px apart).
/// Only lines within `0..GRID_SCREEN_PX` are drawn (a frame can be far larger on screen).
fn grid(out: &mut Scene, view: &Viewport, g: &GridMark) {
    let r = view.to_affine().transform_rect_bbox(g.frame);
    let clip = |a: f64, b: f64| (a.max(-1.0), b.min(GRID_SCREEN_PX));
    let (bands, columns) = match &g.shape {
        GridShape::Cells(_) => (&[][..], false),
        GridShape::Columns(t) => (&t[..], true),
        GridShape::Rows(t) => (&t[..], false),
    };
    let (y0, y1) = clip(r.y0, r.y1);
    let (x0, x1) = clip(r.x0, r.x1);
    for (a, b) in bands {
        let band = if columns {
            let (a, b) = clip(r.x0 + (a - g.frame.x0) * view.zoom, r.x0 + (b - g.frame.x0) * view.zoom);
            Rect::new(a, y0, b, y1)
        } else {
            let (a, b) = clip(r.y0 + (a - g.frame.y0) * view.zoom, r.y0 + (b - g.frame.y0) * view.zoom);
            Rect::new(x0, a, x1, b)
        };
        if band.width() > 0.0 && band.height() > 0.0 {
            out.fill(Fill::NonZero, Affine::IDENTITY, g.color, None, &band);
        }
    }
    let GridShape::Cells(cell) = g.shape else { return };
    let step = cell * view.zoom;
    if !(step.is_finite() && step >= 4.0) {
        return;
    }
    let line = Stroke::new(1.0);
    // Lines k = 1, 2, ... after the frame's low edge, from the first one on screen.
    let lines = |lo: f64, hi: f64, from: f64| {
        let first = ((from - lo) / step).ceil().max(1.0) as i64;
        (first..).map(move |k| lo + k as f64 * step).take_while(move |v| *v < hi - 1e-6)
    };
    for x in lines(r.x0, x1.min(r.x1), x0) {
        let px = x.round() + 0.5;
        out.stroke(&line, Affine::IDENTITY, g.color, None, &Line::new((px, y0), (px, y1)));
    }
    for y in lines(r.y0, y1.min(r.y1), y0) {
        let py = y.round() + 0.5;
        out.stroke(&line, Affine::IDENTITY, g.color, None, &Line::new((x0, py), (x1, py)));
    }
}

/// Corners and edge midpoints of `r`, clockwise from the top-left.
fn handle_points(r: Rect) -> [Point; 8] {
    let (cx, cy) = ((r.x0 + r.x1) / 2.0, (r.y0 + r.y1) / 2.0);
    [
        Point::new(r.x0, r.y0),
        Point::new(cx, r.y0),
        Point::new(r.x1, r.y0),
        Point::new(r.x1, cy),
        Point::new(r.x1, r.y1),
        Point::new(cx, r.y1),
        Point::new(r.x0, r.y1),
        Point::new(r.x0, cy),
    ]
}

/// World rect to screen rect, snapped to pixel centres so 1 px lines stay crisp.
fn to_screen(view: &Viewport, r: Rect) -> Rect {
    let r = view.to_affine().transform_rect_bbox(r);
    let snap = |v: f64| v.round() + 0.5;
    Rect::new(snap(r.x0), snap(r.y0), snap(r.x1), snap(r.y1))
}

/// Appends the overlay to `out`; call after `build_scene`.
pub fn build_overlay(overlay: &Overlay, view: &Viewport, out: &mut Scene) {
    let line = Stroke::new(1.0);
    let id = Affine::IDENTITY;
    for g in &overlay.grids {
        grid(out, view, g);
    }
    for g in &overlay.guides {
        let t = view.to_affine();
        let color = if g.active { GUIDE_ACTIVE } else { GUIDE_COLOR };
        let l = match g.axis {
            GuideAxis::X => {
                let x = (t * Point::new(g.position, 0.0)).x.round() + 0.5;
                Line::new((x, -GUIDE_REACH_PX), (x, GUIDE_REACH_PX))
            }
            GuideAxis::Y => {
                let y = (t * Point::new(0.0, g.position)).y.round() + 0.5;
                Line::new((-GUIDE_REACH_PX, y), (GUIDE_REACH_PX, y))
            }
        };
        out.stroke(&line, id, color, None, &l);
    }
    for l in &overlay.snap_lines {
        out.stroke(&line, id, SNAP_COLOR, None, &screen_line(view, *l));
    }
    for l in &overlay.gaps {
        ticked(out, view, *l, SNAP_COLOR);
    }
    for r in &overlay.spacing {
        out.fill(Fill::NonZero, id, SPACING_FILL, None, &view.to_affine().transform_rect_bbox(*r));
    }
    for l in &overlay.spacing_handles {
        let s = screen_line(view, *l);
        out.stroke(&Stroke::new(4.0), id, WHITE, None, &s);
        out.stroke(&Stroke::new(2.0), id, MEASURE_COLOR, None, &s);
    }
    if let Some(h) = overlay.hover {
        out.stroke(&line, id, SELECTION_BLUE, None, &to_screen(view, h));
    }
    for l in &overlay.measures {
        ticked(out, view, *l, MEASURE_COLOR);
    }
    if let Some(m) = overlay.marquee {
        let r = to_screen(view, m);
        out.fill(Fill::NonZero, id, MARQUEE_FILL, None, &r);
        out.stroke(&line, id, SELECTION_BLUE, None, &r);
    }
    if let Some(d) = overlay.draft {
        match d {
            Draft::Rectangle(r) => out.stroke(&line, id, SELECTION_BLUE, None, &to_screen(view, r)),
            Draft::Ellipse(r) => {
                let r = to_screen(view, r);
                out.stroke(&line, id, SELECTION_BLUE, None, &Ellipse::from_rect(r));
            }
            Draft::Line(a, b) => {
                let t = view.to_affine();
                out.stroke(&line, id, SELECTION_BLUE, None, &Line::new(t * a, t * b));
            }
        }
    }
    if let Some(v) = &overlay.vector {
        crate::vector_overlay::draw(v, view, out);
    }
    if let Some(p) = &overlay.proto {
        crate::proto_overlay::draw(p, view, out);
    }
    if let Some(s) = overlay.selection {
        let r = to_screen(view, s);
        out.stroke(&line, id, SELECTION_BLUE, None, &r);
        let half = HANDLE_PX / 2.0;
        for p in handle_points(r) {
            let h = Rect::new(p.x - half, p.y - half, p.x + half, p.y + half);
            out.fill(Fill::NonZero, id, WHITE, None, &h);
            out.stroke(&line, id, SELECTION_BLUE, None, &h);
        }
    }
    if let Some(at) = overlay.origin {
        let p = view.to_affine() * at;
        let ring = vello::kurbo::Circle::new(p, 4.0);
        out.fill(Fill::NonZero, id, WHITE, None, &ring);
        out.stroke(&line, id, SELECTION_BLUE, None, &ring);
        for (dx, dy) in [(8.0, 0.0), (0.0, 8.0)] {
            let arm = Line::new((p.x - dx, p.y - dy), (p.x + dx, p.y + dy));
            out.stroke(&line, id, SELECTION_BLUE, None, &arm);
        }
    }
}
