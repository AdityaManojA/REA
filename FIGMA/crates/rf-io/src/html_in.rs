//! HTML import (wave 13, code to design): a web page, or rf's own React + Tailwind export, as
//! editable frames with auto layout. The page is parsed (`html_dom`) and styled by a small
//! cascade (`css_in`: inline styles, `<style>` blocks and linked sheets, simple selectors,
//! `@media` for the import's viewport, custom properties). Block flow becomes vertical auto
//! layout (margins as padding, gaps or spacers), flexbox horizontal or vertical layout
//! (wrapping, gaps, alignment, grow as fill), grid a grid (tracks, spans, gaps), tables a
//! grid of cells; inline content becomes text layers with mixed styles, or a wrapping row
//! when images or inline blocks sit in it. Backgrounds (colours, linear, radial and conic
//! gradients, images), borders, outlines, corner radii, box and text shadows, blurs,
//! opacity, blend modes and `overflow: hidden` become fills, strokes, radii, effects and
//! clip content; `<img>` an image fill (or vectors for SVG files), inline `<svg>` vectors
//! through the SVG importer; absolutely positioned boxes are placed against their
//! containing block. The result is laid out with the editor's own engine, so it matches
//! what auto layout shows after an edit. No network access: linked files come from the
//! caller's resolver ([`html_files_in`]); what cannot be imported is counted.

use std::collections::{BTreeMap, HashMap};
use std::path::Path;
use std::sync::Arc;

use kurbo::{Affine, Rect, Size, Vec2};
use rf_model::{
    AutoLayout, Color, Constraint, CrossAlign, Document, Effect, Gradient, GradientStop, GridCell, ImagePaint, ImageScaleMode,
    LayoutDirection, MainAlign, NewNode, NodeId, NodeKind, NodeProps, Paint, PaintKind, RunStyle, SizeMode, Stroke, StrokeAlign,
    StrokeSides, StyleRun, TextAlign, TextAutoResize, TextCase, TextProps, Track,
};

use crate::css_in::{self, Display, Len, Position, Style, Units, WhiteSpace};
use crate::html_dom::{self, Content, Dom, DomNode};
use crate::{bad, react_in, IoError};

/// Largest page accepted, in bytes.
pub const MAX_HTML_BYTES: usize = 8 * 1024 * 1024;
/// Extensions the HTML import reads (lower case): pages, and React components (`.jsx`,
/// rf's own React + Tailwind export; other components must be rendered to HTML first).
pub const HTML_EXTENSIONS: [&str; 3] = ["html", "htm", "jsx"];
/// The viewport width (CSS px) pages are laid out at unless asked otherwise.
pub const DEFAULT_VIEWPORT: f64 = 1440.0;
/// The narrowest and widest viewports accepted.
pub const MIN_VIEWPORT: f64 = 100.0;
pub const MAX_VIEWPORT: f64 = 10_000.0;
/// At most this many layers are made by one import.
const MAX_LAYERS: usize = 50_000;
/// Drawn where an image is missing or a media element (video, canvas, iframe) stands.
const PLACEHOLDER: Color = Color { r: 0.898, g: 0.906, b: 0.922, a: 1.0 };
const WHITE: Color = Color { r: 1.0, g: 1.0, b: 1.0, a: 1.0 };
const ACCENT: Color = Color { r: 0.0, g: 0.459, b: 1.0, a: 1.0 };
/// Tailwind's base styles (its "preflight", in short), which React + Tailwind components are
/// written against.
const PREFLIGHT: &str = "
* { box-sizing: border-box; border-width: 0; border-style: solid; border-color: #e5e7eb }
html { line-height: 1.5; font-family: ui-sans-serif, system-ui, sans-serif }
body { margin: 0; line-height: inherit }
h1, h2, h3, h4, h5, h6 { font-size: inherit; font-weight: inherit }
a { color: inherit; text-decoration: inherit }
b, strong { font-weight: bolder }
blockquote, dl, dd, h1, h2, h3, h4, h5, h6, hr, figure, p, pre { margin: 0 }
ol, ul, menu { list-style: none; margin: 0; padding: 0 }
img, svg, video, canvas, audio, iframe, embed, object { display: block; vertical-align: middle }
img, video { max-width: 100%; height: auto }
";

/// A page to import and where its linked files come from.
pub struct HtmlSource<'a> {
    /// The imported frame's name when the page has no `<title>` (the file's name).
    pub name: &'a str,
    /// Viewport width in CSS px ([`DEFAULT_VIEWPORT`] usually); the viewport is 5 / 8 as
    /// tall (for `vh` units and `@media`).
    pub width: f64,
    /// The text is a React component (JSX) rather than HTML.
    pub jsx: bool,
    /// Reads a file the page links (a style sheet, an image) by its URL as written in the
    /// page; `None` when it is missing or not allowed.
    pub files: &'a (dyn Fn(&str) -> Option<Vec<u8>> + Sync),
}

/// What an HTML import added.
#[derive(Debug)]
pub struct HtmlImport {
    /// The new top-level frame on the document's first page.
    pub frame: NodeId,
    /// What was left out or approximated, by name, with how often.
    pub unsupported: BTreeMap<String, usize>,
}

/// Whether `text` looks like an HTML page (rather than SVG or other XML).
pub fn looks_like_html(text: &str) -> bool {
    let t = text.trim_start_matches('\u{feff}').trim_start();
    let head: String = t.chars().take(1024).collect::<String>().to_ascii_lowercase();
    if head.starts_with("<!doctype html") || head.starts_with("<html") {
        return true;
    }
    head.starts_with('<') && !head.starts_with("<svg") && !head.starts_with("<?xml") && ["<body", "<div", "<head", "<main", "<section", "<p>"].iter().any(|k| head.contains(k))
}

/// Imports page `text` onto `doc`'s first page as one frame. On error `doc` gains no layer
/// (images already added stay unused).
pub fn import_html_into(doc: &mut Document, text: &str, src: &HtmlSource<'_>) -> Result<HtmlImport, IoError> {
    if text.len() > MAX_HTML_BYTES {
        return Err(bad(format!("page larger than {} MB", MAX_HTML_BYTES / (1024 * 1024))));
    }
    if !(src.width.is_finite() && (MIN_VIEWPORT..=MAX_VIEWPORT).contains(&src.width)) {
        return Err(bad(format!("the viewport width must be {MIN_VIEWPORT} to {MAX_VIEWPORT}")));
    }
    let page = doc.first_page();
    let before = doc.children(page).len();
    // The builder recurses per nesting level: run on a thread with a generous stack, and
    // turn a panic into an error.
    let result = std::thread::scope(|s| {
        std::thread::Builder::new()
            .name("rf-html-import".into())
            .stack_size(64 * 1024 * 1024)
            .spawn_scoped(s, || import(&mut *doc, text, src))
            .map_err(|e| bad(format!("could not start the HTML importer: {e}")))?
            .join()
            .unwrap_or_else(|_| Err(bad("the page could not be read")))
    });
    let added: Vec<NodeId> = doc.children(page).get(before..).unwrap_or_default().to_vec();
    let result = result.and_then(|(frame, unsupported)| {
        crate::validate_clip(doc)?;
        Ok(HtmlImport { frame, unsupported })
    });
    if result.is_err() {
        for id in added {
            let _ = doc.remove(id);
        }
    }
    result
}

/// A resolver for [`HtmlSource::files`]: relative URLs against folder `base`, root-relative
/// ones (`/css/site.css`) against `root`; only files inside `root`, at most 32 MB. Remote,
/// `data:` and script URLs are not read.
pub fn html_files_in(base: &Path, root: &Path) -> impl Fn(&str) -> Option<Vec<u8>> + Send + Sync + 'static {
    let base = base.to_path_buf();
    let root = root.canonicalize().ok();
    move |url: &str| {
        let root = root.as_ref()?;
        let path = local_path(url)?;
        let p = match path.strip_prefix('/') {
            Some(rest) => root.join(rest),
            None => base.join(&path),
        };
        let p = p.canonicalize().ok()?;
        if !p.starts_with(root) {
            return None;
        }
        let meta = std::fs::metadata(&p).ok()?;
        if !meta.is_file() || meta.len() > rf_model::MAX_IMAGE_BYTES as u64 {
            return None;
        }
        std::fs::read(&p).ok()
    }
}

/// The local path a page's URL names (decoded, without query or fragment); `None` for
/// remote, `data:` and script URLs.
fn local_path(url: &str) -> Option<String> {
    let url = url.trim();
    if url.is_empty() || url.starts_with("//") || url.starts_with('#') {
        return None;
    }
    // A scheme (http:, data:, file:, mailto:); a one-letter one is a Windows drive.
    if let Some(colon) = url.find(':') {
        let scheme = &url[..colon];
        if colon > 1 && scheme.chars().all(|c| c.is_ascii_alphanumeric() || matches!(c, '+' | '-' | '.')) {
            return None;
        }
    }
    let path = url.split(['?', '#']).next()?;
    percent_decode(path)
}

fn percent_decode(s: &str) -> Option<String> {
    let b = s.as_bytes();
    let mut out = Vec::with_capacity(b.len());
    let mut i = 0;
    while i < b.len() {
        if b[i] == b'%' && i + 2 < b.len() {
            if let Ok(v) = u8::from_str_radix(std::str::from_utf8(&b[i + 1..i + 3]).ok()?, 16) {
                out.push(v);
                i += 3;
                continue;
            }
        }
        out.push(b[i]);
        i += 1;
    }
    String::from_utf8(out).ok()
}

// ---- reading the page ----

fn count(map: &mut BTreeMap<String, usize>, what: impl Into<String>, n: usize) {
    if n > 0 {
        *map.entry(what.into()).or_default() += n;
    }
}

fn import(doc: &mut Document, text: &str, src: &HtmlSource<'_>) -> Result<(NodeId, BTreeMap<String, usize>), IoError> {
    let (vw, vh) = (src.width, (src.width * 0.625).round());
    let mut skipped: BTreeMap<String, usize> = BTreeMap::new();
    let load = |url: &str| -> Option<String> { (src.files)(url).and_then(|b| String::from_utf8(b).ok()) };
    let mut css = String::new();
    let dom = if src.jsx {
        let mut dom = html_dom::parse(react_in::jsx_markup(text), true);
        wrap_in_html(&mut dom);
        for i in 0..dom.nodes.len() {
            let Some(class) = dom.attr(i, "class").map(str::to_string) else { continue };
            let tw = react_in::tailwind_css(&class, &mut skipped);
            if let (Content::Element { attrs, .. }, false) = (&mut dom.nodes[i].content, tw.is_empty()) {
                match attrs.iter_mut().find(|(k, _)| k == "style") {
                    Some((_, v)) => *v = format!("{tw}; {v}"),
                    None => attrs.push(("style".into(), tw)),
                }
            }
        }
        css.push_str(PREFLIGHT);
        for path in react_in::css_imports(text) {
            sheet(&load, &path, vw, vh, &mut css, &mut skipped);
        }
        dom
    } else {
        let mut dom = html_dom::parse(text, false);
        html_dom::ensure_body(&mut dom);
        page_sheets(&dom, &load, vw, vh, &mut css, &mut skipped);
        dom
    };
    for (k, v) in &dom.skipped {
        count(&mut skipped, k.clone(), *v);
    }
    let author = css_in::author_css(&css);
    let sheets = css_in::Sheets::new(&author);
    count(&mut skipped, "CSS selectors rf does not match (pseudo-elements, :hover and the like)", sheets.skipped_selectors);
    let styles = css_in::compute_all(&dom, &sheets, vw, vh);
    let initial = Style::initial(vw, vh);
    let rem = dom.find("html").and_then(|h| styles[h].as_ref()).map_or(16.0, |s| s.font_size);
    let page = doc.first_page();
    let mut b = Builder {
        doc,
        dom: &dom,
        styles: &styles,
        initial: &initial,
        files: src.files,
        jsx: src.jsx,
        vw,
        vh,
        rem,
        unsupported: skipped,
        count: 0,
        painted: Vec::new(),
        positioned: Vec::new(),
        fill_later: Vec::new(),
        extra_fill: HashMap::new(),
        marker: None,
        root: page,
        title: None,
    };
    let frame = if src.jsx { b.component(page, src.name)? } else { b.page(page, src.name)? };
    let frame = b.finish(frame)?;
    Ok((frame, b.unsupported))
}

/// JSX has no `html` element: one is added around the markup so that `:root` rules and
/// inherited values apply.
fn wrap_in_html(dom: &mut Dom) {
    let html = dom.nodes.len();
    let kids = std::mem::take(&mut dom.nodes[0].children);
    for k in &kids {
        dom.nodes[*k].parent = Some(html);
    }
    dom.nodes.push(DomNode { content: Content::Element { tag: "html".into(), attrs: Vec::new() }, parent: Some(0), children: kids });
    dom.nodes[0].children = vec![html];
}

/// The page's style sheets in order: `<style>` blocks and `<link rel="stylesheet">` files
/// (with `media` matching the viewport).
fn page_sheets(dom: &Dom, load: &dyn Fn(&str) -> Option<String>, vw: f64, vh: f64, css: &mut String, skipped: &mut BTreeMap<String, usize>) {
    let mut stack = vec![0];
    while let Some(i) = stack.pop() {
        stack.extend(dom.nodes[i].children.iter().rev());
        let media_ok = dom.attr(i, "media").is_none_or(|m| css_in::media_matches(m, vw, vh));
        match dom.tag(i) {
            Some("style") if media_ok => {
                let text = dom.text_of(i);
                css.push_str(&css_in::flatten(&text, vw, vh, &|u| load(u).map(|t| rebase(&t, u)), 0, skipped));
                css.push('\n');
            }
            Some("link") if media_ok => {
                let rel = dom.attr(i, "rel").unwrap_or("").to_ascii_lowercase();
                let words: Vec<&str> = rel.split_whitespace().collect();
                if words.contains(&"stylesheet") && !words.contains(&"alternate") {
                    if let Some(href) = dom.attr(i, "href") {
                        sheet(load, href, vw, vh, css, skipped);
                    }
                }
            }
            _ => {}
        }
    }
}

/// Appends linked sheet `url` (its `@import`s followed) to `css`.
fn sheet(load: &dyn Fn(&str) -> Option<String>, url: &str, vw: f64, vh: f64, css: &mut String, skipped: &mut BTreeMap<String, usize>) {
    if local_path(url).is_none() {
        count(skipped, "remote style sheet (not downloaded)", 1);
        return;
    }
    match load(url) {
        Some(text) => {
            let text = rebase(&text, url);
            css.push_str(&css_in::flatten(&text, vw, vh, &|u| load(u).map(|t| rebase(&t, u)), 0, skipped));
            css.push('\n');
        }
        None => count(skipped, "style sheet not found", 1),
    }
}

/// `url()`s and `@import` strings of sheet `css`, read from `sheet_url`, made relative to the
/// page.
fn rebase(css: &str, sheet_url: &str) -> String {
    let Some(k) = sheet_url.rfind('/') else { return css.to_string() };
    let dir = &sheet_url[..=k];
    let fix = |inner: &str| -> String {
        if local_path(inner).is_some() && !inner.starts_with('/') {
            format!("{dir}{inner}")
        } else {
            inner.to_string()
        }
    };
    let lower = css.to_ascii_lowercase();
    let mut out = String::with_capacity(css.len() + 64);
    let mut at = 0;
    loop {
        let next_url = lower[at..].find("url(").map(|o| (at + o, true));
        let next_import = lower[at..].find("@import").map(|o| (at + o, false));
        let next = match (next_url, next_import) {
            (Some(a), Some(b)) => Some(if a.0 < b.0 { a } else { b }),
            (a, b) => a.or(b),
        };
        let Some((pos, is_url)) = next else { break };
        if is_url {
            let open = pos + 4;
            out.push_str(&css[at..open]);
            let close = css[open..].find(')').map_or(css.len(), |e| open + e);
            let raw = css[open..close].trim();
            match raw.chars().next() {
                Some(q @ ('"' | '\'')) => {
                    out.push(q);
                    out.push_str(&fix(raw.trim_matches(q)));
                    out.push(q);
                }
                _ => out.push_str(&fix(raw)),
            }
            at = close;
        } else {
            let open = pos + 7;
            out.push_str(&css[at..open]);
            let rest = &css[open..];
            let trimmed = rest.trim_start();
            let skip = rest.len() - trimmed.len();
            match trimmed.chars().next() {
                Some(q @ ('"' | '\'')) => {
                    let end = trimmed[1..].find(q).map_or(trimmed.len(), |e| e + 1);
                    out.push_str(&rest[..skip]);
                    out.push(q);
                    out.push_str(&fix(&trimmed[1..end]));
                    out.push(q);
                    at = open + skip + (end + 1).min(trimmed.len());
                }
                _ => at = open,
            }
        }
    }
    out.push_str(&css[at..]);
    out
}

// ---- building ----

/// How a parent places an element.
#[derive(Debug, Clone, Copy, PartialEq)]
enum Flow {
    /// A block container's column: block boxes stretch across, margins collapse.
    Block,
    /// A flex container, along a row or a column.
    Flex { row: bool },
    /// A grid (or table) cell.
    Grid,
    /// A line of inline boxes among text.
    Line,
    /// Out of flow: placed against its containing block once laid out.
    Absolute,
    /// The imported frame itself.
    Root,
}

#[derive(Debug, Clone, Copy, PartialEq)]
enum Align {
    Start,
    Center,
    End,
    Stretch,
    Baseline,
}

/// An `align-*` / `justify-*` keyword; `None` for `auto`.
fn align_of(v: &str) -> Option<Align> {
    let v = v.trim_start_matches("safe ").trim_start_matches("unsafe ");
    Some(match v {
        "start" | "flex-start" | "self-start" | "left" => Align::Start,
        "center" => Align::Center,
        "end" | "flex-end" | "self-end" | "right" => Align::End,
        "stretch" | "normal" => Align::Stretch,
        "baseline" | "first baseline" | "last baseline" => Align::Baseline,
        _ => return None,
    })
}

/// What an element's parent offers it.
#[derive(Debug, Clone, Copy)]
struct Ctx {
    flow: Flow,
    /// The parent's content width: what percentages refer to and what the margin box can
    /// take (an estimate before layout).
    avail_w: f64,
    /// The parent's content height, when it is known.
    avail_h: Option<f64>,
    /// The parent's width (height) does not follow its content: fills can use it.
    definite_w: bool,
    definite_h: bool,
    /// Flex and grid: how items align across (`align-items`) and in their cells
    /// (`justify-items`).
    align: Align,
    justify: Align,
    /// The frame absolutely positioned descendants are placed against, and its element.
    cb: NodeId,
    cb_el: Option<usize>,
}

/// A layer made for a child, with what its parent's layout needs.
#[derive(Debug, Clone)]
struct Item {
    id: NodeId,
    el: Option<usize>,
    /// Outside the box: top, right, bottom, left; `None` is `auto`.
    margin: [Option<f64>; 4],
    /// A row made for inline content (merged into its block when alone there).
    line: bool,
    /// An inline-level box in a block: aligned by the block's `text-align`.
    inline_align: Option<MainAlign>,
}

impl Item {
    fn plain(id: NodeId) -> Item {
        Item { id, el: None, margin: [Some(0.0); 4], line: false, inline_align: None }
    }
}

/// An absolutely positioned layer, placed once the page is laid out.
struct Placed {
    id: NodeId,
    el: usize,
    /// Against the viewport (`position: fixed`).
    fixed: bool,
    cb: NodeId,
    cb_el: Option<usize>,
}

/// How one side of a box is sized.
#[derive(Debug, Clone, Copy)]
struct Side {
    mode: SizeMode,
    /// The size (an estimate for hug and fill).
    len: f64,
    /// Fills its parent once the parent has hugged its content (second pass).
    later: bool,
    min: Option<f64>,
    max: Option<f64>,
}

/// Inline content: text, a line break, or a box inside the line.
#[derive(Debug, Clone, Copy, PartialEq)]
enum Piece {
    Text(usize),
    Break,
    Atomic(usize),
}

/// What an element holds.
#[derive(Debug, Clone, Copy, PartialEq)]
enum Holds {
    Nothing,
    Text,
    Boxes,
}

struct Builder<'a> {
    doc: &'a mut Document,
    dom: &'a Dom,
    styles: &'a [Option<Style>],
    initial: &'a Style,
    files: &'a (dyn Fn(&str) -> Option<Vec<u8>> + Sync),
    jsx: bool,
    vw: f64,
    vh: f64,
    rem: f64,
    unsupported: BTreeMap<String, usize>,
    count: usize,
    /// Boxes painted once laid out, with their elements.
    painted: Vec<(NodeId, usize)>,
    positioned: Vec<Placed>,
    /// Sides that fill their parent after the first layout pass (horizontal when true).
    fill_later: Vec<(NodeId, bool)>,
    /// A paint drawn above a box's backgrounds (an `<img>`'s image, a checked box).
    extra_fill: HashMap<NodeId, Paint>,
    /// The marker the next text in a list item starts with.
    marker: Option<String>,
    root: NodeId,
    /// The page's `<title>`.
    title: Option<String>,
}

fn measure(p: &TextProps, wrap: Option<f64>) -> Size {
    rf_render::measure_text(p, wrap.unwrap_or(f64::INFINITY))
}

fn clamp_len(v: f64) -> f64 {
    if v.is_finite() {
        v.clamp(0.0, rf_model::MAX_LAYOUT_LENGTH)
    } else {
        0.0
    }
}

/// Two adjoining vertical margins as one (CSS margin collapsing).
fn collapse(a: f64, b: f64) -> f64 {
    if a >= 0.0 && b >= 0.0 {
        a.max(b)
    } else if a < 0.0 && b < 0.0 {
        a.min(b)
    } else {
        a + b
    }
}

fn main_align(a: TextAlign) -> MainAlign {
    match a {
        TextAlign::Center => MainAlign::Center,
        TextAlign::Right => MainAlign::End,
        TextAlign::Left | TextAlign::Justify => MainAlign::Start,
    }
}

fn cross_align(a: Align, row: bool) -> CrossAlign {
    match a {
        Align::Center => CrossAlign::Center,
        Align::End => CrossAlign::End,
        Align::Baseline if row => CrossAlign::Baseline,
        _ => CrossAlign::Start,
    }
}

fn apply_case(s: &str, case: TextCase) -> String {
    match case {
        TextCase::Original => s.to_string(),
        TextCase::Upper => s.to_uppercase(),
        TextCase::Lower => s.to_lowercase(),
        TextCase::Title => {
            let mut out = String::with_capacity(s.len());
            let mut start = true;
            for c in s.chars() {
                if start && c.is_alphabetic() {
                    out.extend(c.to_uppercase());
                } else {
                    out.push(c);
                }
                start = c.is_whitespace() || c == '-';
            }
            out
        }
    }
}

/// A layer name from text: its first line, shortened.
fn text_name(content: &str) -> String {
    let line = content.lines().map(str::trim).find(|l| !l.is_empty()).unwrap_or("Text");
    let mut name: String = line.chars().take(40).collect();
    if line.chars().count() > 40 {
        name.push('…');
    }
    name
}

fn roman(mut n: usize, upper: bool) -> String {
    let table = [(1000, "m"), (900, "cm"), (500, "d"), (400, "cd"), (100, "c"), (90, "xc"), (50, "l"), (40, "xl"), (10, "x"), (9, "ix"), (5, "v"), (4, "iv"), (1, "i")];
    let mut out = String::new();
    for (v, s) in table {
        while n >= v {
            out.push_str(s);
            n -= v;
        }
    }
    if upper {
        out.to_uppercase()
    } else {
        out
    }
}

fn alpha(n: usize, upper: bool) -> String {
    let mut n = n;
    let mut out = Vec::new();
    while n > 0 {
        n -= 1;
        out.push((b'a' + (n % 26) as u8) as char);
        n /= 26;
    }
    let s: String = out.into_iter().rev().collect();
    if upper {
        s.to_uppercase()
    } else {
        s
    }
}

impl<'a> Builder<'a> {
    /// The computed style of node `i` (a text node's is its element's).
    fn st(&self, i: usize) -> &'a Style {
        let styles: &'a [Option<Style>] = self.styles;
        let mut k = Some(i);
        while let Some(n) = k {
            if let Some(s) = styles.get(n).and_then(Option::as_ref) {
                return s;
            }
            k = self.dom.nodes.get(n).and_then(|d| d.parent);
        }
        self.initial
    }

    fn skip(&mut self, what: impl Into<String>) {
        count(&mut self.unsupported, what, 1);
    }

    fn units(&self, s: &Style) -> Units {
        Units { em: s.font_size, rem: self.rem, vw: self.vw, vh: self.vh }
    }

    fn add(&mut self, parent: NodeId, mut n: NewNode) -> Result<NodeId, IoError> {
        self.count += 1;
        if self.count > MAX_LAYERS {
            return Err(bad(format!("the page makes more than {MAX_LAYERS} layers")));
        }
        n.size = Size::new(clamp_len(n.size.width), clamp_len(n.size.height));
        let i = self.doc.children(parent).len();
        let id = self.doc.insert(parent, i, n).map_err(|e| bad(e.to_string()))?;
        if let Some(node) = self.doc.get_mut(id) {
            node.clips_content = false;
        }
        Ok(id)
    }

    fn frame(&mut self, parent: NodeId, name: &str, size: Size) -> Result<NodeId, IoError> {
        self.add(parent, NewNode::new(NodeKind::Frame, name, size))
    }

    /// A layer name for element `i`: its id, class (HTML), label or tag.
    fn name(&self, i: usize) -> String {
        let pick = |v: Option<&str>| v.map(str::trim).filter(|v| !v.is_empty()).map(|v| v.chars().take(60).collect::<String>());
        if let Some(n) = pick(self.dom.attr(i, "id")) {
            return n;
        }
        if !self.jsx {
            if let Some(n) = pick(self.dom.attr(i, "class").and_then(|c| c.split_whitespace().next())) {
                return n;
            }
        }
        if let Some(n) = pick(self.dom.attr(i, "aria-label")) {
            return n;
        }
        self.dom.tag(i).unwrap_or("div").to_string()
    }

    /// A name for a text made from element `i` (`None`: anonymous text).
    fn text_layer_name(&self, i: Option<usize>, content: &str) -> String {
        let own = i.filter(|i| self.dom.attr(*i, "id").is_some() || (!self.jsx && self.dom.attr(*i, "class").is_some_and(|c| !c.trim().is_empty())));
        match own {
            Some(i) => self.name(i),
            None => text_name(content),
        }
    }

    // ---- what an element holds ----

    /// The child nodes of `i`, with `display: contents` elements replaced by theirs.
    fn kids(&self, i: usize) -> Vec<usize> {
        let mut out = Vec::new();
        for &c in &self.dom.nodes[i].children {
            if self.dom.is_element(c) && self.st(c).display == Display::Contents {
                out.extend(self.kids(c));
            } else {
                out.push(c);
            }
        }
        out
    }

    fn shown(&self, c: usize) -> bool {
        match &self.dom.nodes[c].content {
            Content::Text(_) => true,
            Content::Element { .. } | Content::Svg { .. } => self.st(c).display != Display::None,
            Content::Document => false,
        }
    }

    fn out_of_flow(&self, c: usize) -> bool {
        self.dom.is_element(c) && matches!(self.st(c).position, Position::Absolute | Position::Fixed)
    }

    fn block_level(&self, c: usize) -> bool {
        self.dom.is_element(c) && (!self.st(c).display.inline_level() || self.st(c).float)
    }

    /// An inline-level box that sits in a line whole: an inline block, a replaced element,
    /// or an inline element drawn as a padded box (a button-like link).
    fn atomic(&self, c: usize) -> bool {
        if !self.dom.is_element(c) {
            return false;
        }
        let s = self.st(c);
        match s.display {
            Display::InlineBlock | Display::InlineFlex | Display::InlineGrid => true,
            Display::Inline => {
                let padded = s.padding.iter().any(|p| p.px > 0.0 || p.pct > 0.0);
                (s.paints_box() && padded) || matches!(self.dom.tag(c), Some("img" | "svg" | "input" | "select" | "textarea" | "button" | "video" | "canvas" | "iframe"))
            }
            _ => false,
        }
    }

    fn is_text_space(&self, c: usize) -> bool {
        match &self.dom.nodes[c].content {
            Content::Text(t) => {
                let ws = self.st(c).white_space;
                if matches!(ws, WhiteSpace::Pre | WhiteSpace::PreWrap) {
                    t.is_empty()
                } else {
                    t.chars().all(|c| c.is_ascii_whitespace())
                }
            }
            _ => false,
        }
    }

    /// Whether element `i` holds nothing, only inline text, or boxes (blocks, inline blocks,
    /// images, positioned children).
    fn holds(&self, i: usize) -> Holds {
        let mut text = false;
        for c in self.kids(i) {
            if !self.shown(c) {
                continue;
            }
            match &self.dom.nodes[c].content {
                Content::Text(_) => text |= !self.is_text_space(c),
                Content::Svg { .. } => return Holds::Boxes,
                _ if self.out_of_flow(c) || self.block_level(c) || self.atomic(c) => return Holds::Boxes,
                _ if self.dom.tag(c) == Some("br") => text = true,
                _ => match self.holds(c) {
                    Holds::Boxes => return Holds::Boxes,
                    Holds::Text => text = true,
                    Holds::Nothing => {}
                },
            }
        }
        if text {
            Holds::Text
        } else {
            Holds::Nothing
        }
    }

    /// The inline content of `nodes` (children of one block), in order.
    fn pieces(&self, nodes: &[usize], out: &mut Vec<Piece>) {
        for &c in nodes {
            if !self.shown(c) || self.out_of_flow(c) {
                continue;
            }
            match &self.dom.nodes[c].content {
                Content::Text(_) => out.push(Piece::Text(c)),
                Content::Svg { .. } => out.push(Piece::Atomic(c)),
                Content::Element { .. } if self.dom.tag(c) == Some("br") => out.push(Piece::Break),
                Content::Element { .. } if self.atomic(c) || self.block_level(c) => out.push(Piece::Atomic(c)),
                Content::Element { .. } => {
                    let kids = self.kids(c);
                    self.pieces(&kids, out);
                }
                Content::Document => {}
            }
        }
    }

    /// Positioned elements inside inline content (they leave the line).
    fn positioned_in(&self, nodes: &[usize], out: &mut Vec<usize>) {
        for &c in nodes {
            if !self.dom.is_element(c) || !self.shown(c) {
                continue;
            }
            if self.out_of_flow(c) {
                out.push(c);
            } else if !self.atomic(c) && !self.block_level(c) {
                let kids = self.kids(c);
                self.positioned_in(&kids, out);
            }
        }
    }

    // ---- sizes ----

    /// Padding plus border, px: top, right, bottom, left (percentages of `ref_w`).
    fn inset(&self, s: &Style, ref_w: f64) -> [f64; 4] {
        let mut out = [0.0; 4];
        for (k, o) in out.iter_mut().enumerate() {
            *o = clamp_len(s.padding[k].or_zero(Some(ref_w))) + s.border[k].width.max(0.0);
        }
        out
    }

    fn margins(&self, s: &Style, ref_w: f64) -> [Option<f64>; 4] {
        s.margin.map(|m| m.map(|l| l.or_zero(Some(ref_w))).map(|v| if v.is_finite() { v.clamp(-rf_model::MAX_LAYOUT_LENGTH, rf_model::MAX_LAYOUT_LENGTH) } else { 0.0 }))
    }

    /// How element style `s` sizes its two sides in `ctx`: `hug_ok` when the layer can fit
    /// its content (a frame with auto layout or a text), `content` its natural size when
    /// already known (text, images), `inset` its padding and border.
    fn sides(&self, s: &Style, ctx: &Ctx, inset: [f64; 4], margin: [Option<f64>; 4], hug_ok: bool, content: Option<Size>) -> (Side, Side) {
        let (pad_w, pad_h) = (inset[1] + inset[3], inset[0] + inset[2]);
        let outer = |v: f64, pad: f64| if s.border_box { v.max(pad) } else { v + pad };
        let lim = |l: Option<Len>, reference: Option<f64>, pad: f64| l.and_then(|l| l.resolve(reference)).filter(|v| v.is_finite()).map(|v| clamp_len(outer(v, pad)));
        let (min_w, max_w) = (lim(s.min_w, Some(ctx.avail_w), pad_w), lim(s.max_w, Some(ctx.avail_w), pad_w));
        let (min_h, max_h) = (lim(s.min_h, ctx.avail_h, pad_h), lim(s.max_h, ctx.avail_h, pad_h));
        let room_w = (ctx.avail_w - margin[1].unwrap_or(0.0) - margin[3].unwrap_or(0.0)).max(0.0);
        let full = |l: Len| l.px == 0.0 && (l.pct - 100.0).abs() < 0.01;
        let grow = s.grow > 0.0;
        let self_align = align_of(&s.align_self).unwrap_or(ctx.align);
        let self_justify = align_of(&s.justify_self).unwrap_or(ctx.justify);
        let clampv = |v: f64, lo: Option<f64>, hi: Option<f64>| {
            let v = hi.map_or(v, |h| v.min(h));
            lo.map_or(v, |l| v.max(l))
        };
        let hug_w = content.map_or(pad_w, |c| c.width + pad_w);
        let hug_h = content.map_or(pad_h, |c| c.height + pad_h);
        let in_layout = matches!(ctx.flow, Flow::Block | Flow::Flex { .. } | Flow::Grid | Flow::Line);

        // Horizontal.
        let fill_w = |definite: bool| Side { mode: SizeMode::Fill, len: if definite { room_w } else { hug_w.min(room_w) }, later: !definite, min: min_w, max: max_w };
        let hug_side_w = || {
            if hug_ok {
                // Its content decides; until then, the room it has (what children can use).
                Side { mode: SizeMode::Hug, len: room_w.max(hug_w.min(room_w)), later: false, min: min_w, max: max_w }
            } else {
                Side { mode: SizeMode::Fixed, len: clampv(hug_w, min_w, max_w), later: false, min: None, max: None }
            }
        };
        let w = match (s.width, s.fit_w) {
            (Some(l), _) if full(l) && in_layout && !matches!(ctx.flow, Flow::Line) => fill_w(ctx.definite_w),
            (Some(l), _) => Side { mode: SizeMode::Fixed, len: clampv(clamp_len(outer(l.or_zero(Some(ctx.avail_w)), pad_w)), min_w, max_w), later: false, min: None, max: None },
            (None, true) => hug_side_w(),
            (None, false) => match ctx.flow {
                Flow::Root => Side { mode: SizeMode::Fixed, len: clampv(ctx.avail_w, min_w, max_w), later: false, min: None, max: None },
                Flow::Block if !s.display.inline_level() && s.display != Display::Table => fill_w(ctx.definite_w),
                Flow::Flex { row: true } if grow => fill_w(ctx.definite_w),
                Flow::Flex { row: true } => match s.basis.and_then(|b| b.resolve(Some(ctx.avail_w))) {
                    Some(b) => Side { mode: SizeMode::Fixed, len: clampv(clamp_len(outer(b, pad_w)), min_w, max_w), later: false, min: None, max: None },
                    None => hug_side_w(),
                },
                Flow::Flex { row: false } if self_align == Align::Stretch => fill_w(ctx.definite_w),
                Flow::Grid if self_justify == Align::Stretch => fill_w(ctx.definite_w),
                _ => hug_side_w(),
            },
        };
        // Vertical.
        let fill_h = |definite: bool| Side { mode: SizeMode::Fill, len: if definite { ctx.avail_h.unwrap_or(hug_h) } else { hug_h }, later: !definite, min: min_h, max: max_h };
        let hug_side_h = || {
            if hug_ok {
                Side { mode: SizeMode::Hug, len: hug_h, later: false, min: min_h, max: max_h }
            } else {
                Side { mode: SizeMode::Fixed, len: clampv(hug_h, min_h, max_h), later: false, min: None, max: None }
            }
        };
        let h_len = s.height.and_then(|l| l.resolve(ctx.avail_h));
        let h = match (s.height, h_len, s.fit_h) {
            (Some(l), Some(_), _) if full(l) && matches!(ctx.flow, Flow::Flex { row: true } | Flow::Grid) => fill_h(ctx.definite_h),
            (_, Some(v), _) => Side { mode: SizeMode::Fixed, len: clampv(clamp_len(outer(v, pad_h)), min_h, max_h), later: false, min: None, max: None },
            (_, None, true) => hug_side_h(),
            (_, None, false) => match ctx.flow {
                Flow::Flex { row: true } if self_align == Align::Stretch => fill_h(ctx.definite_h),
                Flow::Flex { row: false } if grow && ctx.definite_h => fill_h(true),
                Flow::Flex { row: false } => match s.basis.and_then(|b| b.resolve(ctx.avail_h)) {
                    Some(b) => Side { mode: SizeMode::Fixed, len: clampv(clamp_len(outer(b, pad_h)), min_h, max_h), later: false, min: None, max: None },
                    None => hug_side_h(),
                },
                Flow::Grid if self_align == Align::Stretch => fill_h(ctx.definite_h),
                _ => hug_side_h(),
            },
        };
        // A known width and an aspect ratio give the height.
        let h = match (s.aspect_ratio, w.mode, h.mode) {
            (Some(r), SizeMode::Fixed, SizeMode::Hug) if s.height.is_none() => Side { mode: SizeMode::Fixed, len: w.len / r, later: false, min: None, max: None },
            _ => h,
        };
        (w, h)
    }

    /// Writes sides `w` and `h` to layer `id` (fills that wait for the second pass hug, or
    /// keep their estimate, for now).
    fn size_layer(&mut self, id: NodeId, w: Side, h: Side, hug_ok: bool) {
        for (side, horizontal) in [(w, true), (h, false)] {
            let mut mode = side.mode;
            if side.later {
                self.fill_later.push((id, horizontal));
                mode = if hug_ok { SizeMode::Hug } else { SizeMode::Fixed };
            }
            if let Some(n) = self.doc.get_mut(id) {
                let len = clamp_len(side.len);
                let (lo, hi) = (side.min, side.max.map(|m| m.max(side.min.unwrap_or(0.0))));
                if horizontal {
                    n.item.size_h = mode;
                    n.size.width = len;
                    (n.item.min_w, n.item.max_w) = (lo, hi);
                } else {
                    n.item.size_v = mode;
                    n.size.height = len;
                    (n.item.min_h, n.item.max_h) = (lo, hi);
                }
            }
        }
    }

    // ---- elements ----

    /// Builds element `i` into `parent`. `None` when it shows nothing.
    fn element(&mut self, i: usize, parent: NodeId, ctx: &Ctx) -> Result<Option<Item>, IoError> {
        let s = self.st(i);
        if s.display == Display::None {
            return Ok(None);
        }
        for name in &s.unsupported {
            self.skip(format!("CSS {name}"));
        }
        if s.position == Position::Relative && s.inset.iter().any(|v| v.is_some_and(|l| l.px != 0.0 || l.pct != 0.0)) {
            self.skip("position: relative offsets");
        }
        if !s.transform.is_empty() && ctx.flow != Flow::Absolute {
            self.skip("CSS transform (in the flow)");
        }
        let list = s.display == Display::ListItem;
        if list {
            self.marker = self.list_marker(i);
        }
        let tag = self.dom.tag(i).unwrap_or("");
        let item = match tag {
            "img" => self.image(i, parent, ctx),
            "svg" => self.inline_svg(i, parent, ctx),
            "input" | "select" | "textarea" => self.control(i, parent, ctx),
            "video" | "canvas" | "iframe" | "object" | "embed" | "progress" | "meter" => self.placeholder(i, parent, ctx),
            "table" if s.display == Display::Table => self.table(i, parent, ctx),
            _ => self.block(i, parent, ctx),
        };
        if list {
            self.marker = None;
        }
        let Some(item) = item? else { return Ok(None) };
        if let Some(n) = self.doc.get_mut(item.id) {
            n.opacity = n.opacity.min(s.opacity);
            if s.blend != rf_model::BlendMode::Normal {
                n.blend_mode = s.blend;
            }
            if s.hidden {
                n.visible = false;
            }
        }
        if ctx.flow == Flow::Absolute {
            if let Some(n) = self.doc.get_mut(item.id) {
                n.item.absolute = true;
            }
            let fixed = s.position == Position::Fixed;
            self.positioned.push(Placed { id: item.id, el: i, fixed, cb: if fixed { self.root } else { ctx.cb }, cb_el: if fixed { None } else { ctx.cb_el } });
        }
        Ok(Some(item))
    }

    fn list_marker(&self, i: usize) -> Option<String> {
        let s = self.st(i);
        let parent = self.dom.nodes[i].parent?;
        let mut n = self.dom.attr(parent, "start").and_then(|v| v.trim().parse::<i64>().ok()).unwrap_or(1);
        for &c in &self.dom.nodes[parent].children {
            if c == i {
                break;
            }
            if self.dom.is_element(c) && self.st(c).display == Display::ListItem {
                n += 1;
            }
        }
        if let Some(v) = self.dom.attr(i, "value").and_then(|v| v.trim().parse::<i64>().ok()) {
            n = v;
        }
        let k = n.max(1) as usize;
        let m = match s.list_style.split_whitespace().next().unwrap_or("disc") {
            "none" => return None,
            "disc" => "•".to_string(),
            "circle" => "◦".to_string(),
            "square" => "▪".to_string(),
            "decimal-leading-zero" => format!("{k:02}."),
            "lower-alpha" | "lower-latin" => format!("{}.", alpha(k, false)),
            "upper-alpha" | "upper-latin" => format!("{}.", alpha(k, true)),
            "lower-roman" => format!("{}.", roman(k, false)),
            "upper-roman" => format!("{}.", roman(k, true)),
            _ => format!("{n}."),
        };
        Some(format!("{m} "))
    }

    /// A box: a frame (with its children), a text when it holds only text and draws no box,
    /// or a rectangle when it holds nothing.
    fn block(&mut self, i: usize, parent: NodeId, ctx: &Ctx) -> Result<Option<Item>, IoError> {
        let s = self.st(i);
        let inset = self.inset(s, ctx.avail_w);
        let boxed = s.paints_box()
            || inset.iter().any(|v| *v > 0.0)
            || s.clip
            || s.display.flex()
            || s.display.grid()
            || matches!(s.display, Display::TableCell | Display::Table | Display::TableRow | Display::TableGroup)
            || (self.dom.tag(i) == Some("button"));
        match self.holds(i) {
            Holds::Nothing if self.marker.is_none() => self.leaf(i, parent, ctx),
            Holds::Nothing | Holds::Text if !boxed => self.text_element(i, parent, ctx),
            _ => self.container(i, parent, ctx),
        }
    }

    /// An element that holds nothing: a rectangle (an ellipse when fully rounded), or nothing
    /// when it has neither size nor paint.
    fn leaf(&mut self, i: usize, parent: NodeId, ctx: &Ctx) -> Result<Option<Item>, IoError> {
        let s = self.st(i);
        let inset = self.inset(s, ctx.avail_w);
        let margin = self.margins(s, ctx.avail_w);
        let (w, h) = self.sides(s, ctx, inset, margin, false, None);
        let sized = |side: Side| side.mode == SizeMode::Fill || side.len > 0.0;
        if !s.paints_box() && !(sized(w) && sized(h)) {
            return Ok(None);
        }
        let round = s.radius.iter().all(|r| r.pct >= 50.0) && s.paints_box();
        let kind = if round { NodeKind::Ellipse } else { NodeKind::RoundedRectangle };
        let id = self.add(parent, NewNode::new(kind, self.name(i), Size::new(w.len, h.len)))?;
        self.size_layer(id, w, h, false);
        self.painted.push((id, i));
        Ok(Some(Item { id, el: Some(i), margin, line: false, inline_align: None }))
    }

    /// An element holding only text, drawn without a box: one text layer.
    fn text_element(&mut self, i: usize, parent: NodeId, ctx: &Ctx) -> Result<Option<Item>, IoError> {
        let s = self.st(i);
        let margin = self.margins(s, ctx.avail_w);
        let kids = self.kids(i);
        let mut pieces = Vec::new();
        self.pieces(&kids, &mut pieces);
        let Some(props) = self.text_props(i, &pieces) else {
            return self.leaf(i, parent, ctx);
        };
        let name = self.text_layer_name(Some(i), &props.content);
        let id = self.text_layer(parent, &name, props, i, s, ctx, margin)?;
        Ok(Some(Item { id, el: Some(i), margin, line: false, inline_align: None }))
    }

    /// A text layer for `props` styled by element `owner` (style `s`), sized for `ctx`.
    #[allow(clippy::too_many_arguments)]
    fn text_layer(&mut self, parent: NodeId, name: &str, mut props: TextProps, owner: usize, s: &Style, ctx: &Ctx, margin: [Option<f64>; 4]) -> Result<NodeId, IoError> {
        let natural = measure(&props, None);
        let room = (ctx.avail_w - margin[1].unwrap_or(0.0) - margin[3].unwrap_or(0.0)).max(1.0);
        let (mut w, mut h) = self.sides(s, ctx, [0.0; 4], margin, true, Some(natural));
        // A text stretched across a row or a cell looks the same hugging its lines.
        if h.mode == SizeMode::Fill && s.height.is_none() {
            h = Side { mode: SizeMode::Hug, len: natural.height, later: false, min: None, max: None };
        }
        // Text too long for its line wraps: it fills (or takes) the width it has.
        let too_long = natural.width > room + 0.5 && s.white_space.wraps();
        if w.mode == SizeMode::Hug && too_long {
            w = if matches!(ctx.flow, Flow::Block | Flow::Flex { .. } | Flow::Grid) && ctx.definite_w {
                Side { mode: SizeMode::Fill, len: room, later: false, min: w.min, max: w.max }
            } else {
                Side { mode: SizeMode::Fixed, len: room, later: false, min: None, max: None }
            };
        }
        let hug_w = w.mode == SizeMode::Hug || (w.later && w.mode == SizeMode::Fill && !too_long);
        props.auto_resize = if hug_w {
            TextAutoResize::WidthAndHeight
        } else if h.mode == SizeMode::Fixed && !h.later {
            TextAutoResize::Fixed
        } else {
            TextAutoResize::Height
        };
        let width = if hug_w { natural.width } else { w.len };
        let height = match props.auto_resize {
            TextAutoResize::Fixed => h.len,
            _ if hug_w => natural.height,
            _ => measure(&props, Some(width)).height,
        };
        let mut n = NewNode::new(NodeKind::Text, name, Size::new(width, height));
        n.fills = vec![Paint::Solid(s.color)];
        n.props = NodeProps::Text(props);
        let id = self.add(parent, n)?;
        self.size_layer(id, Side { len: width, ..w }, Side { len: height, ..h }, true);
        let effects = self.shadows(&self.st(owner).text_shadow, s, true);
        if let Some(node) = self.doc.get_mut(id) {
            node.effects = effects;
        }
        Ok(id)
    }

    /// The text of `pieces` (no boxes among them) in block `owner`'s style, with the style
    /// changes of inline elements as runs. `None` when there is no visible text.
    fn text_props(&mut self, owner: usize, pieces: &[Piece]) -> Option<TextProps> {
        let base = self.st(owner);
        let mut chunks: Vec<(String, usize)> = Vec::new();
        let mut space = true;
        let collapsible = |b: &Self, el: usize| !matches!(b.st(el).white_space, WhiteSpace::Pre | WhiteSpace::PreWrap);
        for p in pieces {
            match *p {
                Piece::Break => {
                    if let Some(last) = chunks.last_mut().filter(|c| collapsible(self, c.1)) {
                        let t = last.0.trim_end_matches(' ').len();
                        last.0.truncate(t);
                    }
                    chunks.push(("\n".into(), owner));
                    space = true;
                }
                Piece::Atomic(_) => {}
                Piece::Text(t) => {
                    let Content::Text(raw) = &self.dom.nodes[t].content else { continue };
                    let el = self.dom.nodes[t].parent.unwrap_or(owner);
                    let ws = self.st(t).white_space;
                    let mut out = String::new();
                    if matches!(ws, WhiteSpace::Pre | WhiteSpace::PreWrap) {
                        let mut raw = raw.replace("\r\n", "\n").replace('\t', "    ");
                        // A newline right after `<pre>` is not content.
                        let first = self.dom.nodes[el].children.first() == Some(&t);
                        if first && matches!(self.dom.tag(el), Some("pre" | "textarea" | "listing")) && raw.starts_with('\n') {
                            raw.remove(0);
                        }
                        space = raw.ends_with('\n') || raw.ends_with(' ');
                        out = raw;
                    } else {
                        for c in raw.chars() {
                            if c == '\n' && ws == WhiteSpace::PreLine {
                                let k = out.trim_end_matches(' ').len();
                                out.truncate(k);
                                out.push('\n');
                                space = true;
                            } else if c.is_ascii_whitespace() {
                                if !space {
                                    out.push(' ');
                                    space = true;
                                }
                            } else {
                                out.push(c);
                                space = false;
                            }
                        }
                    }
                    if !out.is_empty() {
                        chunks.push((out, el));
                    }
                }
            }
        }
        // Collapsible space at the end, and a final line break, are not drawn.
        if let Some(last) = chunks.last_mut() {
            if collapsible(self, last.1) {
                let t = last.0.trim_end_matches(' ').len();
                last.0.truncate(t);
            }
        }
        if chunks.last().is_some_and(|c| c.0 == "\n") {
            chunks.pop();
        }
        let mut content = String::new();
        let mut runs: Vec<StyleRun> = Vec::new();
        if let Some(m) = self.marker.take() {
            content.push_str(&m);
        }
        for (text, el) in chunks {
            let s = self.st(el);
            let text = if s.case != base.case { apply_case(&text, s.case) } else { text };
            if content.len() + text.len() > rf_model::MAX_TEXT_CHARS {
                self.skip("text longer than 100,000 characters (cut)");
                break;
            }
            let start = content.len();
            content.push_str(&text);
            let style = RunStyle {
                family: (s.family != base.family).then(|| s.family.clone()),
                weight: (s.weight != base.weight).then_some(s.weight),
                italic: (s.italic != base.italic).then_some(s.italic),
                font_size: ((s.font_size - base.font_size).abs() > 0.01).then_some(s.font_size),
                fill: (s.color != base.color).then_some(s.color),
                underline: (s.underline != base.underline).then_some(s.underline),
                strikethrough: (s.strike != base.strike).then_some(s.strike),
                letter_spacing: ((s.letter_spacing - base.letter_spacing).abs() > 0.001).then_some(s.letter_spacing),
            };
            if !style.is_empty() && style.is_valid() && runs.len() < rf_model::MAX_STYLE_RUNS {
                runs.push(StyleRun { start, end: content.len(), style });
            }
        }
        if content.chars().all(char::is_whitespace) {
            return None;
        }
        let mut p = TextProps::new(content, base.font_size);
        p.family = base.family.clone();
        p.weight = base.weight;
        p.italic = base.italic;
        p.line_height = base.line_height;
        p.letter_spacing = base.letter_spacing;
        p.case = base.case;
        p.underline = base.underline;
        p.strikethrough = base.strike;
        p.align = base.text_align;
        p.runs = runs;
        p.normalize_runs();
        p.is_valid().then_some(p)
    }

    /// A frame for element `i` with its children laid out as its display asks.
    fn container(&mut self, i: usize, parent: NodeId, ctx: &Ctx) -> Result<Option<Item>, IoError> {
        let s = self.st(i);
        let inset = self.inset(s, ctx.avail_w);
        let mut margin = self.margins(s, ctx.avail_w);
        let (w, h) = self.sides(s, ctx, inset, margin, true, None);
        let id = self.frame(parent, &self.name(i), Size::new(w.len, h.len))?;
        let definite_w = w.mode == SizeMode::Fixed || (w.mode == SizeMode::Fill && !w.later);
        let definite_h = h.mode == SizeMode::Fixed || (h.mode == SizeMode::Fill && !h.later && ctx.avail_h.is_some());
        // The root is the containing block of its positioned content too.
        let positioned = s.position != Position::Static || !s.transform.is_empty() || ctx.flow == Flow::Root;
        let child = Ctx {
            flow: Flow::Block,
            avail_w: content_width(&w, ctx, margin, inset),
            avail_h: definite_h.then(|| (h.len - inset[0] - inset[2]).max(0.0)),
            definite_w,
            definite_h,
            align: align_of(&s.align_items).unwrap_or(Align::Stretch),
            justify: align_of(&s.justify_items).unwrap_or(Align::Stretch),
            cb: if positioned { id } else { ctx.cb },
            cb_el: if positioned { Some(i) } else { ctx.cb_el },
        };
        let has_layout = if s.display.flex() {
            self.flex_children(i, id, s, &child, inset)?
        } else if s.display.grid() {
            self.grid_children(i, id, s, &child, inset)?
        } else {
            // Margins of the first and last child meet this box's own when nothing
            // separates them (block flow, no padding or border, not clipping).
            let joins = ctx.flow == Flow::Block && !s.clip && matches!(s.display, Display::Block | Display::ListItem);
            let escape = (joins && inset[0] == 0.0, joins && inset[2] == 0.0 && h.mode != SizeMode::Fixed);
            let (has, top, bottom) = self.flow_children(i, id, s, &child, inset, escape)?;
            if let Some(t) = top {
                margin[0] = Some(collapse(margin[0].unwrap_or(0.0), t));
            }
            if let Some(b) = bottom {
                margin[2] = Some(collapse(margin[2].unwrap_or(0.0), b));
            }
            has
        };
        if s.display == Display::TableCell {
            // Cell content sits in the middle unless asked otherwise.
            if let Some(l) = self.doc.get_mut(id).and_then(|n| n.layout.as_mut()) {
                if l.direction == LayoutDirection::Vertical {
                    l.main_align = match s.vertical_align.as_str() {
                        "top" | "text-top" => MainAlign::Start,
                        "bottom" | "text-bottom" => MainAlign::End,
                        _ => MainAlign::Center,
                    };
                }
            }
        }
        self.size_layer(id, w, h, has_layout);
        if let Some(n) = self.doc.get_mut(id) {
            n.clips_content = s.clip;
        }
        self.painted.push((id, i));
        Ok(Some(Item { id, el: Some(i), margin, line: false, inline_align: None }))
    }

    /// Absolutely positioned children of element `i` into frame `frame`.
    fn positioned_children(&mut self, list: &[usize], frame: NodeId, ctx: &Ctx) -> Result<(), IoError> {
        for &c in list {
            let abs = Ctx { flow: Flow::Absolute, definite_w: true, definite_h: true, ..*ctx };
            self.element(c, frame, &abs)?;
        }
        Ok(())
    }

    /// The children of block container `i`: block boxes and lines of inline content in a
    /// column. Returns whether the frame got auto layout, and the margins of its first and
    /// last child that join its own (when `escape` allows).
    fn flow_children(&mut self, i: usize, frame: NodeId, s: &Style, ctx: &Ctx, inset: [f64; 4], escape: (bool, bool)) -> Result<(bool, Option<f64>, Option<f64>), IoError> {
        let kids = self.kids(i);
        let mut items: Vec<Item> = Vec::new();
        let mut run: Vec<usize> = Vec::new();
        let mut abs: Vec<usize> = Vec::new();
        for c in kids {
            if !self.shown(c) {
                continue;
            }
            if self.out_of_flow(c) {
                abs.push(c);
            } else if self.block_level(c) {
                if let Some(it) = self.run(i, &run, frame, ctx)? {
                    items.push(it);
                }
                run.clear();
                if self.st(c).float {
                    self.skip("float (placed in the flow)");
                }
                if let Some(it) = self.element(c, frame, ctx)? {
                    items.push(it);
                }
            } else {
                if self.dom.is_element(c) && !self.atomic(c) {
                    self.positioned_in(&[c], &mut abs);
                }
                run.push(c);
            }
        }
        if let Some(it) = self.run(i, &run, frame, ctx)? {
            items.push(it);
        }
        self.positioned_children(&abs, frame, ctx)?;
        let _ = (s, ctx);
        Ok(self.column(frame, items, inset, escape))
    }

    /// A line of inline content from `nodes` (children of block `owner`): a text, a lone box,
    /// or a wrapping row of texts and boxes.
    fn run(&mut self, owner: usize, nodes: &[usize], parent: NodeId, ctx: &Ctx) -> Result<Option<Item>, IoError> {
        if nodes.is_empty() {
            return Ok(None);
        }
        let mut pieces = Vec::new();
        self.pieces(nodes, &mut pieces);
        let s = self.st(owner);
        let align = main_align(s.text_align);
        if !pieces.iter().any(|p| matches!(p, Piece::Atomic(_))) {
            let Some(props) = self.text_props(owner, &pieces) else { return Ok(None) };
            let name = self.text_layer_name(None, &props.content);
            let anon = Ctx { flow: if ctx.flow == Flow::Line { Flow::Line } else { Flow::Block }, ..*ctx };
            let id = self.text_layer(parent, &name, props, owner, &self.anonymous(owner), &anon, [Some(0.0); 4])?;
            return Ok(Some(Item::plain(id)));
        }
        let atomics: Vec<usize> = pieces.iter().filter_map(|p| if let Piece::Atomic(c) = p { Some(*c) } else { None }).collect();
        let only_box = atomics.len() == 1 && self.text_props_peek(owner, &pieces);
        if only_box {
            // One box and no text: the box itself, aligned by the line's text-align.
            let c = atomics[0];
            let Some(mut it) = self.element(c, parent, ctx)? else { return Ok(None) };
            if !self.block_level(c) {
                it.inline_align = Some(align);
            }
            return Ok(Some(it));
        }
        // A row of texts and boxes that wraps like a line.
        let line = self.frame(parent, "Line", Size::new(ctx.avail_w, 0.0))?;
        let line_ctx = Ctx { flow: Flow::Line, align: Align::Baseline, justify: Align::Start, definite_w: false, definite_h: false, avail_h: None, ..*ctx };
        let mut seg: Vec<Piece> = Vec::new();
        let mut spaced = false;
        let mut middle = false;
        let flush = |b: &mut Self, seg: &mut Vec<Piece>, spaced: &mut bool| -> Result<(), IoError> {
            if seg.is_empty() {
                return Ok(());
            }
            let edge_space = |b: &Self, p: Option<&Piece>, end: bool| match p {
                Some(Piece::Text(t)) => match &b.dom.nodes[*t].content {
                    Content::Text(raw) => {
                        if end {
                            raw.ends_with(|c: char| c.is_ascii_whitespace())
                        } else {
                            raw.starts_with(|c: char| c.is_ascii_whitespace())
                        }
                    }
                    _ => false,
                },
                _ => false,
            };
            *spaced |= edge_space(b, seg.first(), false) || edge_space(b, seg.last(), true);
            if let Some(props) = b.text_props(owner, seg) {
                let name = b.text_layer_name(None, &props.content);
                let anon = b.anonymous(owner);
                b.text_layer(line, &name, props, owner, &anon, &line_ctx, [Some(0.0); 4])?;
            }
            seg.clear();
            Ok(())
        };
        for p in &pieces {
            match *p {
                Piece::Atomic(c) => {
                    flush(self, &mut seg, &mut spaced)?;
                    middle |= self.st(c).vertical_align == "middle";
                    self.element(c, line, &line_ctx)?;
                }
                other => seg.push(other),
            }
        }
        flush(self, &mut seg, &mut spaced)?;
        if self.doc.children(line).is_empty() {
            let _ = self.doc.remove(line);
            return Ok(None);
        }
        let gap = if spaced { (s.font_size * 0.28).round() } else { 0.0 };
        if let Some(n) = self.doc.get_mut(line) {
            n.layout = Some(AutoLayout {
                direction: LayoutDirection::Horizontal,
                wrap: true,
                gap,
                cross_gap: 0.0,
                main_align: align,
                cross_align: if middle { CrossAlign::Center } else { CrossAlign::Baseline },
                ..AutoLayout::default()
            });
        }
        let room = ctx.avail_w;
        let w = Side { mode: SizeMode::Fill, len: room, later: !ctx.definite_w, min: None, max: None };
        let h = Side { mode: SizeMode::Hug, len: 0.0, later: false, min: None, max: None };
        self.size_layer(line, w, h, true);
        Ok(Some(Item { id: line, el: None, margin: [Some(0.0); 4], line: true, inline_align: None }))
    }

    /// Whether `pieces` hold no visible text (only boxes and spaces).
    fn text_props_peek(&self, owner: usize, pieces: &[Piece]) -> bool {
        let _ = owner;
        pieces.iter().all(|p| match p {
            Piece::Text(t) => self.is_text_space(*t),
            Piece::Break => true,
            Piece::Atomic(_) => true,
        })
    }

    /// The style of anonymous text in block `owner`: its own, without box sizes.
    fn anonymous(&self, owner: usize) -> Style {
        let s = self.st(owner);
        let mut a = s.clone();
        a.width = None;
        a.height = None;
        a.min_w = None;
        a.max_w = None;
        a.min_h = None;
        a.max_h = None;
        a.fit_w = false;
        a.fit_h = false;
        a.grow = 0.0;
        a.basis = None;
        a.aspect_ratio = None;
        a.display = Display::Block;
        a.align_self = "auto".into();
        a.justify_self = "auto".into();
        a.border_box = true;
        a
    }

    /// Lays out block-flow `items` in `frame` as a column: collapsed margins become gaps (or
    /// spacers), the first and last become padding (or join the frame's own margins),
    /// horizontal margins and `auto` centring become padding, alignment or wrappers.
    fn column(&mut self, frame: NodeId, mut items: Vec<Item>, inset: [f64; 4], escape: (bool, bool)) -> (bool, Option<f64>, Option<f64>) {
        if items.is_empty() {
            return (false, None, None);
        }
        // A lone line: its row becomes the frame's own layout.
        if items.len() == 1 && items[0].line {
            let line = items[0].id;
            let layout = self.doc.get(line).and_then(|n| n.layout.clone());
            let kids: Vec<NodeId> = self.doc.children(line).to_vec();
            for (k, c) in kids.iter().enumerate() {
                let _ = self.doc.reparent(*c, frame, k);
            }
            let _ = self.doc.remove(line);
            if let (Some(mut l), Some(n)) = (layout, self.doc.get_mut(frame)) {
                l.padding = [inset[3], inset[0], inset[1], inset[2]];
                n.layout = Some(l);
            }
            return (true, None, None);
        }
        let n = items.len();
        let mut tops: Vec<f64> = items.iter().map(|it| it.margin[0].unwrap_or(0.0)).collect();
        let mut bottoms: Vec<f64> = items.iter().map(|it| it.margin[2].unwrap_or(0.0)).collect();
        let (mut escaped_top, mut escaped_bottom) = (None, None);
        if escape.0 {
            escaped_top = Some(tops[0]);
            tops[0] = 0.0;
        }
        if escape.1 {
            escaped_bottom = Some(bottoms[n - 1]);
            bottoms[n - 1] = 0.0;
        }
        let gaps: Vec<f64> = (0..n - 1).map(|k| collapse(bottoms[k], tops[k + 1])).collect();
        if gaps.iter().any(|g| *g < -0.5) || tops[0] < -0.5 || bottoms[n - 1] < -0.5 {
            self.skip("negative margins (as none)");
        }
        let (gap, spacers) = spacing(&gaps);
        // Horizontal margins: the shared part is padding, the rest wrappers.
        let ml: Vec<f64> = items.iter().map(|it| it.margin[3].unwrap_or(0.0).max(0.0)).collect();
        let mr: Vec<f64> = items.iter().map(|it| it.margin[1].unwrap_or(0.0).max(0.0)).collect();
        let common_l = ml.iter().copied().fold(f64::INFINITY, f64::min);
        let common_r = mr.iter().copied().fold(f64::INFINITY, f64::min);
        let narrow = |b: &Self, it: &Item| b.doc.get(it.id).is_some_and(|n| n.item.size_h != SizeMode::Fill || n.item.max_w.is_some()) || b.fill_later.contains(&(it.id, true)) && b.doc.get(it.id).is_some_and(|n| n.item.max_w.is_some());
        let aligns: Vec<MainAlign> = items
            .iter()
            .map(|it| match (it.margin[3], it.margin[1]) {
                (None, None) => MainAlign::Center,
                (None, Some(_)) => MainAlign::End,
                _ => it.inline_align.unwrap_or(MainAlign::Start),
            })
            .collect();
        // The frame aligns its narrow children the way most of them ask.
        let mut votes: Vec<(MainAlign, usize)> = Vec::new();
        for (k, it) in items.iter().enumerate() {
            if narrow(self, it) {
                match votes.iter_mut().find(|v| v.0 == aligns[k]) {
                    Some(v) => v.1 += 1,
                    None => votes.push((aligns[k], 1)),
                }
            }
        }
        let shared = votes.iter().max_by_key(|v| v.1).map_or(MainAlign::Start, |v| v.0);
        for k in 0..n {
            let extra = (ml[k] - common_l, mr[k] - common_r);
            let misaligned = narrow(self, &items[k]) && aligns[k] != shared;
            if extra.0 > 0.5 || extra.1 > 0.5 || misaligned {
                if let Ok(w) = self.wrapper(frame, items[k].id, aligns[k], [extra.0, 0.0, extra.1, 0.0]) {
                    items[k].id = w;
                }
            }
        }
        let cross = match shared {
            MainAlign::Center => CrossAlign::Center,
            MainAlign::End => CrossAlign::End,
            _ => CrossAlign::Start,
        };
        let mut order = Vec::new();
        for (k, it) in items.iter().enumerate() {
            if k > 0 {
                if let Some(len) = spacers[k - 1] {
                    if let Ok(sp) = self.spacer(frame, false, Some(len)) {
                        order.push(sp);
                    }
                }
            }
            order.push(it.id);
        }
        self.reorder(frame, &order);
        if let Some(f) = self.doc.get_mut(frame) {
            f.layout = Some(AutoLayout {
                direction: LayoutDirection::Vertical,
                gap,
                padding: [clamp_len(inset[3] + common_l), clamp_len(inset[0] + tops[0].max(0.0)), clamp_len(inset[1] + common_r), clamp_len(inset[2] + bottoms[n - 1].max(0.0))],
                cross_align: cross,
                ..AutoLayout::default()
            });
        }
        (true, escaped_top, escaped_bottom)
    }

    /// Puts `order` first among `frame`'s children (in that order); the others (positioned
    /// ones) follow.
    fn reorder(&mut self, frame: NodeId, order: &[NodeId]) {
        let Some(f) = self.doc.get_mut(frame) else { return };
        let rest: Vec<NodeId> = f.children.iter().copied().filter(|c| !order.contains(c)).collect();
        let all: Vec<NodeId> = order.iter().copied().filter(|c| f.children.contains(c)).chain(rest).collect();
        if all.len() == f.children.len() {
            f.children = all;
        }
    }

    /// An empty frame keeping `len` between two children (`None`: taking the free space).
    fn spacer(&mut self, parent: NodeId, row: bool, len: Option<f64>) -> Result<NodeId, IoError> {
        let l = len.unwrap_or(0.0);
        let size = if row { Size::new(l, 0.0) } else { Size::new(0.0, l) };
        let id = self.frame(parent, "Spacer", size)?;
        if len.is_none() {
            if let Some(n) = self.doc.get_mut(id) {
                if row {
                    n.item.size_h = SizeMode::Fill;
                } else {
                    n.item.size_v = SizeMode::Fill;
                }
            }
        }
        Ok(id)
    }

    /// Wraps block `child` of a column in a frame across it that places the child at `align`
    /// with `padding` (left, top, right, bottom) around it.
    fn wrapper(&mut self, parent: NodeId, child: NodeId, align: MainAlign, padding: [f64; 4]) -> Result<NodeId, IoError> {
        let (cw, ch, iv) = match self.doc.get(child) {
            Some(n) => (n.size.width, n.size.height, n.item.size_v),
            None => return Err(bad("missing layer")),
        };
        let at = self.doc.children(parent).iter().position(|c| *c == child).unwrap_or(0);
        let id = self.frame(parent, "Margin", Size::new(cw + padding[0] + padding[2], ch + padding[1] + padding[3]))?;
        self.doc.reparent(child, id, 0).map_err(|e| bad(e.to_string()))?;
        if let Some(f) = self.doc.get_mut(parent) {
            f.children.retain(|c| *c != id);
            f.children.insert(at.min(f.children.len()), id);
        }
        let later_v = self.fill_later.contains(&(child, false));
        if let Some(w) = self.doc.get_mut(id) {
            w.item.size_h = SizeMode::Fill;
            w.item.size_v = if iv == SizeMode::Fill || later_v { SizeMode::Fill } else { SizeMode::Hug };
            w.layout = Some(AutoLayout { direction: LayoutDirection::Horizontal, padding, main_align: align, ..AutoLayout::default() });
        }
        Ok(id)
    }

    /// A wrapper across a flex line: (in a row) a column holding `child` at `align`, with
    /// `padding` around it; it fills the line's cross side.
    fn cross_wrapper(&mut self, parent: NodeId, child: NodeId, row: bool, align: MainAlign, padding: [f64; 4]) -> Result<NodeId, IoError> {
        let (cw, ch, ih, iv) = match self.doc.get(child) {
            Some(n) => (n.size.width, n.size.height, n.item.size_h, n.item.size_v),
            None => return Err(bad("missing layer")),
        };
        let at = self.doc.children(parent).iter().position(|c| *c == child).unwrap_or(0);
        let id = self.frame(parent, "Margin", Size::new(cw + padding[0] + padding[2], ch + padding[1] + padding[3]))?;
        self.doc.reparent(child, id, 0).map_err(|e| bad(e.to_string()))?;
        if let Some(f) = self.doc.get_mut(parent) {
            f.children.retain(|c| *c != id);
            f.children.insert(at.min(f.children.len()), id);
        }
        let later = |b: &Self, h: bool| b.fill_later.contains(&(child, h));
        let (lh, lv) = (later(self, true), later(self, false));
        if let Some(w) = self.doc.get_mut(id) {
            if row {
                w.item.size_v = SizeMode::Fill;
                w.item.size_h = if ih == SizeMode::Fill || lh { SizeMode::Fill } else { SizeMode::Hug };
            } else {
                w.item.size_h = SizeMode::Fill;
                w.item.size_v = if iv == SizeMode::Fill || lv { SizeMode::Fill } else { SizeMode::Hug };
            }
            w.layout = Some(AutoLayout {
                direction: if row { LayoutDirection::Vertical } else { LayoutDirection::Horizontal },
                padding,
                main_align: align,
                ..AutoLayout::default()
            });
        }
        Ok(id)
    }

    /// The children of flex container `i` in `frame` (a row or a column, wrapping or not).
    fn flex_children(&mut self, i: usize, frame: NodeId, s: &Style, ctx: &Ctx, inset: [f64; 4]) -> Result<bool, IoError> {
        let row = s.row;
        let item_ctx = Ctx { flow: Flow::Flex { row }, ..*ctx };
        let mut items: Vec<(i32, Item)> = Vec::new();
        let mut abs = Vec::new();
        let mut text: Vec<usize> = Vec::new();
        let kids = self.kids(i);
        let flush = |b: &mut Self, text: &mut Vec<usize>, items: &mut Vec<(i32, Item)>| -> Result<(), IoError> {
            if text.is_empty() {
                return Ok(());
            }
            let pieces: Vec<Piece> = text.iter().map(|t| Piece::Text(*t)).collect();
            text.clear();
            if let Some(props) = b.text_props(i, &pieces) {
                let name = b.text_layer_name(None, &props.content);
                let anon = b.anonymous(i);
                let id = b.text_layer(frame, &name, props, i, &anon, &item_ctx, [Some(0.0); 4])?;
                items.push((0, Item::plain(id)));
            }
            Ok(())
        };
        for c in kids {
            if !self.shown(c) {
                continue;
            }
            if matches!(self.dom.nodes[c].content, Content::Text(_)) {
                text.push(c);
                continue;
            }
            flush(self, &mut text, &mut items)?;
            if self.out_of_flow(c) {
                abs.push(c);
            } else if let Some(it) = self.element(c, frame, &item_ctx)? {
                items.push((self.st(c).order, it));
            }
        }
        flush(self, &mut text, &mut items)?;
        self.positioned_children(&abs, frame, ctx)?;
        if items.is_empty() {
            return Ok(false);
        }
        items.sort_by_key(|(o, _)| *o);
        let mut items: Vec<Item> = items.into_iter().map(|(_, it)| it).collect();
        let mut justify = match s.justify.as_str() {
            "center" => MainAlign::Center,
            "flex-end" | "end" | "right" => MainAlign::End,
            "space-between" => MainAlign::SpaceBetween,
            "space-around" | "space-evenly" => {
                self.skip(format!("justify-content: {} (as space-between)", s.justify));
                if items.len() > 1 {
                    MainAlign::SpaceBetween
                } else {
                    MainAlign::Center
                }
            }
            _ => MainAlign::Start,
        };
        if s.reverse {
            items.reverse();
            justify = match justify {
                MainAlign::Start => MainAlign::End,
                MainAlign::End => MainAlign::Start,
                j => j,
            };
        }
        let (main_gap, line_gap) = if row { (s.column_gap, s.row_gap) } else { (s.row_gap, s.column_gap) };
        let css_gap = clamp_len(main_gap.or_zero(Some(ctx.avail_w)));
        let cross_gap = clamp_len(line_gap.or_zero(Some(ctx.avail_w)));
        // Margins along the flow: between items they add to the gap; `auto` takes the free
        // space.
        let (before, after) = if row { (3, 1) } else { (0, 2) };
        let n = items.len();
        let mut dists: Vec<Option<f64>> = Vec::with_capacity(n.saturating_sub(1));
        for k in 0..n.saturating_sub(1) {
            dists.push(match (items[k].margin[after], items[k + 1].margin[before]) {
                (Some(a), Some(b)) => Some(css_gap + a + b),
                _ => None,
            });
        }
        let lead = items[0].margin[before];
        let trail = items[n - 1].margin[after];
        let space_between = justify == MainAlign::SpaceBetween;
        let fixed: Vec<f64> = dists.iter().flatten().copied().collect();
        let (gap, spacers) = if space_between || dists.is_empty() {
            // (A lone item keeps the declared gap for the ones added later.)
            (css_gap, vec![None; dists.len()])
        } else if dists.iter().all(Option::is_some) {
            spacing(&fixed)
        } else {
            // `auto` margins: spacers that fill; the others keep their distance.
            let g = 0.0;
            (g, dists.iter().map(|d| d.map(|v| (v > 0.5).then_some(v)).unwrap_or(Some(-1.0))).collect())
        };
        // Across the flow: shared margins become padding, the rest wrappers.
        let (c0, c1) = if row { (0, 2) } else { (3, 1) };
        let across: Vec<(Option<f64>, Option<f64>)> = items.iter().map(|it| (it.margin[c0], it.margin[c1])).collect();
        let common0 = across.iter().map(|m| m.0.unwrap_or(0.0).max(0.0)).fold(f64::INFINITY, f64::min);
        let common1 = across.iter().map(|m| m.1.unwrap_or(0.0).max(0.0)).fold(f64::INFINITY, f64::min);
        let container_align = align_of(&s.align_items).unwrap_or(Align::Stretch);
        let main_dir_align = |a: Align| match a {
            Align::Center => MainAlign::Center,
            Align::End => MainAlign::End,
            _ => MainAlign::Start,
        };
        for (k, it) in items.iter_mut().enumerate() {
            let own = it.el.and_then(|e| align_of(&self.st(e).align_self));
            let auto_align = match across[k] {
                (None, None) => Some(Align::Center),
                (None, Some(_)) => Some(Align::End),
                (Some(_), None) => Some(Align::Start),
                _ => None,
            };
            let want = auto_align.or(own).unwrap_or(container_align);
            let extra = (across[k].0.unwrap_or(0.0).max(0.0) - common0, across[k].1.unwrap_or(0.0).max(0.0) - common1);
            let cross_fill = self.doc.get(it.id).is_some_and(|nd| if row { nd.item.size_v == SizeMode::Fill } else { nd.item.size_h == SizeMode::Fill }) || self.fill_later.contains(&(it.id, !row));
            let differs = !cross_fill && want != container_align && !(want == Align::Stretch || (container_align == Align::Stretch && want == Align::Start));
            if extra.0 > 0.5 || extra.1 > 0.5 || differs {
                let pad = if row { [0.0, extra.0, 0.0, extra.1] } else { [extra.0, 0.0, extra.1, 0.0] };
                if let Ok(w) = self.cross_wrapper(frame, it.id, row, main_dir_align(want), pad) {
                    it.id = w;
                }
            }
        }
        let mut order = Vec::new();
        if lead.is_none() && !space_between {
            order.push(self.spacer(frame, row, None)?);
        }
        for (k, it) in items.iter().enumerate() {
            if k > 0 {
                match spacers[k - 1] {
                    Some(v) if v < 0.0 => order.push(self.spacer(frame, row, None)?),
                    Some(v) => order.push(self.spacer(frame, row, Some(v))?),
                    None => {}
                }
            }
            order.push(it.id);
        }
        if trail.is_none() && !space_between {
            order.push(self.spacer(frame, row, None)?);
        }
        self.reorder(frame, &order);
        let (lead_v, trail_v) = (lead.unwrap_or(0.0).max(0.0), trail.unwrap_or(0.0).max(0.0));
        let [t, r, b, l] = inset;
        let padding = if row {
            [l + lead_v, t + common0, r + trail_v, b + common1]
        } else {
            [l + common0, t + lead_v, r + common1, b + trail_v]
        };
        if let Some(f) = self.doc.get_mut(frame) {
            f.layout = Some(AutoLayout {
                direction: if row { LayoutDirection::Horizontal } else { LayoutDirection::Vertical },
                wrap: s.wrap,
                gap,
                cross_gap,
                padding: padding.map(clamp_len),
                main_align: justify,
                cross_align: cross_align(container_align, row),
                ..AutoLayout::default()
            });
        }
        Ok(true)
    }

    /// The children of grid container `i` in `frame`: tracks, cells and gaps.
    fn grid_children(&mut self, i: usize, frame: NodeId, s: &Style, ctx: &Ctx, inset: [f64; 4]) -> Result<bool, IoError> {
        let col_gap = clamp_len(s.column_gap.or_zero(Some(ctx.avail_w)));
        let row_gap = clamp_len(s.row_gap.or_zero(Some(ctx.avail_w)));
        let u = self.units(s);
        let mut columns = tracks(&s.grid_columns, ctx.avail_w, col_gap, u, &mut self.unsupported);
        let rows = tracks(&s.grid_rows, ctx.avail_h.unwrap_or(0.0), row_gap, u, &mut self.unsupported);
        if columns.is_empty() {
            columns.push(if ctx.definite_w { Track::Fr(1.0) } else { Track::Hug });
        }
        // The children in `order`, text runs as anonymous items.
        let mut entries: Vec<(i32, Option<usize>, Vec<usize>)> = Vec::new();
        let mut abs = Vec::new();
        let mut text: Vec<usize> = Vec::new();
        for c in self.kids(i) {
            if !self.shown(c) {
                continue;
            }
            if matches!(self.dom.nodes[c].content, Content::Text(_)) {
                if !self.is_text_space(c) || !text.is_empty() {
                    text.push(c);
                }
                continue;
            }
            if !text.is_empty() {
                entries.push((0, None, std::mem::take(&mut text)));
            }
            if self.out_of_flow(c) {
                abs.push(c);
            } else {
                entries.push((self.st(c).order, Some(c), Vec::new()));
            }
        }
        if !text.is_empty() {
            entries.push((0, None, text));
        }
        entries.sort_by_key(|e| e.0);
        // Cells.
        let ncols = columns.len().min(usize::from(rf_model::MAX_GRID_TRACKS));
        let placements: Vec<(i64, i64, i64, i64)> = entries
            .iter()
            .map(|(_, el, _)| match el {
                Some(e) => {
                    let st = self.st(*e);
                    (line(&st.grid_column.0), line(&st.grid_column.1), line(&st.grid_row.0), line(&st.grid_row.1))
                }
                None => (0, 0, 0, 0),
            })
            .collect();
        let cells = place_cells(&placements, ncols);
        let widths = track_estimates(&columns, ctx.avail_w, col_gap);
        let item_ctx = Ctx { flow: Flow::Grid, ..*ctx };
        let mut order = Vec::new();
        for (k, (_, el, text)) in entries.iter().enumerate() {
            let cell = cells[k];
            let span_w: f64 = widths.iter().skip(cell.column as usize).take(cell.column_span as usize).sum::<f64>() + col_gap * f64::from(cell.column_span.saturating_sub(1));
            let cctx = Ctx { avail_w: if span_w > 0.0 { span_w } else { ctx.avail_w }, avail_h: None, definite_h: false, ..item_ctx };
            let made = match el {
                Some(e) => {
                    let it = self.element(*e, frame, &cctx)?;
                    if let Some(it) = &it {
                        if it.margin.iter().any(|m| m.is_some_and(|v| v.abs() > 0.5)) {
                            self.skip("margins on grid items");
                        }
                    }
                    it.map(|it| it.id)
                }
                None => {
                    let pieces: Vec<Piece> = text.iter().map(|t| Piece::Text(*t)).collect();
                    match self.text_props(i, &pieces) {
                        Some(props) => {
                            let name = self.text_layer_name(None, &props.content);
                            let anon = self.anonymous(i);
                            Some(self.text_layer(frame, &name, props, i, &anon, &cctx, [Some(0.0); 4])?)
                        }
                        None => None,
                    }
                }
            };
            if let Some(id) = made {
                if let Some(n) = self.doc.get_mut(id) {
                    n.item.cell = Some(cell).filter(GridCell::is_valid);
                }
                order.push(id);
            }
        }
        self.positioned_children(&abs, frame, ctx)?;
        if order.is_empty() {
            return Ok(false);
        }
        self.reorder(frame, &order);
        // Implicit rows at a set size.
        let mut rows = rows;
        if let Some(auto) = words_px(&s.grid_auto_rows, u) {
            let needed = cells.iter().map(|c| usize::from(c.row) + usize::from(c.row_span)).max().unwrap_or(0).min(usize::from(rf_model::MAX_GRID_TRACKS));
            while rows.len() < needed {
                rows.push(Track::Fixed(auto));
            }
        }
        let justify = align_of(&s.justify_items).unwrap_or(Align::Stretch);
        let align = align_of(&s.align_items).unwrap_or(Align::Stretch);
        let [t, r, b, l] = inset;
        if let Some(f) = self.doc.get_mut(frame) {
            f.layout = Some(AutoLayout {
                direction: LayoutDirection::Grid,
                gap: col_gap,
                cross_gap: row_gap,
                padding: [l, t, r, b].map(clamp_len),
                main_align: match justify {
                    Align::Center => MainAlign::Center,
                    Align::End => MainAlign::End,
                    _ => MainAlign::Start,
                },
                cross_align: cross_align(align, false),
                columns: columns.into_iter().take(usize::from(rf_model::MAX_GRID_TRACKS)).collect(),
                rows: rows.into_iter().take(usize::from(rf_model::MAX_GRID_TRACKS)).collect(),
                ..AutoLayout::default()
            });
        }
        Ok(true)
    }

    /// A table as a grid of its cells (`colspan`, `rowspan`, `border-spacing`).
    fn table(&mut self, i: usize, parent: NodeId, ctx: &Ctx) -> Result<Option<Item>, IoError> {
        let s = self.st(i);
        let inset = self.inset(s, ctx.avail_w);
        let margin = self.margins(s, ctx.avail_w);
        let (w, h) = self.sides(s, ctx, inset, margin, true, None);
        let id = self.frame(parent, &self.name(i), Size::new(w.len, h.len))?;
        // Rows: the head's first, then the bodies' and bare rows, the foot's last.
        let mut head = Vec::new();
        let mut body = Vec::new();
        let mut foot = Vec::new();
        for c in self.kids(i) {
            if !self.dom.is_element(c) || !self.shown(c) {
                continue;
            }
            match self.st(c).display {
                Display::TableRow => body.push(c),
                Display::TableGroup => {
                    let rows: Vec<usize> = self.kids(c).into_iter().filter(|r| self.dom.is_element(*r) && self.shown(*r) && self.st(*r).display == Display::TableRow).collect();
                    match self.dom.tag(c) {
                        Some("thead") => head.extend(rows),
                        Some("tfoot") => foot.extend(rows),
                        _ => body.extend(rows),
                    }
                }
                _ if self.dom.tag(c) == Some("caption") => self.skip("table caption"),
                _ => {}
            }
        }
        let rows: Vec<usize> = head.into_iter().chain(body).chain(foot).collect();
        let mut taken: std::collections::HashSet<(usize, usize)> = std::collections::HashSet::new();
        let mut cells: Vec<(usize, GridCell)> = Vec::new();
        let max = usize::from(rf_model::MAX_GRID_TRACKS);
        for (r, row) in rows.iter().enumerate().take(max) {
            let mut col = 0;
            for c in self.kids(*row) {
                if !self.dom.is_element(c) || !self.shown(c) || self.st(c).display != Display::TableCell {
                    continue;
                }
                while taken.contains(&(col, r)) {
                    col += 1;
                }
                let span = |name: &str| self.dom.attr(c, name).and_then(|v| v.trim().parse::<usize>().ok()).unwrap_or(1).clamp(1, max);
                let (cs, rs) = (span("colspan"), span("rowspan"));
                if col + cs > max || r + rs > max {
                    self.skip("table cells beyond 100 rows or columns");
                    continue;
                }
                for x in col..col + cs {
                    for y in r..r + rs {
                        taken.insert((x, y));
                    }
                }
                cells.push((c, GridCell { column: col as u16, row: r as u16, column_span: cs as u16, row_span: rs as u16 }));
                col += cs;
            }
        }
        let ncols = cells.iter().map(|(_, c)| usize::from(c.column + c.column_span)).max().unwrap_or(0);
        let spacing = if s.border_collapse { 0.0 } else { clamp_len(s.border_spacing) };
        let sized = s.width.is_some();
        let columns: Vec<Track> = (0..ncols).map(|_| if sized { Track::Fr(1.0) } else { Track::Hug }).collect();
        let content_w = content_width(&w, ctx, margin, inset);
        let cell_w = if ncols > 0 { (content_w - spacing * (ncols.saturating_sub(1)) as f64) / ncols as f64 } else { content_w };
        let cctx = Ctx {
            flow: Flow::Grid,
            avail_w: cell_w.max(0.0),
            avail_h: None,
            definite_w: sized && (w.mode == SizeMode::Fixed || !w.later),
            definite_h: false,
            align: Align::Stretch,
            justify: Align::Stretch,
            cb: if s.position != Position::Static { id } else { ctx.cb },
            cb_el: if s.position != Position::Static { Some(i) } else { ctx.cb_el },
        };
        for (c, cell) in cells {
            if let Some(it) = self.element(c, id, &cctx)? {
                if let Some(n) = self.doc.get_mut(it.id) {
                    n.item.cell = Some(cell);
                }
            }
        }
        let has = !self.doc.children(id).is_empty();
        if has {
            if let Some(f) = self.doc.get_mut(id) {
                f.layout = Some(AutoLayout {
                    direction: LayoutDirection::Grid,
                    gap: spacing,
                    cross_gap: spacing,
                    padding: [inset[3] + spacing, inset[0] + spacing, inset[1] + spacing, inset[2] + spacing].map(clamp_len),
                    columns,
                    ..AutoLayout::default()
                });
            }
        }
        self.size_layer(id, w, h, has);
        self.painted.push((id, i));
        Ok(Some(Item { id, el: Some(i), margin, line: false, inline_align: None }))
    }

    // ---- replaced elements ----

    /// The bytes of URL `src`: a `data:` URL, or a file through the resolver.
    fn fetch(&mut self, src: &str) -> Option<Vec<u8>> {
        let src = src.trim();
        if let Some(rest) = src.strip_prefix("data:").or_else(|| src.strip_prefix("DATA:")) {
            let (meta, data) = rest.split_once(',')?;
            return if meta.to_ascii_lowercase().ends_with(";base64") {
                rf_model::base64_decode(data)
            } else {
                percent_decode(data).map(String::into_bytes)
            };
        }
        if local_path(src).is_none() {
            self.skip("remote image (not downloaded; a grey placeholder is drawn)");
            return None;
        }
        (self.files)(src)
    }

    /// The `width` / `height` attribute of `i` in px.
    fn attr_px(&self, i: usize, name: &str) -> Option<f64> {
        let v = self.dom.attr(i, name)?.trim().trim_end_matches("px");
        v.parse::<f64>().ok().filter(|v| v.is_finite() && *v >= 0.0)
    }

    /// The box of a replaced element with natural size `natural` (`None` when unknown): CSS
    /// sizes, then the `width` / `height` attributes, keeping the aspect ratio.
    fn replaced_size(&self, i: usize, ctx: &Ctx, natural: Option<(f64, f64)>, default: (f64, f64)) -> (f64, f64, bool) {
        let s = self.st(i);
        let inset = self.inset(s, ctx.avail_w);
        let (pad_w, pad_h) = (inset[1] + inset[3], inset[0] + inset[2]);
        let full = s.width.is_some_and(|l| l.px == 0.0 && (l.pct - 100.0).abs() < 0.01);
        let css_w = s.width.and_then(|l| l.resolve(Some(ctx.avail_w))).map(|v| if s.border_box { (v - pad_w).max(0.0) } else { v }).or_else(|| self.attr_px(i, "width"));
        let css_h = s.height.and_then(|l| l.resolve(ctx.avail_h)).map(|v| if s.border_box { (v - pad_h).max(0.0) } else { v }).or_else(|| self.attr_px(i, "height"));
        let ratio = s.aspect_ratio.or_else(|| natural.filter(|n| n.0 > 0.0 && n.1 > 0.0).map(|n| n.0 / n.1));
        let (nw, nh) = natural.unwrap_or(default);
        let (mut w, mut h) = match (css_w, css_h) {
            (Some(w), Some(h)) => (w, h),
            (Some(w), None) => (w, ratio.map_or(nh, |r| w / r)),
            (None, Some(h)) => (ratio.map_or(nw, |r| h * r), h),
            (None, None) => (nw, nh),
        };
        let max_w = s.max_w.and_then(|l| l.resolve(Some(ctx.avail_w)));
        if let Some(m) = max_w.filter(|m| w > *m) {
            if css_h.is_none() {
                h = ratio.map_or(h, |r| m / r);
            }
            w = m;
        }
        if let Some(m) = s.max_h.and_then(|l| l.resolve(ctx.avail_h)).filter(|m| h > *m) {
            h = m;
        }
        (clamp_len(w + pad_w), clamp_len(h + pad_h), full)
    }

    /// Places leaf layer `id` sized `w` × `h` in `ctx` (`fill`: across its parent).
    fn replaced_item(&mut self, i: usize, id: NodeId, ctx: &Ctx, w: f64, h: f64, fill: bool) -> Item {
        let s = self.st(i);
        let margin = self.margins(s, ctx.avail_w);
        let fixed = |len: f64| Side { mode: SizeMode::Fixed, len, later: false, min: None, max: None };
        let ws = if fill && matches!(ctx.flow, Flow::Block | Flow::Flex { .. } | Flow::Grid) {
            Side { mode: SizeMode::Fill, len: w, later: !ctx.definite_w, min: None, max: None }
        } else {
            fixed(w)
        };
        self.size_layer(id, ws, fixed(h), false);
        self.painted.push((id, i));
        Item { id, el: Some(i), margin, line: false, inline_align: None }
    }

    /// An `<img>`: a rectangle with the image as its fill (vectors for an SVG file), or a
    /// grey placeholder when it cannot be read.
    fn image(&mut self, i: usize, parent: NodeId, ctx: &Ctx) -> Result<Option<Item>, IoError> {
        let src = self.dom.attr(i, "src").map(str::to_string).or_else(|| {
            self.dom.attr(i, "srcset").and_then(|v| v.split(',').next()).and_then(|v| v.split_whitespace().next()).map(str::to_string)
        });
        let name = self.dom.attr(i, "alt").map(str::trim).filter(|a| !a.is_empty()).map(|a| a.chars().take(60).collect()).unwrap_or_else(|| {
            src.as_deref().and_then(local_path).and_then(|p| p.rsplit('/').next().map(str::to_string)).filter(|p| !p.is_empty()).unwrap_or_else(|| "Image".into())
        });
        let bytes = src.as_deref().and_then(|s| self.fetch(s));
        if let Some(b) = &bytes {
            let text = std::str::from_utf8(b).ok().filter(|t| crate::looks_like_svg(t));
            if let Some(t) = text {
                let t = t.to_string();
                return self.svg_box(i, parent, ctx, &t, &name);
            }
        }
        let paint = bytes.as_deref().and_then(|b| {
            let blob = crate::image_blob_from_bytes(b).ok()?;
            let natural = (f64::from(blob.width), f64::from(blob.height));
            let id = self.doc.add_image(blob).ok()?;
            Some((id, natural))
        });
        let s = self.st(i);
        let mode = match s.object_fit.as_str() {
            "contain" | "scale-down" => ImageScaleMode::Fit,
            "none" => ImageScaleMode::Crop,
            _ => ImageScaleMode::Fill,
        };
        let natural = paint.as_ref().map(|p| p.1);
        if paint.is_none() {
            self.skip("image not found (a grey placeholder is drawn)");
        }
        let (w, h, fill) = self.replaced_size(i, ctx, natural, (100.0, 100.0));
        let id = self.add(parent, NewNode::new(NodeKind::RoundedRectangle, name, Size::new(w, h)))?;
        let fill_paint = match paint {
            Some((img, _)) => Paint::Image(ImagePaint::new(img, mode)),
            None => Paint::Solid(PLACEHOLDER),
        };
        self.extra_fill.insert(id, fill_paint);
        Ok(Some(self.replaced_item(i, id, ctx, w, h, fill)))
    }

    /// An inline `<svg>`: its vectors through the SVG importer, in a frame of its CSS size.
    fn inline_svg(&mut self, i: usize, parent: NodeId, ctx: &Ctx) -> Result<Option<Item>, IoError> {
        let Content::Svg { markup, .. } = &self.dom.nodes[i].content else { return Ok(None) };
        let markup = markup.clone();
        let s = self.st(i);
        let mut text = markup;
        // Inline SVG may leave out its namespaces; `currentColor` is the page's colour.
        let start_end = text.find('>').unwrap_or(text.len());
        let start = text[..start_end].to_string();
        let mut add = String::new();
        if !start.contains("xmlns=") {
            add.push_str(" xmlns=\"http://www.w3.org/2000/svg\"");
        }
        if text.contains("xlink:") && !start.contains("xmlns:xlink") {
            add.push_str(" xmlns:xlink=\"http://www.w3.org/1999/xlink\"");
        }
        if !start.contains(" color=") {
            let c = s.color;
            let _ = std::fmt::Write::write_fmt(&mut add, format_args!(" color=\"rgba({}, {}, {}, {})\"", (c.r * 255.0).round(), (c.g * 255.0).round(), (c.b * 255.0).round(), c.a));
        }
        if !add.is_empty() && text.len() >= 4 {
            text.insert_str(4, &add);
        }
        let name = self.name(i);
        self.svg_box(i, parent, ctx, &text, &name)
    }

    /// SVG `text` as vectors in a frame of element `i`'s box (scaled to fit, centred).
    fn svg_box(&mut self, i: usize, parent: NodeId, ctx: &Ctx, text: &str, name: &str) -> Result<Option<Item>, IoError> {
        let canvas = svg_canvas(text);
        let (w, h, fill) = self.replaced_size(i, ctx, canvas, (300.0, 150.0));
        let id = self.add(parent, NewNode::new(NodeKind::Frame, name, Size::new(w, h)))?;
        match crate::import_svg_into(self.doc, text, name) {
            Ok((group, skipped)) => {
                for (what, n) in skipped {
                    count(&mut self.unsupported, format!("SVG: {what}"), n);
                }
                let mut stack = vec![group];
                while let Some(g) = stack.pop() {
                    self.count += 1;
                    stack.extend(self.doc.children(g).iter().copied());
                }
                if self.count > MAX_LAYERS {
                    return Err(bad(format!("the page makes more than {MAX_LAYERS} layers")));
                }
                self.doc.reparent(group, id, 0).map_err(|e| bad(e.to_string()))?;
                let s = self.st(i);
                let inset = self.inset(s, ctx.avail_w);
                let (bw, bh) = ((w - inset[1] - inset[3]).max(0.0), (h - inset[0] - inset[2]).max(0.0));
                let (cw, ch) = canvas.unwrap_or((bw, bh));
                if cw > 0.0 && ch > 0.0 {
                    let k = (bw / cw).min(bh / ch);
                    let (dx, dy) = (inset[3] + (bw - cw * k) / 2.0, inset[0] + (bh - ch * k) / 2.0);
                    if let Some(g) = self.doc.get_mut(group) {
                        g.transform = Affine::translate((dx, dy)) * Affine::scale(k) * g.transform;
                    }
                }
            }
            Err(_) => {
                self.skip("unreadable SVG (a grey placeholder is drawn)");
                self.extra_fill.insert(id, Paint::Solid(PLACEHOLDER));
            }
        }
        Ok(Some(self.replaced_item(i, id, ctx, w, h, fill)))
    }

    /// Video, canvas, iframe and the like: a grey box of their size (a video's poster when
    /// it can be read).
    fn placeholder(&mut self, i: usize, parent: NodeId, ctx: &Ctx) -> Result<Option<Item>, IoError> {
        let tag = self.dom.tag(i).unwrap_or("media").to_string();
        let poster = self.dom.attr(i, "poster").map(str::to_string).and_then(|p| self.fetch(&p)).and_then(|b| {
            let blob = crate::image_blob_from_bytes(&b).ok()?;
            let natural = (f64::from(blob.width), f64::from(blob.height));
            Some((self.doc.add_image(blob).ok()?, natural))
        });
        if poster.is_none() {
            self.skip(format!("{tag} (a grey placeholder is drawn)"));
        }
        let default = match tag.as_str() {
            "progress" | "meter" => (160.0, 16.0),
            _ => (300.0, 150.0),
        };
        let (w, h, fill) = self.replaced_size(i, ctx, poster.as_ref().map(|p| p.1), default);
        let id = self.add(parent, NewNode::new(NodeKind::RoundedRectangle, self.name(i), Size::new(w, h)))?;
        let paint = match poster {
            Some((img, _)) => Paint::Image(ImagePaint::new(img, ImageScaleMode::Fill)),
            None => Paint::Solid(PLACEHOLDER),
        };
        self.extra_fill.insert(id, paint);
        Ok(Some(self.replaced_item(i, id, ctx, w, h, fill)))
    }

    /// A form control: a box with its value (or placeholder) as text.
    fn control(&mut self, i: usize, parent: NodeId, ctx: &Ctx) -> Result<Option<Item>, IoError> {
        let s = self.st(i);
        let tag = self.dom.tag(i).unwrap_or("input");
        let kind = self.dom.attr(i, "type").unwrap_or("text").to_ascii_lowercase();
        if tag == "input" && matches!(kind.as_str(), "checkbox" | "radio") {
            let item = self.leaf(i, parent, ctx)?;
            if let (Some(it), true) = (&item, self.dom.attr(i, "checked").is_some()) {
                self.extra_fill.insert(it.id, Paint::Solid(ACCENT));
            }
            return Ok(item);
        }
        if tag == "input" && matches!(kind.as_str(), "range" | "color" | "file" | "image") {
            return self.placeholder(i, parent, ctx);
        }
        let (content, muted) = match tag {
            "textarea" => (self.dom.text_of(i), false),
            "select" => {
                let options: Vec<usize> = (0..self.dom.nodes.len()).filter(|o| self.dom.tag(*o) == Some("option") && self.within(*o, i)).collect();
                let pick = options.iter().find(|o| self.dom.attr(**o, "selected").is_some()).or(options.first());
                (pick.map(|o| self.dom.text_of(*o).trim().to_string()).unwrap_or_default() + " ▾", false)
            }
            _ if matches!(kind.as_str(), "submit" | "button" | "reset") => {
                let default = match kind.as_str() {
                    "submit" => "Submit",
                    "reset" => "Reset",
                    _ => "",
                };
                (self.dom.attr(i, "value").unwrap_or(default).to_string(), false)
            }
            _ if kind == "password" => (self.dom.attr(i, "value").map(|v| "•".repeat(v.chars().count())).unwrap_or_default(), false),
            _ => match self.dom.attr(i, "value").filter(|v| !v.is_empty()) {
                Some(v) => (v.to_string(), false),
                None => (self.dom.attr(i, "placeholder").unwrap_or("").to_string(), true),
            },
        };
        let inset = self.inset(s, ctx.avail_w);
        let margin = self.margins(s, ctx.avail_w);
        let mut st = s.clone();
        // Text fields have a default width; buttons and selects fit their text.
        let button = matches!(kind.as_str(), "submit" | "button" | "reset") || tag == "select";
        if st.width.is_none() && !button {
            let cols = self.attr_px(i, if tag == "textarea" { "cols" } else { "size" }).unwrap_or(20.0).clamp(1.0, 500.0);
            st.width = Some(Len::px(cols * s.font_size * 0.55 + if s.border_box { inset[1] + inset[3] } else { 0.0 }));
        }
        if tag == "textarea" && st.height.is_none() {
            let rows = self.attr_px(i, "rows").unwrap_or(2.0).clamp(1.0, 500.0);
            st.height = Some(Len::px(rows * s.font_size * 1.2 + if s.border_box { inset[0] + inset[2] } else { 0.0 }));
        }
        let (w, h) = self.sides(&st, ctx, inset, margin, true, None);
        let id = self.frame(parent, &self.name(i), Size::new(w.len, h.len))?;
        let mut has = false;
        if !content.trim().is_empty() {
            let mut p = TextProps::new(content.clone(), s.font_size);
            p.family = s.family.clone();
            p.weight = s.weight;
            p.italic = s.italic;
            p.line_height = s.line_height;
            p.letter_spacing = s.letter_spacing;
            p.align = s.text_align;
            if p.is_valid() {
                let natural = measure(&p, None);
                let wraps = tag == "textarea";
                let inner_w = (w.len - inset[1] - inset[3]).max(1.0);
                p.auto_resize = if wraps { TextAutoResize::Height } else { TextAutoResize::WidthAndHeight };
                let size = if wraps { Size::new(inner_w, measure(&p, Some(inner_w)).height) } else { natural };
                let mut n = NewNode::new(NodeKind::Text, text_name(&content), size);
                let mut c = s.color;
                if muted {
                    c.a *= 0.55;
                }
                n.fills = vec![Paint::Solid(c)];
                n.props = NodeProps::Text(p);
                let t = self.add(id, n)?;
                if wraps {
                    if let Some(tn) = self.doc.get_mut(t) {
                        tn.item.size_h = SizeMode::Fill;
                    }
                }
                has = true;
            }
        }
        if let Some(f) = self.doc.get_mut(id) {
            f.clips_content = true;
            f.layout = Some(AutoLayout {
                direction: if tag == "textarea" { LayoutDirection::Vertical } else { LayoutDirection::Horizontal },
                padding: [inset[3], inset[0], inset[1], inset[2]].map(clamp_len),
                main_align: if button { MainAlign::Center } else { main_align(s.text_align) },
                cross_align: if tag == "textarea" { CrossAlign::Start } else { CrossAlign::Center },
                ..AutoLayout::default()
            });
        }
        let _ = has;
        self.size_layer(id, w, h, true);
        self.painted.push((id, i));
        Ok(Some(Item { id, el: Some(i), margin, line: false, inline_align: None }))
    }

    /// Whether node `n` is inside element `ancestor`.
    fn within(&self, n: usize, ancestor: usize) -> bool {
        let mut k = self.dom.nodes[n].parent;
        while let Some(p) = k {
            if p == ancestor {
                return true;
            }
            k = self.dom.nodes[p].parent;
        }
        false
    }

    // ---- the page ----

    /// The page: `html` and `body` as one frame the viewport wide, hugging the content.
    fn page(&mut self, page: NodeId, fallback: &str) -> Result<NodeId, IoError> {
        let dom = self.dom;
        let html = dom.find("html");
        let body = dom.find("body").ok_or_else(|| bad("the page has no body"))?;
        let bs = self.st(body);
        let hs = html.map_or(self.initial, |h| self.st(h));
        let title = dom.find("title").map(|t| dom.text_of(t).split_whitespace().collect::<Vec<_>>().join(" ")).filter(|t| !t.is_empty());
        self.title = title.clone();
        let name = title.unwrap_or_else(|| fallback.to_string());
        if self.holds(body) == Holds::Nothing {
            let scripted = dom.find("script").is_some();
            return Err(bad(if scripted {
                "the page has no content rf can import: it is built by JavaScript (save the rendered page from the browser, or render the component to HTML, first)"
            } else {
                "the page has no content rf can import"
            }));
        }
        let root = self.frame(page, &name, Size::new(self.vw, 0.0))?;
        self.root = root;
        let vw = self.vw;
        let html_inset = self.inset(hs, vw);
        let html_margin = self.margins(hs, vw).map(|m| m.unwrap_or(0.0).max(0.0));
        let body_margin = self.margins(bs, vw).map(|m| m.unwrap_or(0.0).max(0.0));
        let body_inset = self.inset(bs, vw);
        let outer: [f64; 4] = std::array::from_fn(|k| html_inset[k] + html_margin[k] + body_margin[k]);
        let content_w = (vw - outer[1] - outer[3] - body_inset[1] - body_inset[3]).max(0.0);
        let ctx = Ctx {
            flow: Flow::Block,
            avail_w: content_w,
            avail_h: None,
            definite_w: true,
            definite_h: false,
            align: align_of(&bs.align_items).unwrap_or(Align::Stretch),
            justify: align_of(&bs.justify_items).unwrap_or(Align::Stretch),
            cb: root,
            cb_el: None,
        };
        let inset: [f64; 4] = std::array::from_fn(|k| outer[k] + body_inset[k]);
        if bs.display.flex() {
            self.flex_children(body, root, bs, &ctx, inset)?;
        } else if bs.display.grid() {
            self.grid_children(body, root, bs, &ctx, inset)?;
        } else {
            // The body's margins meet its first and last child's.
            let escape = (body_inset[0] == 0.0, body_inset[2] == 0.0);
            let (_, top, bottom) = self.flow_children(body, root, bs, &ctx, inset, escape)?;
            if let Some(l) = self.doc.get_mut(root).and_then(|n| n.layout.as_mut()) {
                if let Some(t) = top {
                    l.padding[1] = clamp_len(html_inset[0] + html_margin[0] + collapse(body_margin[0], t).max(0.0));
                }
                if let Some(b) = bottom {
                    l.padding[3] = clamp_len(html_inset[2] + html_margin[2] + collapse(body_margin[2], b).max(0.0));
                }
            }
        }
        if self.doc.get(root).is_some_and(|n| n.layout.is_none()) {
            if let Some(n) = self.doc.get_mut(root) {
                n.layout = Some(AutoLayout { direction: LayoutDirection::Vertical, padding: [inset[3], inset[0], inset[1], inset[2]].map(clamp_len), ..AutoLayout::default() });
            }
        }
        let min_h = [hs.min_h, bs.min_h].iter().flatten().filter_map(|l| l.resolve(Some(self.vh))).map(clamp_len).fold(0.0, f64::max);
        if let Some(n) = self.doc.get_mut(root) {
            n.item.size_h = SizeMode::Fixed;
            n.item.size_v = SizeMode::Hug;
            n.item.min_h = (min_h > 0.0).then_some(min_h);
            n.clips_content = true;
        }
        // The page background: the root's, else the body's (as browsers paint the canvas).
        let bg_el = match html {
            Some(h) if self.st(h).bg_color.is_some() || !self.st(h).bg_images.is_empty() => Some(h),
            _ if bs.bg_color.is_some() || !bs.bg_images.is_empty() => Some(body),
            _ => None,
        };
        match bg_el {
            Some(e) => self.painted.push((root, e)),
            None => {
                if let Some(n) = self.doc.get_mut(root) {
                    n.fills = vec![Paint::Solid(WHITE)];
                }
            }
        }
        for name in bs.unsupported.iter().chain(html.map_or(&[][..], |_| &hs.unsupported[..])) {
            self.skip(format!("CSS {name}"));
        }
        Ok(root)
    }

    /// A React component (rf's export): its root element is the frame.
    fn component(&mut self, page: NodeId, fallback: &str) -> Result<NodeId, IoError> {
        let html = self.dom.nodes[0].children.first().copied().ok_or_else(|| bad("the component has no markup"))?;
        let first = self.dom.nodes[html].children.iter().copied().find(|c| self.dom.is_element(*c) && self.shown(*c));
        let Some(el) = first else { return Err(bad("the component has no markup rf can import (its JSX must be plain elements)")) };
        let ctx = Ctx {
            flow: Flow::Root,
            avail_w: self.vw,
            avail_h: Some(self.vh),
            definite_w: true,
            definite_h: false,
            align: Align::Stretch,
            justify: Align::Stretch,
            cb: page,
            cb_el: None,
        };
        // The root is its own containing block.
        let item = self.element(el, page, &ctx)?.ok_or_else(|| bad("the component shows nothing"))?;
        self.root = item.id;
        if let Some(n) = self.doc.get_mut(item.id) {
            if n.name == "div" || n.name.is_empty() {
                n.name = fallback.to_string();
            }
        }
        Ok(item.id)
    }

    // ---- after building ----

    fn finish(&mut self, root: NodeId) -> Result<NodeId, IoError> {
        let m: rf_editor::TextMeasure = Arc::new(|p: &TextProps, w: Option<f64>| measure(p, w));
        rf_editor::lay_out_tree(self.doc, Some(&m), root);
        // Second pass: sides that fill their (hugging) parent.
        let later = std::mem::take(&mut self.fill_later);
        for &(id, horizontal) in &later {
            // A lone one-line text in a box that hugs it (a button's label) looks the same
            // hugging, and then grows with its words.
            if horizontal && self.lone_text(id, &later) {
                continue;
            }
            if let Some(n) = self.doc.get_mut(id) {
                if horizontal {
                    n.item.size_h = SizeMode::Fill;
                    if let NodeProps::Text(p) = &mut n.props {
                        if p.auto_resize == TextAutoResize::WidthAndHeight {
                            p.auto_resize = TextAutoResize::Height;
                        }
                    }
                } else {
                    n.item.size_v = SizeMode::Fill;
                    if let NodeProps::Text(p) = &mut n.props {
                        p.auto_resize = TextAutoResize::Fixed;
                    }
                }
            }
        }
        rf_editor::lay_out_tree(self.doc, Some(&m), root);
        self.place(&m);
        for (id, el) in std::mem::take(&mut self.painted) {
            self.paint(id, el);
        }
        for (id, p) in std::mem::take(&mut self.extra_fill) {
            if let Some(n) = self.doc.get_mut(id) {
                n.fills.push(p);
                if n.fills.len() > rf_model::MAX_PAINTS {
                    let cut = n.fills.len() - rf_model::MAX_PAINTS;
                    n.fills.drain(..cut);
                }
            }
        }
        Ok(self.unwrap_page(root))
    }

    /// Whether `id` is a one-line text alone in a vertical layout that hugs its width and
    /// keeps hugging (`later`: the sides still to fill).
    fn lone_text(&self, id: NodeId, later: &[(NodeId, bool)]) -> bool {
        let Some(n) = self.doc.get(id) else { return false };
        let NodeProps::Text(p) = &n.props else { return false };
        let Some((pid, parent)) = n.parent.and_then(|p| Some((p, self.doc.get(p)?))) else { return false };
        p.auto_resize == TextAutoResize::WidthAndHeight
            && parent.item.size_h == SizeMode::Hug
            && parent.item.min_w.is_none()
            && parent.item.max_w.is_none()
            && !later.contains(&(pid, true))
            && parent.layout.as_ref().is_some_and(|l| l.direction == LayoutDirection::Vertical)
            && parent.children.iter().all(|c| *c == id || self.doc.get(*c).is_some_and(|c| c.item.absolute))
    }

    /// A page whose body holds one fixed-width box and paints nothing of its own imports as
    /// that box.
    fn unwrap_page(&mut self, root: NodeId) -> NodeId {
        if self.jsx {
            return root;
        }
        let Some(r) = self.doc.get(root) else { return root };
        let plain = r.fills.len() == 1 && r.fills[0] == Paint::Solid(WHITE) && r.effects.is_empty() && r.strokes.is_empty();
        let no_pad = r.layout.as_ref().is_some_and(|l| l.padding.iter().all(|p| *p == 0.0));
        let [only] = r.children.as_slice() else { return root };
        let only = *only;
        let ok = self.doc.get(only).is_some_and(|c| c.item.size_h == SizeMode::Fixed && !c.item.absolute && c.kind == NodeKind::Frame);
        if !(plain && no_pad && ok) {
            return root;
        }
        let page = r.parent.unwrap_or(self.doc.first_page());
        let at = self.doc.children(page).iter().position(|c| *c == root).unwrap_or(0);
        if self.doc.reparent(only, page, at).is_err() {
            return root;
        }
        let _ = self.doc.remove(root);
        let title = self.title.clone();
        if let Some(n) = self.doc.get_mut(only) {
            // The page's title names the box it is.
            if let Some(t) = title {
                n.name = t;
            }
            n.transform = Affine::IDENTITY;
            if n.item.size_v == SizeMode::Fill {
                n.item.size_v = SizeMode::Fixed;
            }
        }
        only
    }

    /// Places absolutely positioned layers against their containing blocks.
    fn place(&mut self, m: &rf_editor::TextMeasure) {
        for p in std::mem::take(&mut self.positioned) {
            let s = self.st(p.el);
            // The containing block's padding box, in page coordinates.
            let cb_rect = if p.fixed {
                Rect::new(0.0, 0.0, self.vw, self.vh)
            } else {
                let size = self.doc.get(p.cb).map_or(Size::ZERO, |n| n.size);
                let world = rf_scene::world_transform(self.doc, p.cb).unwrap_or(Affine::IDENTITY);
                let root_inv = rf_scene::world_transform(self.doc, self.root).unwrap_or(Affine::IDENTITY).inverse();
                let b = p.cb_el.map(|e| self.st(e).border.map(|e| e.width)).unwrap_or([0.0; 4]);
                let r = (root_inv * world).transform_rect_bbox(Rect::new(b[3], b[0], size.width - b[1], size.height - b[2]));
                if r.width() < 0.0 || r.height() < 0.0 {
                    Rect::from_origin_size(r.origin(), Size::ZERO)
                } else {
                    r
                }
            };
            let (cw, ch) = (cb_rect.width(), cb_rect.height());
            let inset: [Option<f64>; 4] = std::array::from_fn(|k| s.inset[k].map(|l| l.or_zero(Some(if k % 2 == 0 { ch } else { cw }))));
            let margin = self.margins(s, cw).map(|m| m.unwrap_or(0.0));
            let Some(node) = self.doc.get(p.id) else { continue };
            let mut size = node.size;
            let mut changed = false;
            if inset[1].is_some() && inset[3].is_some() && s.width.is_none() && !s.fit_w {
                size.width = clamp_len(cw - inset[1].unwrap_or(0.0) - inset[3].unwrap_or(0.0) - margin[1] - margin[3]);
                changed = true;
            }
            if inset[0].is_some() && inset[2].is_some() && s.height.is_none() && !s.fit_h {
                size.height = clamp_len(ch - inset[0].unwrap_or(0.0) - inset[2].unwrap_or(0.0) - margin[0] - margin[2]);
                changed = true;
            }
            // Percent sizes of an absolute box refer to its containing block.
            if let Some(n) = self.doc.get_mut(p.id) {
                if changed {
                    if (size.width - n.size.width).abs() > 1e-9 {
                        n.item.size_h = SizeMode::Fixed;
                    }
                    if (size.height - n.size.height).abs() > 1e-9 {
                        n.item.size_v = SizeMode::Fixed;
                    }
                    n.size = size;
                    if let NodeProps::Text(t) = &mut n.props {
                        if t.auto_resize == TextAutoResize::WidthAndHeight {
                            t.auto_resize = TextAutoResize::Height;
                        }
                        if t.auto_resize == TextAutoResize::Height {
                            n.size.height = measure(t, Some(size.width)).height;
                        }
                    }
                }
            }
            if changed {
                rf_editor::lay_out_tree(self.doc, Some(m), p.id);
            }
            let size = self.doc.get(p.id).map_or(size, |n| n.size);
            // Where the box goes: by its insets, else where it would have been (the parent's
            // content corner).
            let parent = self.doc.get(p.id).and_then(|n| n.parent).unwrap_or(self.root);
            let root_inv = rf_scene::world_transform(self.doc, self.root).unwrap_or(Affine::IDENTITY).inverse();
            let parent_world = root_inv * rf_scene::world_transform(self.doc, parent).unwrap_or(Affine::IDENTITY);
            let pad = self.doc.get(parent).and_then(|n| n.layout.as_ref()).map_or([0.0; 4], |l| l.padding);
            let static_at = parent_world * kurbo::Point::new(pad[0], pad[1]);
            let x = match (inset[3], inset[1]) {
                (Some(l), _) => cb_rect.x0 + l + margin[3],
                (None, Some(r)) => cb_rect.x1 - r - margin[1] - size.width,
                (None, None) => static_at.x + margin[3],
            };
            let y = match (inset[0], inset[2]) {
                (Some(t), _) => cb_rect.y0 + t + margin[0],
                (None, Some(b)) => cb_rect.y1 - b - margin[2] - size.height,
                (None, None) => static_at.y + margin[0],
            };
            let (dx, dy, rot) = transform_of(&s.transform, size, self.units(s));
            let mut t = Affine::translate((x + dx, y + dy));
            if rot != 0.0 {
                let c = Vec2::new(size.width / 2.0, size.height / 2.0);
                t = t * Affine::translate(c) * Affine::rotate(rot.to_radians()) * Affine::translate(-c);
            }
            let local = parent_world.inverse() * t;
            let h_constraint = match (inset[3].is_some(), inset[1].is_some()) {
                (true, true) if s.width.is_none() => Constraint::Stretch,
                (false, true) => Constraint::Max,
                _ => Constraint::Min,
            };
            let v_constraint = match (inset[0].is_some(), inset[2].is_some()) {
                (true, true) if s.height.is_none() => Constraint::Stretch,
                (false, true) => Constraint::Max,
                _ => Constraint::Min,
            };
            if let Some(n) = self.doc.get_mut(p.id) {
                if local.as_coeffs().iter().all(|v| v.is_finite()) {
                    n.transform = local;
                }
                n.constraints.horizontal = h_constraint;
                n.constraints.vertical = v_constraint;
            }
        }
    }

    /// Fills, strokes, corner radii and effects of box `id` from element `el`'s style, at the
    /// size layout gave it.
    fn paint(&mut self, id: NodeId, el: usize) {
        let s = self.st(el);
        let Some(size) = self.doc.get(id).map(|n| n.size) else { return };
        let (w, h) = (size.width, size.height);
        let u = self.units(s);
        let mut fills: Vec<Paint> = Vec::new();
        if let Some(c) = s.bg_color {
            fills.push(Paint::Solid(c));
        }
        for (k, layer) in s.bg_images.iter().enumerate().rev() {
            let layer = layer.trim();
            let size_spec = s.bg_size.get(k % s.bg_size.len().max(1)).map_or("auto", |v| v.as_str());
            let repeat = s.bg_repeat.get(k % s.bg_repeat.len().max(1)).map_or("repeat", |v| v.as_str());
            if let Some(url) = css_in::func(layer, "url") {
                let url = url.trim().trim_matches(|c| c == '"' || c == '\'').to_string();
                let bytes = self.fetch(&url);
                let paint = bytes.and_then(|b| crate::image_blob_from_bytes(&b).ok()).and_then(|blob| self.doc.add_image(blob).ok());
                match paint {
                    Some(img) => {
                        let lower = size_spec.to_ascii_lowercase();
                        let mode = if lower.contains("contain") {
                            ImageScaleMode::Fit
                        } else if lower.contains("cover") || repeat.contains("no-repeat") {
                            ImageScaleMode::Fill
                        } else {
                            ImageScaleMode::Tile
                        };
                        fills.push(Paint::Image(ImagePaint::new(img, mode)));
                    }
                    None => self.skip("background image not found"),
                }
            } else if let Some(g) = gradient(layer, w, h, s.color, u, &mut self.unsupported) {
                fills.push(g);
            } else if !layer.eq_ignore_ascii_case("none") {
                self.skip("CSS background image this importer cannot read");
            }
        }
        let strokes = self.strokes(s);
        let effects = {
            let mut e = self.shadows(&s.box_shadow, s, false);
            e.extend(self.filters(&s.filter, &s.backdrop, s));
            if e.len() > rf_model::MAX_EFFECTS {
                self.skip("more than 8 shadows and blurs");
                let cut = e.len() - rf_model::MAX_EFFECTS;
                e.drain(..cut);
            }
            e
        };
        let short = w.min(h);
        let radii: [f64; 4] = std::array::from_fn(|k| clamp_len(s.radius[k].or_zero(Some(short))).min(short / 2.0).max(0.0));
        let Some(n) = self.doc.get_mut(id) else { return };
        if fills.len() > rf_model::MAX_PAINTS {
            let cut = fills.len() - rf_model::MAX_PAINTS;
            fills.drain(..cut);
        }
        n.fills = fills;
        n.strokes = strokes;
        n.effects = effects;
        match n.kind {
            NodeKind::Frame | NodeKind::RoundedRectangle if radii.iter().any(|r| *r > 0.0) => n.props = NodeProps::RoundedRect { radii },
            _ => {}
        }
    }

    /// The border as an inside stroke (per side when they differ) and the outline as an
    /// outside (or centred) one.
    fn strokes(&mut self, s: &Style) -> Vec<Stroke> {
        let mut out = Vec::new();
        let sides: Vec<&css_in::Edge> = s.border.iter().filter(|e| e.width > 0.0).collect();
        if let Some(first) = sides.iter().max_by(|a, b| a.width.total_cmp(&b.width)) {
            let same = s.border.iter().all(|e| e.width == first.width && e.color == first.color && e.style == first.style);
            if !s.border.iter().filter(|e| e.width > 0.0).all(|e| e.color == first.color) {
                self.skip("border sides of different colours (drawn in one)");
            }
            let mut st = Stroke::new(Paint::Solid(first.color), first.width);
            st.align = StrokeAlign::Inside;
            st.dashes = dashes(first.style, first.width);
            if !same {
                let [t, r, b, l] = s.border.map(|e| e.width.max(0.0));
                st.sides = Some(StrokeSides { top: t, right: r, bottom: b, left: l });
            }
            out.push(st);
        }
        if let Some((w, c, off, dashed)) = s.outline {
            let mut st = Stroke::new(Paint::Solid(c), w);
            st.align = if (off + w / 2.0).abs() < 0.01 { StrokeAlign::Center } else { StrokeAlign::Outside };
            if off.abs() > 0.01 && st.align == StrokeAlign::Outside {
                self.skip("outline-offset");
            }
            if dashed {
                st.dashes = vec![w * 3.0, w * 3.0];
            }
            out.push(st);
        }
        out
    }

    /// `box-shadow` (or `text-shadow` when `text`) as shadows, the top one last.
    fn shadows(&mut self, v: &str, s: &Style, text: bool) -> Vec<Effect> {
        let mut out = Vec::new();
        if v.trim().is_empty() {
            return out;
        }
        let u = self.units(s);
        for part in css_in::split_top(v, ',') {
            let words = css_in::words(part);
            let inset = words.iter().any(|w| w.eq_ignore_ascii_case("inset"));
            let color = words.iter().find_map(|w| if css_in::length(w, u).is_some() { None } else { css_in::color(w, s.color) }).unwrap_or(s.color);
            let lens: Vec<f64> = words.iter().filter_map(|w| css_in::length(w, u)).map(|l| l.px).collect();
            if lens.len() < 2 {
                continue;
            }
            let o = rf_model::MAX_EFFECT_OFFSET;
            let offset = Vec2::new(lens[0].clamp(-o, o), lens[1].clamp(-o, o));
            let blur = lens.get(2).copied().unwrap_or(0.0).clamp(0.0, rf_model::MAX_EFFECT_BLUR);
            let spread = if text { 0.0 } else { lens.get(3).copied().unwrap_or(0.0).clamp(-rf_model::MAX_EFFECT_SPREAD, rf_model::MAX_EFFECT_SPREAD) };
            if inset && text {
                continue;
            }
            out.push(if inset {
                Effect::InnerShadow { color, offset, blur, spread, visible: true }
            } else {
                Effect::DropShadow { color, offset, blur, spread, visible: true, show_behind: false }
            });
        }
        out.reverse();
        out
    }

    /// `filter: blur()` as a layer blur, `drop-shadow()` as a shadow, `backdrop-filter:
    /// blur()` as a background blur (CSS blurs are half rf's radius).
    fn filters(&mut self, filter: &str, backdrop: &str, s: &Style) -> Vec<Effect> {
        let u = self.units(s);
        let mut out = Vec::new();
        for (v, back) in [(filter, false), (backdrop, true)] {
            for f in css_in::words(v) {
                let fname = f.split('(').next().unwrap_or("").to_ascii_lowercase();
                match (fname.as_str(), css_in::func(f, &fname)) {
                    ("blur", Some(a)) => {
                        let r = css_in::length(a, u).map_or(0.0, |l| l.px * 2.0).clamp(0.0, rf_model::MAX_EFFECT_BLUR);
                        out.push(if back { Effect::BackgroundBlur { radius: r, visible: true } } else { Effect::LayerBlur { radius: r, visible: true } });
                    }
                    ("drop-shadow", Some(a)) if !back => out.extend(self.shadows(a, s, true)),
                    _ => self.skip(format!("CSS {}({}) filter", if back { "backdrop-filter: " } else { "" }, fname)),
                }
            }
        }
        out
    }
}

/// Distances between neighbours as one gap and spacers: equal ones are the gap; otherwise
/// the smallest is, and longer ones get a spacer (which adds a gap of its own), or the gap
/// is 0 and every distance is a spacer.
fn spacing(dists: &[f64]) -> (f64, Vec<Option<f64>>) {
    let d: Vec<f64> = dists.iter().map(|v| v.max(0.0)).collect();
    let Some(first) = d.first().copied() else { return (0.0, Vec::new()) };
    if d.iter().all(|v| (v - first).abs() < 0.5) {
        return (clamp_len(first), vec![None; d.len()]);
    }
    let min = d.iter().copied().fold(f64::INFINITY, f64::min);
    let gap = if d.iter().all(|v| (v - min).abs() < 0.5 || *v >= 2.0 * min) { min } else { 0.0 };
    let spacers = d.iter().map(|v| (v - gap > 0.5).then(|| clamp_len(v - 2.0 * gap))).collect();
    (clamp_len(gap), spacers)
}

fn dashes(style: &str, w: f64) -> Vec<f64> {
    match style {
        "dashed" => vec![w * 3.0, w * 3.0],
        "dotted" => vec![w, w],
        _ => Vec::new(),
    }
}

/// A single px length (`grid-auto-rows: 80px`), else `None`.
fn words_px(v: &str, u: Units) -> Option<f64> {
    let w = css_in::words(v);
    match w.as_slice() {
        [one] => css_in::length(one, u).filter(|l| l.pct == 0.0 && l.px > 0.0).map(|l| clamp_len(l.px)),
        _ => None,
    }
}

/// A grid line (`3`, `-1`, `span 2`, `auto`): a line number (from 1, negative from the end),
/// minus a span (`-100 - n`... encoded as `i64::MIN + n`), or 0 for auto.
fn line(v: &str) -> i64 {
    let v = v.trim();
    if let Some(n) = v.strip_prefix("span") {
        let n = n.trim().parse::<i64>().unwrap_or(1).clamp(1, 100);
        return i64::MIN + n;
    }
    v.parse::<i64>().unwrap_or(0).clamp(-101, 101)
}

/// Cells for grid items with the given (column start, column end, row start, row end) lines
/// in a grid `ncols` wide: explicit lines first, the rest placed row by row.
fn place_cells(lines: &[(i64, i64, i64, i64)], ncols: usize) -> Vec<GridCell> {
    let ncols = ncols.max(1);
    let max = usize::from(rf_model::MAX_GRID_TRACKS);
    let span_of = |v: i64| if v < i64::MIN + 1000 && v != 0 { Some((v - i64::MIN) as usize) } else { None };
    // (start index, span) of one axis from its two lines; `None` start: auto.
    let axis = |a: i64, b: i64, count: usize| -> (Option<usize>, usize) {
        let resolve = |l: i64| -> Option<usize> {
            match l {
                0 => None,
                l if span_of(l).is_some() => None,
                l if l > 0 => Some((l - 1) as usize),
                l => Some((count as i64 + 1 + l).max(0) as usize),
            }
        };
        let (sa, sb) = (resolve(a), resolve(b));
        let span = span_of(a).or(span_of(b));
        match (sa, sb) {
            (Some(x), Some(y)) if y > x => (Some(x), y - x),
            (Some(x), Some(y)) if y < x => (Some(y), x - y),
            (Some(x), _) => (Some(x), span.unwrap_or(1)),
            (None, Some(y)) => {
                let s = span.unwrap_or(1);
                (Some(y.saturating_sub(s)), s)
            }
            (None, None) => (None, span.unwrap_or(1)),
        }
    };
    let mut taken = std::collections::HashSet::new();
    let mut cells = vec![GridCell::at(0, 0); lines.len()];
    let mut pending = Vec::new();
    for (k, &(cs, ce, rs, re)) in lines.iter().enumerate() {
        let (c, cspan) = axis(cs, ce, ncols);
        let (r, rspan) = axis(rs, re, 0);
        let cspan = cspan.clamp(1, ncols);
        match (c, r) {
            (Some(c), Some(r)) => {
                let c = c.min(ncols - 1);
                let cspan = cspan.min(ncols - c).max(1);
                let r = r.min(max - 1);
                let rspan = rspan.clamp(1, max - r);
                for x in c..c + cspan {
                    for y in r..r + rspan {
                        taken.insert((x, y));
                    }
                }
                cells[k] = GridCell { column: c as u16, row: r as u16, column_span: cspan as u16, row_span: rspan as u16 };
            }
            _ => pending.push((k, c, cspan, r, rspan.max(1))),
        }
    }
    let (mut cur_r, mut cur_c) = (0usize, 0usize);
    for (k, col, cspan, row, rspan) in pending {
        let fits = |c: usize, r: usize, taken: &std::collections::HashSet<(usize, usize)>| c + cspan <= ncols && r + rspan <= max && (c..c + cspan).all(|x| (r..r + rspan).all(|y| !taken.contains(&(x, y))));
        let mut spot = None;
        match (col, row) {
            (Some(c), _) => {
                let c = c.min(ncols - 1);
                let mut r = if c < cur_c { cur_r + 1 } else { cur_r };
                while r < max {
                    if fits(c, r, &taken) {
                        spot = Some((c, r));
                        break;
                    }
                    r += 1;
                }
            }
            (None, Some(r)) => {
                let r = r.min(max - 1);
                spot = (0..ncols).find(|c| fits(*c, r, &taken)).map(|c| (c, r));
            }
            (None, None) => {
                let (mut r, mut c) = (cur_r, cur_c);
                while r < max {
                    if fits(c, r, &taken) {
                        spot = Some((c, r));
                        break;
                    }
                    c += 1;
                    if c + cspan > ncols {
                        c = 0;
                        r += 1;
                    }
                }
            }
        }
        let Some((c, r)) = spot else {
            cells[k] = GridCell { column: 0, row: (max - 1) as u16, column_span: 1, row_span: 1 };
            continue;
        };
        for x in c..c + cspan {
            for y in r..r + rspan {
                taken.insert((x, y));
            }
        }
        if col.is_none() && row.is_none() {
            cur_r = r;
            cur_c = c + cspan;
        }
        cells[k] = GridCell { column: c as u16, row: r as u16, column_span: cspan as u16, row_span: rspan as u16 };
    }
    cells
}

/// Grid tracks from `grid-template-columns` / `-rows` (`repeat()`, `minmax()`, `fr`,
/// `auto`, lengths); `avail` is the grid's content size for percentages and `auto-fill`.
/// The width a box's content can use: its own within its min and max, or, for a box that
/// fills a hugging parent (and is sized by its content first), the room it has.
fn content_width(w: &Side, ctx: &Ctx, margin: [Option<f64>; 4], inset: [f64; 4]) -> f64 {
    let mut outer = w.len;
    if w.mode == SizeMode::Fill && w.later {
        outer = outer.max(ctx.avail_w - margin[1].unwrap_or(0.0) - margin[3].unwrap_or(0.0));
    }
    if w.mode != SizeMode::Fixed {
        outer = w.max.map_or(outer, |m| outer.min(m));
        outer = w.min.map_or(outer, |m| outer.max(m));
    }
    (outer - inset[1] - inset[3]).max(0.0)
}

fn tracks(v: &str, avail: f64, gap: f64, u: Units, skipped: &mut BTreeMap<String, usize>) -> Vec<Track> {
    let v = v.trim();
    if v.is_empty() || v.eq_ignore_ascii_case("none") {
        return Vec::new();
    }
    if v.starts_with("subgrid") || v.starts_with("masonry") {
        count(skipped, "grid subgrid / masonry", 1);
        return Vec::new();
    }
    let mut out: Vec<Track> = Vec::new();
    let has_fr = v.contains("fr");
    let one = |t: &str| -> Option<Track> {
        let t = t.trim();
        let lower = t.to_ascii_lowercase();
        if let Some(f) = lower.strip_suffix("fr").and_then(|n| n.trim().parse::<f64>().ok()) {
            return Some(Track::Fr(f.clamp(0.001, rf_model::MAX_FR)));
        }
        if let Some(args) = css_in::func(t, "minmax") {
            let parts = css_in::split_top(args, ',');
            let hi = parts.get(1).copied().unwrap_or("auto");
            let hi_l = hi.trim().to_ascii_lowercase();
            if let Some(f) = hi_l.strip_suffix("fr").and_then(|n| n.trim().parse::<f64>().ok()) {
                return Some(Track::Fr(f.clamp(0.001, rf_model::MAX_FR)));
            }
            return match css_in::length(hi, u).and_then(|l| l.resolve(Some(avail))) {
                Some(px) => Some(Track::Fixed(clamp_len(px))),
                None => Some(if has_fr { Track::Hug } else { Track::Fr(1.0) }),
            };
        }
        if css_in::func(t, "fit-content").is_some() || matches!(lower.as_str(), "min-content" | "max-content") {
            return Some(Track::Hug);
        }
        if lower == "auto" {
            return Some(if has_fr { Track::Hug } else { Track::Fr(1.0) });
        }
        css_in::length(t, u).and_then(|l| l.resolve(Some(avail))).map(|px| Track::Fixed(clamp_len(px)))
    };
    for part in css_in::words(v) {
        if part.starts_with('[') {
            continue;
        }
        if let Some(args) = css_in::func(part, "repeat") {
            let parts = css_in::split_top(args, ',');
            let (Some(n), Some(list)) = (parts.first(), parts.get(1)) else { continue };
            let inner: Vec<Track> = css_in::words(list).into_iter().filter(|w| !w.starts_with('[')).filter_map(one).collect();
            if inner.is_empty() {
                continue;
            }
            let times = match n.trim().to_ascii_lowercase().as_str() {
                "auto-fill" | "auto-fit" => {
                    // As many as fit at their minimum size.
                    let min_of = |w: &str| -> f64 {
                        let lo = css_in::func(w, "minmax").map(|a| css_in::split_top(a, ',').first().copied().unwrap_or("0").to_string()).unwrap_or_else(|| w.to_string());
                        css_in::length(&lo, u).and_then(|l| l.resolve(Some(avail))).unwrap_or(0.0)
                    };
                    let unit: f64 = css_in::words(list).iter().map(|w| min_of(w)).sum::<f64>().max(1.0);
                    (((avail + gap) / (unit + gap * inner.len() as f64)).floor() as usize).max(1)
                }
                k => k.parse::<usize>().unwrap_or(1).max(1),
            };
            for _ in 0..times.min(usize::from(rf_model::MAX_GRID_TRACKS)) {
                out.extend(inner.iter().copied());
            }
        } else if let Some(t) = one(part) {
            out.push(t);
        }
        if out.len() >= usize::from(rf_model::MAX_GRID_TRACKS) {
            break;
        }
    }
    out.truncate(usize::from(rf_model::MAX_GRID_TRACKS));
    out
}

/// Rough widths of `tracks` in `avail` (for the widths their items can take).
fn track_estimates(tracks: &[Track], avail: f64, gap: f64) -> Vec<f64> {
    let n = tracks.len().max(1) as f64;
    let fixed: f64 = tracks.iter().map(|t| if let Track::Fixed(v) = t { *v } else { 0.0 }).sum();
    let fr: f64 = tracks.iter().map(|t| if let Track::Fr(f) = t { *f } else { 0.0 }).sum();
    let hugs = tracks.iter().filter(|t| matches!(t, Track::Hug)).count() as f64;
    let free = (avail - fixed - gap * (n - 1.0)).max(0.0);
    tracks
        .iter()
        .map(|t| match t {
            Track::Fixed(v) => *v,
            Track::Fr(f) if fr > 0.0 => free * f / fr * if hugs > 0.0 { 0.5 } else { 1.0 },
            _ => free / n,
        })
        .collect()
}

/// The size the SVG importer gives `text` (its `width` / `height`, else its `viewBox`).
fn svg_canvas(text: &str) -> Option<(f64, f64)> {
    let start = text.find("<svg").or_else(|| text.find("<SVG"))?;
    let end = start + text[start..].find('>')?;
    let tag = &text[start..end];
    let attr = |name: &str| -> Option<&str> {
        let mut at = 0;
        while let Some(k) = tag[at..].find(name) {
            let pos = at + k;
            let before = tag[..pos].chars().last();
            let rest = tag[pos + name.len()..].trim_start();
            if before.is_some_and(char::is_whitespace) && rest.starts_with('=') {
                let rest = rest[1..].trim_start();
                let q = rest.chars().next()?;
                if q == '"' || q == '\'' {
                    let inner = &rest[1..];
                    return inner.find(q).map(|e| &inner[..e]);
                }
            }
            at = pos + name.len();
        }
        None
    };
    let px = |v: Option<&str>| v.map(|s| s.trim().trim_end_matches("px")).and_then(|s| s.parse::<f64>().ok()).filter(|v| v.is_finite() && *v > 0.0);
    let vb: Option<(f64, f64)> = attr("viewBox").or_else(|| attr("viewbox")).and_then(|v| {
        let n: Vec<f64> = v.split(|c: char| c.is_whitespace() || c == ',').filter_map(|s| s.parse().ok()).collect();
        (n.len() == 4 && n[2] > 0.0 && n[3] > 0.0).then(|| (n[2], n[3]))
    });
    let (w, h) = (px(attr("width")), px(attr("height")));
    match (w, h, vb) {
        (Some(w), Some(h), _) => Some((w, h)),
        (Some(w), None, Some((vw, vh))) => Some((w, w * vh / vw)),
        (None, Some(h), Some((vw, vh))) => Some((h * vw / vh, h)),
        (None, None, Some(v)) => Some(v),
        (Some(w), None, None) => Some((w, w)),
        (None, Some(h), None) => Some((h, h)),
        (None, None, None) => None,
    }
}

/// `translate()` (px or % of the box) and `rotate()` of a `transform`: (dx, dy, degrees).
fn transform_of(v: &str, size: Size, u: Units) -> (f64, f64, f64) {
    let (mut dx, mut dy, mut rot) = (0.0, 0.0, 0.0);
    let len = |s: &str, reference: f64| css_in::length(s, u).map_or(0.0, |l| l.px + l.pct / 100.0 * reference);
    for f in css_in::words(v) {
        let name = f.split('(').next().unwrap_or("").to_ascii_lowercase();
        let Some(args) = css_in::func(f, &name) else { continue };
        let parts = css_in::split_top(args, ',');
        let parts: Vec<&str> = if parts.len() == 1 { css_in::words(args) } else { parts };
        match name.as_str() {
            "translate" | "translate3d" => {
                dx += parts.first().map_or(0.0, |p| len(p, size.width));
                dy += parts.get(1).map_or(0.0, |p| len(p, size.height));
            }
            "translatex" => dx += parts.first().map_or(0.0, |p| len(p, size.width)),
            "translatey" => dy += parts.first().map_or(0.0, |p| len(p, size.height)),
            "rotate" | "rotatez" => rot += parts.first().and_then(|p| css_in::angle(p)).unwrap_or(0.0),
            _ => {}
        }
    }
    (dx, dy, rot)
}

// ---- gradients ----

/// A CSS gradient as a paint for a `w` × `h` box.
fn gradient(v: &str, w: f64, h: f64, current: Color, u: Units, skipped: &mut BTreeMap<String, usize>) -> Option<Paint> {
    let (w, h) = (w.max(1e-3), h.max(1e-3));
    let lower = v.trim().to_ascii_lowercase();
    let repeating = lower.starts_with("repeating-");
    let name = lower.trim_start_matches("repeating-").split('(').next()?.to_string();
    let full = if repeating { format!("repeating-{name}") } else { name.clone() };
    let args = css_in::func(v, &full)?;
    if repeating {
        count(skipped, "repeating gradient (drawn once)", 1);
    }
    let parts = css_in::split_top(args, ',');
    let first_is_stop = |p: &str| css_in::words(p).iter().any(|w| css_in::color(w, current).is_some());
    match name.as_str() {
        "linear-gradient" => {
            let (deg, rest) = match parts.first() {
                Some(p) if !first_is_stop(p) => (linear_angle(p, w, h)?, &parts[1..]),
                _ => (180.0, &parts[..]),
            };
            let a = deg.to_radians();
            let dir = Vec2::new(a.sin(), -a.cos());
            let len = (w * a.sin()).abs() + (h * a.cos()).abs();
            let stops = stops(rest, len, current, u)?;
            let c = kurbo::Point::new(w / 2.0, h / 2.0);
            let (t0, t1) = (stops.first()?.0, stops.last()?.0);
            let span = if (t1 - t0).abs() < 1e-9 { 1.0 } else { t1 - t0 };
            let at = |t: f64| c + dir * (len * (t - 0.5));
            let (s, e) = (at(t0), at(t0 + span));
            let mut g = Gradient::new(PaintKind::Linear, norm_stops(&stops, t0, span));
            g.start = kurbo::Point::new(s.x / w, s.y / h);
            g.end = kurbo::Point::new(e.x / w, e.y / h);
            Some(Paint::LinearGradient(g))
        }
        "radial-gradient" => {
            let (spec, rest) = match parts.first() {
                Some(p) if !first_is_stop(p) => (*p, &parts[1..]),
                _ => ("", &parts[..]),
            };
            let (cx, cy, rx, ry) = radial_shape(spec, w, h, u);
            let stops = stops(rest, rx.max(1e-3), current, u)?;
            let mut g = Gradient::new(PaintKind::Radial, norm_stops(&stops, 0.0, 1.0));
            g.start = kurbo::Point::new(cx / w, cy / h);
            let r = (rx / w + ry / h) / 2.0;
            g.end = kurbo::Point::new(cx / w + r.max(1e-3), cy / h);
            Some(Paint::RadialGradient(g))
        }
        "conic-gradient" => {
            let (spec, rest) = match parts.first() {
                Some(p) if !first_is_stop(p) => (*p, &parts[1..]),
                _ => ("", &parts[..]),
            };
            let words = css_in::words(spec);
            let from = words.iter().position(|w| w.eq_ignore_ascii_case("from")).and_then(|k| words.get(k + 1)).and_then(|a| css_in::angle(a)).unwrap_or(0.0);
            let (cx, cy) = match words.iter().position(|w| w.eq_ignore_ascii_case("at")) {
                Some(k) => position(&words[k + 1..], w, h, u),
                None => (w / 2.0, h / 2.0),
            };
            let stops = stops(rest, 360.0, current, u)?;
            let a = from.to_radians();
            let d = Vec2::new(a.sin(), -a.cos()) * (w.min(h) / 2.0);
            let mut g = Gradient::new(PaintKind::Angular, norm_stops(&stops, 0.0, 1.0));
            g.start = kurbo::Point::new(cx / w, cy / h);
            g.end = kurbo::Point::new((cx + d.x) / w, (cy + d.y) / h);
            Some(Paint::AngularGradient(g))
        }
        _ => None,
    }
}

/// The angle of a linear gradient: `Ndeg` (or other units) or `to <side>`.
fn linear_angle(p: &str, w: f64, h: f64) -> Option<f64> {
    let p = p.trim().to_ascii_lowercase();
    if let Some(to) = p.strip_prefix("to ") {
        let words: Vec<&str> = to.split_whitespace().collect();
        let has = |k: &str| words.contains(&k);
        let x = if has("right") { 1.0 } else if has("left") { -1.0 } else { 0.0 };
        let y = if has("bottom") { 1.0 } else if has("top") { -1.0 } else { 0.0 };
        return Some(match (x == 0.0, y == 0.0) {
            (true, true) => 180.0,
            (false, true) => if x > 0.0 { 90.0 } else { 270.0 },
            (true, false) => if y > 0.0 { 180.0 } else { 0.0 },
            // Towards a corner: perpendicular to the diagonal through the other two.
            _ => (h * x).atan2(-w * y).to_degrees(),
        });
    }
    css_in::angle(&p)
}

/// Centre and radii (px) of a radial gradient from its `<shape> <size> at <position>`.
fn radial_shape(spec: &str, w: f64, h: f64, u: Units) -> (f64, f64, f64, f64) {
    let words = css_in::words(spec);
    let at = words.iter().position(|w| w.eq_ignore_ascii_case("at"));
    let (cx, cy) = match at {
        Some(k) => position(&words[k + 1..], w, h, u),
        None => (w / 2.0, h / 2.0),
    };
    let shape: Vec<&str> = words[..at.unwrap_or(words.len())].to_vec();
    let circle = shape.iter().any(|s| s.eq_ignore_ascii_case("circle"));
    let lens: Vec<f64> = shape.iter().filter_map(|s| css_in::length(s, u)).enumerate().map(|(k, l)| l.px + l.pct / 100.0 * if k == 0 { w } else { h }).collect();
    let (near_x, near_y) = (cx.min(w - cx).abs(), cy.min(h - cy).abs());
    let (far_x, far_y) = (cx.max(w - cx).abs(), cy.max(h - cy).abs());
    let key = shape.iter().map(|s| s.to_ascii_lowercase()).find(|s| s.contains("side") || s.contains("corner")).unwrap_or_else(|| "farthest-corner".into());
    let (rx, ry) = match (lens.as_slice(), key.as_str()) {
        ([r], _) => (*r, *r),
        ([a, b, ..], _) => (*a, *b),
        (_, "closest-side") if circle => (near_x.min(near_y), near_x.min(near_y)),
        (_, "closest-side") => (near_x, near_y),
        (_, "farthest-side") if circle => (far_x.max(far_y), far_x.max(far_y)),
        (_, "farthest-side") => (far_x, far_y),
        (_, "closest-corner") if circle => (near_x.hypot(near_y), near_x.hypot(near_y)),
        (_, "closest-corner") => (near_x * std::f64::consts::SQRT_2, near_y * std::f64::consts::SQRT_2),
        _ if circle => (far_x.hypot(far_y), far_x.hypot(far_y)),
        _ => (far_x * std::f64::consts::SQRT_2, far_y * std::f64::consts::SQRT_2),
    };
    (cx, cy, rx.max(1e-3), ry.max(1e-3))
}

/// A `<position>` (keywords, lengths, percentages) in a `w` × `h` box.
fn position(words: &[&str], w: f64, h: f64, u: Units) -> (f64, f64) {
    let kw = |s: &str| -> Option<(Option<f64>, Option<f64>)> {
        Some(match s.to_ascii_lowercase().as_str() {
            "left" => (Some(0.0), None),
            "right" => (Some(w), None),
            "top" => (None, Some(0.0)),
            "bottom" => (None, Some(h)),
            "center" => (None, None),
            _ => return None,
        })
    };
    let (mut x, mut y) = (None, None);
    let mut lens = Vec::new();
    for s in words {
        match kw(s) {
            Some((kx, ky)) => {
                x = x.or(kx);
                y = y.or(ky);
            }
            None => lens.push(*s),
        }
    }
    let len = |s: &str, r: f64| css_in::length(s, u).map(|l| l.px + l.pct / 100.0 * r);
    if let Some(v) = lens.first().and_then(|s| len(s, w)) {
        if x.is_none() {
            x = Some(v);
        } else if y.is_none() {
            y = Some(v);
        }
    }
    if let Some(v) = lens.get(1).and_then(|s| len(s, h)) {
        y = Some(v);
    }
    (x.unwrap_or(w / 2.0), y.unwrap_or(h / 2.0))
}

/// Colour stops (`color [pos [pos]]`) with positions as shares of `len` (px), missing ones
/// spread evenly, kept in order.
fn stops(parts: &[&str], len: f64, current: Color, u: Units) -> Option<Vec<(f64, Color)>> {
    let mut raw: Vec<(Option<f64>, Color)> = Vec::new();
    for p in parts {
        let words = css_in::words(p);
        let Some(c) = words.iter().find_map(|w| css_in::color(w, current)) else { continue };
        let pos: Vec<f64> = words
            .iter()
            .filter_map(|w| {
                if let Some(d) = css_in::angle(w).filter(|_| w.ends_with("deg") || w.ends_with("turn") || w.ends_with("rad") || w.ends_with("grad")) {
                    return Some(d / 360.0);
                }
                css_in::length(w, u).map(|l| l.pct / 100.0 + l.px / len.max(1e-9))
            })
            .collect();
        match pos.as_slice() {
            [] => raw.push((None, c)),
            [a] => raw.push((Some(*a), c)),
            [a, b, ..] => {
                raw.push((Some(*a), c));
                raw.push((Some(*b), c));
            }
        }
    }
    if raw.is_empty() {
        return None;
    }
    if raw.len() == 1 {
        raw.push(raw[0]);
    }
    let n = raw.len();
    if raw[0].0.is_none() {
        raw[0].0 = Some(0.0);
    }
    if raw[n - 1].0.is_none() {
        raw[n - 1].0 = Some(1.0);
    }
    // Missing positions between known ones, evenly.
    let mut k = 0;
    while k < n {
        if raw[k].0.is_none() {
            let start = k - 1;
            let mut end = k;
            while raw[end].0.is_none() {
                end += 1;
            }
            let (a, b) = (raw[start].0.unwrap_or(0.0), raw[end].0.unwrap_or(1.0));
            for (j, stop) in raw.iter_mut().enumerate().take(end).skip(k) {
                stop.0 = Some(a + (b - a) * (j - start) as f64 / (end - start) as f64);
            }
            k = end;
        }
        k += 1;
    }
    let mut out = Vec::with_capacity(n);
    let mut last = f64::NEG_INFINITY;
    for (p, c) in raw {
        let p = p.unwrap_or(0.0).max(last);
        last = p;
        out.push((p, c));
    }
    Some(out)
}

/// Stops with positions mapped from `t0 .. t0 + span` to 0..1 (clamped, at most 32).
fn norm_stops(stops: &[(f64, Color)], t0: f64, span: f64) -> Vec<GradientStop> {
    let mut out: Vec<GradientStop> = stops.iter().map(|(p, c)| GradientStop::new((((p - t0) / span).clamp(0.0, 1.0)) as f32, *c)).collect();
    if out.len() > rf_model::MAX_GRADIENT_STOPS {
        let step = out.len() as f64 / rf_model::MAX_GRADIENT_STOPS as f64;
        out = (0..rf_model::MAX_GRADIENT_STOPS).map(|k| out[((k as f64 * step) as usize).min(out.len() - 1)]).collect();
    }
    out
}
