//! Pointer and keyboard state machine. Takes plain values (logical-pixel positions,
//! buttons, modifiers) so it can be tested without a window or GPU.

use kurbo::{Point, Rect, Vec2};
use rf_editor::{handle_at, AlignMode, Axis, Editor, Handle, ResizeOpts, ShapeKind, ZOrder};
use rf_model::NodeId;
use rf_render::{Draft, Overlay};
use rf_scene::{hit_test, is_container, is_top_level_frame, node_bounds, select_target, world_bounds, Viewport};
use std::time::{Duration, Instant};

use crate::text;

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
    Rectangle,
    Ellipse,
    Polygon,
    Star,
    Line,
    Text,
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
}

/// Alt+A / D / W / S align left / right / top / bottom, Alt+H / Alt+V horizontal centres /
/// vertical middles, Alt+Shift+H / V distribute; Shift+H / V flip; Ctrl+] / Ctrl+[ forward /
/// backward, ] / [ front / back; Ctrl+G group, Ctrl+Shift+G ungroup; Ctrl+D duplicate.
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
        _ => return None,
    })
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
    /// Text tool: a click makes an auto-width box, a drag sets the wrap width.
    Text,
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
}

impl Input {
    pub fn new(editor: Editor, view: Viewport) -> Self {
        let mods = Mods::default();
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
        }
    }

    /// Commits an open text-edit session (an empty text node is deleted with it). While a
    /// session is open the editor ignores clicks, drags, undo and commands, so this runs
    /// before every canvas press, canvas key and tool change here, and before every UI
    /// action except text edits (`App::apply`).
    pub fn end_text_edit(&mut self) {
        self.editor.commit_text_edit();
    }

    pub fn set_tool(&mut self, tool: Tool) {
        self.end_text_edit();
        self.tool = tool;
    }

    /// Cursor position and the size being dragged, for the status bar; else the last notice.
    pub fn status(&self) -> Option<String> {
        let Gesture::Left { start, press, dragging: true, .. } = self.gesture else { return self.notice.clone() };
        let at = self.world(self.cursor);
        let size = match press {
            Press::Move { .. } | Press::Resize(_) => self.editor.selection_bounds()?.size(),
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

    pub fn overlay(&self) -> Overlay {
        let mut o = Overlay { selection: self.editor.selection_bounds(), ..Default::default() };
        if let Gesture::Left { start, press, dragging: true, .. } = self.gesture {
            let rect = Rect::from_points(self.world(start), self.world(self.cursor));
            match press {
                Press::Marquee => o.marquee = Some(rect),
                // Exactly the box pointer_up will create.
                Press::Draw(ShapeKind::Ellipse) => o.draft = Some(Draft::Ellipse(self.draw_rect(start, self.cursor))),
                Press::Draw(ShapeKind::Rectangle | ShapeKind::Polygon | ShapeKind::Star) | Press::Frame => {
                    o.draft = Some(Draft::Rectangle(self.draw_rect(start, self.cursor)));
                }
                Press::Text => o.draft = Some(Draft::Rectangle(rect)),
                // Exactly the segment pointer_up will create.
                Press::Draw(ShapeKind::Line) => {
                    let a = self.world(start);
                    o.draft = Some(Draft::Line(a, self.line_end(a, self.world(self.cursor))));
                }
                _ => {}
            }
        }
        o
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
    fn draw_rect(&self, start: Point, end: Point) -> Rect {
        let a = self.world(start);
        let mut d = self.world(end) - a;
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

    /// Current modifier state; returns true so a line preview can re-snap (a resize in
    /// progress is re-applied: Shift keeps the aspect ratio, Alt resizes about the centre).
    pub fn set_mods(&mut self, mods: Mods) -> bool {
        self.mods = mods;
        if matches!(self.gesture, Gesture::Left { press: Press::Resize(_), dragging: true, .. }) {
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

    /// World bounds of the entered container, for its outline.
    pub fn scope_bounds(&self) -> Option<Rect> {
        node_bounds(self.editor.doc(), self.scope()?)
    }

    /// What a click at `world` selects: see `rf_scene::select_target` (Ctrl = deepest).
    fn target(&self, world: Point, deep: bool) -> Option<NodeId> {
        select_target(self.editor.doc(), world, self.px_to_world(HIT_PX), self.scope(), deep)
    }

    /// A click at `world`: selects its target (Shift toggles); nothing hit clears.
    fn select_at(&mut self, world: Point, mods: Mods) {
        match self.target(world, mods.ctrl) {
            Some(id) => self.editor.select_ids(&[id], mods.shift),
            None if !mods.shift => self.editor.clear_selection(),
            None => {}
        }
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
        self.end_text_edit();
        if button == Button::Middle || self.space {
            self.gesture = Gesture::Pan(button);
            return false;
        }
        let world = self.world(screen);
        let press = match self.tool {
            Tool::Frame => Press::Frame,
            Tool::Rectangle => Press::Draw(ShapeKind::Rectangle),
            Tool::Ellipse => Press::Draw(ShapeKind::Ellipse),
            Tool::Polygon => Press::Draw(ShapeKind::Polygon),
            Tool::Star => Press::Draw(ShapeKind::Star),
            Tool::Line => Press::Draw(ShapeKind::Line),
            Tool::Text => Press::Text,
            Tool::Select => self.select_press(world, mods),
        };
        self.gesture = Gesture::Left { start: screen, press, dragging: false, mods };
        true
    }

    fn select_press(&mut self, world: Point, mods: Mods) -> Press {
        let handle = self
            .editor
            .selection_bounds()
            .and_then(|b| handle_at(b, world, self.px_to_world(HANDLE_GRAB_PX)));
        if let Some(h) = handle {
            return Press::Resize(h);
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
            is_top_level_frame(doc, *id) && world_bounds(doc, *id).is_some_and(|b| b.contains(world))
        })
    }

    pub fn pointer_move(&mut self, screen: Point) -> bool {
        let last = std::mem::replace(&mut self.cursor, screen);
        match self.gesture {
            Gesture::Idle => false,
            Gesture::Pan(_) => {
                self.view.pan += screen - last;
                true
            }
            Gesture::Left { start, press, ref mut dragging, mods } => {
                if !*dragging {
                    if (screen - start).hypot() <= CLICK_SLOP_PX {
                        return false;
                    }
                    *dragging = true;
                    match press {
                        // Alt held as the drag starts: drag copies, the originals stay.
                        Press::Move { .. } if mods.alt || self.mods.alt => self.editor.begin_move_duplicate(),
                        Press::Move { .. } => self.editor.begin_move(),
                        Press::Resize(h) => self.editor.begin_resize(h),
                        _ => {}
                    }
                }
                if matches!(press, Press::Move { .. } | Press::Resize(_)) {
                    let opts = ResizeOpts { keep_aspect: self.mods.shift, from_centre: self.mods.alt };
                    self.editor.update_drag_with(self.world(screen) - self.world(start), opts);
                }
                if matches!(press, Press::Resize(_)) {
                    text::fit_heights(&mut self.editor);
                }
                true
            }
        }
    }

    pub fn pointer_up(&mut self, screen: Point, button: Button) -> bool {
        self.pointer_move(screen);
        match self.gesture {
            Gesture::Pan(b) if b == button => self.gesture = Gesture::Idle,
            Gesture::Left { start, press, dragging, mods } if button == Button::Left => {
                self.gesture = Gesture::Idle;
                let (a, b) = (self.world(start), self.world(screen));
                let double = !dragging && self.double_click(screen);
                match (press, dragging) {
                    (Press::Move { .. } | Press::Resize(_), true) => self.editor.end_drag(),
                    (Press::Move { reclick: true }, false) => self.select_at(a, mods),
                    // Ctrl: any depth; otherwise the children of the entered container.
                    (Press::Marquee, true) if mods.ctrl => self.editor.select_in_rect(Rect::from_points(a, b), mods.shift),
                    (Press::Marquee, true) => {
                        let scope = self.scope();
                        self.editor.select_in_rect_scoped(Rect::from_points(a, b), mods.shift, scope);
                    }
                    (Press::Marquee, false) if !mods.shift => self.editor.clear_selection(),
                    (Press::Draw(ShapeKind::Line), true) => {
                        self.editor.add_line(a, self.line_end(a, b));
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
                    (Press::Text, _) => {
                        let r = Rect::from_points(a, b);
                        let width = dragging.then_some(r.width());
                        let at = if dragging { r.origin() } else { a };
                        self.focus_text = text::create(&mut self.editor, at, width).is_some();
                        self.tool = Tool::Select;
                    }
                    _ => {}
                }
                if double && matches!(press, Press::Move { .. }) {
                    self.double_click_at(a);
                }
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
        if !(is_container(doc, one) || is_top_level_frame(doc, one)) {
            return None;
        }
        let child = select_target(doc, world, self.px_to_world(HIT_PX), Some(one), false)?;
        (doc.get(child)?.parent == Some(one)).then_some(child)
    }

    /// Enter: into the single selected group or frame (its child under the cursor, else all
    /// its visible, unlocked children); on a text node, the text field takes the keyboard.
    fn step_in(&mut self) {
        let &[one] = self.editor.selection() else { return };
        if text::text_props(&self.editor, one).is_some() {
            self.focus_text = true;
            return;
        }
        let doc = self.editor.doc();
        if !(is_container(doc, one) || is_top_level_frame(doc, one)) {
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
        if parent == doc.root() || containers_only && !is_container(doc, parent) {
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
        }
    }

    /// Double-click with Select: a text node under `world` is selected and its text field
    /// asked to take the keyboard.
    fn open_text_at(&mut self, world: Point) {
        let hit = hit_test(self.editor.doc(), world, self.px_to_world(HIT_PX));
        if let Some(id) = hit.filter(|id| text::text_props(&self.editor, *id).is_some()) {
            self.editor.select_ids(&[id], false);
            self.focus_text = true;
        }
    }

    /// Cancels any gesture in progress; used for Esc and when the window loses focus.
    pub fn cancel(&mut self) {
        if self.editor.is_dragging() {
            self.editor.cancel_drag();
        }
        self.gesture = Gesture::Idle;
    }

    /// Window lost focus: forget held keys (their releases go to another window).
    pub fn blur(&mut self) {
        self.space = false;
        self.mods = Mods::default();
        self.cancel();
    }

    pub fn space(&mut self, down: bool) {
        self.space = down;
    }

    pub fn key(&mut self, key: KeyIn, mods: Mods) -> bool {
        self.end_text_edit();
        self.notice = None;
        if let Some(cmd) = edit_command(key, mods) {
            self.run(cmd);
            return true;
        }
        let step = if mods.shift { 10.0 } else { 1.0 };
        match key {
            KeyIn::Escape => {
                // Steps out of an entered group first; at the top level, deselects.
                if self.gesture == Gesture::Idle && !self.step_out(true) {
                    self.editor.clear_selection();
                }
                self.cancel();
                self.tool = Tool::Select;
            }
            KeyIn::Delete => self.editor.delete_selection(),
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
            KeyIn::Char(_) if mods.ctrl || mods.alt => return false,
            KeyIn::Char(c) => return self.char_key(c),
        }
        true
    }

    fn char_key(&mut self, c: char) -> bool {
        let tool = match c {
            'v' => Tool::Select,
            'f' => Tool::Frame,
            'r' => Tool::Rectangle,
            'o' => Tool::Ellipse,
            'l' => Tool::Line,
            't' => Tool::Text,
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
