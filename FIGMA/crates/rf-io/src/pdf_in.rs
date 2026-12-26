//! PDF import, and Adobe Illustrator files saved PDF-compatible: each page becomes a white
//! frame of editable layers, pages side by side. `hayro` (pure Rust) parses the file and
//! interprets the content; fills, strokes, axial and radial gradients, images and
//! transparency are kept, and text becomes outlines. Clipping paths, soft masks, tiling and
//! mesh patterns are left out and counted.

use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Arc;

use hayro_interpret::font::{Glyph, GlyphRun};
use hayro_interpret::hayro_syntax::Pdf;
use hayro_interpret::pattern::Pattern;
use hayro_interpret::shading::ShadingType;
use hayro_interpret::{
    BlendMode as PdfBlend, ClipPath, Context, Device, DrawMode, DrawProps, FillRule, Image, ImageData, ImageDrawProps,
    InterpreterCache, InterpreterSettings, InterpreterWarning, SoftMask, StrokeProps,
};
use kurbo::{Affine, BezPath, Cap, Join, Point, Rect, Shape, Size};
use rf_model::{
    BlendMode, Color, Gradient, GradientStop, ImageScaleMode, NewNode, NodeId, NodeKind, Paint, PaintKind, Stroke, StrokeCap,
    StrokeJoin,
};

use crate::foreign::Build;
use crate::{bad, IoError};

/// Most pages imported.
const MAX_PAGES: usize = 50;
/// Most path elements read from one file.
const MAX_ELEMENTS: usize = 2_000_000;

fn color(c: [f32; 4]) -> Color {
    let f = |v: f32| if v.is_finite() { v.clamp(0.0, 1.0) } else { 0.0 };
    Color { r: f(c[0]), g: f(c[1]), b: f(c[2]), a: f(c[3]) }
}

fn blend(b: PdfBlend) -> BlendMode {
    use PdfBlend as P;
    match b {
        P::Normal => BlendMode::Normal,
        P::Multiply => BlendMode::Multiply,
        P::Screen => BlendMode::Screen,
        P::Overlay => BlendMode::Overlay,
        P::Darken => BlendMode::Darken,
        P::Lighten => BlendMode::Lighten,
        P::ColorDodge => BlendMode::ColorDodge,
        P::ColorBurn => BlendMode::ColorBurn,
        P::HardLight => BlendMode::HardLight,
        P::SoftLight => BlendMode::SoftLight,
        P::Difference => BlendMode::Difference,
        P::Exclusion => BlendMode::Exclusion,
        P::Hue => BlendMode::Hue,
        P::Saturation => BlendMode::Saturation,
        P::Color => BlendMode::Color,
        P::Luminosity => BlendMode::Luminosity,
    }
}

/// Glyph outlines waiting to become one layer.
struct Text {
    path: BezPath,
    paint: Paint,
    blend: PdfBlend,
}

struct PageDevice<'x, 'b> {
    b: &'x mut Build<'b>,
    /// The page frame, then one group per open transparency group.
    parents: Vec<NodeId>,
    bounds: Rect,
    text: Option<Text>,
    elements: usize,
    error: Option<IoError>,
}

impl PageDevice<'_, '_> {
    fn parent(&self) -> NodeId {
        *self.parents.last().expect("the page frame")
    }

    /// Keeps the first error; returns false once there is one.
    fn check<T>(&mut self, r: Result<T, IoError>) -> Option<T> {
        r.map_err(|e| {
            self.error.get_or_insert(e);
        })
        .ok()
    }

    fn room(&mut self, path: &BezPath) -> bool {
        self.elements += path.elements().len();
        if self.elements > MAX_ELEMENTS {
            self.error.get_or_insert_with(|| bad("the PDF draws too much to import"));
        }
        self.error.is_none()
    }

    fn set_blend(&mut self, id: NodeId, mode: PdfBlend) {
        if let Some(n) = self.b.doc.get_mut(id) {
            n.blend_mode = blend(mode);
        }
    }

    /// The paint for `props` on a path covering `bb` (device space).
    fn paint(&mut self, props: &DrawProps, bb: Rect) -> Option<Paint> {
        if props.soft_mask.is_some() {
            self.b.skip("soft mask");
        }
        match &props.paint {
            hayro_interpret::Paint::Color(c) => Some(Paint::Solid(color(c.to_rgba().components()))),
            hayro_interpret::Paint::Pattern(p) => match &**p {
                Pattern::Shading(s) => {
                    let gradient = (|| {
                        let ShadingType::RadialAxial { coords, domain, function, axial, .. } = &*s.shading.shading_type else {
                            return None;
                        };
                        let components = s.shading.color_space.num_components() as usize;
                        let mut stops = Vec::new();
                        for i in 0..=8 {
                            let t = i as f32 / 8.0;
                            let mut out = vec![0.0; components];
                            function.eval(&[domain[0] + (domain[1] - domain[0]) * t], &mut out)?;
                            stops.push(GradientStop::new(t, color(s.shading.color_space.to_rgba(&out, s.opacity).components())));
                        }
                        let side = |v: f64| if v.abs() > 1e-9 { v } else { 1.0 };
                        let unit = |x: f32, y: f32| {
                            let p = s.matrix * Point::new(f64::from(x), f64::from(y));
                            Point::new((p.x - bb.x0) / side(bb.width()), (p.y - bb.y0) / side(bb.height()))
                        };
                        let c = coords;
                        let (kind, start, end) = if *axial {
                            (PaintKind::Linear, unit(c[0], c[1]), unit(c[2], c[3]))
                        } else {
                            (PaintKind::Radial, unit(c[3], c[4]), unit(c[3] + c[5], c[4]))
                        };
                        let p = Paint::from_gradient(kind, Gradient { stops, start, end });
                        Some(if p.is_valid() { p } else { Paint::Solid(p.first_color()) })
                    })();
                    if gradient.is_none() {
                        self.b.skip("mesh or function shading");
                    }
                    gradient
                }
                Pattern::Tiling(_) => {
                    self.b.skip("tiling pattern");
                    None
                }
            },
        }
    }

    fn stroke(&mut self, s: &StrokeProps, paint: Paint, scale: f64) -> Stroke {
        let width = (f64::from(s.line_width) * scale).clamp(0.0, rf_model::MAX_STROKE_LENGTH);
        // A width of 0 is the thinnest line the device draws.
        let mut st = Stroke::new(paint, if width > 0.0 { width } else { 0.25 });
        st.cap = match s.line_cap {
            Cap::Butt => StrokeCap::Butt,
            Cap::Round => StrokeCap::Round,
            Cap::Square => StrokeCap::Square,
        };
        st.join = match s.line_join {
            Join::Miter => StrokeJoin::Miter,
            Join::Round => StrokeJoin::Round,
            Join::Bevel => StrokeJoin::Bevel,
        };
        st.miter_limit = f64::from(s.miter_limit).clamp(rf_model::MIN_MITER_LIMIT, rf_model::MAX_MITER_LIMIT);
        let dashes: Vec<f64> = s.dash_array.iter().map(|d| f64::from(*d) * scale).collect();
        if rf_model::valid_dashes(&dashes) {
            st.dashes = dashes;
            st.dash_offset = (f64::from(s.dash_offset) * scale).clamp(-rf_model::MAX_STROKE_LENGTH, rf_model::MAX_STROKE_LENGTH);
        }
        st
    }

    fn flush(&mut self) {
        let Some(t) = self.text.take() else { return };
        let parent = self.parent();
        let r = self.b.vector(parent, "Text", t.path, vec![t.paint], Vec::new());
        if let Some(Some(id)) = self.check(r) {
            self.set_blend(id, t.blend);
        }
    }
}

impl<'a> Device<'a> for PageDevice<'_, '_> {
    fn draw_path(&mut self, path: &BezPath, props: DrawProps<'a>, mode: &DrawMode) {
        self.flush();
        if !self.room(path) {
            return;
        }
        let mut path = path.clone();
        path.apply_affine(props.transform);
        let (fill, stroke) = match mode {
            DrawMode::Fill(rule) => (Some(*rule), None),
            DrawMode::Stroke(s) => (None, Some(s)),
            DrawMode::FillAndStroke(rule, s) => (Some(*rule), Some(s)),
            DrawMode::Invisible => return,
        };
        let Some(paint) = self.paint(&props, path.bounding_box()) else { return };
        if fill == Some(FillRule::EvenOdd) && path.elements().iter().filter(|e| matches!(e, kurbo::PathEl::MoveTo(_))).count() > 1 {
            self.b.skip("even-odd fill rule (filled as non-zero)");
        }
        let fills = fill.map(|_| paint.clone()).into_iter().collect();
        let scale = props.transform.determinant().abs().sqrt();
        // Fill and stroke share one set of props here; hayro calls twice when paints differ.
        let strokes = stroke.map(|s| self.stroke(s, paint, scale)).into_iter().collect();
        let parent = self.parent();
        let r = self.b.vector(parent, "Path", path, fills, strokes);
        if let Some(Some(id)) = self.check(r) {
            self.set_blend(id, props.blend_mode);
        }
    }

    fn push_clip_path(&mut self, clip: &ClipPath) {
        // Clipping to the whole page changes nothing.
        let bb = clip.path.bounding_box();
        if !bb.inflate(0.5, 0.5).contains_rect(self.bounds) {
            self.b.skip("clipping path");
        }
    }

    fn pop_clip(&mut self) {}

    fn push_transparency_group(&mut self, opacity: f32, mask: Option<SoftMask<'a>>, mode: PdfBlend, _: bool, _: bool) {
        self.flush();
        if mask.is_some() {
            self.b.skip("soft mask");
        }
        let parent = self.parent();
        // A plain group adds nothing: its layers stay where they are.
        if opacity >= 1.0 && mode == PdfBlend::Normal {
            self.parents.push(parent);
            return;
        }
        let r = self.b.add(parent, NewNode::new(NodeKind::Group, "Group", Size::ZERO));
        let id = self.check(r);
        if let Some(n) = id.and_then(|id| self.b.doc.get_mut(id)) {
            n.opacity = opacity.clamp(0.0, 1.0);
            n.blend_mode = blend(mode);
        }
        self.parents.push(id.unwrap_or(parent));
    }

    fn pop_transparency_group(&mut self) {
        self.flush();
        if self.parents.len() > 1 {
            self.parents.pop();
        }
    }

    fn draw_glyph_run(&mut self, run: &GlyphRun<'_, 'a>, props: DrawProps<'a>, mode: &DrawMode) {
        if matches!(mode, DrawMode::Invisible) {
            // Usually the recognised text laid over a scan.
            return;
        }
        for glyph in run.glyphs() {
            match &**glyph {
                Glyph::Outline(g) => {
                    let mut outline = g.outline();
                    outline.apply_affine(props.transform * glyph.transform());
                    if outline.elements().is_empty() || !self.room(&outline) {
                        continue;
                    }
                    let Some(paint) = self.paint(&props, outline.bounding_box()) else { continue };
                    match &mut self.text {
                        Some(t) if t.paint == paint && t.blend == props.blend_mode => t.path.extend(outline),
                        _ => {
                            self.flush();
                            self.text = Some(Text { path: outline, paint, blend: props.blend_mode });
                        }
                    }
                }
                Glyph::Type3(g) => g.interpret(self, props.transform, glyph.transform(), &props.paint),
            }
        }
    }

    fn draw_image(&mut self, image: Image<'a, '_>, props: ImageDrawProps<'a>) {
        self.flush();
        let Image::Raster(raster) = image else {
            self.b.skip("image mask");
            return;
        };
        if props.soft_mask.is_some() {
            self.b.skip("soft mask");
        }
        let mut pixels = None;
        raster.with_rgba(
            |data, alpha| {
                let (rgb, width, height, scale) = match data {
                    ImageData::Rgb(d) => (d.data, d.width, d.height, d.scale_factors),
                    ImageData::Luma(d) => (d.data.iter().flat_map(|g| [*g; 3]).collect(), d.width, d.height, d.scale_factors),
                };
                if width.max(height) > rf_model::MAX_IMAGE_SIDE || u64::from(width) * u64::from(height) > 40_000_000 {
                    return;
                }
                let alpha = alpha.filter(|a| a.width == width && a.height == height);
                let mut rgba = Vec::with_capacity(rgb.len() / 3 * 4);
                for (i, p) in rgb.as_chunks::<3>().0.iter().enumerate() {
                    rgba.extend_from_slice(p);
                    rgba.push(alpha.as_ref().and_then(|a| a.data.get(i).copied()).unwrap_or(255));
                }
                pixels = crate::encode_png(width, height, &rgba).ok().map(|png| (png, width, height, scale));
            },
            None,
        );
        let Some((png, width, height, (sx, sy))) = pixels else {
            self.b.skip("unreadable or oversized image");
            return;
        };
        let Some(fill) = self.b.image_paint(&png, ImageScaleMode::Fill) else { return };
        let mut n = NewNode::new(NodeKind::RoundedRectangle, "Image", Size::new(f64::from(width), f64::from(height)));
        n.transform = props.transform * Affine::scale_non_uniform(f64::from(sx), f64::from(sy));
        n.fills = vec![fill];
        let parent = self.parent();
        let r = self.b.add(parent, n);
        if let Some(id) = self.check(r) {
            self.set_blend(id, props.blend_mode);
        }
    }
}

pub(crate) fn import(b: &mut Build, bytes: &[u8]) -> Result<(), IoError> {
    if bytes.starts_with(b"%!") {
        return Err(bad("this is PostScript (EPS, or an old Illustrator file): save it as PDF, or with \"Create PDF Compatible File\""));
    }
    let pdf = Pdf::new(bytes.to_vec()).map_err(|_| bad("not a readable PDF (damaged, or protected by a password)"))?;
    let warnings = Arc::new(AtomicUsize::new(0));
    let sink = warnings.clone();
    let settings = InterpreterSettings {
        warning_sink: Arc::new(move |_: InterpreterWarning| {
            sink.fetch_add(1, Ordering::Relaxed);
        }),
        ..InterpreterSettings::default()
    };
    let cache = InterpreterCache::new();
    let mut pages = Vec::new();
    for (i, page) in pdf.pages().iter().enumerate() {
        if i >= MAX_PAGES {
            b.skip("page beyond the first 50");
            continue;
        }
        let (w, h) = page.render_dimensions();
        let bounds = Rect::new(0.0, 0.0, f64::from(w), f64::from(h));
        let mut frame = NewNode::new(NodeKind::Frame, format!("Page {}", i + 1), bounds.size());
        frame.fills = vec![Paint::Solid(Color { r: 1.0, g: 1.0, b: 1.0, a: 1.0 })];
        let frame = b.add(b.page(), frame)?;
        pages.push(vec![frame]);
        let initial = Affine::new(page.initial_transform(true).as_coeffs());
        let mut context = Context::new(initial, bounds, &cache, page.xref(), settings.clone());
        let mut device = PageDevice { b, parents: vec![frame], bounds, text: None, elements: 0, error: None };
        hayro_interpret::interpret_page(page, &mut context, &mut device);
        device.flush();
        if let Some(e) = device.error {
            return Err(e);
        }
    }
    for _ in 0..warnings.load(Ordering::Relaxed) {
        b.skip("unreadable font, image or annotation");
    }
    b.side_by_side(&pages);
    Ok(())
}
