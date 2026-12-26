//! SVG `<text>` for the SVG import. The parser in use drops text (it has no fonts), so before
//! parsing each `<text>` element is read here (content, `<tspan>` styles, position) and
//! replaced by a thin placeholder rectangle at its start point (its height numbers the
//! text) carrying the text's transform and paint attributes (its id goes on a group around
//! it). The parser then places the placeholder like any shape (transforms, groups, `<use>`,
//! CSS fill), and the converter turns it back into an editable text layer.
//!
//! Limits: one position per text (the first `x`/`y`; `dx`/`dy`, rotation and text on a path
//! are not followed); a `<tspan>` with its own `x` and `y` (or `dy`) starts a new line; CSS
//! style sheets reach the text's fill (through the placeholder) but not its font settings.

use rf_model::{Color, RunStyle, StyleRun, TextAlign, MAX_FAMILY_CHARS, MAX_FONT_SIZE, MAX_FONT_WEIGHT, MAX_SPACING, MIN_FONT_SIZE, MIN_FONT_WEIGHT};
use usvg::roxmltree::{Document, Node, ParsingOptions};

/// Id of the placeholders (the parser drops it on copies made by `<use>`).
pub(crate) const PLACEHOLDER: &str = "rf-svg-text-placeholder";
/// Width of every placeholder; its height is the text's index + 1.
pub(crate) const MARK_WIDTH: f64 = 1.0 / 1024.0;

/// The text index of a placeholder path with id `id` and size `w` × `h`, if it is one.
pub(crate) fn placeholder_index(id: &str, w: f64, h: f64) -> Option<usize> {
    let marked = (id.is_empty() || id == PLACEHOLDER) && (w - MARK_WIDTH).abs() < 1e-9 && h >= 1.0 && (h - h.round()).abs() < 1e-6;
    marked.then(|| h.round() as usize - 1)
}

const SVG_NS: &str = "http://www.w3.org/2000/svg";
const XML_NS: &str = "http://www.w3.org/XML/1998/namespace";

/// One `<text>` element, ready to become a text layer.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct SvgText {
    pub content: String,
    /// The text element's own character style (family, weight, size, ...).
    pub base: RunStyle,
    /// Overrides of `<tspan>`s that differ from `base`, on `content`'s byte ranges.
    pub runs: Vec<StyleRun>,
    /// `text-anchor`: start (left), middle (center) or end (right).
    pub align: TextAlign,
}

/// The SVG with its texts replaced by placeholders, the texts by placeholder index, and how
/// many texts were left out because they sit where placeholders cannot (clip paths, masks,
/// patterns, markers).
pub(crate) struct Prepared {
    pub svg: String,
    pub texts: Vec<SvgText>,
    pub unplaced: usize,
    pub on_path: usize,
}

fn is_svg(n: &Node) -> bool {
    n.is_element() && n.tag_name().namespace().is_none_or(|ns| ns == SVG_NS)
}

fn named(n: &Node, name: &str) -> bool {
    is_svg(n) && n.tag_name().name() == name
}

/// `name` set on `n` itself: in its `style` attribute, else as an attribute.
fn own<'a>(n: &Node<'a, '_>, name: &str) -> Option<&'a str> {
    let from_style = n.attribute("style").and_then(|s| {
        s.split(';').filter_map(|d| d.split_once(':')).filter(|(k, _)| k.trim() == name).map(|(_, v)| v.trim()).next_back()
    });
    from_style.or_else(|| n.attribute(name).map(str::trim)).filter(|v| !v.is_empty() && *v != "inherit")
}

/// `name` on `n` or its nearest ancestor that sets it.
fn inherited<'a>(n: &Node<'a, '_>, name: &str) -> Option<&'a str> {
    n.ancestors().filter(Node::is_element).find_map(|a| own(&a, name))
}

/// The number at the start of `s` ("12px" gives 12, "1.5em" 1.5).
fn number(s: &str) -> Option<f64> {
    let s = s.trim();
    let b = s.as_bytes();
    let mut end = usize::from(matches!(b.first(), Some(b'-' | b'+')));
    while end < b.len() && (b[end].is_ascii_digit() || b[end] == b'.') {
        end += 1;
    }
    // An exponent only when digits follow ("1e3", not the "e" of "em").
    if end < b.len() && matches!(b[end], b'e' | b'E') {
        let mut k = end + 1 + usize::from(matches!(b.get(end + 1), Some(b'-' | b'+')));
        if b.get(k).is_some_and(u8::is_ascii_digit) {
            while b.get(k).is_some_and(u8::is_ascii_digit) {
                k += 1;
            }
            end = k;
        }
    }
    s[..end].parse::<f64>().ok().filter(|v| v.is_finite())
}

/// The first number of a coordinate list attribute (`x="10 20"` gives 10).
fn first_coord(n: &Node, name: &str) -> Option<f64> {
    n.attribute(name)?.split(|c: char| c == ',' || c.is_whitespace()).find(|s| !s.is_empty()).and_then(number)
}

/// The computed font size of `n`, in user units.
fn font_size(n: &Node) -> f64 {
    let parent = n.parent_element().map_or(16.0, |p| font_size(&p));
    let Some(v) = own(n, "font-size") else { return parent };
    let keyword = match v {
        "xx-small" => Some(9.0),
        "x-small" => Some(10.0),
        "small" => Some(13.0),
        "medium" => Some(16.0),
        "large" => Some(18.0),
        "x-large" => Some(24.0),
        "xx-large" => Some(32.0),
        "smaller" => Some(parent / 1.2),
        "larger" => Some(parent * 1.2),
        _ => None,
    };
    let size = keyword.or_else(|| {
        let x = number(v)?;
        Some(if v.ends_with("em") {
            x * parent
        } else if v.ends_with('%') {
            x / 100.0 * parent
        } else if v.ends_with("pt") {
            x * 4.0 / 3.0
        } else {
            x
        })
    });
    size.unwrap_or(parent).clamp(MIN_FONT_SIZE, MAX_FONT_SIZE)
}

/// A colour in `#rgb`, `#rrggbb`, `rgb(r, g, b)` or one of the basic names; `None` for
/// anything else (gradients, `currentColor`, unknown names).
pub(crate) fn parse_color(v: &str) -> Option<Color> {
    let v = v.trim();
    let rgb = |r: u8, g: u8, b: u8| Color { r: f32::from(r) / 255.0, g: f32::from(g) / 255.0, b: f32::from(b) / 255.0, a: 1.0 };
    if let Some(h) = v.strip_prefix('#') {
        let d = |s: &str| u8::from_str_radix(s, 16).ok();
        return match h.len() {
            3 => {
                let c: Vec<u8> = h.chars().filter_map(|c| c.to_digit(16)).map(|x| x as u8 * 17).collect();
                (c.len() == 3).then(|| rgb(c[0], c[1], c[2]))
            }
            6 => Some(rgb(d(&h[0..2])?, d(&h[2..4])?, d(&h[4..6])?)),
            _ => None,
        };
    }
    if let Some(inner) = v.strip_prefix("rgb(").and_then(|s| s.strip_suffix(')')) {
        let parts: Vec<f64> = inner.split(',').filter_map(number).collect();
        let pct = inner.contains('%');
        let ch = |x: f64| (if pct { x * 2.55 } else { x }).round().clamp(0.0, 255.0) as u8;
        return (parts.len() == 3).then(|| rgb(ch(parts[0]), ch(parts[1]), ch(parts[2])));
    }
    Some(match v.to_ascii_lowercase().as_str() {
        "black" => rgb(0, 0, 0),
        "white" => rgb(255, 255, 255),
        "red" => rgb(255, 0, 0),
        "green" => rgb(0, 128, 0),
        "lime" => rgb(0, 255, 0),
        "blue" => rgb(0, 0, 255),
        "yellow" => rgb(255, 255, 0),
        "orange" => rgb(255, 165, 0),
        "purple" => rgb(128, 0, 128),
        "gray" | "grey" => rgb(128, 128, 128),
        "silver" => rgb(192, 192, 192),
        "navy" => rgb(0, 0, 128),
        "teal" => rgb(0, 128, 128),
        "maroon" => rgb(128, 0, 0),
        _ => return None,
    })
}

/// The character style of element `n` (fill only as a plain colour).
fn style_of(n: &Node) -> RunStyle {
    let family = inherited(n, "font-family").map(|f| {
        let first = f.split(',').next().unwrap_or("").trim().trim_matches(|c| c == '\'' || c == '"').trim();
        let generic = matches!(first, "serif" | "sans-serif" | "monospace" | "cursive" | "fantasy" | "system-ui");
        if generic { String::new() } else { first.chars().take(MAX_FAMILY_CHARS).collect() }
    });
    let weight = inherited(n, "font-weight").map(|w| match w {
        "bold" | "bolder" => 700,
        "lighter" => 300,
        "normal" => 400,
        _ => number(w).map_or(400, |x| (x.round() as u16).clamp(MIN_FONT_WEIGHT, MAX_FONT_WEIGHT)),
    });
    let decoration = inherited(n, "text-decoration").unwrap_or("");
    RunStyle {
        family,
        weight,
        italic: inherited(n, "font-style").map(|s| s == "italic" || s == "oblique"),
        font_size: Some(font_size(n)),
        fill: inherited(n, "fill").and_then(parse_color),
        underline: Some(decoration.contains("underline")),
        strikethrough: Some(decoration.contains("line-through")),
        letter_spacing: inherited(n, "letter-spacing").and_then(number).map(|x| x.clamp(-f64::from(MAX_SPACING), f64::from(MAX_SPACING)) as f32),
    }
}

/// `s`'s values that differ from `base` (`None` where equal).
fn diff(s: &RunStyle, base: &RunStyle) -> RunStyle {
    fn d<T: PartialEq + Clone>(a: &Option<T>, b: &Option<T>) -> Option<T> {
        (a != b).then(|| a.clone()).flatten()
    }
    RunStyle {
        family: d(&s.family, &base.family),
        weight: d(&s.weight, &base.weight),
        italic: d(&s.italic, &base.italic),
        font_size: d(&s.font_size, &base.font_size),
        fill: d(&s.fill, &base.fill),
        underline: d(&s.underline, &base.underline),
        strikethrough: d(&s.strikethrough, &base.strikethrough),
        letter_spacing: d(&s.letter_spacing, &base.letter_spacing),
    }
}

struct Collect {
    chars: Vec<(char, usize)>,
    styles: Vec<RunStyle>,
    preserve: bool,
    on_path: bool,
}

impl Collect {
    fn push_str(&mut self, s: &str, style: usize) {
        for c in s.chars() {
            let c = match c {
                '\n' | '\r' if !self.preserve => continue,
                '\n' | '\r' | '\t' => ' ',
                c => c,
            };
            let prev = self.chars.last().map(|(p, _)| *p);
            if c == ' ' && !self.preserve && matches!(prev, None | Some(' ') | Some('\n')) {
                continue;
            }
            self.chars.push((c, style));
        }
    }

    /// Ends the line (the break takes the style of the text before it).
    fn new_line(&mut self) {
        while self.chars.last().is_some_and(|(c, _)| *c == ' ') {
            self.chars.pop();
        }
        if let Some(&(_, style)) = self.chars.last() {
            self.chars.push(('\n', style));
        }
    }

    fn walk(&mut self, el: Node, style: usize) {
        for c in el.children() {
            if c.is_text() {
                self.push_str(c.text().unwrap_or(""), style);
            } else if is_svg(&c) && matches!(c.tag_name().name(), "tspan" | "a" | "textPath") {
                self.on_path |= c.tag_name().name() == "textPath";
                let s = self.styles.len();
                self.styles.push(style_of(&c));
                if c.attribute("x").is_some() && (c.attribute("y").is_some() || c.attribute("dy").is_some()) {
                    self.new_line();
                }
                self.walk(c, s);
            }
        }
    }
}

/// The text of `<text>` element `t` (`None` when it holds only white space).
fn read_text(t: Node) -> Option<(SvgText, bool)> {
    let base = style_of(&t);
    let preserve = t.ancestors().find_map(|a| a.attribute((XML_NS, "space"))) == Some("preserve");
    let mut c = Collect { chars: Vec::new(), styles: vec![base.clone()], preserve, on_path: false };
    c.walk(t, 0);
    while c.chars.last().is_some_and(|(ch, _)| *ch == ' ' || *ch == '\n') {
        c.chars.pop();
    }
    if c.chars.is_empty() {
        return None;
    }
    let mut content = String::new();
    let mut runs: Vec<StyleRun> = Vec::new();
    for (ch, s) in &c.chars {
        let start = content.len();
        content.push(*ch);
        let style = diff(&c.styles[*s], &base);
        match runs.last_mut() {
            Some(r) if r.end == start && r.style == style => r.end = content.len(),
            _ => runs.push(StyleRun { start, end: content.len(), style }),
        }
    }
    runs.retain(|r| !r.style.is_empty());
    let align = match inherited(&t, "text-anchor") {
        Some("middle") => TextAlign::Center,
        Some("end") => TextAlign::Right,
        _ => TextAlign::Left,
    };
    Some((SvgText { content, base, runs, align }, c.on_path))
}

/// Replaces the `<text>` elements of `svg` by placeholders (see the module docs). Text that
/// cannot be parsed as XML is returned unchanged for the SVG parser to report.
pub(crate) fn prepare(svg: &str) -> Prepared {
    let unchanged = || Prepared { svg: svg.to_string(), texts: Vec::new(), unplaced: 0, on_path: 0 };
    let opt = ParsingOptions { allow_dtd: true, ..ParsingOptions::default() };
    let Ok(doc) = Document::parse_with_options(svg, opt) else { return unchanged() };
    let mut out = Prepared { svg: String::with_capacity(svg.len()), texts: Vec::new(), unplaced: 0, on_path: 0 };
    let mut at = 0;
    for t in doc.descendants().filter(|n| named(n, "text")) {
        // Nested texts are part of their outer one.
        if t.ancestors().skip(1).any(|a| named(&a, "text")) {
            continue;
        }
        if t.ancestors().any(|a| ["clipPath", "mask", "pattern", "marker"].iter().any(|k| named(&a, k))) {
            out.unplaced += 1;
            continue;
        }
        let range = t.range();
        if range.start < at || !svg.is_char_boundary(range.start) || !svg.is_char_boundary(range.end) {
            continue;
        }
        out.svg.push_str(&svg[at..range.start]);
        at = range.end;
        let Some((text, on_path)) = read_text(t) else { continue };
        out.on_path += usize::from(on_path);
        let first = t.descendants().filter(|d| named(d, "tspan"));
        let x = first_coord(&t, "x").or_else(|| first.clone().find_map(|d| first_coord(&d, "x"))).unwrap_or(0.0);
        let y = first_coord(&t, "y").or_else(|| first.clone().find_map(|d| first_coord(&d, "y"))).unwrap_or(0.0);
        let mut attrs = String::new();
        for name in ["transform", "class", "style", "fill", "fill-opacity", "stroke", "stroke-opacity", "opacity", "visibility", "display"] {
            if let Some(v) = t.attribute(name) {
                attrs.push_str(&format!(" {name}=\"{}\"", escape(v)));
            }
        }
        let rect = format!("<rect id=\"{PLACEHOLDER}\" x=\"{x}\" y=\"{y}\" width=\"{MARK_WIDTH}\" height=\"{}\"{attrs}/>", out.texts.len() + 1);
        // The text's own id stays on a group around it, for `<use>` and CSS.
        match t.attribute("id") {
            Some(id) => out.svg.push_str(&format!("<g id=\"{}\">{rect}</g>", escape(id))),
            None => out.svg.push_str(&rect),
        }
        out.texts.push(text);
    }
    out.svg.push_str(&svg[at..]);
    out
}

fn escape(v: &str) -> String {
    v.replace('&', "&amp;").replace('"', "&quot;").replace('<', "&lt;")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn texts_become_placeholders_with_their_content_and_styles() {
        let svg = r##"<svg xmlns="http://www.w3.org/2000/svg" font-family="'Open Sans', sans-serif">
            <text x="10 20" y="30" font-size="20" fill="#ff0000" text-anchor="middle" transform="rotate(5)">
              Hello <tspan font-weight="bold" fill="#00f">big</tspan>
              world
            </text>
            <clipPath id="c"><text>clip</text></clipPath>
            <text x="0" y="0"><tspan x="0" y="10">one</tspan><tspan x="0" dy="1.2em" style="font-style:italic">two</tspan></text>
            <text>   </text>
        </svg>"##;
        let p = prepare(svg);
        assert_eq!(p.texts.len(), 2);
        assert_eq!(p.unplaced, 1);
        assert!(p.svg.contains(&format!(r##"<rect id="{PLACEHOLDER}" x="10" y="30" width="{MARK_WIDTH}" height="1" transform="rotate(5)" fill="#ff0000"/>"##)), "{}", p.svg);
        assert!(!p.svg.contains("Hello") && p.svg.contains("<text>clip</text>") && !p.svg.contains("   </text>"));
        let a = &p.texts[0];
        assert_eq!(a.content, "Hello big world");
        assert_eq!(a.align, TextAlign::Center);
        assert_eq!((a.base.family.as_deref(), a.base.font_size, a.base.fill), (Some("Open Sans"), Some(20.0), parse_color("red")));
        assert_eq!(a.runs.len(), 1);
        assert_eq!((a.runs[0].start, a.runs[0].end), (6, 9));
        assert_eq!((a.runs[0].style.weight, a.runs[0].style.fill), (Some(700), parse_color("#0000ff")));
        let b = &p.texts[1];
        assert_eq!(b.content, "one\ntwo");
        assert_eq!(b.runs.len(), 1);
        assert_eq!((b.runs[0].start, b.runs[0].style.italic), (4, Some(true)));
    }

    #[test]
    fn sizes_and_colours() {
        let doc = Document::parse(r#"<svg xmlns="http://www.w3.org/2000/svg" font-size="10"><g style="font-size: 2em"><text font-size="150%"/></g></svg>"#).unwrap();
        let t = doc.descendants().find(|n| named(n, "text")).unwrap();
        assert_eq!(font_size(&t), 30.0);
        assert_eq!(parse_color("#abc"), Some(Color { r: 170.0 / 255.0, g: 187.0 / 255.0, b: 204.0 / 255.0, a: 1.0 }));
        assert_eq!(parse_color("rgb(255, 0, 0)"), parse_color("red"));
        assert_eq!(parse_color("url(#g)"), None);
        assert_eq!((number("1e3"), number("-2.5px"), number("x")), (Some(1000.0), Some(-2.5), None));
    }

    #[test]
    fn malformed_svg_is_left_alone() {
        let p = prepare("<svg");
        assert_eq!((p.svg.as_str(), p.texts.len()), ("<svg", 0));
    }
}
