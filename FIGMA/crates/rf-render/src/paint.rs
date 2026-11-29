//! Model paints and blend modes to vello brushes and blend modes.

use std::f32::consts::TAU;

use kurbo::{Affine, Size};
use rf_model::{BlendMode, Gradient, Paint};
use vello::peniko::{self, Brush, Color, Compose, Mix};

/// Maps the node's unit box ((0,0)..(1,1)) to its local box. A zero side is treated as 1 so
/// the brush transform stays invertible (a line has no height).
pub(crate) fn unit_box(size: Size) -> Affine {
    let side = |v: f64| if v.is_finite() && v.abs() > 1e-9 { v } else { 1.0 };
    Affine::scale_non_uniform(side(size.width), side(size.height))
}

fn color(c: rf_model::Color, alpha: f32) -> Color {
    Color::new([c.r, c.g, c.b, c.a * alpha])
}

fn gradient(kind: peniko::GradientKind, g: &Gradient, alpha: f32) -> peniko::Gradient {
    let stops: Vec<(f32, Color)> = g.stops.iter().map(|s| (s.offset, color(s.color, alpha))).collect();
    peniko::Gradient { kind, ..Default::default() }.with_stops(stops.as_slice())
}

/// The brush for a visible paint, its geometry in the unit box (pair it with [`unit_box`] as
/// the brush transform); `None` when the paint is hidden or fully transparent.
pub(crate) fn brush(paint: &Paint) -> Option<Brush> {
    let alpha = paint.opacity();
    if !paint.visible() || alpha <= 0.0 {
        return None;
    }
    Some(match paint.base() {
        Paint::Solid(c) => Brush::Solid(color(*c, alpha)),
        Paint::LinearGradient(g) => {
            Brush::Gradient(gradient(peniko::LinearGradientPosition::new(g.start, g.end).into(), g, alpha))
        }
        Paint::RadialGradient(g) => {
            let r = (g.end - g.start).hypot() as f32;
            Brush::Gradient(gradient(peniko::RadialGradientPosition::new(g.start, r.max(1e-6)).into(), g, alpha))
        }
        Paint::AngularGradient(g) => {
            let d = g.end - g.start;
            let a0 = if d.hypot() > 1e-12 { d.y.atan2(d.x) as f32 } else { 0.0 };
            let a0 = a0.rem_euclid(TAU);
            Brush::Gradient(gradient(peniko::SweepGradientPosition::new(g.start, a0, a0 + TAU).into(), g, alpha))
        }
        // Image fills are drawn by `image::fill`, which needs the document's blobs.
        Paint::Image(_) => return None,
        Paint::Styled { .. } => return None, // never nested (validated)
    })
}

/// vello's blend mode for a layer.
pub(crate) fn blend(mode: BlendMode) -> peniko::BlendMode {
    let mix = match mode {
        BlendMode::Normal => Mix::Normal,
        BlendMode::Multiply => Mix::Multiply,
        BlendMode::Screen => Mix::Screen,
        BlendMode::Overlay => Mix::Overlay,
        BlendMode::Darken => Mix::Darken,
        BlendMode::Lighten => Mix::Lighten,
        BlendMode::ColorDodge => Mix::ColorDodge,
        BlendMode::ColorBurn => Mix::ColorBurn,
        BlendMode::HardLight => Mix::HardLight,
        BlendMode::SoftLight => Mix::SoftLight,
        BlendMode::Difference => Mix::Difference,
        BlendMode::Exclusion => Mix::Exclusion,
        BlendMode::Hue => Mix::Hue,
        BlendMode::Saturation => Mix::Saturation,
        BlendMode::Color => Mix::Color,
        BlendMode::Luminosity => Mix::Luminosity,
    };
    peniko::BlendMode::new(mix, Compose::SrcOver)
}

#[cfg(test)]
#[path = "paint_tests.rs"]
mod tests;
