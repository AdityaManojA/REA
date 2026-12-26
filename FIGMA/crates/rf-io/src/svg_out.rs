//! SVG export, written by hand: shapes as `<rect>`, `<ellipse>`, `<line>` or `<path>`,
//! groups as `<g>` with transforms, gradients in `<defs>`, layer opacity and blend modes,
//! text as `<text>` (fonts not embedded), image fills as embedded data URIs, clip content as
//! `<clipPath>`, shadows and layer blur as `<filter>` (see `svg_effects`).

use std::fmt::Write as _;

use kurbo::{Affine, PathEl, Point, Rect};
use rf_model::{
    base64_encode, BlendMode, Color, Document, Gradient, ImageScaleMode, LineHeight, Node, NodeId, NodeProps, Paint,
    StrokeCap, StrokeJoin, TextAlign,
};

use crate::{bad, IoError};

/// SVG text for `ids` (their subtrees, in document order; empty = the first page) over
/// their visible bounds, `scale` times as large in its width and height attributes (the
/// view box stays in world units). Hidden nodes are left out.
pub fn export_svg(doc: &Document, ids: &[NodeId], scale: f64) -> Result<String, IoError> {
    let tops: Vec<NodeId> = if ids.is_empty() { doc.children(doc.first_page()).to_vec() } else { ids.to_vec() };
    let bounds = tops
        .iter()
        .filter(|id| doc.get(**id).is_some_and(|n| n.visible))
        .filter_map(|id| rf_scene::node_bounds(doc, *id).map(|b| effects_extent(doc, *id).map_or(b, |e| e.union(b))))
        .reduce(|a, b| a.union(b))
        .filter(|b| [b.x0, b.y0, b.x1, b.y1].iter().all(|v| v.is_finite()))
        .ok_or_else(|| bad("nothing to export"))?;
    if !scale.is_finite() || scale <= 0.0 {
        return Err(bad("invalid scale"));
    }
    let mut w = Writer { doc, defs: String::new(), body: String::new(), next: 0 };
    let placed: Vec<(NodeId, Affine)> = tops
        .iter()
        .map(|&id| (id, doc.get(id).and_then(|n| n.parent).and_then(|p| rf_scene::world_transform(doc, p)).unwrap_or(Affine::IDENTITY)))
        .collect();
    w.siblings(&placed, 1);
    let (bw, bh) = (bounds.width().max(1e-3), bounds.height().max(1e-3));
    let mut out = String::new();
    let _ = writeln!(
        out,
        r#"<svg xmlns="http://www.w3.org/2000/svg" xmlns:xlink="http://www.w3.org/1999/xlink" width="{}" height="{}" viewBox="{} {} {} {}">"#,
        num(bw * scale),
        num(bh * scale),
        num(bounds.x0),
        num(bounds.y0),
        num(bw),
        num(bh)
    );
    if has_text(doc, &tops) {
        out.push_str("  <!-- Exported by rf. Fonts are not embedded: text uses the named families if installed. -->\n");
    }
    if !w.defs.is_empty() {
        let _ = write!(out, "  <defs>\n{}  </defs>\n", w.defs);
    }
    out.push_str(&w.body);
    out.push_str("</svg>\n");
    Ok(out)
}

/// World bounds of the shadows and blurs drawn by `id`'s visible subtree, if any.
fn effects_extent(doc: &Document, id: NodeId) -> Option<Rect> {
    let mut out: Option<Rect> = None;
    let mut stack = vec![id];
    while let Some(id) = stack.pop() {
        let Some(n) = doc.get(id).filter(|n| n.visible) else { continue };
        if n.effects.iter().any(|e| e.visible() && !matches!(e, rf_model::Effect::BackgroundBlur { .. })) {
            if let Some(b) = rf_scene::subtree_visual_bounds(doc, id) {
                out = Some(out.map_or(b, |o| o.union(b)));
            }
        }
        stack.extend(n.children.iter().copied());
    }
    out
}

/// True when a visible text node is among the exported subtrees.
fn has_text(doc: &Document, tops: &[NodeId]) -> bool {
    let mut stack = tops.to_vec();
    while let Some(id) = stack.pop() {
        let Some(n) = doc.get(id).filter(|n| n.visible) else { continue };
        if matches!(n.props, NodeProps::Text(_)) {
            return true;
        }
        stack.extend(n.children.iter().copied());
    }
    false
}

/// A number with at most 4 decimals, no trailing zeros.
pub(crate) fn num(v: f64) -> String {
    let v = if v.abs() < 5e-5 { 0.0 } else { v };
    let s = format!("{v:.4}");
    let s = s.trim_end_matches('0').trim_end_matches('.');
    if s == "-0" { "0".into() } else { s.to_string() }
}

fn esc(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for c in s.chars() {
        match c {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            '\'' => out.push_str("&apos;"),
            c if c.is_control() && c != '\n' && c != '\t' => {}
            c => out.push(c),
        }
    }
    out
}

fn matrix(a: Affine) -> String {
    let c = a.as_coeffs();
    format!("matrix({} {} {} {} {} {})", num(c[0]), num(c[1]), num(c[2]), num(c[3]), num(c[4]), num(c[5]))
}

fn hex(c: Color) -> String {
    let b = |v: f32| (v.clamp(0.0, 1.0) * 255.0).round() as u8;
    format!("#{:02x}{:02x}{:02x}", b(c.r), b(c.g), b(c.b))
}

fn path_d(p: &kurbo::BezPath) -> String {
    let pt = |p: Point| format!("{} {}", num(p.x), num(p.y));
    let mut d = String::new();
    for el in p.elements() {
        let s = match *el {
            PathEl::MoveTo(a) => format!("M{}", pt(a)),
            PathEl::LineTo(a) => format!("L{}", pt(a)),
            PathEl::QuadTo(a, b) => format!("Q{} {}", pt(a), pt(b)),
            PathEl::CurveTo(a, b, c) => format!("C{} {} {}", pt(a), pt(b), pt(c)),
            PathEl::ClosePath => "Z".into(),
        };
        if !d.is_empty() {
            d.push(' ');
        }
        d.push_str(&s);
    }
    d
}

/// CSS name of a blend mode ("color-dodge").
fn css_blend(b: BlendMode) -> String {
    b.key().replace('_', "-")
}

struct Writer<'a> {
    doc: &'a Document,
    defs: String,
    body: String,
    next: usize,
}

impl Writer<'_> {
    fn id(&mut self, kind: &str) -> String {
        self.next += 1;
        format!("{kind}{}", self.next)
    }

    fn line(&mut self, depth: usize, s: &str) {
        self.body.push_str(&"  ".repeat(depth));
        self.body.push_str(s);
        self.body.push('\n');
    }

    /// `id` and its children; `parent` is the transform above `id`'s own (world for a top
    /// node, identity inside an exported parent).
    fn node(&mut self, id: NodeId, parent: Affine, depth: usize) {
        let Some(n) = self.doc.get(id) else { return };
        if !n.visible {
            return;
        }
        let mut attrs = format!(r#"transform="{}""#, matrix(parent * n.transform));
        if n.opacity < 1.0 {
            let _ = write!(attrs, r#" opacity="{}""#, num(f64::from(n.opacity)));
        }
        if n.blend_mode != BlendMode::Normal {
            let _ = write!(attrs, r#" style="mix-blend-mode:{}""#, css_blend(n.blend_mode));
        }
        if n.effects.iter().any(|e| e.visible()) {
            let fx = self.id("fx");
            if let Some(filter) = crate::svg_effects::filter(self.doc, n, &fx) {
                let _ = writeln!(self.defs, "{filter}");
                let _ = write!(attrs, r#" filter="url(#{fx})""#);
            }
        }
        let _ = write!(attrs, r#" data-name="{}""#, esc(&n.name));
        self.line(depth, &format!("<g {attrs}>"));
        match &n.props {
            NodeProps::Text(_) => self.text(n, depth + 1),
            _ => self.shape(n, depth + 1),
        }
        // Clip content: the children inside the frame's outline (in its local space).
        let clip = (rf_scene::clips(n) && !n.children.is_empty()).then(|| {
            let id = self.id("clip");
            let _ = writeln!(self.defs, r#"    <clipPath id="{id}"><path d="{}"/></clipPath>"#, path_d(&rf_model::local_path(n)));
            id
        });
        let inner = match &clip {
            Some(id) => {
                self.line(depth + 1, &format!(r#"<g clip-path="url(#{id})">"#));
                depth + 2
            }
            None => depth + 1,
        };
        let kids: Vec<(NodeId, Affine)> = n.children.iter().map(|c| (*c, Affine::IDENTITY)).collect();
        self.siblings(&kids, inner);
        if clip.is_some() {
            self.line(depth + 1, "</g>");
        }
        self.line(depth, "</g>");
    }

    /// Sibling nodes in order, each with the transform above its own. A visible mask among
    /// them is not drawn: the siblings after it go into a group clipped to its outline.
    fn siblings(&mut self, ids: &[(NodeId, Affine)], depth: usize) {
        let mut open = 0;
        for &(id, parent) in ids {
            match self.doc.get(id) {
                Some(m) if m.is_mask && m.visible => {
                    let clip = self.id("mask");
                    let d = path_d(&rf_model::local_path(m));
                    let t = matrix(parent * m.transform);
                    let _ = writeln!(self.defs, r#"    <clipPath id="{clip}"><path transform="{t}" d="{d}"/></clipPath>"#);
                    self.line(depth + open, &format!(r#"<g clip-path="url(#{clip})" data-mask="{}">"#, esc(&m.name)));
                    open += 1;
                }
                _ => self.node(id, parent, depth + open),
            }
        }
        for k in (0..open).rev() {
            self.line(depth + k, "</g>");
        }
    }

    /// The node's outline as an element, without paint attributes.
    fn outline(n: &Node) -> String {
        let (w, h) = (n.size.width, n.size.height);
        match &n.props {
            NodeProps::None | NodeProps::Text(_) => format!(r#"<rect width="{}" height="{}""#, num(w), num(h)),
            NodeProps::RoundedRect { radii } if radii.iter().all(|r| *r == radii[0]) => {
                let r = radii[0].min(w / 2.0).min(h / 2.0);
                let rx = if r > 0.0 { format!(r#" rx="{}""#, num(r)) } else { String::new() };
                format!(r#"<rect width="{}" height="{}"{rx}"#, num(w), num(h))
            }
            NodeProps::Ellipse => format!(r#"<ellipse cx="{}" cy="{}" rx="{}" ry="{}""#, num(w / 2.0), num(h / 2.0), num(w / 2.0), num(h / 2.0)),
            NodeProps::Line => format!(r#"<line x1="0" y1="0" x2="{}" y2="0""#, num(w)),
            _ => format!(r#"<path d="{}""#, path_d(&rf_model::local_path(n))),
        }
    }

    fn shape(&mut self, n: &Node, depth: usize) {
        let el = Self::outline(n);
        for p in n.fills.iter().filter(|p| p.visible() && p.opacity() > 0.0) {
            if p.image().is_some() {
                self.image_fill(n, p, &el, depth);
            } else if let Some(fill) = self.paint_attr("fill", p, n) {
                self.line(depth, &format!("{el} {fill}/>"));
            }
        }
        for s in n.strokes.iter().filter(|s| s.paint.visible() && s.paint.opacity() > 0.0 && s.width > 0.0) {
            let Some(stroke) = self.paint_attr("stroke", &s.paint, n) else { continue };
            let cap = match s.cap {
                StrokeCap::Butt => "butt",
                StrokeCap::Round => "round",
                StrokeCap::Square => "square",
            };
            let join = match s.join {
                StrokeJoin::Miter => "miter",
                StrokeJoin::Round => "round",
                StrokeJoin::Bevel => "bevel",
            };
            let mut a = format!(
                r#"fill="none" {stroke} stroke-width="{}" stroke-linecap="{cap}" stroke-linejoin="{join}" stroke-miterlimit="{}""#,
                num(s.width),
                num(s.miter_limit)
            );
            if !s.dashes.is_empty() {
                let d: Vec<String> = s.dashes.iter().map(|v| num(*v)).collect();
                let _ = write!(a, r#" stroke-dasharray="{}" stroke-dashoffset="{}""#, d.join(" "), num(s.dash_offset));
            }
            self.line(depth, &format!("{el} {a}/>"));
        }
    }

    /// `fill="…" fill-opacity="…"` (or stroke) for a solid or gradient paint; `None` for
    /// image paints. Angular gradients, which SVG lacks, become their first colour.
    fn paint_attr(&mut self, what: &str, p: &Paint, n: &Node) -> Option<String> {
        let op = p.opacity();
        let value = match p.base() {
            Paint::Solid(c) => {
                let a = c.a * op;
                return Some(if a < 1.0 {
                    format!(r#"{what}="{}" {what}-opacity="{}""#, hex(*c), num(f64::from(a)))
                } else {
                    format!(r#"{what}="{}""#, hex(*c))
                });
            }
            Paint::LinearGradient(g) => {
                let id = self.id("lg");
                let (a, b) = (unit(g.start, n), unit(g.end, n));
                let _ = writeln!(
                    self.defs,
                    r#"    <linearGradient id="{id}" gradientUnits="userSpaceOnUse" x1="{}" y1="{}" x2="{}" y2="{}">"#,
                    num(a.x),
                    num(a.y),
                    num(b.x),
                    num(b.y)
                );
                self.stops(g, op);
                self.defs.push_str("    </linearGradient>\n");
                id
            }
            Paint::RadialGradient(g) => {
                let id = self.id("rg");
                let r = (g.end - g.start).hypot();
                // A unit circle stretched to the node's box: rf's radial is an ellipse.
                let t = Affine::new([n.size.width * r, 0.0, 0.0, n.size.height * r, g.start.x * n.size.width, g.start.y * n.size.height]);
                let _ = writeln!(
                    self.defs,
                    r#"    <radialGradient id="{id}" gradientUnits="userSpaceOnUse" cx="0" cy="0" r="1" gradientTransform="{}">"#,
                    matrix(t)
                );
                self.stops(g, op);
                self.defs.push_str("    </radialGradient>\n");
                id
            }
            Paint::AngularGradient(_) => {
                let c = p.first_color();
                return Some(format!(r#"{what}="{}" {what}-opacity="{}""#, hex(c), num(f64::from(c.a * op))));
            }
            Paint::Image(_) | Paint::Styled { .. } => return None,
        };
        Some(format!(r#"{what}="url(#{value})""#))
    }

    fn stops(&mut self, g: &Gradient, op: f32) {
        for s in &g.stops {
            let _ = writeln!(
                self.defs,
                r#"      <stop offset="{}" stop-color="{}" stop-opacity="{}"/>"#,
                num(f64::from(s.offset)),
                hex(s.color),
                num(f64::from(s.color.a * op))
            );
        }
    }

    /// An image fill: Fill and Tile as a pattern filling the outline; Fit and Crop as the
    /// image itself clipped to the outline.
    fn image_fill(&mut self, n: &Node, p: &Paint, el: &str, depth: usize) {
        let Some(ip) = p.image() else { return };
        let Some(blob) = self.doc.image(&ip.image) else { return };
        let (iw, ih) = (f64::from(blob.width), f64::from(blob.height));
        let href = match rf_render::adjusted_png(self.doc, ip) {
            Some(png) => format!("data:image/png;base64,{}", base64_encode(&png)),
            None => format!("data:{};base64,{}", blob.format.mime(), base64_encode(&blob.bytes)),
        };
        let t = ip.image_to_local(n.size, iw, ih);
        let op = p.opacity();
        let opacity = if op < 1.0 { format!(r#" opacity="{}""#, num(f64::from(op))) } else { String::new() };
        let image = format!(r#"<image width="{}" height="{}" preserveAspectRatio="none" href="{href}"/>"#, num(iw), num(ih));
        match ip.mode {
            ImageScaleMode::Fill | ImageScaleMode::Tile => {
                let id = self.id("img");
                let _ = writeln!(
                    self.defs,
                    r#"    <pattern id="{id}" patternUnits="userSpaceOnUse" width="{}" height="{}" patternTransform="{}">{image}</pattern>"#,
                    num(iw),
                    num(ih),
                    matrix(t)
                );
                self.line(depth, &format!(r#"{el} fill="url(#{id})"{opacity}/>"#));
            }
            ImageScaleMode::Fit | ImageScaleMode::Crop => {
                let id = self.id("clip");
                let _ = writeln!(self.defs, r#"    <clipPath id="{id}">{el}/></clipPath>"#);
                self.line(depth, &format!(r#"<g clip-path="url(#{id})"{opacity}><g transform="{}">{image}</g></g>"#, matrix(t)));
            }
        }
    }

    /// Text as `<text>`, one `<tspan>` per line, first solid fill as its colour. Line
    /// positions approximate rf's layout (baseline at 0.8 em, `Auto` line height 1.2 em).
    fn text(&mut self, n: &Node, depth: usize) {
        let NodeProps::Text(t) = &n.props else { return };
        let fill = n.fills.iter().find(|p| p.visible() && p.solid_color().is_some());
        let Some(fill) = fill.and_then(|p| self.paint_attr("fill", p, n)) else { return };
        let size = t.font_size;
        let lh = match t.line_height {
            LineHeight::Auto => 1.2 * size,
            LineHeight::Percent(p) => f64::from(p) / 100.0 * size,
            LineHeight::Px(px) => f64::from(px),
        };
        let (x, anchor) = match t.align {
            TextAlign::Left | TextAlign::Justify => (0.0, "start"),
            TextAlign::Center => (n.size.width / 2.0, "middle"),
            TextAlign::Right => (n.size.width, "end"),
        };
        let family = if t.family.is_empty() { "sans-serif".to_string() } else { format!("{}, sans-serif", esc(&t.family)) };
        let style = if t.italic { r#" font-style="italic""# } else { "" };
        let mut deco = Vec::new();
        if t.underline {
            deco.push("underline");
        }
        if t.strikethrough {
            deco.push("line-through");
        }
        let deco = if deco.is_empty() { String::new() } else { format!(r#" text-decoration="{}""#, deco.join(" ")) };
        let spacing = if t.letter_spacing != 0.0 { format!(r#" letter-spacing="{}""#, num(f64::from(t.letter_spacing))) } else { String::new() };
        self.line(
            depth,
            &format!(
                r#"<text font-family="{family}" font-size="{}" font-weight="{}" text-anchor="{anchor}"{style}{deco}{spacing} {fill}>"#,
                num(size),
                t.weight
            ),
        );
        let content = t.display_content();
        for (i, l) in content.split('\n').enumerate() {
            let y = 0.8 * size + lh * i as f64;
            self.line(depth + 1, &format!(r#"<tspan x="{}" y="{}">{}</tspan>"#, num(x), num(y), esc(l)));
        }
        self.line(depth, "</text>");
    }
}

/// A unit-box point in the node's local space.
fn unit(p: Point, n: &Node) -> Point {
    Point::new(p.x * n.size.width, p.y * n.size.height)
}
