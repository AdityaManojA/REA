//! Import of a Figma REST API file response (the JSON of `GET /v1/files/:key`, ideally
//! fetched with `geometry=paths`): every canvas becomes a page; frames, groups, sections,
//! components, shapes, vectors and text become editable rf layers with their fills, strokes,
//! effects, constraints, auto layout and layout grids. Image fills are read through a lookup
//! by image reference (for example a folder of downloaded images). Node types rf has no
//! equivalent for are skipped and counted. rf is not affiliated with Figma, Inc.
//!
//! Positions: a node's `relativeTransform` is taken as relative to its nearest ancestor that
//! is not a group or boolean operation (groups do not have their own coordinate space);
//! without it, the top-left of `absoluteBoundingBox` is used (rotation is then lost).
//! Instances are imported as plain frames (their link to the main component is dropped).

use std::collections::{BTreeMap, HashMap};
use std::path::{Path, PathBuf};

use kurbo::{Affine, BezPath, Point, Rect, Shape, Size, Vec2};
use rf_model::{
    AutoLayout, BlendMode, Color, ComponentLink, Constraint, Constraints, CrossAlign, Document, Effect, ExportFormat,
    ExportSetting, GradientStop, GridAlign, GridCell, GridKind, ImageId, ImagePaint, ImageScaleMode, LayoutDirection,
    LayoutGrid, LayoutItem, LineHeight, MainAlign, NewNode, NodeId, NodeKind, NodeProps, Paint, PaintKind, RunStyle, SizeMode,
    Stroke, StrokeAlign, StrokeCap, StrokeJoin, StrokeSides, StyleRun, TextAlign, TextAutoResize, TextCase, TextProps,
    TextVerticalAlign, Track,
};
use serde_json::Value;

use crate::{bad, IoError};

/// Largest JSON text accepted, in bytes.
pub const MAX_FIGMA_JSON_BYTES: usize = 256 * 1024 * 1024;
/// At most this many nodes are created by one import.
pub const MAX_FIGMA_NODES: usize = 200_000;

/// An imported file: one page per canvas, and what was left out with how often.
#[derive(Debug)]
pub struct FigmaImport {
    pub doc: Document,
    /// The file's name, when it has one.
    pub name: Option<String>,
    pub skipped: BTreeMap<String, usize>,
}

impl FigmaImport {
    /// "imported with 3 unsupported features: ...", or `None`.
    pub fn summary(&self) -> Option<String> {
        crate::unsupported_summary(&self.skipped)
    }
}

/// True when `text` looks like a Figma REST file response (a `document` of type DOCUMENT).
pub fn looks_like_figma_json(text: &str) -> bool {
    let t = text.trim_start_matches('\u{feff}').trim_start();
    let head = t.get(..t.len().min(4096)).unwrap_or(t);
    t.starts_with('{') && (head.contains("\"document\"") || head.contains("\"DOCUMENT\""))
}

/// An image lookup for `import_figma_json` reading `<dir>/<ref>` or `<dir>/<ref>.<ext>` (png,
/// jpg, jpeg, webp, gif). References that are not plain names are never looked up.
pub fn figma_image_dir(dir: PathBuf) -> impl Fn(&str) -> Option<Vec<u8>> {
    move |r: &str| {
        if r.is_empty() || r.len() > 200 || !r.chars().all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_') {
            return None;
        }
        let names = std::iter::once(r.to_string()).chain(crate::IMAGE_EXTENSIONS.iter().map(|e| format!("{r}.{e}")));
        names.map(|n| dir.join(n)).find(|p| p.is_file()).and_then(|p| read_capped(&p))
    }
}

fn read_capped(p: &Path) -> Option<Vec<u8>> {
    use std::io::Read;
    let mut buf = Vec::new();
    std::fs::File::open(p).ok()?.take(rf_model::MAX_IMAGE_BYTES as u64 + 1).read_to_end(&mut buf).ok()?;
    (buf.len() <= rf_model::MAX_IMAGE_BYTES).then_some(buf)
}

/// The folder of images beside a JSON file at `json`: `<stem>_images` or `images`, if one
/// exists.
pub fn figma_images_beside(json: &Path) -> Option<PathBuf> {
    let dir = json.parent()?;
    let stem = json.file_stem()?.to_string_lossy();
    [dir.join(format!("{stem}_images")), dir.join("images")].into_iter().find(|d| d.is_dir())
}

/// Parses a Figma REST file response into a new document with one page per canvas.
/// `images` returns the encoded bytes of an image fill's `imageRef` (PNG, JPEG, WebP or GIF).
/// Fails on text that is not such a response, on a file without canvases, or on more than
/// `MAX_FIGMA_NODES` nodes.
pub fn import_figma_json(text: &str, images: &dyn Fn(&str) -> Option<Vec<u8>>) -> Result<FigmaImport, IoError> {
    if text.len() > MAX_FIGMA_JSON_BYTES {
        return Err(bad(format!("JSON larger than {} MB", MAX_FIGMA_JSON_BYTES / (1024 * 1024))));
    }
    let root: Value = serde_json::from_str(text).map_err(|e| IoError::Parse(e.to_string()))?;
    let document = if root.get("type").and_then(Value::as_str) == Some("DOCUMENT") { &root } else { root.get("document").unwrap_or(&Value::Null) };
    if document.get("type").and_then(Value::as_str) != Some("DOCUMENT") {
        return Err(bad("not a Figma file: no document node"));
    }
    let canvases: Vec<&Value> = kids(document).filter(|c| ty(c) == "CANVAS").collect();
    if canvases.is_empty() {
        return Err(bad("the file has no pages"));
    }
    let mut cx = Cx { doc: Document::new(0), images, image_ids: HashMap::new(), skipped: BTreeMap::new(), count: 0 };
    for (i, canvas) in canvases.iter().enumerate() {
        if i >= rf_model::MAX_PAGES {
            cx.skip("pages beyond 200");
            continue;
        }
        let page = if i == 0 {
            cx.doc.first_page()
        } else {
            let root = cx.doc.root();
            let at = cx.doc.children(root).len();
            cx.doc.insert(root, at, NewNode::new(NodeKind::Page, "Page", Size::ZERO)).map_err(|e| bad(e.to_string()))?
        };
        let bg = canvas.get("backgroundColor").and_then(color);
        if let Some(p) = cx.doc.get_mut(page) {
            p.name = name_of(canvas, "Page");
            p.fills = bg.map(Paint::Solid).into_iter().collect();
        }
        for child in kids(canvas) {
            cx.node(child, page, Affine::IDENTITY, Affine::IDENTITY, true)?;
        }
    }
    crate::validate(&cx.doc)?;
    let name = root.get("name").and_then(Value::as_str).map(str::to_string);
    Ok(FigmaImport { doc: cx.doc, name, skipped: cx.skipped })
}

struct Cx<'a> {
    doc: Document,
    images: &'a dyn Fn(&str) -> Option<Vec<u8>>,
    image_ids: HashMap<String, Option<ImageId>>,
    skipped: BTreeMap<String, usize>,
    count: usize,
}

fn ty(v: &Value) -> &str {
    v.get("type").and_then(Value::as_str).unwrap_or("")
}

fn kids(v: &Value) -> impl Iterator<Item = &Value> {
    v.get("children").and_then(Value::as_array).into_iter().flatten()
}

fn num(v: &Value, key: &str) -> Option<f64> {
    v.get(key).and_then(Value::as_f64).filter(|x| x.is_finite())
}

fn flag(v: &Value, key: &str) -> Option<bool> {
    v.get(key).and_then(Value::as_bool)
}

fn text<'v>(v: &'v Value, key: &str) -> Option<&'v str> {
    v.get(key).and_then(Value::as_str)
}

fn name_of(v: &Value, fallback: &str) -> String {
    let n: String = text(v, "name").unwrap_or(fallback).chars().take(1000).collect();
    if n.is_empty() {
        fallback.into()
    } else {
        n
    }
}

/// A colour `{r, g, b, a}` with channels in 0..=1, times `opacity`.
fn color_with(v: &Value, opacity: f64) -> Option<Color> {
    let ch = |k: &str| num(v, k).map(|x| x.clamp(0.0, 1.0) as f32);
    let a = (ch("a").unwrap_or(1.0) * opacity.clamp(0.0, 1.0) as f32).clamp(0.0, 1.0);
    Some(Color { r: ch("r")?, g: ch("g")?, b: ch("b")?, a })
}

fn color(v: &Value) -> Option<Color> {
    color_with(v, 1.0)
}

fn point(v: &Value) -> Option<Point> {
    Some(Point::new(num(v, "x")?, num(v, "y")?))
}

fn blend(name: &str) -> BlendMode {
    match name {
        "MULTIPLY" => BlendMode::Multiply,
        "SCREEN" => BlendMode::Screen,
        "OVERLAY" => BlendMode::Overlay,
        "DARKEN" | "LINEAR_BURN" => BlendMode::Darken,
        "LIGHTEN" | "LINEAR_DODGE" => BlendMode::Lighten,
        "COLOR_DODGE" => BlendMode::ColorDodge,
        "COLOR_BURN" => BlendMode::ColorBurn,
        "HARD_LIGHT" => BlendMode::HardLight,
        "SOFT_LIGHT" => BlendMode::SoftLight,
        "DIFFERENCE" => BlendMode::Difference,
        "EXCLUSION" => BlendMode::Exclusion,
        "HUE" => BlendMode::Hue,
        "SATURATION" => BlendMode::Saturation,
        "COLOR" => BlendMode::Color,
        "LUMINOSITY" => BlendMode::Luminosity,
        _ => BlendMode::Normal,
    }
}

/// `[[a, c, e], [b, d, f]]` as an affine.
fn matrix(v: &Value) -> Option<Affine> {
    let rows = v.as_array()?;
    let row = |i: usize| -> Option<[f64; 3]> {
        let r = rows.get(i)?.as_array()?;
        let f = |j: usize| r.get(j).and_then(Value::as_f64).filter(|x| x.is_finite());
        Some([f(0)?, f(1)?, f(2)?])
    };
    let ([a, c, e], [b, d, f]) = (row(0)?, row(1)?);
    Some(Affine::new([a, b, c, d, e, f]))
}

fn invertible(a: Affine) -> bool {
    let d = a.determinant();
    d.is_finite() && d.abs() > 1e-12
}

fn length(v: f64) -> f64 {
    v.clamp(0.0, rf_model::MAX_LAYOUT_LENGTH)
}

/// One or more SVG path strings (`[{path, windingRule}]`) joined into one path; the second
/// value is true when one of them fills even-odd.
fn geometry(v: Option<&Value>) -> Option<(BezPath, bool)> {
    let mut out = BezPath::new();
    let mut even_odd = false;
    for g in v?.as_array()? {
        let Some(d) = text(g, "path") else { continue };
        let Ok(p) = BezPath::from_svg(d) else { continue };
        even_odd |= text(g, "windingRule") == Some("EVENODD");
        out.extend(p);
    }
    (!out.elements().is_empty()).then_some((out, even_odd))
}

impl Cx<'_> {
    fn skip(&mut self, what: impl Into<String>) {
        *self.skipped.entry(what.into()).or_default() += 1;
    }

    fn add(&mut self, parent: NodeId, n: NewNode) -> Result<NodeId, IoError> {
        self.count += 1;
        if self.count > MAX_FIGMA_NODES {
            return Err(bad(format!("the file has more than {MAX_FIGMA_NODES} layers")));
        }
        let i = self.doc.children(parent).len();
        self.doc.insert(parent, i, n).map_err(|e| bad(e.to_string()))
    }

    /// Converts node `v` into a child of `parent` (whose world transform is `parent_world`).
    /// `coords` is the world transform `v`'s `relativeTransform` is relative to; `on_page`
    /// is true for the direct children of a canvas.
    fn node(&mut self, v: &Value, parent: NodeId, parent_world: Affine, coords: Affine, on_page: bool) -> Result<(), IoError> {
        let t = ty(v);
        let world = match v.get("relativeTransform").and_then(matrix) {
            Some(m) => coords * m,
            None => match v.get("absoluteBoundingBox").and_then(point) {
                Some(p) => Affine::translate(p.to_vec2()),
                None => parent_world,
            },
        };
        let size = v
            .get("size")
            .and_then(point)
            .or_else(|| v.get("absoluteBoundingBox").and_then(|b| Some(Point::new(num(b, "width")?, num(b, "height")?))))
            .map_or(Size::ZERO, |p| Size::new(length(p.x), length(p.y)));
        if !invertible(parent_world) || !invertible(world) && !matches!(t, "GROUP" | "BOOLEAN_OPERATION") {
            self.skip("layer with a degenerate transform");
            return Ok(());
        }
        let local = parent_world.inverse() * world;
        let fill_geom = geometry(v.get("fillGeometry"));
        let kind = match t {
            "FRAME" | "COMPONENT" | "COMPONENT_SET" | "INSTANCE" => NodeKind::Frame,
            "SECTION" if on_page => NodeKind::Section,
            "SECTION" => {
                self.skip("section inside a frame (imported as a frame)");
                NodeKind::Frame
            }
            "GROUP" => NodeKind::Group,
            "BOOLEAN_OPERATION" if fill_geom.is_none() => {
                self.skip("boolean operation without geometry (imported as a group)");
                NodeKind::Group
            }
            "RECTANGLE" => NodeKind::RoundedRectangle,
            "ELLIPSE" => NodeKind::Ellipse,
            "LINE" => NodeKind::Line,
            "TEXT" => NodeKind::Text,
            "VECTOR" | "BOOLEAN_OPERATION" => NodeKind::Vector,
            "STAR" if fill_geom.is_none() => NodeKind::Star,
            "REGULAR_POLYGON" if fill_geom.is_none() => NodeKind::RegularPolygon,
            "STAR" | "REGULAR_POLYGON" => NodeKind::Vector,
            other => {
                self.skip(format!("{} layer", if other.is_empty() { "untyped" } else { other }));
                return Ok(());
            }
        };
        if t == "INSTANCE" {
            self.skip("instance (imported as a plain frame)");
        }
        let mut n = NewNode::new(kind, name_of(v, t), size);
        n.fills = self.paints(v.get("fills"));
        let stroke_paints = self.paints(v.get("strokes"));
        n.strokes = self.strokes(v, &stroke_paints);
        match kind {
            NodeKind::Group => {
                // A group has no box or paints of its own in rf: its children carry them.
                n.size = Size::ZERO;
                n.fills.clear();
                n.strokes.clear();
            }
            NodeKind::Frame | NodeKind::RoundedRectangle => {
                let radii = radii(v);
                if kind == NodeKind::RoundedRectangle || radii != [0.0; 4] {
                    n.props = NodeProps::RoundedRect { radii };
                }
            }
            NodeKind::Ellipse => {
                if let Some(arc) = v.get("arcData") {
                    let deg = |k: &str| num(arc, k).unwrap_or(0.0).to_degrees();
                    let (start, end) = (deg("startingAngle"), deg("endingAngle"));
                    let sweep = if (end - start).abs() < 1e-9 { 360.0 } else { (end - start).rem_euclid(360.0) };
                    let sweep = if sweep == 0.0 { 360.0 } else { sweep };
                    n.props = rf_model::ellipse_props(start, sweep, num(arc, "innerRadius").unwrap_or(0.0));
                }
            }
            NodeKind::Line => {
                n.size = Size::new(size.width, 0.0);
                n.fills.clear();
            }
            NodeKind::Vector => {
                let (path, even_odd, outlined) = match fill_geom.clone() {
                    Some((p, eo)) if !n.fills.is_empty() || geometry(v.get("strokeGeometry")).is_none() => (p, eo, false),
                    _ => match geometry(v.get("strokeGeometry")) {
                        // Only an outlined stroke: drawn as a filled outline.
                        Some((p, eo)) => (p, eo, true),
                        None => {
                            self.skip("vector without geometry (drawn as its box)");
                            (Rect::from_origin_size(Point::ZERO, size).to_path(0.1), false, false)
                        }
                    },
                };
                if even_odd {
                    self.skip("even-odd fill rule (filled as non-zero)");
                }
                if outlined {
                    n.fills = stroke_paints.clone();
                    n.strokes.clear();
                }
                n.props = NodeProps::Vector { path };
            }
            NodeKind::Text => {
                n.props = NodeProps::Text(self.text(v, &n.fills));
            }
            _ => {}
        }
        if matches!(kind, NodeKind::Star | NodeKind::RegularPolygon) {
            self.skip(format!("{} without geometry (default points)", t.to_lowercase().replace('_', " ")));
        }
        n.transform = if kind == NodeKind::Group { Affine::IDENTITY } else { local };
        let id = self.add(parent, n)?;
        let parent_layout = self.doc.get(parent).and_then(|p| p.layout.clone());
        self.attributes(v, id, kind, parent_layout.as_ref());
        // Children: frames are their children's coordinate space; groups are not.
        let has_children = matches!(t, "FRAME" | "COMPONENT" | "COMPONENT_SET" | "INSTANCE" | "SECTION" | "GROUP") || t == "BOOLEAN_OPERATION" && kind == NodeKind::Group;
        if has_children {
            let (pw, cw) = if kind == NodeKind::Group { (parent_world, coords) } else { (world, world) };
            for c in kids(v) {
                self.node(c, id, pw, cw, false)?;
            }
            if kind == NodeKind::Group && self.doc.children(id).is_empty() {
                let _ = self.doc.remove(id);
            }
        }
        Ok(())
    }

    /// Layer-level settings: visibility, opacity, blend, constraints, effects, masks, frame
    /// options, auto layout, grids, export settings and component status.
    fn attributes(&mut self, v: &Value, id: NodeId, kind: NodeKind, parent_layout: Option<&AutoLayout>) {
        let effects = self.effects(v);
        let grids = if kind == NodeKind::Frame { self.grids(v) } else { Vec::new() };
        let layout = if kind == NodeKind::Frame { self.auto_layout(v) } else { None };
        let item = item(v, kind, layout.as_ref(), parent_layout);
        let exports = exports(v);
        let Some(n) = self.doc.get_mut(id) else { return };
        n.visible = flag(v, "visible").unwrap_or(true);
        n.locked = flag(v, "locked").unwrap_or(false);
        n.opacity = num(v, "opacity").unwrap_or(1.0).clamp(0.0, 1.0) as f32;
        n.blend_mode = blend(text(v, "blendMode").unwrap_or("NORMAL"));
        n.is_mask = flag(v, "isMask").unwrap_or(false);
        n.effects = effects;
        n.export_settings = exports;
        if let Some(c) = v.get("constraints") {
            let h = match text(c, "horizontal") {
                Some("RIGHT") => Constraint::Max,
                Some("CENTER") => Constraint::Center,
                Some("LEFT_RIGHT") => Constraint::Stretch,
                Some("SCALE") => Constraint::Scale,
                _ => Constraint::Min,
            };
            let vv = match text(c, "vertical") {
                Some("BOTTOM") => Constraint::Max,
                Some("CENTER") => Constraint::Center,
                Some("TOP_BOTTOM") => Constraint::Stretch,
                Some("SCALE") => Constraint::Scale,
                _ => Constraint::Min,
            };
            n.constraints = Constraints { horizontal: h, vertical: vv };
        }
        if kind == NodeKind::Frame {
            n.clips_content = flag(v, "clipsContent").unwrap_or(false);
            n.layout_grids = grids;
            n.layout = layout;
            if ty(v) == "COMPONENT" {
                n.link = Some(ComponentLink::Main);
            }
        }
        n.item = item;
        if n.is_mask && text(v, "maskType").is_some_and(|m| m != "VECTOR") {
            self.skip("alpha or luminance mask (used as an outline mask)");
        }
    }

    /// rf paints for a Figma paint list (bottom to top), at most `MAX_PAINTS`.
    fn paints(&mut self, v: Option<&Value>) -> Vec<Paint> {
        let mut out = Vec::new();
        for p in v.and_then(Value::as_array).into_iter().flatten() {
            if let Some(paint) = self.paint(p) {
                if out.len() == rf_model::MAX_PAINTS {
                    self.skip("paints beyond 16");
                    break;
                }
                out.push(paint);
            }
        }
        out
    }

    fn paint(&mut self, p: &Value) -> Option<Paint> {
        let opacity = num(p, "opacity").unwrap_or(1.0).clamp(0.0, 1.0) as f32;
        let visible = flag(p, "visible").unwrap_or(true);
        let t = ty(p);
        let base = match t {
            "SOLID" => Paint::Solid(p.get("color").and_then(color)?),
            "GRADIENT_LINEAR" | "GRADIENT_RADIAL" | "GRADIENT_ANGULAR" | "GRADIENT_DIAMOND" => {
                let kind = match t {
                    "GRADIENT_LINEAR" => PaintKind::Linear,
                    "GRADIENT_ANGULAR" => PaintKind::Angular,
                    _ => PaintKind::Radial,
                };
                if t == "GRADIENT_DIAMOND" {
                    self.skip("diamond gradient (imported as radial)");
                }
                let mut stops: Vec<GradientStop> = p
                    .get("gradientStops")
                    .and_then(Value::as_array)
                    .into_iter()
                    .flatten()
                    .filter_map(|s| Some(GradientStop::new(num(s, "position")?.clamp(0.0, 1.0) as f32, s.get("color").and_then(color)?)))
                    .collect();
                if stops.len() > rf_model::MAX_GRADIENT_STOPS {
                    self.skip("gradient stops beyond 32");
                    stops.truncate(rf_model::MAX_GRADIENT_STOPS);
                }
                match stops.len() {
                    0 => return None,
                    1 => Paint::Solid(stops[0].color),
                    _ => {
                        let mut g = rf_model::Gradient::new(kind, stops);
                        let handles: Vec<Point> = p.get("gradientHandlePositions").and_then(Value::as_array).into_iter().flatten().filter_map(point).collect();
                        if let [a, b, ..] = handles[..] {
                            let ok = |q: Point| q.x.abs() <= 100.0 && q.y.abs() <= 100.0 && q.x.is_finite() && q.y.is_finite();
                            if ok(a) && ok(b) && a != b {
                                g.start = a;
                                g.end = b;
                            }
                        }
                        g.sort_stops();
                        Paint::from_gradient(kind, g)
                    }
                }
            }
            "IMAGE" => {
                let id = self.image(text(p, "imageRef").unwrap_or(""))?;
                let mut ip = ImagePaint::new(
                    id,
                    match text(p, "scaleMode") {
                        Some("FIT") => ImageScaleMode::Fit,
                        Some("TILE") => ImageScaleMode::Tile,
                        Some("STRETCH") => ImageScaleMode::Crop,
                        _ => ImageScaleMode::Fill,
                    },
                );
                if ip.mode == ImageScaleMode::Tile {
                    ip.scale = num(p, "scalingFactor").unwrap_or(1.0).clamp(rf_model::MIN_TILE_SCALE, rf_model::MAX_TILE_SCALE);
                }
                Paint::Image(ip)
            }
            other => {
                self.skip(format!("{} paint", if other.is_empty() { "untyped" } else { other }.to_lowercase()));
                return None;
            }
        };
        let paint = base.with_style(opacity, visible);
        paint.is_valid().then_some(paint)
    }

    /// The document image for `r`, read once through the lookup.
    fn image(&mut self, r: &str) -> Option<ImageId> {
        if let Some(id) = self.image_ids.get(r).cloned() {
            if id.is_none() {
                self.skip("image fill without its image file");
            }
            return id;
        }
        let id = (self.images)(r).and_then(|b| crate::image_blob_from_bytes(&b).ok()).and_then(|blob| self.doc.add_image(blob).ok());
        if id.is_none() {
            self.skip("image fill without its image file");
        }
        self.image_ids.insert(r.to_string(), id.clone());
        id
    }

    /// One rf stroke per stroke paint, sharing the node's stroke settings.
    fn strokes(&mut self, v: &Value, paints: &[Paint]) -> Vec<Stroke> {
        if paints.is_empty() {
            return Vec::new();
        }
        let width = num(v, "strokeWeight").unwrap_or(1.0).clamp(0.0, rf_model::MAX_STROKE_LENGTH);
        let align = match text(v, "strokeAlign") {
            Some("INSIDE") => StrokeAlign::Inside,
            Some("OUTSIDE") => StrokeAlign::Outside,
            _ => StrokeAlign::Center,
        };
        let cap = match text(v, "strokeCap") {
            Some("ROUND") => StrokeCap::Round,
            Some("SQUARE") => StrokeCap::Square,
            None | Some("NONE") => StrokeCap::Butt,
            Some(_) => {
                self.skip("arrow stroke cap");
                StrokeCap::Butt
            }
        };
        let join = match text(v, "strokeJoin") {
            Some("ROUND") => StrokeJoin::Round,
            Some("BEVEL") => StrokeJoin::Bevel,
            _ => StrokeJoin::Miter,
        };
        let dashes: Vec<f64> = v.get("strokeDashes").and_then(Value::as_array).into_iter().flatten().filter_map(Value::as_f64).collect();
        let dashes = if dashes.is_empty() || rf_model::valid_dashes(&dashes) {
            dashes
        } else if dashes.len() == 1 && rf_model::valid_dashes(&[dashes[0], dashes[0]]) {
            vec![dashes[0], dashes[0]]
        } else {
            self.skip("dash pattern");
            Vec::new()
        };
        let miter = num(v, "strokeMiterAngle").filter(|a| *a > 0.0).map(|a| 1.0 / (a.to_radians() / 2.0).sin());
        let sides = v.get("individualStrokeWeights").and_then(|s| {
            let f = |k: &str| num(s, k).map(|x| x.clamp(0.0, rf_model::MAX_STROKE_LENGTH));
            Some(StrokeSides { top: f("top")?, right: f("right")?, bottom: f("bottom")?, left: f("left")? })
        });
        paints
            .iter()
            .map(|p| {
                let mut s = Stroke::new(p.clone(), width);
                s.align = align;
                s.cap = cap;
                s.join = join;
                if let Some(m) = miter.filter(|m| m.is_finite()) {
                    s.miter_limit = m.clamp(rf_model::MIN_MITER_LIMIT, rf_model::MAX_MITER_LIMIT);
                }
                s.dashes.clone_from(&dashes);
                s.sides = sides;
                s
            })
            .collect()
    }

    fn effects(&mut self, v: &Value) -> Vec<Effect> {
        let mut out = Vec::new();
        for e in v.get("effects").and_then(Value::as_array).into_iter().flatten() {
            let visible = flag(e, "visible").unwrap_or(true);
            let blur = num(e, "radius").unwrap_or(0.0).clamp(0.0, rf_model::MAX_EFFECT_BLUR);
            let shadow = || {
                let c = e.get("color").and_then(color).unwrap_or(Color { r: 0.0, g: 0.0, b: 0.0, a: 0.25 });
                let o = e.get("offset").and_then(point).unwrap_or(Point::ZERO);
                let lim = rf_model::MAX_EFFECT_OFFSET;
                let offset = Vec2::new(o.x.clamp(-lim, lim), o.y.clamp(-lim, lim));
                let spread = num(e, "spread").unwrap_or(0.0).clamp(-rf_model::MAX_EFFECT_SPREAD, rf_model::MAX_EFFECT_SPREAD);
                (c, offset, spread)
            };
            let effect = match ty(e) {
                "DROP_SHADOW" => {
                    let (color, offset, spread) = shadow();
                    Effect::DropShadow { color, offset, blur, spread, visible, show_behind: flag(e, "showShadowBehindNode").unwrap_or(false) }
                }
                "INNER_SHADOW" => {
                    let (color, offset, spread) = shadow();
                    Effect::InnerShadow { color, offset, blur, spread, visible }
                }
                "LAYER_BLUR" => Effect::LayerBlur { radius: blur, visible },
                "BACKGROUND_BLUR" => Effect::BackgroundBlur { radius: blur, visible },
                other => {
                    self.skip(format!("{} effect", other.to_lowercase()));
                    continue;
                }
            };
            if out.len() == rf_model::MAX_EFFECTS {
                self.skip("effects beyond 8");
                break;
            }
            out.push(effect);
        }
        out
    }

    fn grids(&mut self, v: &Value) -> Vec<LayoutGrid> {
        let mut out = Vec::new();
        for g in v.get("layoutGrids").and_then(Value::as_array).into_iter().flatten() {
            if !flag(g, "visible").unwrap_or(true) {
                continue;
            }
            let section = num(g, "sectionSize").unwrap_or(10.0);
            let kind = match text(g, "pattern") {
                Some("COLUMNS") => GridKind::Columns,
                Some("ROWS") => GridKind::Rows,
                _ => GridKind::Cells,
            };
            let mut grid = LayoutGrid::tracks_of(kind);
            if let Some(c) = g.get("color").and_then(color) {
                grid.color = c;
            }
            if kind == GridKind::Cells {
                grid.cell = section.clamp(rf_model::MIN_GRID_CELL, rf_model::MAX_GRID_CELL);
            } else {
                grid.align = match text(g, "alignment") {
                    Some("MIN") => GridAlign::Start,
                    Some("CENTER") => GridAlign::Center,
                    Some("MAX") => GridAlign::End,
                    _ => GridAlign::Stretch,
                };
                grid.count = num(g, "count").filter(|c| *c >= 1.0 && *c <= 200.0).map(|c| c as u32);
                grid.size = length(section);
                grid.margin = length(num(g, "offset").unwrap_or(0.0));
                grid.gutter = length(num(g, "gutterSize").unwrap_or(0.0));
            }
            if out.len() == rf_model::MAX_LAYOUT_GRIDS || !rf_model::valid_grids(std::slice::from_ref(&grid)) {
                self.skip("layout grid");
                continue;
            }
            out.push(grid);
        }
        out
    }

    fn auto_layout(&mut self, v: &Value) -> Option<AutoLayout> {
        let direction = match text(v, "layoutMode")? {
            "HORIZONTAL" => LayoutDirection::Horizontal,
            "VERTICAL" => LayoutDirection::Vertical,
            "GRID" => LayoutDirection::Grid,
            _ => return None,
        };
        let f = |k: &str| length(num(v, k).unwrap_or(0.0));
        let grid = direction == LayoutDirection::Grid;
        let tracks = |k: &str| {
            let n = num(v, k).unwrap_or(0.0).clamp(0.0, f64::from(rf_model::MAX_GRID_TRACKS)) as usize;
            vec![Track::Fr(1.0); n]
        };
        let gap = if grid { f("gridColumnGap") } else { f("itemSpacing") };
        let cross_gap = if grid { f("gridRowGap") } else { f("counterAxisSpacing") };
        if text(v, "primaryAxisAlignItems") == Some("SPACE_BETWEEN") && num(v, "itemSpacing").is_some_and(|g| g < 0.0) {
            self.skip("negative auto layout gap");
        }
        let layout = AutoLayout {
            direction,
            wrap: text(v, "layoutWrap") == Some("WRAP"),
            gap,
            cross_gap,
            padding: [f("paddingLeft"), f("paddingTop"), f("paddingRight"), f("paddingBottom")],
            main_align: match text(v, "primaryAxisAlignItems") {
                Some("CENTER") => MainAlign::Center,
                Some("MAX") => MainAlign::End,
                Some("SPACE_BETWEEN") => MainAlign::SpaceBetween,
                _ => MainAlign::Start,
            },
            cross_align: match text(v, "counterAxisAlignItems") {
                Some("CENTER") => CrossAlign::Center,
                Some("MAX") => CrossAlign::End,
                Some("BASELINE") => CrossAlign::Baseline,
                _ => CrossAlign::Start,
            },
            strokes_in_layout: flag(v, "strokesIncludedInLayout").unwrap_or(false),
            columns: if grid { tracks("gridColumnCount") } else { Vec::new() },
            rows: if grid { tracks("gridRowCount") } else { Vec::new() },
        };
        layout.is_valid().then_some(layout)
    }

    /// Text props with character style runs; `fills` are the node's own (run colours equal to
    /// the first solid one are left out).
    fn text(&mut self, v: &Value, fills: &[Paint]) -> TextProps {
        let mut content: String = text(v, "characters").unwrap_or("").replace(['\u{2028}', '\u{2029}'], "\n");
        if content.chars().count() > rf_model::MAX_TEXT_CHARS {
            self.skip("text beyond 100000 characters");
            content = content.chars().take(rf_model::MAX_TEXT_CHARS).collect();
        }
        let style = v.get("style").unwrap_or(&Value::Null);
        let base = run_style(style, None);
        let mut p = TextProps::new(content, 16.0);
        p.family = base.family.clone().unwrap_or_default();
        p.weight = base.weight.unwrap_or(rf_model::DEFAULT_FONT_WEIGHT);
        p.italic = base.italic.unwrap_or(false);
        p.font_size = base.font_size.unwrap_or(16.0);
        p.underline = base.underline.unwrap_or(false);
        p.strikethrough = base.strikethrough.unwrap_or(false);
        p.letter_spacing = base.letter_spacing.unwrap_or(0.0);
        p.align = match text(style, "textAlignHorizontal") {
            Some("CENTER") => TextAlign::Center,
            Some("RIGHT") => TextAlign::Right,
            Some("JUSTIFIED") => TextAlign::Justify,
            _ => TextAlign::Left,
        };
        p.vertical_align = match text(style, "textAlignVertical") {
            Some("CENTER") => TextVerticalAlign::Middle,
            Some("BOTTOM") => TextVerticalAlign::Bottom,
            _ => TextVerticalAlign::Top,
        };
        p.case = match text(style, "textCase") {
            Some("UPPER") => TextCase::Upper,
            Some("LOWER") => TextCase::Lower,
            Some("TITLE") => TextCase::Title,
            _ => TextCase::Original,
        };
        p.auto_resize = match text(style, "textAutoResize").or_else(|| text(v, "textAutoResize")) {
            Some("WIDTH_AND_HEIGHT") => TextAutoResize::WidthAndHeight,
            Some("HEIGHT") => TextAutoResize::Height,
            _ => TextAutoResize::Fixed,
        };
        let lh = match text(style, "lineHeightUnit") {
            Some("PIXELS") => num(style, "lineHeightPx").map(|x| LineHeight::Px(x as f32)),
            Some("FONT_SIZE_%") => num(style, "lineHeightPercentFontSize").map(|x| LineHeight::Percent(x as f32)),
            _ => None,
        };
        p.line_height = lh.filter(|l| l.is_valid()).unwrap_or(LineHeight::Auto);
        p.paragraph_spacing = num(style, "paragraphSpacing").unwrap_or(0.0).clamp(0.0, f64::from(rf_model::MAX_SPACING)) as f32;
        let base_fill = fills.iter().find_map(Paint::solid_color);
        // Character overrides: one table id per UTF-16 unit (missing ones use the base).
        let ids: Vec<u64> = v.get("characterStyleOverrides").and_then(Value::as_array).into_iter().flatten().map(|x| x.as_u64().unwrap_or(0)).collect();
        let table = v.get("styleOverrideTable");
        if !ids.is_empty() {
            let mut styles: HashMap<u64, RunStyle> = HashMap::new();
            let mut runs: Vec<StyleRun> = Vec::new();
            let mut unit = 0usize;
            for (byte, ch) in p.content.char_indices() {
                let id = ids.get(unit).copied().unwrap_or(0);
                unit += ch.len_utf16();
                if id == 0 {
                    continue;
                }
                let s = styles
                    .entry(id)
                    .or_insert_with(|| {
                        let o = table.and_then(|t| t.get(id.to_string())).unwrap_or(&Value::Null);
                        let mut s = run_style(o, Some(&base));
                        s.fill = o.get("fills").and_then(Value::as_array).and_then(|f| {
                            f.iter().filter(|x| ty(x) == "SOLID" && flag(x, "visible").unwrap_or(true)).find_map(|x| color_with(x.get("color")?, num(x, "opacity").unwrap_or(1.0)))
                        });
                        if s.fill == base_fill {
                            s.fill = None;
                        }
                        s
                    })
                    .clone();
                let end = byte + ch.len_utf8();
                match runs.last_mut() {
                    Some(r) if r.end == byte && r.style == s => r.end = end,
                    _ => runs.push(StyleRun { start: byte, end, style: s }),
                }
            }
            p.runs = runs;
            p.normalize_runs();
            if p.runs.len() > rf_model::MAX_STYLE_RUNS || !p.runs_valid() {
                self.skip("text style runs");
                p.runs.clear();
            }
        }
        if !p.is_valid() {
            self.skip("text style (defaults used)");
            let content = std::mem::take(&mut p.content);
            p = TextProps::new(content, 16.0);
            p.auto_resize = TextAutoResize::Fixed;
        }
        p
    }
}

/// A Figma type style (or override) as rf character overrides; with `base`, values equal to
/// the base are left out.
fn run_style(s: &Value, base: Option<&RunStyle>) -> RunStyle {
    let mut r = RunStyle {
        family: text(s, "fontFamily").map(|f| f.chars().take(rf_model::MAX_FAMILY_CHARS).collect()),
        weight: num(s, "fontWeight").map(|w| (w.round() as u16).clamp(rf_model::MIN_FONT_WEIGHT, rf_model::MAX_FONT_WEIGHT)),
        italic: flag(s, "italic"),
        font_size: num(s, "fontSize").map(|x| x.clamp(rf_model::MIN_FONT_SIZE, rf_model::MAX_FONT_SIZE)),
        fill: None,
        underline: text(s, "textDecoration").map(|d| d == "UNDERLINE"),
        strikethrough: text(s, "textDecoration").map(|d| d == "STRIKETHROUGH"),
        letter_spacing: num(s, "letterSpacing").map(|x| x.clamp(-f64::from(rf_model::MAX_SPACING), f64::from(rf_model::MAX_SPACING)) as f32),
    };
    if let Some(b) = base {
        fn same<T: PartialEq + Clone + Default>(v: &mut Option<T>, b: &Option<T>) {
            if *v == *b || v.is_some() && b.is_none() && v.as_ref() == Some(&T::default()) {
                *v = None;
            }
        }
        same(&mut r.family, &b.family);
        same(&mut r.weight, &b.weight);
        same(&mut r.italic, &b.italic);
        same(&mut r.font_size, &b.font_size);
        same(&mut r.underline, &b.underline);
        same(&mut r.strikethrough, &b.strikethrough);
        same(&mut r.letter_spacing, &b.letter_spacing);
    }
    r
}

/// Corner radii tl, tr, br, bl.
fn radii(v: &Value) -> [f64; 4] {
    let r = |x: f64| x.clamp(0.0, rf_model::MAX_LAYOUT_LENGTH);
    if let Some(a) = v.get("rectangleCornerRadii").and_then(Value::as_array) {
        let f = |i: usize| a.get(i).and_then(Value::as_f64).filter(|x| x.is_finite()).map_or(0.0, r);
        return [f(0), f(1), f(2), f(3)];
    }
    [r(num(v, "cornerRadius").unwrap_or(0.0)); 4]
}

/// How the node sizes itself in (or as) an auto-layout frame.
fn item(v: &Value, kind: NodeKind, own: Option<&AutoLayout>, parent: Option<&AutoLayout>) -> LayoutItem {
    let mut it = LayoutItem::default();
    let mode = |s: Option<&str>| match s {
        Some("HUG") => Some(SizeMode::Hug),
        Some("FILL") => Some(SizeMode::Fill),
        Some("FIXED") => Some(SizeMode::Fixed),
        _ => None,
    };
    let (mut h, mut vv) = (mode(text(v, "layoutSizingHorizontal")), mode(text(v, "layoutSizingVertical")));
    // Older files: the frame's own axis sizing and the child's grow / stretch.
    if let Some(l) = own {
        let horizontal = l.direction != LayoutDirection::Vertical;
        let auto = |k: &str| text(v, k) == Some("AUTO");
        let (main, cross) = (auto("primaryAxisSizingMode").then_some(SizeMode::Hug), auto("counterAxisSizingMode").then_some(SizeMode::Hug));
        let (mh, mv) = if horizontal { (main, cross) } else { (cross, main) };
        h = h.or(mh);
        vv = vv.or(mv);
    }
    if let Some(p) = parent {
        let horizontal = p.direction != LayoutDirection::Vertical;
        let grow = num(v, "layoutGrow").is_some_and(|g| g > 0.0).then_some(SizeMode::Fill);
        let stretch = (text(v, "layoutAlign") == Some("STRETCH")).then_some(SizeMode::Fill);
        let (gh, gv) = if horizontal { (grow, stretch) } else { (stretch, grow) };
        h = h.or(gh);
        vv = vv.or(gv);
        it.absolute = text(v, "layoutPositioning") == Some("ABSOLUTE");
        if p.direction == LayoutDirection::Grid {
            let idx = |k: &str| num(v, k).filter(|x| *x >= 0.0 && *x < f64::from(rf_model::MAX_GRID_TRACKS)).map(|x| x as u16);
            if let (Some(column), Some(row)) = (idx("gridColumnAnchorIndex"), idx("gridRowAnchorIndex")) {
                let span = |k: &str| num(v, k).filter(|x| *x >= 1.0 && *x <= f64::from(rf_model::MAX_GRID_TRACKS)).map_or(1, |x| x as u16);
                let mut c = GridCell::at(column, row);
                c.column_span = span("gridColumnSpan");
                c.row_span = span("gridRowSpan");
                if c.is_valid() {
                    it.cell = Some(c);
                }
            }
        }
    }
    let allowed = |m: SizeMode| match m {
        SizeMode::Fixed => true,
        SizeMode::Hug => own.is_some() || kind == NodeKind::Text,
        SizeMode::Fill => parent.is_some(),
    };
    it.size_h = h.filter(|m| allowed(*m)).unwrap_or_default();
    it.size_v = vv.filter(|m| allowed(*m)).unwrap_or_default();
    let lim = |k: &str| num(v, k).filter(|x| *x >= 0.0).map(length);
    (it.min_w, it.max_w, it.min_h, it.max_h) = (lim("minWidth"), lim("maxWidth"), lim("minHeight"), lim("maxHeight"));
    if !it.is_valid() {
        (it.min_w, it.max_w, it.min_h, it.max_h) = (None, None, None, None);
        it.cell = None;
    }
    if kind == NodeKind::Text && it.size_h == SizeMode::Hug {
        // Text hugs through its auto-resize mode.
        it.size_h = SizeMode::Fixed;
    }
    if kind == NodeKind::Text && it.size_v == SizeMode::Hug {
        it.size_v = SizeMode::Fixed;
    }
    it
}

/// Export settings at a scale (width or height constraints become scale 1).
fn exports(v: &Value) -> Vec<ExportSetting> {
    let mut out = Vec::new();
    for e in v.get("exportSettings").and_then(Value::as_array).into_iter().flatten() {
        let format = match text(e, "format") {
            Some("PNG") => ExportFormat::Png,
            Some("JPG") => ExportFormat::Jpg,
            Some("SVG") => ExportFormat::Svg,
            Some("PDF") => ExportFormat::Pdf,
            _ => continue,
        };
        let c = e.get("constraint");
        let scale = c.filter(|c| text(c, "type") == Some("SCALE")).and_then(|c| num(c, "value")).unwrap_or(1.0);
        let mut s = ExportSetting::new(format, scale.clamp(rf_model::MIN_EXPORT_SCALE, rf_model::MAX_EXPORT_SCALE));
        s.suffix = text(e, "suffix").unwrap_or("").to_string();
        if !s.is_valid() {
            s.suffix.clear();
        }
        if s.is_valid() && out.len() < rf_model::MAX_EXPORT_SETTINGS {
            out.push(s);
        }
    }
    out
}

#[cfg(test)]
#[path = "figma_tests.rs"]
mod tests;
