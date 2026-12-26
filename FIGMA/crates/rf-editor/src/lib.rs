//! Editing layer: selection, interactive drags, one-shot commands and undo/redo.
//!
//! While a drag or a text-edit session is in progress every other mutating call (selection,
//! commands, undo/redo, starting the other kind of session) is ignored, so it always finishes
//! against the state it started from.
//!
//! Text: the editor cannot measure text (rf-render does that; the editor does not depend on
//! it), so every text call takes the laid-out box size from the caller. Resizing a text node
//! by its handles changes its box, never its glyphs (unless it is rotated or skewed, then it
//! is transform-scaled like other nodes): a side handle sets the wrap width (an auto-width
//! box switches to auto height), a top or bottom handle of a lone box sets its height too
//! (fixed size). The caller re-measures auto-height boxes and calls
//! [`Editor::fit_text_height`] after each `update_drag`, which folds into the drag's undo step.
//! The settle pass (wave 4: auto layout, styles, variables) measures text itself with the
//! measurer the caller installs (`Editor::set_text_measure`).
//!
//! Every committed edit passes through `settle` (see that module) before its undo step is
//! recorded.

use std::sync::Arc;

use kurbo::{Affine, Point, Rect, Size, Vec2};
use rf_model::{
    BlendMode, Guide, LayoutGrid, Color, Document, NewNode, Node, NodeId, NodeKind, NodeProps, Paint, Stroke, TextAutoResize, TextProps, MAX_POINT_COUNT,
    MAX_STAR_RATIO, MIN_POINT_COUNT, MIN_STAR_RATIO,
};
use rf_scene::{draw_order_in, hit_test_in, is_artboard, is_page_or_root, node_bounds, world_bounds, world_transform};

mod arrange;
mod effects;
mod layout;
pub use layout::lay_out_tree;
mod pages;
mod import_pages;
mod refs;
mod restore;
mod sections;
mod settle;
mod structure;
mod styles;
mod text_edit;
pub use styles::{check_style_name, value_of, StyleError, StyleSlot};
mod variables;
pub use variables::{default_value as default_variable_value, mode_of, VariableError};
mod components;
pub use components::ComponentError;
mod component_props;
pub use component_props::{binding_main, variant_for, variant_options, variant_properties, variant_props};
pub use text_edit::TextSel;
pub use arrange::{AlignMode, Axis, GroupError, ZOrder};
mod boolean;
mod mask;
mod pen;
mod vector_edit;
mod handoff;
mod library;
pub use library::{asset_hash, library_assets, library_id, AssetChange, LibraryAsset, LibraryError};
mod remote;
pub use remote::Touched;
mod prototype;
pub use prototype::{
    change_to_targets, check_interactions, connection_to, destinations, in_scrolling_frame, is_screen, set_destination, variant_set, walk_actions, ExprCheck, ProtoError,
};
pub use boolean::{boolean_path, BoolOp, ShapeError};
pub use pen::{Pen, PenPress};
pub use vector_edit::{Anchor, Part, PointRef, SegmentHit, SubPath, VectorPath};

const MIN_SIZE: f64 = 1.0;
const EPS: f64 = 1e-9;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Handle {
    TopLeft,
    Top,
    TopRight,
    Right,
    BottomRight,
    Bottom,
    BottomLeft,
    Left,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ShapeKind {
    Rectangle,
    Ellipse,
    Line,
    /// A regular polygon (3 sides) inscribed in the box.
    Polygon,
    /// A 5-point star inscribed in the box.
    Star,
}

/// The eight handles of a selection box, in clockwise order from the top-left corner.
pub fn handle_positions(bounds: Rect) -> [(Handle, Point); 8] {
    let (x0, y0, x1, y1) = (bounds.x0, bounds.y0, bounds.x1, bounds.y1);
    let (mx, my) = ((x0 + x1) / 2.0, (y0 + y1) / 2.0);
    [
        (Handle::TopLeft, Point::new(x0, y0)),
        (Handle::Top, Point::new(mx, y0)),
        (Handle::TopRight, Point::new(x1, y0)),
        (Handle::Right, Point::new(x1, my)),
        (Handle::BottomRight, Point::new(x1, y1)),
        (Handle::Bottom, Point::new(mx, y1)),
        (Handle::BottomLeft, Point::new(x0, y1)),
        (Handle::Left, Point::new(x0, my)),
    ]
}

/// The handle closest to `world` within `tolerance` (world units), if any.
pub fn handle_at(bounds: Rect, world: Point, tolerance: f64) -> Option<Handle> {
    let tol = if tolerance.is_finite() { tolerance.max(0.0) } else { 0.0 };
    handle_positions(bounds)
        .into_iter()
        .map(|(h, p)| (h, (p - world).hypot()))
        .filter(|(_, d)| *d <= tol)
        .min_by(|a, b| a.1.total_cmp(&b.1))
        .map(|(h, _)| h)
}

type Geometry = (Affine, Size);
type PaintState = (Vec<Paint>, Vec<Stroke>);
/// (opacity, blend mode)
type Layer = (f32, BlendMode);
type TextState = (TextProps, Size);
/// (visible, locked)
type Flags = (bool, bool);

/// Lays out `props` and returns its box: wrapped at `Some(width)` (that width and the
/// laid-out height), or unwrapped with `None` (the natural width and height). The app and
/// the MCP layer install `rf_render::measure_text`; tests install a fake.
pub type TextMeasure = Arc<dyn Fn(&TextProps, Option<f64>) -> Size + Send + Sync>;

enum Op {
    SetGeometry { node: NodeId, old: Geometry, new: Geometry },
    SetPaint { node: NodeId, old: PaintState, new: PaintState },
    SetLayer { node: NodeId, old: Layer, new: Layer },
    SetText { node: NodeId, old: TextState, new: TextState },
    SetProps { node: NodeId, old: NodeProps, new: NodeProps },
    SetFlags { node: NodeId, old: Flags, new: Flags },
    SetName { node: NodeId, old: String, new: String },
    SetExport { node: NodeId, old: Vec<rf_model::ExportSetting>, new: Vec<rf_model::ExportSetting> },
    /// `nodes` is a whole subtree (root first) as returned by `Document::remove`.
    Insert { nodes: Vec<Node>, index: usize },
    Remove { nodes: Vec<Node>, index: usize },
    /// A page's ruler guides.
    SetGuides { page: NodeId, old: Vec<Guide>, new: Vec<Guide> },
    SetGrid { node: NodeId, old: Vec<LayoutGrid>, new: Vec<LayoutGrid> },
    SetEffects { node: NodeId, old: Vec<rf_model::Effect>, new: Vec<rf_model::Effect> },
    /// Clip content and constraints.
    SetStructure { node: NodeId, old: structure::Structure, new: structure::Structure },
    /// Every field of a node except its id, parent and children (wave 4: styles, variables,
    /// instance sync and the reference fields).
    SetNode { old: Box<Node>, new: Box<Node> },
    /// A node's style references (detaching a style).
    SetStyleRefs { node: NodeId, old: rf_model::StyleRefs, new: rf_model::StyleRefs },
    /// The document's styles and variable collections as a whole.
    SetDocData { old: Box<rf_model::DocData>, new: Box<rf_model::DocData> },
    /// A frame's auto layout and a node's layout-item settings (wave 4, part 1).
    SetLayout { node: NodeId, old: layout::LayoutState, new: layout::LayoutState },
}

impl Op {
    fn apply(&self, doc: &mut Document) {
        match self {
            Op::SetGeometry { node, new, .. } => set_geometry(doc, *node, *new),
            Op::SetPaint { node, new, .. } => set_paint(doc, *node, new),
            Op::SetLayer { node, new, .. } => set_layer(doc, *node, *new),
            Op::SetText { node, new, .. } => set_text_state(doc, *node, new),
            Op::SetProps { node, new, .. } => set_props(doc, *node, new),
            Op::SetFlags { node, new, .. } => set_flags(doc, *node, *new),
            Op::SetName { node, new, .. } => set_name(doc, *node, new),
            Op::SetExport { node, new, .. } => set_export(doc, *node, new),
            Op::Insert { nodes, index } => restore(doc, nodes, *index),
            Op::Remove { nodes, .. } => remove(doc, nodes[0].id),
            Op::SetGuides { page, new, .. } => _ = doc.set_page_guides(*page, new.clone()),
            Op::SetGrid { node, new, .. } => set_grid(doc, *node, new),
            Op::SetEffects { node, new, .. } => effects::set(doc, *node, new),
            Op::SetStructure { node, new, .. } => structure::set_structure(doc, *node, *new),
            Op::SetNode { new, .. } => set_node(doc, new),
            Op::SetStyleRefs { node, new, .. } => set_style_refs(doc, *node, *new),
            Op::SetDocData { new, .. } => *doc.data_mut() = (**new).clone(),
            Op::SetLayout { node, new, .. } => layout::set_state(doc, *node, new.clone()),
        }
    }

    fn revert(&self, doc: &mut Document) {
        match self {
            Op::SetGeometry { node, old, .. } => set_geometry(doc, *node, *old),
            Op::SetPaint { node, old, .. } => set_paint(doc, *node, old),
            Op::SetLayer { node, old, .. } => set_layer(doc, *node, *old),
            Op::SetText { node, old, .. } => set_text_state(doc, *node, old),
            Op::SetProps { node, old, .. } => set_props(doc, *node, old),
            Op::SetFlags { node, old, .. } => set_flags(doc, *node, *old),
            Op::SetName { node, old, .. } => set_name(doc, *node, old),
            Op::SetExport { node, old, .. } => set_export(doc, *node, old),
            Op::Insert { nodes, .. } => remove(doc, nodes[0].id),
            Op::Remove { nodes, index } => restore(doc, nodes, *index),
            Op::SetGuides { page, old, .. } => _ = doc.set_page_guides(*page, old.clone()),
            Op::SetGrid { node, old, .. } => set_grid(doc, *node, old),
            Op::SetEffects { node, old, .. } => effects::set(doc, *node, old),
            Op::SetStructure { node, old, .. } => structure::set_structure(doc, *node, *old),
            Op::SetNode { old, .. } => set_node(doc, old),
            Op::SetStyleRefs { node, old, .. } => set_style_refs(doc, *node, *old),
            Op::SetDocData { old, .. } => *doc.data_mut() = (**old).clone(),
            Op::SetLayout { node, old, .. } => layout::set_state(doc, *node, old.clone()),
        }
    }

    /// Within a property-edit session: takes the new value of `later` (a later op) when both
    /// set the same property of the same node. False when they do not.
    fn absorb(&mut self, later: &Op) -> bool {
        match (self, later) {
            (Op::SetGeometry { node: n, new: dst, .. }, Op::SetGeometry { node, new, .. }) if node == n => *dst = *new,
            (Op::SetPaint { node: n, new: dst, .. }, Op::SetPaint { node, new, .. }) if node == n => *dst = new.clone(),
            (Op::SetLayer { node: n, new: dst, .. }, Op::SetLayer { node, new, .. }) if node == n => *dst = *new,
            (Op::SetProps { node: n, new: dst, .. }, Op::SetProps { node, new, .. }) if node == n => *dst = new.clone(),
            (Op::SetEffects { node: n, new: dst, .. }, Op::SetEffects { node, new, .. }) if node == n => *dst = new.clone(),
            (Op::SetNode { new: dst, .. }, Op::SetNode { new, .. }) if new.id == dst.id => *dst = new.clone(),
            (Op::SetStyleRefs { node: n, new: dst, .. }, Op::SetStyleRefs { node, new, .. }) if node == n => *dst = *new,
            (Op::SetDocData { new: dst, .. }, Op::SetDocData { new, .. }) => *dst = new.clone(),
            (Op::SetLayout { node: n, new: dst, .. }, Op::SetLayout { node, new, .. }) if node == n => *dst = new.clone(),
            _ => return false,
        }
        true
    }

    /// Changes nothing (a session that ended where it started).
    fn is_noop(&self) -> bool {
        match self {
            Op::SetGeometry { old, new, .. } => old == new,
            Op::SetPaint { old, new, .. } => old == new,
            Op::SetLayer { old, new, .. } => old == new,
            Op::SetProps { old, new, .. } => old == new,
            Op::SetEffects { old, new, .. } => old == new,
            Op::SetNode { old, new } => old == new,
            Op::SetStyleRefs { old, new, .. } => old == new,
            Op::SetDocData { old, new } => old == new,
            Op::SetLayout { old, new, .. } => old == new,
            _ => false,
        }
    }

    /// The node whose fields the op sets; `None` for structure (insert, remove), page
    /// guides and document data.
    fn node(&self) -> Option<NodeId> {
        match self {
            Op::SetGeometry { node, .. }
            | Op::SetPaint { node, .. }
            | Op::SetLayer { node, .. }
            | Op::SetText { node, .. }
            | Op::SetProps { node, .. }
            | Op::SetFlags { node, .. }
            | Op::SetName { node, .. }
            | Op::SetExport { node, .. }
            | Op::SetGrid { node, .. }
            | Op::SetEffects { node, .. }
            | Op::SetStructure { node, .. }
            | Op::SetStyleRefs { node, .. }
            | Op::SetLayout { node, .. } => Some(*node),
            Op::SetNode { new, .. } => Some(new.id),
            Op::Insert { .. } | Op::Remove { .. } | Op::SetGuides { .. } | Op::SetDocData { .. } => None,
        }
    }
}

/// Sets every field of node `n.id` to `n`'s, keeping the node's parent and children.
fn set_node(doc: &mut Document, n: &Node) {
    if let Some(cur) = doc.get_mut(n.id) {
        let (parent, children) = (cur.parent, std::mem::take(&mut cur.children));
        *cur = n.clone();
        (cur.parent, cur.children) = (parent, children);
    } else {
        debug_assert!(false, "history refers to a missing node");
    }
}

fn set_style_refs(doc: &mut Document, id: NodeId, refs: rf_model::StyleRefs) {
    if let Some(n) = doc.get_mut(id) {
        n.style_refs = refs;
    } else {
        debug_assert!(false, "history refers to a missing node");
    }
}

fn set_props(doc: &mut Document, id: NodeId, p: &NodeProps) {
    if let Some(n) = doc.get_mut(id) {
        n.props = p.clone();
    } else {
        debug_assert!(false, "history refers to a missing node");
    }
}

fn set_grid(doc: &mut Document, id: NodeId, g: &[LayoutGrid]) {
    if let Some(n) = doc.get_mut(id) {
        n.layout_grids = g.to_vec();
    } else {
        debug_assert!(false, "history refers to a missing node");
    }
}

fn set_flags(doc: &mut Document, id: NodeId, f: Flags) {
    if let Some(n) = doc.get_mut(id) {
        (n.visible, n.locked) = f;
    } else {
        debug_assert!(false, "history refers to a missing node");
    }
}

/// `k` when `name` is exactly "<base> <k>" with k all digits.
fn numbered_suffix(name: &str, base: &str) -> Option<u64> {
    let rest = name.strip_prefix(base)?.strip_prefix(' ')?;
    if rest.is_empty() || !rest.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    rest.parse().ok()
}

fn set_export(doc: &mut Document, id: NodeId, settings: &[rf_model::ExportSetting]) {
    if let Some(n) = doc.get_mut(id) {
        n.export_settings = settings.to_vec();
    } else {
        debug_assert!(false, "history refers to a missing node");
    }
}

fn set_name(doc: &mut Document, id: NodeId, name: &str) {
    if let Some(n) = doc.get_mut(id) {
        n.name = name.to_string();
    } else {
        debug_assert!(false, "history refers to a missing node");
    }
}

fn set_geometry(doc: &mut Document, id: NodeId, g: Geometry) {
    if let Some(n) = doc.get_mut(id) {
        n.transform = g.0;
        n.size = g.1;
    } else {
        debug_assert!(false, "history refers to a missing node");
    }
}

fn set_layer(doc: &mut Document, id: NodeId, l: Layer) {
    if let Some(n) = doc.get_mut(id) {
        (n.opacity, n.blend_mode) = l;
    } else {
        debug_assert!(false, "history refers to a missing node");
    }
}

/// At most `MAX_PAINTS` fills and strokes, every paint valid, stroke widths finite and >= 0.
fn valid_paints(p: &PaintState) -> bool {
    p.0.len() <= rf_model::MAX_PAINTS
        && p.1.len() <= rf_model::MAX_PAINTS
        && p.0.iter().all(Paint::is_valid)
        && p.1.iter().all(|s| s.width.is_finite() && s.width >= 0.0 && s.paint.is_valid())
}

fn set_paint(doc: &mut Document, id: NodeId, p: &PaintState) {
    if let Some(n) = doc.get_mut(id) {
        n.fills = p.0.clone();
        n.strokes = p.1.clone();
    } else {
        debug_assert!(false, "history refers to a missing node");
    }
}

fn set_text_state(doc: &mut Document, id: NodeId, t: &TextState) {
    if let Some(n) = doc.get_mut(id) {
        n.props = NodeProps::Text(t.0.clone());
        n.size = t.1;
    } else {
        debug_assert!(false, "history refers to a missing node");
    }
}

fn text_state(doc: &Document, id: NodeId) -> Option<TextState> {
    let n = doc.get(id)?;
    match &n.props {
        NodeProps::Text(p) => Some((p.clone(), n.size)),
        _ => None,
    }
}

fn valid_text(props: &TextProps, size: Size) -> bool {
    props.is_valid() && size.width.is_finite() && size.height.is_finite() && size.width >= 0.0 && size.height >= 0.0
}

/// `id`'s subtree, root first, as `Document::remove` returns it.
fn subtree(doc: &Document, id: NodeId) -> Vec<Node> {
    let mut nodes = Vec::new();
    let mut stack = vec![id];
    while let Some(cur) = stack.pop() {
        let Some(n) = doc.get(cur) else { continue };
        stack.extend(n.children.iter().rev());
        nodes.push(n.clone());
    }
    nodes
}

fn restore(doc: &mut Document, nodes: &[Node], index: usize) {
    let r = doc.restore(nodes.to_vec(), index);
    debug_assert!(r.is_ok(), "history restore failed: {r:?}");
}

fn remove(doc: &mut Document, id: NodeId) {
    let r = doc.remove(id);
    debug_assert!(r.is_ok(), "history remove failed: {r:?}");
}

struct Step {
    ops: Vec<Op>,
    selection_before: Vec<NodeId>,
    selection_after: Vec<NodeId>,
    /// The current page before and after the step: undo and redo show it again.
    page_before: NodeId,
    page_after: NodeId,
    /// Set only on a step made by `end_group`.
    label: Option<String>,
}

#[derive(Clone, Copy)]
enum DragKind {
    Move,
    Resize(Handle),
    /// Turning about this world point (`rotate_drag`).
    Rotate(Point),
}

struct DragTarget {
    id: NodeId,
    /// World transform of the node's parent at drag start (invertible).
    parent_world: Affine,
    orig: Geometry,
    /// A text node's props at drag start: a resize may change its auto-resize mode.
    orig_text: Option<TextProps>,
}

struct Drag {
    kind: DragKind,
    targets: Vec<DragTarget>,
    /// Selection bounds at drag start.
    bounds: Rect,
    /// Exactly one node is selected, so resizing may change its size instead of its transform.
    single: bool,
    /// Alt-drag: the copies made at drag start, committed with the move as one step and
    /// removed again by `cancel_drag`; with the selection before the copy.
    copies: Vec<Op>,
    selection_before: Option<Vec<NodeId>>,
    /// Resizing one frame: the frame, its size at drag start and everything inside it as it
    /// was then (children follow by their constraints).
    constrained: Option<(NodeId, Size, Vec<structure::Saved>)>,
    /// Resizing inside or of auto-layout frames: the live layout preview (`layout::Preview`).
    layout: Option<layout::Preview>,
}

/// Modifiers of a resize drag (`Editor::update_drag_with`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct ResizeOpts {
    /// Corner handles keep the starting aspect ratio of the selection box (Shift).
    pub keep_aspect: bool,
    /// The box grows or shrinks about its centre instead of the opposite handle (Alt).
    pub from_centre: bool,
}

struct TextEdit {
    node: NodeId,
    orig: TextState,
    /// Caret, selection and in-session undo of on-canvas editing (`text_edit`).
    canvas: Option<text_edit::CanvasText>,
}

pub struct Editor {
    doc: Document,
    /// The page shown and edited (editor state, like the selection; not undoable itself).
    page: NodeId,
    selection: Vec<NodeId>,
    undo: Vec<Step>,
    redo: Vec<Step>,
    drag: Option<Drag>,
    text_edit: Option<TextEdit>,
    /// `Some` while a property-edit session is open (`begin_paint_edit`); holds the index in
    /// `undo` of the session's step once it has made one, until anything else touches history.
    paint_edit: Option<Option<usize>>,
    /// Undo-stack length at the last save/load; `None` once a new edit has discarded that
    /// state from history (it can no longer be reached by undo/redo).
    saved: Option<usize>,
    /// `Some` while a labelled command group is open (`begin_group`).
    group: Option<Group>,
    /// Text layout for the settle pass; `None` until the caller installs one (then text
    /// boxes are not re-measured).
    text_measure: Option<TextMeasure>,
    /// Checks prototype expressions (wave 6); `None` until the caller installs one (then
    /// any non-blank text is accepted).
    expr_check: Option<prototype::ExprCheck>,
    /// Why the last edit was refused (a structure change inside an instance, a component
    /// containing itself); taken by the caller with `take_refusal`.
    refusal: Option<String>,
}

/// An open command group: history as it was at `begin_group`.
struct Group {
    label: String,
    start: usize,
    redo: Vec<Step>,
    saved: Option<usize>,
    selection: Vec<NodeId>,
}

fn invertible(a: Affine) -> bool {
    let d = a.determinant();
    d.is_finite() && d.abs() > EPS
}

/// Scale factor and fixed anchor coordinate for one axis of a resize.
/// `dir` is -1 when the low edge moves, 1 when the high edge moves, 0 when the axis is untouched.
/// With `centre`, the opposite edge moves too (the anchor is the middle).
fn axis_scale(dir: i8, lo: f64, hi: f64, delta: f64, centre: bool) -> (f64, f64) {
    let len = hi - lo;
    if dir == 0 || len < EPS {
        return (1.0, if centre { (lo + hi) / 2.0 } else { lo });
    }
    let (new_len, anchor) = match (dir > 0, centre) {
        (true, false) => (len + delta, lo),
        (false, false) => (len - delta, hi),
        (true, true) => (len + 2.0 * delta, (lo + hi) / 2.0),
        (false, true) => (len - 2.0 * delta, (lo + hi) / 2.0),
    };
    (new_len.max(MIN_SIZE) / len, anchor)
}

/// The scale-about-anchor affine for dragging `handle` by `delta`, with its x/y factors.
fn resize_affine(handle: Handle, b: Rect, delta: Vec2, opts: ResizeOpts) -> (Affine, f64, f64) {
    let (hx, hy) = match handle {
        Handle::TopLeft => (-1, -1),
        Handle::Top => (0, -1),
        Handle::TopRight => (1, -1),
        Handle::Right => (1, 0),
        Handle::BottomRight => (1, 1),
        Handle::Bottom => (0, 1),
        Handle::BottomLeft => (-1, 1),
        Handle::Left => (-1, 0),
    };
    let (mut sx, ax) = axis_scale(hx, b.x0, b.x1, delta.x, opts.from_centre);
    let (mut sy, ay) = axis_scale(hy, b.y0, b.y1, delta.y, opts.from_centre);
    if opts.keep_aspect && hx != 0 && hy != 0 && b.width() >= EPS && b.height() >= EPS {
        // The axis pulled further sets the factor for both; neither side goes below MIN_SIZE.
        let s = if (sx - 1.0).abs() >= (sy - 1.0).abs() { sx } else { sy };
        let s = s.max(MIN_SIZE / b.width()).max(MIN_SIZE / b.height());
        (sx, sy) = (s, s);
    }
    let anchor = Vec2::new(ax, ay);
    let s = Affine::translate(anchor) * Affine::scale_non_uniform(sx, sy) * Affine::translate(-anchor);
    (s, sx, sy)
}

impl Editor {
    pub fn new(doc: Document) -> Self {
        let page = doc.first_page();
        Editor { doc, page, selection: Vec::new(), undo: Vec::new(), redo: Vec::new(), drag: None, text_edit: None, paint_edit: None, saved: Some(0), group: None, text_measure: None, expr_check: None, refusal: None }
    }

    /// Swaps in `doc` (a freshly opened or new file): clears selection, history and any drag;
    /// the editor is clean afterwards. The text measurer stays.
    pub fn replace_document(&mut self, doc: Document) {
        let (measure, check) = (self.text_measure.take(), self.expr_check.take());
        *self = Editor::new(doc);
        (self.text_measure, self.expr_check) = (measure, check);
    }

    /// Installs the text measurer the settle pass uses (see [`TextMeasure`]).
    pub fn set_text_measure(&mut self, measure: TextMeasure) {
        self.text_measure = Some(measure);
    }

    /// The box of `props` per the installed measurer (`None` width = unwrapped); `None`
    /// when no measurer is installed.
    pub fn measure_text(&self, props: &TextProps, wrap: Option<f64>) -> Option<Size> {
        self.text_measure.as_ref().map(|m| m(props, wrap))
    }

    /// True when the document differs from the last saved/loaded state. Undoing back to
    /// that state is clean again.
    pub fn is_dirty(&self) -> bool {
        self.saved != Some(self.undo.len())
    }

    /// Records the current state as the saved one.
    pub fn mark_saved(&mut self) {
        self.saved = Some(self.undo.len());
    }

    /// The document differs from what is in its file (a copy restored after a crash).
    pub fn mark_unsaved(&mut self) {
        self.saved = None;
    }

    /// A drag or a text-edit session is in progress.
    fn busy(&self) -> bool {
        self.drag.is_some() || self.text_edit.is_some()
    }

    pub fn doc(&self) -> &Document {
        &self.doc
    }

    pub fn selection(&self) -> &[NodeId] {
        &self.selection
    }

    /// Union of the world bounds of the selected nodes (a group's: of its children).
    pub fn selection_bounds(&self) -> Option<Rect> {
        self.selection
            .iter()
            .filter_map(|id| node_bounds(&self.doc, *id))
            .reduce(|a, b| a.union(b))
    }

    // ---- selection ----

    pub fn click(&mut self, world: Point, tolerance: f64, additive: bool) {
        if self.busy() {
            return;
        }
        match hit_test_in(&self.doc, self.page, world, tolerance) {
            Some(id) if additive => {
                if let Some(i) = self.selection.iter().position(|s| *s == id) {
                    self.selection.remove(i);
                } else {
                    self.selection.push(id);
                }
            }
            Some(id) => self.selection = vec![id],
            None if additive => {}
            None => self.selection.clear(),
        }
    }

    /// Selects every visible, unlocked node whose world bounds touch `world`; a top-level
    /// frame (artboard) only when `world` fully contains it. Groups are skipped (their
    /// children are taken); see `select_in_rect_scoped` for whole groups.
    pub fn select_in_rect(&mut self, world: Rect, additive: bool) {
        self.select_in_rect_where(world, additive, |doc, id| doc.get(id).is_some_and(|n| n.kind != NodeKind::Group));
    }

    /// `select_in_rect` limited to the nodes at the selection level of `scope` (see
    /// `rf_scene::in_scope`): the entered container's direct children, or with `None` the
    /// top level (a group is taken as a whole).
    pub fn select_in_rect_scoped(&mut self, world: Rect, additive: bool, scope: Option<NodeId>) {
        self.select_in_rect_where(world, additive, |doc, id| rf_scene::in_scope(doc, id, scope));
    }

    fn select_in_rect_where(&mut self, world: Rect, additive: bool, keep: impl Fn(&Document, NodeId) -> bool) {
        if self.busy() {
            return;
        }
        let r = world.abs();
        let hits: Vec<NodeId> = draw_order_in(&self.doc, self.page)
            .into_iter()
            .filter(|id| self.doc.get(*id).is_some_and(|n| !n.locked) && keep(&self.doc, *id))
            .filter(|id| {
                node_bounds(&self.doc, *id).is_some_and(|b| {
                    if is_artboard(&self.doc, *id) {
                        r.x0 <= b.x0 && b.x1 <= r.x1 && r.y0 <= b.y0 && b.y1 <= r.y1
                    } else {
                        b.x0 <= r.x1 && r.x0 <= b.x1 && b.y0 <= r.y1 && r.y0 <= b.y1
                    }
                })
            })
            .collect();
        if additive {
            let mut selected: std::collections::HashSet<NodeId> = self.selection.iter().copied().collect();
            self.selection.extend(hits.into_iter().filter(|id| selected.insert(*id)));
        } else {
            self.selection = hits;
        }
    }

    /// Selects the children of every artboard of the current page plus the page's other
    /// top-level nodes (never the artboards themselves). Skips invisible and locked nodes.
    pub fn select_all(&mut self) {
        if self.busy() {
            return;
        }
        let doc = &self.doc;
        let usable = |id: &NodeId| doc.get(*id).is_some_and(|n| n.visible && !n.locked);
        let mut sel = Vec::new();
        for id in doc.children(self.page).iter().filter(|id| usable(id)) {
            if is_artboard(doc, *id) {
                sel.extend(doc.children(*id).iter().copied().filter(usable));
            } else {
                sel.push(*id);
            }
        }
        self.selection = sel;
    }

    /// Selects exactly `ids` (with `additive`, toggles each in the selection), whatever
    /// their visibility, lock or stacking: for the layers list. Unknown ids, the root, pages
    /// and nodes on other pages are ignored (see `set_current_page`). Not an undo step.
    pub fn select_ids(&mut self, ids: &[NodeId], additive: bool) {
        if self.busy() {
            return;
        }
        let page = self.page;
        let valid = ids.iter().copied().filter(|id| *id != page && rf_scene::page_of(&self.doc, *id) == Some(page));
        if !additive {
            self.selection.clear();
        }
        for id in valid {
            match self.selection.iter().position(|s| *s == id) {
                Some(i) if additive => _ = self.selection.remove(i),
                Some(_) => {}
                None => self.selection.push(id),
            }
        }
    }

    pub fn clear_selection(&mut self) {
        if !self.busy() {
            self.selection.clear();
        }
    }

    /// Selected nodes that have no selected ancestor; never the root or a page.
    fn top_level_selection(&self) -> Vec<NodeId> {
        let selected: std::collections::HashSet<NodeId> = self.selection.iter().copied().collect();
        self.selection
            .iter()
            .copied()
            .filter(|id| !is_page_or_root(&self.doc, *id) && self.doc.get(*id).is_some())
            .filter(|id| {
                let mut cur = self.doc.get(*id).and_then(|n| n.parent);
                while let Some(p) = cur {
                    if selected.contains(&p) {
                        return false;
                    }
                    cur = self.doc.get(p).and_then(|n| n.parent);
                }
                true
            })
            .collect()
    }

    // ---- drags ----

    pub fn begin_move(&mut self) {
        self.begin(DragKind::Move);
    }

    pub fn begin_resize(&mut self, handle: Handle) {
        self.begin(DragKind::Resize(handle));
    }

    /// Starts turning the selection about the world point `centre`.
    pub fn begin_rotate(&mut self, centre: Point) {
        if centre.x.is_finite() && centre.y.is_finite() {
            self.begin(DragKind::Rotate(centre));
        }
    }

    /// Turns a rotate drag to `degrees` clockwise from where it started. Sizes are kept.
    pub fn rotate_drag(&mut self, degrees: f64) {
        let Some(drag) = self.drag.as_ref() else { return };
        let DragKind::Rotate(centre) = drag.kind else { return };
        if !degrees.is_finite() {
            return;
        }
        let c = centre.to_vec2();
        let turn = Affine::translate(c) * Affine::rotate(degrees.to_radians()) * Affine::translate(-c);
        for t in &drag.targets {
            let (transform, size) = t.orig;
            let new = t.parent_world.inverse() * turn * t.parent_world * transform;
            set_geometry(&mut self.doc, t.id, (new, size));
        }
    }

    fn begin(&mut self, kind: DragKind) {
        if self.busy() {
            return;
        }
        let Some(bounds) = self.selection_bounds() else { return };
        let mut targets = Vec::new();
        for id in self.top_level_selection() {
            let Some(n) = self.doc.get(id) else { continue };
            let Some(parent_world) = n.parent.and_then(|p| world_transform(&self.doc, p)) else {
                continue;
            };
            if invertible(parent_world) {
                let orig_text = match &n.props {
                    NodeProps::Text(p) => Some(p.clone()),
                    _ => None,
                };
                targets.push(DragTarget { id, parent_world, orig: (n.transform, n.size), orig_text });
            }
        }
        if targets.is_empty() {
            return;
        }
        let single = self.selection.len() == 1 && targets.len() == 1;
        let frame = targets[0].id;
        let constrained = (single && matches!(kind, DragKind::Resize(_)) && self.doc.get(frame).is_some_and(|n| matches!(n.kind, NodeKind::Frame | NodeKind::Section)))
            .then(|| (frame, targets[0].orig.1, structure::snapshot(&self.doc, frame)));
        let ids: Vec<NodeId> = targets.iter().map(|t| t.id).collect();
        let layout = matches!(kind, DragKind::Resize(_)).then(|| layout::Preview::new(&self.doc, &ids)).flatten();
        self.drag = Some(Drag { kind, targets, bounds, single, copies: Vec::new(), selection_before: None, constrained, layout });
    }

    /// `delta` is the total world-space movement since `begin_*`.
    pub fn update_drag(&mut self, world_delta_from_start: Vec2) {
        self.update_drag_with(world_delta_from_start, ResizeOpts::default());
    }

    /// `update_drag` with resize modifiers (ignored by a move).
    pub fn update_drag_with(&mut self, world_delta_from_start: Vec2, opts: ResizeOpts) {
        let delta = world_delta_from_start;
        if !delta.x.is_finite() || !delta.y.is_finite() {
            return;
        }
        let Some(drag) = self.drag.as_ref() else { return };
        if let Some(p) = &drag.layout {
            p.restore(&mut self.doc);
        }
        let (resize, vertical) = match drag.kind {
            DragKind::Move => (None, false),
            // Turned by `rotate_drag`, not by a distance.
            DragKind::Rotate(_) => return,
            DragKind::Resize(h) => (Some(resize_affine(h, drag.bounds, delta, opts)), !matches!(h, Handle::Left | Handle::Right)),
        };
        let mut modes = Vec::new();
        for t in &drag.targets {
            let (transform, size) = t.orig;
            let world = t.parent_world * transform;
            let to_local = t.parent_world.inverse();
            let is_line = self.doc.get(t.id).is_some_and(|n| matches!(n.props, NodeProps::Line));
            let is_text = self.doc.get(t.id).is_some_and(|n| matches!(n.props, NodeProps::Text(_)));
            let c = world.as_coeffs();
            let axis_aligned = c[1].abs() < EPS && c[2].abs() < EPS && c[0].abs() > EPS && c[3].abs() > EPS;
            let geometry = match resize {
                None => (to_local * Affine::translate(delta) * world, size),
                Some((s, _, _)) if is_line => {
                    // Move both ends with the box, then rebuild as translate * rotate so the
                    // line stays a plain segment (no skew, stroke width unchanged).
                    let a = to_local * (s * world * Point::ORIGIN);
                    let b = to_local * (s * world * Point::new(size.width, 0.0));
                    let v = b - a;
                    (Affine::translate(a.to_vec2()) * Affine::rotate(v.atan2()), Size::new(v.hypot(), 0.0))
                }
                Some((s, sx, sy)) if is_text && axis_aligned => {
                    // Glyphs are never scaled: the box changes. A side handle changes the
                    // wrap width (an auto-width box starts wrapping); the height stays until
                    // the caller re-measures (`fit_text_height`). Pulling a lone box's top or
                    // bottom, or resizing a fixed box, sets its height too (fixed size).
                    let moved = (s * world).as_coeffs();
                    let w = Affine::new([c[0], c[1], c[2], c[3], moved[4], moved[5]]);
                    let mode = t.orig_text.as_ref().map_or(TextAutoResize::Height, |p| p.auto_resize);
                    let changed = (sx - 1.0).abs() > EPS || (sy - 1.0).abs() > EPS;
                    let fixed = (drag.single && vertical && changed) || mode == TextAutoResize::Fixed;
                    let new_mode = match mode {
                        _ if fixed => TextAutoResize::Fixed,
                        TextAutoResize::WidthAndHeight if (sx - 1.0).abs() > EPS => TextAutoResize::Height,
                        m => m,
                    };
                    modes.push((t.id, new_mode));
                    let height = if fixed { size.height * sy } else { size.height };
                    (to_local * w, Size::new(size.width * sx, height))
                }
                Some((s, sx, sy)) => {
                    // A group's own box is not drawn: scale its transform so its children follow.
                    let single_node = drag.single
                        && self.doc.get(t.id).is_some_and(|n| !matches!(n.kind, NodeKind::Vector | NodeKind::Group));
                    if single_node && axis_aligned {
                        // Keep the linear part (so strokes and radii are not scaled); scale
                        // the size and move the origin to where the scaled world puts it.
                        let moved = (s * world).as_coeffs();
                        let w = Affine::new([c[0], c[1], c[2], c[3], moved[4], moved[5]]);
                        (to_local * w, Size::new(size.width * sx, size.height * sy))
                    } else {
                        (to_local * (s * world), size)
                    }
                }
            };
            set_geometry(&mut self.doc, t.id, geometry);
        }
        for (id, mode) in modes {
            if let Some(NodeProps::Text(p)) = self.doc.get_mut(id).map(|n| &mut n.props) {
                p.auto_resize = mode;
            }
        }
        if let Some((frame, old, saved)) = &drag.constrained {
            // From the state at drag start every time: exact, no drift.
            structure::restore_saved(&mut self.doc, saved);
            if self.doc.get(*frame).is_some_and(|n| n.kind == NodeKind::Section) {
                sections::hold_contents(&mut self.doc, *frame, drag.targets[0].orig.0);
            } else {
                structure::follow_resize(&mut self.doc, *frame, *old);
            }
        }
        if let Some(p) = &drag.layout {
            p.run(&mut self.doc, self.text_measure.as_ref());
        }
    }

    pub fn end_drag(&mut self) {
        self.finish_drag(None);
    }

    /// `end_drag` for a drag released at `world`: a move also puts each moved layer into the
    /// frame under the pointer, or out of its frame onto the page (keeping its place on
    /// screen), in the same undo step. Artboards stay on the page.
    pub fn end_drag_at(&mut self, world: Point) {
        self.finish_drag(Some((world, false)));
    }

    /// `drop`: where a move was released and whether it moves freely (`end_drag_free_at`).
    fn finish_drag(&mut self, drop: Option<(Point, bool)>) {
        let Some(drag) = self.drag.take() else { return };
        let ids: Vec<NodeId> = drag.targets.iter().map(|t| t.id).collect();
        let mut ops = drag.copies;
        for t in drag.targets {
            if let Some(n) = self.doc.get(t.id) {
                let new = (n.transform, n.size);
                if new != t.orig {
                    ops.push(Op::SetGeometry { node: t.id, old: t.orig, new });
                }
                if let (Some(old), NodeProps::Text(p)) = (t.orig_text, &n.props) {
                    if *p != old {
                        ops.push(Op::SetProps { node: t.id, old: NodeProps::Text(old), new: n.props.clone() });
                    }
                }
            }
        }
        if let Some((_, _, saved)) = drag.constrained {
            ops.extend(structure::changed_ops(&self.doc, saved));
        }
        if let Some(p) = &drag.layout {
            ops.extend(p.changed_ops(&self.doc));
        }
        if let Some((world, free)) = drop.filter(|_| matches!(drag.kind, DragKind::Move) && !ops.is_empty()) {
            ops.extend(self.layout_drop_ops(&ids, world, free));
        }
        let sel = self.selection.clone();
        self.commit(ops, drag.selection_before.unwrap_or_else(|| sel.clone()), sel);
    }

    pub fn cancel_drag(&mut self) {
        let Some(drag) = self.drag.take() else { return };
        for t in drag.targets {
            set_geometry(&mut self.doc, t.id, t.orig);
            if let (Some(p), Some(n)) = (t.orig_text, self.doc.get_mut(t.id)) {
                n.props = NodeProps::Text(p);
            }
        }
        if let Some((_, _, saved)) = &drag.constrained {
            structure::restore_saved(&mut self.doc, saved);
        }
        if let Some(p) = &drag.layout {
            p.restore(&mut self.doc);
        }
        for op in drag.copies.iter().rev() {
            op.revert(&mut self.doc);
        }
        if let Some(sel) = drag.selection_before {
            self.selection = self.live(&sel);
        }
    }

    pub fn is_dragging(&self) -> bool {
        self.drag.is_some()
    }

    // ---- ruler guides ----

    /// The current page's ruler guides.
    pub fn guides(&self) -> &[Guide] {
        self.doc.page_guides(self.page)
    }

    /// Adds a ruler guide to the current page as one undo step. False when busy or `guide`
    /// is not finite.
    pub fn add_guide(&mut self, guide: Guide) -> bool {
        let mut new = self.guides().to_vec();
        new.push(guide);
        self.set_guides(new)
    }

    /// Moves guide `index` to `position` as one undo step. False when busy, out of range,
    /// not finite or unchanged.
    pub fn move_guide(&mut self, index: usize, position: f64) -> bool {
        let mut new = self.guides().to_vec();
        match new.get_mut(index) {
            Some(g) if g.position != position => g.position = position,
            _ => return false,
        }
        self.set_guides(new)
    }

    /// Removes guide `index` as one undo step. False when busy or out of range.
    pub fn remove_guide(&mut self, index: usize) -> bool {
        let mut new = self.guides().to_vec();
        if index >= new.len() {
            return false;
        }
        new.remove(index);
        self.set_guides(new)
    }

    /// Replaces frame `id`'s layout grids (none removes them) as one undo step. False when
    /// busy, `id` is not a frame, the grids are invalid or unchanged.
    pub fn set_layout_grids(&mut self, id: NodeId, grids: Vec<LayoutGrid>) -> bool {
        let Some(n) = self.doc.get(id) else { return false };
        if self.busy() || n.kind != NodeKind::Frame || !rf_model::valid_grids(&grids) || n.layout_grids == grids {
            return false;
        }
        let old = n.layout_grids.clone();
        set_grid(&mut self.doc, id, &grids);
        let sel = self.selection.clone();
        self.commit(vec![Op::SetGrid { node: id, old, new: grids }], sel.clone(), sel);
        true
    }

    fn set_guides(&mut self, new: Vec<Guide>) -> bool {
        if self.busy() || new.iter().any(|g| !g.position.is_finite()) {
            return false;
        }
        let page = self.page;
        let old = self.guides().to_vec();
        self.doc.set_page_guides(page, new.clone());
        let sel = self.selection.clone();
        self.commit(vec![Op::SetGuides { page, old, new }], sel.clone(), sel);
        true
    }

    /// During a drag, sets the height of dragged text node `node` (re-measured by the caller
    /// for its new wrap width). Folds into the drag's undo step; `cancel_drag` reverts it.
    /// False when not dragging, `node` is not a dragged text node, or `height` is invalid.
    pub fn fit_text_height(&mut self, node: NodeId, height: f64) -> bool {
        let Some(drag) = &self.drag else { return false };
        if !height.is_finite() || height < 0.0 || !drag.targets.iter().any(|t| t.id == node) {
            return false;
        }
        match self.doc.get_mut(node) {
            Some(n) if matches!(n.props, NodeProps::Text(_)) => {
                n.size.height = height;
                true
            }
            _ => false,
        }
    }

    // ---- commands ----

    fn commit(&mut self, ops: Vec<Op>, selection_before: Vec<NodeId>, selection_after: Vec<NodeId>) {
        let page = self.page;
        self.commit_pages(ops, selection_before, selection_after, page, page);
    }

    /// `commit` of a step that changes the current page from `page_before` to `page_after`.
    /// The step holds `ops` and what the settle pass derives from them.
    fn commit_pages(&mut self, ops: Vec<Op>, selection_before: Vec<NodeId>, selection_after: Vec<NodeId>, page_before: NodeId, page_after: NodeId) {
        if ops.is_empty() {
            return;
        }
        if let Err(why) = components::check_edit(&self.doc, &ops) {
            for op in ops.iter().rev() {
                op.revert(&mut self.doc);
            }
            self.show_page(page_before);
            self.selection = self.live(&selection_before);
            self.refusal = Some(why.to_string());
            return;
        }
        let ops = self.settled(ops);
        self.push_step(ops, selection_before, selection_after, page_before, page_after);
    }

    /// Records a settled step.
    fn push_step(&mut self, ops: Vec<Op>, selection_before: Vec<NodeId>, selection_after: Vec<NodeId>, page_before: NodeId, page_after: NodeId) {
        // Committing after an undo drops the redo steps; a saved state beyond this point is gone.
        if self.saved.is_some_and(|n| n > self.undo.len()) {
            self.saved = None;
        }
        self.undo.push(Step { ops, selection_before, selection_after, page_before, page_after, label: None });
        self.redo.clear();
        // Another command's step: later session edits must not fold into it.
        if let Some(own) = &mut self.paint_edit {
            *own = None;
        }
    }

    /// Commits a property edit: inside an open session, into the session's step.
    fn commit_property(&mut self, ops: Vec<Op>) {
        if ops.is_empty() {
            return;
        }
        let ops = self.settled(ops);
        if let Some(Some(i)) = self.paint_edit {
            let len = self.undo.len();
            if let Some(step) = self.undo.get_mut(i).filter(|_| i + 1 == len) {
                for op in ops {
                    // Never past a whole-node write (`SetNode`) on the same node: the ops
                    // must still replay in order.
                    let mut absorbed = false;
                    for old in step.ops.iter_mut().rev().filter(|old| old.node().is_some() && old.node() == op.node() || old.node().is_none() && op.node().is_none()) {
                        absorbed = old.absorb(&op);
                        if absorbed || matches!(old, Op::SetNode { .. }) || matches!(op, Op::SetNode { .. }) {
                            break;
                        }
                    }
                    if !absorbed {
                        step.ops.push(op);
                    }
                }
                return;
            }
        }
        let (sel, page) = (self.selection.clone(), self.page);
        self.push_step(ops, sel.clone(), sel, page, page);
        if self.paint_edit.is_some() {
            self.paint_edit = Some(Some(self.undo.len() - 1));
        }
    }

    /// Opens a property-edit session: until `end_paint_edit`, the changes made by `set_fill`,
    /// `set_fills`, `set_stroke`, `edit_stroke`, `set_corner_radius`, `set_corner_radii`,
    /// `set_point_count`, `set_star_ratio` and `set_rotation` (and the appearance commands
    /// `set_strokes`, `edit_fills`, `edit_strokes`, `set_opacity`, `set_blend_mode`) collapse
    /// into ONE undo step (for a colour-picker or number drag). Any other command, undo or
    /// redo in between starts a new step for later changes. Nothing else is blocked.
    pub fn begin_paint_edit(&mut self) {
        self.end_paint_edit();
        self.paint_edit = Some(None);
    }

    /// Closes the session. A session whose changes cancel out leaves no step.
    pub fn end_paint_edit(&mut self) {
        let Some(Some(i)) = self.paint_edit.take() else { return };
        if i + 1 == self.undo.len() && self.undo[i].ops.iter().all(Op::is_noop) {
            self.undo.pop();
            // The document is as it was before the step: so is its saved state.
            if self.saved == Some(i + 1) {
                self.saved = Some(i);
            }
        }
    }

    pub fn delete_selection(&mut self) {
        if self.busy() {
            return;
        }
        let mut ops = Vec::new();
        for id in self.top_level_selection() {
            // Index is read after earlier removals, matching the reverse-order undo.
            let Some(parent) = self.doc.get(id).and_then(|n| n.parent) else { continue };
            let Some(index) = self.doc.children(parent).iter().position(|c| *c == id) else {
                continue;
            };
            if let Ok(nodes) = self.doc.remove(id) {
                ops.push(Op::Remove { nodes, index });
            }
        }
        let before = std::mem::take(&mut self.selection);
        self.commit(ops, before, Vec::new());
    }

    pub fn set_fill(&mut self, color: Color) {
        self.set_paint(|n| (vec![Paint::Solid(color)], n.strokes.clone()));
    }

    pub fn set_stroke(&mut self, stroke: Option<Stroke>) {
        self.set_paint(|n| (n.fills.clone(), stroke.clone().into_iter().collect()));
    }

    /// Replaces every selected node's fills (an empty list removes them).
    pub fn set_fills(&mut self, fills: Vec<Paint>) {
        self.set_paint(|n| (fills.clone(), n.strokes.clone()));
    }

    /// Sets each selected node's first stroke to `f(its current first stroke)`, keeping any
    /// strokes above it (`None` = no strokes at all), so a multi-selection can change one
    /// property and keep the others per node.
    pub fn edit_stroke(&mut self, f: impl Fn(Option<&Stroke>) -> Option<Stroke>) {
        self.set_paint(|n| {
            let strokes = match f(n.strokes.first()) {
                Some(s) => std::iter::once(s).chain(n.strokes.iter().skip(1).cloned()).collect(),
                None => Vec::new(),
            };
            (n.fills.clone(), strokes)
        });
    }

    /// Replaces every selected node's strokes (an empty list removes them).
    pub fn set_strokes(&mut self, strokes: Vec<Stroke>) {
        self.set_paint(|n| (n.fills.clone(), strokes.clone()));
    }

    /// Sets each selected node's fills to `f(its fills)` (bottom to top), so a
    /// multi-selection can change one item or property and keep the rest per node.
    pub fn edit_fills(&mut self, f: impl Fn(&[Paint]) -> Vec<Paint>) {
        self.set_paint(|n| (f(&n.fills), n.strokes.clone()));
    }

    /// Sets each selected node's strokes to `f(its strokes)`, as [`Editor::edit_fills`].
    pub fn edit_strokes(&mut self, f: impl Fn(&[Stroke]) -> Vec<Stroke>) {
        self.set_paint(|n| (n.fills.clone(), f(&n.strokes)));
    }

    /// Sets the layer opacity of every selected node (applied to it and its children as a
    /// whole), clamped to 0..=1. Ignores a non-finite value.
    pub fn set_opacity(&mut self, opacity: f32) {
        if opacity.is_finite() {
            let o = opacity.clamp(0.0, 1.0);
            self.set_layer(|n| (o, n.blend_mode));
        }
    }

    /// Sets the blend mode of every selected node.
    pub fn set_blend_mode(&mut self, mode: BlendMode) {
        self.set_layer(|n| (n.opacity, mode));
    }

    fn set_layer(&mut self, f: impl Fn(&Node) -> Layer) {
        if self.busy() {
            return;
        }
        let mut ops = Vec::new();
        for id in self.selection.clone() {
            let Some(n) = self.doc.get(id).filter(|_| !is_page_or_root(&self.doc, id)) else { continue };
            let (old, new) = ((n.opacity, n.blend_mode), f(n));
            if new != old {
                set_layer(&mut self.doc, id, new);
                ops.push(Op::SetLayer { node: id, old, new });
            }
        }
        self.commit_property(ops);
    }

    /// Sets all four corner radii of the selected rounded rectangles and frames to `r`, clamped to
    /// 0..=half the shorter side of each. Ignores other nodes and a non-finite `r`.
    pub fn set_corner_radius(&mut self, r: f64) {
        if self.busy() || !r.is_finite() {
            return;
        }
        let mut ops = Vec::new();
        for id in self.selection.clone() {
            let Some(n) = self.doc.get(id) else { continue };
            if !structure::has_corners(n) {
                continue;
            }
            let max = (n.size.width.min(n.size.height) / 2.0).max(0.0);
            let new = NodeProps::RoundedRect { radii: [r.clamp(0.0, max); 4] };
            if new != n.props {
                let old = std::mem::replace(&mut self.doc.get_mut(id).expect("read above").props, new.clone());
                ops.push(Op::SetProps { node: id, old, new });
            }
        }
        self.commit_property(ops);
    }

    /// Sets the corner radii (tl, tr, br, bl) of the selected rounded rectangles and frames, each
    /// clamped to 0..=half the shorter side. Ignores other nodes; ignored when any value is
    /// not finite.
    pub fn set_corner_radii(&mut self, radii: [f64; 4]) {
        if radii.iter().any(|r| !r.is_finite()) {
            return;
        }
        self.edit_shape_props(|n| {
            let max = (n.size.width.min(n.size.height) / 2.0).max(0.0);
            structure::has_corners(n).then(|| NodeProps::RoundedRect { radii: radii.map(|r| r.clamp(0.0, max)) })
        });
    }

    /// Sets the side count of the selected polygons and the point count of the selected
    /// stars to `count`, clamped to `MIN_POINT_COUNT..=MAX_POINT_COUNT`.
    pub fn set_point_count(&mut self, count: u32) {
        let count = count.clamp(MIN_POINT_COUNT, MAX_POINT_COUNT);
        self.edit_shape_props(|n| match n.props {
            NodeProps::RegularPolygon { .. } => Some(NodeProps::RegularPolygon { sides: count }),
            NodeProps::Star { inner_ratio, .. } => Some(NodeProps::Star { points: count, inner_ratio }),
            _ => None,
        });
    }

    /// Sets the inner-radius ratio of the selected stars, clamped to
    /// `MIN_STAR_RATIO..=MAX_STAR_RATIO`; ignored when not finite.
    pub fn set_star_ratio(&mut self, ratio: f64) {
        if !ratio.is_finite() {
            return;
        }
        let inner_ratio = ratio.clamp(MIN_STAR_RATIO, MAX_STAR_RATIO);
        self.edit_shape_props(|n| match n.props {
            NodeProps::Star { points, .. } => Some(NodeProps::Star { points, inner_ratio }),
            _ => None,
        });
    }

    /// Sets the arc of the selected ellipses: each `Some` value (start and sweep in degrees,
    /// inner-radius ratio) replaces that one, the others are kept; clamped as
    /// `rf_model::ellipse_props` does. Ignored when a given value is not finite.
    pub fn set_ellipse_arc(&mut self, start: Option<f64>, sweep: Option<f64>, inner_ratio: Option<f64>) {
        if [start, sweep, inner_ratio].iter().flatten().any(|v| !v.is_finite()) {
            return;
        }
        self.edit_shape_props(|n| {
            let (s, w, r) = rf_model::ellipse_arc(&n.props)?;
            Some(rf_model::ellipse_props(start.unwrap_or(s), sweep.unwrap_or(w), inner_ratio.unwrap_or(r)))
        });
    }

    /// Replaces the props of each selected node with `f(node)` where that is `Some` and
    /// different, as a property edit (folds into an open property-edit session).
    fn edit_shape_props(&mut self, f: impl Fn(&Node) -> Option<NodeProps>) {
        if self.busy() {
            return;
        }
        let mut ops = Vec::new();
        for id in self.selection.clone() {
            let Some(n) = self.doc.get(id) else { continue };
            let Some(new) = f(n).filter(|p| *p != n.props) else { continue };
            let old = std::mem::replace(&mut self.doc.get_mut(id).expect("read above").props, new.clone());
            ops.push(Op::SetProps { node: id, old, new });
        }
        self.commit_property(ops);
    }

    /// Rotates each selected node (not one whose ancestor is also selected) about the centre
    /// of its world bounds so that its world rotation becomes `degrees`; scale is kept.
    pub fn set_rotation(&mut self, degrees: f64) {
        if self.busy() || !degrees.is_finite() {
            return;
        }
        let mut ops = Vec::new();
        for id in self.top_level_selection() {
            let Some(n) = self.doc.get(id) else { continue };
            let Some(parent_world) = n.parent.and_then(|p| world_transform(&self.doc, p)).filter(|a| invertible(*a)) else {
                continue;
            };
            let (Some(world), Some(b)) = (world_transform(&self.doc, id), world_bounds(&self.doc, id)) else { continue };
            let c = world.as_coeffs();
            let turn = degrees.to_radians() - c[1].atan2(c[0]);
            if turn.abs() < EPS {
                continue;
            }
            let centre = b.center().to_vec2();
            let r = Affine::translate(centre) * Affine::rotate(turn) * Affine::translate(-centre);
            let old = (n.transform, n.size);
            let new = (parent_world.inverse() * r * world, n.size);
            set_geometry(&mut self.doc, id, new);
            ops.push(Op::SetGeometry { node: id, old, new });
        }
        self.commit_property(ops);
    }

    /// Shows or hides `id`; hiding removes it and its descendants from the selection.
    /// One undo step; false (no step) when unchanged, unknown, the root or a page, or while
    /// busy.
    pub fn set_visible(&mut self, id: NodeId, visible: bool) -> bool {
        self.set_flags(id, |(_, locked)| (visible, locked))
    }

    /// Locks or unlocks `id`; locking removes it and its descendants from the selection.
    pub fn set_locked(&mut self, id: NodeId, locked: bool) -> bool {
        self.set_flags(id, |(visible, _)| (visible, locked))
    }

    fn set_flags(&mut self, id: NodeId, f: impl Fn(Flags) -> Flags) -> bool {
        if self.busy() || is_page_or_root(&self.doc, id) {
            return false;
        }
        let Some(n) = self.doc.get(id) else { return false };
        let old = (n.visible, n.locked);
        let new = f(old);
        if new == old {
            return false;
        }
        set_flags(&mut self.doc, id, new);
        let before = self.selection.clone();
        if !new.0 || new.1 {
            let doc = &self.doc;
            let inside = |s: NodeId| {
                let mut cur = Some(s);
                while let Some(c) = cur {
                    if c == id {
                        return true;
                    }
                    cur = doc.get(c).and_then(|n| n.parent);
                }
                false
            };
            self.selection.retain(|s| !inside(*s));
        }
        let after = self.selection.clone();
        self.commit(vec![Op::SetFlags { node: id, old, new }], before, after);
        true
    }

    /// Renames `id`, a layer or a page (surrounding whitespace trimmed). False (no step) when
    /// the name is empty or unchanged, `id` is unknown or the root, or while busy.
    pub fn rename(&mut self, id: NodeId, name: String) -> bool {
        let name = name.trim().to_string();
        if self.busy() || id == self.doc.root() || name.is_empty() {
            return false;
        }
        let Some(n) = self.doc.get_mut(id) else { return false };
        if n.name == name {
            return false;
        }
        let old = std::mem::replace(&mut n.name, name.clone());
        let sel = self.selection.clone();
        self.commit(vec![Op::SetName { node: id, old, new: name }], sel.clone(), sel);
        true
    }

    /// Stores an image blob in the document (content-addressed; outside undo history, like
    /// pasted images: unused blobs are dropped when the file is saved).
    pub fn add_image(&mut self, blob: rf_model::ImageBlob) -> Result<rf_model::ImageId, rf_model::ImageError> {
        self.doc.add_image(blob)
    }

    /// Replaces `id`'s export settings (one undo step). False (no step) when unchanged,
    /// invalid (see `ExportSetting::is_valid`, at most `MAX_EXPORT_SETTINGS`), `id` is unknown,
    /// the root or a page, or while busy.
    pub fn set_export_settings(&mut self, id: NodeId, settings: Vec<rf_model::ExportSetting>) -> bool {
        let ok = settings.len() <= rf_model::MAX_EXPORT_SETTINGS && settings.iter().all(rf_model::ExportSetting::is_valid);
        if self.busy() || is_page_or_root(&self.doc, id) || !ok {
            return false;
        }
        let Some(n) = self.doc.get_mut(id) else { return false };
        if n.export_settings == settings {
            return false;
        }
        let old = std::mem::replace(&mut n.export_settings, settings.clone());
        let sel = self.selection.clone();
        self.commit(vec![Op::SetExport { node: id, old, new: settings }], sel.clone(), sel);
        true
    }

    fn set_paint(&mut self, f: impl Fn(&Node) -> PaintState) {
        if self.busy() {
            return;
        }
        let mut ops = Vec::new();
        for id in self.selection.clone() {
            if is_page_or_root(&self.doc, id) {
                continue;
            }
            let Some(n) = self.doc.get(id) else { continue };
            let old = (n.fills.clone(), n.strokes.clone());
            let new = f(n);
            // An invalid result (too many paints, a bad gradient) leaves the node unchanged.
            if new != old && valid_paints(&new) {
                set_paint(&mut self.doc, id, &new);
                ops.push(Op::SetPaint { node: id, old, new });
            }
        }
        self.commit_property(ops);
    }

    pub fn add_shape(&mut self, kind: ShapeKind, world_rect: Rect) -> Option<NodeId> {
        if self.busy() {
            return None;
        }
        let r = world_rect.abs();
        if ![r.x0, r.y0, r.x1, r.y1].iter().all(|v| v.is_finite()) {
            return None;
        }
        if r.width() < MIN_SIZE && r.height() < MIN_SIZE {
            return None;
        }
        let (node_kind, base) = match kind {
            ShapeKind::Rectangle => (NodeKind::RoundedRectangle, "Rectangle"),
            ShapeKind::Ellipse => (NodeKind::Ellipse, "Ellipse"),
            ShapeKind::Polygon => (NodeKind::RegularPolygon, "Polygon"),
            ShapeKind::Star => (NodeKind::Star, "Star"),
            // A line across the box, top-left to bottom-right.
            ShapeKind::Line => return self.add_line(r.origin(), Point::new(r.x1, r.y1)),
        };
        let name = self.next_default_name(base);
        let mut new = NewNode::new(node_kind, name, Size::new(r.width(), r.height()));
        new.transform = Affine::translate((r.x0, r.y0));
        new.fills.push(Paint::Solid(Color { r: 0.5, g: 0.5, b: 0.5, a: 1.0 }));
        self.insert_new(r.center(), new)
    }

    /// Adds a 2-unit black line from `from` to `to` (world space) as one undo step and
    /// selects it. None when shorter than 1 unit, non-finite, or while dragging.
    pub fn add_line(&mut self, from: Point, to: Point) -> Option<NodeId> {
        if self.busy() {
            return None;
        }
        let v = to - from;
        if !(from.x.is_finite() && from.y.is_finite() && v.hypot().is_finite()) || v.hypot() < MIN_SIZE {
            return None;
        }
        let mut new = NewNode::new(NodeKind::Line, self.next_default_name("Line"), Size::new(v.hypot(), 0.0));
        new.transform = Affine::translate(from.to_vec2()) * Affine::rotate(v.atan2());
        let black = Color { r: 0.0, g: 0.0, b: 0.0, a: 1.0 };
        new.strokes.push(Stroke { paint: Paint::Solid(black), width: 2.0, ..Default::default() });
        self.insert_new(from, new)
    }

    /// "<base> <n>" where n is one more than the highest number already used with that
    /// base name anywhere in the document (names stay unique after deletes and loads).
    fn next_default_name(&self, base: &str) -> String {
        format!("{base} {}", self.highest_numbered(base) + 1)
    }

    fn highest_numbered(&self, base: &str) -> u64 {
        let mut max = 0;
        let mut stack = vec![self.doc.root()];
        while let Some(id) = stack.pop() {
            let Some(n) = self.doc.get(id) else { continue };
            stack.extend(n.children.iter().copied());
            if let Some(k) = numbered_suffix(&n.name, base) {
                max = max.max(k);
            }
        }
        max
    }

    /// Inserts `new` (transform given in world space) on top of the top-most artboard of the
    /// current page whose bounds contain `anchor`, else on top of the page; one undo step.
    fn insert_new(&mut self, anchor: Point, new: NewNode) -> Option<NodeId> {
        let parent = self.drop_target(anchor);
        self.insert_into(parent, new)
    }

    /// Inserts `new` (transform given in world space) on top of `parent`'s children; one
    /// undo step; selects it.
    fn insert_into(&mut self, parent: NodeId, mut new: NewNode) -> Option<NodeId> {
        let parent_world = world_transform(&self.doc, parent)?;
        new.transform = parent_world.inverse() * new.transform;
        let index = self.doc.children(parent).len();
        let id = self.doc.insert(parent, index, new).ok()?;
        let node = self.doc.get(id)?.clone();
        let before = std::mem::replace(&mut self.selection, vec![id]);
        self.commit(vec![Op::Insert { nodes: vec![node], index }], before, vec![id]);
        Some(id)
    }

    /// The top-most visible artboard of the current page whose bounds contain `anchor`, else
    /// the page.
    fn drop_target(&self, anchor: Point) -> NodeId {
        let root = self.page;
        let frame = draw_order_in(&self.doc, root).into_iter().rev().find(|id| {
            self.doc.get(*id).is_some_and(|n| n.visible)
                && is_artboard(&self.doc, *id)
                && !rf_model::in_instance(&self.doc, *id)
                && world_bounds(&self.doc, *id).is_some_and(|b| b.contains(anchor))
                && world_transform(&self.doc, *id).is_some_and(invertible)
        });
        frame.unwrap_or(root)
    }

    /// Adds a frame covering `world_rect` (corners in any order) as one undo step and selects
    /// it, named "Frame N". Inside a visible frame (the front-most one, at any depth, whose
    /// bounds contain the rect's centre) it is a nested frame there with no fill and a 1-unit
    /// grey stroke; elsewhere it is a new artboard on the current page with a white fill. None when
    /// either side is under 1 unit, for non-finite values, or while busy.
    pub fn add_frame(&mut self, world_rect: Rect) -> Option<NodeId> {
        if self.busy() {
            return None;
        }
        let r = world_rect.abs();
        if ![r.x0, r.y0, r.x1, r.y1].iter().all(|v| v.is_finite()) || r.width() < MIN_SIZE || r.height() < MIN_SIZE {
            return None;
        }
        let anchor = r.center();
        let doc = &self.doc;
        let host = draw_order_in(doc, self.page).into_iter().rev().find(|id| {
            doc.get(*id).is_some_and(|n| matches!(n.kind, NodeKind::Frame | NodeKind::Section))
                && !rf_model::in_instance(doc, *id)
                && world_bounds(doc, *id).is_some_and(|b| b.contains(anchor))
                && world_transform(doc, *id).is_some_and(invertible)
        });
        let mut new = NewNode::new(NodeKind::Frame, self.next_default_name("Frame"), Size::new(r.width(), r.height()));
        new.transform = Affine::translate((r.x0, r.y0));
        match host.filter(|h| doc.get(*h).is_some_and(|n| n.kind == NodeKind::Frame)) {
            Some(_) => {
                let grey = Color { r: 0.7, g: 0.7, b: 0.7, a: 1.0 };
                new.strokes.push(Stroke { paint: Paint::Solid(grey), width: 1.0, ..Default::default() });
            }
            None => new.fills.push(Paint::Solid(Color { r: 1.0, g: 1.0, b: 1.0, a: 1.0 })),
        }
        self.insert_into(host.unwrap_or(self.page), new)
    }

    /// Adds a text node with its top-left at `world_origin` (unrotated) and box `size`
    /// (width = wrap width, height measured by the caller) on top of the top-most artboard
    /// under the origin, else the current page; black fill; one undo step; selects it. None for empty
    /// or invalid props, an invalid size or origin, or while busy.
    pub fn add_text(&mut self, world_origin: Point, props: TextProps, size: Size) -> Option<NodeId> {
        if self.busy() || props.content.is_empty() || !valid_text(&props, size) {
            return None;
        }
        if !(world_origin.x.is_finite() && world_origin.y.is_finite()) {
            return None;
        }
        let mut new = NewNode::new(NodeKind::Text, self.next_default_name("Text"), size);
        new.transform = Affine::translate(world_origin.to_vec2());
        new.props = NodeProps::Text(props);
        new.fills.push(Paint::Solid(Color { r: 0.0, g: 0.0, b: 0.0, a: 1.0 }));
        self.insert_new(world_origin, new)
    }

    /// Replaces a text node's props and box size as one undo step. False (no step) when
    /// unchanged, `node` is not a text node, the values are invalid, or while busy.
    /// Empty content is allowed.
    pub fn set_text(&mut self, node: NodeId, props: TextProps, size: Size) -> bool {
        if self.busy() || !valid_text(&props, size) {
            return false;
        }
        let Some(old) = text_state(&self.doc, node) else { return false };
        let new = (props, size);
        if new == old {
            return false;
        }
        set_text_state(&mut self.doc, node, &new);
        let sel = self.selection.clone();
        self.commit(vec![Op::SetText { node, old, new }], sel.clone(), sel);
        true
    }

    /// Starts a typing session on text node `node`: `update_text_edit` calls change the
    /// document live; `commit_text_edit` records them as ONE undo step, `cancel_text_edit`
    /// restores the original exactly. False when `node` is not a text node or while busy.
    pub fn begin_text_edit(&mut self, node: NodeId) -> bool {
        if self.busy() {
            return false;
        }
        let Some(orig) = text_state(&self.doc, node) else { return false };
        self.text_edit = Some(TextEdit { node, orig, canvas: None });
        true
    }

    /// False (document unchanged) when no session is active or the values are invalid.
    pub fn update_text_edit(&mut self, props: TextProps, size: Size) -> bool {
        if self.text_edit.is_none() || !valid_text(&props, size) {
            return false;
        }
        self.record_text_step(text_edit::StepKind::Panel);
        let Some(edit) = &self.text_edit else { return false };
        set_text_state(&mut self.doc, edit.node, &(props, size));
        true
    }

    /// Ends the session; one undo step if anything changed. A node left with empty content
    /// is deleted in that same step (undo brings it back with its original text).
    pub fn commit_text_edit(&mut self) {
        if self.commit_created_text() {
            return;
        }
        let Some(edit) = self.text_edit.take() else { return };
        let Some(new) = text_state(&self.doc, edit.node) else { return };
        let mut ops = Vec::new();
        let empty = new.0.content.is_empty();
        if new != edit.orig {
            ops.push(Op::SetText { node: edit.node, old: edit.orig, new });
        }
        let before = self.selection.clone();
        if empty {
            let parent = self.doc.get(edit.node).and_then(|n| n.parent);
            let index = parent.and_then(|p| self.doc.children(p).iter().position(|c| *c == edit.node));
            if let (Some(index), Ok(nodes)) = (index, self.doc.remove(edit.node)) {
                ops.push(Op::Remove { nodes, index });
            }
            let doc = &self.doc;
            self.selection.retain(|id| doc.get(*id).is_some());
        }
        let after = self.selection.clone();
        self.commit(ops, before, after);
    }

    pub fn cancel_text_edit(&mut self) {
        if let Some(edit) = self.text_edit.take() {
            set_text_state(&mut self.doc, edit.node, &edit.orig);
        }
    }

    /// The node of the active text-edit session.
    pub fn text_editing(&self) -> Option<NodeId> {
        self.text_edit.as_ref().map(|e| e.node)
    }

    /// Copies each selected subtree just above its original, offset by (10,10) in world
    /// space; one undo step; the copies become the selection.
    pub fn duplicate_selection(&mut self) {
        if self.busy() {
            return;
        }
        let (ops, copies) = self.duplicate_ops(Vec2::new(10.0, 10.0));
        if copies.is_empty() {
            return;
        }
        let before = std::mem::replace(&mut self.selection, copies.clone());
        self.commit(ops, before, copies);
    }

    /// Alt-drag: copies the selection in place (as `duplicate_selection`, no offset), selects
    /// the copies and starts moving them. `end_drag` records copy and move as ONE step;
    /// `cancel_drag` removes the copies and restores the selection.
    pub fn begin_move_duplicate(&mut self) {
        if self.busy() {
            return;
        }
        let (ops, copies) = self.duplicate_ops(Vec2::ZERO);
        if copies.is_empty() {
            return;
        }
        let before = std::mem::replace(&mut self.selection, copies);
        self.begin_move();
        match &mut self.drag {
            Some(d) => (d.copies, d.selection_before) = (ops, Some(before)),
            None => {
                for op in ops.iter().rev() {
                    op.revert(&mut self.doc);
                }
                self.selection = before;
            }
        }
    }

    /// Inserts a copy of each top-level selected subtree just above its original, moved by
    /// `offset` in world space; returns the insert ops and the copies. Selection unchanged.
    fn duplicate_ops(&mut self, offset: Vec2) -> (Vec<Op>, Vec<NodeId>) {
        let (mut placed, mut copies) = (Vec::new(), Vec::new());
        // One map for all copies: an instance copied with its main links the copied main.
        let mut map = arrange::IdMap::new();
        for id in self.top_level_selection() {
            let Some(parent) = self.doc.get(id).and_then(|n| n.parent) else { continue };
            let Some(pw) = world_transform(&self.doc, parent).filter(|a| invertible(*a)) else { continue };
            let Some(pos) = self.doc.children(parent).iter().position(|c| *c == id) else { continue };
            let offset = pw.inverse() * Affine::translate(offset) * pw;
            // A default-numbered name ("Line 3") gets the next free number; others stay.
            let renamed = self.doc.get(id).and_then(|n| {
                let base = n.name.rsplit_once(' ')?.0;
                numbered_suffix(&n.name, base).map(|_| self.next_default_name(base))
            });
            let Some(copy) = self.copy_subtree(id, parent, pos + 1, offset, &mut map) else { continue };
            if let (Some(name), Some(c)) = (renamed, self.doc.get_mut(copy)) {
                c.name = name;
            }
            placed.push(pos + 1);
            copies.push(copy);
        }
        arrange::retarget(&mut self.doc, &map);
        let ops = copies.iter().zip(placed).map(|(copy, index)| Op::Insert { nodes: subtree(&self.doc, *copy), index }).collect();
        (ops, copies)
    }

    /// Copies `src`'s subtree (every field, fresh ids) as child `index` of `parent`, its root
    /// transform premultiplied by `pre`; references between copied nodes follow the copies
    /// (`arrange::clone_into`) once the caller retargets with `map`.
    fn copy_subtree(&mut self, src: NodeId, parent: NodeId, index: usize, pre: Affine, map: &mut arrange::IdMap) -> Option<NodeId> {
        let top = pre * self.doc.get(src)?.transform;
        let nodes = subtree(&self.doc, src);
        arrange::clone_tree(&mut self.doc, &nodes, parent, index, top, map)
    }

    pub fn nudge(&mut self, world_delta: Vec2) {
        if self.busy() {
            return;
        }
        self.begin_move();
        self.update_drag(world_delta);
        self.end_drag();
    }

    // ---- history ----

    /// The nodes of `ids` that exist and are on the current page.
    fn live(&self, ids: &[NodeId]) -> Vec<NodeId> {
        ids.iter().copied().filter(|id| *id != self.page && rf_scene::page_of(&self.doc, *id) == Some(self.page)).collect()
    }

    pub fn undo(&mut self) -> bool {
        if self.busy() {
            return false;
        }
        let Some(step) = self.undo.pop() else { return false };
        self.paint_edit = self.paint_edit.map(|_| None);
        for op in step.ops.iter().rev() {
            op.revert(&mut self.doc);
        }
        self.show_page(step.page_before);
        self.selection = self.live(&step.selection_before);
        self.redo.push(step);
        true
    }

    pub fn redo(&mut self) -> bool {
        if self.busy() {
            return false;
        }
        let Some(step) = self.redo.pop() else { return false };
        self.paint_edit = self.paint_edit.map(|_| None);
        for op in &step.ops {
            op.apply(&mut self.doc);
        }
        self.show_page(step.page_after);
        self.selection = self.live(&step.selection_after);
        self.undo.push(step);
        true
    }

    pub fn can_undo(&self) -> bool {
        !self.undo.is_empty()
    }

    pub fn can_redo(&self) -> bool {
        !self.redo.is_empty()
    }
}

#[cfg(test)]
mod tests;

// ---- labelled command groups and node moves (used by the MCP tool layer) ----

impl Editor {
    /// Opens a labelled group: until `end_group`, every undo step committed is merged into
    /// ONE step labelled `label`. False (nothing opened) while busy or if a group is open.
    /// Do not undo or redo while a group is open.
    pub fn begin_group(&mut self, label: &str) -> bool {
        if self.busy() || self.group.is_some() {
            return false;
        }
        self.end_paint_edit();
        let redo = std::mem::take(&mut self.redo);
        let (start, saved, selection) = (self.undo.len(), self.saved, self.selection.clone());
        self.group = Some(Group { label: label.to_string(), start, redo, saved, selection });
        true
    }

    /// Closes the open group. True when it made a step (something was committed).
    pub fn end_group(&mut self) -> bool {
        let Some(g) = self.group.take() else { return false };
        let start = g.start.min(self.undo.len());
        if start == self.undo.len() {
            self.redo = g.redo;
            return false;
        }
        let len = self.undo.len();
        if let Some(n) = self.saved.filter(|n| *n > start) {
            self.saved = (n == len).then_some(start + 1);
        }
        let steps: Vec<Step> = self.undo.drain(start..).collect();
        let selection_before = steps[0].selection_before.clone();
        let selection_after = steps[steps.len() - 1].selection_after.clone();
        let (page_before, page_after) = (steps[0].page_before, steps[steps.len() - 1].page_after);
        let ops = steps.into_iter().flat_map(|s| s.ops).collect();
        self.undo.push(Step { ops, selection_before, selection_after, page_before, page_after, label: Some(g.label) });
        true
    }

    /// Reverts and discards everything committed since `begin_group`; the document,
    /// selection, redo history and saved state are as they were then. False when no group
    /// is open.
    pub fn cancel_group(&mut self) -> bool {
        let Some(g) = self.group.take() else { return false };
        while self.undo.len() > g.start {
            let Some(step) = self.undo.pop() else { break };
            for op in step.ops.iter().rev() {
                op.revert(&mut self.doc);
            }
        }
        self.redo = g.redo;
        self.saved = g.saved;
        self.show_page(self.page);
        self.selection = self.live(&g.selection);
        self.paint_edit = self.paint_edit.map(|_| None);
        true
    }

    /// Label of the step `undo` would revert, if it was made by a group.
    pub fn undo_label(&self) -> Option<&str> {
        self.undo.last().and_then(|s| s.label.as_deref())
    }

    /// Label of the step `redo` would re-apply, if it was made by a group.
    pub fn redo_label(&self) -> Option<&str> {
        self.redo.last().and_then(|s| s.label.as_deref())
    }

    /// Steps `undo` can revert.
    pub fn undo_len(&self) -> usize {
        self.undo.len()
    }

    /// Merges the last `n` undo steps into ONE step labelled `label` (`n` = 1 relabels it):
    /// the assistant panel's request runs many groups and is undone as one. False (nothing
    /// changed) when `n` is 0 or more than the steps there are, or a group is open.
    pub fn merge_last_steps(&mut self, n: usize, label: &str) -> bool {
        if n == 0 || n > self.undo.len() || self.group.is_some() {
            return false;
        }
        let start = self.undo.len() - n;
        self.group = Some(Group { label: label.to_string(), start, redo: Vec::new(), saved: self.saved, selection: self.selection.clone() });
        // Later property sessions must not fold into the merged step.
        self.paint_edit = self.paint_edit.map(|_| None);
        self.end_group()
    }

    /// Moves `id` (with its subtree) to child `index` of `parent`, keeping its world
    /// position; `index` counts the parent's children after `id` is detached (0 = back).
    /// One undo step. False (no step) when unchanged, `id` is the root, a page or unknown,
    /// `parent` is unknown or the root, inside `id`, or has a non-invertible transform, `index`
    /// is out of range, or while busy. `parent` may be on another page (see `move_page` for
    /// pages themselves).
    pub fn move_node(&mut self, id: NodeId, parent: NodeId, index: usize) -> bool {
        if self.busy() {
            return false;
        }
        let Some(ops) = self.reparent_ops(id, parent, index) else { return false };
        // A node moved to another page leaves the selection.
        let (before, after) = (self.selection.clone(), self.live(&self.selection));
        self.selection = after.clone();
        self.commit(ops, before, after);
        true
    }
}

#[cfg(test)]
mod group_tests;

#[cfg(test)]
mod structure_tests;

#[cfg(test)]
mod shape_tests;

#[cfg(test)]
mod image_tests;

#[cfg(test)]
mod guide_tests;

#[cfg(test)]
mod wave4_tests;

#[cfg(test)]
mod layout_tests;

#[cfg(test)]
mod style_tests;
