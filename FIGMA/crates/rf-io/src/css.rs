//! CSS for one node (wave 5: Inspect, Copy as CSS, code export): size and position, flexbox
//! for auto layout, backgrounds from fills, borders and outlines from strokes, corner radii,
//! opacity, blend mode, shadows and blurs, rotation, typography. Lengths in px, or rem.
//!
//! A property bound to a variable, or fills linked to a paint style, is written as
//! `var(--name, value)` with the node's own value as the fallback; the custom properties
//! used are collected for a `:root` block. What CSS cannot say (or this exporter does not
//! write) is reported as a note instead of being written wrongly.

use std::collections::{BTreeMap, BTreeSet};
use std::fmt::Write as _;

use kurbo::{Affine, Point, Vec2};
use rf_model::{
    effective_align, BindField, BlendMode, Color, CrossAlign, Document, Effect, Gradient, ImageId,
    ImageScaleMode, LayoutDirection, LineHeight, MainAlign, Node, NodeId, NodeKind, NodeProps,
    PaddingSide, Paint, SizeMode, StrokeAlign, StyleId, TextAlign, TextAutoResize, TextCase,
    TextVerticalAlign, Track, VarValue, VariableId,
};
use rf_scene::measure::parent_frame;
use rf_scene::{node_bounds, world_transform};

/// How lengths are written.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum CssUnit {
    Px,
    /// rem against this root font size (px).
    Rem(f64),
}

/// How colours are shown in the Inspect panel (CSS always uses hex or rgba).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum ColorFormat {
    #[default]
    Hex,
    Rgb,
    Hsl,
}

impl ColorFormat {
    pub const ALL: [ColorFormat; 3] = [ColorFormat::Hex, ColorFormat::Rgb, ColorFormat::Hsl];

    pub fn name(self) -> &'static str {
        match self {
            ColorFormat::Hex => "Hex",
            ColorFormat::Rgb => "RGB",
            ColorFormat::Hsl => "HSL",
        }
    }
}

fn byte(v: f32) -> u8 {
    (v.clamp(0.0, 1.0) * 255.0).round() as u8
}

/// `c` as `#RRGGBB` (`#RRGGBBAA` when translucent), `rgb(…)` / `rgba(…)` or `hsl(…)` / `hsla(…)`.
pub fn format_color(c: Color, f: ColorFormat) -> String {
    let (r, g, b) = (byte(c.r), byte(c.g), byte(c.b));
    let a = num(f64::from(c.a));
    let opaque = byte(c.a) == 255;
    match f {
        ColorFormat::Hex if opaque => format!("#{r:02X}{g:02X}{b:02X}"),
        ColorFormat::Hex => format!("#{r:02X}{g:02X}{b:02X}{:02X}", byte(c.a)),
        ColorFormat::Rgb if opaque => format!("rgb({r}, {g}, {b})"),
        ColorFormat::Rgb => format!("rgba({r}, {g}, {b}, {a})"),
        ColorFormat::Hsl => {
            let (h, s, l) = hsl(c);
            if opaque {
                format!("hsl({h:.0}, {s:.0}%, {l:.0}%)")
            } else {
                format!("hsla({h:.0}, {s:.0}%, {l:.0}%, {a})")
            }
        }
    }
}

/// Hue in degrees, saturation and lightness in percent.
fn hsl(c: Color) -> (f64, f64, f64) {
    let (r, g, b) = (
        f64::from(c.r.clamp(0.0, 1.0)),
        f64::from(c.g.clamp(0.0, 1.0)),
        f64::from(c.b.clamp(0.0, 1.0)),
    );
    let (max, min) = (r.max(g).max(b), r.min(g).min(b));
    let l = (max + min) / 2.0;
    let d = max - min;
    if d < 1e-9 {
        return (0.0, 0.0, l * 100.0);
    }
    let s = d / (1.0 - (2.0 * l - 1.0).abs());
    let h = if max == r {
        ((g - b) / d).rem_euclid(6.0)
    } else if max == g {
        (b - r) / d + 2.0
    } else {
        (r - g) / d + 4.0
    };
    (h * 60.0, s * 100.0, l * 100.0)
}

/// A colour as CSS writes it: hex when opaque, else rgba.
pub fn css_color(c: Color) -> String {
    format_color(
        c,
        if byte(c.a) == 255 {
            ColorFormat::Hex
        } else {
            ColorFormat::Rgb
        },
    )
}

/// Up to two decimals, no trailing zeros ("12", "0.5", "-3.25").
pub(crate) fn num(v: f64) -> String {
    let r = (v * 100.0).round() / 100.0;
    let r = if r == 0.0 { 0.0 } else { r };
    let s = format!("{r:.2}");
    s.trim_end_matches('0').trim_end_matches('.').to_string()
}

/// A layer or style name as a CSS identifier: lowercase ASCII letters, digits and single
/// hyphens ("Brand / Primary" → "brand-primary"); empty when nothing is left.
pub fn css_ident(name: &str) -> String {
    let mut out = String::new();
    for c in name.chars() {
        if c.is_ascii_alphanumeric() {
            out.push(c.to_ascii_lowercase());
        } else if !out.ends_with('-') && !out.is_empty() {
            out.push('-');
        }
    }
    let out = out.trim_end_matches('-').to_string();
    if out.starts_with(|c: char| c.is_ascii_digit()) {
        format!("n{out}")
    } else {
        out
    }
}

/// Custom-property names (without `--`) for the document's variables and styles, unique
/// across both (a repeated name gets "-2", "-3"…).
#[derive(Debug, Clone, Default)]
pub struct CssNames {
    vars: BTreeMap<VariableId, String>,
    styles: BTreeMap<StyleId, String>,
}

impl CssNames {
    pub fn new(doc: &Document) -> Self {
        let mut used = BTreeSet::new();
        let mut unique = |name: &str, fallback: &str| {
            let base = Some(css_ident(name))
                .filter(|s| !s.is_empty())
                .unwrap_or_else(|| fallback.to_string());
            let mut n = base.clone();
            let mut k = 2;
            while !used.insert(n.clone()) {
                n = format!("{base}-{k}");
                k += 1;
            }
            n
        };
        let data = doc.data();
        let vars = data
            .variables
            .iter()
            .flat_map(|c| &c.variables)
            .map(|v| (v.id, unique(&v.name, "variable")))
            .collect();
        let styles = data
            .styles
            .values()
            .map(|s| (s.id, unique(&s.name, "style")))
            .collect();
        CssNames { vars, styles }
    }

    pub fn variable(&self, id: VariableId) -> Option<&str> {
        self.vars.get(&id).map(String::as_str)
    }

    pub fn style(&self, id: StyleId) -> Option<&str> {
        self.styles.get(&id).map(String::as_str)
    }
}

/// One declaration; an empty `prop` is a comment holding `value`.
#[derive(Debug, Clone, PartialEq)]
pub struct Decl {
    pub prop: String,
    pub value: String,
}

/// CSS for a node: its declarations, the custom properties they use (name without `--` →
/// value) and what was left out.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct NodeCss {
    pub decls: Vec<Decl>,
    pub vars: BTreeMap<String, String>,
    pub notes: Vec<String>,
}

impl NodeCss {
    /// The value of `prop`, if declared.
    pub fn get(&self, prop: &str) -> Option<&str> {
        self.decls
            .iter()
            .find(|d| d.prop == prop)
            .map(|d| d.value.as_str())
    }

    /// `selector { … }` with one declaration per line.
    pub fn block(&self, selector: &str) -> String {
        rule(selector, &self.decls)
    }

    /// The `:root` block of the custom properties used, if any, then the node's block.
    pub fn text(&self, selector: &str) -> String {
        let mut out = root_block(&self.vars);
        out.push_str(&self.block(selector));
        out
    }
}

pub(crate) fn rule(selector: &str, decls: &[Decl]) -> String {
    let mut out = format!("{selector} {{\n");
    for d in decls {
        if d.prop.is_empty() {
            let _ = writeln!(out, "  /* {} */", d.value.replace("*/", "* /"));
        } else {
            let _ = writeln!(out, "  {}: {};", d.prop, d.value);
        }
    }
    out.push_str("}\n");
    out
}

/// `:root { --name: value; … }`, empty when there are none.
pub(crate) fn root_block(vars: &BTreeMap<String, String>) -> String {
    if vars.is_empty() {
        return String::new();
    }
    let decls: Vec<Decl> = vars
        .iter()
        .map(|(k, v)| Decl {
            prop: format!("--{k}"),
            value: v.clone(),
        })
        .collect();
    rule(":root", &decls) + "\n"
}

/// The CSS of node `id` as the Inspect panel shows it: positioned relative to the frame
/// around it when that frame does not place it with auto layout.
pub fn node_css(doc: &Document, id: NodeId, unit: CssUnit) -> NodeCss {
    let names = CssNames::new(doc);
    let mut cx = Cx::new(doc, &names, unit);
    let place = inspect_place(doc, id);
    let decls = cx.element(id, place, Shape::of(doc, id));
    NodeCss {
        decls,
        vars: cx.vars,
        notes: cx.notes,
    }
}

/// Where the Inspect panel places `id`: in its auto-layout parent's flow, absolutely in the
/// frame around it, or at the top level.
fn inspect_place(doc: &Document, id: NodeId) -> Place {
    let Some(n) = doc.get(id) else {
        return Place::Root;
    };
    let Some(frame) = parent_frame(doc, id) else {
        return Place::Root;
    };
    let f = doc.get(frame).expect("parent_frame returns a node");
    match &f.layout {
        Some(l) if n.parent == Some(frame) && !n.item.absolute => Place::Flow(l.direction),
        _ => world_transform(doc, frame).map_or(Place::Root, |t| Place::Absolute(t.inverse())),
    }
}

/// Where an element sits in its parent element.
#[derive(Debug, Clone, Copy)]
pub(crate) enum Place {
    /// The exported root or a top-level layer: no position.
    Root,
    /// Placed by the parent's flexbox (auto layout in this direction).
    Flow(LayoutDirection),
    /// `position: absolute` in the parent's box; the map takes world points into the parent's
    /// CSS coordinates (origin at its top-left corner).
    Absolute(Affine),
}

/// How the element is drawn.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) enum Shape {
    /// A box (frame, rectangle, ellipse, group, image) styled with CSS.
    Box,
    Text,
    /// Paths CSS cannot draw (vectors, boolean results, stars, polygons, lines): an SVG image.
    Svg,
}

impl Shape {
    pub(crate) fn of(doc: &Document, id: NodeId) -> Shape {
        match doc.get(id).map(|n| &n.props) {
            Some(NodeProps::Text(_)) => Shape::Text,
            Some(
                NodeProps::Vector { .. }
                | NodeProps::Star { .. }
                | NodeProps::EllipseArc { .. }
                | NodeProps::RegularPolygon { .. }
                | NodeProps::Line,
            ) => Shape::Svg,
            _ => Shape::Box,
        }
    }
}

/// A node's box in a parent's CSS coordinates: left and top of the unrotated box, and its
/// rotation or (for flips) its full linear map. Groups: their bounding box.
pub(crate) struct Placement {
    pub left: f64,
    pub top: f64,
    pub transform: Option<String>,
}

pub(crate) fn placement(doc: &Document, id: NodeId, space: Affine) -> Option<Placement> {
    let n = doc.get(id)?;
    if n.kind == NodeKind::Group {
        let b = space.transform_rect_bbox(node_bounds(doc, id)?);
        return Some(Placement {
            left: b.x0,
            top: b.y0,
            transform: None,
        });
    }
    let m = space * world_transform(doc, id)?;
    let [a, b, c, d, _, _] = m.as_coeffs();
    let (w, h) = (n.size.width, n.size.height);
    let centre = m * Point::new(w / 2.0, h / 2.0);
    let degrees = b.atan2(a).to_degrees();
    let transform = if a * d - b * c < 0.0 {
        // A flip: the exact linear map (rotation and mirror), about the box's centre.
        Some(format!(
            "matrix({}, {}, {}, {}, 0, 0)",
            num4(a),
            num4(b),
            num4(c),
            num4(d)
        ))
    } else {
        (degrees.abs() > 0.005).then(|| format!("rotate({}deg)", num(degrees)))
    };
    Some(Placement {
        left: centre.x - w / 2.0,
        top: centre.y - h / 2.0,
        transform,
    })
}

fn num4(v: f64) -> String {
    let r = (v * 10_000.0).round() / 10_000.0;
    let s = format!("{:.4}", if r == 0.0 { 0.0 } else { r });
    s.trim_end_matches('0').trim_end_matches('.').to_string()
}

/// The file an image fill is exported to: `image-<start of its id>.<format>`.
pub fn image_file_name(doc: &Document, id: &ImageId) -> String {
    let ext = doc
        .image(id)
        .map_or("png", |b| b.format.mime().trim_start_matches("image/"));
    format!("image-{}.{ext}", id.0.chars().take(12).collect::<String>())
}

/// The CSS name of a blend mode ("color-dodge").
fn blend_css(b: BlendMode) -> String {
    b.key().replace('_', "-")
}

/// State of one CSS run: names, the custom properties used and the notes so far.
pub(crate) struct Cx<'a> {
    pub doc: &'a Document,
    names: &'a CssNames,
    unit: CssUnit,
    pub vars: BTreeMap<String, String>,
    pub notes: Vec<String>,
    /// Folder prefix of image URLs ("assets/").
    pub assets: &'static str,
}

impl<'a> Cx<'a> {
    pub(crate) fn new(doc: &'a Document, names: &'a CssNames, unit: CssUnit) -> Self {
        Cx {
            doc,
            names,
            unit,
            vars: BTreeMap::new(),
            notes: Vec::new(),
            assets: "",
        }
    }

    pub(crate) fn note(&mut self, n: &Node, what: &str) {
        let line = format!("{}: {what}", n.name);
        if !self.notes.contains(&line) {
            self.notes.push(line);
        }
    }

    /// A length in the chosen unit.
    pub(crate) fn len(&self, v: f64) -> String {
        match self.unit {
            _ if v.abs() < 0.005 => "0".into(),
            CssUnit::Px => format!("{}px", num(v)),
            CssUnit::Rem(root) => format!("{}rem", num4(v / root.max(1e-6))),
        }
    }

    /// `value`, or `var(--name, value)` when `field` of `n` is bound to a variable; the
    /// variable's value in the node's mode goes to `:root`, as a length when `length`.
    fn bound(&mut self, n: &Node, field: BindField, value: String, length: bool) -> String {
        let Some(vid) = n.bindings.get(&field).copied() else {
            return value;
        };
        let Some(name) = self.names.variable(vid).map(str::to_string) else {
            return value;
        };
        if let Some(v) = self.var_value(n.id, vid) {
            let css = match v {
                VarValue::Color(c) => Some(css_color(c)),
                VarValue::Number(x) if length => Some(self.len(x)),
                VarValue::Number(x) => Some(num(x)),
                VarValue::String(_) | VarValue::Boolean(_) => None,
            };
            if let Some(css) = css {
                self.vars.entry(name.clone()).or_insert(css);
            }
        }
        format!("var(--{name}, {value})")
    }

    /// The value of variable `vid` in the mode `node` uses (its own, the nearest ancestor's,
    /// else the collection's first).
    fn var_value(&self, node: NodeId, vid: VariableId) -> Option<VarValue> {
        let (c, v) = self.doc.data().variable(vid)?;
        let mut cur = self.doc.get(node);
        let mut mode = None;
        while let Some(n) = cur {
            if let Some(m) = n.var_modes.get(&c.id).filter(|m| c.has_mode(**m)) {
                mode = Some(*m);
                break;
            }
            cur = n.parent.and_then(|p| self.doc.get(p));
        }
        let mode = mode.or_else(|| c.modes.first().map(|m| m.id))?;
        v.values.get(&mode).cloned()
    }

    /// `value`, or `var(--style, value)` when `style` is set (recorded for `:root`).
    fn styled(&mut self, style: Option<StyleId>, value: String) -> String {
        match style.and_then(|s| self.names.style(s)).map(str::to_string) {
            Some(name) => {
                self.vars
                    .entry(name.clone())
                    .or_insert_with(|| value.clone());
                format!("var(--{name}, {value})")
            }
            None => value,
        }
    }

    /// The declarations of `id` placed at `place`, drawn as `shape`.
    pub(crate) fn element(&mut self, id: NodeId, place: Place, shape: Shape) -> Vec<Decl> {
        let Some(n) = self.doc.get(id).cloned() else {
            return Vec::new();
        };
        let mut out = Decls::default();
        if shape == Shape::Svg {
            self.note(
                &n,
                "a vector shape: CSS cannot draw it; it is exported as an SVG image",
            );
        }
        let flow = match place {
            Place::Flow(d) => Some(d),
            _ => None,
        };
        // Position.
        let mut transform = None;
        if let Place::Absolute(space) = place {
            if let Some(p) = placement(self.doc, id, space) {
                out.push("position", "absolute");
                out.push("left", self.len(p.left));
                out.push("top", self.len(p.top));
                transform = p.transform;
            }
        } else if flow.is_some() {
            let rotated =
                placement(self.doc, id, Affine::IDENTITY).is_some_and(|p| p.transform.is_some());
            if rotated {
                self.note(&n, "rotated inside auto layout: placed by its unrotated box, the rotation is left out");
            }
        } else if let Some(p) = placement(self.doc, id, Affine::IDENTITY) {
            transform = p.transform;
        }
        self.size(&n, flow, &mut out);
        if n.kind == NodeKind::Frame {
            self.flex(&n, &mut out);
        }
        match shape {
            Shape::Box => {
                self.box_paint(&n, &mut out);
                if n.kind == NodeKind::Frame && n.clips_content {
                    out.push("overflow", "hidden");
                }
            }
            Shape::Text => self.text(&n, &mut out),
            Shape::Svg => {}
        }
        if n.opacity < 1.0 {
            let v = self.bound(&n, BindField::Opacity, num(f64::from(n.opacity)), false);
            out.push("opacity", v);
        }
        if n.blend_mode != BlendMode::Normal {
            out.push("mix-blend-mode", blend_css(n.blend_mode));
        }
        if let Some(t) = transform {
            out.push("transform", t);
        }
        if n.is_mask {
            self.note(&n, "used as a mask: masks are not exported (the mask is left out, the layers it clips are written unmasked)");
        }
        out.0
    }

    /// Width and height (or flex sizing inside auto layout), min and max sizes.
    fn size(&mut self, n: &Node, flow: Option<LayoutDirection>, out: &mut Decls) {
        let (w, h) = sizing(n, flow.is_some());
        let (sw, sh) = if n.kind == NodeKind::Group {
            node_bounds(self.doc, n.id).map_or((0.0, 0.0), |b| (b.width(), b.height()))
        } else {
            (n.size.width, n.size.height)
        };
        let text = matches!(n.props, NodeProps::Text(_));
        for (horizontal, mode, len, field, prop) in [
            (true, w, sw, BindField::Width, "width"),
            (false, h, sh, BindField::Height, "height"),
        ] {
            let main = flow.is_some_and(|d| d != LayoutDirection::Grid && (d == LayoutDirection::Horizontal) == horizontal);
            match mode {
                SizeMode::Fixed => {
                    let v = self.bound(n, field, self.len(len), true);
                    out.push(prop, v);
                    if flow.is_some() && main {
                        out.push("flex-shrink", "0");
                    }
                }
                // A hugging text or flex container sizes itself; only a frame's width needs
                // asking for outside a flex parent.
                SizeMode::Hug if horizontal && !text && !main && flow.is_none() => {
                    out.push(prop, "fit-content")
                }
                SizeMode::Hug => {}
                SizeMode::Fill if main => out.push("flex", "1 1 0"),
                SizeMode::Fill if flow == Some(LayoutDirection::Grid) && horizontal => out.push("justify-self", "stretch"),
                SizeMode::Fill => out.push("align-self", "stretch"),
            }
        }
        if let (Some(LayoutDirection::Grid), Some(c)) = (flow, n.item.cell) {
            out.push("grid-column", format!("{} / span {}", c.column + 1, c.column_span));
            out.push("grid-row", format!("{} / span {}", c.row + 1, c.row_span));
        }
        let it = n.item;
        for (prop, v) in [
            ("min-width", it.min_w),
            ("max-width", it.max_w),
            ("min-height", it.min_h),
            ("max-height", it.max_h),
        ] {
            if let Some(v) = v {
                out.push(prop, self.len(v));
            }
        }
    }

    /// An auto-layout frame as a flex container (a grid as a CSS grid).
    fn flex(&mut self, n: &Node, out: &mut Decls) {
        let Some(l) = &n.layout else { return };
        let grid = l.direction == LayoutDirection::Grid;
        let horizontal = l.direction == LayoutDirection::Horizontal;
        if grid {
            out.push("display", "grid");
            for (prop, tracks) in [("grid-template-columns", &l.columns), ("grid-template-rows", &l.rows)] {
                if !tracks.is_empty() {
                    let v: Vec<String> = tracks
                        .iter()
                        .map(|t| match t {
                            Track::Fixed(v) => self.len(*v),
                            Track::Hug => "max-content".to_string(),
                            Track::Fr(f) => format!("{}fr", num(*f)),
                        })
                        .collect();
                    out.push(prop, v.join(" "));
                }
            }
        } else {
            out.push("display", "flex");
            out.push("flex-direction", if horizontal { "row" } else { "column" });
            if l.wraps() {
                out.push("flex-wrap", "wrap");
            }
        }
        // The gap along the flow, and between wrapped lines (grid: columns, then rows).
        let (main_gap, line_gap) = match (grid || horizontal, grid || l.wraps()) {
            (_, false) => ("gap", ""),
            (true, true) => ("column-gap", "row-gap"),
            (false, true) => ("row-gap", "column-gap"),
        };
        if (grid || l.main_align != MainAlign::SpaceBetween) && l.gap > 0.0
            || n.bindings.contains_key(&BindField::Gap)
        {
            let v = self.bound(n, BindField::Gap, self.len(l.gap), true);
            out.push(main_gap, v);
        }
        if !line_gap.is_empty() && l.cross_gap > 0.0 {
            out.push(line_gap, self.len(l.cross_gap));
        }
        let sides = [
            PaddingSide::Top,
            PaddingSide::Right,
            PaddingSide::Bottom,
            PaddingSide::Left,
        ];
        let [pl, pt, pr, pb] = l.padding;
        let values = [pt, pr, pb, pl];
        if values.iter().any(|v| *v > 0.0)
            || sides
                .iter()
                .any(|s| n.bindings.contains_key(&BindField::Padding(*s)))
        {
            let parts: Vec<String> = sides
                .iter()
                .zip(values)
                .map(|(s, v)| self.bound(n, BindField::Padding(*s), self.len(v), true))
                .collect();
            let v = if parts.iter().all(|p| *p == parts[0]) {
                parts[0].clone()
            } else {
                parts.join(" ")
            };
            out.push("padding", v);
        }
        if grid {
            // Children align in their cells.
            out.push(
                "justify-items",
                match l.main_align {
                    MainAlign::Start | MainAlign::SpaceBetween => "start",
                    MainAlign::Center => "center",
                    MainAlign::End => "end",
                },
            );
            out.push(
                "align-items",
                match l.cross_align {
                    CrossAlign::Start | CrossAlign::Baseline => "start",
                    CrossAlign::Center => "center",
                    CrossAlign::End => "end",
                },
            );
            return;
        }
        out.push(
            "justify-content",
            match l.main_align {
                MainAlign::Start => "flex-start",
                MainAlign::Center => "center",
                MainAlign::End => "flex-end",
                MainAlign::SpaceBetween => "space-between",
            },
        );
        out.push(
            "align-items",
            match l.cross_align {
                CrossAlign::Start => "flex-start",
                CrossAlign::Center => "center",
                CrossAlign::End => "flex-end",
                CrossAlign::Baseline if horizontal => "baseline",
                CrossAlign::Baseline => "flex-start",
            },
        );
    }

    /// Background, border or outline, corner radii, shadows and blurs of a box.
    fn box_paint(&mut self, n: &Node, out: &mut Decls) {
        if let Some(bg) = self.background(n) {
            out.push("background", bg);
        }
        self.stroke(n, out);
        let radii = match n.props {
            NodeProps::RoundedRect { radii } => Some(radii),
            NodeProps::Ellipse => {
                out.push("border-radius", "50%");
                None
            }
            _ => None,
        };
        if let Some(r) = radii.filter(|r| r.iter().any(|v| *v > 0.0)) {
            let v = if r.iter().all(|v| *v == r[0]) {
                self.len(r[0])
            } else {
                r.map(|v| self.len(v)).join(" ")
            };
            let v = self.bound(n, BindField::CornerRadius, v, true);
            out.push("border-radius", v);
        }
        self.effects(n, out, false);
    }

    /// Every visible fill as one layered `background`, the top fill first.
    fn background(&mut self, n: &Node) -> Option<String> {
        let fills: Vec<(usize, &Paint)> = n
            .fills
            .iter()
            .enumerate()
            .filter(|(_, p)| p.visible())
            .collect();
        let last = fills.first()?.0;
        let mut layers = Vec::new();
        for &(i, p) in fills.iter().rev() {
            let bottom = i == last;
            let layer = match p.base() {
                Paint::Solid(c) => {
                    let c = css_color(with_alpha(*c, p.opacity()));
                    let c = self.bound(n, BindField::Fill(i), c, false);
                    // CSS allows a plain colour only as the bottom layer.
                    if bottom {
                        c
                    } else {
                        format!("linear-gradient({c}, {c})")
                    }
                }
                Paint::LinearGradient(g) => self.linear(g, n, p.opacity()),
                Paint::RadialGradient(g) => self.radial(g, n, p.opacity()),
                Paint::AngularGradient(g) => self.conic(g, n, p.opacity()),
                Paint::Image(ip) => {
                    if p.opacity() < 1.0 {
                        self.note(n, "image fill opacity is not exported (CSS backgrounds have no per-layer opacity)");
                    }
                    let url = format!(
                        "url(\"{}{}\")",
                        self.assets,
                        image_file_name(self.doc, &ip.image)
                    );
                    match ip.mode {
                        ImageScaleMode::Fill => format!("{url} center / cover no-repeat"),
                        ImageScaleMode::Fit => format!("{url} center / contain no-repeat"),
                        ImageScaleMode::Crop => {
                            self.note(
                                n,
                                "a cropped image fill is exported as cover (the crop is left out)",
                            );
                            format!("{url} center / cover no-repeat")
                        }
                        ImageScaleMode::Tile => {
                            let (iw, ih) = self
                                .doc
                                .image(&ip.image)
                                .map_or((0, 0), |b| (b.width, b.height));
                            let (tw, th) = (f64::from(iw) * ip.scale, f64::from(ih) * ip.scale);
                            format!("{url} left top / {} {} repeat", self.len(tw), self.len(th))
                        }
                    }
                }
                Paint::Styled { .. } => continue,
            };
            layers.push(layer);
        }
        let value = layers.join(", ");
        Some(self.styled(n.style_refs.fill, value))
    }

    /// Stop list "color pos%, …" with offsets mapped by `t`.
    fn stops(&self, g: &Gradient, opacity: f32, t: impl Fn(f64) -> f64) -> String {
        let parts: Vec<String> = g
            .stops
            .iter()
            .map(|s| {
                format!(
                    "{} {}%",
                    css_color(with_alpha(s.color, opacity)),
                    num(t(f64::from(s.offset)) * 100.0)
                )
            })
            .collect();
        parts.join(", ")
    }

    fn linear(&self, g: &Gradient, n: &Node, opacity: f32) -> String {
        let (w, h) = (n.size.width.max(1e-6), n.size.height.max(1e-6));
        let px = |p: Point| Point::new(p.x * w, p.y * h);
        let (s, e) = (px(g.start), px(g.end));
        let d = e - s;
        // CSS: 0deg points up, clockwise; the line runs through the centre and is as long as
        // the box's extent along it.
        let a = d.x.atan2(-d.y);
        let u = Vec2::new(a.sin(), -a.cos());
        let len = (w * a.sin()).abs() + (h * a.cos()).abs();
        let origin = Point::new(w / 2.0, h / 2.0) - u * (len / 2.0);
        let along = |p: Point| (p - origin).dot(u) / len.max(1e-9);
        let (t0, t1) = (along(s), along(e));
        format!(
            "linear-gradient({}deg, {})",
            num(a.to_degrees().rem_euclid(360.0)),
            self.stops(g, opacity, |o| t0 + o * (t1 - t0))
        )
    }

    fn radial(&self, g: &Gradient, n: &Node, opacity: f32) -> String {
        let (w, h) = (n.size.width, n.size.height);
        let r = (g.end - g.start).hypot();
        let at = format!("{} {}", self.len(g.start.x * w), self.len(g.start.y * h));
        format!(
            "radial-gradient(ellipse {} {} at {at}, {})",
            self.len(r * w),
            self.len(r * h),
            self.stops(g, opacity, |o| o)
        )
    }

    fn conic(&self, g: &Gradient, n: &Node, opacity: f32) -> String {
        let (w, h) = (n.size.width, n.size.height);
        let d = Vec2::new((g.end.x - g.start.x) * w, (g.end.y - g.start.y) * h);
        let from = d.x.atan2(-d.y).to_degrees().rem_euclid(360.0);
        let at = format!("{} {}", self.len(g.start.x * w), self.len(g.start.y * h));
        format!(
            "conic-gradient(from {}deg at {at}, {})",
            num(from),
            self.stops(g, opacity, |o| o)
        )
    }

    /// The top visible stroke as a border (inside) or an outline (centre, outside).
    fn stroke(&mut self, n: &Node, out: &mut Decls) {
        let visible: Vec<(usize, &rf_model::Stroke)> = n
            .strokes
            .iter()
            .enumerate()
            .filter(|(_, s)| s.paint.visible() && s.width > 0.0)
            .collect();
        let Some(&(i, s)) = visible.last() else {
            return;
        };
        if visible.len() > 1 {
            self.note(n, "several strokes: only the top one is exported");
        }
        let color = match s.paint.base() {
            Paint::Solid(c) => css_color(with_alpha(*c, s.paint.opacity())),
            other => {
                self.note(
                    n,
                    "a gradient or image stroke is exported as its first colour",
                );
                css_color(with_alpha(other.first_color(), s.paint.opacity()))
            }
        };
        let color = self.bound(n, BindField::Stroke(i), color, false);
        let color = self.styled(n.style_refs.stroke, color);
        let style = if s.dashes.is_empty() {
            "solid"
        } else {
            "dashed"
        };
        let width = self.bound(n, BindField::StrokeWidth, self.len(s.width), true);
        match effective_align(n, s) {
            StrokeAlign::Inside => match s.sides.filter(|_| rf_model::supports_sides(n)) {
                Some(sd) => {
                    out.push("border-style", style);
                    out.push("border-color", color);
                    let v = [sd.top, sd.right, sd.bottom, sd.left]
                        .map(|v| self.len(v))
                        .join(" ");
                    out.push("border-width", v);
                }
                None => out.push("border", format!("{width} {style} {color}")),
            },
            StrokeAlign::Outside => out.push("outline", format!("{width} {style} {color}")),
            StrokeAlign::Center => {
                out.push("outline", format!("{width} {style} {color}"));
                out.push("outline-offset", format!("-{}", self.len(s.width / 2.0)));
            }
        }
    }

    /// Shadows as `box-shadow` (`text-shadow` for text), blurs as filters.
    fn effects(&mut self, n: &Node, out: &mut Decls, text: bool) {
        let mut shadows = Vec::new();
        // Later effects are drawn on top; CSS lists the top shadow first.
        for e in n.effects.iter().rev().filter(|e| e.visible()) {
            match *e {
                Effect::DropShadow {
                    color,
                    offset,
                    blur,
                    spread,
                    ..
                } if text => {
                    if spread != 0.0 {
                        self.note(n, "text shadow spread is not exported");
                    }
                    shadows.push(format!(
                        "{} {} {} {}",
                        self.len(offset.x),
                        self.len(offset.y),
                        self.len(blur),
                        css_color(color)
                    ));
                }
                Effect::DropShadow {
                    color,
                    offset,
                    blur,
                    spread,
                    ..
                } => {
                    shadows.push(format!(
                        "{} {} {} {} {}",
                        self.len(offset.x),
                        self.len(offset.y),
                        self.len(blur),
                        self.len(spread),
                        css_color(color)
                    ));
                }
                Effect::InnerShadow { .. } if text => {
                    self.note(n, "inner shadows on text are not exported")
                }
                Effect::InnerShadow {
                    color,
                    offset,
                    blur,
                    spread,
                    ..
                } => {
                    shadows.push(format!(
                        "inset {} {} {} {} {}",
                        self.len(offset.x),
                        self.len(offset.y),
                        self.len(blur),
                        self.len(spread),
                        css_color(color)
                    ));
                }
                Effect::LayerBlur { radius, .. } => {
                    out.push("filter", format!("blur({})", self.len(radius / 2.0)))
                }
                Effect::BackgroundBlur { radius, .. } => out.push(
                    "backdrop-filter",
                    format!("blur({})", self.len(radius / 2.0)),
                ),
            }
        }
        if !shadows.is_empty() {
            let v = self.styled(n.style_refs.effect, shadows.join(", "));
            out.push(if text { "text-shadow" } else { "box-shadow" }, v);
        }
    }

    /// Colour, typography and wrapping of a text node.
    fn text(&mut self, n: &Node, out: &mut Decls) {
        let NodeProps::Text(t) = &n.props else { return };
        let solid = n.fills.iter().enumerate().rev().find(|(_, p)| p.visible());
        if let Some((i, p)) = solid {
            let c = match p.base() {
                Paint::Solid(c) => css_color(with_alpha(*c, p.opacity())),
                other => {
                    self.note(
                        n,
                        "a gradient or image text fill is exported as its first colour",
                    );
                    css_color(with_alpha(other.first_color(), p.opacity()))
                }
            };
            let c = self.bound(n, BindField::Fill(i), c, false);
            let c = self.styled(n.style_refs.fill, c);
            out.push("color", c);
        }
        if n.fills.iter().filter(|p| p.visible()).count() > 1 {
            self.note(n, "several text fills: only the top one is exported");
        }
        if let Some(name) = n
            .style_refs
            .text
            .and_then(|s| self.doc.data().style(s))
            .map(|s| s.name.clone())
        {
            out.push("", format!("Text style: {name}"));
        }
        let family = if t.family.is_empty() {
            rf_render::DEFAULT_FAMILY
        } else {
            t.family.as_str()
        };
        out.push(
            "font-family",
            format!("\"{}\", sans-serif", family.replace(['"', '\\'], "")),
        );
        out.push("font-weight", t.weight.to_string());
        if t.italic {
            out.push("font-style", "italic");
        }
        let size = self.bound(n, BindField::FontSize, self.len(t.font_size), true);
        out.push("font-size", size);
        match t.line_height {
            LineHeight::Auto => out.push("line-height", "normal"),
            LineHeight::Percent(p) => out.push("line-height", format!("{}%", num(f64::from(p)))),
            LineHeight::Px(v) => out.push("line-height", self.len(f64::from(v))),
        }
        if t.letter_spacing != 0.0 {
            out.push("letter-spacing", self.len(f64::from(t.letter_spacing)));
        }
        let align = match t.align {
            TextAlign::Left => None,
            TextAlign::Center => Some("center"),
            TextAlign::Right => Some("right"),
            TextAlign::Justify => Some("justify"),
        };
        if let Some(a) = align {
            out.push("text-align", a);
        }
        let deco: Vec<&str> = [
            (t.underline, "underline"),
            (t.strikethrough, "line-through"),
        ]
        .into_iter()
        .filter(|d| d.0)
        .map(|d| d.1)
        .collect();
        if !deco.is_empty() {
            out.push("text-decoration", deco.join(" "));
        }
        let case = match t.case {
            TextCase::Original => None,
            TextCase::Upper => Some("uppercase"),
            TextCase::Lower => Some("lowercase"),
            TextCase::Title => Some("capitalize"),
        };
        if let Some(c) = case {
            out.push("text-transform", c);
        }
        out.push(
            "white-space",
            if t.auto_resize == TextAutoResize::WidthAndHeight {
                "pre"
            } else {
                "pre-wrap"
            },
        );
        if t.paragraph_spacing != 0.0 {
            self.note(n, "paragraph spacing is not exported");
        }
        if t.auto_resize == TextAutoResize::Fixed && t.vertical_align != TextVerticalAlign::Top {
            self.note(n, "vertical alignment in a fixed text box is not exported");
        }
        if !t.runs.is_empty() {
            self.note(
                n,
                "mixed character styles: only the text's base style is exported",
            );
        }
        if n.strokes.iter().any(|s| s.paint.visible()) {
            self.note(n, "text strokes are not exported");
        }
        self.effects(n, out, true);
    }
}

/// How `n` sizes each side: text by its auto-resize mode, hug only for auto-layout frames,
/// fill only inside auto layout.
fn sizing(n: &Node, in_flow: bool) -> (SizeMode, SizeMode) {
    let fix = |m: SizeMode, hug_ok: bool| match m {
        SizeMode::Hug if !hug_ok => SizeMode::Fixed,
        SizeMode::Fill if !in_flow => SizeMode::Fixed,
        m => m,
    };
    let it = n.item;
    match &n.props {
        NodeProps::Text(t) => match t.auto_resize {
            TextAutoResize::WidthAndHeight => (SizeMode::Hug, SizeMode::Hug),
            TextAutoResize::Height => (fix(it.size_h, false), SizeMode::Hug),
            TextAutoResize::Fixed => (fix(it.size_h, false), fix(it.size_v, false)),
        },
        _ => {
            let hug = n.layout.is_some();
            (fix(it.size_h, hug), fix(it.size_v, hug))
        }
    }
}

fn with_alpha(c: Color, opacity: f32) -> Color {
    Color {
        a: c.a * opacity.clamp(0.0, 1.0),
        ..c
    }
}

/// Declarations in order.
#[derive(Default)]
struct Decls(Vec<Decl>);

impl Decls {
    fn push(&mut self, prop: &str, value: impl Into<String>) {
        self.0.push(Decl {
            prop: prop.to_string(),
            value: value.into(),
        });
    }
}

#[cfg(test)]
#[path = "css_tests.rs"]
mod tests;
