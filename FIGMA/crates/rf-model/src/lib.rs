//! Pure document data model: node tree, props, and outline geometry.

use kurbo::{Affine, BezPath, Ellipse, Point, RoundedRect, RoundedRectRadii, Shape, Size};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::f64::consts::{FRAC_PI_2, PI};
use std::fmt;

const PATH_TOLERANCE: f64 = 0.1;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
pub struct NodeId {
    pub session: u32,
    pub seq: u32,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum NodeKind {
    Frame,
    Image,
    Text,
    Group,
    RoundedRectangle,
    Instance,
    Symbol,
    Vector,
    Star,
    Line,
    Ellipse,
    RegularPolygon,
    /// A page: a direct child of the document root holding its own artboards and layers.
    /// Never selected, hit or exported as a node; its first solid fill is its background.
    Page,
    /// A section: a labelled, filled area directly on a page that holds frames and other
    /// layers (never another section). Like an artboard its interior is canvas, not a target;
    /// it never clips, and moving or resizing it leaves its contents' positions to the editor.
    Section,
}

/// Background of a page without a solid fill (the canvas colour).
pub const DEFAULT_PAGE_BACKGROUND: Color = Color { r: 30.0 / 255.0, g: 30.0 / 255.0, b: 32.0 / 255.0, a: 1.0 };
/// A document holds at most this many pages.
pub const MAX_PAGES: usize = 200;

/// Straight (non-premultiplied) alpha, each channel 0..=1.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct Color {
    pub r: f32,
    pub g: f32,
    pub b: f32,
    pub a: f32,
}

mod image;
pub use image::{
    base64_decode, base64_encode, decoded_total, ExportFormat, ExportSetting, ImageBlob, ImageError, ImageFormat, ImageId,
    ImageAdjust, ImagePaint, ImageScaleMode, MAX_DECODED_BYTES, MAX_EXPORT_SCALE, MAX_EXPORT_SETTINGS, MAX_IMAGE_BYTES, MAX_IMAGE_SIDE,
    MAX_SUFFIX_CHARS, MAX_TILE_SCALE, MIN_EXPORT_SCALE, MIN_TILE_SCALE,
};
mod paint;
pub use paint::{
    valid_opacity, BlendMode, Gradient, GradientStop, Paint, PaintKind, MAX_GRADIENT_STOPS, MAX_PAINTS,
    MIN_GRADIENT_STOPS,
};

mod effect;
pub use effect::{
    blur_reach, effects_bounds, valid_effects, Effect, EffectKind, MAX_EFFECTS, MAX_EFFECT_BLUR, MAX_EFFECT_OFFSET,
    MAX_EFFECT_SPREAD,
};

mod structure;
pub use structure::{Constraint, Constraints};

mod text_style;
pub use text_style::{MixedStyle, ResolvedStyle, RunStyle, StyleEdit, StyleRun, MAX_STYLE_RUNS};

// Wave 4: auto layout, styles, components, variables (see each module).
mod component;
mod layout;
mod pairs;
mod grid;
mod style;
mod variable;
pub use component::{
    bound_values, enclosing_mains, exposed_instances, in_instance, is_instance, main_reaches, outer_instance, owning_instance, prop_value, root_source,
    source_of, used_mains, valid_overrides, would_cycle, ComponentLink, ComponentProps, OverrideField, PropDef, PropValue, MAX_PROPS, MAX_PROP_NAME_CHARS,
    MAX_PROP_TEXT_CHARS,
};
pub use layout::{AutoLayout, CrossAlign, GridCell, LayoutDirection, LayoutItem, MainAlign, SizeMode, Track, MAX_FR, MAX_GRID_TRACKS, MAX_LAYOUT_LENGTH};
pub use grid::{GridAlign, valid_grids, GridKind, LayoutGrid, MAX_GRID_CELL, MAX_LAYOUT_GRIDS, MIN_GRID_CELL};
pub use style::{Style, StyleId, StyleKind, StyleRefs, StyleValue, TextStyleValue, MAX_STYLES, MAX_STYLE_NAME_CHARS};
pub use variable::{
    split_group, BindField, CollectionId, ImportValue, ImportVariable, Mode, ModeId, PaddingSide, VarKind, VarScope, VarValue, Variable,
    VariableCollection, VariableId, MAX_COLLECTIONS,
    MAX_MODES, MAX_VARIABLES, MAX_VARIABLE_NAME_CHARS,
};

// Wave 6: prototyping (interactions, scrolling, flows, presenter settings).
mod prototype;
pub use prototype::{
    Action as ProtoAction, Branch, Direction, Easing, Expr, Flow, Interaction, Overflow, OverlayPosition, OverlaySettings, PresentSettings, Proto, ScrollBehavior,
    Transition, TransitionKind, Trigger, MAX_ACTIONS, MAX_FLOWS, MAX_INTERACTIONS,
};
mod prototype_check;
pub use prototype_check::{
    action_count, valid_expr_text, valid_flow_name, valid_key, valid_transition, KEY_MODIFIERS, MAX_DELAY_MS, MAX_DURATION_MS, MAX_EXPR_CHARS,
    MAX_FLOW_DESCRIPTION_CHARS, MAX_FLOW_NAME_CHARS, MAX_PROTO_OFFSET,
};

// Wave 5: developer handoff (annotations, dev links, ready for handoff).
mod handoff;
mod library;
pub use library::{
    AssetKind, LibraryData, LibraryImport, LibraryLink, Published, Script, MAX_LIBRARY_IMPORTS, MAX_LIBRARY_LINKS, MAX_SCRIPTS,
    MAX_SCRIPT_BYTES, MAX_SCRIPT_NAME_CHARS,
};
pub use handoff::{
    can_mark_ready, fingerprint, handoff_status, valid_url, Annotation, DevLink, Handoff, HandoffStatus, CALLOUT_PROPERTIES, MAX_ANNOTATIONS,
    MAX_DEV_LINKS, MAX_LINK_TITLE_CHARS, MAX_NOTE_CHARS, MAX_URL_CHARS,
};

mod stroke;
pub use stroke::{
    effective_align, format_dashes, is_open_path, parse_dashes, stroke_contains, stroke_outline, stroke_parts,
    strokes_bounds, supports_sides, valid_dashes, ArrowHead, Stroke, StrokeAlign, StrokeCap, StrokeClip, StrokeJoin,
    StrokeParts, StrokeSides, DEFAULT_MITER_LIMIT, MAX_DASHES, MAX_MITER_LIMIT, MAX_STROKE_LENGTH, MIN_DASHES,
    MIN_MITER_LIMIT,
};

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub enum NodeProps {
    None,
    /// Corner radii: tl, tr, br, bl.
    RoundedRect { radii: [f64; 4] },
    Ellipse,
    /// An ellipse drawn as an arc, a pie or a donut: from `start` over `sweep` degrees
    /// (clockwise from the right-hand side, angles on the ellipse's unit circle), with
    /// `inner_ratio` of its radii cut out of the middle. See [`ellipse_props`].
    EllipseArc { start: f64, sweep: f64, inner_ratio: f64 },
    Star { points: u32, inner_ratio: f64 },
    RegularPolygon { sides: u32 },
    /// From (0,0) to (size.width, 0); direction comes from the node's transform.
    Line,
    /// In local coordinates.
    Vector { path: BezPath },
    /// Fill colour comes from the node's `fills`. The node's `size` is the layout box:
    /// width is the wrap width, height is derived from the laid-out text by the caller.
    Text(TextProps),
}

/// Inclusive font-size range accepted by the editor and on load.
pub const MIN_FONT_SIZE: f64 = 1.0;
pub const MAX_FONT_SIZE: f64 = 2000.0;
/// Maximum text content length in chars (Unicode scalar values).
pub const MAX_TEXT_CHARS: usize = 100_000;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
pub enum TextAlign {
    #[default]
    Left,
    Center,
    Right,
    /// Lines are stretched to the box width; the last line of a paragraph stays left.
    Justify,
}

/// Distance between baselines.
#[derive(Debug, Clone, Copy, PartialEq, Default, Serialize, Deserialize)]
pub enum LineHeight {
    /// The font's own line spacing.
    #[default]
    Auto,
    /// Percent of the font size (100 = the font size).
    Percent(f32),
    /// Absolute, in world units.
    Px(f32),
}

/// Case applied when the text is laid out; the stored content is unchanged.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
pub enum TextCase {
    #[default]
    Original,
    Upper,
    Lower,
    /// First letter of every word upper-case, the rest unchanged.
    Title,
}

/// Where the text sits in a box taller than the text (`TextAutoResize::Fixed`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
pub enum TextVerticalAlign {
    #[default]
    Top,
    Middle,
    Bottom,
}

/// How a text box follows its content.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
pub enum TextAutoResize {
    /// One line per paragraph; the box width and height fit the text.
    #[default]
    WidthAndHeight,
    /// Lines wrap at the box width; the height fits the text.
    Height,
    /// The box keeps its size; the text may overflow it or leave space (nothing is clipped).
    Fixed,
}

/// Inclusive line-height limits: `Px` in 0 (exclusive)..=`MAX_LINE_HEIGHT_PX`, `Percent` in
/// 0 (exclusive)..=`MAX_LINE_HEIGHT_PERCENT`.
pub const MAX_LINE_HEIGHT_PX: f32 = 1000.0;
pub const MAX_LINE_HEIGHT_PERCENT: f32 = 1000.0;
/// Letter spacing in -`MAX_SPACING`..=`MAX_SPACING`; paragraph spacing in 0..=`MAX_SPACING`.
pub const MAX_SPACING: f32 = 1000.0;

impl LineHeight {
    /// Finite, positive and within the limits above.
    pub fn is_valid(self) -> bool {
        match self {
            LineHeight::Auto => true,
            LineHeight::Percent(v) => v.is_finite() && v > 0.0 && v <= MAX_LINE_HEIGHT_PERCENT,
            LineHeight::Px(v) => v.is_finite() && v > 0.0 && v <= MAX_LINE_HEIGHT_PX,
        }
    }
}

/// Files written before auto-resize modes existed: wrap at the stored box width (looks the
/// same as before); rf-io re-infers the mode on load.
fn legacy_auto_resize() -> TextAutoResize {
    TextAutoResize::Height
}

/// Inclusive font-weight range (CSS numeric weights; 400 regular, 700 bold).
pub const MIN_FONT_WEIGHT: u16 = 100;
pub const MAX_FONT_WEIGHT: u16 = 900;
pub const DEFAULT_FONT_WEIGHT: u16 = 400;
/// Maximum font family name length in chars.
pub const MAX_FAMILY_CHARS: usize = 100;

fn default_font_weight() -> u16 {
    DEFAULT_FONT_WEIGHT
}

/// Plain, single-style text.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct TextProps {
    pub content: String,
    pub font_size: f64,
    pub align: TextAlign,
    /// Font family name; empty means the app's default family. Files written before this
    /// field existed load with the default.
    #[serde(default)]
    pub family: String,
    /// `MIN_FONT_WEIGHT..=MAX_FONT_WEIGHT`.
    #[serde(default = "default_font_weight")]
    pub weight: u16,
    #[serde(default)]
    pub italic: bool,
    #[serde(default)]
    pub line_height: LineHeight,
    /// Extra advance after every character, world units (negative tightens).
    #[serde(default)]
    pub letter_spacing: f32,
    /// Extra space between paragraphs (lines separated by `\n`), world units.
    #[serde(default)]
    pub paragraph_spacing: f32,
    #[serde(default)]
    pub case: TextCase,
    #[serde(default)]
    pub underline: bool,
    #[serde(default)]
    pub strikethrough: bool,
    #[serde(default)]
    pub vertical_align: TextVerticalAlign,
    /// Missing in older files: see `legacy_auto_resize`.
    #[serde(default = "legacy_auto_resize")]
    pub auto_resize: TextAutoResize,
    /// Mixed character styles (see `text_style`); none in older files (one style).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub runs: Vec<StyleRun>,
}

impl TextProps {
    /// Default family, regular weight, upright, left-aligned, auto line height, no spacing
    /// or decoration, original case, top-aligned, auto width and height.
    pub fn new(content: impl Into<String>, font_size: f64) -> Self {
        TextProps {
            content: content.into(),
            font_size,
            align: TextAlign::Left,
            family: String::new(),
            weight: DEFAULT_FONT_WEIGHT,
            italic: false,
            line_height: LineHeight::Auto,
            letter_spacing: 0.0,
            paragraph_spacing: 0.0,
            case: TextCase::Original,
            underline: false,
            strikethrough: false,
            vertical_align: TextVerticalAlign::Top,
            auto_resize: TextAutoResize::WidthAndHeight,
            runs: Vec::new(),
        }
    }

    /// Font size finite and within `MIN_FONT_SIZE..=MAX_FONT_SIZE`, content at most
    /// `MAX_TEXT_CHARS` chars, weight within `MIN_FONT_WEIGHT..=MAX_FONT_WEIGHT`, family at
    /// most `MAX_FAMILY_CHARS` chars, a valid line height, letter spacing within
    /// ±`MAX_SPACING`, paragraph spacing within 0..=`MAX_SPACING` and valid style runs
    /// (`runs_valid`). Empty content is valid.
    pub fn is_valid(&self) -> bool {
        self.font_size.is_finite()
            && (MIN_FONT_SIZE..=MAX_FONT_SIZE).contains(&self.font_size)
            && self.content.chars().count() <= MAX_TEXT_CHARS
            && (MIN_FONT_WEIGHT..=MAX_FONT_WEIGHT).contains(&self.weight)
            && self.family.chars().count() <= MAX_FAMILY_CHARS
            && self.line_height.is_valid()
            && self.letter_spacing.is_finite()
            && self.letter_spacing.abs() <= MAX_SPACING
            && self.paragraph_spacing.is_finite()
            && (0.0..=MAX_SPACING).contains(&self.paragraph_spacing)
            && self.runs_valid()
    }

    /// `content` in this text's case, as it is laid out.
    pub fn display_content(&self) -> std::borrow::Cow<'_, str> {
        use std::borrow::Cow;
        match self.case {
            TextCase::Original => Cow::Borrowed(&self.content),
            TextCase::Upper => Cow::Owned(self.content.to_uppercase()),
            TextCase::Lower => Cow::Owned(self.content.to_lowercase()),
            TextCase::Title => {
                let mut out = String::with_capacity(self.content.len());
                let mut start = true;
                for c in self.content.chars() {
                    if start && c.is_alphanumeric() {
                        out.extend(c.to_uppercase());
                    } else {
                        out.push(c);
                    }
                    start = c.is_whitespace();
                }
                Cow::Owned(out)
            }
        }
    }
}

/// Inclusive polygon side and star point counts accepted by the editor and on load.
pub const MIN_POINT_COUNT: u32 = 3;
pub const MAX_POINT_COUNT: u32 = 60;
/// Inclusive star inner-radius ratio range accepted by the editor and on load.
pub const MIN_STAR_RATIO: f64 = 0.05;
pub const MAX_STAR_RATIO: f64 = 0.95;
/// Inclusive ellipse arc ranges accepted by the editor and on load: start angle and sweep in
/// degrees, inner-radius ratio.
pub const MAX_ARC_START: f64 = 360.0;
pub const MAX_ARC_SWEEP: f64 = 360.0;
pub const MAX_ARC_RATIO: f64 = 1.0;

/// Start, sweep and inner ratio of an ellipse's props (`(0, 360, 0)` for a whole one);
/// `None` for other props.
pub fn ellipse_arc(props: &NodeProps) -> Option<(f64, f64, f64)> {
    match *props {
        NodeProps::Ellipse => Some((0.0, MAX_ARC_SWEEP, 0.0)),
        NodeProps::EllipseArc { start, sweep, inner_ratio } => Some((start, sweep, inner_ratio)),
        _ => None,
    }
}

/// The props of an ellipse with this arc, clamped to the accepted ranges (the start wraps
/// into 0..360): plain `Ellipse` for the whole ellipse at start 0, so files without arcs stay
/// as they were.
pub fn ellipse_props(start: f64, sweep: f64, inner_ratio: f64) -> NodeProps {
    let start = if start.is_finite() { start.rem_euclid(MAX_ARC_START) } else { 0.0 };
    let sweep = if sweep.is_finite() { sweep.clamp(0.0, MAX_ARC_SWEEP) } else { MAX_ARC_SWEEP };
    let inner_ratio = if inner_ratio.is_finite() { inner_ratio.clamp(0.0, MAX_ARC_RATIO) } else { 0.0 };
    if start == 0.0 && sweep == MAX_ARC_SWEEP && inner_ratio == 0.0 {
        NodeProps::Ellipse
    } else {
        NodeProps::EllipseArc { start, sweep, inner_ratio }
    }
}

/// True when an `EllipseArc`'s values are in the accepted ranges.
pub fn valid_ellipse_arc(start: f64, sweep: f64, inner_ratio: f64) -> bool {
    (-MAX_ARC_START..=MAX_ARC_START).contains(&start)
        && (0.0..=MAX_ARC_SWEEP).contains(&sweep)
        && (0.0..=MAX_ARC_RATIO).contains(&inner_ratio)
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Node {
    pub id: NodeId,
    pub kind: NodeKind,
    pub name: String,
    pub parent: Option<NodeId>,
    /// Z-order, back to front.
    pub children: Vec<NodeId>,
    /// Local to parent.
    pub transform: Affine,
    pub size: Size,
    pub props: NodeProps,
    /// Drawn bottom to top; at most `MAX_PAINTS`.
    pub fills: Vec<Paint>,
    /// Drawn bottom to top, above the fills; at most `MAX_PAINTS`.
    pub strokes: Vec<Stroke>,
    pub visible: bool,
    pub locked: bool,
    /// Layer opacity 0..=1, applied to the node and its children composited together.
    /// Files written before this field existed load with 1.
    #[serde(default = "paint::default_opacity", skip_serializing_if = "paint::is_default_opacity")]
    pub opacity: f32,
    /// How the node (with its children) blends with what is below it.
    #[serde(default, skip_serializing_if = "paint::is_normal")]
    pub blend_mode: BlendMode,
    /// Files to write when the node is exported. Files written before this field existed
    /// load with none.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub export_settings: Vec<ExportSetting>,
    /// Frames only: the layout grids (square cells, columns, rows) drawn over the frame while
    /// editing (never exported). Files written before this field existed load with none. Written
    /// as `layout_grid`: one square grid as the single object older files hold, else a list.
    #[serde(default, skip_serializing_if = "Vec::is_empty", rename = "layout_grid", with = "grid::one_or_many")]
    pub layout_grids: Vec<LayoutGrid>,
    /// Pages only: the page's ruler guides. Files written before pages existed load with none
    /// here (their document-wide guides go to the first page).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub guides: Vec<Guide>,
    /// Frames only: children are drawn and hit only inside the frame's (rounded) outline.
    /// New frames clip; frames in files written before this field existed do not (they
    /// look as they did).
    #[serde(default, skip_serializing_if = "structure::is_false")]
    pub clips_content: bool,
    /// How the node follows its parent frame's resize. Left and top when missing.
    #[serde(default, skip_serializing_if = "Constraints::is_default")]
    pub constraints: Constraints,
    /// Shadows and blurs, at most `MAX_EFFECTS`. Files written before this field existed
    /// load with none.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub effects: Vec<Effect>,
    /// Used as a mask: not drawn itself; its outline clips the siblings above it (later
    /// children of the same parent). Files written before this field existed load with false.
    #[serde(default, skip_serializing_if = "structure::is_false")]
    pub is_mask: bool,
    // ---- wave 4: every field below is absent from files when empty / default ----
    /// Frames only: auto layout of the children (`layout`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub layout: Option<AutoLayout>,
    /// How the node sizes itself inside an auto-layout parent (and an auto-layout frame's
    /// own hug / fixed sizing).
    #[serde(default, skip_serializing_if = "LayoutItem::is_default")]
    pub item: LayoutItem,
    /// The document styles the node's fills, strokes, text and effects are linked to.
    #[serde(default, skip_serializing_if = "StyleRefs::is_empty")]
    pub style_refs: StyleRefs,
    /// Frames only: a main component or an instance of one (`component`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub link: Option<ComponentLink>,
    /// Inside an instance: the node of the main component this node mirrors.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub origin: Option<NodeId>,
    /// Inside an instance (or on its root): what the user changed, sorted, no duplicates.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub overrides: Vec<OverrideField>,
    /// Properties bound to variables (`variable`), written as `[field, variable]` pairs.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty", with = "pairs")]
    pub bindings: BTreeMap<BindField, VariableId>,
    /// The mode this node (and its descendants, unless they set their own) uses for a
    /// collection; written as `[collection, mode]` pairs.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty", with = "pairs")]
    pub var_modes: BTreeMap<CollectionId, ModeId>,
    /// Developer handoff: annotations, dev links, ready mark (`handoff`). Absent when empty.
    #[serde(default, skip_serializing_if = "Handoff::is_empty")]
    pub handoff: Handoff,
    /// Prototyping: interactions, scrolling, and on pages flows and presenter settings
    /// (`prototype`). Absent when empty.
    #[serde(default, skip_serializing_if = "Proto::is_empty")]
    pub proto: Proto,
    /// Component properties: definitions on mains, bindings on their layers, values on
    /// instances (`component`). Absent when empty.
    #[serde(default, skip_serializing_if = "ComponentProps::is_empty")]
    pub comp: ComponentProps,
}

impl Node {
    /// Images used by the node's fills and strokes.
    pub fn image_refs(&self) -> impl Iterator<Item = &ImageId> {
        self.fills.iter().chain(self.strokes.iter().map(|s| &s.paint)).filter_map(|p| p.image().map(|i| &i.image))
    }

    /// A page's background: its first visible solid fill, else `DEFAULT_PAGE_BACKGROUND`.
    pub fn page_background(&self) -> Color {
        self.fills
            .iter()
            .find_map(|p| match p {
                Paint::Solid(c) => Some(*c),
                _ => None,
            })
            .unwrap_or(DEFAULT_PAGE_BACKGROUND)
    }

    /// True when the node uses any wave-4 reference: style refs, a component link or
    /// origin, or variable bindings and modes.
    pub fn has_refs(&self) -> bool {
        !self.style_refs.is_empty() || self.link.is_some() || self.origin.is_some() || !self.bindings.is_empty() || !self.var_modes.is_empty()
    }
}

/// Document-level data of wave 4: shared styles and variable collections. Replaced as a
/// whole by the editor's `SetDocData` undo op.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct DocData {
    /// Keyed by `Style::id`.
    pub styles: BTreeMap<StyleId, Style>,
    pub variables: Vec<VariableCollection>,
    /// Libraries published, linked and imported from (wave 11).
    pub library: LibraryData,
    /// Saved scripts of MCP tool calls (wave 11).
    pub scripts: Vec<Script>,
}

impl DocData {
    pub fn is_empty(&self) -> bool {
        self.styles.is_empty() && self.variables.is_empty()
    }

    pub fn style(&self, id: StyleId) -> Option<&Style> {
        self.styles.get(&id)
    }

    pub fn collection(&self, id: CollectionId) -> Option<&VariableCollection> {
        self.variables.iter().find(|c| c.id == id)
    }

    /// The variable and its collection.
    pub fn variable(&self, id: VariableId) -> Option<(&VariableCollection, &Variable)> {
        self.variables.iter().find_map(|c| c.variable(id).map(|v| (c, v)))
    }
}

/// Caller-supplied fields of a node; the document assigns id, parent and children.
#[derive(Debug, Clone, PartialEq)]
pub struct NewNode {
    pub kind: NodeKind,
    pub name: String,
    pub transform: Affine,
    pub size: Size,
    pub props: NodeProps,
    pub fills: Vec<Paint>,
    pub strokes: Vec<Stroke>,
}

impl NewNode {
    /// Identity transform, no paints, default props for the kind.
    pub fn new(kind: NodeKind, name: impl Into<String>, size: Size) -> Self {
        let props = match kind {
            NodeKind::RoundedRectangle => NodeProps::RoundedRect { radii: [0.0; 4] },
            NodeKind::Ellipse => NodeProps::Ellipse,
            NodeKind::Star => NodeProps::Star {
                points: 5,
                inner_ratio: 0.5,
            },
            NodeKind::RegularPolygon => NodeProps::RegularPolygon { sides: 3 },
            NodeKind::Line => NodeProps::Line,
            NodeKind::Vector => NodeProps::Vector {
                path: BezPath::new(),
            },
            NodeKind::Text => NodeProps::Text(TextProps::new("", 16.0)),
            NodeKind::Frame
            | NodeKind::Image
            | NodeKind::Group
            | NodeKind::Instance
            | NodeKind::Symbol
            | NodeKind::Page
            | NodeKind::Section => NodeProps::None,
        };
        NewNode {
            kind,
            name: name.into(),
            transform: Affine::IDENTITY,
            size,
            props,
            fills: Vec::new(),
            strokes: Vec::new(),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ModelError {
    UnknownNode,
    IndexOutOfBounds,
    WouldCreateCycle,
    CannotRemoveRoot,
}

impl fmt::Display for ModelError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            ModelError::UnknownNode => "unknown node",
            ModelError::IndexOutOfBounds => "child index out of bounds",
            ModelError::WouldCreateCycle => "operation would create a cycle",
            ModelError::CannotRemoveRoot => "the root node cannot be removed or moved",
        })
    }
}

impl std::error::Error for ModelError {}

/// Serialized form: a flat node list (JSON object keys must be strings).
#[derive(Serialize, Deserialize)]
struct DocumentRepr {
    root: NodeId,
    nodes: Vec<Node>,
    next_seq: u32,
    session: u32,
    /// Document-wide guides of files written before pages existed (they go to the first
    /// page on load); never written: guides are stored on their page.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    guides: Vec<Guide>,
    /// Only the images some node uses are written.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    images: BTreeMap<ImageId, ImageBlob>,
    /// Shared styles, by id.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    styles: Vec<Style>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    variables: Vec<VariableCollection>,
    #[serde(default, skip_serializing_if = "LibraryData::is_empty")]
    library: LibraryData,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    scripts: Vec<Script>,
}

impl From<Document> for DocumentRepr {
    fn from(d: Document) -> Self {
        let used: BTreeSet<&ImageId> = d.nodes.values().flat_map(Node::image_refs).collect();
        let images = d.images.iter().filter(|(id, _)| used.contains(id)).map(|(k, v)| (k.clone(), v.clone())).collect();
        let mut nodes: Vec<Node> = d.nodes.into_values().collect();
        nodes.sort_by_key(|n| n.id);
        DocumentRepr {
            root: d.root,
            nodes,
            next_seq: d.next_seq,
            session: d.session,
            guides: Vec::new(),
            images,
            styles: d.data.styles.into_values().collect(),
            variables: d.data.variables,
            library: d.data.library,
            scripts: d.data.scripts,
        }
    }
}

impl From<DocumentRepr> for Document {
    fn from(r: DocumentRepr) -> Self {
        let mut d = Document {
            root: r.root,
            nodes: r.nodes.into_iter().map(|n| (n.id, n)).collect(),
            next_seq: r.next_seq,
            session: r.session,
            images: r.images,
            // A repeated style id keeps the last one; rf-io rejects such files.
            data: DocData {
                styles: r.styles.into_iter().map(|s| (s.id, s)).collect(),
                variables: r.variables,
                library: r.library,
                scripts: r.scripts,
            },
        };
        d.migrate_to_pages(r.guides);
        d
    }
}

/// Which way a ruler guide runs.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum GuideAxis {
    /// A vertical line at x = `position` (dragged out of the left ruler).
    X,
    /// A horizontal line at y = `position` (dragged out of the top ruler).
    Y,
}

/// A user guide: an infinite line in world coordinates. Editing aid only: never exported.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct Guide {
    pub axis: GuideAxis,
    pub position: f64,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(from = "DocumentRepr", into = "DocumentRepr")]
pub struct Document {
    root: NodeId,
    nodes: HashMap<NodeId, Node>,
    next_seq: u32,
    session: u32,
    /// Content-addressed image blobs. Blobs no node uses stay in memory (undo may bring their
    /// nodes back) but are not written to files.
    images: BTreeMap<ImageId, ImageBlob>,
    /// Styles and variables (wave 4).
    data: DocData,
}

impl Document {
    /// Creates a document holding an invisible-geometry root Group with one empty page,
    /// "Page 1".
    pub fn new(session: u32) -> Self {
        let root = NodeId { session, seq: 0 };
        let mut node = Self::build(root, NewNode::new(NodeKind::Group, "root", Size::ZERO), None);
        node.locked = true;
        let mut nodes = HashMap::new();
        nodes.insert(root, node);
        let mut d = Document {
            root,
            nodes,
            next_seq: 1,
            session,
            images: BTreeMap::new(),
            data: DocData::default(),
        };
        d.migrate_to_pages(Vec::new());
        d
    }

    /// Documents written before pages existed: when no child of the root is a page, all of
    /// the root's children move (ids unchanged) into one new page "Page 1", which also gets
    /// `legacy_guides`. A root that already has a page child is left as it is (rf-io rejects
    /// a root that mixes pages and other nodes).
    fn migrate_to_pages(&mut self, legacy_guides: Vec<Guide>) {
        let Some(root) = self.nodes.get(&self.root) else { return };
        let kids = root.children.clone();
        if !kids.iter().any(|c| self.is_page(*c)) {
            let mut seq = self.next_seq;
            while self.nodes.contains_key(&NodeId { session: self.session, seq }) {
                seq = seq.wrapping_add(1);
            }
            let id = NodeId { session: self.session, seq };
            self.next_seq = self.next_seq.max(seq.saturating_add(1));
            let mut page = Self::build(id, NewNode::new(NodeKind::Page, "Page 1", Size::ZERO), Some(self.root));
            for c in &kids {
                if let Some(n) = self.nodes.get_mut(c) {
                    n.parent = Some(id);
                }
            }
            page.children = kids;
            self.nodes.insert(id, page);
            if let Some(r) = self.nodes.get_mut(&self.root) {
                r.children = vec![id];
            }
        }
        let first = self.first_page();
        if let Some(p) = self.nodes.get_mut(&first).filter(|n| n.kind == NodeKind::Page) {
            p.guides.extend(legacy_guides.into_iter().filter(|g| g.position.is_finite()));
        }
    }

    /// True when `id` is a page.
    pub fn is_page(&self, id: NodeId) -> bool {
        self.nodes.get(&id).is_some_and(|n| n.kind == NodeKind::Page)
    }

    /// The pages (the root's page children), in order.
    pub fn pages(&self) -> Vec<NodeId> {
        self.children(self.root).iter().copied().filter(|id| self.is_page(*id)).collect()
    }

    /// The first page; the root itself in a document without pages (never a valid one).
    pub fn first_page(&self) -> NodeId {
        self.children(self.root).iter().copied().find(|id| self.is_page(*id)).unwrap_or(self.root)
    }

    fn build(id: NodeId, n: NewNode, parent: Option<NodeId>) -> Node {
        Node {
            id,
            kind: n.kind,
            name: n.name,
            parent,
            children: Vec::new(),
            transform: n.transform,
            size: n.size,
            props: n.props,
            fills: n.fills,
            strokes: n.strokes,
            visible: true,
            locked: false,
            opacity: 1.0,
            blend_mode: BlendMode::Normal,
            export_settings: Vec::new(),
            layout_grids: Vec::new(),
            guides: Vec::new(),
            clips_content: n.kind == NodeKind::Frame,
            constraints: Constraints::default(),
            effects: Vec::new(),
            is_mask: false,
            layout: None,
            item: LayoutItem::default(),
            style_refs: StyleRefs::default(),
            link: None,
            origin: None,
            overrides: Vec::new(),
            bindings: BTreeMap::new(),
            var_modes: BTreeMap::new(),
            handoff: Handoff::default(),
            proto: Proto::default(),
            comp: ComponentProps::default(),
        }
    }

    /// A fresh id from the document's counter (the one new nodes use): for styles, variables,
    /// collections and modes, so they never collide with each other or with nodes.
    pub fn alloc_id(&mut self) -> NodeId {
        let id = NodeId { session: self.session, seq: self.next_seq };
        self.next_seq += 1;
        id
    }

    /// Styles and variable collections.
    pub fn data(&self) -> &DocData {
        &self.data
    }

    /// Changes here are not undoable by themselves: the editor records them with an op.
    pub fn data_mut(&mut self) -> &mut DocData {
        &mut self.data
    }

    /// The document's image blobs.
    pub fn images(&self) -> &BTreeMap<ImageId, ImageBlob> {
        &self.images
    }

    pub fn image(&self, id: &ImageId) -> Option<&ImageBlob> {
        self.images.get(id)
    }

    /// Stores `blob` under the hash of its bytes (an image already present is not stored
    /// twice) after `ImageBlob::check`; refuses a new image that would take the decoded total
    /// over `MAX_DECODED_BYTES`.
    pub fn add_image(&mut self, blob: ImageBlob) -> Result<ImageId, ImageError> {
        blob.check()?;
        let id = ImageId::of(&blob.bytes);
        if !self.images.contains_key(&id) {
            if decoded_total(&self.images) + blob.decoded_bytes() > MAX_DECODED_BYTES {
                return Err(ImageError::DocumentFull);
            }
            self.images.insert(id.clone(), blob);
        }
        Ok(id)
    }

    /// Drops the blobs no node uses.
    pub fn drop_unused_images(&mut self) {
        let used: BTreeSet<ImageId> = self.nodes.values().flat_map(Node::image_refs).cloned().collect();
        self.images.retain(|id, _| used.contains(id));
    }

    pub fn root(&self) -> NodeId {
        self.root
    }

    /// The first page's ruler guides, in the order they were added (see `page_guides`).
    pub fn guides(&self) -> &[Guide] {
        self.page_guides(self.first_page())
    }

    /// Replaces the first page's ruler guides (see `set_page_guides`).
    pub fn set_guides(&mut self, guides: Vec<Guide>) {
        self.set_page_guides(self.first_page(), guides);
    }

    /// Page `page`'s ruler guides; empty for anything that is not a page.
    pub fn page_guides(&self, page: NodeId) -> &[Guide] {
        self.nodes.get(&page).filter(|n| n.kind == NodeKind::Page).map_or(&[], |n| &n.guides)
    }

    /// Replaces page `page`'s ruler guides; guides at a non-finite position are dropped.
    /// False (nothing changed) when `page` is not a page.
    pub fn set_page_guides(&mut self, page: NodeId, guides: Vec<Guide>) -> bool {
        match self.nodes.get_mut(&page).filter(|n| n.kind == NodeKind::Page) {
            Some(n) => {
                n.guides = guides.into_iter().filter(|g| g.position.is_finite()).collect();
                true
            }
            None => false,
        }
    }

    pub fn get(&self, id: NodeId) -> Option<&Node> {
        self.nodes.get(&id)
    }

    pub fn get_mut(&mut self, id: NodeId) -> Option<&mut Node> {
        self.nodes.get_mut(&id)
    }

    /// Inserts `node` as child `index` of `parent` (index may equal the child count to append).
    pub fn insert(
        &mut self,
        parent: NodeId,
        index: usize,
        node: NewNode,
    ) -> Result<NodeId, ModelError> {
        let p = self.nodes.get(&parent).ok_or(ModelError::UnknownNode)?;
        if index > p.children.len() {
            return Err(ModelError::IndexOutOfBounds);
        }
        let id = NodeId {
            session: self.session,
            seq: self.next_seq,
        };
        self.next_seq += 1;
        self.nodes.insert(id, Self::build(id, node, Some(parent)));
        if let Some(p) = self.nodes.get_mut(&parent) {
            p.children.insert(index, id);
        }
        Ok(id)
    }

    /// Removes `id` and its whole subtree; returns the removed nodes (`id` first).
    pub fn remove(&mut self, id: NodeId) -> Result<Vec<Node>, ModelError> {
        if id == self.root {
            return Err(ModelError::CannotRemoveRoot);
        }
        let parent = self.nodes.get(&id).ok_or(ModelError::UnknownNode)?.parent;
        if let Some(p) = parent.and_then(|p| self.nodes.get_mut(&p)) {
            p.children.retain(|c| *c != id);
        }
        let mut removed = Vec::new();
        let mut stack = vec![id];
        while let Some(cur) = stack.pop() {
            if let Some(n) = self.nodes.remove(&cur) {
                stack.extend(n.children.iter().rev());
                removed.push(n);
            }
        }
        Ok(removed)
    }

    /// Re-inserts a subtree previously returned by [`Document::remove`] (subtree root first,
    /// ids, parent links and child order preserved) as child `index` of its original parent.
    /// Errors leave the document unchanged: no nodes or a missing parent (`UnknownNode`),
    /// `index` too large, a node id already present (`WouldCreateCycle`), or a subtree whose
    /// nodes do not all link only to nodes inside the subtree (`UnknownNode`).
    pub fn restore(&mut self, nodes: Vec<Node>, index: usize) -> Result<(), ModelError> {
        let top = nodes.first().ok_or(ModelError::UnknownNode)?;
        let top_id = top.id;
        let parent = top.parent.ok_or(ModelError::UnknownNode)?;
        let p = self.nodes.get(&parent).ok_or(ModelError::UnknownNode)?;
        if index > p.children.len() {
            return Err(ModelError::IndexOutOfBounds);
        }
        let ids: std::collections::HashSet<NodeId> = nodes.iter().map(|n| n.id).collect();
        if ids.len() != nodes.len() || ids.iter().any(|id| self.nodes.contains_key(id)) {
            return Err(ModelError::WouldCreateCycle);
        }
        let closed = nodes[1..]
            .iter()
            .all(|n| n.parent.is_some_and(|q| ids.contains(&q)))
            && nodes.iter().all(|n| n.children.iter().all(|c| ids.contains(c)));
        if !closed {
            return Err(ModelError::UnknownNode);
        }
        for n in nodes {
            self.nodes.insert(n.id, n);
        }
        if let Some(p) = self.nodes.get_mut(&parent) {
            p.children.insert(index, top_id);
        }
        Ok(())
    }

    /// Moves `id` under `new_parent`. `index` is the position among the new parent's
    /// children after `id` has been detached from them.
    pub fn reparent(
        &mut self,
        id: NodeId,
        new_parent: NodeId,
        index: usize,
    ) -> Result<(), ModelError> {
        let node = self.nodes.get(&id).ok_or(ModelError::UnknownNode)?;
        let target = self.nodes.get(&new_parent).ok_or(ModelError::UnknownNode)?;
        if id == self.root {
            return Err(ModelError::CannotRemoveRoot);
        }
        // Cycle: new_parent is id itself or inside id's subtree.
        let mut cur = Some(new_parent);
        while let Some(c) = cur {
            if c == id {
                return Err(ModelError::WouldCreateCycle);
            }
            cur = self.nodes.get(&c).and_then(|n| n.parent);
        }
        let old_parent = node.parent;
        let mut len = target.children.len();
        if old_parent == Some(new_parent) {
            len -= 1;
        }
        if index > len {
            return Err(ModelError::IndexOutOfBounds);
        }
        if let Some(p) = old_parent.and_then(|p| self.nodes.get_mut(&p)) {
            p.children.retain(|c| *c != id);
        }
        if let Some(p) = self.nodes.get_mut(&new_parent) {
            p.children.insert(index, id);
        }
        if let Some(n) = self.nodes.get_mut(&id) {
            n.parent = Some(new_parent);
        }
        Ok(())
    }

    /// Children of `id` back to front; empty for unknown ids.
    pub fn children(&self, id: NodeId) -> &[NodeId] {
        self.nodes.get(&id).map_or(&[], |n| &n.children)
    }

    pub fn len(&self) -> usize {
        self.nodes.len()
    }

    pub fn is_empty(&self) -> bool {
        self.nodes.is_empty()
    }
}

/// The node's outline in local coordinates. Used for both rendering and hit-testing.
pub fn local_path(node: &Node) -> BezPath {
    let w = node.size.width;
    let h = node.size.height;
    let rect = kurbo::Rect::new(0.0, 0.0, w, h);
    match &node.props {
        NodeProps::None | NodeProps::Text(_) => rect.to_path(PATH_TOLERANCE),
        NodeProps::RoundedRect { radii } => {
            let r = RoundedRectRadii::new(radii[0], radii[1], radii[2], radii[3]);
            RoundedRect::from_rect(rect, r).to_path(PATH_TOLERANCE)
        }
        NodeProps::Ellipse => {
            Ellipse::new((w / 2.0, h / 2.0), (w / 2.0, h / 2.0), 0.0).to_path(PATH_TOLERANCE)
        }
        NodeProps::EllipseArc { start, sweep, inner_ratio } => arc_path(w, h, *start, *sweep, *inner_ratio),
        NodeProps::Star {
            points,
            inner_ratio,
        } => {
            let n = (*points).max(3) as usize;
            let ratio = if inner_ratio.is_finite() {
                inner_ratio.clamp(0.0, 1.0)
            } else {
                0.5
            };
            polygon(w, h, 2 * n, |i| if i % 2 == 0 { 1.0 } else { ratio })
        }
        NodeProps::RegularPolygon { sides } => polygon(w, h, (*sides).max(3) as usize, |_| 1.0),
        NodeProps::Line => {
            let mut p = BezPath::new();
            p.move_to((0.0, 0.0));
            p.line_to((w, 0.0));
            p
        }
        NodeProps::Vector { path } => path.clone(),
    }
}

/// An ellipse arc's outline (see `NodeProps::EllipseArc`): a pie, or with an inner ratio a
/// donut segment; at a full sweep the ellipse, with the inner ellipse as a hole (wound the
/// other way, so the nonzero rule leaves it empty).
fn arc_path(w: f64, h: f64, start: f64, sweep: f64, inner_ratio: f64) -> BezPath {
    let c = Point::new(w / 2.0, h / 2.0);
    let r = kurbo::Vec2::new(w / 2.0, h / 2.0);
    let start = if start.is_finite() { start.to_radians() } else { 0.0 };
    let sweep = if sweep.is_finite() { sweep.clamp(0.0, MAX_ARC_SWEEP) } else { MAX_ARC_SWEEP };
    let ratio = if inner_ratio.is_finite() { inner_ratio.clamp(0.0, MAX_ARC_RATIO) } else { 0.0 };
    let at = |radii: kurbo::Vec2, a: f64| c + kurbo::Vec2::new(radii.x * a.cos(), radii.y * a.sin());
    let mut p = BezPath::new();
    if sweep >= MAX_ARC_SWEEP {
        p.extend(Ellipse::new(c, r, 0.0).path_elements(PATH_TOLERANCE));
        if ratio > 0.0 {
            p.extend(Ellipse::new(c, r * ratio, 0.0).to_path(PATH_TOLERANCE).reverse_subpaths());
        }
        return p;
    }
    let sweep = sweep.to_radians();
    p.move_to(at(r, start));
    p.extend(kurbo::Arc::new(c, r, start, sweep, 0.0).append_iter(PATH_TOLERANCE));
    if ratio > 0.0 {
        p.line_to(at(r * ratio, start + sweep));
        p.extend(kurbo::Arc::new(c, r * ratio, start + sweep, -sweep, 0.0).append_iter(PATH_TOLERANCE));
    } else {
        p.line_to(c);
    }
    p.close_path();
    p
}

/// Closed polygon with `n` vertices inscribed in the size's ellipse, first vertex at the top.
fn polygon(w: f64, h: f64, n: usize, radius: impl Fn(usize) -> f64) -> BezPath {
    let (cx, cy) = (w / 2.0, h / 2.0);
    let mut p = BezPath::new();
    for i in 0..n {
        let a = -FRAC_PI_2 + 2.0 * PI * i as f64 / n as f64;
        let r = radius(i);
        let pt = Point::new(cx + cx * r * a.cos(), cy + cy * r * a.sin());
        if i == 0 {
            p.move_to(pt);
        } else {
            p.line_to(pt);
        }
    }
    p.close_path();
    p
}

#[cfg(test)]
mod tests {
    use super::*;

    fn nn(name: &str) -> NewNode {
        NewNode::new(NodeKind::Frame, name, Size::new(10.0, 10.0))
    }

    fn doc3() -> (Document, NodeId, NodeId, NodeId) {
        let mut d = Document::new(1);
        let r = d.first_page();
        let a = d.insert(r, 0, nn("a")).unwrap();
        let b = d.insert(a, 0, nn("b")).unwrap();
        let c = d.insert(b, 0, nn("c")).unwrap();
        (d, a, b, c)
    }

    #[test]
    fn insert_errors_and_order() {
        let mut d = Document::new(1);
        let r = d.root();
        let ghost = NodeId { session: 9, seq: 9 };
        assert_eq!(d.insert(ghost, 0, nn("x")), Err(ModelError::UnknownNode));
        assert_eq!(d.insert(r, 2, nn("x")), Err(ModelError::IndexOutOfBounds));
        assert_eq!(d.len(), 2, "the root and its page");
        let a = d.insert(r, 0, nn("a")).unwrap();
        let b = d.insert(r, 0, nn("b")).unwrap();
        assert_eq!(d.children(r)[..2], [b, a]);
        assert_eq!(d.get(a).unwrap().parent, Some(r));
    }

    #[test]
    fn remove_subtree_leaves_no_dangling() {
        let (mut d, a, b, c) = doc3();
        let removed = d.remove(b).unwrap();
        let ids: Vec<_> = removed.iter().map(|n| n.id).collect();
        assert_eq!(ids, vec![b, c]);
        assert!(d.get(b).is_none() && d.get(c).is_none());
        assert!(d.children(a).is_empty());
        assert_eq!(d.len(), 3);
        assert_eq!(d.remove(b), Err(ModelError::UnknownNode));
        assert_eq!(d.remove(d.root()), Err(ModelError::CannotRemoveRoot));
        for id in [d.root(), d.first_page(), a] {
            for ch in d.children(id) {
                assert!(d.get(*ch).is_some());
            }
        }
    }

    #[test]
    fn reparent_cases() {
        let (mut d, a, b, c) = doc3();
        let r = d.first_page();
        assert_eq!(d.reparent(a, c, 0), Err(ModelError::WouldCreateCycle));
        assert_eq!(d.reparent(a, a, 0), Err(ModelError::WouldCreateCycle));
        assert_eq!(d.reparent(d.root(), a, 0), Err(ModelError::CannotRemoveRoot));
        let ghost = NodeId { session: 9, seq: 9 };
        assert_eq!(d.reparent(ghost, r, 0), Err(ModelError::UnknownNode));
        assert_eq!(d.reparent(c, ghost, 0), Err(ModelError::UnknownNode));
        assert_eq!(d.reparent(c, r, 5), Err(ModelError::IndexOutOfBounds));
        // failed ops changed nothing
        assert_eq!(d.get(c).unwrap().parent, Some(b));
        assert_eq!(d.children(b), &[c]);

        d.reparent(c, r, 1).unwrap();
        assert_eq!(d.children(r), &[a, c]);
        assert!(d.children(b).is_empty());
        assert_eq!(d.get(c).unwrap().parent, Some(r));

        // same-parent move: index is after detaching
        d.reparent(a, r, 1).unwrap();
        assert_eq!(d.children(r), &[c, a]);
        assert_eq!(d.reparent(a, r, 2), Err(ModelError::IndexOutOfBounds));
    }

    #[test]
    fn restore_round_trips_and_validates() {
        let (mut d, a, b, c) = doc3();
        let r = d.first_page();
        let extra = d.insert(r, 1, nn("x")).unwrap();
        let before = d.clone();
        let removed = d.remove(b).unwrap();
        assert!(d.get(c).is_none());
        let mut bad = d.clone();
        assert_eq!(bad.restore(vec![], 0), Err(ModelError::UnknownNode));
        assert_eq!(bad.restore(removed.clone(), 5), Err(ModelError::IndexOutOfBounds));
        assert_eq!(bad.restore(vec![removed[1].clone()], 0), Err(ModelError::UnknownNode));
        assert_eq!(bad.restore(vec![removed[0].clone()], 0), Err(ModelError::UnknownNode));
        assert_eq!(bad, d); // failed restores changed nothing
        d.restore(removed.clone(), 0).unwrap();
        assert_eq!(d, before);
        assert_eq!(d.restore(removed, 0), Err(ModelError::WouldCreateCycle));
        assert_eq!(d.children(a), &[b]);
        assert_eq!(d.children(r), &[a, extra]);
    }

    #[test]
    fn local_paths() {
        // A line is horizontal in local space; any height is ignored.
        let mut n = NewNode::new(NodeKind::Line, "l", Size::new(4.0, 2.0));
        let d = &mut Document::new(1);
        let id = d.insert(d.root(), 0, n.clone()).unwrap();
        let bb = local_path(d.get(id).unwrap()).bounding_box();
        assert_eq!((bb.x0, bb.y0, bb.x1, bb.y1), (0.0, 0.0, 4.0, 0.0));
        n.kind = NodeKind::Star;
        n.props = NodeProps::Star {
            points: 5,
            inner_ratio: 0.5,
        };
        let id = d.insert(d.root(), 0, n).unwrap();
        let p = local_path(d.get(id).unwrap());
        assert_eq!(p.elements().len(), 11); // 10 vertices + close
    }

    #[test]
    fn ellipse_arcs() {
        let mut n = NewNode::new(NodeKind::Ellipse, "e", Size::new(20.0, 10.0));
        let d = &mut Document::new(1);
        let mut path = |props: NodeProps| {
            n.props = props;
            let id = d.insert(d.root(), 0, n.clone()).unwrap();
            local_path(d.get(id).unwrap())
        };
        // A quarter pie from 3 o'clock down to 6 o'clock (y points down).
        let pie = path(ellipse_props(0.0, 90.0, 0.0));
        assert!(pie.contains(Point::new(14.0, 7.0)) && !pie.contains(Point::new(6.0, 7.0)) && !pie.contains(Point::new(14.0, 3.0)));
        let bb = pie.bounding_box();
        assert!((bb.x0 - 10.0).abs() < 1e-6 && (bb.y0 - 5.0).abs() < 1e-6 && (bb.x1 - 20.0).abs() < 1e-6 && (bb.y1 - 10.0).abs() < 1e-6, "{bb:?}");
        // Started at 180°: the lower-left quarter.
        let pie = path(ellipse_props(180.0, 90.0, 0.0));
        assert!(pie.contains(Point::new(6.0, 3.0)) && !pie.contains(Point::new(6.0, 7.0)));
        // A donut: the middle is empty, the ring filled.
        let donut = path(ellipse_props(0.0, 360.0, 0.5));
        assert!(!donut.contains(Point::new(10.0, 5.0)) && donut.contains(Point::new(17.5, 5.0)));
        // A half donut segment.
        let seg = path(ellipse_props(0.0, 180.0, 0.5));
        assert!(seg.contains(Point::new(10.0, 8.5)) && !seg.contains(Point::new(10.0, 5.5)) && !seg.contains(Point::new(10.0, 1.5)));
        // The whole ellipse at start 0 is plain `Ellipse`; values are clamped and wrapped.
        assert_eq!(ellipse_props(0.0, 400.0, -1.0), NodeProps::Ellipse);
        assert_eq!(ellipse_props(-90.0, 90.0, 2.0), NodeProps::EllipseArc { start: 270.0, sweep: 90.0, inner_ratio: 1.0 });
        assert_eq!(ellipse_arc(&NodeProps::Ellipse), Some((0.0, 360.0, 0.0)));
        assert!(valid_ellipse_arc(-90.0, 90.0, 0.5) && !valid_ellipse_arc(0.0, 361.0, 0.0) && !valid_ellipse_arc(0.0, 90.0, f64::NAN));
    }

    #[test]
    fn json_round_trip() {
        let (mut d, a, _b, c) = doc3();
        d.get_mut(a).unwrap().transform = Affine::translate((3.0, 4.0));
        d.get_mut(c).unwrap().fills.push(Paint::Solid(Color {
            r: 1.0,
            g: 0.5,
            b: 0.0,
            a: 1.0,
        }));
        let mut v = NewNode::new(NodeKind::Vector, "v", Size::new(5.0, 5.0));
        let mut path = BezPath::new();
        path.move_to((0.0, 0.0));
        path.line_to((5.0, 5.0));
        v.props = NodeProps::Vector { path };
        d.insert(a, 1, v).unwrap();
        let mut l = NewNode::new(NodeKind::Line, "l", Size::new(50.0, 0.0));
        l.transform = Affine::translate((7.0, 8.0)) * Affine::rotate(-2.5);
        d.insert(a, 2, l).unwrap();
        let mut t = NewNode::new(NodeKind::Text, "t", Size::new(120.0, 40.0));
        t.props = NodeProps::Text(TextProps {
            content: "Hello\nworld \u{e9}\u{1F600}".into(),
            font_size: 24.5,
            align: TextAlign::Center,
            family: "Playfair Display".into(),
            weight: 700,
            italic: true,
            line_height: LineHeight::Percent(140.0),
            letter_spacing: -0.5,
            paragraph_spacing: 8.0,
            case: TextCase::Title,
            underline: true,
            strikethrough: true,
            vertical_align: TextVerticalAlign::Bottom,
            auto_resize: TextAutoResize::Fixed,
            runs: vec![StyleRun { start: 0, end: 5, style: RunStyle { weight: Some(400), ..Default::default() } }],
        });
        t.fills.push(Paint::Solid(Color { r: 0.0, g: 0.0, b: 0.0, a: 1.0 }));
        let t = d.insert(a, 3, t).unwrap();
        let json = serde_json::to_string(&d).unwrap();
        let back: Document = serde_json::from_str(&json).unwrap();
        assert_eq!(back, d);
        assert!(matches!(&back.get(t).unwrap().props, NodeProps::Text(p) if p.align == TextAlign::Center));
    }

    #[test]
    fn node_without_appearance_fields_loads_with_defaults_and_writes_none() {
        let old = r#"{"id":{"session":1,"seq":1},"kind":"RoundedRectangle","name":"r","parent":null,
            "children":[],"transform":[1.0,0.0,0.0,1.0,0.0,0.0],"size":{"width":10.0,"height":10.0},
            "props":{"RoundedRect":{"radii":[0.0,0.0,0.0,0.0]}},
            "fills":[{"Solid":{"r":1.0,"g":0.0,"b":0.0,"a":1.0}}],
            "strokes":[{"paint":{"Solid":{"r":0.0,"g":0.0,"b":0.0,"a":1.0}},"width":2.0}],
            "visible":true,"locked":false}"#;
        let n: Node = serde_json::from_str(old).unwrap();
        assert_eq!((n.opacity, n.blend_mode), (1.0, BlendMode::Normal));
        let json = serde_json::to_string(&n).unwrap();
        assert!(!json.contains("opacity") && !json.contains("blend_mode") && !json.contains("Styled"), "{json}");
        let n2 = Node { opacity: 0.5, blend_mode: BlendMode::Multiply, ..n };
        let back: Node = serde_json::from_str(&serde_json::to_string(&n2).unwrap()).unwrap();
        assert_eq!(back, n2);
    }

    #[test]
    fn text_props_without_font_fields_deserialize_with_defaults() {
        let p: TextProps = serde_json::from_str(r#"{"content":"a","font_size":12.0,"align":"Right"}"#).unwrap();
        // Older files have no auto-resize mode: wrap at the stored width (rf-io re-infers it).
        let want = TextProps { align: TextAlign::Right, auto_resize: TextAutoResize::Height, ..TextProps::new("a", 12.0) };
        assert_eq!(p, want);
        let d = TextProps::new("a", 12.0);
        assert_eq!(
            (d.line_height, d.letter_spacing, d.paragraph_spacing, d.case, d.underline, d.strikethrough),
            (LineHeight::Auto, 0.0, 0.0, TextCase::Original, false, false)
        );
        assert_eq!((d.vertical_align, d.auto_resize), (TextVerticalAlign::Top, TextAutoResize::WidthAndHeight));
    }

    #[test]
    fn text_case_is_applied_for_display_only() {
        let mut p = TextProps::new("hello wORLD (x) straße", 12.0);
        assert_eq!(p.display_content(), "hello wORLD (x) straße");
        p.case = TextCase::Upper;
        assert_eq!(p.display_content(), "HELLO WORLD (X) STRASSE");
        p.case = TextCase::Lower;
        assert_eq!(p.display_content(), "hello world (x) straße");
        p.case = TextCase::Title;
        assert_eq!(p.display_content(), "Hello WORLD (x) Straße");
        assert_eq!(p.content, "hello wORLD (x) straße");
    }

    #[test]
    fn text_spacing_and_line_height_limits() {
        let base = TextProps::new("x", 12.0);
        let ok = |f: &dyn Fn(&mut TextProps)| {
            let mut p = base.clone();
            f(&mut p);
            p.is_valid()
        };
        for (lh, valid) in [
            (LineHeight::Auto, true),
            (LineHeight::Px(1000.0), true),
            (LineHeight::Px(1000.5), false),
            (LineHeight::Px(0.0), false),
            (LineHeight::Px(-1.0), false),
            (LineHeight::Percent(1000.0), true),
            (LineHeight::Percent(1001.0), false),
            (LineHeight::Percent(f32::NAN), false),
        ] {
            assert_eq!(ok(&|p| p.line_height = lh), valid, "{lh:?}");
        }
        for (v, valid) in [(-1000.0, true), (1000.0, true), (-1000.5, false), (1001.0, false), (f32::INFINITY, false)] {
            assert_eq!(ok(&|p| p.letter_spacing = v), valid, "letter {v}");
        }
        for (v, valid) in [(0.0, true), (1000.0, true), (-0.5, false), (1001.0, false), (f32::NAN, false)] {
            assert_eq!(ok(&|p| p.paragraph_spacing = v), valid, "paragraph {v}");
        }
    }

    #[test]
    fn text_props_validity_and_box_path() {
        assert!(TextProps::new("", 1.0).is_valid());
        assert!(TextProps::new("x", 2000.0).is_valid());
        for fs in [0.5, 2000.5, f64::NAN, f64::INFINITY] {
            assert!(!TextProps::new("x", fs).is_valid(), "{fs}");
        }
        assert!(TextProps::new("\u{e9}".repeat(MAX_TEXT_CHARS), 12.0).is_valid()); // chars, not bytes
        assert!(!TextProps::new("a".repeat(MAX_TEXT_CHARS + 1), 12.0).is_valid());
        let base = TextProps::new("x", 12.0);
        assert_eq!((base.family.as_str(), base.weight, base.italic), ("", 400, false));
        for (w, ok) in [(99, false), (100, true), (900, true), (901, false), (0, false)] {
            assert_eq!(TextProps { weight: w, ..base.clone() }.is_valid(), ok, "{w}");
        }
        let fam = |n: usize| TextProps { family: "\u{e9}".repeat(n), ..base.clone() };
        assert!(fam(MAX_FAMILY_CHARS).is_valid() && !fam(MAX_FAMILY_CHARS + 1).is_valid());
        let mut d = Document::new(1);
        let n = NewNode::new(NodeKind::Text, "t", Size::new(30.0, 12.0));
        assert!(matches!(n.props, NodeProps::Text(_)));
        let id = d.insert(d.root(), 0, n).unwrap();
        let bb = local_path(d.get(id).unwrap()).bounding_box();
        assert_eq!((bb.x0, bb.y0, bb.x1, bb.y1), (0.0, 0.0, 30.0, 12.0));
    }

    #[test]
    fn guides_round_trip_and_old_documents_have_none() {
        let mut d = Document::new(1);
        assert!(d.guides().is_empty());
        let plain = serde_json::to_string(&d).unwrap();
        assert!(!plain.contains("guides"), "no guides: the file is unchanged");
        d.set_guides(vec![
            Guide { axis: GuideAxis::X, position: 12.5 },
            Guide { axis: GuideAxis::Y, position: -3.0 },
            Guide { axis: GuideAxis::Y, position: f64::NAN },
        ]);
        assert_eq!(d.guides().len(), 2, "a non-finite guide is dropped");
        let back: Document = serde_json::from_str(&serde_json::to_string(&d).unwrap()).unwrap();
        assert_eq!(back, d);
        assert_eq!(back.guides()[1], Guide { axis: GuideAxis::Y, position: -3.0 });
        // A document written before guides existed.
        let old: Document = serde_json::from_str(&plain).unwrap();
        assert!(old.guides().is_empty());
    }

    /// A document as files stored it before pages: nodes straight under the root and
    /// document-wide guides.
    fn pre_pages_json() -> String {
        let mut d = Document::new(3);
        let page = d.first_page();
        let a = d.insert(page, 0, nn("a")).unwrap();
        d.insert(a, 0, nn("b")).unwrap();
        d.insert(page, 1, nn("c")).unwrap();
        let mut v = serde_json::to_value(&d).unwrap();
        let nodes = v["nodes"].as_array_mut().unwrap();
        let page_json = serde_json::to_value(page).unwrap();
        let root_json = serde_json::to_value(d.root()).unwrap();
        nodes.retain(|n| n["id"] != page_json);
        for n in nodes.iter_mut() {
            if n["parent"] == page_json {
                n["parent"] = root_json.clone();
            }
            if n["id"] == root_json {
                n["children"] = serde_json::to_value(d.children(page)).unwrap();
            }
        }
        v["guides"] = serde_json::json!([{"axis": "X", "position": 5.0}]);
        v.to_string()
    }

    #[test]
    fn documents_without_pages_are_wrapped_in_one_page_keeping_ids() {
        let json = pre_pages_json();
        let raw: serde_json::Value = serde_json::from_str(&json).unwrap();
        let old_ids: Vec<NodeId> = raw["nodes"].as_array().unwrap().iter().map(|n| serde_json::from_value(n["id"].clone()).unwrap()).collect();
        let d: Document = serde_json::from_str(&json).unwrap();
        assert_eq!(d.pages().len(), 1);
        let page = d.first_page();
        assert!(!old_ids.contains(&page), "a fresh id");
        assert_eq!(d.get(page).unwrap().name, "Page 1");
        assert_eq!(d.children(d.root()), &[page]);
        for id in &old_ids {
            assert!(d.get(*id).is_some(), "{id:?} kept");
        }
        let names: Vec<&str> = d.children(page).iter().map(|id| d.get(*id).unwrap().name.as_str()).collect();
        assert_eq!(names, ["a", "c"]);
        assert!(d.children(page).iter().all(|c| d.get(*c).unwrap().parent == Some(page)));
        assert_eq!(d.page_guides(page), &[Guide { axis: GuideAxis::X, position: 5.0 }], "guides move to the first page");
        // Saved again: the new shape, no document-wide guides; it round-trips unchanged.
        let again = serde_json::to_string(&d).unwrap();
        let v: serde_json::Value = serde_json::from_str(&again).unwrap();
        assert!(v.get("guides").is_none());
        let back: Document = serde_json::from_str(&again).unwrap();
        assert_eq!(back, d);
        // An empty old document gets one empty page.
        let empty = r#"{"root":{"session":1,"seq":0},"nodes":[{"id":{"session":1,"seq":0},"kind":"Group","name":"root",
            "parent":null,"children":[],"transform":[1.0,0.0,0.0,1.0,0.0,0.0],"size":{"width":0.0,"height":0.0},
            "props":"None","fills":[],"strokes":[],"visible":true,"locked":true}],"next_seq":1,"session":1}"#;
        let e: Document = serde_json::from_str(empty).unwrap();
        assert_eq!((e.pages().len(), e.len()), (1, 2));
    }

    #[test]
    fn wave4_fields_are_absent_by_default_and_round_trip() {
        let (mut d, a, b, _c) = doc3();
        let plain = serde_json::to_string(&d).unwrap();
        for key in ["layout", "item", "style_refs", "link", "origin", "overrides", "bindings", "var_modes", "styles", "variables"] {
            assert!(!plain.contains(&format!("\"{key}\"")), "{key} written for a document without it");
        }
        let next = d.alloc_id();
        let after = d.alloc_id();
        assert_eq!(after.seq, next.seq + 1);
        let fresh = d.insert(a, 0, nn("x")).unwrap();
        assert_eq!(fresh.seq, after.seq + 1, "nodes and other ids share one counter");
        let (sid, cid, mid, vid) = (StyleId(d.alloc_id()), CollectionId(d.alloc_id()), ModeId(d.alloc_id()), VariableId(d.alloc_id()));
        let red = Paint::Solid(Color { r: 1.0, g: 0.0, b: 0.0, a: 1.0 });
        d.data_mut().styles.insert(sid, Style { id: sid, name: "Red".into(), value: StyleValue::Paint(vec![red]), bindings: Default::default() });
        d.data_mut().variables.push(VariableCollection {
            id: cid,
            name: "Sizes".into(),
            modes: vec![Mode { id: mid, name: "Default".into() }],
            variables: vec![Variable { id: vid, name: "gap".into(), kind: VarKind::Number, values: [(mid, VarValue::Number(8.0))].into(), aliases: Default::default(), scopes: Vec::new() }],
        });
        let n = d.get_mut(a).unwrap();
        n.layout = Some(AutoLayout { gap: 8.0, ..Default::default() });
        n.link = Some(ComponentLink::Main);
        n.bindings.insert(BindField::Gap, vid);
        n.var_modes.insert(cid, mid);
        n.style_refs.fill = Some(sid);
        let m = d.get_mut(b).unwrap();
        m.item = LayoutItem { size_h: SizeMode::Fill, ..Default::default() };
        m.origin = Some(a);
        m.overrides = vec![OverrideField::Fills, OverrideField::Size];
        assert!(d.get(a).unwrap().has_refs() && d.get(b).unwrap().has_refs() && !d.get(fresh).unwrap().has_refs());
        let json = serde_json::to_string(&d).unwrap();
        let back: Document = serde_json::from_str(&json).unwrap();
        assert_eq!(back, d);
        assert_eq!(back.data().variable(vid).map(|(c, v)| (c.id, v.name.as_str())), Some((cid, "gap")));
        assert_eq!(back.data().style(sid).map(|s| s.value.kind()), Some(StyleKind::Paint));
        assert!(back.data().collection(cid).is_some() && !back.data().is_empty());
    }

    #[test]
    fn pages_round_trip_with_their_guides_and_backgrounds() {
        let mut d = Document::new(1);
        let p1 = d.first_page();
        let mut page = NewNode::new(NodeKind::Page, "Second", Size::ZERO);
        page.fills.push(Paint::Solid(Color { r: 1.0, g: 1.0, b: 1.0, a: 1.0 }));
        let p2 = d.insert(d.root(), 1, page).unwrap();
        d.insert(p2, 0, nn("x")).unwrap();
        assert!(d.set_page_guides(p2, vec![Guide { axis: GuideAxis::Y, position: 1.0 }]));
        assert!(!d.set_page_guides(d.root(), Vec::new()), "only pages hold guides");
        assert_eq!(d.pages(), vec![p1, p2]);
        assert!(d.guides().is_empty(), "the first page's");
        assert_eq!(d.get(p1).unwrap().page_background(), DEFAULT_PAGE_BACKGROUND);
        assert_eq!(d.get(p2).unwrap().page_background(), Color { r: 1.0, g: 1.0, b: 1.0, a: 1.0 });
        let back: Document = serde_json::from_str(&serde_json::to_string(&d).unwrap()).unwrap();
        assert_eq!(back, d);
        assert_eq!(back.page_guides(p2).len(), 1);
    }
}
