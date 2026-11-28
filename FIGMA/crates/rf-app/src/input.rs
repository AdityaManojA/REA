//! Pointer and keyboard state machine. Takes plain values (logical-pixel positions,
//! buttons, modifiers) so it can be tested without a window or GPU.

use kurbo::{Point, Rect, Vec2};
use rf_editor::{handle_at, Editor, Handle, ShapeKind};
use rf_model::Color;
use rf_render::{Draft, Overlay};
use rf_scene::{hit_test, Viewport};

/// A press that moves less than this (screen pixels) is a click.
const CLICK_SLOP_PX: f64 = 3.0;
/// Hit tolerance around node outlines, screen pixels.
const HIT_PX: f64 = 4.0;
/// Grab distance around resize handles, screen pixels.
const HANDLE_GRAB_PX: f64 = 6.0;
/// Zoom factor per logical pixel of Ctrl+scroll: exp(40 * 0.0025) ≈ 1.105 per notch.
const ZOOM_PER_PX: f64 = 0.0025;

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

/// What a left press will do once it becomes a drag (or a click).
#[derive(Debug, Clone, Copy, PartialEq)]
enum Press {
    /// Move the selection; on click, `click` again (to narrow a multi-selection).
    Move { reclick: bool },
    Resize(Handle),
    Marquee,
    Draw(ShapeKind),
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
    /// Last cursor position, logical pixels.
    cursor: Point,
}

impl Input {
    pub fn new(editor: Editor, view: Viewport) -> Self {
        Self { editor, view, tool: Tool::Select, gesture: Gesture::Idle, space: false, cursor: Point::ZERO }
    }

    pub fn title(&self) -> String {
        let mut t = format!("rf — {:?}", self.tool);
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
                // add_shape takes a rect, so the created line always runs top-left to
                // bottom-right; preview exactly that.
                Press::Draw(ShapeKind::Line) => o.draft = Some(Draft::Line(rect.origin(), Point::new(rect.x1, rect.y1))),
                _ => {}
            }
        }
        o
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
        if button == Button::Middle || self.space {
            self.gesture = Gesture::Pan(button);
            return false;
        }
        let world = self.world(screen);
        let press = match self.tool {
            Tool::Rectangle => Press::Draw(ShapeKind::Rectangle),
            Tool::Ellipse => Press::Draw(ShapeKind::Ellipse),
            Tool::Line => Press::Draw(ShapeKind::Line),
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
            None => Press::Marquee,
        }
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
                match (press, dragging) {
                    (Press::Move { .. } | Press::Resize(_), true) => self.editor.end_drag(),
                    (Press::Move { reclick: true }, false) => self.editor.click(a, self.px_to_world(HIT_PX), shift),
                    (Press::Marquee, true) => self.editor.select_in_rect(Rect::from_points(a, b), shift),
                    (Press::Marquee, false) if !shift => self.editor.clear_selection(),
                    (Press::Draw(kind), true) => {
                        self.editor.add_shape(kind, Rect::from_points(a, b));
                        self.tool = Tool::Select;
                    }
                    _ => {}
                }
                return true;
            }
            _ => {}
        }
        false
    }

    /// Cancels any gesture in progress; used for Esc and when the window loses focus.
    pub fn cancel(&mut self) {
        if self.editor.is_dragging() {
            self.editor.cancel_drag();
        }
        self.gesture = Gesture::Idle;
    }

    pub fn blur(&mut self) {
        self.space = false;
        self.cancel();
    }

    pub fn space(&mut self, down: bool) {
        self.space = down;
    }

    pub fn key(&mut self, key: KeyIn, mods: Mods) -> bool {
        let step = if mods.shift { 10.0 } else { 1.0 };
        match key {
            KeyIn::Escape => {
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
