//! Stroke options and stroke geometry, shared by rendering, hit-testing and bounds.

use crate::{local_path, Color, Node, NodeKind, NodeProps, Paint};
use kurbo::{Affine, BezPath, Circle, ParamCurve, ParamCurveDeriv, PathEl, PathSeg, Point, Rect, Shape, Vec2};
use serde::{Deserialize, Serialize};

/// Where a stroke sits relative to the outline. Open paths always use `Center`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
pub enum StrokeAlign {
    #[default]
    Center,
    Inside,
    Outside,
}

/// Shape at the open ends of a stroke.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
pub enum StrokeCap {
    Butt,
    #[default]
    Round,
    Square,
}

/// Shape where two segments of a stroke meet.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
pub enum StrokeJoin {
    Miter,
    #[default]
    Round,
    Bevel,
}

/// Decoration at an end of an open path, scaled by the stroke width.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
pub enum ArrowHead {
    #[default]
    None,
    Line,
    Triangle,
    Circle,
    Square,
}

/// Per-side stroke widths of a rectangle without rounded corners.
#[derive(Debug, Clone, Copy, PartialEq, Default, Serialize, Deserialize)]
pub struct StrokeSides {
    pub top: f64,
    pub right: f64,
    pub bottom: f64,
    pub left: f64,
}

impl StrokeSides {
    pub fn all(w: f64) -> Self {
        StrokeSides { top: w, right: w, bottom: w, left: w }
    }

    pub fn max(&self) -> f64 {
        self.top.max(self.right).max(self.bottom).max(self.left)
    }

    fn values(&self) -> [f64; 4] {
        [self.top, self.right, self.bottom, self.left]
    }
}

pub const DEFAULT_MITER_LIMIT: f64 = 4.0;
/// Accepted miter limit range.
pub const MIN_MITER_LIMIT: f64 = 1.0;
pub const MAX_MITER_LIMIT: f64 = 100.0;
/// A dash pattern is empty (solid) or has this many entries.
pub const MIN_DASHES: usize = 2;
pub const MAX_DASHES: usize = 8;
/// Largest stroke width, dash length or offset accepted.
pub const MAX_STROKE_LENGTH: f64 = 1e6;

fn default_miter_limit() -> f64 {
    DEFAULT_MITER_LIMIT
}

fn is_default<T: Default + PartialEq>(v: &T) -> bool {
    *v == T::default()
}

fn is_default_miter(v: &f64) -> bool {
    *v == DEFAULT_MITER_LIMIT
}

/// A stroke along the node's outline; its paint carries its own opacity and visibility.
/// Every option defaults to the look of files written before it existed (centred, round
/// caps and joins, solid, no arrowheads, uniform width).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Stroke {
    pub paint: Paint,
    pub width: f64,
    #[serde(default, skip_serializing_if = "is_default")]
    pub align: StrokeAlign,
    #[serde(default, skip_serializing_if = "is_default")]
    pub cap: StrokeCap,
    #[serde(default, skip_serializing_if = "is_default")]
    pub join: StrokeJoin,
    #[serde(default = "default_miter_limit", skip_serializing_if = "is_default_miter")]
    pub miter_limit: f64,
    /// Empty (solid) or 2..=8 positive on/off lengths.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub dashes: Vec<f64>,
    #[serde(default, skip_serializing_if = "is_default")]
    pub dash_offset: f64,
    /// Open paths and lines only.
    #[serde(default, skip_serializing_if = "is_default")]
    pub start_arrow: ArrowHead,
    #[serde(default, skip_serializing_if = "is_default")]
    pub end_arrow: ArrowHead,
    /// Per-side widths; used only on rectangles without rounded corners (see
    /// [`supports_sides`]), where they replace `width`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sides: Option<StrokeSides>,
}

impl Default for Stroke {
    /// One unit of opaque black with default options.
    fn default() -> Self {
        Stroke::new(Paint::Solid(Color { r: 0.0, g: 0.0, b: 0.0, a: 1.0 }), 1.0)
    }
}

impl Stroke {
    /// A stroke with default options.
    pub fn new(paint: Paint, width: f64) -> Self {
        Stroke {
            paint,
            width,
            align: StrokeAlign::default(),
            cap: StrokeCap::default(),
            join: StrokeJoin::default(),
            miter_limit: DEFAULT_MITER_LIMIT,
            dashes: Vec::new(),
            dash_offset: 0.0,
            start_arrow: ArrowHead::None,
            end_arrow: ArrowHead::None,
            sides: None,
        }
    }

    /// Every number finite and in range; the dash pattern empty or 2..=8 positive lengths.
    pub fn options_valid(&self) -> bool {
        let len = |v: f64| v.is_finite() && (0.0..=MAX_STROKE_LENGTH).contains(&v);
        len(self.width)
            && self.miter_limit.is_finite()
            && (MIN_MITER_LIMIT..=MAX_MITER_LIMIT).contains(&self.miter_limit)
            && valid_dashes(&self.dashes)
            && self.dash_offset.is_finite()
            && self.dash_offset.abs() <= MAX_STROKE_LENGTH
            && self.sides.is_none_or(|s| s.values().into_iter().all(len))
    }

    /// The kurbo style (caps, join, dashes) at `width`.
    pub fn kurbo_style(&self, width: f64) -> kurbo::Stroke {
        let cap = match self.cap {
            StrokeCap::Butt => kurbo::Cap::Butt,
            StrokeCap::Round => kurbo::Cap::Round,
            StrokeCap::Square => kurbo::Cap::Square,
        };
        let join = match self.join {
            StrokeJoin::Miter => kurbo::Join::Miter,
            StrokeJoin::Round => kurbo::Join::Round,
            StrokeJoin::Bevel => kurbo::Join::Bevel,
        };
        let s = kurbo::Stroke::new(width).with_caps(cap).with_join(join).with_miter_limit(self.miter_limit);
        if valid_dashes(&self.dashes) && !self.dashes.is_empty() {
            s.with_dashes(self.dash_offset, self.dashes.iter().copied())
        } else {
            s
        }
    }
}

/// Empty, or 2..=8 finite positive lengths.
pub fn valid_dashes(d: &[f64]) -> bool {
    d.is_empty()
        || (MIN_DASHES..=MAX_DASHES).contains(&d.len())
            && d.iter().all(|v| v.is_finite() && *v > 0.0 && *v <= MAX_STROKE_LENGTH)
}

/// Parses a dash pattern such as `8, 4, 2 4` (commas and/or spaces). Empty text is solid.
pub fn parse_dashes(s: &str) -> Option<Vec<f64>> {
    let v: Option<Vec<f64>> = s
        .split(|c: char| c == ',' || c.is_whitespace())
        .filter(|t| !t.is_empty())
        .map(|t| t.parse::<f64>().ok())
        .collect();
    v.filter(|v| valid_dashes(v))
}

/// Formats a dash pattern for [`parse_dashes`].
pub fn format_dashes(d: &[f64]) -> String {
    d.iter().map(|v| format!("{v}")).collect::<Vec<_>>().join(", ")
}

/// A rectangle with square corners, whose strokes may have per-side widths.
pub fn supports_sides(node: &Node) -> bool {
    match &node.props {
        NodeProps::RoundedRect { radii } => radii.iter().all(|r| *r == 0.0),
        NodeProps::None => node.kind == NodeKind::Frame,
        _ => false,
    }
}

/// The node's outline is open (lines, open vector paths): strokes are centred and may have
/// arrowheads.
pub fn is_open_path(node: &Node) -> bool {
    match &node.props {
        NodeProps::Line => true,
        NodeProps::Vector { path } => !path.elements().iter().any(|e| matches!(e, PathEl::ClosePath)),
        _ => false,
    }
}

/// Which part of a doubled-width stroke is kept.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum StrokeClip {
    /// Keep everything (centre alignment).
    None,
    /// Keep the part inside the node's outline.
    Inside,
    /// Keep the part outside the node's outline.
    Outside,
}

/// The geometry of one stroke of a node, in the node's local space. Drawn as: `centreline`
/// stroked with `style`, clipped per `clip` to the node's outline, plus `filled` filled
/// (non-zero) without clipping (arrowheads, per-side bands).
#[derive(Debug, Clone)]
pub struct StrokeParts {
    pub centreline: BezPath,
    pub style: kurbo::Stroke,
    pub clip: StrokeClip,
    pub filled: BezPath,
}

/// The effective alignment: open paths are always centred.
pub fn effective_align(node: &Node, s: &Stroke) -> StrokeAlign {
    if is_open_path(node) {
        StrokeAlign::Center
    } else {
        s.align
    }
}

/// Splits one stroke into the parts the renderer draws. The one place where alignment,
/// arrowheads and per-side widths become geometry. `tolerance` is in local units and
/// applies to arrowhead outlines only.
pub fn stroke_parts(node: &Node, s: &Stroke, tolerance: f64) -> StrokeParts {
    let path = local_path(node);
    if let Some(sides) = s.sides.filter(|_| supports_sides(node)) {
        return StrokeParts {
            centreline: BezPath::new(),
            style: s.kurbo_style(0.0),
            clip: StrokeClip::None,
            filled: side_bands(node.size.width, node.size.height, sides, s.align),
        };
    }
    let w = s.width.max(0.0);
    match effective_align(node, s) {
        StrokeAlign::Center => {
            let mut filled = BezPath::new();
            let centreline = if is_open_path(node) && (s.start_arrow != ArrowHead::None || s.end_arrow != ArrowHead::None) {
                with_arrows(&path, s, w, tolerance, &mut filled)
            } else {
                path
            };
            StrokeParts { centreline, style: s.kurbo_style(w), clip: StrokeClip::None, filled }
        }
        a => StrokeParts {
            centreline: path,
            style: s.kurbo_style(2.0 * w),
            clip: if a == StrokeAlign::Inside { StrokeClip::Inside } else { StrokeClip::Outside },
            filled: BezPath::new(),
        },
    }
}

/// The fillable outline of the stroke (non-zero), before any inside/outside clip: the
/// stroked centreline plus the filled parts. For inside/outside strokes this is the
/// doubled-width band; see [`stroke_contains`] for the clipped region.
pub fn stroke_outline(node: &Node, s: &Stroke, tolerance: f64) -> BezPath {
    let parts = stroke_parts(node, s, tolerance);
    let mut out = if parts.centreline.elements().is_empty() || parts.style.width <= 0.0 {
        BezPath::new()
    } else {
        kurbo::stroke(parts.centreline.iter(), &parts.style, &kurbo::StrokeOpts::default(), tolerance)
    };
    out.extend(parts.filled.iter());
    out
}

/// Whether local point `p` lies on the drawn stroke, within `slack` local units: the stroke
/// outline for centred strokes, and for inside/outside ones within the doubled band and on
/// the kept side of the outline (analytic equivalent of the renderer's clip).
pub fn stroke_contains(node: &Node, s: &Stroke, p: Point, slack: f64) -> bool {
    let parts = stroke_parts(node, s, 0.05);
    if parts.filled.contains(p) || near(&parts.filled, p, slack) {
        return true;
    }
    if parts.centreline.elements().is_empty() {
        return false;
    }
    let style = parts.style.clone();
    let outline = kurbo::stroke(parts.centreline.iter(), &style, &kurbo::StrokeOpts::default(), 0.05);
    let on_band = outline.contains(p) || near(&outline, p, slack);
    match parts.clip {
        StrokeClip::None => on_band,
        StrokeClip::Inside => on_band && (parts.centreline.contains(p) || near(&parts.centreline, p, slack)),
        StrokeClip::Outside => on_band && (!parts.centreline.contains(p) || near(&parts.centreline, p, slack)),
    }
}

/// Within `slack` of the path's boundary (inclusive, so points exactly on it count).
fn near(path: &BezPath, p: Point, slack: f64) -> bool {
    let slack = slack.max(1e-6);
    path.segments().any(|seg| kurbo::ParamCurveNearest::nearest(&seg, p, 1e-3).distance_sq <= slack * slack)
}

/// Local-space bounds of everything the node's visible strokes draw (empty strokes add
/// nothing), or `None` when no stroke draws.
pub fn strokes_bounds(node: &Node) -> Option<Rect> {
    if matches!(node.props, NodeProps::Text(_)) {
        // Glyph strokes: half the widest stroke around the box is a safe bound.
        let w = node.strokes.iter().filter(|s| s.paint.visible()).map(|s| s.width).fold(0.0, f64::max);
        return (w > 0.0).then(|| local_path(node).bounding_box().inflate(w / 2.0, w / 2.0));
    }
    let shape = local_path(node).bounding_box();
    node.strokes
        .iter()
        .filter(|s| s.paint.visible() && (s.width > 0.0 || s.sides.is_some()))
        .filter_map(|s| {
            let parts = stroke_parts(node, s, 0.1);
            let mut b = (!parts.filled.elements().is_empty()).then(|| parts.filled.bounding_box());
            if !parts.centreline.elements().is_empty() && parts.style.width > 0.0 {
                let sb = match parts.clip {
                    // Inside strokes never leave the outline.
                    StrokeClip::Inside => shape,
                    _ => kurbo::stroke(parts.centreline.iter(), &parts.style, &kurbo::StrokeOpts::default(), 0.1)
                        .bounding_box(),
                };
                b = Some(b.map_or(sb, |b| b.union(sb)));
            }
            b
        })
        .reduce(|a, b| a.union(b))
}

/// Four mitred bands around a `w`×`h` rectangle.
fn side_bands(w: f64, h: f64, s: StrokeSides, align: StrokeAlign) -> BezPath {
    let (k_out, k_in) = match align {
        StrokeAlign::Center => (0.5, 0.5),
        StrokeAlign::Inside => (0.0, 1.0),
        StrokeAlign::Outside => (1.0, 0.0),
    };
    let [t, r, b, l] = s.values().map(|v| if v.is_finite() { v.max(0.0) } else { 0.0 });
    // Outer and inner rectangles; the inner one is kept non-inverted.
    let o = Rect::new(-l * k_out, -t * k_out, w + r * k_out, h + b * k_out);
    let ix0 = l * k_in;
    let iy0 = t * k_in;
    let ix1 = (w - r * k_in).max(ix0);
    let iy1 = (h - b * k_in).max(iy0);
    let quads = [
        (t, [(o.x0, o.y0), (o.x1, o.y0), (ix1, iy0), (ix0, iy0)]),
        (r, [(o.x1, o.y0), (o.x1, o.y1), (ix1, iy1), (ix1, iy0)]),
        (b, [(o.x1, o.y1), (o.x0, o.y1), (ix0, iy1), (ix1, iy1)]),
        (l, [(o.x0, o.y1), (o.x0, o.y0), (ix0, iy0), (ix0, iy1)]),
    ];
    let mut p = BezPath::new();
    for (width, q) in quads {
        if width <= 0.0 {
            continue;
        }
        p.move_to(q[0]);
        for pt in &q[1..] {
            p.line_to(*pt);
        }
        p.close_path();
    }
    p
}

/// Length along the path that an arrowhead takes from the shaft.
fn arrow_inset(a: ArrowHead, w: f64) -> f64 {
    match a {
        ArrowHead::None => 0.0,
        // The chevron's tip is drawn with the stroke's own width; keep the shaft's cap behind it.
        ArrowHead::Line => w / 2.0,
        ArrowHead::Triangle => arrow_len(w),
        ArrowHead::Circle | ArrowHead::Square => arrow_size(w),
    }
}

/// Arrowhead length and half-width relative to the stroke width (thin strokes get a
/// minimum so the head stays visible).
fn arrow_len(w: f64) -> f64 {
    (3.0 * w).max(6.0)
}

fn arrow_size(w: f64) -> f64 {
    (1.5 * w).max(3.0)
}

/// The shaft of an open path shortened for its arrowheads; the heads go to `filled`.
fn with_arrows(path: &BezPath, s: &Stroke, w: f64, tolerance: f64, filled: &mut BezPath) -> BezPath {
    let segs: Vec<PathSeg> = path.segments().collect();
    if segs.is_empty() {
        return path.clone();
    }
    let total: f64 = segs.iter().map(|g| kurbo::ParamCurveArclen::arclen(g, 1e-3)).sum();
    let start_in = arrow_inset(s.start_arrow, w);
    let end_in = arrow_inset(s.end_arrow, w);
    // Too short for both heads: draw the heads only.
    let room = total - start_in - end_in;
    let first = segs[0];
    let last = *segs.last().unwrap();
    let start_tan = tangent(first, 0.0) * -1.0;
    let end_tan = tangent(last, 1.0);
    head(s.start_arrow, first.start(), start_tan, w, s, tolerance, filled);
    head(s.end_arrow, last.end(), end_tan, w, s, tolerance, filled);
    if room <= 0.0 {
        return BezPath::new();
    }
    trim(&segs, start_in, total - end_in)
}

/// Unit tangent of `seg` at `t`, along the direction of travel.
fn tangent(seg: PathSeg, t: f64) -> Vec2 {
    let d = match seg {
        PathSeg::Line(l) => l.p1 - l.p0,
        PathSeg::Quad(q) => q.deriv().eval(t).to_vec2(),
        PathSeg::Cubic(c) => c.deriv().eval(t).to_vec2(),
    };
    let d = if d.hypot() > 1e-12 { d } else { seg.end() - seg.start() };
    if d.hypot() > 1e-12 {
        d.normalize()
    } else {
        Vec2::new(1.0, 0.0)
    }
}

/// The part of the open path between arc lengths `from` and `to`.
fn trim(segs: &[PathSeg], from: f64, to: f64) -> BezPath {
    let mut out = BezPath::new();
    let mut at = 0.0;
    for seg in segs {
        let len = kurbo::ParamCurveArclen::arclen(seg, 1e-3);
        let (a, b) = (at, at + len);
        at = b;
        if b <= from || a >= to || len <= 0.0 {
            continue;
        }
        let t0 = if from > a { kurbo::ParamCurveArclen::inv_arclen(seg, from - a, 1e-4) } else { 0.0 };
        let t1 = if to < b { kurbo::ParamCurveArclen::inv_arclen(seg, to - a, 1e-4) } else { 1.0 };
        let part = seg.subsegment(t0..t1);
        if out.elements().is_empty() {
            out.move_to(part.start());
        }
        match part {
            PathSeg::Line(l) => out.line_to(l.p1),
            PathSeg::Quad(q) => out.quad_to(q.p1, q.p2),
            PathSeg::Cubic(c) => out.curve_to(c.p1, c.p2, c.p3),
        }
    }
    out
}

/// Appends an arrowhead whose tip is at `tip`, pointing along unit `dir`.
fn head(a: ArrowHead, tip: Point, dir: Vec2, w: f64, s: &Stroke, tolerance: f64, out: &mut BezPath) {
    let n = Vec2::new(-dir.y, dir.x);
    let place = |x: f64, y: f64| tip + dir * x + n * y;
    match a {
        ArrowHead::None => {}
        ArrowHead::Triangle => {
            let (len, half) = (arrow_len(w), arrow_len(w) / 2.0);
            out.move_to(tip);
            out.line_to(place(-len, half));
            out.line_to(place(-len, -half));
            out.close_path();
        }
        ArrowHead::Line => {
            // A chevron stroked with the stroke's width; its tip lands on the end point.
            let (len, half) = (arrow_len(w), arrow_len(w) / 2.0);
            let back = w / 2.0 * (len.hypot(half) / half);
            let apex = place(-back.min(len / 2.0), 0.0);
            let off = apex - tip;
            let mut c = BezPath::new();
            c.move_to(place(-len, half) + off);
            c.line_to(apex);
            c.line_to(place(-len, -half) + off);
            let style = s.kurbo_style(w).with_dashes(0.0, [0.0; 0]).with_join(kurbo::Join::Miter).with_miter_limit(MAX_MITER_LIMIT);
            out.extend(kurbo::stroke(c.iter(), &style, &kurbo::StrokeOpts::default(), tolerance.max(1e-3)).iter());
        }
        ArrowHead::Circle => {
            let r = arrow_size(w) / 2.0;
            let c = Circle::new(place(-r, 0.0), r);
            out.extend(c.path_elements(tolerance.max(1e-3)));
        }
        ArrowHead::Square => {
            let h = arrow_size(w) / 2.0;
            let rot = Affine::translate(place(-h, 0.0).to_vec2()) * Affine::rotate(dir.y.atan2(dir.x));
            let r = Rect::new(-h, -h, h, h);
            out.extend((rot * r.to_path(0.1)).iter());
        }
    }
}

#[cfg(test)]
#[path = "stroke_tests.rs"]
mod tests;
