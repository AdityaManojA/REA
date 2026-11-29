//! Turns an `rf_model::Document` into a vello scene and presents it with wgpu.

mod demo;
mod fonts;
mod gpu;
mod image;
mod overlay;
mod paint;
mod stroke;
mod text;

pub use demo::demo_document;
pub use fonts::{font_families, FontFamilyInfo, DEFAULT_FAMILY};
pub use overlay::{
    build_overlay, Draft, GridMark, GuideMark, Overlay, GUIDE_ACTIVE, GUIDE_COLOR, HANDLE_PX, MEASURE_COLOR, SELECTION_BLUE, SNAP_COLOR,
};
pub use text::{fit_text_box, infer_auto_resize, measure_text, TextLayout, TextLayouter};
pub use gpu::{offscreen_device, render_offscreen, BackendChoice, RenderError, Renderer, SurfaceWindow};
pub use image::{decode_image, DecodedImage, MAX_DRAW_SIDE};

use kurbo::Affine;
use rf_model::{local_path, BlendMode, Document, Node, NodeId, NodeProps};
use rf_scene::Viewport;
use vello::peniko::Fill;
use vello::Scene;

/// Number of fill and stroke draws a document produces.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct SceneStats {
    pub fills: usize,
    pub strokes: usize,
    /// Compositing layers (nodes with opacity below 1 or a blend mode).
    pub layers: usize,
}

/// Appends every visible node of `doc`'s first page, back to front, to `out`. Text uses this
/// thread's shared [`TextLayouter`]; see [`build_page_scene`] for another page.
pub fn build_scene(doc: &Document, view: &Viewport, out: &mut Scene) {
    build_page_scene(doc, doc.first_page(), view, out);
}

/// [`build_scene`] for page `page` (only its layers are drawn; other pages are not).
pub fn build_page_scene(doc: &Document, page: NodeId, view: &Viewport, out: &mut Scene) {
    text::with_layouter(|l| build_page_scene_with(doc, page, view, l, out));
}

/// The canvas colour behind page `page`: its background (see `Node::page_background`).
pub fn page_background(doc: &Document, page: NodeId) -> vello::peniko::Color {
    let c = doc.get(page).map_or(rf_model::DEFAULT_PAGE_BACKGROUND, Node::page_background);
    vello::peniko::Color::new([c.r, c.g, c.b, c.a])
}

/// [`build_scene`] with an explicit text layouter (first page).
pub fn build_scene_with(doc: &Document, view: &Viewport, text: &mut TextLayouter, out: &mut Scene) {
    build_page_scene_with(doc, doc.first_page(), view, text, out);
}

/// [`build_page_scene`] with an explicit text layouter. Text nodes draw their glyphs with
/// each fill (and stroke the glyph outlines with each stroke); their box itself is not
/// painted. Layouts are reused across calls while a node's text, size, alignment and width
/// are unchanged; only the layouts used by the latest call are kept.
pub fn build_page_scene_with(doc: &Document, page: NodeId, view: &Viewport, text: &mut TextLayouter, out: &mut Scene) {
    walk(doc, page, view, |step| {
        let (t, node) = match step {
            Walk::Node(t, node) => (t, node),
            Walk::End => return out.pop_layer(),
        };
        if needs_layer(node) {
            // Composites the node and its children as one image (group opacity, blending).
            out.push_layer(Fill::NonZero, paint::blend(node.blend_mode), node.opacity, Affine::IDENTITY, &LAYER_CLIP);
        }
        let unit = paint::unit_box(node.size);
        if let NodeProps::Text(props) = &node.props {
            let layout = text.layout_cached(props, node.size.width);
            let off = layout.offset_in_box(props.vertical_align, node.size.height);
            let t = t * Affine::translate((0.0, off));
            // Gradients span the node's box, not the glyphs' line box.
            let bt = Some(Affine::translate((0.0, -off)) * unit);
            for brush in node.fills.iter().filter_map(paint::brush) {
                layout.draw_with_brush_transform(out, t, &brush, bt, Fill::NonZero);
            }
            for s in &node.strokes {
                if let Some(brush) = paint::brush(&s.paint) {
                    layout.draw_with_brush_transform(out, t, &brush, bt, &s.kurbo_style(s.width));
                }
            }
            return;
        }
        let path = local_path(node);
        for p in &node.fills {
            if p.image().is_some() {
                image::fill(out, doc, t, node.size, &path, p);
            } else if let Some(brush) = paint::brush(p) {
                out.fill(Fill::NonZero, t, &brush, Some(unit), &path);
            }
        }
        for s in &node.strokes {
            if let Some(brush) = paint::brush(&s.paint) {
                stroke::draw(out, t, &brush, unit, node, &path, s);
            }
        }
    });
    text.sweep_cache();
    image::sweep();
}

/// Counts the fill and stroke paints `build_scene` draws (visible ones), and the layers it
/// pushes, using the same walk (first page).
pub fn scene_stats(doc: &Document, view: &Viewport) -> SceneStats {
    let mut stats = SceneStats::default();
    walk(doc, doc.first_page(), view, |step| {
        if let Walk::Node(_, node) = step {
            stats.fills += node.fills.iter().filter(|p| paint::brush(p).is_some() || image::is_drawn(p)).count();
            stats.strokes += node.strokes.iter().filter(|s| paint::brush(&s.paint).is_some()).count();
            stats.layers += usize::from(needs_layer(node));
        }
    });
    stats
}

/// Clip of a node's compositing layer: everything (in screen pixels).
const LAYER_CLIP: kurbo::Rect = kurbo::Rect::new(-1e6, -1e6, 1e6, 1e6);

/// A node below full opacity or with a blend mode is drawn into its own layer.
fn needs_layer(node: &Node) -> bool {
    node.opacity < 1.0 || node.blend_mode != BlendMode::Normal
}

enum Walk<'a> {
    /// A node to draw, with its local-to-screen transform; its children follow.
    Node(Affine, &'a Node),
    /// After the children of a node that `needs_layer`.
    End,
}

/// Visits every visible node of `page` back to front (parents before children) with its
/// local-to-screen transform; the page itself is not drawn. Nodes with zero layer opacity
/// are skipped with their subtree. Iterative, so deep trees cannot overflow the stack.
fn walk<'a>(doc: &'a Document, page: NodeId, view: &Viewport, mut visit: impl FnMut(Walk<'a>)) {
    enum Item {
        Visit(NodeId, Affine),
        End,
    }
    let Some(root) = doc.get(page) else { return };
    let base = view.to_affine() * rf_scene::world_transform(doc, page).unwrap_or(Affine::IDENTITY);
    let mut stack: Vec<Item> = root.children.iter().rev().map(|c| Item::Visit(*c, base)).collect();
    while let Some(item) = stack.pop() {
        match item {
            Item::Visit(id, parent) => {
                let Some(node) = doc.get(id) else { continue };
                if !node.visible || node.opacity <= 0.0 {
                    continue;
                }
                let t = parent * node.transform;
                visit(Walk::Node(t, node));
                if needs_layer(node) {
                    stack.push(Item::End);
                }
                stack.extend(node.children.iter().rev().map(|c| Item::Visit(*c, t)));
            }
            Item::End => visit(Walk::End),
        }
    }
}

#[cfg(test)]
mod tests;
#[cfg(test)]
mod stroke_tests;
