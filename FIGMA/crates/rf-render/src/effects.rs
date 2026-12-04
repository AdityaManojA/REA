//! Effects in the scene: drop shadows, inner shadows, layer blur and background blur.
//!
//! A shadow of an opaque (rounded) rectangle is drawn directly with vello's blurred rounded
//! rectangle. Everything else is drawn off-screen: building the scene records a [`Job`] (the
//! node, or its shape, as a small scene of its own) and draws a placeholder image where the
//! result goes; before the scene is rendered, [`Effects::prepare`] renders each job, blurs
//! it on the GPU (`blur.rs`) and puts the result in place of its placeholder.
//!
//! Jobs are kept per thread between building a scene and rendering it, so a scene with
//! effects is rendered on the thread that built it, before that thread builds the next one
//! (as every caller does). A placeholder left without its job draws nothing.

use std::cell::RefCell;
use std::collections::HashMap;
use std::fmt::Write as _;
use std::hash::{DefaultHasher, Hash, Hasher};
use std::sync::Arc;

use kurbo::{Affine, Point, Rect, Shape, Vec2};
use rf_model::{effective_align, effects_bounds, local_path, strokes_bounds, Document, Effect, Node, NodeId, NodeKind, NodeProps, StrokeAlign};
use vello::peniko::{self, Blob, BlendMode, Compose, Fill, ImageAlphaType, ImageBrush, ImageData, ImageFormat, Mix};
use vello::wgpu;
use vello::Scene;

use crate::blur::{texture, Blur, BlurParams, Finish};
use crate::{draw_fills, draw_tree, draw_tree_until, paint, RenderError, TextLayouter};

/// Blur standard deviations above this many texels are reached by rendering smaller.
const MAX_SIGMA_TEXELS: f64 = 8.0;
/// Longest side of an effect texture (vello packs every image of a frame into one atlas
/// of at most 8192 × 8192).
const MAX_SIDE: f64 = 4096.0;
/// Zoom steps per doubling at which off-screen effects are re-rendered; in between, the
/// nearest step is scaled (so zooming does not re-blur every frame).
const ZOOM_STEPS: f64 = 8.0;
/// Clip of the layer a negative spread erases through: everything.
const ALL: Rect = Rect::new(-1e7, -1e7, 1e7, 1e7);

/// One off-screen effect waiting to be rendered.
pub(crate) struct Job {
    /// Everything the result depends on; equal keys give equal pixels.
    pub key: u64,
    /// The placeholder drawn in the scene; the result replaces it.
    pub image: ImageData,
    /// Drawn and blurred.
    pub source: Scene,
    /// Cut out of (drop shadow) or kept by (inner shadow) the result; `None` = `source`.
    pub mask: Option<Scene>,
    pub params: BlurParams,
}

#[derive(Default)]
struct State {
    jobs: Vec<Job>,
    /// One placeholder per key, kept while scenes use it (so the renderer's image atlas
    /// can keep the result).
    placeholders: HashMap<u64, (ImageData, bool)>,
}

thread_local! {
    static STATE: RefCell<State> = RefCell::new(State::default());
}

/// Starts a scene: jobs of an earlier scene that was never rendered are dropped.
pub(crate) fn begin() {
    STATE.with_borrow_mut(|s| s.jobs.clear());
}

/// Ends a scene: placeholders it did not use are dropped.
pub(crate) fn sweep() {
    STATE.with_borrow_mut(|s| s.placeholders.retain(|_, (_, used)| std::mem::take(used)));
}

/// The jobs of the latest scene built on this thread, in the order they must be rendered.
pub(crate) fn take_jobs() -> Vec<Job> {
    STATE.with_borrow_mut(|s| std::mem::take(&mut s.jobs))
}

fn visible(fx: &[Effect]) -> impl Iterator<Item = &Effect> {
    fx.iter().filter(|e| e.visible())
}

/// Draws the visible drop shadows of `node` (below it).
pub(crate) fn drop_shadows(doc: &Document, t: Affine, node: &Node, fx: &[Effect], text: &mut TextLayouter, out: &mut Scene) {
    for e in visible(fx) {
        let Effect::DropShadow { color, offset, blur, spread, show_behind, .. } = *e else { continue };
        if let Some(radius) = opaque_rect(node) {
            let r = Rect::from_origin_size(Point::ZERO, node.size).inflate(spread, spread) + offset;
            blurred_rect(t, r, radius + spread, blur, color, false, None, out);
        } else {
            let finish = Finish::DropShadow { color: rgba(color), knockout: !show_behind };
            offscreen(doc, t, node, Source::Tree(false), Shadow { offset, spread, blur }, finish, text, out);
        }
    }
}

/// Draws the visible inner shadows of `node` that go over its own fills; for a group (the
/// shape is its children) see [`after_children`].
pub(crate) fn inner_shadows(doc: &Document, t: Affine, node: &Node, fx: &[Effect], text: &mut TextLayouter, out: &mut Scene) {
    if node.kind == NodeKind::Group {
        return;
    }
    for e in visible(fx) {
        let Effect::InnerShadow { color, offset, blur, spread, .. } = *e else { continue };
        if let Some(radius) = opaque_rect(node) {
            let r = Rect::from_origin_size(Point::ZERO, node.size).inflate(-spread, -spread) + offset;
            blurred_rect(t, r, radius - spread, blur, color, true, Some(&local_path(node)), out);
        } else {
            let finish = Finish::InnerShadow { color: rgba(color) };
            offscreen(doc, t, node, Source::Fills, Shadow { offset, spread: -spread, blur }, finish, text, out);
        }
    }
}

/// A group's inner shadows are drawn after its children (`Walk::After`).
pub(crate) fn needs_after_children(node: &Node, fx: &[Effect]) -> bool {
    node.kind == NodeKind::Group && visible(fx).any(|e| matches!(e, Effect::InnerShadow { .. }))
}

/// A group's inner shadows, over its children.
pub(crate) fn after_children(doc: &Document, t: Affine, node: &Node, text: &mut TextLayouter, out: &mut Scene) {
    for e in visible(&node.effects) {
        let Effect::InnerShadow { color, offset, blur, spread, .. } = *e else { continue };
        let finish = Finish::InnerShadow { color: rgba(color) };
        offscreen(doc, t, node, Source::Tree(false), Shadow { offset, spread: -spread, blur }, finish, text, out);
    }
}

/// With a visible layer blur, draws `node` with its children blurred (each layer blur in
/// turn would blur the same drawing again: their radii combine) and returns true; the
/// caller then draws nothing more of it.
pub(crate) fn layer_blur(doc: &Document, t: Affine, node: &Node, fx: &[Effect], text: &mut TextLayouter, out: &mut Scene) -> bool {
    let blur = combined_blur(fx, |e| matches!(e, Effect::LayerBlur { .. }));
    if blur <= 0.0 {
        return false;
    }
    offscreen(doc, t, node, Source::Tree(true), Shadow { offset: Vec2::ZERO, spread: 0.0, blur }, Finish::Blur, text, out);
    true
}

/// With a visible background blur, replaces what is already drawn inside `node`'s outline
/// (everything on its page behind it) with a blurred copy of it, before `node` is drawn.
pub(crate) fn background_blur(doc: &Document, t: Affine, node: &Node, fx: &[Effect], text: &mut TextLayouter, out: &mut Scene) {
    let blur = combined_blur(fx, |e| matches!(e, Effect::BackgroundBlur { .. }));
    if blur <= 0.0 {
        return;
    }
    let shape = local_path(node);
    out.push_layer(Fill::NonZero, BlendMode::new(Mix::Normal, Compose::DestOut), 1.0, t, &shape);
    out.fill(Fill::NonZero, t, peniko::Color::BLACK, None, &shape);
    out.pop_layer();
    out.push_clip_layer(Fill::NonZero, t, &shape);
    offscreen(doc, t, node, Source::Behind, Shadow { offset: Vec2::ZERO, spread: 0.0, blur }, Finish::Blur, text, out);
    out.pop_layer();
}

/// True when a visible layer in the subtrees of `roots` has a visible background blur.
pub(crate) fn any_background_blur(doc: &Document, roots: &[NodeId]) -> bool {
    let mut stack = roots.to_vec();
    while let Some(n) = stack.pop().and_then(|id| doc.get(id)) {
        if n.visible {
            if visible(&n.effects).any(|e| matches!(e, Effect::BackgroundBlur { .. })) {
                return true;
            }
            stack.extend(&n.children);
        }
    }
    false
}

/// The blur radius of the visible effects `which` picks, applied together (Gaussian blurs in
/// sequence add their variances); 0 without any.
fn combined_blur(fx: &[Effect], which: impl Fn(&Effect) -> bool) -> f64 {
    visible(fx).filter(|e| which(e)).map(|e| e.blur() * e.blur()).sum::<f64>().sqrt()
}

/// One kind of a node's effects, drawn on its own by [`render_effect`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum EffectPart {
    /// Below the node.
    DropShadows,
    /// Over its fills (over the children of a group).
    InnerShadows,
    /// The node and its children, blurred: stands for them.
    LayerBlur,
    /// What lies behind it on its page, blurred, inside its outline.
    BackgroundBlur,
}

impl EffectPart {
    /// True when `e` is drawn by this part.
    pub fn has(self, e: &Effect) -> bool {
        matches!(
            (self, e),
            (EffectPart::DropShadows, Effect::DropShadow { .. })
                | (EffectPart::InnerShadows, Effect::InnerShadow { .. })
                | (EffectPart::LayerBlur, Effect::LayerBlur { .. })
                | (EffectPart::BackgroundBlur, Effect::BackgroundBlur { .. })
        )
    }
}

/// A rendered [`EffectPart`]: straight-alpha RGBA8 pixels covering `rect` (node-local units).
#[derive(Debug, Clone, PartialEq)]
pub struct EffectImage {
    pub rect: Rect,
    pub width: u32,
    pub height: u32,
    pub rgba: Vec<u8>,
}

/// Renders `part` of node `id`'s visible effects alone, as the canvas draws them, in the
/// node's local space at `scale` pixels per unit (less when a side would exceed
/// `MAX_SIDE`), for exporters that draw the node itself another way (PDF). `Ok(None)` when
/// the node has no such visible effect.
pub fn render_effect(doc: &Document, id: NodeId, part: EffectPart, scale: f64, backend: crate::BackendChoice) -> Result<Option<EffectImage>, RenderError> {
    let Some(node) = doc.get(id) else { return Ok(None) };
    if !visible(&node.effects).any(|e| part.has(e)) {
        return Ok(None);
    }
    let rect = effects_bounds(&node.effects, content_bounds(doc, node)).union(local_path(node).bounding_box());
    let scale = scale.min(MAX_SIDE / rect.width()).min(MAX_SIDE / rect.height());
    if !(rect.area() > 0.0 && scale.is_finite() && scale > 0.0) {
        return Ok(None);
    }
    let (w, h) = ((rect.width() * scale).ceil() as u32, (rect.height() * scale).ceil() as u32);
    let t = Affine::scale(scale) * Affine::translate(-rect.origin().to_vec2());
    let mut scene = Scene::new();
    let drawn = crate::text::with_layouter(|text| {
        begin();
        let fx = &node.effects;
        match part {
            EffectPart::DropShadows => drop_shadows(doc, t, node, fx, text, &mut scene),
            EffectPart::InnerShadows if node.kind == NodeKind::Group => after_children(doc, t, node, text, &mut scene),
            EffectPart::InnerShadows => inner_shadows(doc, t, node, fx, text, &mut scene),
            // A blur of 0 draws nothing: the node is drawn as it is.
            EffectPart::LayerBlur => return layer_blur(doc, t, node, fx, text, &mut scene),
            EffectPart::BackgroundBlur => background_blur(doc, t, node, fx, text, &mut scene),
        }
        true
    });
    if !drawn {
        return Ok(None);
    }
    let rgba = crate::render_offscreen(backend, &scene, w, h, peniko::Color::TRANSPARENT);
    sweep();
    let size = (f64::from(w) / scale, f64::from(h) / scale);
    Ok(Some(EffectImage { rect: Rect::from_origin_size(rect.origin(), size), width: w, height: h, rgba: rgba? }))
}

fn rgba(c: rf_model::Color) -> [f32; 4] {
    [c.r, c.g, c.b, c.a]
}

/// The uniform corner radius of a node that draws exactly an opaque (rounded) rectangle of
/// its size: one fully opaque solid fill, strokes only inside, children only clipped inside.
fn opaque_rect(node: &Node) -> Option<f64> {
    let radius = match node.props {
        NodeProps::RoundedRect { radii } if radii.iter().all(|r| *r == radii[0]) => radii[0],
        NodeProps::None if node.kind == NodeKind::Frame => 0.0,
        _ => return None,
    };
    let children_ok = node.children.is_empty() || rf_scene::clips(node);
    let opaque = node.fills.iter().any(|p| p.visible() && p.opacity() >= 1.0 && p.solid_color().is_some_and(|c| c.a >= 1.0));
    let strokes_inside =
        node.strokes.iter().all(|s| paint::brush(&s.paint).is_none() || effective_align(node, s) == StrokeAlign::Inside);
    (children_ok && opaque && strokes_inside && node.size.width > 0.0 && node.size.height > 0.0).then_some(radius.max(0.0))
}

/// Draws `rect` (local units, corner `radius`) blurred by `blur` in `color`; with `invert`,
/// the inverse coverage inside `clip` (an inner shadow).
#[allow(clippy::too_many_arguments)]
fn blurred_rect(t: Affine, rect: Rect, radius: f64, blur: f64, color: rf_model::Color, invert: bool, clip: Option<&kurbo::BezPath>, out: &mut Scene) {
    let color = peniko::Color::new(rgba(color));
    // At least a third of a screen pixel, as anti-aliasing.
    let scale = t.determinant().abs().sqrt();
    let sigma = (blur / 2.0).max(if scale > 0.0 { 0.33 / scale } else { 0.0 });
    let (w, h) = (rect.width().max(0.0), rect.height().max(0.0));
    let rect = Rect::from_center_size(rect.center(), (w, h));
    let radius = radius.clamp(0.0, w.min(h) / 2.0);
    match clip {
        Some(shape) if invert => out.draw_blurred_rounded_rect_in(shape, t, rect, color, radius, sigma, true),
        _ if w > 0.0 && h > 0.0 => out.draw_blurred_rounded_rect(t, rect, color, radius, sigma),
        _ => {}
    }
}

/// What an off-screen effect draws of the node.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
enum Source {
    /// The node with its children, without its own effects (but with its inner shadows when
    /// true) and layer.
    Tree(bool),
    /// The node's own fills.
    Fills,
    /// What lies behind the node on its page (everything drawn before it).
    Behind,
}

/// Geometry of an off-screen effect, in local units. `spread` grows (or shrinks) the drawn
/// source along the node's outline.
#[derive(Debug, Clone, Copy)]
struct Shadow {
    offset: Vec2,
    spread: f64,
    blur: f64,
}

/// Records a job for an off-screen effect of `node` (drawn at `t`) and draws its placeholder.
#[allow(clippy::too_many_arguments)]
fn offscreen(doc: &Document, t: Affine, node: &Node, source: Source, sh: Shadow, finish: Finish, text: &mut TextLayouter, out: &mut Scene) {
    let s = t.determinant().abs().sqrt();
    if !(s.is_finite() && s > 1e-9) {
        return;
    }
    // Rendered at the nearest zoom step without the translation (so panning reuses it),
    // then placed with the rest.
    let step = ((s.log2() * ZOOM_STEPS).round() / ZOOM_STEPS).exp2();
    let [a, b, c, d, tx, ty] = t.as_coeffs();
    let lin = Affine::new([a, b, c, d, 0.0, 0.0]) * Affine::scale(step / s);
    let place = Affine::translate((tx, ty)) * Affine::scale(s / step);

    let content = lin.transform_rect_bbox(match source {
        Source::Tree(_) => content_bounds(doc, node),
        Source::Fills => Rect::from_origin_size(Point::ZERO, node.size),
        Source::Behind => local_path(node).bounding_box(),
    });
    let spread = sh.spread * step;
    let sigma = sh.blur / 2.0 * step;
    let offset = lin * sh.offset.to_point() - Point::ZERO;
    let grown = content.inflate(spread.max(0.0), spread.max(0.0));
    let region = match finish {
        Finish::DropShadow { .. } => grown.union(grown + offset),
        Finish::InnerShadow { .. } | Finish::Blur => grown,
    };
    let margin = 3.0 * sigma + 2.0;
    let region = region.inflate(margin, margin);
    if !(region.width() > 0.0 && region.height() > 0.0 && region.area().is_finite()) {
        return;
    }
    let down = (sigma / MAX_SIGMA_TEXELS).max(region.width() / MAX_SIDE).max(region.height() / MAX_SIDE).max(1.0);
    let (w, h) = ((region.width() / down).ceil() as u32, (region.height() / down).ceil() as u32);
    let origin = region.origin().to_vec2();
    // Local units to texels.
    let x = Affine::scale(1.0 / down) * Affine::translate(-origin) * lin;

    let mut key = DefaultHasher::new();
    match rf_scene::page_of(doc, node.id).and_then(|p| doc.get(p)) {
        // Everything on the page (and where the node is on it).
        Some(page) if source == Source::Behind => {
            node.id.hash(&mut key);
            hash_subtree(doc, page, &mut key);
        }
        _ => hash_subtree(doc, node, &mut key),
    }
    if source == Source::Tree(true) {
        format!("{:?}", node.effects.iter().filter(|e| matches!(e, Effect::InnerShadow { .. })).collect::<Vec<_>>()).hash(&mut key);
    }
    (source, w, h).hash(&mut key);
    for v in lin.as_coeffs().into_iter().chain([down, origin.x, origin.y, sh.offset.x, sh.offset.y, sh.spread, sh.blur]) {
        v.to_bits().hash(&mut key);
    }
    format!("{finish:?}").hash(&mut key);
    let key = key.finish();
    let image = placeholder(key, w, h);
    let place = place * Affine::translate(origin) * Affine::scale(down);
    if STATE.with_borrow(|s| s.jobs.iter().any(|j| j.key == key)) {
        // Already drawn in this scene (as a background blur's backdrop sees it, say).
        out.draw_image(&ImageBrush::new(image), place);
        return;
    }

    let params = BlurParams {
        sigma: (sigma / down) as f32,
        offset: [(offset.x / down) as f32, (offset.y / down) as f32],
        finish,
    };
    let mut src = Scene::new();
    keep_atlas(&mut src);
    draw_source(doc, node, source, x, text, &mut src);
    // A drop shadow is cut out by the node's whole shape, not just by what is opaque in it.
    let cut_shape = matches!(finish, Finish::DropShadow { knockout: true, .. }) && has_outline(node);
    let spread_applies = sh.spread != 0.0 && has_outline(node);
    let mask = (cut_shape || spread_applies).then(|| {
        let mut mask = Scene::new();
        keep_atlas(&mut mask);
        draw_source(doc, node, source, x, text, &mut mask);
        if cut_shape {
            mask.fill(Fill::NonZero, x, peniko::Color::BLACK, None, &local_path(node));
        }
        mask
    });
    if spread_applies {
        grow(node, x, sh.spread, &mut src);
    }
    out.draw_image(&ImageBrush::new(image.clone()), place);
    STATE.with_borrow_mut(|s| s.jobs.push(Job { key, image, source: src, mask, params }));
}

/// Draws nothing visible, but with a gradient, so the scene has a late-bound resource. vello
/// 0.12 replaces its image atlas with a 1 × 1 one when it renders a scene without any (images,
/// gradients, glyphs), and then loses every image of the next frame it believes resident.
fn keep_atlas(out: &mut Scene) {
    let clear = [peniko::Color::TRANSPARENT, peniko::Color::TRANSPARENT];
    let brush = peniko::Gradient::new_linear((0.0, 0.0), (1.0, 0.0)).with_stops(clear);
    out.fill(Fill::NonZero, Affine::IDENTITY, &brush, None, &Rect::new(-2.0, -2.0, -1.0, -1.0));
}

/// The placeholder image for `key`: transparent pixels, never read when the job's result
/// replaces them. The zeroed buffer is not touched, so it costs no memory until then.
fn placeholder(key: u64, w: u32, h: u32) -> ImageData {
    STATE.with_borrow_mut(|s| {
        let (image, used) = s.placeholders.entry(key).or_insert_with(|| {
            let data = Blob::new(Arc::new(vec![0u8; w as usize * h as usize * 4]));
            (ImageData { data, format: ImageFormat::Rgba8, alpha_type: ImageAlphaType::Alpha, width: w, height: h }, false)
        });
        *used = true;
        image.clone()
    })
}

fn draw_source(doc: &Document, node: &Node, source: Source, x: Affine, text: &mut TextLayouter, out: &mut Scene) {
    match source {
        Source::Tree(inner) => {
            if let Some(inv) = invertible(node.transform) {
                draw_tree(doc, &[node.id], x * inv, Some((node.id, inner)), text, out);
            }
        }
        Source::Fills => draw_fills(doc, x, node, text, out),
        Source::Behind => {
            let page = rf_scene::page_of(doc, node.id).and_then(|p| doc.get(p));
            let world = |id| rf_scene::world_transform(doc, id);
            let page_world = page.and_then(|p| world(p.id));
            if let (Some(page), Some(inv), Some(page_world)) = (page, world(node.id).and_then(invertible), page_world) {
                draw_tree_until(doc, &page.children, x * inv * page_world, None, Some(node.id), text, out);
            }
        }
    }
}

/// Nodes whose outline a spread can follow (not text, not groups).
fn has_outline(node: &Node) -> bool {
    !matches!(node.props, NodeProps::Text(_)) && node.kind != NodeKind::Group
}

/// Grows (`by` > 0) or shrinks the source drawn in `out` along the node's outline.
fn grow(node: &Node, x: Affine, by: f64, out: &mut Scene) {
    let style = kurbo::Stroke::new(2.0 * by.abs()).with_join(kurbo::Join::Round);
    let path = local_path(node);
    if by > 0.0 {
        out.stroke(&style, x, peniko::Color::BLACK, None, &path);
    } else {
        out.push_layer(Fill::NonZero, BlendMode::new(Mix::Normal, Compose::DestOut), 1.0, Affine::IDENTITY, &ALL);
        out.stroke(&style, x, peniko::Color::BLACK, None, &path);
        out.pop_layer();
    }
}

fn invertible(a: Affine) -> Option<Affine> {
    let d = a.determinant();
    (d.is_finite() && d.abs() > 1e-12).then(|| a.inverse())
}

/// Local bounds of what `node` and its visible children draw (outline, strokes, effects).
fn content_bounds(doc: &Document, node: &Node) -> Rect {
    let own = local_path(node).bounding_box();
    let own = strokes_bounds(node).map_or(own, |b| b.union(own));
    let text = match &node.props {
        // Glyphs may overhang the box; a generous allowance.
        NodeProps::Text(p) => own.inflate(p.font_size, p.font_size),
        _ => own,
    };
    node.children
        .iter()
        .filter_map(|c| doc.get(*c))
        .filter(|c| c.visible)
        .map(|c| c.transform.transform_rect_bbox(effects_bounds(&c.effects, content_bounds(doc, c))))
        .fold(text, |a, b| a.union(b))
}

/// Hashes everything about `node`'s subtree that its off-screen drawing depends on, except
/// the node's own position, layer and effects (applied outside it).
fn hash_subtree(doc: &Document, node: &Node, h: &mut DefaultHasher) {
    struct W<'a>(&'a mut DefaultHasher);
    impl std::fmt::Write for W<'_> {
        fn write_str(&mut self, s: &str) -> std::fmt::Result {
            self.0.write(s.as_bytes());
            Ok(())
        }
    }
    let mut w = W(h);
    let _ = write!(w, "{:?}{:?}{:?}{:?}{:?}{:?}", node.kind, node.size, node.props, node.fills, node.strokes, node.clips_content);
    let mut stack: Vec<_> = node.children.clone();
    while let Some(id) = stack.pop() {
        if let Some(n) = doc.get(id) {
            let _ = write!(w, "{n:?}");
            stack.extend(n.children.iter().copied());
        }
    }
}

/// The off-screen part of a renderer: the blur pipelines and, for a window, the results of
/// the latest frame (reused while their keys stay the same).
#[derive(Default)]
pub(crate) struct Effects {
    blur: Option<Blur>,
    cache: HashMap<u64, Cached>,
    frame: u64,
    /// Jobs rendered and blurred so far (cache misses).
    pub rendered: u64,
}

struct Cached {
    texture: wgpu::Texture,
    image: ImageData,
    frame: u64,
}

impl Effects {
    /// Renders this thread's pending jobs (or reuses earlier results) and puts the results in
    /// place of their placeholders in `vello`. Results not used by this scene are dropped.
    pub fn prepare(&mut self, device: &wgpu::Device, queue: &wgpu::Queue, vello: &mut vello::Renderer) -> Result<(), RenderError> {
        self.frame += 1;
        for job in take_jobs() {
            if let Some(c) = self.cache.get_mut(&job.key) {
                c.frame = self.frame;
                if c.image.data.id() != job.image.data.id() {
                    vello.override_image(&c.image, None);
                    vello.override_image(&job.image, Some(copy_source(&c.texture)));
                    c.image = job.image;
                }
                continue;
            }
            let texture = self.render(device, queue, vello, &job)?;
            vello.override_image(&job.image, Some(copy_source(&texture)));
            self.cache.insert(job.key, Cached { texture, image: job.image, frame: self.frame });
        }
        let frame = self.frame;
        self.cache.retain(|_, c| {
            let keep = c.frame == frame;
            if !keep {
                vello.override_image(&c.image, None);
            }
            keep
        });
        Ok(())
    }

    fn render(&mut self, device: &wgpu::Device, queue: &wgpu::Queue, vello: &mut vello::Renderer, job: &Job) -> Result<wgpu::Texture, RenderError> {
        self.rendered += 1;
        let (w, h) = (job.image.width, job.image.height);
        let draw = |vello: &mut vello::Renderer, scene: &Scene| -> Result<wgpu::Texture, RenderError> {
            let t = texture(device, w, h, wgpu::TextureUsages::STORAGE_BINDING | wgpu::TextureUsages::TEXTURE_BINDING);
            let params = vello::RenderParams {
                base_color: peniko::Color::TRANSPARENT,
                width: w,
                height: h,
                antialiasing_method: vello::AaConfig::Area,
            };
            vello
                .render_to_texture(device, queue, scene, &t.create_view(&Default::default()), &params)
                .map_err(|e| RenderError::Vello(e.to_string()))?;
            Ok(t)
        };
        let src = draw(vello, &job.source)?;
        let mask = match &job.mask {
            Some(m) => draw(vello, m)?,
            None => src.clone(),
        };
        let blur = self.blur.get_or_insert_with(|| Blur::new(device));
        let mut encoder = device.create_command_encoder(&Default::default());
        let out = blur.run(device, &mut encoder, &src, &mask, &job.params);
        queue.submit([encoder.finish()]);
        Ok(out)
    }
}

fn copy_source(t: &wgpu::Texture) -> wgpu::TexelCopyTextureInfoBase<wgpu::Texture> {
    wgpu::TexelCopyTextureInfoBase { texture: t.clone(), mip_level: 0, origin: wgpu::Origin3d::ZERO, aspect: wgpu::TextureAspect::All }
}

#[cfg(test)]
#[path = "effects_tests.rs"]
mod tests;
