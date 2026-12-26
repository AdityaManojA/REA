//! SVG import: `usvg` parses and simplifies the SVG (shapes become paths, styles and `<use>`
//! are resolved); its tree becomes editable rf nodes. Only embedded `data:` images are read:
//! no file, network or font access. Text becomes editable text layers (see `svg_text`); a
//! clip path or mask becomes an rf mask (its shapes' outline: alpha and luminance are not
//! kept); `feDropShadow` and a lone `feGaussianBlur` become effects; a pattern holding one
//! image becomes an image fill. Anything else rf cannot express is skipped and counted.

use std::collections::BTreeMap;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Arc;

use kurbo::{Affine, BezPath, Point, Shape, Size, Vec2};
use rf_model::{
    BlendMode, Color, Document, Effect, Gradient, GradientStop, ImageId, ImagePaint, ImageScaleMode, NewNode, NodeId, NodeKind,
    NodeProps, Paint, PaintKind, Stroke, StrokeCap, StrokeJoin, TextAlign, TextProps, MAX_GRADIENT_STOPS, MAX_STROKE_LENGTH,
};
use usvg::filter::{Input, Kind};
use usvg::tiny_skia_path::PathSegment;

use crate::svg_text::{self, SvgText};

use crate::{bad, IoError};

/// Largest SVG text accepted, in bytes.
pub const MAX_SVG_BYTES: usize = 16 * 1024 * 1024;
/// At most this many nodes are created by one import.
pub const MAX_SVG_NODES: usize = 50_000;

/// An imported SVG: `doc`'s root holds one group named after the file, in SVG user units
/// (1 unit = 1 world unit), with any embedded images in `doc.images()`.
#[derive(Debug)]
pub struct SvgImport {
    pub doc: Document,
    pub group: NodeId,
    /// Skipped features and how often they occurred, by name.
    pub unsupported: BTreeMap<&'static str, usize>,
}

impl SvgImport {
    /// "imported with 3 unsupported features: clip path (2), text (1)", or `None`.
    pub fn summary(&self) -> Option<String> {
        unsupported_summary(&self.unsupported)
    }
}

/// The summary line for skipped features (see `SvgImport::summary`).
pub fn unsupported_summary<K: std::fmt::Display>(unsupported: &BTreeMap<K, usize>) -> Option<String> {
    let n: usize = unsupported.values().sum();
    (n > 0).then(|| {
        let list: Vec<String> = unsupported.iter().map(|(k, v)| format!("{k} ({v})")).collect();
        format!("imported with {n} unsupported feature{}: {}", if n == 1 { "" } else { "s" }, list.join(", "))
    })
}

/// True when `text` looks like SVG markup (for paste and drop).
pub fn looks_like_svg(text: &str) -> bool {
    let t = text.trim_start_matches('\u{feff}').trim_start();
    (t.starts_with("<svg") || t.starts_with("<?xml") || t.starts_with("<!DOCTYPE svg") || t.starts_with("<!--"))
        && t.get(..4096.min(t.len())).unwrap_or(t).contains("<svg")
}

/// Parses SVG `text` (at most `MAX_SVG_BYTES`) into editable nodes grouped under one group
/// named `name`. Fails on malformed SVG, an empty drawing or more than `MAX_SVG_NODES` nodes.
pub fn import_svg(text: &str, name: &str) -> Result<SvgImport, IoError> {
    let mut doc = Document::new(0);
    let (group, unsupported) = import_svg_into(&mut doc, text, name)?;
    Ok(SvgImport { doc, group, unsupported })
}

/// `import_svg` into `doc`: the group is appended to `doc`'s first page and returned with the
/// skipped features. On error `doc` keeps no new node (images already added stay unused).
pub fn import_svg_into(doc: &mut Document, text: &str, name: &str) -> Result<(NodeId, BTreeMap<&'static str, usize>), IoError> {
    if text.len() > MAX_SVG_BYTES {
        return Err(bad(format!("SVG larger than {} MB", MAX_SVG_BYTES / (1024 * 1024))));
    }
    // Parsing recurses per nesting level: run on a thread with a generous stack, and turn a
    // panic in the parser into an error.
    std::thread::scope(|s| {
        std::thread::Builder::new()
            .name("rf-svg-import".into())
            .stack_size(64 * 1024 * 1024)
            .spawn_scoped(s, || parse_and_convert(doc, text, name))
            .map_err(|e| bad(format!("could not start the SVG parser: {e}")))?
            .join()
            .unwrap_or_else(|_| Err(bad("the SVG could not be parsed")))
    })
}

fn parse_and_convert(doc: &mut Document, text: &str, name: &str) -> Result<(NodeId, BTreeMap<&'static str, usize>), IoError> {
    let external = AtomicUsize::new(0);
    let nested = AtomicUsize::new(0);
    let resolver = usvg::ImageHrefResolver {
        resolve_data: Box::new(|_mime, data: Arc<Vec<u8>>, _| {
            if data.len() > rf_model::MAX_IMAGE_BYTES {
                return None;
            }
            match rf_model::ImageFormat::sniff(&data) {
                Some(rf_model::ImageFormat::Png) => Some(usvg::ImageKind::PNG(data)),
                Some(rf_model::ImageFormat::Jpeg) => Some(usvg::ImageKind::JPEG(data)),
                Some(rf_model::ImageFormat::Gif) => Some(usvg::ImageKind::GIF(data)),
                Some(rf_model::ImageFormat::Webp) => Some(usvg::ImageKind::WEBP(data)),
                None => {
                    nested.fetch_add(1, Ordering::Relaxed);
                    None
                }
            }
        }),
        // Never open files or URLs.
        resolve_string: Box::new(|_, _| {
            external.fetch_add(1, Ordering::Relaxed);
            None
        }),
    };
    // No resources folder: relative references resolve to nothing.
    let opt = usvg::Options { resources_dir: None, image_href_resolver: resolver, ..usvg::Options::default() };
    let prepared = svg_text::prepare(text);
    let tree = usvg::Tree::from_str(&prepared.svg, &opt).map_err(|e| bad(format!("not a valid SVG: {e}")))?;
    drop(opt);
    let mut c = Converter { doc, unsupported: BTreeMap::new(), count: 0, texts: prepared.texts };
    for (what, n) in [("text in a clip path, mask or pattern", prepared.unplaced), ("text on a path (placed as plain text)", prepared.on_path)] {
        if n > 0 {
            *c.unsupported.entry(what).or_default() += n;
        }
    }
    let root = c.doc.first_page();
    let group = c.add(root, NewNode::new(NodeKind::Group, name, Size::ZERO))?;
    if let Err(e) = c.group(tree.root(), group) {
        let _ = c.doc.remove(group);
        return Err(e);
    }
    for (what, n) in [("external image", external.load(Ordering::Relaxed)), ("non-raster image", nested.load(Ordering::Relaxed))] {
        if n > 0 {
            *c.unsupported.entry(what).or_default() += n;
        }
    }
    if c.doc.children(group).is_empty() {
        let _ = c.doc.remove(group);
        return Err(bad("the SVG has nothing rf can import"));
    }
    Ok((group, c.unsupported))
}

struct Converter<'a> {
    doc: &'a mut Document,
    unsupported: BTreeMap<&'static str, usize>,
    count: usize,
    /// The SVG's texts, by placeholder index.
    texts: Vec<SvgText>,
}

/// Every path under `g` (through its groups' transforms, then `t`) joined into one outline.
fn outline(g: &usvg::Group, t: Affine, out: &mut BezPath) {
    for c in g.children() {
        match c {
            usvg::Node::Group(sub) => outline(sub, t * affine(sub.transform()), out),
            usvg::Node::Path(p) => {
                let mut b = bez(p.data());
                b.apply_affine(t);
                out.extend(b);
            }
            usvg::Node::Image(_) | usvg::Node::Text(_) => {}
        }
    }
}

/// The only image under `g`, through groups that hold nothing else.
fn single_image(g: &usvg::Group) -> Option<&usvg::Image> {
    match g.children() {
        [usvg::Node::Image(i)] => Some(i),
        [usvg::Node::Group(sub)] => single_image(sub),
        _ => None,
    }
}

fn affine(t: usvg::Transform) -> Affine {
    Affine::new([t.sx, t.ky, t.kx, t.sy, t.tx, t.ty].map(f64::from))
}

fn finite(a: Affine) -> bool {
    a.as_coeffs().iter().all(|v| v.is_finite())
}

fn color(c: usvg::Color, alpha: f32) -> Color {
    let f = |v: u8| f32::from(v) / 255.0;
    Color { r: f(c.red), g: f(c.green), b: f(c.blue), a: alpha.clamp(0.0, 1.0) }
}

fn blend(b: usvg::BlendMode) -> BlendMode {
    use usvg::BlendMode as U;
    match b {
        U::Normal => BlendMode::Normal,
        U::Multiply => BlendMode::Multiply,
        U::Screen => BlendMode::Screen,
        U::Overlay => BlendMode::Overlay,
        U::Darken => BlendMode::Darken,
        U::Lighten => BlendMode::Lighten,
        U::ColorDodge => BlendMode::ColorDodge,
        U::ColorBurn => BlendMode::ColorBurn,
        U::HardLight => BlendMode::HardLight,
        U::SoftLight => BlendMode::SoftLight,
        U::Difference => BlendMode::Difference,
        U::Exclusion => BlendMode::Exclusion,
        U::Hue => BlendMode::Hue,
        U::Saturation => BlendMode::Saturation,
        U::Color => BlendMode::Color,
        U::Luminosity => BlendMode::Luminosity,
        U::PlusLighter => BlendMode::Lighten,
    }
}

fn bez(path: &usvg::tiny_skia_path::Path) -> BezPath {
    let p = |p: usvg::tiny_skia_path::Point| Point::new(f64::from(p.x), f64::from(p.y));
    let mut out = BezPath::new();
    for seg in path.segments() {
        match seg {
            PathSegment::MoveTo(a) => out.move_to(p(a)),
            PathSegment::LineTo(a) => out.line_to(p(a)),
            PathSegment::QuadTo(a, b) => out.quad_to(p(a), p(b)),
            PathSegment::CubicTo(a, b, c) => out.curve_to(p(a), p(b), p(c)),
            PathSegment::Close => out.close_path(),
        }
    }
    out
}

impl Converter<'_> {
    fn skip(&mut self, what: &'static str) {
        *self.unsupported.entry(what).or_default() += 1;
    }

    fn add(&mut self, parent: NodeId, n: NewNode) -> Result<NodeId, IoError> {
        self.count += 1;
        if self.count > MAX_SVG_NODES {
            return Err(bad(format!("the SVG has more than {MAX_SVG_NODES} elements")));
        }
        let i = self.doc.children(parent).len();
        self.doc.insert(parent, i, n).map_err(|e| bad(e.to_string()))
    }

    /// The children of `g` under `parent` (`g`'s own transform and style are the caller's).
    fn group(&mut self, g: &usvg::Group, parent: NodeId) -> Result<(), IoError> {
        for child in g.children() {
            match child {
                usvg::Node::Group(g) => self.subgroup(g, parent)?,
                usvg::Node::Path(p) => self.path(p, parent)?,
                usvg::Node::Image(i) => self.image(i, parent)?,
                usvg::Node::Text(_) => {} // never produced: texts arrive as placeholders
            }
        }
        Ok(())
    }

    fn subgroup(&mut self, g: &usvg::Group, parent: NodeId) -> Result<(), IoError> {
        let t = affine(g.transform());
        let opacity = g.opacity().get();
        let mode = blend(g.blend_mode());
        let plain = g.clip_path().is_none() && g.mask().is_none() && g.filters().is_empty();
        // usvg wraps many elements in style-less groups: keep only groups that mean something.
        if plain && g.id().is_empty() && t == Affine::IDENTITY && opacity >= 1.0 && mode == BlendMode::Normal {
            return self.group(g, parent);
        }
        if !finite(t) {
            return Ok(());
        }
        let name = if g.id().is_empty() { "Group" } else { g.id() };
        let mut n = NewNode::new(NodeKind::Group, name, Size::ZERO);
        n.transform = t;
        let id = self.add(parent, n)?;
        let effects = self.effects(g);
        if let Some(node) = self.doc.get_mut(id) {
            node.opacity = opacity.clamp(0.0, 1.0);
            node.blend_mode = mode;
            node.effects = effects;
        }
        // A clip path, then a mask, as rf masks: each clips the layers after it in its group
        // (a group of its own for the mask when there are both).
        let mut target = id;
        if let Some(clip) = g.clip_path() {
            if clip.clip_path().is_some() {
                self.skip("clip path on a clip path");
            }
            let mut path = BezPath::new();
            outline(clip.root(), affine(clip.transform()), &mut path);
            self.mask_shape(target, "Clip path", path)?;
        }
        if let Some(mask) = g.mask() {
            self.skip("mask (used as its shapes' outline)");
            if target == id && g.clip_path().is_some() {
                target = self.add(id, NewNode::new(NodeKind::Group, "Mask group", Size::ZERO))?;
            }
            let mut path = BezPath::new();
            outline(mask.root(), Affine::IDENTITY, &mut path);
            self.mask_shape(target, "Mask", path)?;
        }
        self.group(g, target)?;
        if self.doc.children(target).iter().all(|c| self.doc.get(*c).is_some_and(|n| n.is_mask)) {
            let _ = self.doc.remove(id);
        }
        Ok(())
    }

    /// A mask layer under `parent` with outline `path` (nothing when it is empty: the
    /// content is then not clipped).
    fn mask_shape(&mut self, parent: NodeId, name: &str, mut path: BezPath) -> Result<(), IoError> {
        let bb = path.bounding_box();
        if path.elements().is_empty() || ![bb.x0, bb.y0, bb.x1, bb.y1].iter().all(|v| v.is_finite()) {
            return Ok(());
        }
        path.apply_affine(Affine::translate(-bb.origin().to_vec2()));
        let mut n = NewNode::new(NodeKind::Vector, name, bb.size());
        n.transform = Affine::translate(bb.origin().to_vec2());
        n.props = NodeProps::Vector { path };
        n.fills = vec![Paint::Solid(Color { r: 0.0, g: 0.0, b: 0.0, a: 1.0 })];
        let id = self.add(parent, n)?;
        if let Some(n) = self.doc.get_mut(id) {
            n.is_mask = true;
        }
        Ok(())
    }

    /// rf effects for `g`'s filters: `feDropShadow`s and a lone `feGaussianBlur` of the
    /// layer itself; any other filter is skipped.
    fn effects(&mut self, g: &usvg::Group) -> Vec<Effect> {
        let mut out = Vec::new();
        for f in g.filters() {
            let blur = |x: f32, y: f32| (2.0 * f64::from(x.max(y))).clamp(0.0, rf_model::MAX_EFFECT_BLUR);
            let mapped: Option<Vec<Effect>> = match f.primitives() {
                [p] if matches!(p.kind(), Kind::GaussianBlur(b) if *b.input() == Input::SourceGraphic) => match p.kind() {
                    Kind::GaussianBlur(b) => Some(vec![Effect::LayerBlur { radius: blur(b.std_dev_x().get(), b.std_dev_y().get()), visible: true }]),
                    _ => None,
                },
                prims => prims
                    .iter()
                    .map(|p| match p.kind() {
                        Kind::DropShadow(d) => {
                            let lim = rf_model::MAX_EFFECT_OFFSET;
                            Some(Effect::DropShadow {
                                color: color(d.color(), d.opacity().get()),
                                offset: Vec2::new(f64::from(d.dx()).clamp(-lim, lim), f64::from(d.dy()).clamp(-lim, lim)),
                                blur: blur(d.std_dev_x().get(), d.std_dev_y().get()),
                                spread: 0.0,
                                visible: true,
                                // The shadow shows through the layer's transparent parts.
                                show_behind: true,
                            })
                        }
                        _ => None,
                    })
                    .collect(),
            };
            match mapped {
                Some(e) if !e.is_empty() => out.extend(e),
                _ => self.skip("filter"),
            }
        }
        if out.len() > rf_model::MAX_EFFECTS {
            self.skip("effects beyond 8");
            out.truncate(rf_model::MAX_EFFECTS);
        }
        out
    }

    /// The text layer for placeholder `i`, its first baseline starting at `at` (in the
    /// parent's space), painted with the placeholder's fill.
    fn text(&mut self, i: usize, at: Point, fill: Option<Paint>, parent: NodeId) -> Result<(), IoError> {
        let Some(t) = self.texts.get(i).cloned() else { return Ok(()) };
        let b = &t.base;
        let mut p = TextProps::new(t.content, b.font_size.unwrap_or(16.0));
        p.family = b.family.clone().unwrap_or_default();
        p.weight = b.weight.unwrap_or(rf_model::DEFAULT_FONT_WEIGHT);
        p.italic = b.italic.unwrap_or(false);
        p.underline = b.underline.unwrap_or(false);
        p.strikethrough = b.strikethrough.unwrap_or(false);
        p.letter_spacing = b.letter_spacing.unwrap_or(0.0);
        p.align = t.align;
        p.runs = t.runs;
        p.normalize_runs();
        if !p.is_valid() {
            p.runs.clear();
            if !p.is_valid() {
                self.skip("text");
                return Ok(());
            }
        }
        let size = rf_render::fit_text_box(&p, Size::ZERO);
        let shift = match p.align {
            TextAlign::Center => size.width / 2.0,
            TextAlign::Right => size.width,
            _ => 0.0,
        };
        // SVG places the first baseline at `at`; rf places the box's top-left corner.
        let origin = at - Vec2::new(shift, 0.9 * p.font_size);
        let name: String = p.content.lines().next().unwrap_or("Text").chars().take(40).collect();
        let mut n = NewNode::new(NodeKind::Text, name, size);
        n.transform = Affine::translate(origin.to_vec2());
        n.props = NodeProps::Text(p);
        n.fills = fill.into_iter().collect();
        self.add(parent, n)?;
        Ok(())
    }

    fn path(&mut self, p: &usvg::Path, parent: NodeId) -> Result<(), IoError> {
        if !p.is_visible() {
            return Ok(());
        }
        let mut path = bez(p.data());
        let bb = path.bounding_box();
        if ![bb.x0, bb.y0, bb.x1, bb.y1].iter().all(|v| v.is_finite()) || path.elements().is_empty() {
            return Ok(());
        }
        path.apply_affine(Affine::translate(-bb.origin().to_vec2()));
        let size = bb.size();
        let mut fills = Vec::new();
        if let Some(f) = p.fill() {
            if f.rule() == usvg::FillRule::EvenOdd {
                self.skip("even-odd fill rule (filled as non-zero)");
            }
            fills.extend(self.paint(f.paint(), f.opacity().get(), bb.origin().to_vec2(), size));
        }
        let mut strokes = Vec::new();
        if let Some(s) = p.stroke() {
            if let Some(paint) = self.paint(s.paint(), s.opacity().get(), bb.origin().to_vec2(), size) {
                let width = f64::from(s.width().get());
                if width.is_finite() && width <= MAX_STROKE_LENGTH {
                    let mut st = Stroke::new(paint, width);
                    st.cap = match s.linecap() {
                        usvg::LineCap::Butt => StrokeCap::Butt,
                        usvg::LineCap::Round => StrokeCap::Round,
                        usvg::LineCap::Square => StrokeCap::Square,
                    };
                    st.join = match s.linejoin() {
                        usvg::LineJoin::Miter | usvg::LineJoin::MiterClip => StrokeJoin::Miter,
                        usvg::LineJoin::Round => StrokeJoin::Round,
                        usvg::LineJoin::Bevel => StrokeJoin::Bevel,
                    };
                    st.miter_limit = f64::from(s.miterlimit().get()).clamp(rf_model::MIN_MITER_LIMIT, rf_model::MAX_MITER_LIMIT);
                    if let Some(d) = s.dasharray() {
                        let d: Vec<f64> = d.iter().map(|v| f64::from(*v)).collect();
                        if rf_model::valid_dashes(&d) {
                            st.dashes = d;
                            st.dash_offset = f64::from(s.dashoffset()).clamp(-MAX_STROKE_LENGTH, MAX_STROKE_LENGTH);
                        } else {
                            self.skip("dash pattern");
                        }
                    }
                    strokes.push(st);
                }
            }
        }
        if fills.is_empty() && strokes.is_empty() {
            return Ok(());
        }
        if let Some(i) = svg_text::placeholder_index(p.id(), size.width, size.height) {
            // A text's placeholder: its fill (else stroke) colour paints the text.
            let paint = fills.into_iter().next().or_else(|| strokes.into_iter().next().map(|s| s.paint));
            let paint = paint.map(|p| if p.kind() == PaintKind::Solid { p } else { Paint::Solid(p.first_color()).with_style(p.opacity(), p.visible()) });
            return self.text(i, bb.origin(), paint, parent);
        }
        let name = if p.id().is_empty() { "Vector" } else { p.id() };
        let mut n = NewNode::new(NodeKind::Vector, name, size);
        n.transform = Affine::translate(bb.origin().to_vec2());
        n.props = NodeProps::Vector { path };
        n.fills = fills;
        n.strokes = strokes;
        self.add(parent, n)?;
        Ok(())
    }

    /// An rf paint for `paint` on a node whose box is `size` at `origin` in the path's space.
    fn paint(&mut self, paint: &usvg::Paint, opacity: f32, origin: Vec2, size: Size) -> Option<Paint> {
        let side = |v: f64| if v.abs() > 1e-9 { v } else { 1.0 };
        let unit = |p: Point| Point::new((p.x - origin.x) / side(size.width), (p.y - origin.y) / side(size.height));
        let base = match paint {
            usvg::Paint::Color(c) => Paint::Solid(color(*c, 1.0)),
            usvg::Paint::LinearGradient(g) => {
                let t = affine(g.transform());
                let (a, b) = (t * Point::new(f64::from(g.x1()), f64::from(g.y1())), t * Point::new(f64::from(g.x2()), f64::from(g.y2())));
                self.gradient(PaintKind::Linear, g, unit(a), unit(b))?
            }
            usvg::Paint::RadialGradient(g) => {
                let t = affine(g.transform());
                let c = Point::new(f64::from(g.cx()), f64::from(g.cy()));
                let rim = t * (c + Vec2::new(f64::from(g.r().get()), 0.0));
                let c = t * c;
                // rf's radius is measured across the box: exact for circles on square boxes.
                let r = (rim - c).hypot() / side(size.width);
                if (g.fx(), g.fy()) != (g.cx(), g.cy()) {
                    self.skip("radial gradient focal point");
                }
                let start = unit(c);
                self.gradient(PaintKind::Radial, g, start, start + Vec2::new(r, 0.0))?
            }
            usvg::Paint::Pattern(pat) => match single_image(pat.root()).and_then(|i| self.image_id(i)) {
                // Stretched to cover the shape (the pattern's tile size and offset are not kept).
                Some(id) => Paint::Image(ImagePaint::new(id, ImageScaleMode::Fill)),
                None => {
                    self.skip("pattern fill");
                    return None;
                }
            },
        };
        let p = base.with_style(opacity.clamp(0.0, 1.0), true);
        p.is_valid().then_some(p)
    }

    fn gradient(&mut self, kind: PaintKind, g: &usvg::BaseGradient, start: Point, end: Point) -> Option<Paint> {
        if g.spread_method() != usvg::SpreadMethod::Pad {
            self.skip("gradient repeat/reflect");
        }
        let mut stops: Vec<GradientStop> =
            g.stops().iter().map(|s| GradientStop::new(s.offset().get().clamp(0.0, 1.0), color(s.color(), s.opacity().get()))).collect();
        if stops.len() > MAX_GRADIENT_STOPS {
            self.skip("gradient stops beyond 32");
            stops.truncate(MAX_GRADIENT_STOPS);
        }
        match stops.len() {
            0 => return None,
            1 => return Some(Paint::Solid(stops[0].color)),
            _ => {}
        }
        let mut grad = Gradient { stops, start, end };
        grad.sort_stops();
        let p = Paint::from_gradient(kind, grad);
        if p.is_valid() {
            Some(p)
        } else {
            // Handles too far outside the box: keep the colour.
            self.skip("gradient geometry");
            Some(Paint::Solid(p.first_color()))
        }
    }

    /// The blob of a raster image; `None` (counted) for nested SVGs and unreadable data.
    fn image_blob(&mut self, i: &usvg::Image) -> Option<rf_model::ImageBlob> {
        let bytes = match i.kind() {
            usvg::ImageKind::PNG(b) | usvg::ImageKind::JPEG(b) | usvg::ImageKind::GIF(b) | usvg::ImageKind::WEBP(b) => b,
            usvg::ImageKind::SVG(_) => {
                self.skip("non-raster image");
                return None;
            }
        };
        let blob = crate::image_blob_from_bytes(bytes).ok();
        if blob.is_none() {
            self.skip("unreadable image");
        }
        blob
    }

    /// `image_blob` added to the document (`None` when it is full).
    fn image_id(&mut self, i: &usvg::Image) -> Option<ImageId> {
        let blob = self.image_blob(i)?;
        self.doc.add_image(blob).ok()
    }

    fn image(&mut self, i: &usvg::Image, parent: NodeId) -> Result<(), IoError> {
        if !i.is_visible() {
            return Ok(());
        }
        let Some(blob) = self.image_blob(i) else { return Ok(()) };
        let id = match self.doc.add_image(blob) {
            Ok(id) => id,
            Err(e) => return Err(bad(e.to_string())),
        };
        let size = Size::new(f64::from(i.size().width()), f64::from(i.size().height()));
        let mut n = NewNode::new(NodeKind::RoundedRectangle, if i.id().is_empty() { "Image" } else { i.id() }, size);
        n.fills = vec![Paint::Image(ImagePaint::new(id, ImageScaleMode::Fill))];
        self.add(parent, n)?;
        Ok(())
    }
}

#[cfg(test)]
#[path = "svg_in_tests.rs"]
mod tests;
