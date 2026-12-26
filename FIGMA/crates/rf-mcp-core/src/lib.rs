//! Synchronous tool layer for editing an rf document from an MCP client: one [`Session`]
//! (editor + file path), one method per tool, typed parameters and results.
//!
//! Every input is untrusted: ids, colours, numbers, strings and paths are validated before
//! use. Every mutating tool runs as ONE labelled undo step and is rolled back completely if
//! any part fails or the result would not pass `rf-io` validation.
//!
//! Coordinates: world units (pixels at 100% zoom), origin at the canvas top-left, y grows
//! downward. `x, y, w, h` are a node's world-space bounding box.

mod commands;
mod components;
mod dispatch;
mod effects;
mod figma;
mod grids;
mod html;
mod inspect;
mod layout;
mod library;
mod pages;
mod paints;
mod present;
mod record;
mod prototype;
mod render;
mod repeat;
mod scripts;
mod reply;
mod shapes;
mod structure;
mod styles;
mod text_runs;
mod types;
mod variables;
mod view;

use std::path::{Path, PathBuf};

use kurbo::{Affine, Point, Rect, Size, Vec2};
use rf_editor::{Editor, Handle, ShapeKind};
use rf_model::{
    Color, Document, LineHeight, NewNode, Node, NodeId, NodeKind, NodeProps, Paint, StyleEdit, TextAlign, TextAutoResize,
    TextCase, TextProps, TextVerticalAlign, MAX_FAMILY_CHARS, MAX_FONT_SIZE, MAX_FONT_WEIGHT, MAX_LINE_HEIGHT_PERCENT,
    MAX_LINE_HEIGHT_PX, MAX_POINT_COUNT, MAX_SPACING, MAX_STAR_RATIO, MAX_TEXT_CHARS, MIN_FONT_SIZE, MIN_FONT_WEIGHT,
    MIN_POINT_COUNT, MIN_STAR_RATIO,
};
use rf_render::{fit_text_box, measure_text};
use rf_scene::{is_top_level_frame, world_bounds, world_transform};
use serde::Serialize;

pub use commands::{CommandRow, RunCommandOut, RunCommandParams};
pub use dispatch::{call_tool, instructions, is_read_only, list_tools, Content, Hints, Mode, ToolOutput, ToolSpec};
pub use render::{render_rgba, BackendChoice};
pub use repeat::{RepeatOverride, RepeatParams, Repeated, MAX_REPEAT};
pub use reply::ReplyMode;
pub use shapes::{BooleanOp, BooleanOut, BooleanParams};
pub use styles::{
    CreateStyleParams, DeleteStyleParams, ListStylesParams, SlotIo, StyleCreated, StyleDeleted, StyleKindIo, StyleOut, StyleRefsIn, StyleRefsOut, StyleUpdated,
    StylesOut, TextStyleIo, UpdateStyleParams,
};
pub use grids::{GridAlignIo, GridKindIo, LayoutGridIo};
pub use layout::{CellIo, CrossAlignIo, DirectionIo, ItemIo, LayoutIo, MainAlignIo, PaddingIo, SizingIo, TrackIo};
pub use inspect::{AnnotationIo, CodeOut, CssUnitIo, ColorFormatIo, DevLinkIo, ExportCodeParams, HandoffIn, HandoffOut, InspectOut, InspectParams, ReadyIo};
pub use figma::{FigmaImported, ImportFigmaParams};
pub use html::{HtmlImported, ImportHtmlParams};
pub use present::{InputAction, InputParams, PlayParams, PlayState, StateParams};
pub use library::{load_library, Loaded};
pub use scripts::{expand_calls, parse_script, ScriptCall, MAX_SCRIPT_CALLS};
pub use record::{record_gif, RecordOptions, RecordOut, RecordParams, Recording, RECORD_MAX_SIDE};
pub use prototype::{FlowOut, FlowsOut, OverflowIo, PresenterOut, ProtoIn, ProtoOut, ScrollIo};
pub use text_runs::TextRun;
pub use types::*;

/// Largest accepted coordinate magnitude.
pub const MAX_COORD: f64 = 1e7;
/// Largest accepted size.
pub const MAX_SIZE: f64 = 1e6;
pub const MAX_STROKE_WIDTH: f64 = 10_000.0;
pub const MAX_NAME_CHARS: usize = 200;
pub const MAX_LABEL_CHARS: usize = 100;
pub const MAX_IDS: usize = 50;
pub const MAX_SELECT_IDS: usize = 500;
pub const MAX_BATCH_OPS: usize = 200;
/// Creating or duplicating is refused beyond this many nodes.
pub const MAX_NODES: usize = 100_000;
pub const MAX_TREE_DEPTH: u32 = 6;
pub const MAX_TREE_LIMIT: u32 = 500;
const NEW_FONT_SIZE: f64 = 24.0;
const DUPLICATE_OFFSET: f64 = 10.0;
/// The editor's own duplicate offset.
const EDITOR_DUPLICATE_OFFSET: f64 = 10.0;

/// A failed tool call: what went wrong and how to fix the call.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct ToolError {
    pub message: String,
    pub hint: String,
}

impl ToolError {
    pub fn new(message: impl Into<String>, hint: impl Into<String>) -> Self {
        ToolError { message: message.into(), hint: hint.into() }
    }
}

impl std::fmt::Display for ToolError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{} (hint: {})", self.message, self.hint)
    }
}

impl std::error::Error for ToolError {}

pub type ToolResult<T> = Result<T, ToolError>;

fn err<T>(message: impl Into<String>, hint: impl Into<String>) -> ToolResult<T> {
    Err(ToolError::new(message, hint))
}

// ---- parsing and validation of untrusted input ----

pub fn format_id(id: NodeId) -> String {
    format!("{}:{}", id.session, id.seq)
}

/// Parses `"<session>:<seq>"` (two unsigned decimal integers, nothing else).
pub fn parse_id(s: &str) -> ToolResult<NodeId> {
    let bad = || {
        ToolError::new(
            format!("malformed id {:?}", truncate(s, 40)),
            "ids look like \"1:23\" (two numbers joined by a colon); call get_tree to list ids",
        )
    };
    let (a, b) = s.split_once(':').ok_or_else(bad)?;
    let num = |t: &str| {
        if t.is_empty() || t.len() > 10 || !t.bytes().all(|c| c.is_ascii_digit()) {
            return None;
        }
        t.parse::<u32>().ok()
    };
    match (num(a), num(b)) {
        (Some(session), Some(seq)) => Ok(NodeId { session, seq }),
        _ => Err(bad()),
    }
}

fn truncate(s: &str, n: usize) -> String {
    if s.chars().count() <= n {
        s.to_string()
    } else {
        format!("{}…", s.chars().take(n).collect::<String>())
    }
}

/// Strict `#RRGGBB` / `#RRGGBBAA` (hex digits, either case).
pub fn parse_color(s: &str) -> ToolResult<Color> {
    let hex = s.strip_prefix('#').filter(|h| (h.len() == 6 || h.len() == 8) && h.bytes().all(|c| c.is_ascii_hexdigit()));
    let Some(hex) = hex else {
        return err(
            format!("invalid colour {:?}", truncate(s, 20)),
            "use \"#RRGGBB\" or \"#RRGGBBAA\", e.g. \"#1E88E5\"; use null for none",
        );
    };
    let ch = |i: usize| f32::from(u8::from_str_radix(&hex[i..i + 2], 16).unwrap_or(0)) / 255.0;
    let a = if hex.len() == 8 { ch(6) } else { 1.0 };
    Ok(Color { r: ch(0), g: ch(2), b: ch(4), a })
}

pub fn format_color(c: Color) -> String {
    let b = |v: f32| (v.clamp(0.0, 1.0) * 255.0).round() as u8;
    if b(c.a) == 255 {
        format!("#{:02X}{:02X}{:02X}", b(c.r), b(c.g), b(c.b))
    } else {
        format!("#{:02X}{:02X}{:02X}{:02X}", b(c.r), b(c.g), b(c.b), b(c.a))
    }
}

fn check_range(name: &str, v: f64, lo: f64, hi: f64) -> ToolResult<f64> {
    if !v.is_finite() || v < lo || v > hi {
        return err(format!("{name} = {v} is out of range"), format!("{name} must be a finite number in {lo}..={hi}"));
    }
    Ok(v)
}

fn coord(name: &str, v: f64) -> ToolResult<f64> {
    check_range(name, v, -MAX_COORD, MAX_COORD)
}

fn size_value(name: &str, v: f64) -> ToolResult<f64> {
    check_range(name, v, 0.0, MAX_SIZE)
}

fn opt<T>(v: Option<f64>, f: impl FnOnce(f64) -> ToolResult<T>) -> ToolResult<Option<T>> {
    v.map(f).transpose()
}

fn check_name(name: &str) -> ToolResult<String> {
    let t = name.trim();
    if t.is_empty() || t.chars().count() > MAX_NAME_CHARS || t.chars().any(char::is_control) {
        return err(
            "invalid name",
            format!("names must be 1..={MAX_NAME_CHARS} characters with no control characters"),
        );
    }
    Ok(t.to_string())
}

fn check_count(what: &str, n: usize, max: usize) -> ToolResult<()> {
    if n == 0 || n > max {
        return err(format!("{what} has {n} entries"), format!("pass 1..={max} entries; split larger requests"));
    }
    Ok(())
}

fn align_to_model(a: Align) -> TextAlign {
    match a {
        Align::Left => TextAlign::Left,
        Align::Center => TextAlign::Center,
        Align::Right => TextAlign::Right,
        Align::Justify => TextAlign::Justify,
    }
}

fn align_from_model(a: TextAlign) -> Align {
    match a {
        TextAlign::Left => Align::Left,
        TextAlign::Center => Align::Center,
        TextAlign::Right => Align::Right,
        TextAlign::Justify => Align::Justify,
    }
}

/// "auto", "<n>%" or "<n>" / "<n>px", n above 0 and at most 1000.
fn parse_line_height(s: &str) -> ToolResult<LineHeight> {
    let t = s.trim().to_ascii_lowercase();
    if t == "auto" {
        return Ok(LineHeight::Auto);
    }
    let (num, percent) = match t.strip_suffix('%') {
        Some(n) => (n, true),
        None => (t.strip_suffix("px").unwrap_or(&t), false),
    };
    let lh = num.trim().parse::<f32>().ok().map(|v| if percent { LineHeight::Percent(v) } else { LineHeight::Px(v) });
    match lh.filter(|l| l.is_valid()) {
        Some(l) => Ok(l),
        None => err(
            format!("invalid text.line_height {:?}", truncate(s, 20)),
            format!("use \"auto\", a percent of the font size like \"120%\" (up to {MAX_LINE_HEIGHT_PERCENT}) or units like \"28\" (up to {MAX_LINE_HEIGHT_PX})"),
        ),
    }
}

fn format_line_height(l: LineHeight) -> String {
    match l {
        LineHeight::Auto => "auto".into(),
        LineHeight::Percent(v) => format!("{}%", round3(f64::from(v))),
        LineHeight::Px(v) => format!("{}px", round3(f64::from(v))),
    }
}

fn case_to_model(c: Case) -> TextCase {
    match c {
        Case::Original => TextCase::Original,
        Case::Upper => TextCase::Upper,
        Case::Lower => TextCase::Lower,
        Case::Title => TextCase::Title,
    }
}

fn case_from_model(c: TextCase) -> Case {
    match c {
        TextCase::Original => Case::Original,
        TextCase::Upper => Case::Upper,
        TextCase::Lower => Case::Lower,
        TextCase::Title => Case::Title,
    }
}

fn valign_to_model(v: VerticalAlign) -> TextVerticalAlign {
    match v {
        VerticalAlign::Top => TextVerticalAlign::Top,
        VerticalAlign::Middle => TextVerticalAlign::Middle,
        VerticalAlign::Bottom => TextVerticalAlign::Bottom,
    }
}

fn valign_from_model(v: TextVerticalAlign) -> VerticalAlign {
    match v {
        TextVerticalAlign::Top => VerticalAlign::Top,
        TextVerticalAlign::Middle => VerticalAlign::Middle,
        TextVerticalAlign::Bottom => VerticalAlign::Bottom,
    }
}

fn resize_to_model(r: AutoResize) -> TextAutoResize {
    match r {
        AutoResize::WidthAndHeight => TextAutoResize::WidthAndHeight,
        AutoResize::Height => TextAutoResize::Height,
        AutoResize::Fixed => TextAutoResize::Fixed,
    }
}

fn resize_from_model(r: TextAutoResize) -> AutoResize {
    match r {
        TextAutoResize::WidthAndHeight => AutoResize::WidthAndHeight,
        TextAutoResize::Height => AutoResize::Height,
        TextAutoResize::Fixed => AutoResize::Fixed,
    }
}

/// `base` with the given fields of `t` applied, validated.
fn merge_text(base: &TextProps, t: &TextIn) -> ToolResult<TextProps> {
    let mut p = base.clone();
    if let Some(c) = &t.content {
        if c.is_empty() || c.chars().count() > MAX_TEXT_CHARS {
            return err(
                "text.content must not be empty and at most 100000 characters",
                "to remove a text node use delete",
            );
        }
        p.set_content(c.clone());
    }
    // Character styles given for the text apply to all of it (`apply_style_to_all`).
    let mut all = Vec::new();
    if let Some(fs) = t.font_size {
        all.push(StyleEdit::FontSize(check_range("text.font_size", fs, MIN_FONT_SIZE, MAX_FONT_SIZE)?));
    }
    if let Some(f) = &t.family {
        if f.chars().count() > MAX_FAMILY_CHARS || f.chars().any(char::is_control) {
            return err("text.family is too long or has control characters", "at most 100 characters; \"\" = default family");
        }
        all.push(StyleEdit::Family(f.trim().to_string()));
    }
    if let Some(w) = t.weight {
        if !(MIN_FONT_WEIGHT..=MAX_FONT_WEIGHT).contains(&w) {
            return err(format!("text.weight = {w} is out of range"), "use 100..=900 (400 regular, 700 bold)");
        }
        all.push(StyleEdit::Weight(w));
    }
    if let Some(i) = t.italic {
        all.push(StyleEdit::Italic(i));
    }
    if let Some(a) = t.align {
        p.align = align_to_model(a);
    }
    if let Some(l) = &t.line_height {
        p.line_height = parse_line_height(l)?;
    }
    let spacing = f64::from(MAX_SPACING);
    if let Some(v) = t.letter_spacing {
        all.push(StyleEdit::LetterSpacing(check_range("text.letter_spacing", v, -spacing, spacing)? as f32));
    }
    if let Some(v) = t.paragraph_spacing {
        p.paragraph_spacing = check_range("text.paragraph_spacing", v, 0.0, spacing)? as f32;
    }
    if let Some(c) = t.case {
        p.case = case_to_model(c);
    }
    if let Some(u) = t.underline {
        all.push(StyleEdit::Underline(u));
    }
    if let Some(st) = t.strikethrough {
        all.push(StyleEdit::Strikethrough(st));
    }
    for edit in &all {
        p.apply_style_to_all(edit);
    }
    if let Some(runs) = &t.runs {
        p.runs = text_runs::to_model(&p, runs)?;
    }
    if let Some(v) = t.vertical_align {
        p.vertical_align = valign_to_model(v);
    }
    if let Some(r) = t.auto_resize {
        p.auto_resize = resize_to_model(r);
    }
    debug_assert!(p.is_valid());
    Ok(p)
}

/// `w` needs a wrapping or fixed box, `h` a fixed one.
fn check_text_box(mode: TextAutoResize, w: bool, h: bool) -> ToolResult<()> {
    if h && mode != TextAutoResize::Fixed {
        return err("h cannot be set for auto-height text", "text height follows its content; pass text.auto_resize \"fixed\" for a fixed box");
    }
    if w && mode == TextAutoResize::WidthAndHeight {
        return err("w cannot be set for auto-width text", "drop w, or pass text.auto_resize \"height\" (wrap at w) or \"fixed\"");
    }
    Ok(())
}

fn round3(v: f64) -> f64 {
    let r = (v * 1000.0).round() / 1000.0;
    if r == 0.0 { 0.0 } else { r }
}

fn to_bounds(r: Rect) -> Bounds {
    Bounds { x: round3(r.x0), y: round3(r.y0), w: round3(r.width()), h: round3(r.height()) }
}

pub fn kind_name(k: NodeKind) -> &'static str {
    match k {
        NodeKind::Frame => "frame",
        NodeKind::Image => "image",
        NodeKind::Text => "text",
        NodeKind::Group => "group",
        NodeKind::RoundedRectangle => "rect",
        NodeKind::Instance => "instance",
        NodeKind::Symbol => "symbol",
        NodeKind::Vector => "vector",
        NodeKind::Star => "star",
        NodeKind::Line => "line",
        NodeKind::Ellipse => "ellipse",
        NodeKind::RegularPolygon => "polygon",
        NodeKind::Page => "page",
        NodeKind::Section => "section",
    }
}

fn is_container(n: &Node, root: NodeId) -> bool {
    n.id == root || (n.parent.is_some() && matches!(n.kind, NodeKind::Frame | NodeKind::Group | NodeKind::Section))
}

fn to_json<T: Serialize>(v: &T) -> serde_json::Value {
    serde_json::to_value(v).unwrap_or(serde_json::Value::Null)
}

/// The tools a batch may run.
const BATCH_TOOLS: [&str; 7] = ["create", "update", "arrange", "delete", "duplicate", "repeat", "set_selection"];

// ---- context ----

/// What the program hosting the tools provides beyond the editor: rendering (the headless
/// server and the app may use different GPU backends) and, in the app, the user's view.
pub trait Host {
    /// Straight-alpha RGBA8 pixels of the world region `bounds` of `doc`'s page `page` at
    /// `scale`, reduced so neither side exceeds `max_side`; returns pixels, width, height and
    /// the scale used.
    fn render_rgba(&mut self, doc: &Document, page: NodeId, bounds: Rect, scale: f64, max_side: u32) -> ToolResult<(Vec<u8>, u32, u32, f64)> {
        render::render_rgba(doc, page, bounds, scale, max_side, rf_render::BackendChoice::Auto)
    }

    /// The canvas view, when there is one (the running app).
    fn view(&mut self) -> Option<ViewHost<'_>> {
        None
    }

    /// Where this owner keeps its prototype player between tool calls (`prototype_*`
    /// tools); `None`: playing is not available here.
    fn player(&mut self) -> Option<&mut Option<rf_proto::Player>> {
        None
    }
}

/// The app's canvas view, lent to the view tools.
pub struct ViewHost<'a> {
    /// screen = world * zoom + pan (logical pixels; pan includes the canvas offset).
    pub view: &'a mut rf_scene::Viewport,
    /// The canvas area in the same screen space.
    pub canvas: Rect,
    /// The app's "zoom to fit": a view showing `bounds` in `canvas`.
    pub fit: fn(Rect, Rect) -> Option<rf_scene::Viewport>,
}

/// Headless rendering with the automatic GPU backend; no view; one prototype player.
#[derive(Default)]
pub struct Headless {
    player: Option<rf_proto::Player>,
}

impl Host for Headless {
    fn player(&mut self) -> Option<&mut Option<rf_proto::Player>> {
        Some(&mut self.player)
    }
}

/// Everything one tool call works on, borrowed from its owner (a [`Session`] or the app).
pub struct Ctx<'a> {
    ed: &'a mut Editor,
    /// The document's file; `None` while untitled.
    path: Option<PathBuf>,
    /// Canonical folder of the document: the only place files may be read or written.
    dir: Option<PathBuf>,
    host: &'a mut dyn Host,
    /// Prepended to every undo label this context makes ("Assistant: ").
    prefix: String,
    /// The user is in the middle of a gesture: mutating tools are refused.
    user_busy: bool,
    /// A tool group (or batch) is open: nested tools join it.
    in_group: bool,
}

impl<'a> Ctx<'a> {
    /// `doc_path`: the document's file, if it has one (its folder must exist).
    pub fn new(ed: &'a mut Editor, doc_path: Option<&Path>, host: &'a mut dyn Host) -> Self {
        let dir = doc_path.and_then(|p| {
            let parent = p.parent().filter(|d| !d.as_os_str().is_empty()).unwrap_or(Path::new("."));
            std::fs::canonicalize(parent).ok()
        });
        let path = doc_path.map(Path::to_path_buf);
        if ed.expr_check().is_none() {
            ed.set_expr_check(prototype::expr_check());
        }
        Ctx { ed, path, dir, host, prefix: String::new(), user_busy: false, in_group: false }
    }

    /// Prefix for undo labels, e.g. "Assistant: ".
    pub fn with_label_prefix(mut self, prefix: &str) -> Self {
        self.prefix = prefix.to_string();
        self
    }

    /// Marks a user gesture (drag) in progress: mutating tools are refused.
    pub fn with_user_busy(mut self, busy: bool) -> Self {
        self.user_busy = busy;
        self
    }

    pub fn doc(&self) -> &Document {
        self.ed.doc()
    }

    pub fn is_dirty(&self) -> bool {
        self.ed.is_dirty()
    }

    /// The document's folder, or an error for an untitled document.
    fn dir(&self) -> ToolResult<PathBuf> {
        self.dir.clone().ok_or_else(untitled)
    }
}

fn untitled() -> ToolError {
    ToolError::new(
        "the document has not been saved yet, so it has no folder for files",
        "ask the user to save the document in rf first (File > Save); file paths are relative to its folder",
    )
}

/// One open document: the editor and its file (the headless server).
pub struct Session {
    ed: Editor,
    path: PathBuf,
    host: Headless,
}

/// A new document: one white 800×600 artboard (as the app's File > New).
pub fn new_document() -> Document {
    let mut doc = Document::new(1);
    let root = doc.first_page();
    let mut frame = NewNode::new(NodeKind::Frame, "Artboard", Size::new(800.0, 600.0));
    frame.fills = vec![Paint::Solid(Color { r: 1.0, g: 1.0, b: 1.0, a: 1.0 })];
    doc.insert(root, 0, frame).expect("the root exists and index 0 is in range");
    doc
}

impl Session {
    /// Opens `path`; when it does not exist and `create` is set, writes a new document there.
    pub fn open(path: &Path, create: bool) -> Result<Session, String> {
        let doc = if path.exists() {
            rf_io::load_document(path).map_err(|e| format!("could not open {}: {e}", path.display()))?
        } else if create {
            let doc = new_document();
            rf_io::save_document(&doc, path).map_err(|e| format!("could not create {}: {e}", path.display()))?;
            doc
        } else {
            return Err(format!("{} does not exist (pass --create to make a new document)", path.display()));
        };
        let path = std::fs::canonicalize(path).map_err(|e| format!("{}: {e}", path.display()))?;
        path.parent().ok_or("the document path has no folder")?;
        let mut ed = Editor::new(doc);
        ed.set_text_measure(std::sync::Arc::new(|p, wrap| measure_text(p, wrap.unwrap_or(f64::INFINITY))));
        Ok(Session { ed, path, host: Headless::default() })
    }

    /// The tool context for this document.
    pub fn ctx(&mut self) -> Ctx<'_> {
        Ctx::new(&mut self.ed, Some(&self.path), &mut self.host)
    }

    pub fn path(&self) -> &Path {
        &self.path
    }

    pub fn editor(&self) -> &Editor {
        &self.ed
    }

    pub fn doc(&self) -> &Document {
        self.ed.doc()
    }

    pub fn is_dirty(&self) -> bool {
        self.ed.is_dirty()
    }

    /// When there are unsaved changes, writes them to `<file>.unsaved` beside the document
    /// and returns that path.
    pub fn write_recovery(&self) -> Result<Option<PathBuf>, String> {
        if !self.is_dirty() {
            return Ok(None);
        }
        let mut name = self.path.file_name().unwrap_or_default().to_os_string();
        name.push(".unsaved");
        let p = self.path.with_file_name(name);
        rf_io::save_document(self.doc(), &p).map_err(|e| e.to_string())?;
        Ok(Some(p))
    }
}

/// The tools as `Session` methods (the headless server and tests call them directly).
macro_rules! session_tools {
    ($($name:ident($($arg:ident: $ty:ty),*) -> $out:ty;)*) => {
        impl Session {
            $(pub fn $name(&mut self $(, $arg: $ty)*) -> $out {
                self.ctx().$name($($arg),*)
            })*
        }
    };
}

session_tools! {
    doc_summary() -> DocSummary;
    get_tree(p: &GetTreeParams) -> ToolResult<TreePage>;
    get_nodes(p: &IdsParams) -> ToolResult<NodesOut>;
    get_selection() -> SelectionOut;
    set_selection(p: &SetSelectionParams) -> ToolResult<SelectionOut>;
    create(p: &CreateParams) -> ToolResult<Created>;
    update(p: &UpdateParams) -> ToolResult<Updated>;
    arrange(p: &ArrangeParams) -> ToolResult<Arranged>;
    delete(p: &IdsParams) -> ToolResult<Deleted>;
    duplicate(p: &DuplicateParams) -> ToolResult<Duplicated>;
    repeat(p: &RepeatParams) -> ToolResult<Repeated>;
    undo_redo(p: &UndoRedoParams) -> ToolResult<UndoRedoOut>;
    render(p: &RenderParams) -> ToolResult<Rendered>;
    save() -> ToolResult<Saved>;
    export_png(p: &ExportPngParams) -> ToolResult<Exported>;
    export(p: &ExportParams) -> ToolResult<Exported>;
    import_svg(p: &ImportSvgParams) -> ToolResult<SvgImported>;
    batch(p: &BatchParams) -> ToolResult<BatchOut>;
}

/// What `import_svg` reads: SVG and `rf_io::FOREIGN_EXTENSIONS`.
const IMPORT_EXTENSIONS: [&str; rf_io::FOREIGN_EXTENSIONS.len() + 1] = {
    let mut all = ["svg"; rf_io::FOREIGN_EXTENSIONS.len() + 1];
    let mut i = 0;
    while i < rf_io::FOREIGN_EXTENSIONS.len() {
        all[i + 1] = rf_io::FOREIGN_EXTENSIONS[i];
        i += 1;
    }
    all
};

impl Ctx<'_> {
    // ---- helpers ----

    /// An existing node (the root is allowed only when `allow_root`).
    fn node(&self, s: &str, allow_root: bool) -> ToolResult<NodeId> {
        let id = parse_id(s)?;
        if self.doc().get(id).is_none() {
            return err(format!("unknown id {s:?}"), "call get_tree to list ids");
        }
        if !allow_root && rf_scene::is_page_or_root(self.doc(), id) {
            return err("the root node cannot be changed", "target a node inside the document; get_tree lists them");
        }
        Ok(id)
    }

    fn container(&self, s: &str) -> ToolResult<NodeId> {
        let id = self.node(s, true)?;
        let n = self.doc().get(id).expect("checked");
        if !is_container(n, self.ed.current_page()) {
            return err(
                format!("{s} is a {}, not a frame or group", kind_name(n.kind)),
                "parent must be a frame, a group or the root (doc_summary gives root_id)",
            );
        }
        Ok(id)
    }

    fn unlocked(&self, id: NodeId) -> ToolResult<()> {
        if self.doc().get(id).is_some_and(|n| n.locked) {
            let s = format_id(id);
            return err(format!("node {s} is locked"), format!("unlock it first: update {{\"id\":\"{s}\",\"locked\":false}}"));
        }
        Ok(())
    }

    fn bounds_of(&self, id: NodeId) -> Bounds {
        world_bounds(self.doc(), id).map_or(Bounds { x: 0.0, y: 0.0, w: 0.0, h: 0.0 }, to_bounds)
    }

    fn room_for(&self, extra: usize) -> ToolResult<()> {
        if self.doc().len() + extra > MAX_NODES {
            return err(format!("the document would exceed {MAX_NODES} nodes"), "delete nodes first");
        }
        Ok(())
    }

    fn check_valid(&self) -> ToolResult<()> {
        rf_io::document_to_string(self.doc())
            .map(|_| ())
            .map_err(|e| ToolError::new(format!("the edit would make the document invalid: {e}"), "change the values and retry"))
    }

    /// An edit the editor refused (a structure change inside an instance, a component that
    /// would contain itself) as an error.
    fn refused(&mut self) -> ToolResult<()> {
        match self.ed.take_refusal() {
            Some(why) => err(why, "edit the main component or detach the instance; get_nodes shows `component`"),
            None => Ok(()),
        }
    }

    /// Runs `f` as one labelled undo step; any error (or an invalid result) rolls it back.
    /// Inside an open group (a batch) it simply joins that group.
    fn edit<T>(&mut self, label: &str, f: impl FnOnce(&mut Self) -> ToolResult<T>) -> ToolResult<T> {
        if self.in_group {
            return f(self);
        }
        if self.user_busy || self.ed.is_dragging() {
            return err("the user is dragging on the canvas right now", "wait a moment and retry the call");
        }
        let label = format!("{}{label}", self.prefix);
        if !self.ed.begin_group(&label) {
            return err("the editor is busy", "retry the call");
        }
        self.in_group = true;
        let r = f(self).and_then(|v| self.refused().map(|()| v)).and_then(|v| self.check_valid().map(|()| v));
        self.in_group = false;
        match r {
            Ok(v) => {
                self.ed.end_group();
                Ok(v)
            }
            Err(e) => {
                self.ed.cancel_group();
                Err(e)
            }
        }
    }

    fn select(&mut self, ids: &[NodeId]) {
        self.ed.select_ids(ids, false);
    }

    // ---- read tools ----

    pub fn doc_summary(&self) -> DocSummary {
        let doc = self.doc();
        let artboards = doc
            .children(self.ed.current_page())
            .iter()
            .filter(|id| is_top_level_frame(doc, **id))
            .filter_map(|id| {
                let n = doc.get(*id)?;
                let b = self.bounds_of(*id);
                Some(Artboard { id: format_id(*id), name: n.name.clone(), x: b.x, y: b.y, w: b.w, h: b.h })
            })
            .collect();
        DocSummary {
            file: self.path.as_deref().and_then(Path::file_name).map_or_else(|| "Untitled".into(), |n| n.to_string_lossy().into_owned()),
            dirty: self.is_dirty(),
            root_id: format_id(self.ed.current_page()),
            artboards,
            node_count: doc.len().saturating_sub(1 + doc.pages().len()),
            selection_count: self.ed.selection().len(),
            can_undo: self.ed.can_undo(),
            can_redo: self.ed.can_redo(),
            undo_label: self.ed.can_undo().then(|| self.ed.undo_label().unwrap_or("edit").to_string()),
            redo_label: self.ed.can_redo().then(|| self.ed.redo_label().unwrap_or("edit").to_string()),
        }
    }

    pub fn get_tree(&self, p: &GetTreeParams) -> ToolResult<TreePage> {
        let doc = self.doc();
        let root = match &p.root {
            Some(s) => self.node(s, true)?,
            None => self.ed.current_page(),
        };
        let depth = p.depth.unwrap_or(2);
        if !(1..=MAX_TREE_DEPTH).contains(&depth) {
            return err(format!("depth = {depth} is out of range"), "use depth 1..=6; pass root to list deeper subtrees");
        }
        let limit = p.limit.unwrap_or(100);
        if !(1..=MAX_TREE_LIMIT).contains(&limit) {
            return err(format!("limit = {limit} is out of range"), "use limit 1..=500");
        }
        // Depth-first, back to front: the order a layers list shows reversed.
        let mut all = Vec::new();
        let mut stack: Vec<(NodeId, u32)> = doc.children(root).iter().rev().map(|c| (*c, 1)).collect();
        while let Some((id, d)) = stack.pop() {
            let Some(n) = doc.get(id) else { continue };
            all.push((id, d));
            if d < depth {
                stack.extend(n.children.iter().rev().map(|c| (*c, d + 1)));
            }
        }
        let start = match &p.cursor {
            None => 0,
            Some(c) => match c.parse::<usize>() {
                Ok(v) if v <= all.len() && c.bytes().all(|b| b.is_ascii_digit()) => v,
                _ => return err(format!("invalid cursor {:?}", truncate(c, 20)), "pass next_cursor from the previous get_tree page unchanged"),
            },
        };
        let end = (start + limit as usize).min(all.len());
        let rows = all[start..end]
            .iter()
            .filter_map(|(id, d)| {
                let n = doc.get(*id)?;
                let b = self.bounds_of(*id);
                Some(TreeRow {
                    id: format_id(*id),
                    kind: kind_name(n.kind).into(),
                    name: n.name.clone(),
                    parent: n.parent.map(format_id).unwrap_or_default(),
                    depth: *d,
                    x: b.x,
                    y: b.y,
                    w: b.w,
                    h: b.h,
                    visible: n.visible,
                    locked: n.locked,
                    child_count: n.children.len(),
                })
            })
            .collect();
        Ok(TreePage { rows, total: all.len(), next_cursor: (end < all.len()).then(|| end.to_string()) })
    }

    fn node_info(&self, id: NodeId) -> Option<NodeInfo> {
        let doc = self.doc();
        let n = doc.get(id)?;
        let b = self.bounds_of(id);
        let world = world_transform(doc, id).unwrap_or(Affine::IDENTITY);
        let c = world.as_coeffs();
        let text = match &n.props {
            NodeProps::Text(t) => Some(TextOut {
                content: t.content.clone(),
                font_size: t.font_size,
                family: t.family.clone(),
                weight: t.weight,
                italic: t.italic,
                align: align_from_model(t.align),
                line_height: format_line_height(t.line_height),
                letter_spacing: round3(f64::from(t.letter_spacing)),
                paragraph_spacing: round3(f64::from(t.paragraph_spacing)),
                case: case_from_model(t.case),
                underline: t.underline,
                strikethrough: t.strikethrough,
                vertical_align: valign_from_model(t.vertical_align),
                auto_resize: resize_from_model(t.auto_resize),
                runs: text_runs::from_model(t),
            }),
            _ => None,
        };
        let line = matches!(n.props, NodeProps::Line).then(|| {
            let (a, e) = (world * Point::ORIGIN, world * Point::new(n.size.width, 0.0));
            [round3(a.x), round3(a.y), round3(e.x), round3(e.y)]
        });
        Some(NodeInfo {
            id: format_id(id),
            kind: kind_name(n.kind).into(),
            name: n.name.clone(),
            parent: n.parent.map(format_id),
            children: n.children.iter().map(|c| format_id(*c)).collect(),
            x: b.x,
            y: b.y,
            w: b.w,
            h: b.h,
            local_w: round3(n.size.width),
            local_h: round3(n.size.height),
            rotation: round3(c[1].atan2(c[0]).to_degrees()),
            fills: n.fills.iter().map(|p| paints::paint_out_in(self.doc(), p)).collect(),
            strokes: n.strokes.iter().map(paints::stroke_out).collect(),
            opacity: round3(f64::from(n.opacity)),
            blend_mode: paints::blend_from_model(n.blend_mode),
            corner_radius: structure::corner_radii(n).map(|r| r.map(round3)),
            clips_content: (n.kind == NodeKind::Frame).then_some(n.clips_content),
            mask: n.is_mask,
            constraints: (n.parent.is_some() && n.kind != NodeKind::Page).then(|| structure::constraints_out(n.constraints)),
            effects: effects::effects_out(&n.effects),
            styles: styles::refs_out(&n.style_refs),
            layout_grids: grids::grids_out(&n.layout_grids),
            sides: match n.props {
                NodeProps::RegularPolygon { sides } => Some(sides),
                _ => None,
            },
            points: match n.props {
                NodeProps::Star { points, .. } => Some(points),
                _ => None,
            },
            inner_ratio: match n.props {
                NodeProps::Star { inner_ratio, .. } => Some(round3(inner_ratio)),
                _ => None,
            },
            arc: shapes::arc_out(&n.props),
            text,
            line,
            visible: n.visible,
            locked: n.locked,
            component: components::component_out(doc, n),
            bound_to: components::bound_out(n),
            overrides: components::overrides_out(n),
            layout: n.layout.as_ref().map(layout::layout_out),
            item: layout::item_out(&*self.ed, id),
            handoff: inspect::handoff_out(doc, n),
            prototype: prototype::proto_out(doc, n),
        })
    }

    pub fn get_nodes(&self, p: &IdsParams) -> ToolResult<NodesOut> {
        check_count("ids", p.ids.len(), MAX_IDS)?;
        let mut nodes = Vec::new();
        for s in &p.ids {
            let id = self.node(s, true)?;
            nodes.extend(self.node_info(id));
        }
        Ok(NodesOut { nodes })
    }

    pub fn get_selection(&self) -> SelectionOut {
        SelectionOut {
            ids: self.ed.selection().iter().map(|i| format_id(*i)).collect(),
            bounds: self.ed.selection_bounds().map(to_bounds),
        }
    }

    pub fn set_selection(&mut self, p: &SetSelectionParams) -> ToolResult<SelectionOut> {
        if p.ids.len() > MAX_SELECT_IDS {
            return err(format!("ids has {} entries", p.ids.len()), format!("select at most {MAX_SELECT_IDS} nodes"));
        }
        let ids = p.ids.iter().map(|s| self.node(s, false)).collect::<ToolResult<Vec<_>>>()?;
        let mut sel = if p.additive.unwrap_or(false) { self.ed.selection().to_vec() } else { Vec::new() };
        for id in ids {
            if !sel.contains(&id) {
                sel.push(id);
            }
        }
        self.select(&sel);
        Ok(self.get_selection())
    }

    // ---- edit tools ----

    pub fn create(&mut self, p: &CreateParams) -> ToolResult<Created> {
        self.room_for(1)?;
        let parent = p.parent.as_deref().map(|s| self.container(s)).transpose()?;
        let name = p.name.as_deref().map(check_name).transpose()?;
        let fill = self.fills_with_images(&p.fill, &p.fills)?;
        let stroke = paints::strokes_param(&p.stroke, &p.strokes)?;
        let opacity = paints::opacity_param(p.opacity)?;
        let blend = p.blend_mode.map(paints::blend_to_model);
        let radius = opt(p.corner_radius, |v| size_value("corner_radius", v))?;
        let effects = effects::effects_param(&p.effects)?;
        let grids = grids::grids_param(&p.layout_grids)?;
        layout::check(p.layout.as_ref(), p.item.as_ref())?;
        let kind = p.kind;
        let is_line = kind == CreateKind::Line;
        let box_fields = [("x", p.x), ("y", p.y), ("w", p.w), ("h", p.h)];
        let line_fields = [("x1", p.x1), ("y1", p.y1), ("x2", p.x2), ("y2", p.y2)];
        let (wrong, other) = if is_line { (&box_fields, "x1, y1, x2, y2") } else { (&line_fields, "x, y, w, h") };
        if let Some((f, _)) = wrong.iter().find(|(_, v)| v.is_some()) {
            return err(format!("{f} does not apply to kind {kind:?}"), format!("give {other}"));
        }
        if radius.is_some() && !matches!(kind, CreateKind::Rect | CreateKind::Frame) {
            return err("corner_radius applies to rect and frame only", "remove corner_radius");
        }
        if p.clips_content.is_some() && kind != CreateKind::Frame {
            return err("clips_content applies to frame only", "remove clips_content");
        }
        if grids.is_some() && kind != CreateKind::Frame {
            return err("layout_grids applies to frame only", "remove layout_grids");
        }
        if kind == CreateKind::Section && p.parent.is_some() {
            return err("a section sits on the page, not in a parent", "remove parent; frames and layers can be created inside the section afterwards");
        }
        if p.sides.is_some() && kind != CreateKind::Polygon {
            return err("sides applies to polygon only", "remove sides (stars take points)");
        }
        if (p.points.is_some() || p.inner_ratio.is_some()) && kind != CreateKind::Star {
            return err("points and inner_ratio apply to star only", "remove them (polygons take sides)");
        }
        let count = |name: &str, v: Option<u32>| match v {
            Some(n) if !(MIN_POINT_COUNT..=MAX_POINT_COUNT).contains(&n) => {
                err(format!("{name} = {n} is out of range"), format!("{name} must be in {MIN_POINT_COUNT}..={MAX_POINT_COUNT}"))
            }
            _ => Ok(v),
        };
        let point_count = count("sides", p.sides)?.or(count("points", p.points)?);
        let inner_ratio = opt(p.inner_ratio, |v| check_range("inner_ratio", v, MIN_STAR_RATIO, MAX_STAR_RATIO))?;
        if p.arc.is_some() && kind != CreateKind::Ellipse {
            return err("arc applies to ellipse only", "remove arc");
        }
        let arc = shapes::arc_param(p.arc.as_ref())?;
        if p.text.is_some() != (kind == CreateKind::Text) {
            return err("text is required for kind text and only allowed there", "pass text: {\"content\": \"...\"} with kind text");
        }
        let need = |name: &str, v: Option<f64>| v.ok_or_else(|| ToolError::new(format!("{name} is required for {kind:?}"), format!("give {other}")));
        let label = format!("Create {kind:?}").to_lowercase();
        self.edit(&label, |s| {
            let id = match kind {
                CreateKind::Rect | CreateKind::Ellipse | CreateKind::Polygon | CreateKind::Star | CreateKind::Frame | CreateKind::Section => {
                    let x = coord("x", need("x", p.x)?)?;
                    let y = coord("y", need("y", p.y)?)?;
                    let w = size_value("w", need("w", p.w)?)?;
                    let h = size_value("h", need("h", p.h)?)?;
                    if w < 1.0 || h < 1.0 {
                        return err("w and h must be at least 1", "use a size of 1 or more");
                    }
                    let r = Rect::new(x, y, x + w, y + h);
                    match kind {
                        CreateKind::Frame => s.ed.add_frame(r),
                        CreateKind::Section => s.ed.add_section(r),
                        CreateKind::Rect => s.ed.add_shape(ShapeKind::Rectangle, r),
                        CreateKind::Ellipse => s.ed.add_shape(ShapeKind::Ellipse, r),
                        CreateKind::Polygon => s.ed.add_shape(ShapeKind::Polygon, r),
                        _ => s.ed.add_shape(ShapeKind::Star, r),
                    }
                }
                CreateKind::Line => {
                    let a = Point::new(coord("x1", need("x1", p.x1)?)?, coord("y1", need("y1", p.y1)?)?);
                    let b = Point::new(coord("x2", need("x2", p.x2)?)?, coord("y2", need("y2", p.y2)?)?);
                    if (b - a).hypot() < 1.0 {
                        return err("the line is shorter than 1 unit", "move the end points apart");
                    }
                    s.ed.add_line(a, b)
                }
                CreateKind::Text => {
                    let x = coord("x", need("x", p.x)?)?;
                    let y = coord("y", need("y", p.y)?)?;
                    let t = p.text.as_ref().expect("checked above");
                    if t.content.is_none() {
                        return err("text.content is required", "pass text: {\"content\": \"Hello\"}");
                    }
                    let mut props = merge_text(&TextProps::new("", NEW_FONT_SIZE), t)?;
                    if t.auto_resize.is_none() && p.w.is_some() {
                        props.auto_resize = TextAutoResize::Height;
                    }
                    let w = opt(p.w, |w| check_range("w", w, 1.0, MAX_SIZE))?;
                    let h = opt(p.h, |h| check_range("h", h, 1.0, MAX_SIZE))?;
                    check_text_box(props.auto_resize, w.is_some(), h.is_some())?;
                    let natural = measure_text(&props, w.unwrap_or(f64::INFINITY));
                    let size = match props.auto_resize {
                        TextAutoResize::Fixed => Size::new(w.unwrap_or(natural.width), h.unwrap_or(natural.height)),
                        _ => natural,
                    };
                    s.ed.add_text(Point::new(x, y), props, size)
                }
            };
            let id = id.ok_or_else(|| ToolError::new("the editor refused to create the node", "check the geometry values"))?;
            if let Some(parent) = parent {
                let cur = s.doc().get(id).and_then(|n| n.parent);
                if cur != Some(parent) {
                    let index = s.doc().children(parent).len();
                    if !s.ed.move_node(id, parent, index) {
                        return err("could not place the node in that parent", "pick a frame or group with a normal (invertible) transform");
                    }
                }
            }
            s.select(&[id]);
            if let Some(n) = name {
                s.ed.rename(id, n);
            }
            if let Some(f) = fill {
                s.ed.set_fills(f);
            }
            if let Some(st) = stroke {
                s.ed.set_strokes(st);
            }
            if let Some(o) = opacity {
                s.ed.set_opacity(o);
            }
            if let Some(b) = blend {
                s.ed.set_blend_mode(b);
            }
            if let Some(r) = radius {
                s.ed.set_corner_radius(r);
            }
            if let Some(c) = p.clips_content {
                s.ed.set_clips_content(id, c);
            }
            if let Some(c) = p.constraints {
                s.ed.set_constraints(id, structure::merge(rf_model::Constraints::default(), c));
            }
            if let Some(e) = effects.clone() {
                s.ed.set_effects(e);
            }
            if let Some(g) = grids.clone() {
                s.ed.set_layout_grids(id, g);
            }
            if let Some(c) = point_count {
                s.ed.set_point_count(c);
            }
            if let Some(r) = inner_ratio {
                s.ed.set_star_ratio(r);
            }
            if let Some((start, sweep, ratio)) = arc {
                s.ed.set_ellipse_arc(start, sweep, ratio);
            }
            layout::apply(s.ed, id, p.layout.as_ref().map(Some), p.item.as_ref())?;
            let n = s.doc().get(id).expect("just created");
            Ok(Created {
                id: format_id(id),
                name: n.name.clone(),
                parent: n.parent.map(format_id).unwrap_or_default(),
                bounds: s.bounds_of(id),
            })
        })
    }

    pub fn update(&mut self, p: &UpdateParams) -> ToolResult<Updated> {
        let id = self.node(&p.id, false)?;
        let x = opt(p.x, |v| coord("x", v))?;
        let y = opt(p.y, |v| coord("y", v))?;
        let w = opt(p.w, |v| size_value("w", v))?;
        let h = opt(p.h, |v| size_value("h", v))?;
        let rotation = opt(p.rotation, |v| check_range("rotation", v, -3600.0, 3600.0))?;
        let radius = opt(p.corner_radius, |v| size_value("corner_radius", v))?;
        let fill = self.fills_with_images(&p.fill, &p.fills)?;
        let stroke = paints::strokes_param(&p.stroke, &p.strokes)?;
        let opacity = paints::opacity_param(p.opacity)?;
        let blend = p.blend_mode.map(paints::blend_to_model);
        let effects = effects::effects_param(&p.effects)?;
        let grids = grids::grids_param(&p.layout_grids)?;
        layout::check(p.layout.as_ref().and_then(Option::as_ref), p.item.as_ref())?;
        let name = p.name.as_deref().map(check_name).transpose()?;
        if let Some(st) = &p.style {
            let has_fills = p.fill.is_some() || p.fills.is_some();
            let has_strokes = p.stroke.is_some() || p.strokes.is_some();
            self.check_style_conflicts(st, has_fills, has_strokes, p.effects.is_some(), p.layout_grids.is_some(), p.text.as_ref())?;
        }
        let node = self.doc().get(id).expect("checked").clone();
        let text = match (&p.text, &node.props) {
            (Some(t), NodeProps::Text(old)) => Some(merge_text(old, t)?),
            (Some(_), _) => return err(format!("{} is a {}, not text", p.id, kind_name(node.kind)), "remove the text field"),
            (None, _) => None,
        };
        if radius.is_some() && !structure::has_corners(&node) {
            return err(format!("corner_radius applies to rect and frame only; {} is a {}", p.id, kind_name(node.kind)), "remove corner_radius");
        }
        if p.clips_content.is_some() && node.kind != NodeKind::Frame {
            return err(format!("clips_content applies to frame only; {} is a {}", p.id, kind_name(node.kind)), "remove clips_content");
        }
        if grids.is_some() && node.kind != NodeKind::Frame {
            return err(format!("layout_grids applies to frame only; {} is a {}", p.id, kind_name(node.kind)), "remove layout_grids");
        }
        let arc = shapes::arc_param(p.arc.as_ref())?;
        if arc.is_some() && rf_model::ellipse_arc(&node.props).is_none() {
            return err(format!("arc applies to ellipse only; {} is a {}", p.id, kind_name(node.kind)), "remove arc");
        }
        // The text's mode after this call: as asked, else `w` makes an auto-width box wrap.
        let text_mode = match &node.props {
            NodeProps::Text(old) => Some(text.as_ref().map_or(old.auto_resize, |t| t.auto_resize)),
            _ => None,
        };
        let asked = p.text.as_ref().is_some_and(|t| t.auto_resize.is_some());
        let text_mode = text_mode.map(|m| if w.is_some() && !asked && m == TextAutoResize::WidthAndHeight { TextAutoResize::Height } else { m });
        if let Some(m) = text_mode {
            check_text_box(m, w.is_some(), h.is_some())?;
        }
        if p.mask == Some(true) {
            self.ed.can_be_mask(id).or_else(shapes::shape_err)?;
        }
        let geometry_or_paint = [x, y, w, h, rotation, radius].iter().any(Option::is_some)
            || arc.is_some()
            || p.clips_content.is_some()
            || p.mask.is_some()
            || p.constraints.is_some()
            || effects.is_some()
            || grids.is_some()
            || fill.is_some()
            || stroke.is_some()
            || opacity.is_some()
            || blend.is_some()
            || p.style.is_some()
            || p.layout.is_some()
            || p.item.is_some()
            || text.is_some();
        if !geometry_or_paint && name.is_none() && p.visible.is_none() && p.locked.is_none() && p.handoff.is_none() && p.prototype.is_none() {
            return err(
                "nothing to update",
                "pass at least one of x, y, w, h, rotation, corner_radius, arc, clips_content, mask, constraints, effects, layout_grids, fill(s), stroke(s), opacity, blend_mode, name, visible, locked, text, style, layout, item, handoff, prototype",
            );
        }
        if node.locked && p.locked != Some(false) && geometry_or_paint {
            self.unlocked(id)?;
        }
        let selection = self.ed.selection().to_vec();
        let label = format!("Update {}", truncate(&node.name, 40));
        let r = self.edit(&label, |s| {
            let mut notes = Vec::new();
            if p.locked == Some(false) {
                s.ed.set_locked(id, false);
            }
            if let Some(st) = &p.style {
                s.apply_style_refs(id, st)?;
            }
            s.select(&[id]);
            if let Some(r) = rotation {
                s.ed.set_rotation(r);
            }
            let old_text = match &node.props {
                NodeProps::Text(t) => Some(t.clone()),
                _ => None,
            };
            let new_text = text.clone().or_else(|| old_text.clone().filter(|_| w.is_some() || h.is_some()));
            if let (Some(mut t), Some(mode)) = (new_text, text_mode) {
                t.auto_resize = mode;
                let cur = s.doc().get(id).expect("exists").size;
                let want = Size::new(w.map_or(cur.width, |w| w.max(1.0)), h.map_or(cur.height, |h| h.max(1.0)));
                let size = fit_text_box(&t, want);
                s.ed.set_text(id, t, size);
            } else if w.is_some() || h.is_some() {
                let b = world_bounds(s.doc(), id).unwrap_or_default();
                let d = Vec2::new(w.map_or(0.0, |w| w - b.width()), h.map_or(0.0, |h| h - b.height()));
                if !negligible(d) {
                    s.ed.begin_resize(Handle::BottomRight);
                    s.ed.update_drag(d);
                    s.ed.end_drag();
                }
                let nb = world_bounds(s.doc(), id).unwrap_or_default();
                let off = |want: Option<f64>, got: f64| want.is_some_and(|v| (v - got).abs() > 0.01);
                if off(w, nb.width()) || off(h, nb.height()) {
                    notes.push(format!(
                        "size became {}×{} (sizes are at least 1 and a straight line has no thickness)",
                        round3(nb.width()),
                        round3(nb.height())
                    ));
                }
            }
            if x.is_some() || y.is_some() {
                let b = world_bounds(s.doc(), id).unwrap_or_default();
                let d = Vec2::new(x.map_or(0.0, |x| x - b.x0), y.map_or(0.0, |y| y - b.y0));
                if !negligible(d) {
                    s.ed.nudge(d);
                }
            }
            if let Some(r) = radius {
                s.ed.set_corner_radius(r);
                if let Some(NodeProps::RoundedRect { radii }) = s.doc().get(id).map(|n| &n.props) {
                    if (radii[0] - r).abs() > 1e-9 {
                        notes.push(format!("corner_radius clamped to {} (half the shorter side)", round3(radii[0])));
                    }
                }
            }
            if let Some((start, sweep, ratio)) = arc {
                s.ed.set_ellipse_arc(start, sweep, ratio);
            }
            if let Some(c) = p.clips_content {
                s.ed.set_clips_content(id, c);
            }
            if let Some(m) = p.mask {
                s.ed.set_mask(&[id], m).or_else(shapes::shape_err)?;
            }
            if let Some(c) = p.constraints {
                s.ed.set_constraints(id, structure::merge(node.constraints, c));
            }
            if let Some(e) = effects.clone() {
                s.ed.set_effects(e);
            }
            if let Some(g) = grids.clone() {
                s.ed.set_layout_grids(id, g);
            }
            if let Some(f) = fill.clone() {
                s.ed.set_fills(f);
            }
            if let Some(st) = stroke.clone() {
                s.ed.set_strokes(st);
            }
            if let Some(o) = opacity {
                s.ed.set_opacity(o);
            }
            if let Some(b) = blend {
                s.ed.set_blend_mode(b);
            }
            if let Some(n) = name.clone() {
                s.ed.rename(id, n);
            }
            layout::apply(s.ed, id, p.layout.as_ref().map(Option::as_ref), p.item.as_ref())?;
            if let Some(h) = &p.handoff {
                inspect::apply_handoff(s.ed, id, h)?;
            }
            if let Some(pr) = &p.prototype {
                prototype::apply(s.ed, id, pr)?;
            }
            if let Some(v) = p.visible {
                s.ed.set_visible(id, v);
            }
            if p.locked == Some(true) {
                s.ed.set_locked(id, true);
            }
            let live: Vec<NodeId> = selection.iter().copied().filter(|i| s.doc().get(*i).is_some()).collect();
            s.select(&live);
            Ok(notes)
        })?;
        Ok(Updated {
            id: p.id.clone(),
            changed: self.doc().get(id) != Some(&node),
            bounds: self.bounds_of(id),
            note: (!r.is_empty()).then(|| r.join("; ")),
        })
    }

    pub fn arrange(&mut self, p: &ArrangeParams) -> ToolResult<Arranged> {
        check_count("ids", p.ids.len(), MAX_SELECT_IDS)?;
        let mut ids = Vec::new();
        for s in &p.ids {
            let id = self.node(s, false)?;
            self.unlocked(id)?;
            if !ids.contains(&id) {
                ids.push(id);
            }
        }
        let moving = p.dx.is_some() || p.dy.is_some();
        let modes = usize::from(moving) + usize::from(p.z.is_some()) + usize::from(p.parent.is_some());
        if modes != 1 || (p.index.is_some() && p.parent.is_none()) {
            return err(
                "pass exactly one of {dx, dy}, {z}, or {parent, index?}",
                "e.g. {\"ids\":[\"1:5\"],\"dx\":10} or {\"ids\":[\"1:5\"],\"z\":\"front\"}",
            );
        }
        let selection = self.ed.selection().to_vec();
        let r = self.edit("Arrange", |s| {
            let mut changed = Vec::new();
            if moving {
                let dx = coord("dx", p.dx.unwrap_or(0.0))?;
                let dy = coord("dy", p.dy.unwrap_or(0.0))?;
                if dx != 0.0 || dy != 0.0 {
                    s.select(&ids);
                    s.ed.nudge(Vec2::new(dx, dy));
                    changed = ids.clone();
                }
            } else if let Some(z) = p.z {
                // Order the work so the moved nodes keep their relative stacking.
                let pos = |s: &Self, id: NodeId| {
                    let parent = s.doc().get(id).and_then(|n| n.parent).expect("non-root");
                    let i = s.doc().children(parent).iter().position(|c| *c == id).unwrap_or(0);
                    (parent, i, s.doc().children(parent).len())
                };
                let mut order = ids.clone();
                order.sort_by_key(|id| pos(s, *id).1);
                if matches!(z, ZOrder::Back | ZOrder::Forward) {
                    order.reverse();
                }
                for id in order {
                    let (parent, i, n) = pos(s, id);
                    let target = match z {
                        ZOrder::Front => n - 1,
                        ZOrder::Back => 0,
                        ZOrder::Forward => (i + 1).min(n - 1),
                        ZOrder::Backward => i.saturating_sub(1),
                    };
                    if s.ed.move_node(id, parent, target) {
                        changed.push(id);
                    }
                }
            } else if let Some(ps) = &p.parent {
                let parent = s.container(ps)?;
                for (k, id) in ids.iter().enumerate() {
                    let mut cur = Some(parent);
                    while let Some(c) = cur {
                        if c == *id {
                            return err(format!("cannot move {} into itself or its own descendant", format_id(*id)), "pick a parent outside the moved node");
                        }
                        cur = s.doc().get(c).and_then(|n| n.parent);
                    }
                    let same = s.doc().get(*id).and_then(|n| n.parent) == Some(parent);
                    let max = s.doc().children(parent).len() - usize::from(same);
                    let index = match p.index {
                        Some(i) if i as usize + k > max => {
                            return err(format!("index {i} is out of range"), format!("use 0..={max} (0 = back)"));
                        }
                        Some(i) => i as usize + k,
                        None => max,
                    };
                    let world = world_transform(s.doc(), parent);
                    if !world.is_some_and(|a| a.determinant().abs() > 1e-9) {
                        return err("that parent has a degenerate transform", "pick another parent");
                    }
                    if s.ed.move_node(*id, parent, index) {
                        changed.push(*id);
                    }
                }
            }
            let live: Vec<NodeId> = selection.iter().copied().filter(|i| s.doc().get(*i).is_some()).collect();
            s.select(&live);
            Ok(changed)
        })?;
        Ok(Arranged { changed: r.into_iter().map(format_id).collect() })
    }

    pub fn delete(&mut self, p: &IdsParams) -> ToolResult<Deleted> {
        check_count("ids", p.ids.len(), MAX_SELECT_IDS)?;
        let root = self.ed.current_page();
        let mut ids = Vec::new();
        let mut ignored = Vec::new();
        for s in &p.ids {
            let id = parse_id(s)?;
            let reason = match self.doc().get(id) {
                None => Some("unknown id"),
                Some(_) if id == root => Some("the root cannot be deleted"),
                Some(n) if n.locked => Some("locked (unlock it with update first)"),
                Some(_) => None,
            };
            match reason {
                Some(r) => ignored.push(Ignored { id: s.clone(), reason: r.into() }),
                None if !ids.contains(&id) => ids.push(id),
                None => {}
            }
        }
        if ids.is_empty() {
            return Ok(Deleted { deleted: Vec::new(), removed_nodes: 0, ignored });
        }
        let selection = self.ed.selection().to_vec();
        let before = self.doc().len();
        self.edit("Delete", |s| {
            s.select(&ids);
            s.ed.delete_selection();
            let live: Vec<NodeId> = selection.iter().copied().filter(|i| s.doc().get(*i).is_some()).collect();
            s.select(&live);
            Ok(())
        })?;
        Ok(Deleted {
            deleted: ids.into_iter().map(format_id).collect(),
            removed_nodes: before - self.doc().len(),
            ignored,
        })
    }

    pub fn duplicate(&mut self, p: &DuplicateParams) -> ToolResult<Duplicated> {
        check_count("ids", p.ids.len(), MAX_IDS)?;
        let dx = coord("dx", p.dx.unwrap_or(DUPLICATE_OFFSET))?;
        let dy = coord("dy", p.dy.unwrap_or(DUPLICATE_OFFSET))?;
        let mut ids = Vec::new();
        for s in &p.ids {
            let id = self.node(s, false)?;
            if !ids.contains(&id) {
                ids.push(id);
            }
        }
        let mut subtree = 0;
        for id in &ids {
            let mut stack = vec![*id];
            while let Some(c) = stack.pop() {
                subtree += 1;
                stack.extend(self.doc().children(c));
            }
        }
        self.room_for(subtree)?;
        let copies = self.edit("Duplicate", |s| {
            s.select(&ids);
            s.ed.duplicate_selection();
            let copies = s.ed.selection().to_vec();
            if copies.is_empty() {
                return err("nothing was duplicated", "check the ids with get_tree");
            }
            let d = Vec2::new(dx - EDITOR_DUPLICATE_OFFSET, dy - EDITOR_DUPLICATE_OFFSET);
            if d != Vec2::ZERO {
                s.ed.nudge(d);
            }
            Ok(copies)
        })?;
        Ok(Duplicated { ids: copies.into_iter().map(format_id).collect() })
    }

    pub fn undo_redo(&mut self, p: &UndoRedoParams) -> ToolResult<UndoRedoOut> {
        let steps = p.steps.unwrap_or(1);
        if !(1..=50).contains(&steps) {
            return err(format!("steps = {steps} is out of range"), "use 1..=50");
        }
        let mut labels = Vec::new();
        for _ in 0..steps {
            let (label, ok) = match p.action {
                UndoAction::Undo => (self.ed.undo_label().unwrap_or("edit").to_string(), self.ed.can_undo() && self.ed.undo()),
                UndoAction::Redo => (self.ed.redo_label().unwrap_or("edit").to_string(), self.ed.can_redo() && self.ed.redo()),
            };
            if !ok {
                break;
            }
            labels.push(label);
        }
        Ok(UndoRedoOut {
            done: labels.len() as u32,
            labels,
            can_undo: self.ed.can_undo(),
            can_redo: self.ed.can_redo(),
            dirty: self.is_dirty(),
        })
    }

    // ---- output tools ----

    fn region(&self, node: Option<&str>) -> ToolResult<Rect> {
        let r = match node {
            Some(s) => {
                let id = self.node(s, false)?;
                rf_scene::visual_bounds(self.doc(), id)
            }
            None => rf_io::export_bounds_in(self.doc(), self.ed.current_page()),
        };
        r.filter(|b| [b.x0, b.y0, b.x1, b.y1].iter().all(|v| v.is_finite()))
            .ok_or_else(|| ToolError::new("nothing to render", "create something first, or pass a visible node"))
    }

    pub fn render(&mut self, p: &RenderParams) -> ToolResult<Rendered> {
        let scale = check_range("scale", p.scale.unwrap_or(1.0), 0.1, 4.0)?;
        let bounds = self.region(p.node.as_deref())?;
        let max = render::RENDER_MAX_SIDE;
        let (rgba, width, height, used) = self.host.render_rgba(self.ed.doc(), self.ed.current_page(), bounds, scale, max)?;
        render::rendered(rgba, width, height, scale, used, bounds, max)
    }

    pub fn save(&mut self) -> ToolResult<Saved> {
        let path = self.path.clone().ok_or_else(untitled)?;
        rf_io::save_document(self.doc(), &path)
            .map_err(|e| ToolError::new(format!("could not save: {e}"), "check the disk and file permissions, then call save again"))?;
        self.ed.mark_saved();
        Ok(Saved { path: path.display().to_string() })
    }

    pub fn export_png(&mut self, p: &ExportPngParams) -> ToolResult<Exported> {
        let target = render::resolve_export_path(&self.dir()?, &p.path)?;
        let scale = check_range("scale", p.scale.unwrap_or(2.0), 0.1, 4.0)?;
        let bounds = self.region(p.node.as_deref())?;
        let (rgba, w, h, scale) = self.host.render_rgba(self.ed.doc(), self.ed.current_page(), bounds, scale, render::EXPORT_MAX_SIDE)?;
        rf_io::write_png(&target, w, h, &rgba)
            .map_err(|e| ToolError::new(format!("could not write the PNG: {e}"), "check the folder exists and is writable"))?;
        Ok(Exported { path: target.display().to_string(), width: w, height: h, scale: round3(scale), warnings: Vec::new() })
    }

    /// `fills_param` after storing the images named by `image_path` (files inside the
    /// document's folder) and checking that every image id is in the document.
    fn fills_with_images(&mut self, fill: &Option<Option<PaintIn>>, fills: &Option<Vec<PaintIn>>) -> ToolResult<Option<Vec<Paint>>> {
        let (mut fill, mut fills) = (fill.clone(), fills.clone());
        let specs = fill.iter_mut().flatten().chain(fills.iter_mut().flatten());
        for spec in specs.filter_map(|p| match p {
            PaintIn::Paint(s) if s.kind == PaintType::Image => Some(s),
            _ => None,
        }) {
            if let Some(rel) = spec.image_path.take() {
                if spec.image.is_some() {
                    return err("give image_path or image, not both", "image_path adds a file; image reuses a stored image");
                }
                let path = render::resolve_input_path(&self.dir()?, &rel, &rf_io::IMAGE_EXTENSIONS)?;
                let blob = rf_io::read_image_file(&path)
                    .map_err(|e| ToolError::new(format!("image {rel:?}: {e}"), "use a PNG, JPEG, WebP or GIF of at most 32 MB and 16384 px per side"))?;
                let id = self.ed.add_image(blob).map_err(|e| ToolError::new(format!("image {rel:?}: {e}"), "remove unused images or use smaller ones"))?;
                spec.image = Some(id.0);
            } else if let Some(id) = &spec.image {
                if self.doc().image(&rf_model::ImageId(id.clone())).is_none() {
                    return err(format!("image {:?} is not in the document", truncate(id, 40)), "use image_path, or an id from get_nodes");
                }
            }
        }
        paints::fills_param(&fill, &fills)
    }

    /// Imports an SVG, design or drawing file from the document's folder (one undo step).
    pub fn import_svg(&mut self, p: &ImportSvgParams) -> ToolResult<SvgImported> {
        let path = render::resolve_input_path(&self.dir()?, &p.path, &IMPORT_EXTENSIONS)?;
        let parent = p.parent.as_deref().map(|s| self.container(s)).transpose()?;
        let name = path.file_name().map_or_else(|| "Import".into(), |n| n.to_string_lossy().into_owned());
        let ext = path.extension().map_or_else(String::new, |e| e.to_string_lossy().to_ascii_lowercase());
        let failed = |e: rf_io::IoError| ToolError::new(format!("could not import {:?}: {e}", p.path), format!("check the file is a valid .{ext} file"));
        let (doc, unsupported) = if ext == "svg" {
            let bytes = render::read_limited(&path, rf_io::MAX_SVG_BYTES)?;
            let text = String::from_utf8(bytes).map_err(|_| ToolError::new("the SVG is not UTF-8 text", "save it as UTF-8"))?;
            let imp = rf_io::import_svg(&text, &name).map_err(failed)?;
            let summary = imp.summary();
            (imp.doc, summary)
        } else {
            let bytes = render::read_limited(&path, rf_io::MAX_FOREIGN_BYTES)?;
            let mut doc = rf_model::Document::new(0);
            let imp = rf_io::import_foreign_into(&mut doc, &bytes, &name, &ext).map_err(failed)?;
            let summary = rf_io::unsupported_summary(&imp.unsupported);
            (doc, summary)
        };
        self.room_for(doc.len().saturating_sub(1))?;
        self.edit(if ext == "svg" { "Import SVG" } else { "Import" }, |s| {
            let made = s.ed.paste(&doc, kurbo::Vec2::ZERO);
            if made.is_empty() {
                return err("the import could not be added", "the document's images may be full (256 MB decoded)");
            }
            if let Some(parent) = parent {
                for &node in &made {
                    if s.doc().get(node).and_then(|n| n.parent) == Some(parent) {
                        continue;
                    }
                    let index = s.doc().children(parent).len();
                    if !s.ed.move_node(node, parent, index) {
                        return err("could not move the import into parent", "pass a frame, group or the root");
                    }
                }
            }
            s.select(&made);
            let mut ids = Vec::new();
            for &node in &made {
                ids.push(format_id(node));
                ids.extend(s.doc().children(node).iter().map(|c| format_id(*c)));
            }
            Ok(SvgImported { ids, unsupported })
        })
    }

    /// Exports nodes (or the whole document) as PNG, JPG, SVG or PDF into the document's folder.
    pub fn export(&mut self, p: &ExportParams) -> ToolResult<Exported> {
        let ext = match p.format {
            ExportFormatIn::Png => "png",
            ExportFormatIn::Jpg => "jpg",
            ExportFormatIn::Svg => "svg",
            ExportFormatIn::Pdf => "pdf",
            ExportFormatIn::Penpot => "penpot",
        };
        let target = render::resolve_output_path(&self.dir()?, &p.path, ext)?;
        let scale = check_range("scale", p.scale.unwrap_or(1.0), 0.01, 8.0)?;
        let ids = p.ids.as_deref().unwrap_or_default();
        if p.ids.is_some() {
            check_count("ids", ids.len(), MAX_SELECT_IDS)?;
        }
        let ids = ids.iter().map(|s| self.node(s, false)).collect::<ToolResult<Vec<_>>>()?;
        let write = |bytes: &[u8]| {
            std::fs::write(&target, bytes).map_err(|e| ToolError::new(format!("could not write the file: {e}"), "check the folder exists and is writable"))
        };
        if p.format == ExportFormatIn::Penpot {
            let title = target.file_stem().map_or_else(|| "Untitled".into(), |s| s.to_string_lossy().into_owned());
            let out = rf_io::export_penpot(self.doc(), &title).map_err(|e| ToolError::new(format!("{e}"), "retry"))?;
            write(&out.bytes)?;
            return Ok(Exported { path: target.display().to_string(), width: 0, height: 0, scale: round3(scale), warnings: out.warnings });
        }
        if p.format == ExportFormatIn::Svg {
            let tops = if ids.is_empty() { self.doc().children(self.ed.current_page()).to_vec() } else { ids.clone() };
            let svg = rf_io::export_svg(self.doc(), &tops, scale).map_err(|e| ToolError::new(format!("{e}"), "pass visible nodes"))?;
            write(svg.as_bytes())?;
            return Ok(Exported { path: target.display().to_string(), width: 0, height: 0, scale: round3(scale), warnings: Vec::new() });
        }
        if p.format == ExportFormatIn::Pdf {
            let pdf = if ids.is_empty() { rf_io::export_pdf_page(self.doc(), self.ed.current_page()) } else { rf_io::export_pdf(self.doc(), &ids) }
                .map_err(|e| ToolError::new(format!("{e}"), "pass visible nodes"))?;
            write(&pdf.bytes)?;
            return Ok(Exported { path: target.display().to_string(), width: 0, height: 0, scale: round3(scale), warnings: pdf.warnings });
        }
        let isolated;
        let doc = if ids.is_empty() {
            self.ed.doc()
        } else {
            let mut ed = rf_editor::Editor::new(self.ed.doc().clone());
            ed.select_ids(&ids, false);
            isolated = ed.copy_selection().ok_or_else(|| ToolError::new("nothing to export", "pass visible nodes"))?;
            &isolated
        };
        let page = if ids.is_empty() { self.ed.current_page() } else { doc.first_page() };
        let bounds = rf_io::export_bounds_in(doc, page)
            .filter(|b| [b.x0, b.y0, b.x1, b.y1].iter().all(|v| v.is_finite()))
            .ok_or_else(|| ToolError::new("nothing to export", "create something first, or pass visible nodes"))?;
        let (rgba, w, h, used) = self.host.render_rgba(doc, page, bounds, scale, render::EXPORT_MAX_SIDE)?;
        let bytes = match p.format {
            ExportFormatIn::Jpg => rf_io::encode_jpeg(w, h, &rgba, 90),
            _ => rf_io::encode_png(w, h, &rgba),
        }
        .map_err(|e| ToolError::new(format!("encoding failed: {e}"), "retry with a smaller scale"))?;
        write(&bytes)?;
        Ok(Exported { path: target.display().to_string(), width: w, height: h, scale: round3(used), warnings: Vec::new() })
    }

    // ---- batch ----

    /// Runs one mutating tool from untrusted JSON parameters; returns its result as JSON
    /// and the id it made (create, or duplicate of one node).
    fn run_json(&mut self, tool: &str, params: serde_json::Value) -> ToolResult<(serde_json::Value, Option<String>)> {
        fn parse<T: serde::de::DeserializeOwned>(tool: &str, v: serde_json::Value) -> ToolResult<T> {
            serde_json::from_value(v).map_err(|e| ToolError::new(format!("invalid params for {tool}: {e}"), format!("check the {tool} tool's parameter schema")))
        }
        Ok(match tool {
            "create" => {
                let r = self.create(&parse(tool, params)?)?;
                let id = r.id.clone();
                (to_json(&r), Some(id))
            }
            "update" => (to_json(&self.update(&parse(tool, params)?)?), None),
            "arrange" => (to_json(&self.arrange(&parse(tool, params)?)?), None),
            "delete" => (to_json(&self.delete(&parse(tool, params)?)?), None),
            "duplicate" => {
                let r = self.duplicate(&parse(tool, params)?)?;
                let id = (r.ids.len() == 1).then(|| r.ids[0].clone());
                (to_json(&r), id)
            }
            "repeat" => {
                let r = self.repeat(&parse(tool, params)?)?;
                let id = (r.copies.len() == 1 && r.copies[0].len() == 1).then(|| r.copies[0][0].clone());
                (to_json(&r), id)
            }
            "set_selection" => (to_json(&self.set_selection(&parse(tool, params)?)?), None),
            _ => return err(format!("tool {tool:?} is not allowed in a batch"), format!("use one of {}; read tools, render, save, export_png, undo_redo and batch run on their own", BATCH_TOOLS.join(", "))),
        })
    }

    pub fn batch(&mut self, p: &BatchParams) -> ToolResult<BatchOut> {
        let label = p.label.trim();
        if label.is_empty() || label.chars().count() > MAX_LABEL_CHARS || label.chars().any(char::is_control) {
            return err("invalid label", format!("give a short label of 1..={MAX_LABEL_CHARS} characters"));
        }
        check_count("ops", p.ops.len(), MAX_BATCH_OPS)?;
        if let Some((i, op)) = p.ops.iter().enumerate().find(|(_, op)| !BATCH_TOOLS.contains(&op.tool.as_str())) {
            return err(
                format!("op {} uses tool {:?}, which is not allowed in a batch", i + 1, truncate(&op.tool, 30)),
                format!("batch ops may use {}; call read tools, render and save separately", BATCH_TOOLS.join(", ")),
            );
        }
        if p.defaults.as_ref().is_some_and(|d| d.contains_key("kind")) {
            return err("defaults must not set kind", "kind belongs to each create op; defaults hold shared fields such as fill or text");
        }
        let reply = p.reply.unwrap_or_default();
        let selection = self.ed.selection().to_vec();
        self.edit(label, |s| {
            let mut made: Vec<Option<String>> = Vec::new();
            let mut results = Vec::new();
            let mut ids = Vec::new();
            for (i, op) in p.ops.iter().enumerate() {
                let fail = |e: ToolError| {
                    ToolError::new(
                        format!("op {} ({}) failed: {}; the whole batch was rolled back", i + 1, op.tool, e.message),
                        e.hint,
                    )
                };
                let mut params = op.params.clone();
                if let (Some(d), "create") = (&p.defaults, op.tool.as_str()) {
                    params = reply::with_defaults(params, d);
                }
                let params = substitute(params, &made).map_err(fail)?;
                let (r, id) = s.run_json(&op.tool, params).map_err(fail)?;
                if reply != ReplyMode::Full {
                    ids.push(reply::affected(&op.tool, &r));
                }
                if reply == ReplyMode::Full {
                    results.push(r);
                }
                made.push(id);
            }
            if !p.ops.iter().any(|o| o.tool == "set_selection") {
                let live: Vec<NodeId> = selection.iter().copied().filter(|i| s.doc().get(*i).is_some()).collect();
                s.select(&live);
            }
            let label = label.to_string();
            Ok(match reply {
                ReplyMode::Full => BatchOut { label, results, ids: Vec::new(), ops: 0, bounds: None },
                ReplyMode::Ids => BatchOut { label, results, ids, ops: 0, bounds: None },
                ReplyMode::None => {
                    let mut names = Vec::new();
                    ids.iter().for_each(|v| reply::collect_ids(v, &mut names));
                    let nodes: Vec<NodeId> = names.iter().filter_map(|n| parse_id(n).ok()).collect();
                    BatchOut { label, results, ids: Vec::new(), ops: p.ops.len(), bounds: s.union_bounds(&nodes) }
                }
            })
        })
    }
}

/// Replaces every string `"$N"` in `v` by the id made by op N (1-based).
fn substitute(v: serde_json::Value, made: &[Option<String>]) -> ToolResult<serde_json::Value> {
    use serde_json::Value;
    Ok(match v {
        Value::String(s) if s.starts_with('$') => {
            let n = s[1..].parse::<usize>().ok().filter(|n| *n >= 1 && s[1..].bytes().all(|b| b.is_ascii_digit()));
            match n.and_then(|n| made.get(n - 1)) {
                Some(Some(id)) => Value::String(id.clone()),
                Some(None) => {
                    return err(format!("{s} refers to an op that made no single id"), "only create and duplicate of one node make an id for $N");
                }
                None => return err(format!("{s} does not refer to an earlier op"), "$N refers to op N (1-based) earlier in the same batch"),
            }
        }
        Value::Array(a) => Value::Array(a.into_iter().map(|x| substitute(x, made)).collect::<ToolResult<_>>()?),
        Value::Object(o) => Value::Object(o.into_iter().map(|(k, x)| Ok((k, substitute(x, made)?))).collect::<ToolResult<_>>()?),
        other => other,
    })
}

#[cfg(test)]
mod tests;

/// True when `d` is only floating-point noise from recomputing bounds (which differs between
/// CPUs, e.g. with fused multiply-add), so asking for the current position or size again is a no-op.
fn negligible(d: Vec2) -> bool {
    d.x.abs() < 1e-6 && d.y.abs() < 1e-6
}
