//! Pointer and keyboard state machine. Takes plain values (logical-pixel positions,
//! buttons, modifiers) so it can be tested without a window or GPU.

use kurbo::{Point, Rect, Vec2};
use rf_editor::{handle_at, AlignMode, Axis, BoolOp, Editor, Handle, ResizeOpts, ShapeKind, ZOrder};
use rf_model::{Guide, GuideAxis, NodeId};
use rf_render::{Draft, GuideMark, Overlay};
use rf_scene::snap::{self, Edges, Snap, SnapTargets};
use rf_scene::{hit_test_in, is_artboard, is_container, is_page_or_root, node_bounds, select_target_in, world_bounds, Viewport};
use std::time::{Duration, Instant};

use crate::text;

mod vector;
mod text_input;
mod inspect;
pub use inspect::READ_ONLY;
mod prototype;
pub use prototype::Pick;
mod rotate;
mod spacing;
pub use text_input::{ImeIn, TextKey};

/// A press that moves less than this (screen pixels) is a click.
const CLICK_SLOP_PX: f64 = 3.0;
/// Hit tolerance around node outlines, screen pixels.
const HIT_PX: f64 = 4.0;
/// Grab distance around resize handles, screen pixels.
const HANDLE_GRAB_PX: f64 = 6.0;
/// Zoom factor per logical pixel of Ctrl+scroll: exp(40 * 0.0025) ≈ 1.105 per notch.
const ZOOM_PER_PX: f64 = 0.0025;
/// Two clicks this close in time and space (screen pixels) are a double-click.
const DOUBLE_CLICK: Duration = Duration::from_millis(500);
const DOUBLE_CLICK_PX: f64 = 4.0;
/// Thickness of the rulers along the canvas's top and left edges, logical pixels.
pub const RULER_PX: f64 = 20.0;
/// Nodes this far (screen pixels) outside the visible canvas still count as snap targets.
const SNAP_MARGIN_PX: f64 = 200.0;

/// Fill swatches in the properties panel: near-black, white, red, green, blue, yellow.
pub const PALETTE: [[u8; 3]; 6] = [
    [0x1A, 0x1A, 0x1A],
    [0xFF, 0xFF, 0xFF],
    [0xE6, 0x38, 0x36],
    [0x33, 0xA8, 0x54],
    [0x1F, 0x78, 0xE6],
    [0xFA, 0xC2, 0x2E],
];

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Tool {
    Select,
    Frame,
    /// Draws a section on the page.
    Section,
    Rectangle,
    Ellipse,
    Polygon,
    Star,
    Line,
    Text,
    Pen,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Button {
    Left,
    Middle,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Mods {
    pub shift: bool,
    pub ctrl: bool,
    pub alt: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum KeyIn {
    /// A printable key, lower-cased.
    Char(char),
    Escape,
    Delete,
    Left,
    Right,
    Up,
    Down,
    Tab,
    Enter,
    PageUp,
    PageDown,
    F1,
}

/// A file command for the app to perform; the state machine itself never touches dialogs or disk.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FileAction {
    Save,
    SaveAs,
    Open,
    New,
    ExportPng,
}

/// Ctrl+S, Ctrl+Shift+S, Ctrl+O, Ctrl+N, Ctrl+Shift+E.
pub fn file_action(key: KeyIn, mods: Mods) -> Option<FileAction> {
    if !mods.ctrl {
        return None;
    }
    match (key, mods.shift) {
        (KeyIn::Char('s'), false) => Some(FileAction::Save),
        (KeyIn::Char('s'), true) => Some(FileAction::SaveAs),
        (KeyIn::Char('o'), false) => Some(FileAction::Open),
        (KeyIn::Char('n'), false) => Some(FileAction::New),
        (KeyIn::Char('e'), true) => Some(FileAction::ExportPng),
        _ => None,
    }
}

/// A command the app runs itself, because it needs the clipboard or the canvas size.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AppCommand {
    Copy,
    Cut,
    Paste,
    PasteInPlace,
    ZoomIn,
    ZoomOut,
    Zoom100,
    ZoomFit,
}

/// Ctrl+C / X / V, Ctrl+Shift+V; Ctrl+0 (100%), Ctrl+1 (fit), Ctrl+= or Ctrl++ / Ctrl+-.
pub fn app_command(key: KeyIn, mods: Mods) -> Option<AppCommand> {
    if !mods.ctrl || mods.alt {
        return None;
    }
    Some(match (key, mods.shift) {
        (KeyIn::Char('c'), false) => AppCommand::Copy,
        (KeyIn::Char('x'), false) => AppCommand::Cut,
        (KeyIn::Char('v'), false) => AppCommand::Paste,
        (KeyIn::Char('v'), true) => AppCommand::PasteInPlace,
        (KeyIn::Char('0'), false) => AppCommand::Zoom100,
        (KeyIn::Char('1'), false) => AppCommand::ZoomFit,
        // '+' is Shift+'=' on many layouts.
        (KeyIn::Char('=' | '+'), _) => AppCommand::ZoomIn,
        (KeyIn::Char('-'), false) => AppCommand::ZoomOut,
        _ => return None,
    })
}

/// An editing command from a key, the Edit menu or the align buttons (`Input::run`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum EditCmd {
    Align(AlignMode),
    Distribute(Axis),
    Flip(Axis),
    Order(ZOrder),
    Group,
    Ungroup,
    Duplicate,
    Delete,
    /// Union, subtract, intersect or exclude the selection into one vector.
    Boolean(BoolOp),
    /// Use the selection as a mask, or stop.
    Mask,
    Flatten,
    OutlineStroke,
    /// Show or hide the rotation origin handle.
    RotationOrigin,
    /// The selection becomes a main component (`components_panel`).
    CreateComponent,
    /// The selected instances become plain frames.
    Detach,
    /// Select the main component of the selected instance (its page shown).
    GoToMain,
    /// Clear the overrides of the selected instance nodes.
    ResetOverrides,
}

/// Alt+A / D / W / S align left / right / top / bottom, Alt+H / Alt+V horizontal centres /
/// vertical middles, Alt+Shift+H / V distribute; Shift+H / V flip; Ctrl+] / Ctrl+[ forward /
/// backward, ] / [ front / back; Ctrl+G group, Ctrl+Shift+G ungroup; Ctrl+D duplicate;
/// Ctrl+Alt+U / I / X union / intersect / exclude, Ctrl+Alt+M mask, Ctrl+E flatten,
/// Ctrl+Shift+O outline stroke.
pub fn edit_command(key: KeyIn, mods: Mods) -> Option<EditCmd> {
    let KeyIn::Char(c) = key else { return None };
    Some(match (c, mods.ctrl, mods.shift, mods.alt) {
        ('a', false, false, true) => EditCmd::Align(AlignMode::Left),
        ('d', false, false, true) => EditCmd::Align(AlignMode::Right),
        ('w', false, false, true) => EditCmd::Align(AlignMode::Top),
        ('s', false, false, true) => EditCmd::Align(AlignMode::Bottom),
        ('h', false, false, true) => EditCmd::Align(AlignMode::HCenter),
        ('v', false, false, true) => EditCmd::Align(AlignMode::VMiddle),
        ('h', false, true, true) => EditCmd::Distribute(Axis::Horizontal),
        ('v', false, true, true) => EditCmd::Distribute(Axis::Vertical),
        ('h', false, true, false) => EditCmd::Flip(Axis::Horizontal),
        ('v', false, true, false) => EditCmd::Flip(Axis::Vertical),
        (']', true, false, false) => EditCmd::Order(ZOrder::Forward),
        ('[', true, false, false) => EditCmd::Order(ZOrder::Backward),
        (']', false, false, false) => EditCmd::Order(ZOrder::Front),
        ('[', false, false, false) => EditCmd::Order(ZOrder::Back),
        ('g', true, false, false) => EditCmd::Group,
        ('g', true, true, false) => EditCmd::Ungroup,
        ('d', true, false, false) => EditCmd::Duplicate,
        ('u', true, false, true) => EditCmd::Boolean(BoolOp::Union),
        ('i', true, false, true) => EditCmd::Boolean(BoolOp::Intersect),
        ('x', true, false, true) => EditCmd::Boolean(BoolOp::Exclude),
        ('m', true, false, true) => EditCmd::Mask,
        ('e', true, false, false) => EditCmd::Flatten,
        ('o', true, true, false) => EditCmd::OutlineStroke,
        ('o', false, true, false) => EditCmd::RotationOrigin,
        ('k', true, false, true) => EditCmd::CreateComponent,
        ('b', true, false, true) => EditCmd::Detach,
        _ => return None,
    })
}

/// View settings from the View menu and its shortcuts; kept for the session only.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ViewOpts {
    pub rulers: bool,
    pub guides: bool,
    pub grids: bool,
    pub snap_objects: bool,
    pub snap_pixels: bool,
    /// Colour-blindness preview of the canvas.
    pub colour_vision: Option<rf_render::ColourVision>,
}

impl Default for ViewOpts {
    fn default() -> Self {
        ViewOpts { rulers: true, guides: true, grids: true, snap_objects: true, snap_pixels: true, colour_vision: None }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ViewToggle {
    Rulers,
    Guides,
    LayoutGrids,
    SnapObjects,
    SnapPixels,
    /// That colour-blindness preview, or none when it is already on.
    ColourVision(rf_render::ColourVision),
}

/// Shift+R rulers, Ctrl+; guides, Ctrl+' layout grids.
pub fn view_toggle(key: KeyIn, mods: Mods) -> Option<ViewToggle> {
    let KeyIn::Char(c) = key else { return None };
    match (c, mods.ctrl, mods.shift, mods.alt) {
        ('r', false, true, false) => Some(ViewToggle::Rulers),
        (';', true, false, false) => Some(ViewToggle::Guides),
        ('\'', true, false, false) => Some(ViewToggle::LayoutGrids),
        _ => None,
    }
}

/// What a label on the canvas measures (its colour).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LabelKind {
    /// Alt distance measurement.
    Measure,
    /// Equal-spacing gap.
    Gap,
    /// Position of the guide being dragged.
    Guide,
    /// A flow's starting point (wave 6, Prototype tab).
    Flow,
    /// A section's name, drawn as plain text with its bottom-left corner at the label's point.
    Section,
}

/// A number drawn on the canvas next to the overlay (by the UI painter, so it stays crisp).
#[derive(Debug, Clone, PartialEq)]
pub struct Label {
    /// World point the label is centred on.
    pub at: Point,
    pub text: String,
    pub kind: LabelKind,
}

/// Snapping data for the drag in progress, collected once when it starts.
struct DragSnap {
    /// Selection bounds when a move or resize started; for a new shape, the press point.
    start: Rect,
    targets: SnapTargets,
}

/// A length as a label: whole numbers plainly, otherwise up to two decimals.
fn length_text(v: f64) -> String {
    let r = (v * 100.0).round() / 100.0;
    if r == r.trunc() {
        format!("{r:.0}")
    } else {
        format!("{r}")
    }
}

/// -1, 0 or 1 per axis: which edges a resize handle moves.
fn handle_dirs(h: Handle) -> (i8, i8) {
    match h {
        Handle::TopLeft => (-1, -1),
        Handle::Top => (0, -1),
        Handle::TopRight => (1, -1),
        Handle::Right => (1, 0),
        Handle::BottomRight => (1, 1),
        Handle::Bottom => (0, 1),
        Handle::BottomLeft => (-1, 1),
        Handle::Left => (-1, 0),
    }
}

fn dir_edges(dir: i8) -> Edges {
    match dir {
        1 => Edges::HI,
        -1 => Edges::LO,
        _ => Edges::NONE,
    }
}

/// What a left press will do once it becomes a drag (or a click).
#[derive(Debug, Clone, Copy, PartialEq)]
enum Press {
    /// Move the selection; on click, `click` again (to narrow a multi-selection).
    Move { reclick: bool },
    Resize(Handle),
    Marquee,
    Draw(ShapeKind),
    /// Frame tool: an artboard, or a nested frame inside one.
    Frame,
    /// Section tool: a section on the page.
    Section,
    /// Text tool: a click makes an auto-width box, a drag sets the wrap width.
    Text,
    /// A new guide out of a ruler (`index` None) or an existing guide being dragged.
    Guide { axis: GuideAxis, index: Option<usize> },
    /// An auto-layout frame's padding or gap handle (`input/spacing.rs`), from `value`.
    Spacing { frame: NodeId, which: spacing::Spacing, value: f64 },
    /// Turning the selection about `centre`; `initial` is its rotation at the press, degrees.
    Rotate { centre: Point, initial: f64 },
    /// Moving the rotation origin handle.
    Origin,
}

#[derive(Debug, Clone, Copy, PartialEq)]
enum Gesture {
    Idle,
    Pan(Button),
    /// `mods`: held at the press.
    Left { start: Point, press: Press, dragging: bool, mods: Mods },
}

pub struct Input {
    pub editor: Editor,
    /// Logical pixels.
    pub view: Viewport,
    pub tool: Tool,
    gesture: Gesture,
    space: bool,
    /// Modifiers currently held (kept live so Shift can snap a line mid-drag).
    mods: Mods,
    /// Last cursor position, logical pixels.
    cursor: Point,
    /// Where and when the last click (press and release without a drag) ended.
    last_click: Option<(Point, Instant)>,
    /// Set when the properties panel's text field should take the keyboard (a new text node,
    /// or a double-click on one); the app clears it once a UI frame has seen it.
    pub focus_text: bool,
    /// A short message for the status area (a refused command); cleared by the next input.
    pub notice: Option<String>,
    /// View settings (rulers, guides, grids, snapping).
    pub opts: ViewOpts,
    /// The canvas area, logical pixels; empty until the app has laid out its panels (then
    /// there are no rulers to hit and snap targets are not limited to the visible area).
    pub canvas: Rect,
    snap: Option<DragSnap>,
    /// The selected guide (index into the current page's guides): Delete removes it.
    guide_sel: Option<usize>,
    /// The page `view` belongs to, and the views of the other pages shown before.
    view_page: NodeId,
    views: std::collections::HashMap<NodeId, Viewport>,
    /// The pen tool's path in progress and vector edit mode (`input/vector.rs`).
    vector: vector::VectorState,
    /// On-canvas text editing: blink, selecting drags, multi-clicks (`input/text_input.rs`).
    text: text_input::CanvasText,
    /// Inspect mode (`input/inspect.rs`): the canvas only selects, hovers, zooms and pans.
    pub inspect: bool,
    /// Inspect mode: the layer under the pointer.
    hover: Option<NodeId>,
    /// The rotation origin handle, while it is shown (`input/rotate.rs`).
    origin: Option<rotate::Origin>,
    /// The Prototype tab is shown: connections on the canvas (`input/prototype.rs`).
    pub prototype: bool,
    proto: prototype::ProtoState,
}

impl Input {
    pub fn new(editor: Editor, view: Viewport) -> Self {
        let mods = Mods::default();
        let view_page = editor.current_page();
        Self {
            editor,
            view,
            tool: Tool::Select,
            gesture: Gesture::Idle,
            space: false,
            mods,
            cursor: Point::ZERO,
            last_click: None,
            focus_text: false,
            notice: None,
            opts: ViewOpts::default(),
            canvas: Rect::ZERO,
            snap: None,
            guide_sel: None,
            view_page,
            views: std::collections::HashMap::new(),
            vector: vector::VectorState::default(),
            text: text_input::CanvasText::default(),
            inspect: false,
            hover: None,
            origin: None,
            prototype: false,
            proto: prototype::ProtoState::default(),
        }
    }

    /// Flips one view setting.
    pub fn toggle(&mut self, t: ViewToggle) {
        let o = &mut self.opts;
        match t {
            ViewToggle::Rulers => o.rulers = !o.rulers,
            ViewToggle::Guides => o.guides = !o.guides,
            ViewToggle::LayoutGrids => o.grids = !o.grids,
            ViewToggle::SnapObjects => o.snap_objects = !o.snap_objects,
            ViewToggle::SnapPixels => o.snap_pixels = !o.snap_pixels,
            ViewToggle::ColourVision(k) => o.colour_vision = (o.colour_vision != Some(k)).then_some(k),
        }
        if !o.guides {
            self.guide_sel = None;
        }
    }

    /// The selected guide, if it still exists.
    pub fn selected_guide(&self) -> Option<usize> {
        self.guide_sel.filter(|i| *i < self.editor.guides().len())
    }

    /// Commits an open text-edit session (an empty text node is deleted with it). While a
    /// session is open the editor ignores clicks, drags, undo and commands, so this runs
    /// before every canvas press, canvas key and tool change here, and before every UI
    /// action except text edits (`App::apply`).
    pub fn end_text_edit(&mut self) {
        self.editor.commit_text_edit();
        self.text = text_input::CanvasText::default();
    }

    pub fn set_tool(&mut self, tool: Tool) {
        if self.inspect && tool != Tool::Select {
            self.notice = Some(READ_ONLY.into());
            return;
        }
        self.end_text_edit();
        if tool != Tool::Pen {
            self.finish_pen();
        }
        self.leave_vector_edit();
        self.tool = tool;
    }

    /// Cursor position and the size being dragged, for the status bar; else the last notice.
    pub fn status(&self) -> Option<String> {
        let Gesture::Left { start, press, dragging: true, .. } = self.gesture else { return self.notice.clone() };
        let at = self.world(self.cursor);
        let size = match press {
            Press::Guide { axis, .. } => return Some(format!("Guide {}", length_text(self.guide_pos(axis)))),
            Press::Move { .. } | Press::Resize(_) => self.editor.selection_bounds()?.size(),
            Press::Rotate { .. } | Press::Origin => return self.notice.clone(),
            _ => Rect::from_points(self.world(start), at).size(),
        };
        Some(format!("X {:.0}  Y {:.0}   {:.0} × {:.0}", at.x, at.y, size.width, size.height))
    }

    /// Tool, zoom and undo/redo state as text (the window title before the UI panels).
    #[cfg(test)]
    pub fn title(&self) -> String {
        let mut t = format!("rf — {:?} — {:.0}%", self.tool, self.view.zoom * 100.0);
        if self.editor.can_undo() {
            t.push_str("  · undo");
        }
        if self.editor.can_redo() {
            t.push_str("  · redo");
        }
        t
    }

    #[cfg(test)]
    pub fn overlay(&self) -> Overlay {
        self.overlay_and_labels().0
    }

    /// The overlay and the numbers drawn beside it: distances, gaps, the dragged guide.
    pub fn overlay_and_labels(&self) -> (Overlay, Vec<Label>) {
        let mut o = Overlay { selection: self.editor.selection_bounds(), ..Default::default() };
        let mut labels = Vec::new();
        let dragged_guide = match self.gesture {
            Gesture::Left { press: Press::Guide { index, .. }, dragging: true, .. } => index,
            _ => None,
        };
        if self.opts.guides {
            let sel = self.selected_guide();
            for (i, g) in self.editor.guides().iter().enumerate().filter(|(i, _)| Some(*i) != dragged_guide) {
                o.guides.push(GuideMark { axis: g.axis, position: g.position, active: sel == Some(i) });
            }
        }
        o.origin = match self.gesture {
            Gesture::Left { press: Press::Rotate { centre, .. }, dragging: true, .. } => Some(centre),
            _ => self.origin_handle(),
        };
        if self.opts.grids {
            o.grids = self.layout_grids();
        }
        if let Gesture::Left { start, press, dragging: true, .. } = self.gesture {
            let rect = Rect::from_points(self.world(start), self.world(self.cursor));
            match press {
                Press::Marquee => o.marquee = Some(rect),
                // Exactly the box pointer_up will create.
                Press::Draw(ShapeKind::Ellipse) => o.draft = Some(Draft::Ellipse(self.draw_rect(start, self.cursor))),
                Press::Draw(ShapeKind::Rectangle | ShapeKind::Polygon | ShapeKind::Star) | Press::Frame | Press::Section => {
                    o.draft = Some(Draft::Rectangle(self.draw_rect(start, self.cursor)));
                }
                Press::Text => o.draft = Some(Draft::Rectangle(self.text_rect(start, self.cursor))),
                // Exactly the segment pointer_up will create.
                Press::Draw(ShapeKind::Line) => {
                    let (a, b) = self.line_points(start, self.cursor);
                    o.draft = Some(Draft::Line(a, b));
                }
                Press::Move { .. } | Press::Resize(_) => {
                    let (_, s) = self.drag_delta(press, self.world(self.cursor) - self.world(start));
                    o.snap_lines = s.lines;
                    for g in s.gaps {
                        o.gaps.push(g.line);
                        labels.push(Label { at: g.line.midpoint(), text: length_text(g.value), kind: LabelKind::Gap });
                    }
                }
                // Drawn by `spacing_marks`.
                Press::Spacing { .. } => {}
                Press::Rotate { .. } | Press::Origin => {}
                Press::Guide { axis, .. } => {
                    let position = self.guide_pos(axis);
                    o.guides.push(GuideMark { axis, position, active: true });
                    let zero = self.ruler_origin();
                    let shown = match axis {
                        GuideAxis::X => position - zero.x,
                        GuideAxis::Y => position - zero.y,
                    };
                    let at = self.world(self.cursor + Vec2::new(24.0, 16.0));
                    labels.push(Label { at, text: length_text(shown), kind: LabelKind::Guide });
                }
            }
            let line_angle = press == Press::Draw(ShapeKind::Line) && self.mods.shift;
            if matches!(press, Press::Draw(_) | Press::Frame | Press::Section | Press::Text) && !line_angle {
                o.snap_lines = self.snap_point(self.world(self.cursor)).1.lines;
            }
        }
        for m in self.measurements() {
            o.measures.push(m.line);
            labels.push(Label { at: m.line.midpoint(), text: length_text(m.value), kind: LabelKind::Measure });
        }
        if self.inspect {
            self.inspect_marks(&mut o, &mut labels);
        }
        self.spacing_marks(&mut o, &mut labels);
        self.section_labels(&mut labels);
        if self.prototype && !self.inspect {
            o.proto = Some(self.proto_marks(&mut labels));
        }
        if let Some(v) = self.vector_marks() {
            // Edit mode shows the points instead of the selection box.
            if self.vector_editing().is_some() {
                o.selection = None;
            }
            o.vector = Some(v);
        }
        (o, labels)
    }

    /// The name of every section of the page, above its top-left corner.
    fn section_labels(&self, labels: &mut Vec<Label>) {
        let doc = self.editor.doc();
        for &id in doc.children(self.editor.current_page()) {
            let Some(n) = doc.get(id).filter(|n| n.kind == rf_model::NodeKind::Section && n.visible) else { continue };
            if let Some(b) = world_bounds(doc, id) {
                labels.push(Label { at: b.origin(), text: n.name.clone(), kind: LabelKind::Section });
            }
        }
    }

    /// Alt held (always in Inspect mode) over another node (or the selection's parent
    /// container), nothing dragged: the distances between the selection's box and its box.
    fn measurements(&self) -> Vec<snap::Measure> {
        if !(self.mods.alt || self.inspect) || self.gesture != Gesture::Idle || self.tool != Tool::Select {
            return Vec::new();
        }
        let Some(sel) = self.editor.selection_bounds() else { return Vec::new() };
        let doc = self.editor.doc();
        let world = self.world(self.cursor);
        let selection = self.editor.selection();
        // Inspect mode measures to the hovered (deepest) layer, the one outlined.
        let under = if self.inspect { self.hover } else { self.target(world, self.mods.ctrl) };
        let other = under.filter(|id| !selection.contains(id)).or_else(|| {
            let parent = doc.get(*selection.first()?)?.parent?;
            (!is_page_or_root(doc, parent) && node_bounds(doc, parent)?.contains(world)).then_some(parent)
        });
        other.and_then(|id| node_bounds(doc, id)).map_or_else(Vec::new, |b| snap::measure(sel, b))
    }

    /// Layout grids of the visible frames that have any, over their world bounds.
    fn layout_grids(&self) -> Vec<rf_render::GridMark> {
        let doc = self.editor.doc();
        let visible = self.visible_world();
        let mut out = Vec::new();
        for id in rf_scene::draw_order_in(doc, self.editor.current_page()) {
            let Some(n) = doc.get(id).filter(|n| !n.layout_grids.is_empty()) else { continue };
            let Some(frame) = world_bounds(doc, id) else { continue };
            if visible.is_some_and(|v| v.intersect(frame).area() <= 0.0) {
                continue;
            }
            for g in &n.layout_grids {
                let c = g.color;
                let shape = match g.kind {
                    rf_model::GridKind::Cells => rf_render::GridShape::Cells(g.cell),
                    rf_model::GridKind::Columns => rf_render::GridShape::Columns(g.tracks(frame.x0, frame.width())),
                    rf_model::GridKind::Rows => rf_render::GridShape::Rows(g.tracks(frame.y0, frame.height())),
                };
                out.push(rf_render::GridMark { frame, shape, color: vello::peniko::Color::new([c.r, c.g, c.b, c.a]) });
            }
        }
        out
    }

    /// Ruler zero: the top-left corner of the artboard holding the whole selection when
    /// there is exactly one such artboard, else the document origin.
    pub fn ruler_origin(&self) -> Point {
        let doc = self.editor.doc();
        let board = |id: NodeId| {
            let mut cur = id;
            loop {
                let p = doc.get(cur)?.parent?;
                if is_page_or_root(doc, p) {
                    return is_artboard(doc, cur).then_some(cur);
                }
                cur = p;
            }
        };
        let mut boards = self.editor.selection().iter().map(|id| board(*id));
        match boards.next().flatten() {
            Some(b) if boards.all(|x| x == Some(b)) => world_bounds(doc, b).map_or(Point::ZERO, |r| r.origin()),
            _ => Point::ZERO,
        }
    }

    /// (objects, pixel grid): which snapping applies now; Ctrl held turns both off.
    fn snapping(&self) -> (bool, bool) {
        let on = !self.mods.ctrl;
        (on && self.opts.snap_objects, on && self.opts.snap_pixels)
    }

    /// Snap targets inside `parent` for a drag of `dragged`: siblings, the parent frame's
    /// edges, visible guides and layout grids.
    fn targets(&self, parent: NodeId, dragged: &[NodeId]) -> SnapTargets {
        let doc = self.editor.doc();
        let mut t = snap::collect_targets(doc, parent, dragged, self.visible_world());
        if self.opts.guides {
            for g in self.editor.guides() {
                t.add_guide(*g);
            }
        }
        // The layout grids of the frame the drag happens in.
        if let (true, Some(n), Some(frame)) = (self.opts.grids, doc.get(parent), world_bounds(doc, parent)) {
            for g in &n.layout_grids {
                t.add_grid(frame, g);
            }
        }
        t
    }

    /// The visible canvas in world space, widened by `SNAP_MARGIN_PX`; `None` before the
    /// canvas is known.
    fn visible_world(&self) -> Option<Rect> {
        let c = self.canvas;
        if c.width() <= 0.0 || c.height() <= 0.0 {
            return None;
        }
        let c = c.inflate(SNAP_MARGIN_PX, SNAP_MARGIN_PX);
        Some(Rect::from_points(self.world(c.origin()), self.world(Point::new(c.x1, c.y1))))
    }

    /// Snap data for the move or resize that just started.
    fn move_snap(&self) -> Option<DragSnap> {
        let start = self.editor.selection_bounds()?;
        let sel = self.editor.selection();
        let parent = self.editor.doc().get(*sel.first()?)?.parent?;
        Some(DragSnap { start, targets: self.targets(parent, sel) })
    }

    fn resize_opts(&self) -> ResizeOpts {
        ResizeOpts { keep_aspect: self.mods.shift, from_centre: self.mods.alt }
    }

    /// The world delta to give the editor for a move or resize dragged by `raw`, after
    /// object snapping and then the pixel grid, with what snapped (for the smart guides).
    /// A pure function of the drag state, so the preview and the release agree.
    fn drag_delta(&self, press: Press, raw: Vec2) -> (Vec2, Snap) {
        let Some(ds) = &self.snap else { return (raw, Snap::default()) };
        let (objects, pixels) = self.snapping();
        let thr = snap::snap_threshold(self.view.zoom);
        let b = ds.start;
        match press {
            Press::Move { .. } => {
                let s = if objects { snap::snap_rect(b + raw, Edges::ALL, Edges::ALL, &ds.targets, thr, true) } else { Snap::default() };
                let mut d = raw + s.offset;
                if pixels {
                    if !s.x {
                        d.x = (b.x0 + d.x).round() - b.x0;
                    }
                    if !s.y {
                        d.y = (b.y0 + d.y).round() - b.y0;
                    }
                }
                (d, s)
            }
            Press::Resize(h) => {
                let (hx, hy) = handle_dirs(h);
                let opts = self.resize_opts();
                let k = if opts.from_centre { 2.0 } else { 1.0 };
                let (w, ht) = (b.width(), b.height());
                let aspect = opts.keep_aspect && hx != 0 && hy != 0 && w > 1e-9 && ht > 1e-9;
                // Scale factor of one axis for a delta, and back: as `rf_editor` resizes.
                let scale = |dir: i8, len: f64, delta: f64| (len + f64::from(dir) * delta * k) / len;
                let delta_for = |dir: i8, len: f64, s: f64| (s * len - len) / (f64::from(dir) * k);
                // With the aspect locked, the axis pulled further sets the size: snap that one.
                let x_dom = (scale(hx, w, raw.x) - 1.0).abs() >= (scale(hy, ht, raw.y) - 1.0).abs();
                let ex = if aspect && !x_dom { Edges::NONE } else { dir_edges(hx) };
                let ey = if aspect && x_dom { Edges::NONE } else { dir_edges(hy) };
                let mut moved = b;
                match hx {
                    1 => (moved.x1, moved.x0) = (b.x1 + raw.x, if opts.from_centre { b.x0 - raw.x } else { b.x0 }),
                    -1 => (moved.x0, moved.x1) = (b.x0 + raw.x, if opts.from_centre { b.x1 - raw.x } else { b.x1 }),
                    _ => {}
                }
                match hy {
                    1 => (moved.y1, moved.y0) = (b.y1 + raw.y, if opts.from_centre { b.y0 - raw.y } else { b.y0 }),
                    -1 => (moved.y0, moved.y1) = (b.y0 + raw.y, if opts.from_centre { b.y1 - raw.y } else { b.y1 }),
                    _ => {}
                }
                let s = if objects { snap::snap_rect(moved, ex, ey, &ds.targets, thr, false) } else { Snap::default() };
                let mut d = raw + s.offset;
                if pixels {
                    // The dragged edge lands on a whole unit.
                    if ex != Edges::NONE && !s.x {
                        let e = if hx > 0 { b.x1 } else { b.x0 };
                        d.x = (e + d.x).round() - e;
                    }
                    if ey != Edges::NONE && !s.y {
                        let e = if hy > 0 { b.y1 } else { b.y0 };
                        d.y = (e + d.y).round() - e;
                    }
                }
                if aspect {
                    // The other axis follows at exactly the same scale.
                    if x_dom {
                        d.y = delta_for(hy, ht, scale(hx, w, d.x));
                    } else {
                        d.x = delta_for(hx, w, scale(hy, ht, d.y));
                    }
                }
                (d, s)
            }
            _ => (raw, Snap::default()),
        }
    }

    /// A point of a shape being created (its corner) after object snapping and the pixel grid.
    fn snap_point(&self, p: Point) -> (Point, Snap) {
        let (objects, pixels) = self.snapping();
        let s = match &self.snap {
            Some(ds) if objects => {
                let thr = snap::snap_threshold(self.view.zoom);
                snap::snap_rect(Rect::from_points(p, p), Edges::LO, Edges::LO, &ds.targets, thr, false)
            }
            _ => Snap::default(),
        };
        let mut q = p + s.offset;
        if pixels {
            if !s.x {
                q.x = q.x.round();
            }
            if !s.y {
                q.y = q.y.round();
            }
        }
        (q, s)
    }

    /// The box of a text drag from `start` to `end` (screen), corners snapped.
    fn text_rect(&self, start: Point, end: Point) -> Rect {
        Rect::from_points(self.snap_point(self.world(start)).0, self.snap_point(self.world(end)).0)
    }

    /// The segment of a line drag: snapped ends, or with Shift the 45-degree angle.
    fn line_points(&self, start: Point, end: Point) -> (Point, Point) {
        let a = self.snap_point(self.world(start)).0;
        let b = if self.mods.shift { self.world(end) } else { self.snap_point(self.world(end)).0 };
        (a, self.line_end(a, b))
    }

    /// World position on `axis` of a guide dragged to the cursor (whole units with the
    /// pixel grid on).
    fn guide_pos(&self, axis: GuideAxis) -> f64 {
        let w = self.world(self.cursor);
        let v = match axis {
            GuideAxis::X => w.x,
            GuideAxis::Y => w.y,
        };
        if self.snapping().1 {
            v.round()
        } else {
            v
        }
    }

    /// The ruler under `screen`: the top ruler makes horizontal guides (Y), the left one
    /// vertical guides (X); the corner where they meet makes none.
    fn ruler_axis(&self, screen: Point) -> Option<GuideAxis> {
        let c = self.canvas;
        if !self.opts.rulers || c.width() <= 0.0 || !c.contains(screen) {
            return None;
        }
        match (screen.y < c.y0 + RULER_PX, screen.x < c.x0 + RULER_PX) {
            (true, false) => Some(GuideAxis::Y),
            (false, true) => Some(GuideAxis::X),
            _ => None,
        }
    }

    /// `screen` is on (or beyond) the ruler that guides of `axis` come out of.
    fn over_ruler(&self, screen: Point, axis: GuideAxis) -> bool {
        let c = self.canvas;
        self.opts.rulers
            && c.width() > 0.0
            && match axis {
                GuideAxis::X => screen.x < c.x0 + RULER_PX,
                GuideAxis::Y => screen.y < c.y0 + RULER_PX,
            }
    }

    /// The visible guide nearest `world` within the hit tolerance.
    fn guide_at(&self, world: Point) -> Option<usize> {
        if !self.opts.guides {
            return None;
        }
        let tol = self.px_to_world(HIT_PX);
        let dist = |g: &Guide| match g.axis {
            GuideAxis::X => (world.x - g.position).abs(),
            GuideAxis::Y => (world.y - g.position).abs(),
        };
        let guides = self.editor.guides();
        (0..guides.len()).filter(|i| dist(&guides[*i]) <= tol).min_by(|a, b| dist(&guides[*a]).total_cmp(&dist(&guides[*b])))
    }

    /// Release of a guide press: a drag out of a ruler adds a guide, a drag of a guide
    /// moves it (or removes it when dropped on its ruler), a click selects it.
    fn finish_guide(&mut self, axis: GuideAxis, index: Option<usize>, dragging: bool, screen: Point) {
        let position = self.guide_pos(axis);
        let off = self.over_ruler(screen, axis);
        match (index, dragging) {
            (None, true) if !off => {
                if self.editor.add_guide(Guide { axis, position }) {
                    self.opts.guides = true;
                }
            }
            (Some(i), true) if off => _ = self.editor.remove_guide(i),
            (Some(i), true) => {
                self.editor.move_guide(i, position);
                self.guide_sel = Some(i);
            }
            (Some(i), false) => {
                self.guide_sel = Some(i);
                self.editor.clear_selection();
            }
            _ => {}
        }
    }

    /// End point of a line drawn from `a` towards `b`; with Shift held, the angle snaps to
    /// a multiple of 45 degrees (length kept).
    fn line_end(&self, a: Point, b: Point) -> Point {
        if !self.mods.shift {
            return b;
        }
        let v = b - a;
        let step = std::f64::consts::FRAC_PI_4;
        let angle = (v.atan2() / step).round() * step;
        a + Vec2::from_angle(angle) * v.hypot()
    }

    /// World box of a shape dragged from `start` to `end` (screen): with Shift held its sides
    /// are equal (the longer one wins), with Alt `start` is its centre.
    /// Both corners are snapped (`snap_point`) first.
    fn draw_rect(&self, start: Point, end: Point) -> Rect {
        let a = self.snap_point(self.world(start)).0;
        let mut d = self.snap_point(self.world(end)).0 - a;
        if self.mods.shift {
            let m = d.x.abs().max(d.y.abs());
            d = Vec2::new(m.copysign(d.x), m.copysign(d.y));
        }
        if self.mods.alt {
            Rect::from_points(a - d, a + d)
        } else {
            Rect::from_points(a, a + d)
        }
    }

    /// Current modifier state; returns true so a line preview can re-snap (a move or resize
    /// in progress is re-applied: Shift keeps the aspect ratio, Alt resizes about the
    /// centre, Ctrl turns snapping off).
    pub fn set_mods(&mut self, mods: Mods) -> bool {
        self.mods = mods;
        if matches!(self.gesture, Gesture::Left { press: Press::Resize(_) | Press::Move { .. }, dragging: true, .. }) {
            self.pointer_move(self.cursor);
        }
        true
    }

    /// The entered container: the parent of the (first) selected node when that is a group
    /// or a nested frame. Clicks select its direct children; marquees too.
    pub fn scope(&self) -> Option<NodeId> {
        let first = *self.editor.selection().first()?;
        let parent = self.editor.doc().get(first)?.parent?;
        is_container(self.editor.doc(), parent).then_some(parent)
    }

    /// World bounds of the entered container, for its outline; while layers are being moved,
    /// of the frame they would be dropped into (none over empty canvas).
    pub fn scope_bounds(&self) -> Option<Rect> {
        if let Gesture::Left { press: Press::Move { .. }, dragging: true, .. } = self.gesture {
            let (ed, at) = (&self.editor, self.world(self.cursor));
            let target = Some(ed.drop_parent_at(at, ed.selection())).filter(|t| *t != ed.current_page());
            return target.and_then(|t| node_bounds(ed.doc(), t));
        }
        node_bounds(self.editor.doc(), self.scope()?)
    }

    /// While layers are moved over an auto-layout frame (Ctrl not held): the insertion line
    /// where they would go (`Editor::layout_drop_hint`), world space.
    pub fn layout_drop_hint(&self) -> Option<Rect> {
        match self.gesture {
            Gesture::Left { press: Press::Move { .. }, dragging: true, .. } if !self.mods.ctrl => self.editor.layout_drop_hint(self.world(self.cursor)),
            _ => None,
        }
    }

    /// What a click at `world` selects: see `rf_scene::select_target_in` (Ctrl = deepest),
    /// on the current page.
    fn target(&self, world: Point, deep: bool) -> Option<NodeId> {
        select_target_in(self.editor.doc(), self.editor.current_page(), world, self.px_to_world(HIT_PX), self.scope(), deep)
    }

    /// A click at `world`: selects its target (Shift toggles); nothing hit clears.
    fn select_at(&mut self, world: Point, mods: Mods) {
        match self.target(world, mods.ctrl) {
            Some(id) => self.editor.select_ids(&[id], mods.shift),
            None if !mods.shift => self.editor.clear_selection(),
            None => {}
        }
    }

    /// Every layer under `screen`, front-most first (hidden and locked ones left out).
    pub fn layers_at(&mut self, screen: Point) -> Vec<NodeId> {
        self.end_text_edit();
        rf_scene::hit_all_in(self.editor.doc(), self.editor.current_page(), self.world(screen), self.px_to_world(HIT_PX))
    }

    /// Last cursor position, logical pixels.
    pub fn cursor(&self) -> Point {
        self.cursor
    }

    fn world(&self, screen: Point) -> Point {
        self.view.screen_to_world(screen)
    }

    fn px_to_world(&self, px: f64) -> f64 {
        px / self.view.zoom
    }

    /// All `pointer_*`, `key*`, `wheel` and `pinch` methods return true when a redraw is needed.
    pub fn pointer_down(&mut self, screen: Point, button: Button, mods: Mods) -> bool {
        self.cursor = screen;
        if self.gesture != Gesture::Idle {
            return false;
        }
        self.mods = mods;
        self.notice = None;
        if let Some(redraw) = self.text_pointer_down(screen, button, mods) {
            return redraw;
        }
        self.end_text_edit();
        if button == Button::Middle || self.space {
            self.gesture = Gesture::Pan(button);
            return false;
        }
        if self.inspect {
            return self.inspect_press(screen, mods);
        }
        if let Some(redraw) = self.proto_press(screen) {
            return redraw;
        }
        let world = self.world(screen);
        self.guide_sel = None;
        if self.ruler_axis(screen).is_none() {
            if let Some(redraw) = self.vector_down(screen, world, mods) {
                return redraw;
            }
        }
        let tool = if self.ruler_axis(screen).is_some() { None } else { Some(self.tool) };
        let press = match tool {
            None => Press::Guide { axis: self.ruler_axis(screen).unwrap_or(GuideAxis::X), index: None },
            Some(Tool::Frame) => Press::Frame,
            Some(Tool::Section) => Press::Section,
            Some(Tool::Rectangle) => Press::Draw(ShapeKind::Rectangle),
            Some(Tool::Ellipse) => Press::Draw(ShapeKind::Ellipse),
            Some(Tool::Polygon) => Press::Draw(ShapeKind::Polygon),
            Some(Tool::Star) => Press::Draw(ShapeKind::Star),
            Some(Tool::Line) => Press::Draw(ShapeKind::Line),
            Some(Tool::Text) => Press::Text,
            // The pen's presses are taken by `vector_down`.
            Some(Tool::Select | Tool::Pen) => self.select_press(world, mods),
        };
        if matches!(press, Press::Draw(_) | Press::Frame | Press::Section | Press::Text) {
            // A new shape goes into the artboard under its press point, else the top level.
            let (doc, page) = (self.editor.doc(), self.editor.current_page());
            let parent = snap::artboard_at_in(doc, page, world).unwrap_or(page);
            self.snap = Some(DragSnap { start: Rect::from_points(world, world), targets: self.targets(parent, &[]) });
        }
        self.gesture = Gesture::Left { start: screen, press, dragging: false, mods };
        true
    }

    fn select_press(&mut self, world: Point, mods: Mods) -> Press {
        if self.over_origin(world) {
            return Press::Origin;
        }
        let handle = self
            .editor
            .selection_bounds()
            .and_then(|b| handle_at(b, world, self.px_to_world(HANDLE_GRAB_PX)));
        if let Some(h) = handle {
            return Press::Resize(h);
        }
        if let Some((frame, which, value)) = self.spacing_at(world) {
            return Press::Spacing { frame, which, value };
        }
        if let Some(i) = self.guide_at(world) {
            return Press::Guide { axis: self.editor.guides()[i].axis, index: Some(i) };
        }
        if let Some(b) = self.rotate_zone(world) {
            return Press::Rotate { centre: self.rotation_centre(b), initial: self.selection_angle() };
        }
        match self.target(world, mods.ctrl) {
            Some(id) if self.editor.selection().contains(&id) => Press::Move { reclick: true },
            Some(id) => {
                self.editor.select_ids(&[id], mods.shift);
                Press::Move { reclick: false }
            }
            // Inside a selected artboard's empty area: drag moves it, click deselects.
            None if !mods.shift && self.selected_artboard_at(world) => Press::Move { reclick: true },
            None => Press::Marquee,
        }
    }

    fn selected_artboard_at(&self, world: Point) -> bool {
        let doc = self.editor.doc();
        self.editor.selection().iter().any(|id| {
            is_artboard(doc, *id) && world_bounds(doc, *id).is_some_and(|b| b.contains(world))
        })
    }

    pub fn pointer_move(&mut self, screen: Point) -> bool {
        let last = std::mem::replace(&mut self.cursor, screen);
        if let Some(redraw) = self.text_pointer_move(screen) {
            return redraw;
        }
        if let Some(redraw) = self.proto_move(screen) {
            return redraw;
        }
        if self.gesture == Gesture::Idle {
            if let Some(redraw) = self.vector_move(screen) {
                return redraw;
            }
        }
        match self.gesture {
            // Alt measurements follow the pointer; Inspect mode follows the hovered layer.
            Gesture::Idle => self.inspect_hover() || (self.mods.alt || self.inspect) && !self.editor.selection().is_empty(),
            Gesture::Left { start, press: Press::Move { .. } | Press::Resize(_), .. } if self.inspect => {
                let refuse = (screen - start).hypot() > CLICK_SLOP_PX && self.notice.is_none();
                if refuse {
                    self.notice = Some(READ_ONLY.into());
                }
                refuse
            }
            Gesture::Pan(_) => {
                self.view.pan += screen - last;
                true
            }
            Gesture::Left { start, press, dragging, mods } => {
                if !dragging {
                    if (screen - start).hypot() <= CLICK_SLOP_PX {
                        return false;
                    }
                    self.gesture = Gesture::Left { start, press, dragging: true, mods };
                    match press {
                        // Alt held as the drag starts: drag copies, the originals stay.
                        Press::Move { .. } if mods.alt || self.mods.alt => self.editor.begin_move_duplicate(),
                        Press::Move { .. } => self.editor.begin_move(),
                        Press::Resize(h) => self.editor.begin_resize(h),
                        Press::Spacing { .. } => self.editor.begin_paint_edit(),
                        Press::Rotate { centre, .. } => self.editor.begin_rotate(centre),
                        _ => {}
                    }
                    if matches!(press, Press::Move { .. } | Press::Resize(_)) && self.editor.is_dragging() {
                        self.snap = self.move_snap();
                    }
                }
                if matches!(press, Press::Move { .. } | Press::Resize(_)) {
                    let (delta, _) = self.drag_delta(press, self.world(screen) - self.world(start));
                    self.editor.update_drag_with(delta, self.resize_opts());
                }
                if matches!(press, Press::Resize(_)) {
                    text::fit_heights(&mut self.editor);
                }
                if let Press::Spacing { frame, which, value } = press {
                    self.spacing_drag(frame, which, value, start, screen);
                }
                if let Press::Rotate { centre, initial } = press {
                    self.rotate_drag(centre, initial, self.world(start), self.world(screen));
                }
                if press == Press::Origin {
                    self.set_origin(self.world(screen));
                }
                true
            }
        }
    }

    pub fn pointer_up(&mut self, screen: Point, button: Button) -> bool {
        self.pointer_move(screen);
        if let Some(redraw) = self.text_pointer_up(button) {
            return redraw;
        }
        if button == Button::Left {
            if let Some(redraw) = self.proto_release() {
                return redraw;
            }
        }
        if self.gesture == Gesture::Idle {
            if let Some(redraw) = self.vector_up(screen, button) {
                return redraw;
            }
        }
        match self.gesture {
            Gesture::Pan(b) if b == button => self.gesture = Gesture::Idle,
            Gesture::Left { start, press, dragging, mods } if button == Button::Left => {
                self.gesture = Gesture::Idle;
                let (a, b) = (self.world(start), self.world(screen));
                let double = !dragging && self.double_click(screen);
                match (press, dragging) {
                    // A moved layer goes into the frame under the pointer (or out of its own).
                    // Ctrl: moved freely, not reordered by auto layout.
                    (Press::Move { .. }, true) if self.mods.ctrl => self.editor.end_drag_free_at(b),
                    (Press::Move { .. }, true) => self.editor.end_drag_at(b),
                    (Press::Resize(_), true) => self.editor.end_drag(),
                    (Press::Rotate { centre, .. }, true) => self.end_rotate(centre),
                    (Press::Spacing { .. }, true) => self.editor.end_paint_edit(),
                    (Press::Move { reclick: true }, false) => self.select_at(a, mods),
                    // Ctrl: any depth; otherwise the children of the entered container.
                    (Press::Marquee, true) if mods.ctrl => self.editor.select_in_rect(Rect::from_points(a, b), mods.shift),
                    (Press::Marquee, true) => {
                        let scope = self.scope();
                        self.editor.select_in_rect_scoped(Rect::from_points(a, b), mods.shift, scope);
                    }
                    (Press::Marquee, false) if !mods.shift => self.editor.clear_selection(),
                    (Press::Draw(ShapeKind::Line), true) => {
                        let (a, b) = self.line_points(start, screen);
                        self.editor.add_line(a, b);
                        self.tool = Tool::Select;
                    }
                    (Press::Draw(kind), true) => {
                        self.editor.add_shape(kind, self.draw_rect(start, screen));
                        self.tool = Tool::Select;
                    }
                    (Press::Frame, true) => {
                        self.editor.add_frame(self.draw_rect(start, screen));
                        self.tool = Tool::Select;
                    }
                    (Press::Section, true) => {
                        self.editor.add_section(self.draw_rect(start, screen));
                        self.tool = Tool::Select;
                    }
                    (Press::Guide { axis, index }, _) => self.finish_guide(axis, index, dragging, screen),
                    (Press::Text, _) => {
                        let r = self.text_rect(start, screen);
                        let width = dragging.then_some(r.width());
                        let at = if dragging { r.origin() } else { self.snap_point(a).0 };
                        if text::create(&mut self.editor, at, width).is_some() {
                            self.text = text_input::CanvasText::default();
                        }
                        self.tool = Tool::Select;
                    }
                    _ => {}
                }
                if double && matches!(press, Press::Move { .. }) {
                    self.double_click_at(a);
                }
                self.snap = None;
                return true;
            }
            _ => {}
        }
        false
    }

    /// True when a click released at `screen` follows the previous one closely enough to
    /// make a double-click; remembers this click otherwise.
    fn double_click(&mut self, screen: Point) -> bool {
        let now = Instant::now();
        let double = self.last_click.is_some_and(|(p, t)| {
            now.duration_since(t) <= DOUBLE_CLICK && (p - screen).hypot() <= DOUBLE_CLICK_PX
        });
        self.last_click = (!double).then_some((screen, now));
        double
    }

    /// Double-click with Select: on a selected group or frame, steps into it (selects its
    /// child under `world`); otherwise `open_text_at`.
    fn double_click_at(&mut self, world: Point) {
        if self.inspect {
            return self.inspect_double_click(world);
        }
        if self.enter_vector_edit_at(Some(world)) {
            return;
        }
        if let Some(child) = self.child_at(world) {
            self.editor.select_ids(&[child], false);
            return;
        }
        self.open_text_at(world);
    }

    /// The child under `world` of the single selected container (or artboard).
    fn child_at(&self, world: Point) -> Option<NodeId> {
        let doc = self.editor.doc();
        let &[one] = self.editor.selection() else { return None };
        if !(is_container(doc, one) || is_artboard(doc, one)) {
            return None;
        }
        let child = select_target_in(doc, self.editor.current_page(), world, self.px_to_world(HIT_PX), Some(one), false)?;
        (doc.get(child)?.parent == Some(one)).then_some(child)
    }

    /// Enter: into the single selected group or frame (its child under the cursor, else all
    /// its visible, unlocked children); on a text node, edits it on the canvas (all selected).
    fn step_in(&mut self) {
        if !self.inspect && self.enter_vector_edit_at(None) {
            return;
        }
        let &[one] = self.editor.selection() else { return };
        if !self.inspect && text::text_props(&self.editor, one).is_some() {
            self.begin_text_at(one, None);
            return;
        }
        let doc = self.editor.doc();
        if !(is_container(doc, one) || is_artboard(doc, one)) {
            return;
        }
        let kids: Vec<NodeId> = match self.child_at(self.world(self.cursor)) {
            Some(c) => vec![c],
            None => doc.children(one).iter().copied().filter(|c| doc.get(*c).is_some_and(|n| n.visible && !n.locked)).collect(),
        };
        if !kids.is_empty() {
            self.editor.select_ids(&kids, false);
        }
    }

    /// Selects the parent of the (first) selected node: with `containers_only` (Esc) only a
    /// group or nested frame, otherwise (Shift+Enter) an artboard too. False when nothing changed.
    fn step_out(&mut self, containers_only: bool) -> bool {
        let doc = self.editor.doc();
        let Some(parent) = self.editor.selection().first().and_then(|id| doc.get(*id)?.parent) else { return false };
        if is_page_or_root(doc, parent) || containers_only && !is_container(doc, parent) {
            return false;
        }
        self.editor.select_ids(&[parent], false);
        true
    }

    /// Tab / Shift+Tab: the next / previous visible, unlocked sibling of the (first) selected
    /// node in layers-list order (front to back), wrapping around.
    fn cycle(&mut self, back: bool) {
        let doc = self.editor.doc();
        let Some(&first) = self.editor.selection().first() else { return };
        let Some(parent) = doc.get(first).and_then(|n| n.parent) else { return };
        let sibs: Vec<NodeId> = doc
            .children(parent)
            .iter()
            .copied()
            .filter(|id| *id == first || doc.get(*id).is_some_and(|n| n.visible && !n.locked))
            .collect();
        let (Some(i), n) = (sibs.iter().position(|id| *id == first), sibs.len()) else { return };
        // The list shows the front-most (last child) first: "next" is one further back.
        let next = if back { (i + 1) % n } else { (i + n - 1) % n };
        self.editor.select_ids(&[sibs[next]], false);
    }

    /// Runs an editing command (from a key, the Edit menu or a panel button).
    pub fn run(&mut self, cmd: EditCmd) {
        self.end_text_edit();
        let ed = &mut self.editor;
        match cmd {
            EditCmd::Align(mode) => _ = ed.align(mode),
            EditCmd::Distribute(axis) => _ = ed.distribute(axis),
            EditCmd::Flip(axis) => _ = ed.flip(axis),
            EditCmd::Order(z) => _ = ed.reorder(z),
            EditCmd::Group => {
                if let Err(e) = ed.group_selection() {
                    self.notice = Some(e.to_string());
                }
            }
            EditCmd::Ungroup => _ = ed.ungroup_selection(),
            EditCmd::Duplicate => ed.duplicate_selection(),
            EditCmd::Delete => ed.delete_selection(),
            EditCmd::Boolean(op) => self.notice = ed.boolean_selection(op).err().map(|e| e.to_string()),
            EditCmd::Mask => self.notice = ed.toggle_mask_selection().err().map(|e| e.to_string()),
            EditCmd::Flatten => self.notice = ed.flatten_selection().err().map(|e| e.to_string()),
            EditCmd::OutlineStroke => self.notice = ed.outline_stroke_selection().err().map(|e| e.to_string()),
            EditCmd::RotationOrigin => self.toggle_origin(),
            EditCmd::CreateComponent | EditCmd::Detach | EditCmd::GoToMain | EditCmd::ResetOverrides => self.component_command(cmd),
        }
    }

    /// Double-click with Select: a text node under `world` is edited on the canvas with the
    /// caret at `world`.
    fn open_text_at(&mut self, world: Point) {
        let hit = hit_test_in(self.editor.doc(), self.editor.current_page(), world, self.px_to_world(HIT_PX));
        if let Some(id) = hit.filter(|id| text::text_props(&self.editor, *id).is_some()) {
            self.begin_text_at(id, Some(world));
        }
    }

    /// Cancels any gesture in progress; used for Esc and when the window loses focus.
    pub fn cancel(&mut self) {
        self.vector_cancel();
        if self.editor.is_dragging() {
            self.editor.cancel_drag();
        }
        if let Gesture::Left { press: Press::Spacing { .. }, dragging: true, .. } = self.gesture {
            // The values set so far stay, as one undo step.
            self.editor.end_paint_edit();
        }
        self.gesture = Gesture::Idle;
        self.snap = None;
    }

    /// Window lost focus: forget held keys (their releases go to another window).
    pub fn blur(&mut self) {
        self.space = false;
        self.mods = Mods::default();
        self.cancel();
        self.text_pointer_up(Button::Left);
    }

    pub fn space(&mut self, down: bool) {
        self.space = down;
    }

    pub fn key(&mut self, key: KeyIn, mods: Mods) -> bool {
        self.end_text_edit();
        self.notice = None;
        if key == KeyIn::Escape && self.proto_cancel() {
            return true;
        }
        if let Some(redraw) = self.inspect_key(key, mods) {
            return redraw;
        }
        if let Some(redraw) = self.vector_key(key, mods) {
            return redraw;
        }
        if let Some(t) = view_toggle(key, mods) {
            self.toggle(t);
            return true;
        }
        if let Some(cmd) = edit_command(key, mods) {
            self.run(cmd);
            return true;
        }
        if key == KeyIn::Char('a') && (mods.ctrl, mods.shift, mods.alt) == (false, true, false) {
            if self.editor.add_layout_selection().is_none() && !self.editor.selection().is_empty() {
                self.notice = Some("Auto layout: select one frame, or layers in the same parent".into());
            }
            return true;
        }
        let step = if mods.shift { 10.0 } else { 1.0 };
        match key {
            KeyIn::Escape => {
                // Steps out of an entered group first; at the top level, deselects.
                if self.gesture == Gesture::Idle && self.guide_sel.take().is_none() && !self.step_out(true) {
                    self.editor.clear_selection();
                }
                self.cancel();
                self.tool = Tool::Select;
            }
            KeyIn::Delete => match self.selected_guide() {
                Some(i) => {
                    self.editor.remove_guide(i);
                    self.guide_sel = None;
                }
                None => self.editor.delete_selection(),
            },
            KeyIn::Tab => self.cycle(mods.shift),
            KeyIn::Enter if mods.shift => _ = self.step_out(false),
            KeyIn::Enter => self.step_in(),
            KeyIn::Left => self.editor.nudge(Vec2::new(-step, 0.0)),
            KeyIn::Right => self.editor.nudge(Vec2::new(step, 0.0)),
            KeyIn::Up => self.editor.nudge(Vec2::new(0.0, -step)),
            KeyIn::Down => self.editor.nudge(Vec2::new(0.0, step)),
            KeyIn::Char('z') if mods.ctrl && mods.shift => _ = self.editor.redo(),
            KeyIn::Char('z') if mods.ctrl => _ = self.editor.undo(),
            KeyIn::Char('y') if mods.ctrl => _ = self.editor.redo(),
            KeyIn::Char('a') if mods.ctrl => self.editor.select_all(),
            KeyIn::PageUp => return self.step_page(-1),
            KeyIn::PageDown => return self.step_page(1),
            // F1 (the shortcuts window) is the app's.
            KeyIn::F1 => return false,
            KeyIn::Char(_) if mods.ctrl || mods.alt => return false,
            KeyIn::Char(c) => return self.char_key(c),
        }
        self.sync_page_view();
        true
    }

    /// Shows page `page` (see `Editor::set_current_page`) with the view it had when it was
    /// last shown. False when it is not a page.
    pub fn go_to_page(&mut self, page: NodeId) -> bool {
        self.cancel();
        let ok = self.editor.set_current_page(page);
        self.sync_page_view();
        ok
    }

    /// Page Up (-1) / Page Down (+1): the previous / next page, if there is one.
    pub fn step_page(&mut self, by: isize) -> bool {
        let pages = self.editor.doc().pages();
        let at = pages.iter().position(|p| *p == self.editor.current_page()).unwrap_or(0);
        match at.checked_add_signed(by).and_then(|i| pages.get(i)) {
            Some(p) => self.go_to_page(*p),
            None => false,
        }
    }

    /// Each page keeps its own pan and zoom (in memory): when the editor's current page has
    /// changed (a page switch, undo or redo), stores the view for the page it belonged to
    /// and brings back the new page's (a page not shown before keeps the current view).
    /// Called after page switches and before each frame.
    pub fn sync_page_view(&mut self) {
        let page = self.editor.current_page();
        if page == self.view_page {
            return;
        }
        self.views.insert(self.view_page, self.view);
        if let Some(v) = self.views.get(&page) {
            self.view = *v;
        }
        self.view_page = page;
        self.guide_sel = None;
        self.cancel();
    }

    /// Forgets every page's view (a new document); the current view stays.
    pub fn reset_page_views(&mut self) {
        self.views.clear();
        self.view_page = self.editor.current_page();
    }

    fn char_key(&mut self, c: char) -> bool {
        let tool = match c {
            'v' => Tool::Select,
            'f' => Tool::Frame,
            'r' => Tool::Rectangle,
            'o' => Tool::Ellipse,
            'l' => Tool::Line,
            't' => Tool::Text,
            'p' => Tool::Pen,
            '0'..='9' => {
                // Layer opacity: 1 = 10% ... 9 = 90%, 0 = 100%.
                let d = c as u32 - '0' as u32;
                self.editor.set_opacity(if d == 0 { 1.0 } else { d as f32 / 10.0 });
                return true;
            }
            _ => return false,
        };
        if self.gesture == Gesture::Idle {
            self.tool = tool;
        }
        true
    }

    /// `delta` in logical pixels; with Ctrl it zooms about the cursor instead of panning.
    pub fn wheel(&mut self, delta: Vec2, ctrl: bool) -> bool {
        if ctrl {
            self.view.zoom_about(self.cursor, (delta.y * ZOOM_PER_PX).exp());
        } else {
            self.view.pan += delta;
        }
        true
    }

    pub fn pinch(&mut self, delta: f64) -> bool {
        self.view.zoom_about(self.cursor, 1.0 + delta);
        true
    }
}

#[cfg(test)]
mod tests;
