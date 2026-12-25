//! PDF export: one page per exported node, sized to its bounds (1 world unit = 1 pt).
//!
//! Vector shapes keep their curves; fills and strokes (width, caps, joins, miter limit,
//! dashes, inside/outside alignment, arrowheads, per-side widths) come from the same
//! `rf_model::stroke_parts` geometry the canvas draws. Solid, linear, radial and angular
//! gradients are PDF shadings, image fills embed the original PNG/JPEG/GIF/WebP bytes, layer
//! opacity and blend modes are transparency groups, frames that clip content and masks are
//! clip paths. Text is real text: the glyph runs of the canvas layout (`rf_render`), with the
//! font subsets embedded and a ToUnicode map, so it can be selected and searched.
//!
//! Shadows and blurs (PDF has no such effects) are images: each kind of a layer's effects is
//! rendered alone by `rf_render` at `EFFECT_SCALE` pixels per point, in the layer's own space,
//! and placed where the canvas draws it (a layer blur stands for the layer and its children).
//!
//! Not exported, and reported in [`PdfExport::warnings`]: effects when they cannot be rendered
//! (no graphics adapter), text outline strokes other than centred, and images that are
//! missing from the document.

use std::collections::HashMap;
use std::sync::Arc;

use krilla::geom::{Path, PathBuilder, Point, Size, Transform};
use krilla::image::Image;
use krilla::num::NormalizedF32;
use krilla::page::PageSettings;
use krilla::paint::{self, Fill, FillRule, LinearGradient, Pattern, RadialGradient, SpreadMethod, Stop, SweepGradient};
use krilla::surface::Surface;
use krilla::text::{Font, GlyphId, KrillaGlyph, Tag};
use krilla::Data;
use kurbo::{Affine, BezPath, PathEl, Rect, Shape};
use rf_model::{BlendMode, Color, Document, Node, NodeId, NodeKind, NodeProps, Paint, StrokeAlign, StrokeClip};
use rf_render::EffectPart;

use crate::{bad, IoError};

/// Pixels per point of the images that stand for effects (216 dpi).
const EFFECT_SCALE: f64 = 3.0;

/// A written PDF and what it leaves out.
#[derive(Debug, Clone, PartialEq)]
pub struct PdfExport {
    pub bytes: Vec<u8>,
    /// One line per kind of content the PDF does not reproduce; empty when it is complete.
    pub warnings: Vec<String>,
}

/// A PDF with one page per node of `ids` (their subtrees; hidden nodes are skipped and
/// reported). Empty `ids`: one page holding everything on the first page.
pub fn export_pdf(doc: &Document, ids: &[NodeId]) -> Result<PdfExport, IoError> {
    if ids.is_empty() {
        return export_pdf_page(doc, doc.first_page());
    }
    write_pdf(doc, ids.iter().map(|id| vec![*id]).collect(), true)
}

/// A PDF with one page holding everything on `page`.
pub fn export_pdf_page(doc: &Document, page: NodeId) -> Result<PdfExport, IoError> {
    write_pdf(doc, vec![doc.children(page).to_vec()], false)
}

/// `pages`: the top nodes drawn on each page; `named`: they were asked for, so a hidden one
/// is reported.
fn write_pdf(doc: &Document, pages: Vec<Vec<NodeId>>, named: bool) -> Result<PdfExport, IoError> {
    let mut out = krilla::Document::new();
    let mut w = Writer { doc, fonts: HashMap::new(), images: HashMap::new(), warnings: Vec::new(), effects: Vec::new(), effect_error: None };
    let mut written = 0;
    for tops in pages {
        let tops: Vec<NodeId> = tops.into_iter().filter(|id| doc.get(*id).is_some_and(|n| n.visible)).collect();
        let bounds = tops
            .iter()
            .filter_map(|id| drawn_bounds(doc, *id))
            .reduce(|a, b| a.union(b))
            .filter(|b| [b.x0, b.y0, b.x1, b.y1].iter().all(|v| v.is_finite()));
        let Some(bounds) = bounds else {
            if named {
                w.warn("A hidden or empty layer was not exported".into());
            }
            continue;
        };
        // A hairline (a lone horizontal line) still gets a page.
        let size = PageSettings::from_wh(bounds.width().max(1.0) as f32, bounds.height().max(1.0) as f32);
        let mut page = out.start_page_with(size.ok_or_else(|| bad("invalid page size"))?);
        let mut surface = page.surface();
        let base = Affine::translate((-bounds.x0, -bounds.y0));
        let placed: Vec<(NodeId, Affine)> = tops
            .iter()
            .map(|&id| {
                let parent = doc.get(id).and_then(|n| n.parent).and_then(|p| rf_scene::world_transform(doc, p));
                (id, base * parent.unwrap_or(Affine::IDENTITY))
            })
            .collect();
        w.siblings(&mut surface, &placed);
        surface.finish();
        page.finish();
        written += 1;
    }
    if written == 0 {
        return Err(bad("nothing to export"));
    }
    w.effect_warnings();
    let bytes = out.finish().map_err(|e| IoError::Encode(format!("PDF: {e}")))?;
    Ok(PdfExport { bytes, warnings: w.warnings })
}

/// World bounds of what `id` draws: its outline with strokes and its visible descendants',
/// except that a frame that clips content shows nothing beyond its own outline. A group's own
/// box is not drawn. Shadows and layer blur grow it.
fn drawn_bounds(doc: &Document, id: NodeId) -> Option<Rect> {
    let n = doc.get(id)?;
    let kids: Vec<Rect> =
        n.children.iter().filter(|c| doc.get(**c).is_some_and(|c| c.visible)).filter_map(|c| drawn_bounds(doc, *c)).collect();
    let own = (n.kind != NodeKind::Group || kids.is_empty()).then(|| rf_scene::visual_bounds(doc, id)).flatten();
    if rf_scene::clips(n) && own.is_some() {
        return own;
    }
    own.into_iter().chain(kids).reduce(|a, b| a.union(b))
}

/// A laid-out font: file, face and variable-font axes.
type FontKey = (u64, u32, Vec<([u8; 4], u32)>);

struct Writer<'a> {
    doc: &'a Document,
    fonts: HashMap<FontKey, Option<Font>>,
    images: HashMap<String, Option<Image>>,
    warnings: Vec<String>,
    /// (effect name, layers) left out because they could not be rendered.
    effects: Vec<(&'static str, usize)>,
    /// Why effects cannot be rendered (set by the first failure; later ones are not tried).
    effect_error: Option<String>,
}

impl Writer<'_> {
    fn warn(&mut self, msg: String) {
        if !self.warnings.contains(&msg) {
            self.warnings.push(msg);
        }
    }

    fn effect_warnings(&mut self) {
        for (name, n) in std::mem::take(&mut self.effects) {
            let layers = if n == 1 { "1 layer".to_string() } else { format!("{n} layers") };
            let why = self.effect_error.clone().unwrap_or_default();
            self.warn(format!("{name} on {layers} was left out: effects could not be rendered ({why})"));
        }
    }

    /// Sibling nodes in order, each with the transform above its own. A visible mask among
    /// them is not drawn: the siblings after it are clipped to its outline.
    fn siblings(&mut self, s: &mut Surface, ids: &[(NodeId, Affine)]) {
        let mut open = 0;
        let mut hidden = false;
        for &(id, parent) in ids {
            match self.doc.get(id) {
                Some(m) if m.is_mask && m.visible => match kpath(&(parent * m.transform * rf_model::local_path(m))) {
                    Some(p) => {
                        s.push_clip_path(&p, &FillRule::NonZero);
                        open += 1;
                    }
                    // An outline with no area masks everything after it.
                    None => hidden = true,
                },
                _ if hidden => {}
                _ => self.node(s, id, parent),
            }
        }
        for _ in 0..open {
            s.pop();
        }
    }

    /// `id` and its children; `parent` is the transform above `id`'s own.
    fn node(&mut self, s: &mut Surface, id: NodeId, parent: Affine) {
        let Some(n) = self.doc.get(id) else { return };
        if !n.visible {
            return;
        }
        // A background blur goes over what is behind, inside the outline, before the layer.
        if n.effects.iter().any(|e| e.visible() && EffectPart::BackgroundBlur.has(e)) {
            s.push_transform(&transform(parent * n.transform));
            self.effect(s, n, EffectPart::BackgroundBlur);
            s.pop();
        }
        // The node and its children are one layer: blended and faded together.
        let mut pops = 0;
        if n.blend_mode != BlendMode::Normal {
            s.push_blend_mode(blend(n.blend_mode));
            pops += 1;
        }
        match NormalizedF32::new(n.opacity.clamp(0.0, 1.0)) {
            Some(o) if o != NormalizedF32::ONE => {
                s.push_opacity(o);
                pops += 1;
            }
            _ if n.blend_mode != BlendMode::Normal => {
                s.push_isolated();
                pops += 1;
            }
            _ => {}
        }
        s.push_transform(&transform(parent * n.transform));
        pops += 1;
        self.effect(s, n, EffectPart::DropShadows);
        if self.effect(s, n, EffectPart::LayerBlur) {
            // The blurred image stands for the node and its children.
            for _ in 0..pops {
                s.pop();
            }
            return;
        }
        match &n.props {
            NodeProps::Text(_) => {
                self.text(s, n);
                self.effect(s, n, EffectPart::InnerShadows);
            }
            _ => {
                self.fills(s, n);
                if n.kind != NodeKind::Group {
                    self.effect(s, n, EffectPart::InnerShadows);
                }
                self.strokes(s, n);
            }
        }
        // Clip content: the children inside the frame's outline.
        let clip = (rf_scene::clips(n) && !n.children.is_empty()).then(|| kpath(&rf_model::local_path(n))).flatten();
        if let Some(p) = &clip {
            s.push_clip_path(p, &FillRule::NonZero);
            pops += 1;
        }
        let kids: Vec<(NodeId, Affine)> = n.children.iter().map(|c| (*c, Affine::IDENTITY)).collect();
        // A frame whose outline has no area clips everything away.
        if clip.is_some() || !(rf_scene::clips(n) && !n.children.is_empty()) {
            self.siblings(s, &kids);
        }
        if n.kind == NodeKind::Group {
            // A group's inner shadows go over its children.
            self.effect(s, n, EffectPart::InnerShadows);
        }
        for _ in 0..pops {
            s.pop();
        }
    }

    /// `part` of `n`'s effects as an image in `n`'s local space (the surface's current one);
    /// true when one was drawn. A failure to render is reported once per effect kind.
    fn effect(&mut self, s: &mut Surface, n: &Node, part: EffectPart) -> bool {
        if !n.effects.iter().any(|e| e.visible() && part.has(e)) {
            return false;
        }
        let result = match &self.effect_error {
            Some(_) => Err(None),
            None => rf_render::render_effect(self.doc, n.id, part, EFFECT_SCALE, rf_render::BackendChoice::Auto).map_err(Some),
        };
        let img = match result {
            Ok(img) => img,
            Err(e) => {
                if let Some(e) = e {
                    self.effect_error = Some(match e {
                        rf_render::RenderError::NoAdapter(_) => "no graphics adapter".into(),
                        e => e.to_string(),
                    });
                }
                for e in n.effects.iter().filter(|e| e.visible() && part.has(e)) {
                    let name = e.kind().name();
                    match self.effects.iter_mut().find(|(k, _)| *k == name) {
                        Some((_, c)) => *c += 1,
                        None => self.effects.push((name, 1)),
                    }
                }
                return false;
            }
        };
        let Some(img) = img else { return false };
        let Some(size) = Size::from_wh(img.rect.width() as f32, img.rect.height() as f32) else { return false };
        s.push_transform(&transform(Affine::translate(img.rect.origin().to_vec2())));
        s.draw_image(Image::from_rgba8(img.rgba, img.width, img.height), size);
        s.pop();
        true
    }

    fn fills(&mut self, s: &mut Surface, n: &Node) {
        let outline = kpath(&rf_model::local_path(n));
        for p in n.fills.iter().filter(|p| p.visible() && p.opacity() > 0.0) {
            if let Some(ip) = p.image() {
                self.image_fill(s, n, p.opacity(), ip, outline.as_ref());
            } else if let (Some((paint, opacity)), Some(o)) = (self.paint(p, n), &outline) {
                fill(s, o, paint, opacity);
            }
        }
    }

    fn strokes(&mut self, s: &mut Surface, n: &Node) {
        let path = rf_model::local_path(n);
        let outline = kpath(&path);
        for st in n.strokes.iter().filter(|st| st.paint.visible() && st.paint.opacity() > 0.0 && st.width > 0.0) {
            let Some((stroke_paint, opacity)) = self.paint(&st.paint, n) else { continue };
            let parts = rf_model::stroke_parts(n, st, 0.05);
            let stroke = stroke_style(&parts.style, stroke_paint.clone(), opacity);
            if let (Some(c), Some(w)) = (kpath(&parts.centreline), stroke) {
                let mut pushed = false;
                match parts.clip {
                    StrokeClip::None => {}
                    StrokeClip::Inside => {
                        if let Some(o) = &outline {
                            s.push_clip_path(o, &FillRule::NonZero);
                            pushed = true;
                        }
                    }
                    StrokeClip::Outside => {
                        let grow = parts.style.width + 1.0;
                        let mut clip = path.bounding_box().inflate(grow, grow).to_path(0.1);
                        clip.extend(path.iter());
                        if let Some(c) = kpath(&clip) {
                            s.push_clip_path(&c, &FillRule::EvenOdd);
                            pushed = true;
                        }
                    }
                }
                s.set_fill(None);
                s.set_stroke(Some(w));
                s.draw_path(&c);
                if pushed {
                    s.pop();
                }
            }
            if let Some(f) = kpath(&parts.filled) {
                fill(s, &f, stroke_paint, opacity);
            }
        }
    }

    /// The paint and its opacity for a solid or gradient paint; `None` for image paints.
    fn paint(&mut self, p: &Paint, n: &Node) -> Option<(paint::Paint, NormalizedF32)> {
        let alpha = p.opacity();
        let unit = unit_box(n);
        let stops = |g: &rf_model::Gradient| -> Vec<Stop> {
            g.stops
                .iter()
                .map(|st| Stop {
                    offset: NormalizedF32::new(st.offset.clamp(0.0, 1.0)).unwrap_or(NormalizedF32::ZERO),
                    color: rgb(st.color).into(),
                    opacity: NormalizedF32::new((st.color.a * alpha).clamp(0.0, 1.0)).unwrap_or(NormalizedF32::ONE),
                })
                .collect()
        };
        Some(match p.base() {
            Paint::Solid(c) => (rgb(*c).into(), unit_f32((c.a * alpha).clamp(0.0, 1.0))),
            Paint::LinearGradient(g) => (
                LinearGradient {
                    x1: g.start.x as f32,
                    y1: g.start.y as f32,
                    x2: g.end.x as f32,
                    y2: g.end.y as f32,
                    transform: unit,
                    spread_method: SpreadMethod::Pad,
                    stops: stops(g),
                    anti_alias: false,
                }
                .into(),
                NormalizedF32::ONE,
            ),
            Paint::RadialGradient(g) => {
                let r = (g.end - g.start).hypot().max(1e-6) as f32;
                let (cx, cy) = (g.start.x as f32, g.start.y as f32);
                (
                    RadialGradient {
                        fx: cx,
                        fy: cy,
                        fr: 0.0,
                        cx,
                        cy,
                        cr: r,
                        transform: unit,
                        spread_method: SpreadMethod::Pad,
                        stops: stops(g),
                        anti_alias: false,
                    }
                    .into(),
                    NormalizedF32::ONE,
                )
            }
            Paint::AngularGradient(g) => {
                let d = g.end - g.start;
                let a0 = if d.hypot() > 1e-12 { d.y.atan2(d.x).to_degrees() as f32 } else { 0.0 };
                (
                    SweepGradient {
                        cx: g.start.x as f32,
                        cy: g.start.y as f32,
                        start_angle: a0,
                        end_angle: a0 + 360.0,
                        transform: unit,
                        spread_method: SpreadMethod::Pad,
                        stops: stops(g),
                        anti_alias: false,
                    }
                    .into(),
                    NormalizedF32::ONE,
                )
            }
            Paint::Image(_) | Paint::Styled { .. } => return None,
        })
    }

    /// The decoded-as-needed PDF image for `ip` (the original bytes are embedded, or a PNG
    /// of the adjusted pixels when the paint has colour adjustments).
    fn image(&mut self, ip: &rf_model::ImagePaint) -> Option<Image> {
        let id = &ip.image;
        let key = if ip.adjust.is_identity() { id.0.clone() } else { format!("{}{:?}", id.0, ip.adjust.key()) };
        if let Some(i) = self.images.get(&key) {
            return i.clone();
        }
        let adjusted = rf_render::adjusted_png(self.doc, ip);
        let img = self.doc.image(id).and_then(|b| {
            if let Some(png) = adjusted {
                return Image::from_png(Data::from(png), true).ok();
            }
            let data = Data::from(b.bytes.to_vec());
            match b.format {
                rf_model::ImageFormat::Png => Image::from_png(data, true),
                rf_model::ImageFormat::Jpeg => Image::from_jpeg(data, true),
                rf_model::ImageFormat::Webp => Image::from_webp(data, true),
                rf_model::ImageFormat::Gif => Image::from_gif(data, true),
            }
            .ok()
        });
        if img.is_none() {
            self.warn("An image fill could not be embedded (missing or unreadable image)".into());
        }
        self.images.insert(key, img.clone());
        img
    }

    /// An image fill: Tile as a pattern filling the outline; the other modes as the image
    /// itself clipped to the outline.
    fn image_fill(&mut self, s: &mut Surface, n: &Node, alpha: f32, ip: &rf_model::ImagePaint, outline: Option<&Path>) {
        let Some(blob) = self.doc.image(&ip.image) else {
            self.warn("An image fill could not be embedded (missing or unreadable image)".into());
            return;
        };
        let (iw, ih) = (f64::from(blob.width.max(1)), f64::from(blob.height.max(1)));
        let (Some(img), Some(size), Some(outline)) = (self.image(ip), Size::from_wh(iw as f32, ih as f32), outline) else { return };
        let t = transform(ip.image_to_local(n.size, iw, ih));
        let opacity = unit_f32(alpha.clamp(0.0, 1.0));
        if ip.mode == rf_model::ImageScaleMode::Tile {
            let mut sb = s.stream_builder();
            let mut ps = sb.surface();
            ps.draw_image(img, size);
            ps.finish();
            let pattern = Pattern { stream: sb.finish(), transform: t, width: iw as f32, height: ih as f32 };
            fill(s, outline, pattern.into(), opacity);
        } else {
            s.push_clip_path(outline, &FillRule::NonZero);
            s.push_opacity(opacity);
            s.push_transform(&t);
            s.draw_image(img, size);
            s.pop();
            s.pop();
            s.pop();
        }
    }

    fn font(&mut self, run: &rf_render::GlyphRun) -> Option<Font> {
        let key: FontKey = (run.font_id, run.font_index, run.variations.iter().map(|(t, v)| (*t, v.to_bits())).collect());
        self.fonts
            .entry(key)
            .or_insert_with(|| {
                let axes: Vec<(Tag, f32)> = run.variations.iter().map(|(t, v)| (Tag::new(t), *v)).collect();
                Font::new_variable(Data::from(Arc::clone(&run.font)), run.font_index, &axes)
            })
            .clone()
    }

    /// Text as selectable glyph runs, filled with each fill of the node (or the run's own
    /// colour) and stroked with each stroke, centred.
    fn text(&mut self, s: &mut Surface, n: &Node) {
        let NodeProps::Text(props) = &n.props else { return };
        let Some((runs, shift)) = rf_render::node_glyph_runs(self.doc, n.id) else { return };
        if runs.is_empty() {
            if !props.content.trim().is_empty() {
                self.warn("Text could not be laid out (no fonts available) and was left out".into());
            }
            return;
        }
        if n.strokes.iter().any(|st| st.paint.visible() && st.width > 0.0 && st.align != StrokeAlign::Center) {
            self.warn("Strokes on text are drawn centred on the glyph outlines".into());
        }
        let fills: Vec<(paint::Paint, NormalizedF32)> =
            n.fills.iter().filter(|p| p.visible() && p.opacity() > 0.0).filter_map(|p| self.paint(p, n)).collect();
        let strokes: Vec<_> = n
            .strokes
            .iter()
            .filter(|st| st.paint.visible() && st.paint.opacity() > 0.0 && st.width > 0.0)
            .filter_map(|st| {
                let (p, o) = self.paint(&st.paint, n)?;
                let style = st.kurbo_style(st.width);
                stroke_style(&style, p, o)
            })
            .collect();
        for run in &runs {
            let Some(font) = self.font(run) else {
                self.warn("A font could not be embedded; its text was left out".into());
                continue;
            };
            let size = run.font_size;
            let glyphs: Vec<KrillaGlyph> = run
                .glyphs
                .iter()
                .map(|g| KrillaGlyph::new(GlyphId::new(g.id), g.advance / size, g.x / size, -g.y / size, 0.0, g.text.clone(), None))
                .collect();
            let (x, y) = (run.origin.0, run.origin.1 + shift as f32);
            let own = run.fill.map(|[r, g, b, a]| (rgb(Color { r, g, b, a }).into(), unit_f32(a.clamp(0.0, 1.0))));
            let paints: Vec<(paint::Paint, NormalizedF32)> = match own {
                Some(p) => vec![p],
                None => fills.clone(),
            };
            let skew = run.skew.map(|k| {
                let k = f64::from(k);
                transform(Affine::new([1.0, 0.0, -k, 1.0, k * f64::from(y), 0.0]))
            });
            if let Some(t) = &skew {
                s.push_transform(t);
            }
            for (p, o) in paints {
                s.set_stroke(None);
                s.set_fill(Some(Fill { paint: p.clone(), opacity: o, rule: FillRule::NonZero }));
                s.draw_glyphs(Point::from_xy(x, y), &glyphs, font.clone(), &run.text, size, false);
                for d in &run.decorations {
                    if let Some(path) = kpath(&(Affine::translate((0.0, shift)) * d.to_path(0.1))) {
                        s.draw_path(&path);
                    }
                }
            }
            for st in &strokes {
                s.set_fill(None);
                s.set_stroke(Some(st.clone()));
                s.draw_glyphs(Point::from_xy(x, y), &glyphs, font.clone(), &run.text, size, false);
            }
            if skew.is_some() {
                s.pop();
            }
        }
    }
}

fn fill(s: &mut Surface, path: &Path, paint: paint::Paint, opacity: NormalizedF32) {
    s.set_stroke(None);
    s.set_fill(Some(Fill { paint, opacity, rule: FillRule::NonZero }));
    s.draw_path(path);
}

/// krilla's stroke for a kurbo stroke style; `None` for a zero width.
fn stroke_style(style: &kurbo::Stroke, paint: paint::Paint, opacity: NormalizedF32) -> Option<paint::Stroke> {
    (style.width > 0.0).then(|| {
        let dash = (!style.dash_pattern.is_empty() && style.dash_pattern.iter().all(|d| *d > 0.0))
            .then(|| paint::StrokeDash { array: style.dash_pattern.iter().map(|d| *d as f32).collect(), offset: style.dash_offset as f32 });
        paint::Stroke {
            paint,
            width: style.width as f32,
            miter_limit: style.miter_limit as f32,
            line_cap: match style.start_cap {
                kurbo::Cap::Butt => paint::LineCap::Butt,
                kurbo::Cap::Round => paint::LineCap::Round,
                kurbo::Cap::Square => paint::LineCap::Square,
            },
            line_join: match style.join {
                kurbo::Join::Bevel => paint::LineJoin::Bevel,
                kurbo::Join::Miter => paint::LineJoin::Miter,
                kurbo::Join::Round => paint::LineJoin::Round,
            },
            opacity,
            dash,
        }
    })
}

fn kpath(p: &BezPath) -> Option<Path> {
    let mut b = PathBuilder::new();
    let f = |v: f64| v as f32;
    for el in p.elements() {
        match *el {
            PathEl::MoveTo(a) => b.move_to(f(a.x), f(a.y)),
            PathEl::LineTo(a) => b.line_to(f(a.x), f(a.y)),
            PathEl::QuadTo(a, c) => b.quad_to(f(a.x), f(a.y), f(c.x), f(c.y)),
            PathEl::CurveTo(a, c, e) => b.cubic_to(f(a.x), f(a.y), f(c.x), f(c.y), f(e.x), f(e.y)),
            PathEl::ClosePath => b.close(),
        }
    }
    b.finish()
}

fn transform(a: Affine) -> Transform {
    let c = a.as_coeffs();
    Transform::from_row(c[0] as f32, c[1] as f32, c[2] as f32, c[3] as f32, c[4] as f32, c[5] as f32)
}

/// Maps the node's unit box ((0,0)..(1,1)) to its local box; a zero side counts as 1 (a line
/// has no height), as on the canvas.
fn unit_box(n: &Node) -> Transform {
    let side = |v: f64| if v.is_finite() && v.abs() > 1e-9 { v } else { 1.0 };
    transform(Affine::scale_non_uniform(side(n.size.width), side(n.size.height)))
}

fn rgb(c: Color) -> krilla::color::rgb::Color {
    let b = |v: f32| (v.clamp(0.0, 1.0) * 255.0).round() as u8;
    krilla::color::rgb::Color::new(b(c.r), b(c.g), b(c.b))
}

fn unit_f32(v: f32) -> NormalizedF32 {
    NormalizedF32::new(v).unwrap_or(NormalizedF32::ONE)
}

fn blend(b: BlendMode) -> krilla::blend::BlendMode {
    use krilla::blend::BlendMode as K;
    match b {
        BlendMode::Normal => K::Normal,
        BlendMode::Multiply => K::Multiply,
        BlendMode::Screen => K::Screen,
        BlendMode::Overlay => K::Overlay,
        BlendMode::Darken => K::Darken,
        BlendMode::Lighten => K::Lighten,
        BlendMode::ColorDodge => K::ColorDodge,
        BlendMode::ColorBurn => K::ColorBurn,
        BlendMode::HardLight => K::HardLight,
        BlendMode::SoftLight => K::SoftLight,
        BlendMode::Difference => K::Difference,
        BlendMode::Exclusion => K::Exclusion,
        BlendMode::Hue => K::Hue,
        BlendMode::Saturation => K::Saturation,
        BlendMode::Color => K::Color,
        BlendMode::Luminosity => K::Luminosity,
    }
}

#[cfg(test)]
#[path = "pdf_tests.rs"]
mod tests;
