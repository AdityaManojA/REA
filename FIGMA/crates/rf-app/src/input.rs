//! Pointer and keyboard state machine. Takes plain values (logical-pixel positions,
//! buttons, modifiers) so it can be tested without a window or GPU.

use kurbo::{Point, Rect, Vec2};
use rf_editor::{handle_at, Editor, Handle, ShapeKind};
use rf_model::Color;
use rf_render::{Draft, Overlay};
use rf_scene::{hit_test, is_top_level_frame, world_bounds, Viewport};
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

/// Fill colours for keys 1-6: near-black, white, red, green, blue, yellow.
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
    Rectangle,
    Ellipse,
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

/// What a left press will do once it becomes a drag (or a click).
#[derive(Debug, Clone, Copy, PartialEq)]
enum Press {
    /// Move the selection; on click, `click` again (to narrow a multi-selection).
    Move { reclick: bool },
    Resize(Handle),
    Marquee,
    Draw(ShapeKind),
    /// Text tool: a click makes an auto-width box, a drag sets the wrap width.
    Text,
}

#[derive(Debug, Clone, Copy, PartialEq)]
enum Gesture {
    Idle,
    Pan(Button),
    Left { start: Point, press: Press, dragging: bool, shift: bool },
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

    /// Cursor position and the size being dragged, for the status bar; `None` when no left
    /// drag is in progress.
    pub fn status(&self) -> Option<String> {
        let Gesture::Left { start, press, dragging: true, .. } = self.gesture else { return None };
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
                Press::Draw(ShapeKind::Rectangle) => o.draft = Some(Draft::Rectangle(rect)),
                Press::Draw(ShapeKind::Ellipse) => o.draft = Some(Draft::Ellipse(rect)),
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

    /// Current modifier state; returns true so a line preview can re-snap.
    pub fn set_mods(&mut self, mods: Mods) -> bool {
        self.mods = mods;
        true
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
        self.end_text_edit();
        if button == Button::Middle || self.space {
            self.gesture = Gesture::Pan(button);
            return false;
        }
        let world = self.world(screen);
        let press = match self.tool {
            Tool::Rectangle => Press::Draw(ShapeKind::Rectangle),
            Tool::Ellipse => Press::Draw(ShapeKind::Ellipse),
            Tool::Line => Press::Draw(ShapeKind::Line),
            Tool::Text => Press::Text,
            Tool::Select => self.select_press(world, mods.shift),
        };
        self.gesture = Gesture::Left { start: screen, press, dragging: false, shift: mods.shift };
        true
    }

    fn select_press(&mut self, world: Point, shift: bool) -> Press {
        let handle = self
            .editor
            .selection_bounds()
            .and_then(|b| handle_at(b, world, self.px_to_world(HANDLE_GRAB_PX)));
        if let Some(h) = handle {
            return Press::Resize(h);
        }
        let tol = self.px_to_world(HIT_PX);
        match hit_test(self.editor.doc(), world, tol) {
            Some(id) if self.editor.selection().contains(&id) => Press::Move { reclick: true },
            Some(_) => {
                self.editor.click(world, tol, shift);
                Press::Move { reclick: false }
            }
            // Inside a selected artboard's empty area: drag moves it, click deselects.
            None if !shift && self.selected_artboard_at(world) => Press::Move { reclick: true },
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
            Gesture::Left { start, press, ref mut dragging, .. } => {
                if !*dragging {
                    if (screen - start).hypot() <= CLICK_SLOP_PX {
                        return false;
                    }
                    *dragging = true;
                    match press {
                        Press::Move { .. } => self.editor.begin_move(),
                        Press::Resize(h) => self.editor.begin_resize(h),
                        _ => {}
                    }
                }
                if matches!(press, Press::Move { .. } | Press::Resize(_)) {
                    self.editor.update_drag(self.world(screen) - self.world(start));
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
            Gesture::Left { start, press, dragging, shift } if button == Button::Left => {
                self.gesture = Gesture::Idle;
                let (a, b) = (self.world(start), self.world(screen));
                let double = !dragging && self.double_click(screen);
                match (press, dragging) {
                    (Press::Move { .. } | Press::Resize(_), true) => self.editor.end_drag(),
                    (Press::Move { reclick: true }, false) => self.editor.click(a, self.px_to_world(HIT_PX), shift),
                    (Press::Marquee, true) => self.editor.select_in_rect(Rect::from_points(a, b), shift),
                    (Press::Marquee, false) if !shift => self.editor.clear_selection(),
                    (Press::Draw(ShapeKind::Line), true) => {
                        self.editor.add_line(a, self.line_end(a, b));
                        self.tool = Tool::Select;
                    }
                    (Press::Draw(kind), true) => {
                        self.editor.add_shape(kind, Rect::from_points(a, b));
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
                    self.open_text_at(a);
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
        let step = if mods.shift { 10.0 } else { 1.0 };
        match key {
            KeyIn::Escape => {
                if self.gesture == Gesture::Idle {
                    self.editor.clear_selection();
                }
                self.cancel();
                self.tool = Tool::Select;
            }
            KeyIn::Delete => self.editor.delete_selection(),
            KeyIn::Left => self.editor.nudge(Vec2::new(-step, 0.0)),
            KeyIn::Right => self.editor.nudge(Vec2::new(step, 0.0)),
            KeyIn::Up => self.editor.nudge(Vec2::new(0.0, -step)),
            KeyIn::Down => self.editor.nudge(Vec2::new(0.0, step)),
            KeyIn::Char('z') if mods.ctrl && mods.shift => _ = self.editor.redo(),
            KeyIn::Char('z') if mods.ctrl => _ = self.editor.undo(),
            KeyIn::Char('y') if mods.ctrl => _ = self.editor.redo(),
            KeyIn::Char('a') if mods.ctrl => self.editor.select_all(),
            KeyIn::Char('d') if mods.ctrl => self.editor.duplicate_selection(),
            KeyIn::Char(_) if mods.ctrl => return false,
            KeyIn::Char(c) => return self.char_key(c),
        }
        true
    }

    fn char_key(&mut self, c: char) -> bool {
        let tool = match c {
            'v' => Tool::Select,
            'r' => Tool::Rectangle,
            'o' => Tool::Ellipse,
            'l' => Tool::Line,
            't' => Tool::Text,
            '1'..='6' => {
                let [r, g, b] = PALETTE[c as usize - '1' as usize];
                let f = |v: u8| f32::from(v) / 255.0;
                self.editor.set_fill(Color { r: f(r), g: f(g), b: f(b), a: 1.0 });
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
