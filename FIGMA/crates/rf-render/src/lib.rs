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
    page_scene(doc, page, view, None, text, out);
}

/// [`build_page_scene`] for a screen that shows only `visible` (pixels, in the space `view`
/// maps to): layers that cannot draw anything inside it are left out, and so are frames
/// that clip their content, with all of it. What shows inside `visible` is drawn exactly as
/// by [`build_page_scene`]; on a large page zoomed in, most of the page is skipped.
pub fn build_visible_scene(doc: &Document, page: NodeId, view: &Viewport, visible: kurbo::Rect, out: &mut Scene) {
    text::with_layouter(|l| page_scene(doc, page, view, Some(visible), l, out));
}

fn page_scene(doc: &Document, page: NodeId, view: &Viewport, visible: Option<kurbo::Rect>, text: &mut TextLayouter, out: &mut Scene) {
    effects::begin();
    if let Some(root) = doc.get(page) {
        let base = view.to_affine() * rf_scene::world_transform(doc, page).unwrap_or(Affine::IDENTITY);
        // A background blur replaces what lies behind it, so the page is drawn into a layer of
        // its own: what it erases is the page's drawing, never the colour under it. (Frames
        // that clip and lie off screen are not drawn, so their blurs do not count.)
        let shown: Vec<NodeId> = match visible {
            Some(v) => {
                let on = |n: &Node| !rf_scene::clips(n) || reaches(base * n.transform, drawn_box(n, None), v);
                root.children.iter().copied().filter(|id| doc.get(*id).is_some_and(on)).collect()
            }
            None => root.children.clone(),
        };
        let backdrop = effects::any_background_blur(doc, &shown);
        if backdrop {
            out.push_layer(Fill::NonZero, vello::peniko::Mix::Normal, 1.0, Affine::IDENTITY, &LAYER_CLIP);
        }
        draw_tree_in(doc, &root.children, base, None, None, visible, text, out);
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
    draw_tree_in(doc, roots, base, bare, until, None, text, out);
}

/// [`draw_tree_until`], leaving out what cannot show inside `visible` (screen pixels) when
/// it is given (see [`build_visible_scene`]).
#[allow(clippy::too_many_arguments)]
fn draw_tree_in(
    doc: &Document,
    roots: &[NodeId],
    base: Affine,
    bare: Option<(NodeId, bool)>,
    until: Option<NodeId>,
    visible: Option<kurbo::Rect>,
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
        match visible.and_then(|v| off_screen(doc, t, node, v, text)) {
            Some(Off::All) => return Opened::default(),
            Some(Off::Own) => {
                // Only its children may show; they are tested in turn.
                let layer = needs_layer(node);
                if layer {
                    out.push_layer(Fill::NonZero, paint::blend(node.blend_mode), node.opacity, Affine::IDENTITY, &LAYER_CLIP);
                }
                return Opened { layer, descend: true, ..Opened::default() };
            }
            None => {}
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

/// What of a node cannot show on screen.
enum Off {
    /// The node and its subtree.
    All,
    /// The node's own drawing (its children may still show).
    Own,
}

/// What of `node` (local-to-screen transform `t`) cannot show inside `visible`; `None` when
/// its own drawing may. A frame that clips its content, or a layer without children, draws
/// nothing outside its own reach (outline, strokes, glyphs, effects), so it goes whole. A
/// container that does not clip loses only its own drawing (with effects, which also draw
/// its children, it is kept).
fn off_screen(doc: &Document, t: Affine, node: &Node, visible: kurbo::Rect, text: &mut TextLayouter) -> Option<Off> {
    let whole = node.children.is_empty() || rf_scene::clips(node);
    if !whole && node.effects.iter().any(|e| e.visible()) {
        return None;
    }
    // A text's glyphs may overflow its box: they are laid out only when the box is off screen.
    let glyphs = matches!(node.props, NodeProps::Text(_));
    if reaches(t, drawn_box(node, None), visible) || (glyphs && reaches(t, drawn_box(node, Some(text)), visible)) {
        return None;
    }
    if !whole {
        return Some(Off::Own);
    }
    if !doc.images().is_empty() {
        // Panning back should not decode its images again.
        let mut ids = vec![node.id];
        while let Some(id) = ids.pop() {
            if let Some(n) = doc.get(id) {
                n.fills.iter().for_each(image::keep);
                ids.extend(&n.children);
            }
        }
    }
    Some(Off::All)
}

/// True when the local box `b` under `t` may reach `visible` (screen pixels, with a pixel or
/// two of margin for antialiasing); also when the transform is unusable.
fn reaches(t: Affine, b: kurbo::Rect, visible: kurbo::Rect) -> bool {
    let b = t.transform_rect_bbox(b);
    let m = 2.0;
    ![b.x0, b.y0, b.x1, b.y1].iter().all(|v| v.is_finite())
        || (b.x0 - m <= visible.x1 && visible.x0 <= b.x1 + m && b.y0 - m <= visible.y1 && visible.y0 <= b.y1 + m)
}

/// A local box holding everything `node` itself draws: its outline (with `text`, a text's
/// glyphs, which may overflow the box), grown by its strokes' reach and by its effects'.
fn drawn_box(node: &Node, text: Option<&mut TextLayouter>) -> kurbo::Rect {
    let mut b = rf_scene::local_box(node).abs();
    if let (NodeProps::Text(props), Some(text)) = (&node.props, text) {
        let layout = text.layout_cached(props, node.size.width);
        let top = layout.offset_in_box(props.vertical_align, node.size.height);
        let (w, lw) = (node.size.width, layout.width());
        // Glyphs may reach past their advances and line boxes (italics, marks): a margin of
        // the largest font size.
        let m = props.runs.iter().filter_map(|r| r.style.font_size).fold(layout.font_size, f64::max);
        b = b.union(kurbo::Rect::new((w - lw).min(0.0), top, w.max(lw), top + layout.height())).inflate(m, m);
    }
    let r = rf_scene::stroke_reach(node);
    rf_model::effects_bounds(&node.effects, b.inflate(r, r))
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
    if node.fills.is_empty() {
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
    if node.strokes.is_empty() {
        return;
    }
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
#[cfg(test)]
mod cull_tests;
