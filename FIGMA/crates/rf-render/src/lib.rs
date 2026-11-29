//! Turns an `rf_model::Document` into a vello scene and presents it with wgpu.

mod demo;
mod fonts;
mod gpu;
mod overlay;
mod text;

pub use demo::demo_document;
pub use fonts::{font_families, FontFamilyInfo, DEFAULT_FAMILY};
pub use overlay::{build_overlay, Draft, Overlay, HANDLE_PX, SELECTION_BLUE};
pub use text::{measure_text, TextLayout, TextLayouter};
pub use gpu::{offscreen_device, render_offscreen, BackendChoice, RenderError, Renderer, SurfaceWindow};

use kurbo::Affine;
use rf_model::{local_path, Document, Node, NodeProps, Paint};
use rf_scene::{draw_order, world_transform, Viewport};
use vello::peniko::{Color, Fill};
use vello::Scene;

/// Number of fill and stroke draws a document produces.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct SceneStats {
    pub fills: usize,
    pub strokes: usize,
}

/// Appends every visible node of `doc`, back to front, to `out`. Text uses this thread's
/// shared [`TextLayouter`]; see [`build_scene_with`] to pass one.
pub fn build_scene(doc: &Document, view: &Viewport, out: &mut Scene) {
    text::with_layouter(|l| build_scene_with(doc, view, l, out));
}

/// [`build_scene`] with an explicit text layouter. Text nodes draw their glyphs with each
/// fill (and stroke the glyph outlines with each stroke); their box itself is not painted.
/// Layouts are reused across calls while a node's text, size, alignment and width are
/// unchanged; only the layouts used by the latest call are kept.
pub fn build_scene_with(doc: &Document, view: &Viewport, text: &mut TextLayouter, out: &mut Scene) {
    walk(doc, view, |t, node| {
        if let NodeProps::Text(props) = &node.props {
            let layout = text.layout_cached(props, node.size.width);
            for paint in &node.fills {
                layout.draw(out, t, color(paint), Fill::NonZero);
            }
            for s in &node.strokes {
                layout.draw(out, t, color(&s.paint), &kurbo::Stroke::new(s.width));
            }
            return;
        }
        let path = local_path(node);
        for paint in &node.fills {
            out.fill(Fill::NonZero, t, color(paint), None, &path);
        }
        for s in &node.strokes {
            out.stroke(&kurbo::Stroke::new(s.width), t, color(&s.paint), None, &path);
        }
    });
    text.sweep_cache();
}

/// Counts the fill and stroke paints `build_scene` draws, using the same walk.
pub fn scene_stats(doc: &Document, view: &Viewport) -> SceneStats {
    let mut stats = SceneStats::default();
    walk(doc, view, |_, node| {
        stats.fills += node.fills.len();
        stats.strokes += node.strokes.len();
    });
    stats
}

/// Visits every visible node back to front with its local-to-screen transform.
fn walk(doc: &Document, view: &Viewport, mut visit: impl FnMut(Affine, &Node)) {
    let screen = view.to_affine();
    for id in draw_order(doc) {
        if let (Some(node), Some(world)) = (doc.get(id), world_transform(doc, id)) {
            visit(screen * world, node);
        }
    }
}

fn color(paint: &Paint) -> Color {
    match paint {
        Paint::Solid(c) => Color::new([c.r, c.g, c.b, c.a]),
    }
}

#[cfg(test)]
mod tests;
