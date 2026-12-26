//! Sketch import (`.sketch`: a zip of JSON, format published by Sketch): pages, artboards,
//! groups, shapes, text, bitmaps, fills, borders, shadows, blurs and symbols. Pages are laid
//! side by side; artboards become frames, symbol masters main components and their instances
//! instances (with text overrides). Instances of library symbols are copied as plain frames.

use std::collections::{HashMap, HashSet};

use kurbo::{Affine, BezPath, Point, Size, Vec2};
use rf_model::{
    BlendMode, Color, ComponentLink, Effect, Gradient, GradientStop, ImageScaleMode, NewNode, Node, NodeId, NodeKind, NodeProps,
    OverrideField, Paint, PaintKind, RunStyle, Stroke, StrokeAlign, StrokeCap, StrokeJoin, StyleRun, TextAlign, TextAutoResize,
    TextProps, TextVerticalAlign, MAX_EFFECTS, MAX_PAINTS,
};
use serde_json::Value;

use crate::foreign::{open_zip, zip_entry, Build, Zip, MAX_FOREIGN_BYTES};
use crate::{bad, IoError};

/// Deepest group or symbol nesting read.
const MAX_DEPTH: usize = 64;

fn num(v: &Value, key: &str) -> f64 {
    v[key].as_f64().filter(|n| n.is_finite()).unwrap_or(0.0)
}

fn flag(v: &Value, key: &str) -> bool {
    v[key].as_bool().unwrap_or(false)
}

fn text<'a>(v: &'a Value, key: &str) -> &'a str {
    v[key].as_str().unwrap_or("")
}

fn list<'a>(v: &'a Value, key: &str) -> &'a [Value] {
    v[key].as_array().map_or(&[], Vec::as_slice)
}

/// The enabled entries of a style list.
fn enabled<'a>(style: &'a Value, key: &str) -> impl Iterator<Item = &'a Value> {
    list(style, key).iter().filter(|f| f["isEnabled"].as_bool().unwrap_or(true))
}

/// "{0.5, 1}".
fn point(v: &Value) -> Point {
    let mut it = v.as_str().unwrap_or("").trim_matches(['{', '}']).split(',').map(|s| s.trim().parse().ok().filter(|n: &f64| n.is_finite()).unwrap_or(0.0));
    Point::new(it.next().unwrap_or(0.0), it.next().unwrap_or(0.0))
}

fn color(v: &Value) -> Color {
    let f = |k| v[k].as_f64().map_or(0.0, |n| n.clamp(0.0, 1.0) as f32);
    Color { r: f("red"), g: f("green"), b: f("blue"), a: f("alpha") }
}

fn blend(v: &Value) -> BlendMode {
    use BlendMode as B;
    const MODES: [BlendMode; 16] = [
        B::Normal, B::Darken, B::Multiply, B::ColorBurn, B::Lighten, B::Screen, B::ColorDodge, B::Overlay, B::SoftLight, B::HardLight,
        B::Difference, B::Exclusion, B::Hue, B::Saturation, B::Color, B::Luminosity,
    ];
    MODES.get(v.as_u64().unwrap_or(0) as usize).copied().unwrap_or(B::Normal)
}

/// "HelveticaNeue-BoldItalic" -> ("Helvetica Neue", 700, true).
pub(crate) fn font_name(name: &str) -> (String, u16, bool) {
    let (family, style) = name.split_once('-').unwrap_or((name, ""));
    let mut spaced = String::new();
    let mut lower = false;
    for c in family.chars() {
        if c.is_uppercase() && lower {
            spaced.push(' ');
        }
        lower = c.is_lowercase();
        spaced.push(c);
    }
    let s = style.to_ascii_lowercase();
    let weight = [
        ("thin", 100), ("extralight", 200), ("ultralight", 200), ("semibold", 600), ("demibold", 600), ("extrabold", 800),
        ("ultrabold", 800), ("light", 300), ("medium", 500), ("bold", 700), ("black", 900), ("heavy", 900),
    ]
    .iter()
    .find(|w| s.contains(w.0))
    .map_or(400, |w| w.1);
    (spaced.chars().take(rf_model::MAX_FAMILY_CHARS).collect(), weight, s.contains("italic") || s.contains("oblique"))
}

/// A symbol instance waiting for every master to be read.
struct Instance {
    node: NodeId,
    json: Value,
}

struct Converter<'a, 'b, 'z> {
    b: &'b mut Build<'a>,
    zip: Zip<'z>,
    budget: usize,
    /// symbolID -> the converted main component.
    masters: HashMap<String, NodeId>,
    /// symbolID -> a library symbol's master JSON.
    foreign: HashMap<String, Value>,
    /// Sketch object id -> the node it became (masters' layers).
    ids: HashMap<NodeId, String>,
    instances: Vec<Instance>,
    /// Masters whose own instances have been filled in.
    ready: HashSet<NodeId>,
}

impl Converter<'_, '_, '_> {
    fn json(&mut self, path: &str) -> Result<Value, IoError> {
        let data = zip_entry(&mut self.zip, path, &mut self.budget).ok_or_else(|| bad(format!("missing {path}")))?;
        serde_json::from_slice(&data).map_err(|e| bad(format!("{path}: {e}")))
    }

    fn image(&mut self, reference: &Value, mode: ImageScaleMode) -> Option<Paint> {
        let path = text(reference, "_ref");
        let data = zip_entry(&mut self.zip, path, &mut self.budget)
            .or_else(|| zip_entry(&mut self.zip, &format!("{path}.png"), &mut self.budget));
        match data {
            Some(data) => self.b.image_paint(&data, mode),
            None => {
                self.b.skip("missing image");
                None
            }
        }
    }

    /// A fill or border colour source.
    fn paint(&mut self, f: &Value) -> Option<Paint> {
        let opacity = f["contextSettings"]["opacity"].as_f64().map_or(1.0, |v| v.clamp(0.0, 1.0) as f32);
        let paint = match f["fillType"].as_u64().unwrap_or(0) {
            1 => {
                let g = &f["gradient"];
                let mut stops: Vec<GradientStop> = list(g, "stops")
                    .iter()
                    .take(rf_model::MAX_GRADIENT_STOPS)
                    .map(|s| GradientStop::new(num(s, "position").clamp(0.0, 1.0) as f32, color(&s["color"])))
                    .collect();
                if stops.len() < 2 {
                    return None;
                }
                stops.sort_by(|a, b| a.offset.total_cmp(&b.offset));
                let kind = match g["gradientType"].as_u64().unwrap_or(0) {
                    1 => PaintKind::Radial,
                    2 => PaintKind::Angular,
                    _ => PaintKind::Linear,
                };
                let mut grad = Gradient::new(kind, stops);
                if kind != PaintKind::Angular {
                    (grad.start, grad.end) = (point(&g["from"]), point(&g["to"]));
                }
                Paint::from_gradient(kind, grad)
            }
            4 => {
                let tiled = f["patternFillType"].as_u64() == Some(0);
                self.image(&f["image"], if tiled { ImageScaleMode::Tile } else { ImageScaleMode::Fill })?
            }
            5 => {
                self.b.skip("noise fill");
                return None;
            }
            _ => Paint::Solid(color(&f["color"])),
        };
        let paint = paint.with_style(opacity, true);
        paint.is_valid().then_some(paint)
    }

    fn fills(&mut self, style: &Value) -> Vec<Paint> {
        let list: Vec<&Value> = enabled(style, "fills").take(MAX_PAINTS).collect();
        list.into_iter().filter_map(|f| self.paint(f)).collect()
    }

    fn strokes(&mut self, style: &Value) -> Vec<Stroke> {
        let options = &style["borderOptions"];
        let borders: Vec<&Value> = enabled(style, "borders").take(MAX_PAINTS).collect();
        borders
            .into_iter()
            .filter_map(|b| {
                let width = num(b, "thickness").clamp(0.0, rf_model::MAX_STROKE_LENGTH);
                let mut s = Stroke::new(self.paint(b)?, width);
                s.align = match b["position"].as_u64() {
                    Some(1) => StrokeAlign::Inside,
                    Some(2) => StrokeAlign::Outside,
                    _ => StrokeAlign::Center,
                };
                s.cap = match options["lineCapStyle"].as_u64() {
                    Some(1) => StrokeCap::Round,
                    Some(2) => StrokeCap::Square,
                    _ => StrokeCap::Butt,
                };
                s.join = match options["lineJoinStyle"].as_u64() {
                    Some(1) => StrokeJoin::Round,
                    Some(2) => StrokeJoin::Bevel,
                    _ => StrokeJoin::Miter,
                };
                let dashes: Vec<f64> = list(options, "dashPattern").iter().filter_map(Value::as_f64).collect();
                if rf_model::valid_dashes(&dashes) {
                    s.dashes = dashes;
                }
                Some(s)
            })
            .collect()
    }

    fn effects(&mut self, style: &Value) -> Vec<Effect> {
        let mut out = Vec::new();
        for (key, inner) in [("shadows", false), ("innerShadows", true)] {
            for s in enabled(style, key) {
                let color = color(&s["color"]);
                let offset = Vec2::new(num(s, "offsetX"), num(s, "offsetY"));
                let (blur, spread) = (num(s, "blurRadius").clamp(0.0, rf_model::MAX_EFFECT_BLUR), num(s, "spread"));
                out.push(if inner {
                    Effect::InnerShadow { color, offset, blur, spread, visible: true }
                } else {
                    Effect::DropShadow { color, offset, blur, spread, visible: true, show_behind: false }
                });
            }
        }
        let blur = &style["blur"];
        if flag(blur, "isEnabled") {
            let radius = num(blur, "radius").clamp(0.0, rf_model::MAX_EFFECT_BLUR);
            match blur["type"].as_u64().unwrap_or(0) {
                0 => out.push(Effect::LayerBlur { radius, visible: true }),
                3 => out.push(Effect::BackgroundBlur { radius, visible: true }),
                _ => self.b.skip("motion or zoom blur"),
            }
        }
        out.retain(Effect::is_valid);
        out.truncate(MAX_EFFECTS);
        out
    }

    /// Everything common to a layer: visibility, lock, mask, opacity, blend, effects.
    fn appearance(&mut self, id: NodeId, layer: &Value) {
        let style = &layer["style"];
        let effects = self.effects(style);
        let context = &style["contextSettings"];
        let Some(n) = self.b.doc.get_mut(id) else { return };
        n.visible = layer["isVisible"].as_bool().unwrap_or(true);
        n.locked = flag(layer, "isLocked");
        n.is_mask = flag(layer, "hasClippingMask");
        n.opacity = context["opacity"].as_f64().map_or(1.0, |v| v.clamp(0.0, 1.0) as f32);
        n.blend_mode = blend(&context["blendMode"]);
        n.effects = effects;
    }

    fn layers(&mut self, parent: NodeId, layers: &[Value], depth: usize) -> Result<(), IoError> {
        for layer in layers {
            self.layer(parent, layer, depth)?;
        }
        Ok(())
    }

    fn layer(&mut self, parent: NodeId, layer: &Value, depth: usize) -> Result<(), IoError> {
        if depth > MAX_DEPTH {
            self.b.skip("layers nested too deeply");
            return Ok(());
        }
        let class = text(layer, "_class");
        let name = text(layer, "name");
        let (size, transform) = frame(layer);
        let style = &layer["style"];
        let id = match class {
            "group" => {
                let mut n = NewNode::new(NodeKind::Group, name, Size::ZERO);
                n.transform = transform;
                let id = self.b.add(parent, n)?;
                self.layers(id, list(layer, "layers"), depth + 1)?;
                id
            }
            "artboard" | "symbolMaster" => {
                let mut n = NewNode::new(NodeKind::Frame, name, size);
                n.transform = transform;
                if flag(layer, "hasBackgroundColor") {
                    n.fills = vec![Paint::Solid(color(&layer["backgroundColor"]))];
                } else if class == "artboard" {
                    n.fills = vec![Paint::Solid(Color { r: 1.0, g: 1.0, b: 1.0, a: 1.0 })];
                }
                let id = self.b.add(parent, n)?;
                if class == "symbolMaster" {
                    if let Some(node) = self.b.doc.get_mut(id) {
                        node.link = Some(ComponentLink::Main);
                    }
                    self.masters.insert(text(layer, "symbolID").to_string(), id);
                }
                self.layers(id, list(layer, "layers"), depth + 1)?;
                id
            }
            "symbolInstance" => {
                let mut n = NewNode::new(NodeKind::Frame, name, size);
                n.transform = transform;
                let id = self.b.add(parent, n)?;
                self.instances.push(Instance { node: id, json: layer.clone() });
                id
            }
            "rectangle" | "oval" | "star" | "polygon" | "triangle" | "shapePath" => {
                let fills = self.fills(style);
                let strokes = self.strokes(style);
                let mut n = match (class, radii(layer)) {
                    ("rectangle", Some(radii)) => {
                        let mut n = NewNode::new(NodeKind::RoundedRectangle, name, size);
                        n.props = NodeProps::RoundedRect { radii };
                        n
                    }
                    ("oval", _) if smooth_oval(layer) => NewNode::new(NodeKind::Ellipse, name, size),
                    _ => {
                        let mut n = NewNode::new(NodeKind::Vector, name, size);
                        n.props = NodeProps::Vector { path: shape_path(layer, size) };
                        n
                    }
                };
                n.transform = transform;
                (n.fills, n.strokes) = (fills, strokes);
                self.b.add(parent, n)?
            }
            "shapeGroup" => {
                let mut path = BezPath::new();
                self.compound(layer, Affine::IDENTITY, &mut path, depth);
                let mut n = NewNode::new(NodeKind::Vector, name, size);
                n.transform = transform;
                n.props = NodeProps::Vector { path };
                n.fills = self.fills(style);
                n.strokes = self.strokes(style);
                self.b.add(parent, n)?
            }
            "bitmap" => {
                let mut n = NewNode::new(NodeKind::RoundedRectangle, name, size);
                n.transform = transform;
                n.fills = self.image(&layer["image"], ImageScaleMode::Fill).into_iter().collect();
                self.b.add(parent, n)?
            }
            "text" => match self.text(parent, layer, size, transform)? {
                Some(id) => id,
                None => return Ok(()),
            },
            "slice" | "MSImmutableHotspotLayer" => return Ok(()),
            _ => {
                self.b.skip("unsupported layer");
                return Ok(());
            }
        };
        self.ids.insert(id, text(layer, "do_objectID").to_string());
        self.appearance(id, layer);
        Ok(())
    }

    /// The outlines of a shape group's shapes, in the group's coordinates.
    fn compound(&mut self, group: &Value, at: Affine, out: &mut BezPath, depth: usize) {
        for (i, layer) in list(group, "layers").iter().enumerate() {
            let (size, transform) = frame(layer);
            // -1 none, 0 union, 1 subtract, 2 intersect, 3 difference.
            let op = layer["booleanOperation"].as_i64().unwrap_or(-1);
            if i > 0 && op > 1 {
                self.b.skip("boolean intersect or difference (drawn as union)");
            }
            if text(layer, "_class") == "shapeGroup" && depth < MAX_DEPTH {
                self.compound(layer, at * transform, out, depth + 1);
                continue;
            }
            let mut path = shape_path(layer, size);
            path.apply_affine(at * transform);
            // Opposite winding cuts a hole under the non-zero rule.
            if i > 0 && op == 1 {
                path = path.reverse_subpaths();
            }
            out.extend(path);
        }
    }

    fn text(&mut self, parent: NodeId, layer: &Value, size: Size, transform: Affine) -> Result<Option<NodeId>, IoError> {
        let attributed = &layer["attributedString"];
        let content = text(attributed, "string");
        let spans = list(attributed, "attributes");
        let base_attrs = spans.first().map_or(&Value::Null, |s| &s["attributes"]);
        let font = |a: &Value| {
            let d = &a["MSAttributedStringFontAttribute"]["attributes"];
            let (family, weight, italic) = font_name(text(d, "name"));
            (family, weight, italic, d["size"].as_f64().unwrap_or(14.0).clamp(rf_model::MIN_FONT_SIZE, rf_model::MAX_FONT_SIZE))
        };
        let ink = |a: &Value| match &a["MSAttributedStringColorAttribute"] {
            Value::Null => Color { r: 0.0, g: 0.0, b: 0.0, a: 1.0 },
            c => color(c),
        };
        let (family, weight, italic, font_size) = font(base_attrs);
        let mut props = TextProps::new(content.chars().take(rf_model::MAX_TEXT_CHARS).collect::<String>(), font_size);
        (props.family, props.weight, props.italic) = (family.clone(), weight, italic);
        props.letter_spacing = (num(base_attrs, "kerning") as f32).clamp(-rf_model::MAX_SPACING, rf_model::MAX_SPACING);
        props.underline = base_attrs["underlineStyle"].as_u64().unwrap_or(0) > 0;
        props.strikethrough = base_attrs["strikethroughStyle"].as_u64().unwrap_or(0) > 0;
        let paragraph = &base_attrs["paragraphStyle"];
        props.align = match paragraph["alignment"].as_u64() {
            Some(1) => TextAlign::Right,
            Some(2) => TextAlign::Center,
            Some(3) => TextAlign::Justify,
            _ => TextAlign::Left,
        };
        let line = num(paragraph, "maximumLineHeight") as f32;
        if line > 0.0 && line <= rf_model::MAX_LINE_HEIGHT_PX {
            props.line_height = rf_model::LineHeight::Px(line);
        }
        props.vertical_align = match layer["style"]["textStyle"]["verticalAlignment"].as_u64() {
            Some(1) => TextVerticalAlign::Middle,
            Some(2) => TextVerticalAlign::Bottom,
            _ => TextVerticalAlign::Top,
        };
        props.auto_resize = match layer["textBehaviour"].as_u64() {
            Some(1) => TextAutoResize::Height,
            Some(2) => TextAutoResize::Fixed,
            _ => TextAutoResize::WidthAndHeight,
        };
        // Sketch counts UTF-16 units; rf counts bytes.
        let mut at = Vec::new();
        for (byte, c) in props.content.char_indices() {
            at.extend(std::iter::repeat_n(byte, c.len_utf16()));
        }
        at.push(props.content.len());
        let mut runs: Vec<StyleRun> = Vec::new();
        let base_ink = ink(base_attrs);
        for span in spans.iter().skip(1).take(rf_model::MAX_STYLE_RUNS) {
            let a = &span["attributes"];
            let from = (num(span, "location").max(0.0) as usize).min(at.len() - 1);
            let to = (from.saturating_add(num(span, "length").max(0.0) as usize)).min(at.len() - 1);
            let (start, end) = (at[from], at[to]);
            let (f, w, i, s) = font(a);
            let c = ink(a);
            let style = RunStyle {
                family: (f != family).then_some(f),
                weight: (w != weight).then_some(w),
                italic: (i != italic).then_some(i),
                font_size: (s != font_size).then_some(s),
                fill: (c != base_ink).then_some(c),
                ..RunStyle::default()
            };
            if start >= end || style.is_empty() || runs.last().is_some_and(|r| r.end > start) {
                continue;
            }
            match runs.last_mut() {
                Some(r) if r.end == start && r.style == style => r.end = end,
                _ => runs.push(StyleRun { start, end, style }),
            }
        }
        props.runs = runs;
        let mut fills = self.fills(&layer["style"]);
        if fills.is_empty() {
            fills = vec![Paint::Solid(base_ink)];
        }
        self.b.text(parent, text(layer, "name"), props, transform, Some(size), fills)
    }

    /// Fills in instance `k` (and first any instance inside its master).
    fn instance(&mut self, k: usize, done: &mut Vec<bool>, depth: usize) -> Result<(), IoError> {
        if std::mem::replace(&mut done[k], true) {
            return Ok(());
        }
        let (node, json) = (self.instances[k].node, self.instances[k].json.clone());
        let symbol = text(&json, "symbolID");
        if let Some(&main) = self.masters.get(symbol) {
            if depth > MAX_DEPTH || self.within(node, main) {
                self.b.skip("symbol that contains itself");
                return Ok(());
            }
            if self.ready.insert(main) {
                let inside: Vec<usize> = (0..self.instances.len()).filter(|&i| self.within(self.instances[i].node, main)).collect();
                for i in inside {
                    self.instance(i, done, depth + 1)?;
                }
            }
            self.link(node, main, &json)?;
        } else if let Some(master) = self.foreign.get(symbol).cloned() {
            self.b.skip("library symbol instance (copied as a frame)");
            if depth > 8 {
                return Ok(());
            }
            let first = self.instances.len();
            self.layers(node, list(&master, "layers"), 1)?;
            done.resize(self.instances.len(), false);
            for i in first..self.instances.len() {
                self.instance(i, done, depth + 1)?;
            }
        } else {
            self.b.skip("instance of a missing symbol");
        }
        Ok(())
    }

    fn within(&self, mut id: NodeId, ancestor: NodeId) -> bool {
        loop {
            if id == ancestor {
                return true;
            }
            match self.b.doc.get(id).and_then(|n| n.parent) {
                Some(p) => id = p,
                None => return false,
            }
        }
    }

    /// Makes `node` an instance of `main`: its layers mirror the main's.
    fn link(&mut self, node: NodeId, main: NodeId, json: &Value) -> Result<(), IoError> {
        let Some(source) = self.b.doc.get(main).cloned() else { return Ok(()) };
        for child in source.children.clone() {
            self.mirror(node, child)?;
        }
        let Some(n) = self.b.doc.get_mut(node) else { return Ok(()) };
        n.link = Some(ComponentLink::Instance { main });
        n.clips_content = source.clips_content;
        n.fills = source.fills.clone();
        let mut overrides = Vec::new();
        for (field, differs) in [
            (OverrideField::Effects, n.effects != source.effects),
            (OverrideField::Opacity, n.opacity != source.opacity),
            (OverrideField::Blend, n.blend_mode != source.blend_mode),
            (OverrideField::Size, n.size != source.size),
        ] {
            if differs {
                overrides.push(field);
            }
        }
        n.overrides = overrides;
        for value in list(json, "overrideValues") {
            // "<layer id>_stringValue"; deeper paths and other kinds are not applied.
            let target = text(value, "overrideName").strip_suffix("_stringValue");
            let found = target.and_then(|t| self.find_origin(node, t));
            let applied = found.zip(value["value"].as_str()).is_some_and(|(id, s)| {
                let Some(n) = self.b.doc.get_mut(id) else { return false };
                let NodeProps::Text(p) = &mut n.props else { return false };
                p.content = s.chars().take(rf_model::MAX_TEXT_CHARS).collect();
                p.runs.clear();
                if !n.overrides.contains(&OverrideField::Text) {
                    n.overrides.insert(0, OverrideField::Text);
                }
                true
            });
            if !applied {
                self.b.skip("symbol override");
            }
        }
        Ok(())
    }

    /// The layer under `root` mirroring the master layer with Sketch id `object`.
    fn find_origin(&self, root: NodeId, object: &str) -> Option<NodeId> {
        self.b.doc.children(root).iter().find_map(|&c| {
            let origin = self.b.doc.get(c)?.origin?;
            if self.ids.get(&origin).is_some_and(|o| o == object) {
                Some(c)
            } else {
                self.find_origin(c, object)
            }
        })
    }

    /// Copies main-component layer `source` (and its subtree) under `parent`.
    fn mirror(&mut self, parent: NodeId, source: NodeId) -> Result<(), IoError> {
        let Some(src) = self.b.doc.get(source).cloned() else { return Ok(()) };
        let id = self.b.add(parent, NewNode::new(src.kind, src.name.clone(), src.size))?;
        if let Some(n) = self.b.doc.get_mut(id) {
            let parent = n.parent;
            *n = Node { id, parent, children: Vec::new(), origin: Some(source), overrides: Vec::new(), ..src.clone() };
            if n.link == Some(ComponentLink::Main) {
                n.link = None;
            }
        }
        for child in src.children {
            self.mirror(id, child)?;
        }
        Ok(())
    }
}

/// The layer's size and its transform into the parent.
fn frame(layer: &Value) -> (Size, Affine) {
    let f = &layer["frame"];
    let size = Size::new(num(f, "width").max(0.0), num(f, "height").max(0.0));
    let half = Vec2::new(size.width, size.height) * 0.5;
    let origin = Vec2::new(num(f, "x"), num(f, "y"));
    let sign = |k| if flag(layer, k) { -1.0 } else { 1.0 };
    let (sx, sy, turn) = (sign("isFlippedHorizontal"), sign("isFlippedVertical"), num(layer, "rotation"));
    if sx == 1.0 && sy == 1.0 && turn == 0.0 {
        return (size, Affine::translate(origin));
    }
    // About the centre; Sketch measures angles anticlockwise.
    let t = Affine::translate(origin + half) * Affine::rotate(-turn.to_radians()) * Affine::scale_non_uniform(sx, sy) * Affine::translate(-half);
    (size, t)
}

/// Corner radii (tl, tr, br, bl) of a rectangle whose four points are still its corners.
fn radii(layer: &Value) -> Option<[f64; 4]> {
    let points = list(layer, "points");
    let fixed = num(layer, "fixedRadius").max(0.0);
    if points.is_empty() {
        return Some([fixed; 4]);
    }
    let corners = [(0.0, 0.0), (1.0, 0.0), (1.0, 1.0), (0.0, 1.0)];
    let plain = points.len() == 4
        && points.iter().zip(corners).all(|(p, c)| point(&p["point"]) == Point::new(c.0, c.1) && !flag(p, "hasCurveFrom") && !flag(p, "hasCurveTo"));
    plain.then(|| std::array::from_fn(|i| num(&points[i], "cornerRadius").max(0.0)))
}

/// An oval nobody has reshaped: four smooth points at the middles of the sides.
fn smooth_oval(layer: &Value) -> bool {
    let points = list(layer, "points");
    points.is_empty()
        || points.len() == 4
            && points.iter().all(|p| {
                let q = point(&p["point"]);
                flag(p, "hasCurveFrom") && flag(p, "hasCurveTo") && ((q.x - 0.5).abs() < 1e-3 || (q.y - 0.5).abs() < 1e-3)
            })
}

/// The outline of a shape from its curve points (unit coordinates of its frame).
fn shape_path(layer: &Value, size: Size) -> BezPath {
    let scale = |p: Point| Point::new(p.x * size.width, p.y * size.height);
    let points = list(layer, "points");
    let mut path = BezPath::new();
    let Some(first) = points.first() else { return path };
    path.move_to(scale(point(&first["point"])));
    let segment = |path: &mut BezPath, a: &Value, b: &Value| {
        let (from, to) = (flag(a, "hasCurveFrom"), flag(b, "hasCurveTo"));
        let end = scale(point(&b["point"]));
        if from || to {
            let c1 = scale(point(if from { &a["curveFrom"] } else { &a["point"] }));
            let c2 = scale(point(if to { &b["curveTo"] } else { &b["point"] }));
            path.curve_to(c1, c2, end);
        } else {
            path.line_to(end);
        }
    };
    for w in points.windows(2) {
        segment(&mut path, &w[0], &w[1]);
    }
    if layer["isClosed"].as_bool().unwrap_or(true) && points.len() > 1 {
        segment(&mut path, &points[points.len() - 1], first);
        path.close_path();
    }
    path
}

pub(crate) fn import(b: &mut Build, bytes: &[u8]) -> Result<(), IoError> {
    let mut c = Converter {
        b,
        zip: open_zip(bytes)?,
        budget: MAX_FOREIGN_BYTES,
        masters: HashMap::new(),
        foreign: HashMap::new(),
        ids: HashMap::new(),
        instances: Vec::new(),
        ready: HashSet::new(),
    };
    let document = c.json("document.json")?;
    for f in list(&document, "foreignSymbols") {
        let master = &f["symbolMaster"];
        c.foreign.insert(text(master, "symbolID").to_string(), master.clone());
    }
    let page = c.b.page();
    let mut pages = Vec::new();
    for reference in list(&document, "pages") {
        let json = c.json(&format!("{}.json", text(reference, "_ref")))?;
        let start = c.b.doc.children(page).len();
        c.layers(page, list(&json, "layers"), 0)?;
        pages.push(c.b.doc.children(page)[start..].to_vec());
    }
    let mut done = vec![false; c.instances.len()];
    for k in 0..c.instances.len() {
        c.instance(k, &mut done, 0)?;
    }
    c.b.side_by_side(&pages);
    Ok(())
}
