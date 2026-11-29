//! Paints (solid colours and gradients), their per-paint opacity and visibility, and the
//! node-level blend mode.

use kurbo::Point;
use serde::{Deserialize, Serialize};

use crate::image::ImagePaint;
use crate::Color;

/// At most this many fills, and this many strokes, per node.
pub const MAX_PAINTS: usize = 16;
/// Inclusive range of colour stops in a gradient.
pub const MIN_GRADIENT_STOPS: usize = 2;
pub const MAX_GRADIENT_STOPS: usize = 32;

/// One colour stop; `offset` in 0..=1 along the gradient.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct GradientStop {
    pub offset: f32,
    pub color: Color,
}

/// Gradient geometry and stops. Points are in the node's unit box ((0,0) = top-left,
/// (1,1) = bottom-right of its size), so the gradient scales with the node.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Gradient {
    /// Sorted by offset; `MIN_GRADIENT_STOPS..=MAX_GRADIENT_STOPS` of them.
    pub stops: Vec<GradientStop>,
    /// Linear: where offset 0 lies. Radial and angular: the centre.
    pub start: Point,
    /// Linear: where offset 1 lies. Radial: a point on the rim (offset 1); the radius is
    /// the distance from `start`, measured in the unit box (so the circle stretches to an
    /// ellipse with the node). Angular: the direction of offset 0; the sweep goes clockwise
    /// on screen through a full turn.
    pub end: Point,
}

/// What a paint is, without its colours.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum PaintKind {
    Solid,
    Linear,
    Radial,
    Angular,
    /// An image fill (not offered by `ALL`, which lists the kinds a paint can be switched to).
    Image,
}

impl PaintKind {
    pub const ALL: [PaintKind; 4] = [PaintKind::Solid, PaintKind::Linear, PaintKind::Radial, PaintKind::Angular];

    pub fn name(self) -> &'static str {
        match self {
            PaintKind::Solid => "Solid",
            PaintKind::Linear => "Linear",
            PaintKind::Radial => "Radial",
            PaintKind::Angular => "Angular",
            PaintKind::Image => "Image",
        }
    }
}

/// A fill or stroke paint. Files written before gradients existed hold only `Solid`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub enum Paint {
    Solid(Color),
    LinearGradient(Gradient),
    RadialGradient(Gradient),
    AngularGradient(Gradient),
    /// An image (see `ImagePaint`); its blob lives in the document's `images`.
    Image(ImagePaint),
    /// `paint` drawn at `opacity` (0..=1) and only when `visible`. `paint` is never itself
    /// `Styled`. A bare paint is opacity 1 and visible; build this with [`Paint::with_style`],
    /// which keeps the bare form for the defaults.
    Styled { paint: Box<Paint>, opacity: f32, visible: bool },
}

pub(crate) fn valid_color(c: &Color) -> bool {
    [c.r, c.g, c.b, c.a].iter().all(|v| v.is_finite() && (0.0..=1.0).contains(v))
}

fn unit_point_ok(p: Point) -> bool {
    // Handles may sit outside the box (a gradient larger than the node), within reason.
    p.x.is_finite() && p.y.is_finite() && p.x.abs() <= 100.0 && p.y.abs() <= 100.0
}

impl GradientStop {
    pub fn new(offset: f32, color: Color) -> Self {
        GradientStop { offset, color }
    }
}

impl Gradient {
    /// Default geometry for `kind`: linear left to right across the middle; radial and
    /// angular centred, reaching the right edge.
    pub fn new(kind: PaintKind, stops: Vec<GradientStop>) -> Self {
        let (start, end) = match kind {
            PaintKind::Linear | PaintKind::Solid | PaintKind::Image => (Point::new(0.0, 0.5), Point::new(1.0, 0.5)),
            PaintKind::Radial | PaintKind::Angular => (Point::new(0.5, 0.5), Point::new(1.0, 0.5)),
        };
        Gradient { stops, start, end }
    }

    /// A linear gradient through the box centre at `degrees` (0 = left to right, 90 = top to
    /// bottom, clockwise on screen), spanning the unit box.
    pub fn linear_at(degrees: f64, stops: Vec<GradientStop>) -> Self {
        let mut g = Gradient::new(PaintKind::Linear, stops);
        g.set_angle(degrees);
        g
    }

    /// Direction from `start` to `end` in degrees, -180..=180 (0 = to the right).
    pub fn angle(&self) -> f64 {
        let d = self.end - self.start;
        d.y.atan2(d.x).to_degrees()
    }

    /// Points `end` at `degrees` from `start`. Linear: start and end move symmetrically about
    /// their midpoint, keeping the length. Radial and angular: the centre stays.
    pub fn set_angle_about(&mut self, degrees: f64, keep_centre: bool) {
        if !degrees.is_finite() {
            return;
        }
        let len = (self.end - self.start).hypot();
        let len = if len > 1e-9 { len } else { 1.0 };
        let dir = kurbo::Vec2::new(degrees.to_radians().cos(), degrees.to_radians().sin());
        if keep_centre {
            self.end = self.start + dir * len;
        } else {
            let mid = self.start.midpoint(self.end);
            self.start = mid - dir * (len / 2.0);
            self.end = mid + dir * (len / 2.0);
        }
    }

    /// Linear form of [`Gradient::set_angle_about`].
    pub fn set_angle(&mut self, degrees: f64) {
        self.set_angle_about(degrees, false);
    }

    /// Stop count in range, offsets finite in 0..=1 and non-decreasing, colours valid,
    /// points finite (and within ±100 unit boxes).
    pub fn is_valid(&self) -> bool {
        (MIN_GRADIENT_STOPS..=MAX_GRADIENT_STOPS).contains(&self.stops.len())
            && self.stops.iter().all(|s| s.offset.is_finite() && (0.0..=1.0).contains(&s.offset) && valid_color(&s.color))
            && self.stops.windows(2).all(|w| w[0].offset <= w[1].offset)
            && unit_point_ok(self.start)
            && unit_point_ok(self.end)
    }

    /// Sorts the stops by offset (stable, so equal offsets keep their order).
    pub fn sort_stops(&mut self) {
        self.stops.sort_by(|a, b| a.offset.total_cmp(&b.offset));
    }
}

impl Paint {
    /// The paint without its opacity and visibility.
    pub fn base(&self) -> &Paint {
        match self {
            Paint::Styled { paint, .. } => paint,
            other => other,
        }
    }

    /// Paint-level opacity, 1 when not set.
    pub fn opacity(&self) -> f32 {
        match self {
            Paint::Styled { opacity, .. } => *opacity,
            _ => 1.0,
        }
    }

    /// False when the paint is hidden (it is kept but not drawn).
    pub fn visible(&self) -> bool {
        match self {
            Paint::Styled { visible, .. } => *visible,
            _ => true,
        }
    }

    /// The same base paint with the given opacity and visibility (bare for 1 and visible).
    pub fn with_style(&self, opacity: f32, visible: bool) -> Paint {
        let base = self.base().clone();
        if opacity == 1.0 && visible {
            base
        } else {
            Paint::Styled { paint: Box::new(base), opacity, visible }
        }
    }

    /// `base` (its own style ignored) with this paint's opacity and visibility.
    pub fn with_base(&self, base: Paint) -> Paint {
        base.with_style(self.opacity(), self.visible())
    }

    pub fn kind(&self) -> PaintKind {
        match self.base() {
            Paint::Solid(_) | Paint::Styled { .. } => PaintKind::Solid,
            Paint::LinearGradient(_) => PaintKind::Linear,
            Paint::RadialGradient(_) => PaintKind::Radial,
            Paint::AngularGradient(_) => PaintKind::Angular,
            Paint::Image(_) => PaintKind::Image,
        }
    }

    /// The gradient of a gradient paint.
    pub fn gradient(&self) -> Option<&Gradient> {
        match self.base() {
            Paint::LinearGradient(g) | Paint::RadialGradient(g) | Paint::AngularGradient(g) => Some(g),
            _ => None,
        }
    }

    /// The colour of a solid paint.
    pub fn solid_color(&self) -> Option<Color> {
        match self.base() {
            Paint::Solid(c) => Some(*c),
            _ => None,
        }
    }

    /// The image paint of an image fill.
    pub fn image(&self) -> Option<&ImagePaint> {
        match self.base() {
            Paint::Image(i) => Some(i),
            _ => None,
        }
    }

    /// The colour shown for the paint in a single swatch: a solid's colour, a gradient's
    /// first stop, mid grey for an image.
    pub fn first_color(&self) -> Color {
        match self.base() {
            Paint::Solid(c) => *c,
            Paint::Image(_) => Color { r: 0.5, g: 0.5, b: 0.5, a: 1.0 },
            _ => self.gradient().and_then(|g| g.stops.first()).map_or(Color { r: 0.0, g: 0.0, b: 0.0, a: 1.0 }, |s| s.color),
        }
    }

    /// A base gradient paint of `kind` holding `g` (`Solid` gives the first stop's colour).
    pub fn from_gradient(kind: PaintKind, g: Gradient) -> Paint {
        match kind {
            PaintKind::Solid | PaintKind::Image => Paint::Solid(g.stops.first().map_or(Color { r: 0.0, g: 0.0, b: 0.0, a: 1.0 }, |s| s.color)),
            PaintKind::Linear => Paint::LinearGradient(g),
            PaintKind::Radial => Paint::RadialGradient(g),
            PaintKind::Angular => Paint::AngularGradient(g),
        }
    }

    /// This paint turned into `kind`, keeping opacity, visibility and colours: a solid
    /// becomes a gradient from its colour to the same colour fully transparent; a gradient
    /// keeps its stops (with the new kind's default geometry); a gradient made solid takes
    /// its first stop's colour.
    pub fn to_kind(&self, kind: PaintKind) -> Paint {
        if kind == self.kind() {
            return self.clone();
        }
        let stops = match self.base() {
            Paint::Solid(c) => vec![GradientStop::new(0.0, *c), GradientStop::new(1.0, Color { a: 0.0, ..*c })],
            Paint::Image(_) => {
                let c = self.first_color();
                vec![GradientStop::new(0.0, c), GradientStop::new(1.0, Color { a: 0.0, ..c })]
            }
            _ => self.gradient().map(|g| g.stops.clone()).unwrap_or_default(),
        };
        self.with_base(Paint::from_gradient(kind, Gradient::new(kind, stops)))
    }

    /// Colours and stops valid (see [`Gradient::is_valid`]), opacity finite in 0..=1, no
    /// `Styled` inside `Styled`.
    pub fn is_valid(&self) -> bool {
        match self {
            Paint::Solid(c) => valid_color(c),
            Paint::LinearGradient(g) | Paint::RadialGradient(g) | Paint::AngularGradient(g) => g.is_valid(),
            Paint::Image(i) => i.is_valid(),
            Paint::Styled { paint, opacity, .. } => {
                opacity.is_finite() && (0.0..=1.0).contains(opacity) && !matches!(**paint, Paint::Styled { .. }) && paint.is_valid()
            }
        }
    }
}

/// How a node (with its children) is composited onto what is below it. The names follow
/// the W3C Compositing and Blending spec.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
pub enum BlendMode {
    #[default]
    Normal,
    Multiply,
    Screen,
    Overlay,
    Darken,
    Lighten,
    ColorDodge,
    ColorBurn,
    HardLight,
    SoftLight,
    Difference,
    Exclusion,
    Hue,
    Saturation,
    Color,
    Luminosity,
}

impl BlendMode {
    pub const ALL: [BlendMode; 16] = [
        BlendMode::Normal,
        BlendMode::Multiply,
        BlendMode::Screen,
        BlendMode::Overlay,
        BlendMode::Darken,
        BlendMode::Lighten,
        BlendMode::ColorDodge,
        BlendMode::ColorBurn,
        BlendMode::HardLight,
        BlendMode::SoftLight,
        BlendMode::Difference,
        BlendMode::Exclusion,
        BlendMode::Hue,
        BlendMode::Saturation,
        BlendMode::Color,
        BlendMode::Luminosity,
    ];

    /// Display name ("Color dodge").
    pub fn name(self) -> &'static str {
        match self {
            BlendMode::Normal => "Normal",
            BlendMode::Multiply => "Multiply",
            BlendMode::Screen => "Screen",
            BlendMode::Overlay => "Overlay",
            BlendMode::Darken => "Darken",
            BlendMode::Lighten => "Lighten",
            BlendMode::ColorDodge => "Color dodge",
            BlendMode::ColorBurn => "Color burn",
            BlendMode::HardLight => "Hard light",
            BlendMode::SoftLight => "Soft light",
            BlendMode::Difference => "Difference",
            BlendMode::Exclusion => "Exclusion",
            BlendMode::Hue => "Hue",
            BlendMode::Saturation => "Saturation",
            BlendMode::Color => "Color",
            BlendMode::Luminosity => "Luminosity",
        }
    }

    /// snake_case name used by tools ("color_dodge").
    pub fn key(self) -> &'static str {
        match self {
            BlendMode::Normal => "normal",
            BlendMode::Multiply => "multiply",
            BlendMode::Screen => "screen",
            BlendMode::Overlay => "overlay",
            BlendMode::Darken => "darken",
            BlendMode::Lighten => "lighten",
            BlendMode::ColorDodge => "color_dodge",
            BlendMode::ColorBurn => "color_burn",
            BlendMode::HardLight => "hard_light",
            BlendMode::SoftLight => "soft_light",
            BlendMode::Difference => "difference",
            BlendMode::Exclusion => "exclusion",
            BlendMode::Hue => "hue",
            BlendMode::Saturation => "saturation",
            BlendMode::Color => "color",
            BlendMode::Luminosity => "luminosity",
        }
    }
}

pub(crate) fn default_opacity() -> f32 {
    1.0
}

pub(crate) fn is_default_opacity(o: &f32) -> bool {
    *o == 1.0
}

pub(crate) fn is_normal(b: &BlendMode) -> bool {
    *b == BlendMode::Normal
}

/// Layer opacity finite in 0..=1.
pub fn valid_opacity(o: f32) -> bool {
    o.is_finite() && (0.0..=1.0).contains(&o)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn c(r: f32) -> Color {
        Color { r, g: 0.0, b: 0.0, a: 1.0 }
    }

    fn stops() -> Vec<GradientStop> {
        vec![GradientStop::new(0.0, c(0.0)), GradientStop::new(1.0, c(1.0))]
    }

    #[test]
    fn style_accessors_and_normal_form() {
        let p = Paint::Solid(c(0.5));
        assert_eq!((p.opacity(), p.visible(), p.kind()), (1.0, true, PaintKind::Solid));
        let s = p.with_style(0.25, false);
        assert_eq!((s.opacity(), s.visible(), s.base()), (0.25, false, &p));
        assert_eq!(s.with_style(1.0, true), p, "defaults give the bare form");
        assert_eq!(s.with_style(0.5, true).with_style(0.5, true).base(), &p, "never nested");
        let g = s.with_base(Paint::LinearGradient(Gradient::new(PaintKind::Linear, stops())));
        assert_eq!((g.kind(), g.opacity(), g.visible()), (PaintKind::Linear, 0.25, false));
    }

    #[test]
    fn kind_changes_keep_colours_and_style() {
        let p = Paint::Solid(c(0.5)).with_style(0.5, true);
        let lin = p.to_kind(PaintKind::Linear);
        let g = lin.gradient().unwrap();
        assert_eq!(g.stops[0].color, c(0.5));
        assert_eq!(g.stops[1].color.a, 0.0);
        assert_eq!(lin.opacity(), 0.5);
        let rad = lin.to_kind(PaintKind::Radial);
        assert_eq!(rad.gradient().unwrap().stops, g.stops);
        assert_eq!(rad.gradient().unwrap().start, Point::new(0.5, 0.5));
        assert_eq!(rad.to_kind(PaintKind::Solid), Paint::Solid(c(0.5)).with_style(0.5, true));
        assert!(lin.is_valid() && rad.is_valid());
    }

    #[test]
    fn linear_angle_round_trips() {
        let mut g = Gradient::linear_at(90.0, stops());
        assert!((g.start - Point::new(0.5, 0.0)).hypot() < 1e-9 && (g.end - Point::new(0.5, 1.0)).hypot() < 1e-9);
        assert!((g.angle() - 90.0).abs() < 1e-9);
        g.set_angle(-45.0);
        assert!((g.angle() + 45.0).abs() < 1e-9);
        assert_eq!(Gradient::new(PaintKind::Linear, stops()).angle(), 0.0);
    }

    #[test]
    fn validity_rejections() {
        let ok = Gradient::new(PaintKind::Linear, stops());
        assert!(ok.is_valid());
        let with = |f: &dyn Fn(&mut Gradient)| {
            let mut g = ok.clone();
            f(&mut g);
            g.is_valid()
        };
        assert!(!with(&|g| g.stops.truncate(1)), "one stop");
        assert!(!with(&|g| g.stops = vec![GradientStop::new(0.0, c(0.0)); MAX_GRADIENT_STOPS + 1]), "too many");
        assert!(with(&|g| g.stops = vec![GradientStop::new(0.5, c(0.0)); MAX_GRADIENT_STOPS]));
        assert!(!with(&|g| g.stops.reverse()), "unsorted");
        assert!(!with(&|g| g.stops[1].offset = 1.5), "offset range");
        assert!(!with(&|g| g.stops[0].offset = f32::NAN), "offset nan");
        assert!(!with(&|g| g.stops[0].color.g = 2.0), "colour range");
        assert!(!with(&|g| g.end.x = f64::INFINITY), "point");
        assert!(!Paint::Solid(Color { r: f32::NAN, g: 0.0, b: 0.0, a: 1.0 }).is_valid());
        for o in [-0.1, 1.1, f32::NAN] {
            assert!(!Paint::Solid(c(0.0)).with_style(o, true).is_valid(), "{o}");
        }
        let nested = Paint::Styled { paint: Box::new(Paint::Solid(c(0.0)).with_style(0.5, true)), opacity: 0.5, visible: true };
        assert!(!nested.is_valid());
        assert!(valid_opacity(0.0) && valid_opacity(1.0) && !valid_opacity(1.01) && !valid_opacity(f32::NAN));
    }

    #[test]
    fn serde_names_and_old_solid_form() {
        let p: Paint = serde_json::from_str(r#"{"Solid":{"r":1.0,"g":0.0,"b":0.0,"a":1.0}}"#).unwrap();
        assert_eq!(p, Paint::Solid(c(1.0)));
        let s = Paint::LinearGradient(Gradient::new(PaintKind::Linear, stops())).with_style(0.5, false);
        let back: Paint = serde_json::from_str(&serde_json::to_string(&s).unwrap()).unwrap();
        assert_eq!(back, s);
        assert_eq!(BlendMode::ALL.len(), 16);
        assert_eq!(BlendMode::default(), BlendMode::Normal);
    }
}
