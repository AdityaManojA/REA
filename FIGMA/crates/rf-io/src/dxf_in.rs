//! ASCII DXF import: a white frame holding one group per layer. LINE, LWPOLYLINE, POLYLINE,
//! CIRCLE, ARC, ELLIPSE, SPLINE, TEXT, MTEXT and INSERT (blocks); 1 drawing unit = 1 world
//! unit, y flipped to point down. Other entities, dimensions and hatches are counted.

use std::collections::{BTreeMap, HashMap};
use std::f64::consts::TAU;

use kurbo::{Affine, BezPath, Ellipse, Point, Rect, Shape, Vec2};
use rf_model::{Color, NewNode, NodeId, NodeKind, Paint, Stroke, TextProps, MAX_FONT_SIZE, MIN_FONT_SIZE};

use crate::foreign::{Build, MAX_FOREIGN_NODES};
use crate::{bad, IoError};

/// Deepest block-in-block nesting expanded.
const MAX_BLOCK_DEPTH: usize = 8;

/// One entity: its type and group-code pairs.
struct Entity<'a> {
    kind: &'a str,
    codes: Vec<(i32, &'a str)>,
    /// POLYLINE only.
    vertices: Vec<Entity<'a>>,
}

impl<'a> Entity<'a> {
    fn get(&self, code: i32) -> Option<&'a str> {
        self.codes.iter().find(|c| c.0 == code).map(|c| c.1)
    }

    fn num(&self, code: i32) -> Option<f64> {
        self.get(code).and_then(|v| v.trim().parse().ok()).filter(|v: &f64| v.is_finite())
    }

    fn or(&self, code: i32, default: f64) -> f64 {
        self.num(code).unwrap_or(default)
    }

    fn point(&self, x: i32) -> Point {
        Point::new(self.or(x, 0.0), self.or(x + 10, 0.0))
    }

    /// Every point given by codes `x`, `x + 10`, in order.
    fn points(&self, x: i32) -> Vec<Point> {
        let mut out: Vec<Point> = Vec::new();
        for (code, v) in &self.codes {
            let v = v.trim().parse().ok().filter(|v: &f64| v.is_finite()).unwrap_or(0.0);
            if *code == x {
                out.push(Point::new(v, 0.0));
            } else if *code == x + 10 {
                if let Some(p) = out.last_mut() {
                    p.y = v;
                }
            }
        }
        out
    }
}

#[derive(Default)]
struct Drawing<'a> {
    /// Layer name to its colour and whether it is shown.
    layers: HashMap<&'a str, (Color, bool)>,
    blocks: HashMap<&'a str, (Point, Vec<Entity<'a>>)>,
    entities: Vec<Entity<'a>>,
}

fn parse(text: &str) -> Result<Drawing<'_>, IoError> {
    let mut lines = text.lines();
    let mut pairs = Vec::new();
    while let (Some(code), Some(value)) = (lines.next(), lines.next()) {
        let code: i32 = code.trim().parse().map_err(|_| bad("not an ASCII DXF file"))?;
        pairs.push((code, value.trim_end_matches('\r')));
    }
    // Split at the 0 codes.
    let mut items: Vec<Entity> = Vec::new();
    for (code, value) in pairs {
        if code == 0 {
            items.push(Entity { kind: value.trim(), codes: Vec::new(), vertices: Vec::new() });
        } else if let Some(e) = items.last_mut() {
            e.codes.push((code, value));
        }
    }
    let mut d = Drawing::default();
    let mut section = "";
    let mut block: Option<(&str, Point, Vec<Entity>)> = None;
    let mut polyline: Option<Entity> = None;
    for e in items {
        if let Some(mut p) = polyline.take() {
            match e.kind {
                "VERTEX" => {
                    p.vertices.push(e);
                    polyline = Some(p);
                    continue;
                }
                _ => {
                    match &mut block {
                        Some(b) => b.2.push(p),
                        None => d.entities.push(p),
                    }
                    if e.kind == "SEQEND" {
                        continue;
                    }
                }
            }
        }
        match e.kind {
            "SECTION" => section = e.get(2).map_or("", str::trim),
            "ENDSEC" => section = "",
            "LAYER" if section == "TABLES" => {
                let colour = e.num(62).unwrap_or(7.0) as i64;
                let frozen = e.num(70).unwrap_or(0.0) as i64 & 1 != 0;
                if let Some(name) = e.get(2) {
                    let rgb = e.num(420).map_or_else(|| aci(colour.unsigned_abs()), |v| true_color(v as u32));
                    d.layers.insert(name, (rgb, colour >= 0 && !frozen));
                }
            }
            "BLOCK" if section == "BLOCKS" => block = Some((e.get(2).unwrap_or(""), e.point(10), Vec::new())),
            "ENDBLK" => {
                if let Some((name, base, list)) = block.take() {
                    d.blocks.insert(name, (base, list));
                }
            }
            "POLYLINE" => polyline = Some(e),
            "EOF" | "SEQEND" => {}
            _ if section == "BLOCKS" => {
                if let Some(b) = &mut block {
                    b.2.push(e);
                }
            }
            _ if section == "ENTITIES" => d.entities.push(e),
            _ => {}
        }
    }
    Ok(d)
}

fn true_color(v: u32) -> Color {
    let f = |s: u32| f32::from((v >> s) as u8) / 255.0;
    Color { r: f(16), g: f(8), b: f(0), a: 1.0 }
}

/// The AutoCAD colour index: the nine standard colours, a hue wheel for 10..=249 and greys.
/// 7 ("white on black") is drawn black on the white frame.
fn aci(i: u64) -> Color {
    let rgb = |r, g, b| Color { r, g, b, a: 1.0 };
    match i {
        1 => rgb(1.0, 0.0, 0.0),
        2 => rgb(1.0, 0.8, 0.0),
        3 => rgb(0.0, 0.7, 0.0),
        4 => rgb(0.0, 0.7, 0.7),
        5 => rgb(0.0, 0.0, 1.0),
        6 => rgb(0.8, 0.0, 0.8),
        8 => rgb(0.5, 0.5, 0.5),
        9 => rgb(0.75, 0.75, 0.75),
        10..=249 => {
            let hue = ((i - 10) / 10) as f32 * 15.0;
            let value = [1.0, 0.8, 0.6, 0.5, 0.3][((i % 10) / 2) as usize];
            let sat = if i.is_multiple_of(2) { 1.0 } else { 0.5 };
            let channel = |n: f32| {
                let k = (n + hue / 60.0) % 6.0;
                value - value * sat * k.min(4.0 - k).clamp(0.0, 1.0)
            };
            rgb(channel(5.0), channel(3.0), channel(1.0))
        }
        250..=255 => {
            let v = (i - 250) as f32 * 0.15;
            rgb(v, v, v)
        }
        _ => rgb(0.0, 0.0, 0.0),
    }
}

/// Appends the arc of a polyline segment with `bulge` = tan(sweep / 4).
fn bulge_to(path: &mut BezPath, a: Point, b: Point, bulge: f64) {
    let chord = b - a;
    if bulge.abs() < 1e-9 || chord.hypot() < 1e-12 {
        path.line_to(b);
        return;
    }
    let sweep = 4.0 * bulge.atan();
    // The centre lies on the chord's bisector; positive bulge turns anticlockwise (y up).
    let centre = a.midpoint(b) + Vec2::new(-chord.y, chord.x) * ((1.0 - bulge * bulge) / (4.0 * bulge));
    let r = (a - centre).hypot();
    let start = (a - centre).atan2();
    path.extend(kurbo::Arc::new(centre, (r, r), start, sweep, 0.0).append_iter(r / 1000.0));
}

fn polyline(points: &[(Point, f64)], closed: bool) -> BezPath {
    let mut path = BezPath::new();
    let Some(&(first, _)) = points.first() else { return path };
    path.move_to(first);
    for w in points.windows(2) {
        bulge_to(&mut path, w[0].0, w[1].0, w[0].1);
    }
    if closed {
        if let Some(&(last, bulge)) = points.last() {
            bulge_to(&mut path, last, first, bulge);
        }
        path.close_path();
    }
    path
}

/// A (rational) B-spline as cubic segments: each knot span is interpolated at four points,
/// which is exact for non-rational splines of degree three or less.
fn spline(degree: usize, knots: &[f64], points: &[Point], weights: &[f64]) -> Option<BezPath> {
    let n = points.len();
    if degree == 0 || degree > 11 || n <= degree || knots.len() != n + degree + 1 || knots.windows(2).any(|w| w[0] > w[1]) {
        return None;
    }
    let weight = |i: usize| weights.get(i).copied().filter(|w| *w > 0.0).unwrap_or(1.0);
    // De Boor in homogeneous coordinates, within span `k`.
    let eval = |k: usize, t: f64| {
        let mut d: Vec<[f64; 3]> = (0..=degree)
            .map(|j| {
                let i = k - degree + j;
                let w = weight(i);
                [points[i].x * w, points[i].y * w, w]
            })
            .collect();
        for r in 1..=degree {
            for j in (r..=degree).rev() {
                let lo = knots[j + k - degree];
                let span = knots[j + 1 + k - r] - lo;
                let a = if span > 0.0 { (t - lo) / span } else { 0.0 };
                let previous = d[j - 1];
                for (v, p) in d[j].iter_mut().zip(previous) {
                    *v = (1.0 - a) * p + a * *v;
                }
            }
        }
        Point::new(d[degree][0] / d[degree][2], d[degree][1] / d[degree][2])
    };
    let exact = degree <= 3 && weights.iter().all(|w| (w - 1.0).abs() < 1e-9);
    let pieces = if exact { 1 } else { 8 };
    let mut path = BezPath::new();
    for k in degree..n {
        let (a, b) = (knots[k], knots[k + 1]);
        if b <= a {
            continue;
        }
        let h = (b - a) / f64::from(pieces);
        for i in 0..pieces {
            let t = a + h * f64::from(i);
            let p = [0.0, 1.0, 2.0, 3.0].map(|s| eval(k, t + h * s / 3.0).to_vec2());
            if path.elements().is_empty() {
                path.move_to(p[0].to_point());
            }
            // The cubic through four evenly spaced points.
            let c1 = (p[0] * -5.0 + p[1] * 18.0 - p[2] * 9.0 + p[3] * 2.0) / 6.0;
            let c2 = (p[0] * 2.0 - p[1] * 9.0 + p[2] * 18.0 - p[3] * 5.0) / 6.0;
            path.curve_to(c1.to_point(), c2.to_point(), p[3].to_point());
        }
    }
    (!path.elements().is_empty()).then_some(path)
}

/// The outline of a curve entity in drawing coordinates.
fn outline(e: &Entity) -> Option<BezPath> {
    // Entities drawn in a mirrored object plane (extrusion pointing away) flip x.
    let mirror = if e.or(230, 1.0) < 0.0 && !matches!(e.kind, "LINE" | "ELLIPSE" | "SPLINE") {
        Affine::scale_non_uniform(-1.0, 1.0)
    } else {
        Affine::IDENTITY
    };
    let flag = e.or(70, 0.0) as i64;
    let mut path = match e.kind {
        "LINE" => {
            let mut p = BezPath::new();
            p.move_to(e.point(10));
            p.line_to(e.point(11));
            p
        }
        "LWPOLYLINE" => {
            let mut pts: Vec<(Point, f64)> = Vec::new();
            for (code, v) in &e.codes {
                let v = v.trim().parse().ok().filter(|v: &f64| v.is_finite()).unwrap_or(0.0);
                match (*code, pts.last_mut()) {
                    (10, _) => pts.push((Point::new(v, 0.0), 0.0)),
                    (20, Some(p)) => p.0.y = v,
                    (42, Some(p)) => p.1 = v,
                    _ => {}
                }
            }
            polyline(&pts, flag & 1 != 0)
        }
        // Meshes (flags 16 and 64) are not outlines.
        "POLYLINE" if flag & (16 | 64) == 0 => {
            let pts: Vec<(Point, f64)> = e
                .vertices
                .iter()
                // Spline frame control points are not on the curve.
                .filter(|v| v.or(70, 0.0) as i64 & 16 == 0)
                .map(|v| (v.point(10), v.or(42, 0.0)))
                .collect();
            polyline(&pts, flag & 1 != 0)
        }
        "CIRCLE" => {
            let r = e.num(40).filter(|r| *r > 0.0)?;
            Ellipse::new(e.point(10), (r, r), 0.0).to_path(r / 1000.0)
        }
        "ARC" => {
            let r = e.num(40).filter(|r| *r > 0.0)?;
            let start = e.or(50, 0.0).to_radians();
            let sweep = (e.or(51, 360.0).to_radians() - start).rem_euclid(TAU);
            let sweep = if sweep == 0.0 { TAU } else { sweep };
            kurbo::Arc::new(e.point(10), (r, r), start, sweep, 0.0).to_path(r / 1000.0)
        }
        "ELLIPSE" => {
            let major = e.point(11).to_vec2();
            let (rx, ratio) = (major.hypot(), e.or(40, 1.0));
            if !(rx > 0.0 && ratio > 0.0) {
                return None;
            }
            let start = e.or(41, 0.0);
            let mut sweep = (e.or(42, TAU) - start).rem_euclid(TAU);
            if sweep < 1e-9 {
                sweep = TAU;
            }
            // Clockwise when the normal points away.
            let side = if e.or(230, 1.0) < 0.0 { -1.0 } else { 1.0 };
            let radii = Vec2::new(rx, rx * ratio * side);
            let unit = kurbo::Arc::new(Point::ZERO, (1.0, 1.0), start, sweep, 0.0).to_path(1e-4);
            let shape = Affine::translate(e.point(10).to_vec2()) * Affine::rotate(major.atan2()) * Affine::scale_non_uniform(radii.x, radii.y);
            shape * unit
        }
        "SPLINE" => {
            let knots: Vec<f64> = e.codes.iter().filter(|c| c.0 == 40).filter_map(|c| c.1.trim().parse().ok()).collect();
            let weights: Vec<f64> = e.codes.iter().filter(|c| c.0 == 41).filter_map(|c| c.1.trim().parse().ok()).collect();
            let control = e.points(10);
            match spline(e.or(71, 3.0) as usize, &knots, &control, &weights) {
                Some(p) => p,
                None => polyline(&e.points(11).into_iter().map(|p| (p, 0.0)).collect::<Vec<_>>(), flag & 1 != 0),
            }
        }
        _ => return None,
    };
    path.apply_affine(mirror);
    Some(path)
}

/// TEXT and MTEXT control sequences removed.
fn plain_text(kind: &str, s: &str) -> String {
    let s = s.replace("%%d", "\u{b0}").replace("%%D", "\u{b0}").replace("%%p", "\u{b1}").replace("%%P", "\u{b1}");
    let s = s.replace("%%c", "\u{d8}").replace("%%C", "\u{d8}").replace("%%u", "").replace("%%U", "").replace("%%%", "%");
    if kind != "MTEXT" {
        return s;
    }
    let mut out = String::new();
    let mut chars = s.chars();
    while let Some(c) = chars.next() {
        match c {
            '{' | '}' => {}
            '\\' => match chars.next() {
                Some('P') => out.push('\n'),
                Some('~') => out.push(' '),
                Some(c @ ('\\' | '{' | '}')) => out.push(c),
                Some('L' | 'l' | 'O' | 'o' | 'K' | 'k' | 'N') => {}
                // Codes with a value end at a semicolon.
                Some(_) => for c in chars.by_ref() {
                    if c == ';' {
                        break;
                    }
                },
                None => {}
            },
            c => out.push(c),
        }
    }
    out
}

struct Converter<'a, 'b, 'c> {
    b: &'b mut Build<'c>,
    d: &'a Drawing<'a>,
    frame: NodeId,
    groups: BTreeMap<String, NodeId>,
    width: f64,
    expanded: usize,
}

/// What a block reference passes down to its entities.
#[derive(Clone, Copy)]
struct Inherit<'a> {
    at: Affine,
    layer: &'a str,
    colour: Color,
}

impl<'a> Converter<'a, '_, '_> {
    fn colour(&self, e: &Entity, layer: &str, block: Color) -> Color {
        if let Some(v) = e.num(420) {
            return true_color(v as u32);
        }
        match e.num(62).map(|v| v as i64) {
            Some(0) => block,
            Some(i) if i != 256 => aci(i.unsigned_abs()),
            _ => self.d.layers.get(layer).map_or_else(|| aci(7), |l| l.0),
        }
    }

    fn group(&mut self, layer: &str) -> Result<NodeId, IoError> {
        if let Some(&g) = self.groups.get(layer) {
            return Ok(g);
        }
        let g = self.b.add(self.frame, NewNode::new(NodeKind::Group, layer, kurbo::Size::ZERO))?;
        if let Some(n) = self.b.doc.get_mut(g) {
            n.visible = self.d.layers.get(layer).is_none_or(|l| l.1);
        }
        self.groups.insert(layer.to_string(), g);
        Ok(g)
    }

    fn entities(&mut self, list: &'a [Entity<'a>], ctx: Inherit<'a>, depth: usize) -> Result<(), IoError> {
        for e in list {
            // Paper space (layout) entities would overlap the model.
            if e.or(67, 0.0) != 0.0 {
                self.b.skip("paper space entity");
                continue;
            }
            self.expanded += 1;
            if self.expanded > MAX_FOREIGN_NODES * 4 {
                return Err(bad("the drawing expands to too many entities"));
            }
            let own = e.get(8).unwrap_or("0");
            let layer = if depth > 0 && own == "0" { ctx.layer } else { own };
            let colour = self.colour(e, layer, ctx.colour);
            match e.kind {
                "TEXT" | "MTEXT" => self.text(e, ctx.at, layer, colour)?,
                "INSERT" => {
                    let Some((base, block)) = e.get(2).and_then(|n| self.d.blocks.get(n)) else {
                        self.b.skip("missing block");
                        continue;
                    };
                    if depth >= MAX_BLOCK_DEPTH {
                        self.b.skip("deeply nested block");
                        continue;
                    }
                    let at = ctx.at
                        * Affine::translate(e.point(10).to_vec2())
                        * Affine::rotate(e.or(50, 0.0).to_radians())
                        * Affine::scale_non_uniform(e.or(41, 1.0), e.or(42, 1.0))
                        * Affine::translate(-base.to_vec2());
                    if e.or(70, 1.0) > 1.0 || e.or(71, 1.0) > 1.0 {
                        self.b.skip("block array (first copy only)");
                    }
                    self.entities(block, Inherit { at, layer, colour }, depth + 1)?;
                }
                _ => match outline(e) {
                    Some(mut path) => {
                        path.apply_affine(ctx.at);
                        let group = self.group(layer)?;
                        let stroke = Stroke::new(Paint::Solid(colour), self.width);
                        self.b.vector(group, e.kind, path, Vec::new(), vec![stroke])?;
                    }
                    None => self.b.skip("unsupported entity"),
                },
            }
        }
        Ok(())
    }

    fn text(&mut self, e: &Entity, at: Affine, layer: &str, colour: Color) -> Result<(), IoError> {
        let raw: String = e.codes.iter().filter(|c| c.0 == 3).chain(e.codes.iter().filter(|c| c.0 == 1)).map(|c| c.1).collect();
        let content = plain_text(e.kind, &raw);
        if content.trim().is_empty() {
            return Ok(());
        }
        let size = e.or(40, 1.0).abs().clamp(MIN_FONT_SIZE, MAX_FONT_SIZE);
        let angle = match (e.kind, e.num(11)) {
            ("MTEXT", Some(_)) => e.point(11).to_vec2().atan2(),
            _ => e.or(50, 0.0).to_radians(),
        };
        let props = TextProps::new(content, size);
        let measured = rf_render::measure_text(&props, 0.0);
        // Where the insertion point sits in the text box, as fractions of it.
        let (fx, fy) = if e.kind == "MTEXT" {
            let a = (e.or(71, 1.0) as i64 - 1).clamp(0, 8);
            ((a % 3) as f64 / 2.0, (a / 3) as f64 / 2.0)
        } else {
            let h = match e.or(72, 0.0) as i64 {
                1 | 4 => 0.5,
                2 => 1.0,
                _ => 0.0,
            };
            (h, 0.8)
        };
        // TEXT with a justification is anchored at its second point.
        let justified = e.kind == "TEXT" && (e.or(72, 0.0) != 0.0 || e.or(73, 0.0) != 0.0);
        let anchor = if justified && e.num(11).is_some() { e.point(11) } else { e.point(10) };
        // Text stays upright in y-down space; the rotation turns the other way there.
        let full = flip() * at;
        let dir = full * (anchor + Vec2::from_angle(angle)) - full * anchor;
        let transform = Affine::translate((full * anchor).to_vec2())
            * Affine::rotate(dir.atan2())
            * Affine::translate((-fx * measured.width, -fy * measured.height));
        let group = self.group(layer)?;
        self.b.text(group, "Text", props, transform, Some(measured), vec![Paint::Solid(colour)])?;
        Ok(())
    }
}

fn flip() -> Affine {
    Affine::scale_non_uniform(1.0, -1.0)
}

pub(crate) fn import(b: &mut Build, bytes: &[u8], name: &str) -> Result<(), IoError> {
    if bytes.starts_with(b"AutoCAD Binary DXF") {
        return Err(bad("binary DXF is not supported: save the drawing as ASCII DXF"));
    }
    // Old files use the drawing's code page; anything not UTF-8 is replaced.
    let text = String::from_utf8_lossy(bytes);
    let d = parse(&text)?;
    let frame = b.add(b.page(), NewNode::new(NodeKind::Frame, name, kurbo::Size::ZERO))?;
    let extent = |list: &[Entity]| {
        list.iter().filter_map(outline).map(|p| p.bounding_box()).reduce(|a, c| a.union(c))
    };
    // Line width relative to the drawing, so small drawings are not swamped.
    let size = extent(&d.entities).map_or(0.0, |r| r.width().max(r.height()));
    let width = if size > 0.0 { (size / 500.0).clamp(0.001, 1.0) } else { 1.0 };
    let mut c = Converter { b, d: &d, frame, groups: BTreeMap::new(), width, expanded: 0 };
    c.entities(&d.entities, Inherit { at: Affine::IDENTITY, layer: "0", colour: aci(7) }, 0)?;
    let groups: Vec<NodeId> = c.groups.values().copied().collect();
    // Entities were placed in drawing coordinates (text already flipped): flip the outlines,
    // then fit the frame around everything.
    for &g in &groups {
        for id in b.doc.children(g).to_vec() {
            let Some(n) = b.doc.get_mut(id) else { continue };
            if let rf_model::NodeProps::Vector { path } = &mut n.props {
                let mut p = flip() * n.transform * path.clone();
                let bb = p.bounding_box();
                p.apply_affine(Affine::translate(-bb.origin().to_vec2()));
                *path = p;
                n.transform = Affine::translate(bb.origin().to_vec2());
                n.size = bb.size();
            }
        }
    }
    let bounds: Option<Rect> = groups
        .iter()
        .flat_map(|g| b.doc.children(*g))
        .filter_map(|id| b.doc.get(*id))
        .map(|n| n.transform.transform_rect_bbox(n.size.to_rect()))
        .reduce(|a, c| a.union(c));
    let Some(bounds) = bounds else {
        let _ = b.doc.remove(frame);
        return Ok(());
    };
    let pad = (bounds.width().max(bounds.height()) * 0.02).max(1.0);
    let bounds = bounds.inflate(pad, pad);
    for &g in &groups {
        if let Some(n) = b.doc.get_mut(g) {
            n.transform = Affine::translate(-bounds.origin().to_vec2());
        }
    }
    if let Some(n) = b.doc.get_mut(frame) {
        n.size = bounds.size();
        n.fills = vec![Paint::Solid(Color { r: 1.0, g: 1.0, b: 1.0, a: 1.0 })];
    }
    Ok(())
}
