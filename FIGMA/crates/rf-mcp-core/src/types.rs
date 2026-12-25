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
    /// `#RRGGBB` / `#RRGGBBAA`, or a paint object (gradient).
    pub color: PaintIn,
    /// Stroke width in world units, 0..=10000.
    pub width: f64,
    /// Where the stroke sits on closed shapes (default center; open paths are always center).
    #[serde(default)]
    pub align: Option<StrokeAlignIn>,
    /// End caps of open paths (default round).
    #[serde(default)]
    pub cap: Option<StrokeCapIn>,
    /// Corner joins (default round).
    #[serde(default)]
    pub join: Option<StrokeJoinIn>,
    /// Dash pattern: [] = solid, or 2..=8 positive on/off lengths, e.g. [8, 4].
    #[serde(default)]
    pub dashes: Option<Vec<f64>>,
    /// Arrowhead at the start of a line or open path (default none).
    #[serde(default)]
    pub start_arrow: Option<ArrowIn>,
    /// Arrowhead at the end of a line or open path (default none).
    #[serde(default)]
    pub end_arrow: Option<ArrowIn>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "lowercase")]
pub enum StrokeAlignIn {
    Center,
    Inside,
    Outside,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "lowercase")]
pub enum StrokeCapIn {
    Butt,
    Round,
    Square,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "lowercase")]
pub enum StrokeJoinIn {
    Miter,
    Round,
    Bevel,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "lowercase")]
pub enum ArrowIn {
    None,
    Line,
    Triangle,
    Circle,
    Square,
}

/// Stroke options that differ from the defaults (absent = default).
#[derive(Debug, Clone, Default, PartialEq, Serialize, JsonSchema)]
pub struct StrokeOptionsOut {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub align: Option<StrokeAlignIn>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub cap: Option<StrokeCapIn>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub join: Option<StrokeJoinIn>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub dashes: Option<Vec<f64>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub start_arrow: Option<ArrowIn>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub end_arrow: Option<ArrowIn>,
    /// Per-side widths [top, right, bottom, left] (set in the app).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub sides: Option<[f64; 4]>,
}

/// A paint: `"#RRGGBB"` / `"#RRGGBBAA"`, or an object
/// `{"type": "solid"|"linear"|"radial"|"angular"|"image", ...}`.
#[derive(Debug, Clone, PartialEq, Serialize, JsonSchema)]
#[serde(untagged)]
// The object form is the large one by design (a hex string is the compact case).
#[allow(clippy::large_enum_variant)]
pub enum PaintIn {
    Hex(String),
    Paint(PaintSpec),
}

impl PaintIn {
    /// The hex colour of the string form.
    pub fn as_hex(&self) -> Option<&str> {
        match self {
            PaintIn::Hex(s) => Some(s),
            PaintIn::Paint(_) => None,
        }
    }
}

impl From<&str> for PaintIn {
    fn from(s: &str) -> Self {
        PaintIn::Hex(s.to_string())
    }
}

impl PartialEq<&str> for PaintIn {
    fn eq(&self, other: &&str) -> bool {
        self.as_hex() == Some(*other)
    }
}

impl<'de> Deserialize<'de> for PaintIn {
    /// A string is a hex colour; an object is a [`PaintSpec`] (its own errors kept).
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        use serde::de::Error;
        match serde_json::Value::deserialize(d)? {
            serde_json::Value::String(s) => Ok(PaintIn::Hex(s)),
            v @ serde_json::Value::Object(_) => serde_json::from_value(v).map(PaintIn::Paint).map_err(D::Error::custom),
            _ => Err(D::Error::custom("a paint is a hex colour string or an object with a \"type\"")),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "lowercase")]
pub enum PaintType {
    Solid,
    Linear,
    Radial,
    Angular,
    /// Fills only.
    Image,
}

/// How an image fills the box.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "lowercase")]
pub enum ImageModeIn {
    /// Cover the box, cropping the overflow (default).
    Fill,
    /// Fit inside the box.
    Fit,
    /// Stretch over the box.
    Crop,
    /// Repeat at 1 unit per pixel.
    Tile,
}

/// A paint object. Geometry is in fractions of the node's box (0..1), so it scales with it.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct PaintSpec {
    #[serde(rename = "type")]
    pub kind: PaintType,
    /// Solid only: `#RRGGBB` / `#RRGGBBAA`.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub color: Option<String>,
    /// Gradients: 2..=32 stops, offsets 0..=1 in ascending order.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub stops: Option<Vec<StopIn>>,
    /// Degrees, clockwise on screen. Linear: direction through the box centre (0 = left to
    /// right, 90 = top to bottom; default 0). Angular: where offset 0 starts (0 = pointing right).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub angle: Option<f64>,
    /// Linear: exact start and end points `[x, y]` instead of `angle`.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub start: Option<[f64; 2]>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub end: Option<[f64; 2]>,
    /// Radial / angular centre `[x, y]` (default `[0.5, 0.5]`).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub center: Option<[f64; 2]>,
    /// Radial radius (default 0.5 = to the box edge; stretches with the box).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub radius: Option<f64>,
    /// Paint opacity 0..=1 (default 1).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub opacity: Option<f64>,
    /// false keeps the paint but hides it (default true).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub visible: Option<bool>,
    /// Image only, input: a PNG/JPEG/WebP/GIF file inside the document's folder (relative
    /// path, at most 32 MB and 16384 px per side). Stored in the document.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub image_path: Option<String>,
    /// Image only: id of an image already in the document (as reported by get_nodes).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub image: Option<String>,
    /// Image only (default fill).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub mode: Option<ImageModeIn>,
    /// Image only, reported: pixel width and height (ignored on input).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub image_size: Option<[u32; 2]>,
    /// Image only: colour adjustments, each -1..=1 (0 or left out = unchanged).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub adjust: Option<ImageAdjustIn>,
}

/// Colour adjustments of an image paint, each -1..=1 (default 0, unchanged).
#[derive(Debug, Clone, Copy, PartialEq, Default, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ImageAdjustIn {
    /// Stops of light: -1 halves, +1 doubles.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub exposure: Option<f64>,
    /// -1 flat grey, +1 twice the contrast.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub contrast: Option<f64>,
    /// -1 greyscale, +1 twice as colourful.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub saturation: Option<f64>,
    /// Negative cooler (bluer), positive warmer.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub temperature: Option<f64>,
    /// Negative greener, positive more magenta.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tint: Option<f64>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct StopIn {
    pub offset: f64,
    /// `#RRGGBB` / `#RRGGBBAA`.
    pub color: String,
}

/// How a node (with its children) blends with what is below it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum BlendModeIn {
    Normal,
    Multiply,
    Screen,
    Overlay,
    Darken,
    Lighten,
    ColorDodge,
    ColorBurn,
    HardLight,
    SoftLight,
    Difference,
    Exclusion,
    Hue,
    Saturation,
    Color,
    Luminosity,
}

/// Horizontal constraint: keep to the left edge, the right edge, both (stretch), the
/// centre, or scale with the frame.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum HConstraint {
    Left,
    Right,
    LeftRight,
    Center,
    Scale,
}

/// Vertical constraint: top, bottom, both (stretch), centre, or scale.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum VConstraint {
    Top,
    Bottom,
    TopBottom,
    Center,
    Scale,
}

/// Constraints relative to the parent frame (through groups).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ConstraintsIo {
    pub horizontal: Option<HConstraint>,
    pub vertical: Option<VConstraint>,
}

/// What an effect is.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum EffectType {
    DropShadow,
    InnerShadow,
    LayerBlur,
    /// Blurs what lies behind the node, inside its outline.
    BackgroundBlur,
}

/// A shadow or blur, in the node's local units. Omitted values take the defaults.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct EffectIo {
    #[serde(rename = "type")]
    pub kind: EffectType,
    /// Shadows: `#RRGGBB` / `#RRGGBBAA` (default `#00000040`).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub color: Option<String>,
    /// Shadows: offset, ±10000 (default 0, 4).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub x: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub y: Option<f64>,
    /// A shadow's blur or a blur's radius, 0..=250 (default 4).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub blur: Option<f64>,
    /// Shadows: ±1000 (default 0).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub spread: Option<f64>,
    /// Default true.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub visible: Option<bool>,
    /// Drop shadows: also show the shadow under transparent parts of the node (default false).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub show_behind: Option<bool>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "lowercase")]
pub enum Align {
    Left,
    Center,
    Right,
    Justify,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "lowercase")]
pub enum Case {
    Original,
    Upper,
    Lower,
    Title,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "lowercase")]
pub enum VerticalAlign {
    Top,
    Middle,
    Bottom,
}

/// How a text box follows its content.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum AutoResize {
    /// One line per paragraph; width and height fit the text.
    WidthAndHeight,
    /// Wraps at the box width; the height fits the text.
    Height,
    /// The box keeps its size (text may overflow; nothing is clipped).
    Fixed,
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
    /// "auto", a percent of the font size ("120%") or world units ("28" or "28px"); above 0,
    /// at most 1000.
    pub line_height: Option<String>,
    /// Extra space after each character, -1000..=1000 world units.
    pub letter_spacing: Option<f64>,
    /// Extra space between paragraphs (lines split by `\n`), 0..=1000 world units.
    pub paragraph_spacing: Option<f64>,
    /// Applied when drawn; the content is stored as given.
    pub case: Option<Case>,
    pub underline: Option<bool>,
    pub strikethrough: Option<bool>,
    /// Where the text sits in a taller fixed box.
    pub vertical_align: Option<VerticalAlign>,
    /// Default on create: width_and_height, or height when `w` is given. Giving `w` to an
    /// auto-width text switches it to height; `h` needs fixed.
    pub auto_resize: Option<AutoResize>,
    /// Mixed styles: replaces every run ([] = one style throughout). Without it a content
    /// change keeps the styles of the unchanged start and end, and font_size, family,
    /// weight, italic, letter_spacing, underline or strikethrough given here apply to all
    /// the text (dropping runs' own values for them).
    pub runs: Option<Vec<crate::TextRun>>,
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
    /// Hex for a plain solid colour, else a paint object.
    pub color: PaintIn,
    pub width: f64,
    #[serde(flatten)]
    pub options: StrokeOptionsOut,
}

#[derive(Debug, Clone, PartialEq, Serialize, JsonSchema)]
pub struct TextOut {
    pub content: String,
    pub font_size: f64,
    pub family: String,
    pub weight: u16,
    pub italic: bool,
    pub align: Align,
    /// "auto", "<n>%" or "<n>px".
    pub line_height: String,
    pub letter_spacing: f64,
    pub paragraph_spacing: f64,
    pub case: Case,
    pub underline: bool,
    pub strikethrough: bool,
    pub vertical_align: VerticalAlign,
    pub auto_resize: AutoResize,
    /// Mixed styles (none: one style throughout).
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub runs: Vec<crate::TextRun>,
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
    /// Bottom to top: hex for a plain solid colour, else a paint object.
    pub fills: Vec<PaintIn>,
    pub strokes: Vec<StrokeOut>,
    /// Layer opacity 0..=1.
    pub opacity: f64,
    pub blend_mode: BlendModeIn,
    /// tl, tr, br, bl; rectangles and frames only.
    pub corner_radius: Option<[f64; 4]>,
    /// Frames only: children show only inside the frame.
    pub clips_content: Option<bool>,
    /// Used as a mask: not drawn; its outline clips the siblings above it (listed only when true).
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub mask: bool,
    /// Layers only: how the node follows its parent frame's resize.
    pub constraints: Option<ConstraintsIo>,
    /// Shadows and blurs, in drawing order.
    pub effects: Vec<EffectIo>,
    /// The shared styles the node is linked to (absent when none).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub styles: Option<crate::StyleRefsOut>,
    /// Frames only: the layout grids (listed only when there are some).
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub layout_grids: Vec<crate::LayoutGridIo>,
    /// Polygons only.
    pub sides: Option<u32>,
    /// Stars only.
    pub points: Option<u32>,
    pub inner_ratio: Option<f64>,
    /// Ellipses cut to an arc, a pie or a donut only.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub arc: Option<crate::shapes::ArcIo>,
    pub text: Option<TextOut>,
    /// World end points; lines only.
    pub line: Option<[f64; 4]>,
    pub visible: bool,
    pub locked: bool,
    /// Main components, instances and the layers inside instances.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub component: Option<crate::components::ComponentOut>,
    /// Instance nodes: the properties changed on this instance (kept when the main changes).
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub overrides: Vec<String>,
    /// Layers of a main component: the component properties they follow.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub bound_to: Vec<String>,
    /// Frames with auto layout: how they place their children.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub layout: Option<crate::LayoutIo>,
    /// Sizing in auto layout (auto-layout frames, nodes inside one, nodes with settings).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub item: Option<crate::ItemIo>,
    /// Developer handoff: annotations, dev links, ready status (top-level frames).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub handoff: Option<crate::HandoffOut>,
    /// Prototype: interactions (ids as "1:23"), missing destinations, overflow, scroll.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub prototype: Option<crate::ProtoOut>,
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
    /// On empty canvas: a new artboard (white). Inside a frame: a nested frame there.
    Frame,
    Polygon,
    Star,
    /// A section on the page (x, y, w, h; no parent): a named, filled area that holds frames
    /// and other layers; layers wholly inside it move into it. Moving it moves its contents.
    Section,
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
    /// Size (rect, ellipse, frame, polygon, star). For text, `w` is an optional wrap width
    /// and `h` is only for a fixed box (text.auto_resize = fixed).
    pub w: Option<f64>,
    pub h: Option<f64>,
    /// Line start and end points (line only).
    pub x1: Option<f64>,
    pub y1: Option<f64>,
    pub x2: Option<f64>,
    pub y2: Option<f64>,
    pub name: Option<String>,
    /// `#RRGGBB` / `#RRGGBBAA` or a paint object; null for no fill.
    #[serde(default, deserialize_with = "nullable")]
    #[schemars(with = "Option<PaintIn>")]
    pub fill: Option<Option<PaintIn>>,
    /// `{color, width}`, or null for no stroke.
    #[serde(default, deserialize_with = "nullable")]
    #[schemars(with = "Option<StrokeIn>")]
    pub stroke: Option<Option<StrokeIn>>,
    /// Several fills, bottom to top (at most 16; [] = none). Not with `fill`.
    pub fills: Option<Vec<PaintIn>>,
    /// Several strokes, bottom to top (at most 16; [] = none). Not with `stroke`.
    pub strokes: Option<Vec<StrokeIn>>,
    /// Layer opacity 0..=1 (the node and its children together).
    pub opacity: Option<f64>,
    pub blend_mode: Option<BlendModeIn>,
    /// Rect and frame only.
    pub corner_radius: Option<f64>,
    /// Frame only: children show only inside the frame (default true).
    pub clips_content: Option<bool>,
    /// How the node follows its parent frame's resize (default left, top).
    pub constraints: Option<ConstraintsIo>,
    /// Shadows and blurs, in drawing order (at most 8).
    pub effects: Option<Vec<EffectIo>>,
    /// Frame only: layout grids (square cells, columns, rows; at most 8).
    pub layout_grids: Option<Vec<crate::LayoutGridIo>>,
    /// Polygon only: 3..=60 (default 3).
    pub sides: Option<u32>,
    /// Star only: 3..=60 (default 5).
    pub points: Option<u32>,
    /// Star only: inner radius / outer radius, 0.05..=0.95 (default 0.5).
    pub inner_ratio: Option<f64>,
    /// Ellipse only: an arc, pie or donut.
    pub arc: Option<crate::shapes::ArcIo>,
    /// Text only (required for text).
    pub text: Option<TextIn>,
    /// Frame only: auto layout (as in update).
    pub layout: Option<crate::LayoutIo>,
    /// How the node sizes itself in its auto-layout parent (as in update).
    pub item: Option<crate::ItemIo>,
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
    /// New world bounding box (any subset). For text, `w` is the wrap width (an auto-width
    /// text becomes auto height) and `h` needs a fixed box (text.auto_resize = fixed).
    pub x: Option<f64>,
    pub y: Option<f64>,
    pub w: Option<f64>,
    pub h: Option<f64>,
    /// World rotation in degrees.
    pub rotation: Option<f64>,
    /// Rect and frame only.
    pub corner_radius: Option<f64>,
    /// Ellipse only: an arc, pie or donut (the values given change).
    pub arc: Option<crate::shapes::ArcIo>,
    /// Frame only.
    pub clips_content: Option<bool>,
    /// Use as a mask: the node is not drawn and its outline clips the siblings above it
    /// (rect, ellipse, polygon, star, vector or image).
    pub mask: Option<bool>,
    /// Either axis or both; the other keeps its value.
    pub constraints: Option<ConstraintsIo>,
    /// Replaces the node's shadows and blurs (at most 8; [] = none).
    pub effects: Option<Vec<EffectIo>>,
    /// Frame only: replaces the layout grids (square cells, columns, rows; at most 8; [] = none).
    pub layout_grids: Option<Vec<crate::LayoutGridIo>>,
    #[serde(default, deserialize_with = "nullable")]
    #[schemars(with = "Option<PaintIn>")]
    pub fill: Option<Option<PaintIn>>,
    #[serde(default, deserialize_with = "nullable")]
    #[schemars(with = "Option<StrokeIn>")]
    pub stroke: Option<Option<StrokeIn>>,
    /// Several fills, bottom to top (at most 16; [] = none). Not with `fill`.
    pub fills: Option<Vec<PaintIn>>,
    /// Several strokes, bottom to top (at most 16; [] = none). Not with `stroke`.
    pub strokes: Option<Vec<StrokeIn>>,
    /// Layer opacity 0..=1 (the node and its children together).
    pub opacity: Option<f64>,
    pub blend_mode: Option<BlendModeIn>,
    pub name: Option<String>,
    pub visible: Option<bool>,
    pub locked: Option<bool>,
    pub text: Option<TextIn>,
    /// Link or detach shared styles (`list_styles`): {fill | stroke | text | effect: styleId, or
    /// null to detach}. Linking writes the style's value into the node.
    pub style: Option<crate::StyleRefsIn>,
    /// Frame only: auto layout, placing its children in a row or column in layer order (the
    /// back-most first). Only the fields given change; null removes it (layers stay where they are).
    #[serde(default, deserialize_with = "nullable")]
    #[schemars(with = "Option<crate::LayoutIo>")]
    pub layout: Option<Option<crate::LayoutIo>>,
    /// Sizing in auto layout: width / height fixed, hug (auto-layout frames, text) or fill
    /// (inside an auto-layout frame), min / max sizes, absolute.
    pub item: Option<crate::ItemIo>,
    /// Developer handoff: annotations and links (each list given replaces the node's), ready
    /// (top-level frames: mark ready as now, or clear).
    pub handoff: Option<crate::HandoffIn>,
    /// Prototype: the whole interactions list, overflow (frames), scroll (children of frames).
    pub prototype: Option<crate::ProtoIn>,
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

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "lowercase")]
pub enum ExportFormatIn {
    Png,
    Jpg,
    Svg,
    Pdf,
    /// Every page as a Penpot file (ids and scale are ignored).
    Penpot,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ExportParams {
    /// Nodes to export together (default: the whole document). PDF: one page per node.
    #[serde(default)]
    pub ids: Option<Vec<String>>,
    pub format: ExportFormatIn,
    /// 0.01..=8 (default 1); PNG/JPG reduced to fit 8192 px; SVG sets width/height; PDF is
    /// vector and ignores it.
    #[serde(default)]
    pub scale: Option<f64>,
    /// File path relative to the document's folder, ending in .png, .jpg, .svg, .pdf or .penpot to match format.
    pub path: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ImportSvgParams {
    /// A file inside the document's folder (relative path): .svg (at most 16 MB), or a design
    /// or drawing file rf reads (at most 128 MB).
    pub path: String,
    /// Container for the imported layers (default: the page).
    #[serde(default)]
    pub parent: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, JsonSchema)]
pub struct SvgImported {
    /// The new group (named after the file), then its direct children.
    pub ids: Vec<String>,
    /// Skipped features, e.g. "imported with 2 unsupported features: clip path (1), text (1)".
    #[serde(skip_serializing_if = "Option::is_none")]
    pub unsupported: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, JsonSchema)]
pub struct Exported {
    pub path: String,
    pub width: u32,
    pub height: u32,
    pub scale: f64,
    /// What the file leaves out (PDF: effects, unavailable fonts or images); absent when complete.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub warnings: Vec<String>,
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
    /// What the reply holds: "full" (default; every op's result), "ids" (one entry per op:
    /// its id, or list of ids, or per-copy lists for repeat) or "none" (op count and the
    /// bounds of everything changed). Use ids or none for big builds.
    pub reply: Option<crate::ReplyMode>,
    /// Fields merged into every create op that does not set them, e.g.
    /// {"fill":"#FFFFFF","text":{"font_size":14}} (text only for text nodes; objects merge
    /// one level deep). Not kind.
    pub defaults: Option<serde_json::Map<String, serde_json::Value>>,
}

#[derive(Debug, Clone, PartialEq, Serialize, JsonSchema)]
pub struct BatchOut {
    pub label: String,
    /// Each op's result, in order (reply "full" only).
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub results: Vec<serde_json::Value>,
    /// Reply "ids": one entry per op, in order.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub ids: Vec<serde_json::Value>,
    /// Reply "none": number of ops run.
    #[serde(skip_serializing_if = "is_zero")]
    pub ops: usize,
    /// Reply "none": bounds of everything the ops created or changed.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub bounds: Option<Bounds>,
}

fn is_zero(n: &usize) -> bool {
    *n == 0
}

// ---- view tools (live app only) ----

/// What the user is looking at: the visible world region and the zoom.
#[derive(Debug, Clone, PartialEq, Serialize, JsonSchema)]
pub struct ViewportOut {
    /// World region visible in the canvas (x/y = top-left corner).
    pub visible: Bounds,
    /// Screen pixels per world unit.
    pub zoom: f64,
    /// Canvas size in screen (logical) pixels.
    pub canvas_w: f64,
    pub canvas_h: f64,
}

/// `all` fits everything; an id list fits those nodes.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(untagged)]
pub enum FitIn {
    All(FitAll),
    Ids(Vec<String>),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "lowercase")]
pub enum FitAll {
    All,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct SetViewportParams {
    /// "all", or up to 500 ids to bring into view. Exclusive with x, y, zoom.
    #[serde(default)]
    pub fit: Option<FitIn>,
    /// World point to centre the view on.
    pub x: Option<f64>,
    pub y: Option<f64>,
    /// Screen pixels per world unit, 0.02..=256 (default: unchanged).
    pub zoom: Option<f64>,
}

// ---- pages ----

#[derive(Debug, Clone, PartialEq, Serialize, JsonSchema)]
pub struct PageOut {
    pub id: String,
    pub name: String,
    /// The page tools work on (in the app: the page the user sees).
    pub current: bool,
}

#[derive(Debug, Clone, PartialEq, Serialize, JsonSchema)]
pub struct PagesOut {
    pub pages: Vec<PageOut>,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct SetPageParams {
    /// A page id from list_pages.
    pub id: String,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct AddPageParams {
    /// 1..=200 characters; default "Page N".
    pub name: Option<String>,
}
