//! Turns an `rf_model::Document` into a vello scene and presents it with wgpu.

mod blur;
mod colour_vision;
pub use colour_vision::ColourVision;
mod demo;
mod effects;
mod fonts;
mod gpu;
mod image;
mod overlay;
mod paint;
mod stroke;
mod text;
mod text_runs;
mod vector_overlay;
mod proto_overlay;
pub use proto_overlay::{connect_handle, connection_ends, Connection, ProtoMarks, CONNECT_HANDLE_OFFSET_PX, CONNECT_HANDLE_PX};
pub use vector_overlay::VectorMarks;
mod text_caret;

pub use demo::demo_document;
pub use fonts::{font_families, FontFamilyInfo, DEFAULT_FAMILY};
pub use overlay::{
    build_overlay, Draft, GridMark, GridShape, GuideMark, Overlay, GUIDE_ACTIVE, GUIDE_COLOR, HANDLE_PX, MEASURE_COLOR, SELECTION_BLUE, SNAP_COLOR,
};
pub use text::{fit_text_box, infer_auto_resize, measure_text, TextLayout, TextLayouter};
pub use text_runs::{node_glyph_runs, GlyphRun, RunGlyph};
pub use text_caret::{build_text_edit_overlay, with_node_layout, CaretMove, TextEditMarks};
pub use effects::{render_effect, EffectImage, EffectPart};
pub use gpu::{offscreen_device, render_offscreen, BackendChoice, RenderError, Renderer, SurfaceWindow};
pub use image::{adjusted_png, decode_image, DecodedImage, MAX_DRAW_SIDE};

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
    effects::begin();
    if let Some(root) = doc.get(page) {
        let base = view.to_affine() * rf_scene::world_transform(doc, page).unwrap_or(Affine::IDENTITY);
        // A background blur replaces what lies behind it, so the page is drawn into a layer of
        // its own: what it erases is the page's drawing, never the colour under it.
        let backdrop = effects::any_background_blur(doc, &root.children);
        if backdrop {
            out.push_layer(Fill::NonZero, vello::peniko::Mix::Normal, 1.0, Affine::IDENTITY, &LAYER_CLIP);
        }
        draw_tree(doc, &root.children, base, None, text, out);
        if backdrop {
            out.pop_layer();
        }
    }
    text.sweep_cache();
    image::sweep();
    effects::sweep();
}

/// Draws the visible subtrees of `roots` (children of a node whose local-to-screen transform
/// is `base`) back to front. `bare` is drawn without its own effects (but with its inner
/// shadows when `bare.1`), opacity and blend mode: it is being drawn off-screen for one of
/// its effects.
pub(crate) fn draw_tree(doc: &Document, roots: &[NodeId], base: Affine, bare: Option<(NodeId, bool)>, text: &mut TextLayouter, out: &mut Scene) {
    draw_tree_until(doc, roots, base, bare, None, text, out);
}

/// [`draw_tree`], stopping at node `until`: it and everything drawn after it are left out
/// (what lies behind it, for its background blur).
pub(crate) fn draw_tree_until(
    doc: &Document,
    roots: &[NodeId],
    base: Affine,
    bare: Option<(NodeId, bool)>,
    until: Option<NodeId>,
    text: &mut TextLayouter,
    out: &mut Scene,
) {
    let mut stopped = false;
    walk(doc, roots, base, |step| {
        let (t, node) = match step {
            Walk::Node(t, node) => (t, node),
            Walk::After(t, node) => {
                if !stopped {
                    effects::after_children(doc, t, node, text, out);
                }
                return Opened::default();
            }
            Walk::End => {
                out.pop_layer();
                return Opened::default();
            }
            Walk::Mask(t, node) => {
                // Not drawn: its outline clips the siblings after it (popped by an `End`).
                out.push_clip_layer(Fill::NonZero, t, &local_path(node));
                return Opened::default();
            }
        };
        stopped |= until == Some(node.id);
        if stopped {
            return Opened::default();
        }
        let is_bare = bare.is_some_and(|(id, _)| id == node.id);
        let inner_only: Vec<rf_model::Effect>;
        let fx = match bare {
            Some((_, inner)) if is_bare => {
                inner_only = node.effects.iter().filter(|e| inner && matches!(e, rf_model::Effect::InnerShadow { .. })).copied().collect();
                &inner_only[..]
            }
            _ => &node.effects[..],
        };
        effects::background_blur(doc, t, node, fx, text, out);
        let layer = needs_layer(node) && !is_bare;
        if layer {
            // Composites the node and its children as one image (group opacity, blending).
            out.push_layer(Fill::NonZero, paint::blend(node.blend_mode), node.opacity, Affine::IDENTITY, &LAYER_CLIP);
        }
        effects::drop_shadows(doc, t, node, fx, text, out);
        if effects::layer_blur(doc, t, node, fx, text, out) {
            // The blurred image stands for the node and its children.
            return Opened { layer, ..Opened::default() };
        }
        draw_fills(doc, t, node, text, out);
        effects::inner_shadows(doc, t, node, fx, text, out);
        draw_strokes(t, node, text, out);
        let clip = clips_children(node);
        if clip {
            // Clip content: the children are drawn inside the frame's outline only.
            out.push_clip_layer(Fill::NonZero, t, &local_path(node));
        }
        Opened { layer, clip, after: effects::needs_after_children(node, fx), descend: true }
    });
}

/// The node's own fills. Text nodes draw their glyphs with each fill; their box itself is
/// not painted.
pub(crate) fn draw_fills(doc: &Document, t: Affine, node: &Node, text: &mut TextLayouter, out: &mut Scene) {
    let unit = paint::unit_box(node.size);
    if let NodeProps::Text(props) = &node.props {
        let (t, bt, layout) = text_placement(t, node, props, text);
        for brush in node.fills.iter().filter_map(paint::brush) {
            layout.draw_with_brush_transform(out, t, &brush, bt, Fill::NonZero);
        }
        layout.draw_run_fills(out, t);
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
}

/// The node's own strokes, over its fills (text: the glyph outlines).
fn draw_strokes(t: Affine, node: &Node, text: &mut TextLayouter, out: &mut Scene) {
    let unit = paint::unit_box(node.size);
    if let NodeProps::Text(props) = &node.props {
        let (t, bt, layout) = text_placement(t, node, props, text);
        for s in &node.strokes {
            if let Some(brush) = paint::brush(&s.paint) {
                layout.draw_with_brush_transform(out, t, &brush, bt, &s.kurbo_style(s.width));
            }
        }
        return;
    }
    let path = local_path(node);
    for s in &node.strokes {
        if let Some(brush) = paint::brush(&s.paint) {
            stroke::draw(out, t, &brush, unit, node, &path, s);
        }
    }
}

/// A text node's laid-out glyphs, their transform and the brush transform of its gradients
/// (which span the node's box, not the glyphs' line box).
fn text_placement<'t>(t: Affine, node: &Node, props: &rf_model::TextProps, text: &'t mut TextLayouter) -> (Affine, Option<Affine>, &'t TextLayout) {
    let layout = text.layout_cached(props, node.size.width);
    let off = layout.offset_in_box(props.vertical_align, node.size.height);
    (t * Affine::translate((0.0, off)), Some(Affine::translate((0.0, -off)) * paint::unit_box(node.size)), layout)
}

/// Counts the fill and stroke paints `build_scene` draws (visible ones), and the layers it
/// pushes, using the same walk (first page).
pub fn scene_stats(doc: &Document, view: &Viewport) -> SceneStats {
    let mut stats = SceneStats::default();
    let page = doc.first_page();
    let (Some(root), Some(world)) = (doc.get(page), rf_scene::world_transform(doc, page)) else { return stats };
    walk(doc, &root.children, view.to_affine() * world, |step| {
        if let Walk::Node(_, node) = step {
            stats.fills += node.fills.iter().filter(|p| paint::brush(p).is_some() || image::is_drawn(p)).count();
            stats.strokes += node.strokes.iter().filter(|s| paint::brush(&s.paint).is_some()).count();
            stats.layers += usize::from(needs_layer(node));
        }
        Opened { descend: true, ..Opened::default() }
    });
    stats
}

/// Clip of a node's compositing layer: everything (in screen pixels).
const LAYER_CLIP: kurbo::Rect = kurbo::Rect::new(-1e6, -1e6, 1e6, 1e6);

/// A node below full opacity or with a blend mode is drawn into its own layer.
fn needs_layer(node: &Node) -> bool {
    node.opacity < 1.0 || node.blend_mode != BlendMode::Normal
}

/// A frame that clips its content and has children to clip.
fn clips_children(node: &Node) -> bool {
    rf_scene::clips(node) && !node.children.is_empty()
}

enum Walk<'a> {
    /// A node to draw, with its local-to-screen transform; its children follow.
    Node(Affine, &'a Node),
    /// After the children of a node whose visit asked for it (`Opened::after`), inside its
    /// layer and outside its clip.
    After(Affine, &'a Node),
    /// Pops what a visit opened: after the children, first the clip, then the layer; or,
    /// after the last sibling, what a `Mask` opened.
    End,
    /// A visible node used as a mask, with its local-to-screen transform: not drawn; it clips
    /// the siblings that follow it until the `End` after the last of them.
    Mask(Affine, &'a Node),
}

/// What a `Walk::Node` visit opened, closed after the node's children.
#[derive(Default)]
struct Opened {
    /// A layer (opacity, blend mode).
    layer: bool,
    /// A clip layer for the children.
    clip: bool,
    /// Visit the node again (`Walk::After`) after its children.
    after: bool,
    /// Visit the children at all.
    descend: bool,
}

/// Visits the visible subtrees of `roots` (children of a node whose local-to-screen
/// transform is `base`) back to front, parents before children, with each node's
/// local-to-screen transform. Nodes with zero layer opacity are skipped with their subtree.
/// Iterative, so deep trees cannot overflow the stack.
fn walk<'a>(doc: &'a Document, roots: &[NodeId], base: Affine, mut visit: impl FnMut(Walk<'a>) -> Opened) {
    enum Item<'a> {
        Visit(NodeId, Affine),
        After(Affine, &'a Node),
        End,
    }
    let mut stack: Vec<Item> = Vec::new();
    push_siblings(doc, &mut stack, roots, base);
    while let Some(item) = stack.pop() {
        match item {
            Item::Visit(id, parent) => {
                let Some(node) = doc.get(id) else { continue };
                if node.is_mask && node.visible {
                    visit(Walk::Mask(parent * node.transform, node));
                    continue;
                }
                if !node.visible || node.opacity <= 0.0 {
                    continue;
                }
                let t = parent * node.transform;
                let opened = visit(Walk::Node(t, node));
                if opened.layer {
                    stack.push(Item::End);
                }
                if opened.after {
                    stack.push(Item::After(t, node));
                }
                if opened.clip {
                    stack.push(Item::End);
                }
                if opened.descend {
                    push_siblings(doc, &mut stack, &node.children, t);
                }
            }
            Item::After(t, node) => {
                visit(Walk::After(t, node));
            }
            Item::End => {
                visit(Walk::End);
            }
        }
    }

    /// Visits of `ids` (siblings under `t`) in order, after one `End` per visible mask among
    /// them, which closes its clip after the last sibling.
    fn push_siblings<'a>(doc: &Document, stack: &mut Vec<Item<'a>>, ids: &[NodeId], t: Affine) {
        let masks = ids.iter().filter(|c| doc.get(**c).is_some_and(|n| n.is_mask && n.visible)).count();
        stack.extend(std::iter::repeat_with(|| Item::End).take(masks));
        stack.extend(ids.iter().rev().map(|c| Item::Visit(*c, t)));
    }
}

#[cfg(test)]
mod tests;
#[cfg(test)]
mod stroke_tests;
#[cfg(test)]
mod clip_tests;
#[cfg(test)]
mod mask_tests;
