//! Penpot files (`.penpot`): a zip of JSON as Penpot's open source exporter writes it by
//! default (`binfile-v3`, manifest version 1). Import reads pages, boards, groups, shapes,
//! paths, text, images, fills, strokes, shadows and blurs. Export writes the same layout
//! from an rf document; it follows the published schemas but has not been checked against a
//! running Penpot. Penpot's compact (compressed) layout is not read.

use std::collections::{BTreeMap, HashMap};
use std::io::Write;

use kurbo::{Affine, BezPath, Point, Rect, Shape, Size, Vec2};
use rf_model::{
    BlendMode, Color, Document, Effect, Gradient, GradientStop, ImageId, ImageScaleMode, NewNode, Node, NodeId, NodeKind,
    NodeProps, Paint, PaintKind, RunStyle, Stroke, StrokeAlign, StyleRun, TextAlign, TextAutoResize, TextProps, MAX_EFFECTS,
    MAX_PAINTS,
};
use serde_json::{json, Map, Value};

use crate::foreign::{open_zip, zip_entry, Build, Zip, MAX_FOREIGN_BYTES};
use crate::{bad, IoError};

const ROOT: &str = "00000000-0000-0000-0000-000000000000";
const MAX_DEPTH: usize = 64;

fn num(v: &Value, key: &str) -> f64 {
    let v = &v[key];
    // Text sizes are stored as strings.
    v.as_f64().or_else(|| v.as_str()?.parse().ok()).filter(|n| n.is_finite()).unwrap_or(0.0)
}

fn text<'a>(v: &'a Value, key: &str) -> &'a str {
    v[key].as_str().unwrap_or("")
}

fn list<'a>(v: &'a Value, key: &str) -> &'a [Value] {
    v[key].as_array().map_or(&[], Vec::as_slice)
}

fn hex(s: &str, opacity: f64) -> Color {
    let s = s.trim_start_matches('#');
    let v = u32::from_str_radix(s.get(..6).unwrap_or("0"), 16).unwrap_or(0);
    let f = |shift: u32| f32::from((v >> shift) as u8) / 255.0;
    Color { r: f(16), g: f(8), b: f(0), a: opacity.clamp(0.0, 1.0) as f32 }
}

fn opacity(v: &Value, key: &str) -> f64 {
    v[key].as_f64().map_or(1.0, |o| o.clamp(0.0, 1.0))
}

const BLENDS: [(&str, BlendMode); 16] = {
    use BlendMode as B;
    [
        ("normal", B::Normal), ("darken", B::Darken), ("multiply", B::Multiply), ("color-burn", B::ColorBurn),
        ("lighten", B::Lighten), ("screen", B::Screen), ("color-dodge", B::ColorDodge), ("overlay", B::Overlay),
        ("soft-light", B::SoftLight), ("hard-light", B::HardLight), ("difference", B::Difference), ("exclusion", B::Exclusion),
        ("hue", B::Hue), ("saturation", B::Saturation), ("color", B::Color), ("luminosity", B::Luminosity),
    ]
};

// ---- import ----

struct Reader<'a, 'b, 'z> {
    b: &'b mut Build<'a>,
    zip: Zip<'z>,
    budget: usize,
    /// Media id -> the stored object's id and MIME type.
    media: HashMap<String, (String, String)>,
}

impl Reader<'_, '_, '_> {
    fn json(&mut self, path: &str) -> Result<Value, IoError> {
        let data = zip_entry(&mut self.zip, path, &mut self.budget).ok_or_else(|| bad(format!("missing {path}")))?;
        serde_json::from_slice(&data).map_err(|e| bad(format!("{path}: {e}")))
    }

    fn image(&mut self, media: &str) -> Option<Paint> {
        let found = self.media.get(media).and_then(|(object, mtype)| {
            let ext = mtype.rsplit('/').next().unwrap_or("png");
            let names = [ext, "jpg", "png", "jpeg", "webp", "gif"].map(|e| format!("objects/{object}.{e}"));
            names.iter().find_map(|n| zip_entry(&mut self.zip, n, &mut self.budget))
        });
        match found {
            Some(data) => self.b.image_paint(&data, ImageScaleMode::Fill),
            None => {
                self.b.skip("missing image");
                None
            }
        }
    }

    /// A fill, or a stroke's paint: keys start with `prefix` ("fill" or "stroke").
    fn paint(&mut self, v: &Value, prefix: &str) -> Option<Paint> {
        let get = |name: &str| &v[format!("{prefix}{name}").as_str()];
        let alpha = get("Opacity").as_f64().map_or(1.0, |o| o.clamp(0.0, 1.0));
        let (gradient, image) = (get("ColorGradient"), get("Image"));
        let paint = if gradient.is_object() {
            let mut stops: Vec<GradientStop> = list(gradient, "stops")
                .iter()
                .take(rf_model::MAX_GRADIENT_STOPS)
                .map(|s| GradientStop::new(num(s, "offset").clamp(0.0, 1.0) as f32, hex(text(s, "color"), opacity(s, "opacity"))))
                .collect();
            if stops.len() < 2 {
                return None;
            }
            stops.sort_by(|a, b| a.offset.total_cmp(&b.offset));
            let kind = if gradient["type"] == "radial" { PaintKind::Radial } else { PaintKind::Linear };
            let grad = Gradient {
                stops,
                start: Point::new(num(gradient, "startX"), num(gradient, "startY")),
                end: Point::new(num(gradient, "endX"), num(gradient, "endY")),
            };
            Paint::from_gradient(kind, grad).with_style(alpha as f32, true)
        } else if image.is_object() {
            self.image(text(image, "id"))?.with_style(alpha as f32, true)
        } else {
            Paint::Solid(hex(get("Color").as_str()?, alpha))
        };
        paint.is_valid().then_some(paint)
    }

    fn fills(&mut self, shape: &Value) -> Vec<Paint> {
        // Penpot lists the top fill first.
        let mut out: Vec<Paint> = list(shape, "fills").iter().take(MAX_PAINTS).filter_map(|f| self.paint(f, "fill")).collect();
        out.reverse();
        out
    }

    fn strokes(&mut self, shape: &Value) -> Vec<Stroke> {
        let mut out = Vec::new();
        for s in list(shape, "strokes").iter().take(MAX_PAINTS) {
            if s["strokeStyle"] == "none" {
                continue;
            }
            let Some(paint) = self.paint(s, "stroke") else { continue };
            let width = num(s, "strokeWidth").clamp(0.0, rf_model::MAX_STROKE_LENGTH);
            let mut stroke = Stroke::new(paint, width);
            stroke.align = match text(s, "strokeAlignment") {
                "inner" => StrokeAlign::Inside,
                "outer" => StrokeAlign::Outside,
                _ => StrokeAlign::Center,
            };
            let dashes = match text(s, "strokeStyle") {
                "dashed" => vec![width * 3.0, width * 3.0],
                "dotted" => vec![width, width],
                _ => Vec::new(),
            };
            if rf_model::valid_dashes(&dashes) {
                stroke.dashes = dashes;
            }
            out.push(stroke);
        }
        out.reverse();
        out
    }

    fn effects(shape: &Value) -> Vec<Effect> {
        let mut out = Vec::new();
        for s in list(shape, "shadow") {
            let color = hex(text(&s["color"], "color"), opacity(&s["color"], "opacity"));
            let offset = Vec2::new(num(s, "offsetX"), num(s, "offsetY"));
            let (blur, spread) = (num(s, "blur").clamp(0.0, rf_model::MAX_EFFECT_BLUR), num(s, "spread"));
            let visible = s["hidden"] != true;
            out.push(if s["style"] == "inner-shadow" {
                Effect::InnerShadow { color, offset, blur, spread, visible }
            } else {
                Effect::DropShadow { color, offset, blur, spread, visible, show_behind: false }
            });
        }
        let blur = &shape["blur"];
        if blur.is_object() {
            let radius = num(blur, "value").clamp(0.0, rf_model::MAX_EFFECT_BLUR);
            out.push(Effect::LayerBlur { radius, visible: blur["hidden"] != true });
        }
        out.retain(Effect::is_valid);
        out.truncate(MAX_EFFECTS);
        out
    }

    /// Adds the shape `id` (and its children) under `parent`, whose absolute transform is
    /// `parent_abs`.
    fn shape(&mut self, shapes: &HashMap<String, Value>, id: &str, parent: NodeId, parent_abs: Affine, depth: usize) -> Result<(), IoError> {
        let Some(s) = shapes.get(id) else {
            self.b.skip("missing shape");
            return Ok(());
        };
        if depth > MAX_DEPTH {
            self.b.skip("layers nested too deeply");
            return Ok(());
        }
        let kind = text(s, "type");
        let name = text(s, "name");
        let rect = &s["selrect"];
        let (width, height) = (num(rect, "width").max(0.0), num(rect, "height").max(0.0));
        let size = Size::new(width, height);
        // Shapes are placed in page coordinates: a box about its centre, turned by `transform`.
        let centre = Vec2::new(num(rect, "x") + width / 2.0, num(rect, "y") + height / 2.0);
        let m = &s["transform"];
        let linear = if m.is_object() { Affine::new([num(m, "a"), num(m, "b"), num(m, "c"), num(m, "d"), 0.0, 0.0]) } else { Affine::IDENTITY };
        let abs = Affine::translate(centre) * linear * Affine::translate((-width / 2.0, -height / 2.0));
        let to_parent = parent_abs.inverse();
        let local = to_parent * abs;
        if s.get("componentRoot") == Some(&Value::Bool(true)) {
            self.b.skip("component (copied as plain layers)");
        }
        let id = match kind {
            "frame" | "group" => {
                let frame = kind == "frame";
                let mut n = NewNode::new(if frame { NodeKind::Frame } else { NodeKind::Group }, name, if frame { size } else { Size::ZERO });
                let inner = if frame {
                    n.transform = local;
                    n.fills = self.fills(s);
                    n.strokes = self.strokes(s);
                    abs
                } else {
                    parent_abs
                };
                let id = self.b.add(parent, n)?;
                if let Some(node) = self.b.doc.get_mut(id) {
                    node.clips_content = frame && s["showContent"] != true;
                }
                for (i, child) in list(s, "shapes").iter().filter_map(Value::as_str).enumerate() {
                    self.shape(shapes, child, id, inner, depth + 1)?;
                    // A masked group's first shape is the mask.
                    if i == 0 && s["maskedGroup"] == true {
                        if let Some(mask) = self.b.doc.children(id).first().copied() {
                            if let Some(node) = self.b.doc.get_mut(mask) {
                                node.is_mask = true;
                            }
                        }
                    }
                }
                id
            }
            "rect" | "circle" | "image" => {
                let mut n = if kind == "circle" {
                    NewNode::new(NodeKind::Ellipse, name, size)
                } else {
                    let mut n = NewNode::new(NodeKind::RoundedRectangle, name, size);
                    let radius = |k| if s[k].is_null() { num(s, "rx") } else { num(s, k) }.max(0.0);
                    n.props = NodeProps::RoundedRect { radii: ["r1", "r2", "r3", "r4"].map(radius) };
                    n
                };
                n.transform = local;
                n.fills = if kind == "image" { self.image(text(&s["metadata"], "id")).into_iter().collect() } else { self.fills(s) };
                n.strokes = self.strokes(s);
                self.b.add(parent, n)?
            }
            "path" | "bool" => {
                let mut path = path_of(&s["content"]);
                path.apply_affine(to_parent);
                let (fills, strokes) = (self.fills(s), self.strokes(s));
                match self.b.vector(parent, name, path, fills, strokes)? {
                    Some(id) => id,
                    None => return Ok(()),
                }
            }
            "text" => match self.text(parent, s, size, local)? {
                Some(id) => id,
                None => return Ok(()),
            },
            _ => {
                self.b.skip("unsupported layer");
                return Ok(());
            }
        };
        let effects = Self::effects(s);
        let mode = BLENDS.iter().find(|b| b.0 == text(s, "blendMode")).map_or(BlendMode::Normal, |b| b.1);
        if let Some(n) = self.b.doc.get_mut(id) {
            n.opacity = opacity(s, "opacity") as f32;
            n.blend_mode = mode;
            n.visible = s["hidden"] != true;
            n.locked = s["blocked"] == true;
            n.effects = effects;
        }
        Ok(())
    }

    fn text(&mut self, parent: NodeId, s: &Value, size: Size, transform: Affine) -> Result<Option<NodeId>, IoError> {
        let paragraphs: Vec<&Value> = list(&s["content"], "children").iter().flat_map(|set| list(set, "children")).collect();
        let first = paragraphs.first().and_then(|p| list(p, "children").first()).unwrap_or(&Value::Null);
        let font = |leaf: &Value| {
            let size = num(leaf, "fontSize");
            let size = if size > 0.0 { size.clamp(rf_model::MIN_FONT_SIZE, rf_model::MAX_FONT_SIZE) } else { 14.0 };
            let family: String = text(leaf, "fontFamily").chars().take(rf_model::MAX_FAMILY_CHARS).collect();
            let weight = (num(leaf, "fontWeight") as u16).clamp(rf_model::MIN_FONT_WEIGHT, rf_model::MAX_FONT_WEIGHT);
            let weight = if leaf["fontWeight"].is_null() { rf_model::DEFAULT_FONT_WEIGHT } else { weight };
            (family, weight, leaf["fontStyle"] == "italic", size)
        };
        let base = font(first);
        let mut content = String::new();
        let mut runs: Vec<StyleRun> = Vec::new();
        let base_fills = self.fills(first);
        let base_ink = base_fills.first().and_then(Paint::solid_color);
        for (i, paragraph) in paragraphs.iter().enumerate() {
            if i > 0 {
                content.push('\n');
            }
            for leaf in list(paragraph, "children") {
                let start = content.len();
                content.push_str(text(leaf, "text"));
                let (family, weight, italic, size) = font(leaf);
                let ink = self.fills(leaf).first().and_then(Paint::solid_color);
                let style = RunStyle {
                    family: (family != base.0).then_some(family),
                    weight: (weight != base.1).then_some(weight),
                    italic: (italic != base.2).then_some(italic),
                    font_size: (size != base.3).then_some(size),
                    fill: ink.filter(|c| Some(*c) != base_ink),
                    ..RunStyle::default()
                };
                if content.len() > start && !style.is_empty() && runs.len() < rf_model::MAX_STYLE_RUNS {
                    match runs.last_mut() {
                        Some(r) if r.end == start && r.style == style => r.end = content.len(),
                        _ => runs.push(StyleRun { start, end: content.len(), style }),
                    }
                }
            }
        }
        let mut props = TextProps::new(content, base.3);
        (props.family, props.weight, props.italic, props.runs) = (base.0, base.1, base.2, runs);
        props.align = match paragraphs.first().map_or("", |p| text(p, "textAlign")) {
            "center" => TextAlign::Center,
            "right" => TextAlign::Right,
            "justify" => TextAlign::Justify,
            _ => TextAlign::Left,
        };
        props.auto_resize = match text(s, "growType") {
            "auto-width" => TextAutoResize::WidthAndHeight,
            "auto-height" => TextAutoResize::Height,
            _ => TextAutoResize::Fixed,
        };
        let fills = if base_fills.is_empty() { vec![Paint::Solid(Color { r: 0.0, g: 0.0, b: 0.0, a: 1.0 })] } else { base_fills };
        self.b.text(parent, text(s, "name"), props, transform, Some(size), fills)
    }
}

/// Path content: SVG path data, or a list of commands.
fn path_of(content: &Value) -> BezPath {
    if let Some(d) = content.as_str() {
        return BezPath::from_svg(d).unwrap_or_default();
    }
    let mut path = BezPath::new();
    for c in content.as_array().into_iter().flatten() {
        let p = &c["params"];
        let at = |x, y| Point::new(num(p, x), num(p, y));
        match text(c, "command") {
            "move-to" => path.move_to(at("x", "y")),
            "line-to" if !path.elements().is_empty() => path.line_to(at("x", "y")),
            "curve-to" if !path.elements().is_empty() => path.curve_to(at("c1x", "c1y"), at("c2x", "c2y"), at("x", "y")),
            "close-path" if !path.elements().is_empty() => path.close_path(),
            _ => {}
        }
    }
    path
}

/// The names of the archive's entries directly inside `dir` with the ".json" suffix.
fn entries(zip: &Zip, dir: &str) -> Vec<String> {
    let mut out: Vec<String> = zip
        .file_names()
        .filter_map(Result::ok)
        .filter(|n| n.strip_prefix(dir).and_then(|r| r.strip_suffix(".json")).is_some_and(|r| !r.contains('/')))
        .map(|n| n.to_string())
        .collect();
    out.sort();
    out
}

pub(crate) fn import(b: &mut Build, bytes: &[u8]) -> Result<(), IoError> {
    let mut r = Reader { b, zip: open_zip(bytes)?, budget: MAX_FOREIGN_BYTES, media: HashMap::new() };
    let manifest = r.json("manifest.json").map_err(|_| bad("not a .penpot file (no manifest)"))?;
    if manifest["version"].as_u64() != Some(1) {
        return Err(bad("this Penpot file uses the compressed layout, which rf cannot read"));
    }
    let page = r.b.page();
    let mut pages = Vec::new();
    for file in list(&manifest, "files") {
        let dir = format!("files/{}", text(file, "id"));
        for path in entries(&r.zip, &format!("{dir}/media/")) {
            let m = r.json(&path)?;
            r.media.insert(text(&m, "id").to_string(), (text(&m, "mediaId").to_string(), text(&m, "mtype").to_string()));
        }
        let mut found: Vec<(f64, String, Value)> = Vec::new();
        for path in entries(&r.zip, &format!("{dir}/pages/")) {
            let json = r.json(&path)?;
            found.push((num(&json, "index"), text(&json, "id").to_string(), json));
        }
        found.sort_by(|a, b| a.0.total_cmp(&b.0));
        for (_, id, _) in found {
            let mut shapes = HashMap::new();
            for path in entries(&r.zip, &format!("{dir}/pages/{id}/")) {
                let shape = r.json(&path)?;
                shapes.insert(text(&shape, "id").to_string(), shape);
            }
            let start = r.b.doc.children(page).len();
            let top: Vec<String> = shapes.get(ROOT).map_or_else(Vec::new, |s| list(s, "shapes").iter().filter_map(Value::as_str).map(str::to_string).collect());
            for child in top {
                if child != ROOT {
                    r.shape(&shapes, &child, page, Affine::IDENTITY, 0)?;
                }
            }
            pages.push(r.b.doc.children(page)[start..].to_vec());
        }
    }
    r.b.side_by_side(&pages);
    Ok(())
}

// ---- export ----

/// An exported `.penpot` archive.
#[derive(Debug)]
pub struct PenpotExport {
    pub bytes: Vec<u8>,
    /// One line per kind of content the file does not carry over; empty when it is complete.
    pub warnings: Vec<String>,
}

fn uuid(id: NodeId) -> String {
    format!("{:08x}-0000-4000-8000-{:012x}", id.session, u64::from(id.seq))
}

fn made_uuid(group: u16, n: usize) -> String {
    format!("00000000-{group:04x}-4000-9000-{n:012x}")
}

fn to_hex(c: Color) -> String {
    let b = |v: f32| (v.clamp(0.0, 1.0) * 255.0).round() as u8;
    format!("#{:02x}{:02x}{:02x}", b(c.r), b(c.g), b(c.b))
}

struct Writer<'a> {
    doc: &'a Document,
    zip: zip::ZipWriter<std::io::Cursor<Vec<u8>>>,
    /// Image -> (media id, width, height, MIME type).
    media: BTreeMap<ImageId, (String, u32, u32, &'static str)>,
    shadows: usize,
    warnings: BTreeMap<&'static str, usize>,
}

impl Writer<'_> {
    fn skip(&mut self, what: &'static str) {
        *self.warnings.entry(what).or_default() += 1;
    }

    fn put(&mut self, path: &str, data: &[u8]) -> Result<(), IoError> {
        let fail = |e: &dyn std::fmt::Display| IoError::Encode(e.to_string());
        self.zip.start_file(path, zip::write::SimpleFileOptions::default()).map_err(|e| fail(&e))?;
        self.zip.write_all(data).map_err(|e| fail(&e))
    }

    fn put_json(&mut self, path: &str, v: &Value) -> Result<(), IoError> {
        self.put(path, v.to_string().as_bytes())
    }

    /// The paint under Penpot's `prefix` keys.
    fn paint(&mut self, paint: &Paint, prefix: &str) -> Option<Map<String, Value>> {
        if !paint.visible() {
            return None;
        }
        let mut out = Map::new();
        let mut set = |k: &str, v: Value| out.insert(format!("{prefix}{k}"), v);
        match paint.base() {
            Paint::Solid(c) => {
                set("Color", json!(to_hex(*c)));
                set("Opacity", json!(c.a * paint.opacity()));
            }
            Paint::LinearGradient(g) | Paint::RadialGradient(g) => {
                let kind = if paint.kind() == PaintKind::Radial { "radial" } else { "linear" };
                let stops: Vec<Value> = g.stops.iter().map(|s| json!({"color": to_hex(s.color), "opacity": s.color.a, "offset": s.offset})).collect();
                set("ColorGradient", json!({"type": kind, "startX": g.start.x, "startY": g.start.y, "endX": g.end.x, "endY": g.end.y, "width": 1, "stops": stops}));
                set("Opacity", json!(paint.opacity()));
            }
            Paint::Image(i) => {
                let Some((id, w, h, mtype)) = self.media.get(&i.image) else { return None };
                set("Image", json!({"id": id, "width": w, "height": h, "mtype": mtype, "keepAspectRatio": true}));
                set("Opacity", json!(paint.opacity()));
            }
            Paint::AngularGradient(_) | Paint::Styled { .. } => {
                self.skip("angular gradient");
                return None;
            }
        }
        Some(out)
    }

    /// Fills and strokes, top first.
    fn paints(&mut self, fills: &[Paint], strokes: &[Stroke]) -> (Value, Value) {
        let fills: Vec<Value> = fills.iter().rev().filter_map(|p| self.paint(p, "fill").map(Value::Object)).collect();
        let strokes: Vec<Value> = strokes
            .iter()
            .rev()
            .filter_map(|s| {
                let mut out = self.paint(&s.paint, "stroke")?;
                let align = match s.align {
                    StrokeAlign::Inside => "inner",
                    StrokeAlign::Outside => "outer",
                    StrokeAlign::Center => "center",
                };
                out.insert("strokeWidth".into(), json!(s.width));
                out.insert("strokeAlignment".into(), json!(align));
                out.insert("strokeStyle".into(), json!(if s.dashes.is_empty() { "solid" } else { "dashed" }));
                Some(Value::Object(out))
            })
            .collect();
        (json!(fills), json!(strokes))
    }

    fn text(&mut self, n: &Node, t: &TextProps) -> Value {
        let (fills, _) = self.paints(&n.fills, &[]);
        let content = t.display_content();
        // Runs are byte ranges of the stored text: keep it when the case transform moves them.
        let content = if content.len() == t.content.len() { content } else { t.content.as_str().into() };
        let leaf = |range: std::ops::Range<usize>, style: Option<&RunStyle>| {
            let get = |f: fn(&RunStyle) -> Option<f64>| style.and_then(f);
            let family = style.and_then(|s| s.family.clone()).unwrap_or_else(|| t.family.clone());
            let family = if family.is_empty() { "sourcesanspro".into() } else { family };
            let italic = style.and_then(|s| s.italic).unwrap_or(t.italic);
            let fill = style.and_then(|s| s.fill).map(|c| json!([{"fillColor": to_hex(c), "fillOpacity": c.a}]));
            json!({
                "text": content.get(range).unwrap_or(""),
                "fontId": family.to_lowercase().replace(' ', ""),
                "fontFamily": family,
                "fontSize": get(|s| s.font_size).unwrap_or(t.font_size).to_string(),
                "fontWeight": style.and_then(|s| s.weight).unwrap_or(t.weight).to_string(),
                "fontStyle": if italic { "italic" } else { "normal" },
                "fills": fill.unwrap_or_else(|| fills.clone()),
            })
        };
        let align = match t.align {
            TextAlign::Left => "left",
            TextAlign::Center => "center",
            TextAlign::Right => "right",
            TextAlign::Justify => "justify",
        };
        let mut start = 0;
        let paragraphs: Vec<Value> = content
            .split('\n')
            .map(|line| {
                let end = start + line.len();
                let mut leaves = Vec::new();
                let mut at = start;
                for run in t.runs.iter().filter(|r| r.start < end && r.end > start) {
                    let (from, to) = (run.start.max(start), run.end.min(end));
                    if from > at {
                        leaves.push(leaf(at..from, None));
                    }
                    leaves.push(leaf(from..to, Some(&run.style)));
                    at = to;
                }
                if at < end || leaves.is_empty() {
                    leaves.push(leaf(at..end, None));
                }
                start = end + 1;
                json!({"type": "paragraph", "textAlign": align, "children": leaves})
            })
            .collect();
        json!({"type": "root", "children": [{"type": "paragraph-set", "children": paragraphs}]})
    }

    /// Writes `id` and its subtree; returns its Penpot id, or `None` when it is left out.
    fn shape(&mut self, dir: &str, id: NodeId, parent: &str, frame: &str, parent_abs: Affine) -> Result<Option<String>, IoError> {
        let Some(n) = self.doc.get(id).cloned() else { return Ok(None) };
        let me = uuid(id);
        let abs = parent_abs * n.transform;
        let mut size = n.size;
        let mut children = Vec::new();
        let container = matches!(n.kind, NodeKind::Frame | NodeKind::Group | NodeKind::Section);
        if container {
            let inner_frame = if n.kind == NodeKind::Group { frame } else { &me };
            for c in &n.children {
                children.extend(self.shape(dir, *c, &me, inner_frame, abs)?);
            }
        }
        if n.link.is_some() && n.origin.is_none() {
            self.skip("component link (written as a plain board)");
        }
        // The unturned box, its matrix about the centre, and its corners.
        let coeffs = abs.as_coeffs();
        let mut linear = Affine::new([coeffs[0], coeffs[1], coeffs[2], coeffs[3], 0.0, 0.0]);
        let mut centre = abs * Point::new(size.width / 2.0, size.height / 2.0);
        if n.kind == NodeKind::Group {
            // A group has no box of its own: it covers its children.
            let Some(b) = rf_scene::node_bounds(self.doc, id) else { return Ok(None) };
            (linear, centre, size) = (Affine::IDENTITY, b.center(), b.size());
            if children.is_empty() {
                return Ok(None);
            }
        }
        let rect = Rect::from_center_size(centre, size);
        let corners: Vec<Value> = [(rect.x0, rect.y0), (rect.x1, rect.y0), (rect.x1, rect.y1), (rect.x0, rect.y1)]
            .iter()
            .map(|&(x, y)| {
                let p = centre + (linear * (Point::new(x, y) - centre).to_point()).to_vec2();
                json!({"x": p.x, "y": p.y})
            })
            .collect();
        let matrix = |a: Affine| {
            let c = a.as_coeffs();
            json!({"a": c[0], "b": c[1], "c": c[2], "d": c[3], "e": c[4], "f": c[5]})
        };
        let inverse = if linear.determinant().abs() > 1e-9 { linear.inverse() } else { Affine::IDENTITY };
        let (fills, strokes) = self.paints(&n.fills, &n.strokes);
        let mut s = json!({
            "id": me, "name": n.name, "parentId": parent, "frameId": frame,
            "x": rect.x0, "y": rect.y0, "width": size.width, "height": size.height,
            "selrect": {"x": rect.x0, "y": rect.y0, "width": size.width, "height": size.height,
                        "x1": rect.x0, "y1": rect.y0, "x2": rect.x1, "y2": rect.y1},
            "points": corners, "transform": matrix(linear), "transformInverse": matrix(inverse),
            "rotation": linear.as_coeffs()[1].atan2(linear.as_coeffs()[0]).to_degrees(),
            "fills": fills, "strokes": strokes,
        });
        let kind = match &n.props {
            _ if matches!(n.kind, NodeKind::Frame | NodeKind::Section) => {
                s["shapes"] = json!(children);
                s["showContent"] = json!(!n.clips_content);
                "frame"
            }
            _ if n.kind == NodeKind::Group => {
                s["shapes"] = json!(children);
                if n.children.first().and_then(|c| self.doc.get(*c)).is_some_and(|c| c.is_mask) {
                    s["maskedGroup"] = json!(true);
                }
                "group"
            }
            NodeProps::RoundedRect { radii } => {
                for (key, r) in ["r1", "r2", "r3", "r4"].iter().zip(radii) {
                    s[*key] = json!(r);
                }
                "rect"
            }
            NodeProps::Ellipse => "circle",
            NodeProps::Text(t) => {
                s["content"] = self.text(&n, t);
                s["growType"] = json!(match t.auto_resize {
                    TextAutoResize::WidthAndHeight => "auto-width",
                    TextAutoResize::Height => "auto-height",
                    TextAutoResize::Fixed => "fixed",
                });
                "text"
            }
            _ => {
                let mut path = rf_model::local_path(&n);
                path.apply_affine(abs);
                s["content"] = json!(path.to_svg());
                // A path's box is that of its drawn points.
                s["transform"] = matrix(Affine::IDENTITY);
                s["transformInverse"] = matrix(Affine::IDENTITY);
                let b = path.bounding_box();
                s["rotation"] = json!(0);
                (s["x"], s["y"], s["width"], s["height"]) = (json!(b.x0), json!(b.y0), json!(b.width()), json!(b.height()));
                s["selrect"] = json!({"x": b.x0, "y": b.y0, "width": b.width(), "height": b.height(), "x1": b.x0, "y1": b.y0, "x2": b.x1, "y2": b.y1});
                s["points"] = json!([{"x": b.x0, "y": b.y0}, {"x": b.x1, "y": b.y0}, {"x": b.x1, "y": b.y1}, {"x": b.x0, "y": b.y1}]);
                "path"
            }
        };
        s["type"] = json!(kind);
        if n.is_mask && !self.doc.get(n.parent.unwrap_or(id)).is_some_and(|p| p.kind == NodeKind::Group && p.children.first() == Some(&id)) {
            self.skip("mask outside a group's first layer");
        }
        s["opacity"] = json!(n.opacity);
        if let Some(b) = BLENDS.iter().find(|b| b.1 == n.blend_mode && n.blend_mode != BlendMode::Normal) {
            s["blendMode"] = json!(b.0);
        }
        if !n.visible {
            s["hidden"] = json!(true);
        }
        if n.locked {
            s["blocked"] = json!(true);
        }
        let mut shadows = Vec::new();
        for e in &n.effects {
            match *e {
                Effect::DropShadow { color, offset, blur, spread, visible, .. } | Effect::InnerShadow { color, offset, blur, spread, visible } => {
                    self.shadows += 1;
                    let style = if matches!(e, Effect::InnerShadow { .. }) { "inner-shadow" } else { "drop-shadow" };
                    shadows.push(json!({"id": made_uuid(2, self.shadows), "style": style, "offsetX": offset.x, "offsetY": offset.y,
                        "blur": blur, "spread": spread, "hidden": !visible, "color": {"color": to_hex(color), "opacity": color.a}}));
                }
                Effect::LayerBlur { radius, visible } => {
                    self.shadows += 1;
                    s["blur"] = json!({"id": made_uuid(2, self.shadows), "type": "layer-blur", "value": radius, "hidden": !visible});
                }
                Effect::BackgroundBlur { .. } => self.skip("background blur"),
            }
        }
        if !shadows.is_empty() {
            s["shadow"] = json!(shadows);
        }
        self.put_json(&format!("{dir}/{me}.json"), &s)?;
        Ok(Some(me))
    }
}

/// Every page of `doc` as a Penpot file called `name`.
pub fn export_penpot(doc: &Document, name: &str) -> Result<PenpotExport, IoError> {
    let file = made_uuid(1, 1);
    let dir = format!("files/{file}");
    let zip = zip::ZipWriter::new(std::io::Cursor::new(Vec::new()));
    let mut w = Writer { doc, zip, media: BTreeMap::new(), shadows: 0, warnings: BTreeMap::new() };
    let used: std::collections::BTreeSet<&ImageId> =
        doc.pages().iter().flat_map(|p| subtree(doc, *p)).filter_map(|id| doc.get(id)).flat_map(Node::image_refs).collect();
    for (i, image) in used.into_iter().enumerate() {
        let Some(blob) = doc.image(image) else { continue };
        let (media, object) = (made_uuid(3, i), made_uuid(4, i));
        let mtype = blob.format.mime();
        let ext = if mtype == "image/jpeg" { "jpg" } else { mtype.rsplit('/').next().unwrap_or("png") };
        w.put_json(
            &format!("{dir}/media/{media}.json"),
            &json!({"id": media, "name": format!("image {}", i + 1), "width": blob.width, "height": blob.height, "mtype": mtype, "mediaId": object, "isLocal": true}),
        )?;
        w.put_json(&format!("objects/{object}.json"), &json!({"id": object, "size": blob.bytes.len(), "contentType": mtype, "bucket": "file-media-object"}))?;
        w.put(&format!("objects/{object}.{ext}"), &blob.bytes)?;
        w.media.insert(image.clone(), (media, blob.width, blob.height, mtype));
    }
    for (index, page) in doc.pages().into_iter().enumerate() {
        let id = uuid(page);
        let node = doc.get(page).ok_or_else(|| bad("missing page"))?;
        let pages = format!("{dir}/pages/{id}");
        let mut top = Vec::new();
        for c in &node.children {
            top.extend(w.shape(&pages, *c, ROOT, ROOT, Affine::IDENTITY)?);
        }
        let background = to_hex(node.page_background());
        w.put_json(&format!("{pages}.json"), &json!({"id": id, "name": node.name, "index": index, "background": background}))?;
        let unit = json!({"x": 0, "y": 0, "width": 0.01, "height": 0.01, "x1": 0, "y1": 0, "x2": 0.01, "y2": 0.01});
        let identity = json!({"a": 1, "b": 0, "c": 0, "d": 1, "e": 0, "f": 0});
        let root = json!({"id": ROOT, "name": "Root Frame", "type": "frame", "parentId": ROOT, "frameId": ROOT,
            "x": 0, "y": 0, "width": 0.01, "height": 0.01, "selrect": unit,
            "points": [{"x": 0, "y": 0}, {"x": 0.01, "y": 0}, {"x": 0.01, "y": 0.01}, {"x": 0, "y": 0.01}],
            "transform": identity, "transformInverse": identity, "fills": [], "strokes": [], "shapes": top});
        w.put_json(&format!("{pages}/{ROOT}.json"), &root)?;
    }
    let features = json!(["components/v2"]);
    w.put_json(&format!("{dir}.json"), &json!({"id": file, "name": name, "features": features, "isShared": false, "version": 0, "revn": 0}))?;
    w.put_json(
        "manifest.json",
        &json!({"type": "penpot/export-files", "version": 1, "generatedBy": "rf", "files": [{"id": file, "name": name, "features": features}], "relations": []}),
    )?;
    let warnings = w.warnings.iter().map(|(k, v)| format!("{k} ({v})")).collect();
    let bytes = w.zip.finish().map_err(|e| IoError::Encode(e.to_string()))?.into_inner();
    Ok(PenpotExport { bytes, warnings })
}

fn subtree(doc: &Document, id: NodeId) -> Vec<NodeId> {
    std::iter::once(id).chain(doc.children(id).iter().flat_map(|c| subtree(doc, *c))).collect()
}
