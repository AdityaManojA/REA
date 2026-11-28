//! Turns an `rf_model::Document` into a vello scene and presents it with wgpu.

mod demo;
mod gpu;
mod overlay;

pub use demo::demo_document;
pub use overlay::{build_overlay, Draft, Overlay, HANDLE_PX, SELECTION_BLUE};
pub use gpu::{render_offscreen, BackendChoice, RenderError, Renderer, SurfaceWindow};

use kurbo::Affine;
use rf_model::{local_path, Document, Paint};
use rf_scene::{draw_order, world_transform, Viewport};
use vello::peniko::{Color, Fill};
use vello::Scene;

/// Number of fill and stroke draws a document produces.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct SceneStats {
    pub fills: usize,
    pub strokes: usize,
}

/// Appends every visible node of `doc`, back to front, to `out`.
pub fn build_scene(doc: &Document, view: &Viewport, out: &mut Scene) {
    walk(doc, view, |t, path, item| match item {
        Item::Fill(paint) => out.fill(Fill::NonZero, t, color(paint), None, path),
        Item::Stroke(paint, width) => {
            out.stroke(&kurbo::Stroke::new(width), t, color(paint), None, path)
        }
    });
}

/// Counts what `build_scene` would draw, using the same walk.
pub fn scene_stats(doc: &Document, view: &Viewport) -> SceneStats {
    let mut stats = SceneStats::default();
    walk(doc, view, |_, _, item| match item {
        Item::Fill(_) => stats.fills += 1,
        Item::Stroke(..) => stats.strokes += 1,
    });
    stats
}

enum Item<'a> {
    Fill(&'a Paint),
    Stroke(&'a Paint, f64),
}

fn walk<'d>(doc: &'d Document, view: &Viewport, mut emit: impl FnMut(Affine, &kurbo::BezPath, Item<'d>)) {
    let screen = view.to_affine();
    for id in draw_order(doc) {
        let (Some(node), Some(world)) = (doc.get(id), world_transform(doc, id)) else {
            continue;
        };
        let t = screen * world;
        let path = local_path(node);
        for paint in &node.fills {
            emit(t, &path, Item::Fill(paint));
        }
        for stroke in &node.strokes {
            emit(t, &path, Item::Stroke(&stroke.paint, stroke.width));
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
