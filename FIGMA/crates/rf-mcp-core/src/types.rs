//! Parameter and result types of the tools. Every parameter struct rejects unknown fields.
//! Ids are strings of the form `"<session>:<seq>"`, e.g. `"1:23"`.

use schemars::JsonSchema;
use serde::{Deserialize, Deserializer, Serialize};

/// `Some(None)` for an explicit `null`, `None` when the field is absent.
fn nullable<'de, D: Deserializer<'de>, T: Deserialize<'de>>(d: D) -> Result<Option<Option<T>>, D::Error> {
    Option::<T>::deserialize(d).map(Some)
}

// ---- shared ----

/// World-space bounding box: x/y = top-left corner.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, JsonSchema)]
pub struct Bounds {
    pub x: f64,
    pub y: f64,
    pub w: f64,
    pub h: f64,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct StrokeIn {
    /// `#RRGGBB` or `#RRGGBBAA`.
    pub color: String,
    /// Stroke width in world units, 0..=10000.
    pub width: f64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "lowercase")]
pub enum Align {
    Left,
    Center,
    Right,
}

/// Text properties. On `create` (kind text) `content` is required; on `update` every field
/// is optional and missing ones keep their current value.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct TextIn {
    /// Non-empty, at most 100000 characters; `\n` starts a new line.
    pub content: Option<String>,
    /// 1..=2000. Default 24 on create.
    pub font_size: Option<f64>,
    /// Font family name (at most 100 chars); "" = the default family.
    pub family: Option<String>,
    /// CSS weight 100..=900 (400 regular, 700 bold).
    pub weight: Option<u16>,
    pub italic: Option<bool>,
    pub align: Option<Align>,
}

// ---- read tools ----

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct NoParams {}

#[derive(Debug, Clone, PartialEq, Serialize, JsonSchema)]
pub struct Artboard {
    pub id: String,
    pub name: String,
    pub x: f64,
    pub y: f64,
    pub w: f64,
    pub h: f64,
}

#[derive(Debug, Clone, PartialEq, Serialize, JsonSchema)]
pub struct DocSummary {
    pub file: String,
    /// Unsaved changes exist (nothing is saved until `save` is called).
    pub dirty: bool,
    pub root_id: String,
    pub artboards: Vec<Artboard>,
    /// Nodes excluding the root.
    pub node_count: usize,
    pub selection_count: usize,
    pub can_undo: bool,
    pub can_redo: bool,
    pub undo_label: Option<String>,
    pub redo_label: Option<String>,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct GetTreeParams {
    /// List the subtree under this node; default: the document root.
    pub root: Option<String>,
    /// Levels below `root` to list, 1..=6 (default 2).
    pub depth: Option<u32>,
    /// `next_cursor` from the previous page.
    pub cursor: Option<String>,
    /// Rows per page, 1..=500 (default 100).
    pub limit: Option<u32>,
}

#[derive(Debug, Clone, PartialEq, Serialize, JsonSchema)]
pub struct TreeRow {
    pub id: String,
    pub kind: String,
    pub name: String,
    pub parent: String,
    /// 1 = direct child of the listed root.
    pub depth: u32,
    pub x: f64,
    pub y: f64,
    pub w: f64,
    pub h: f64,
    pub visible: bool,
    pub locked: bool,
    pub child_count: usize,
}

#[derive(Debug, Clone, PartialEq, Serialize, JsonSchema)]
pub struct TreePage {
    pub rows: Vec<TreeRow>,
    /// Rows in the whole listing (all pages).
    pub total: usize,
    /// Pass as `cursor` for the next page; absent on the last page.
    pub next_cursor: Option<String>,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct IdsParams {
    /// Node ids like "1:23" (at most 50).
    pub ids: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, JsonSchema)]
pub struct StrokeOut {
    pub color: String,
    pub width: f64,
}

#[derive(Debug, Clone, PartialEq, Serialize, JsonSchema)]
pub struct TextOut {
    pub content: String,
    pub font_size: f64,
    pub family: String,
    pub weight: u16,
    pub italic: bool,
    pub align: Align,
}

#[derive(Debug, Clone, PartialEq, Serialize, JsonSchema)]
pub struct NodeInfo {
    pub id: String,
    pub kind: String,
    pub name: String,
    /// Absent for the root.
    pub parent: Option<String>,
    /// Back to front.
    pub children: Vec<String>,
    /// World bounding box of the node's own outline (children excluded).
    pub x: f64,
    pub y: f64,
    pub w: f64,
    pub h: f64,
    /// Unrotated size in the node's own coordinates.
    pub local_w: f64,
    pub local_h: f64,
    /// World rotation in degrees (clockwise on screen, since y grows downward).
    pub rotation: f64,
    pub fills: Vec<String>,
    pub strokes: Vec<StrokeOut>,
    /// tl, tr, br, bl; rectangles only.
    pub corner_radius: Option<[f64; 4]>,
    pub text: Option<TextOut>,
    /// World end points; lines only.
    pub line: Option<[f64; 4]>,
    pub visible: bool,
    pub locked: bool,
}

#[derive(Debug, Clone, PartialEq, Serialize, JsonSchema)]
pub struct NodesOut {
    pub nodes: Vec<NodeInfo>,
}

#[derive(Debug, Clone, PartialEq, Serialize, JsonSchema)]
pub struct SelectionOut {
    pub ids: Vec<String>,
    pub bounds: Option<Bounds>,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct SetSelectionParams {
    /// Node ids (at most 500); [] clears the selection.
    pub ids: Vec<String>,
    /// Add to the current selection instead of replacing it.
    pub additive: Option<bool>,
}

// ---- edit tools ----

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "lowercase")]
pub enum CreateKind {
    Rect,
    Ellipse,
    Line,
    Text,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct CreateParams {
    pub kind: CreateKind,
    /// Parent frame or group id; default: the top-most artboard containing the node's
    /// anchor point, else the root.
    pub parent: Option<String>,
    /// Top-left corner (rect, ellipse, text).
    pub x: Option<f64>,
    pub y: Option<f64>,
    /// Size (rect, ellipse). For text, `w` is an optional wrap width; text height always
    /// follows the content.
    pub w: Option<f64>,
    pub h: Option<f64>,
    /// Line start and end points (line only).
    pub x1: Option<f64>,
    pub y1: Option<f64>,
    pub x2: Option<f64>,
    pub y2: Option<f64>,
    pub name: Option<String>,
    /// `#RRGGBB` / `#RRGGBBAA`, or null for no fill.
    #[serde(default, deserialize_with = "nullable")]
    #[schemars(with = "Option<String>")]
    pub fill: Option<Option<String>>,
    /// `{color, width}`, or null for no stroke.
    #[serde(default, deserialize_with = "nullable")]
    #[schemars(with = "Option<StrokeIn>")]
    pub stroke: Option<Option<StrokeIn>>,
    /// Rect only.
    pub corner_radius: Option<f64>,
    /// Text only (required for text).
    pub text: Option<TextIn>,
}

#[derive(Debug, Clone, PartialEq, Serialize, JsonSchema)]
pub struct Created {
    pub id: String,
    pub name: String,
    pub parent: String,
    pub bounds: Bounds,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct UpdateParams {
    pub id: String,
    /// New world bounding box (any subset). For text, `w` is the wrap width and `h` is
    /// not settable.
    pub x: Option<f64>,
    pub y: Option<f64>,
    pub w: Option<f64>,
    pub h: Option<f64>,
    /// World rotation in degrees.
    pub rotation: Option<f64>,
    pub corner_radius: Option<f64>,
    #[serde(default, deserialize_with = "nullable")]
    #[schemars(with = "Option<String>")]
    pub fill: Option<Option<String>>,
    #[serde(default, deserialize_with = "nullable")]
    #[schemars(with = "Option<StrokeIn>")]
    pub stroke: Option<Option<StrokeIn>>,
    pub name: Option<String>,
    pub visible: Option<bool>,
    pub locked: Option<bool>,
    pub text: Option<TextIn>,
}

#[derive(Debug, Clone, PartialEq, Serialize, JsonSchema)]
pub struct Updated {
    pub id: String,
    /// False when every value already matched.
    pub changed: bool,
    pub bounds: Bounds,
    /// Present when a value was clamped or could not be applied exactly.
    pub note: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "lowercase")]
pub enum ZOrder {
    Front,
    Back,
    Forward,
    Backward,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ArrangeParams {
    /// Nodes to arrange (at most 500).
    pub ids: Vec<String>,
    /// Move by (world units). Use with dx and/or dy only.
    pub dx: Option<f64>,
    pub dy: Option<f64>,
    /// Restack among siblings. Use alone.
    pub z: Option<ZOrder>,
    /// Move into this frame/group (or the root), keeping world position. Use with
    /// optional `index` only.
    pub parent: Option<String>,
    /// Position among the new parent's children, 0 = back; default: front.
    pub index: Option<u32>,
}

#[derive(Debug, Clone, PartialEq, Serialize, JsonSchema)]
pub struct Arranged {
    /// Nodes that actually changed.
    pub changed: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, JsonSchema)]
pub struct Ignored {
    pub id: String,
    pub reason: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, JsonSchema)]
pub struct Deleted {
    pub deleted: Vec<String>,
    /// Nodes removed including descendants.
    pub removed_nodes: usize,
    pub ignored: Vec<Ignored>,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct DuplicateParams {
    /// At most 50 ids.
    pub ids: Vec<String>,
    /// Offset of the copies (world units), default 10.
    pub dx: Option<f64>,
    pub dy: Option<f64>,
}

#[derive(Debug, Clone, PartialEq, Serialize, JsonSchema)]
pub struct Duplicated {
    /// Ids of the copies, in the order of the copied nodes.
    pub ids: Vec<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "lowercase")]
pub enum UndoAction {
    Undo,
    Redo,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct UndoRedoParams {
    pub action: UndoAction,
    /// 1..=50, default 1.
    pub steps: Option<u32>,
}

#[derive(Debug, Clone, PartialEq, Serialize, JsonSchema)]
pub struct UndoRedoOut {
    /// Steps actually undone/redone (fewer when history ran out).
    pub done: u32,
    /// Label of each step ("edit" for steps made in the app).
    pub labels: Vec<String>,
    pub can_undo: bool,
    pub can_redo: bool,
    pub dirty: bool,
}

// ---- output tools ----

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct RenderParams {
    /// Render this node's bounding box; default: everything visible.
    pub node: Option<String>,
    /// Pixels per world unit, 0.1..=4 (default 1). Reduced if the image would exceed
    /// 1568 px on its longest side.
    pub scale: Option<f64>,
}

/// A rendered PNG (straight alpha, transparent where nothing is drawn).
#[derive(Debug, Clone, PartialEq)]
pub struct Rendered {
    pub png: Vec<u8>,
    pub width: u32,
    pub height: u32,
    pub scale: f64,
    /// World region shown.
    pub bounds: Bounds,
    pub note: Option<String>,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ExportPngParams {
    /// File path relative to the document's folder, ending in .png (e.g. "out/card.png").
    pub path: String,
    pub node: Option<String>,
    /// 0.1..=4 (default 2); reduced to fit 8192 px.
    pub scale: Option<f64>,
}

#[derive(Debug, Clone, PartialEq, Serialize, JsonSchema)]
pub struct Exported {
    pub path: String,
    pub width: u32,
    pub height: u32,
    pub scale: f64,
}

#[derive(Debug, Clone, PartialEq, Serialize, JsonSchema)]
pub struct Saved {
    pub path: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct BatchOp {
    /// create | update | arrange | delete | duplicate | set_selection
    pub tool: String,
    /// That tool's parameters. A string "$N" anywhere in them is replaced by the id made
    /// by op N (1-based) of this batch.
    pub params: serde_json::Value,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct BatchParams {
    /// Undo-history label, 1..=100 chars.
    pub label: String,
    /// 1..=200 operations.
    pub ops: Vec<BatchOp>,
}

#[derive(Debug, Clone, PartialEq, Serialize, JsonSchema)]
pub struct BatchOut {
    pub label: String,
    /// Each op's result, in order.
    pub results: Vec<serde_json::Value>,
}
