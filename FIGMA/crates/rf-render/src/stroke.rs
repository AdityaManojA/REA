//! Draws one stroke of a node from `rf_model::stroke_parts`.

use kurbo::{Affine, BezPath, Shape};
use rf_model::{stroke_parts, Node, Stroke, StrokeClip};
use vello::peniko::{Brush, Fill};
use vello::Scene;

/// Draws `s` on `node`, whose outline is `path`, with local-to-screen transform `t`.
/// Inside/outside strokes are stroked at double width under a clip to the outline (inside)
/// or to its complement (outside: a large rectangle plus the outline, even-odd).
pub(crate) fn draw(out: &mut Scene, t: Affine, brush: &Brush, unit: Affine, node: &Node, path: &BezPath, s: &Stroke) {
    let scale = t.determinant().abs().sqrt();
    let tolerance = if scale.is_finite() && scale > 1e-9 { 0.25 / scale } else { 0.25 };
    let parts = stroke_parts(node, s, tolerance);
    if !parts.centreline.elements().is_empty() {
        match parts.clip {
            StrokeClip::None => out.stroke(&parts.style, t, brush, Some(unit), &parts.centreline),
            StrokeClip::Inside => {
                out.push_clip_layer(Fill::NonZero, t, path);
                out.stroke(&parts.style, t, brush, Some(unit), &parts.centreline);
                out.pop_layer();
            }
            StrokeClip::Outside => {
                let grow = parts.style.width + 1.0;
                let mut clip = path.bounding_box().inflate(grow, grow).to_path(0.1);
                clip.extend(path.iter());
                out.push_clip_layer(Fill::EvenOdd, t, &clip);
                out.stroke(&parts.style, t, brush, Some(unit), &parts.centreline);
                out.pop_layer();
            }
        }
    }
    if !parts.filled.elements().is_empty() {
        out.fill(Fill::NonZero, t, brush, Some(unit), &parts.filled);
    }
}
