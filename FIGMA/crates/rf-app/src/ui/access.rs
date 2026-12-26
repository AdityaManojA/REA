//! Keyboard access and screen readers.
//!
//! - Screen readers: egui builds an AccessKit tree of its widgets; `egui-winit`'s
//!   `accesskit` feature hands it to the system (UI Automation on Windows, AT-SPI on Linux,
//!   NSAccessibility on macOS) once a reader asks for it. Custom-painted widgets (tool
//!   buttons, layer and page rows, align buttons) say what they are with `info`; the canvas
//!   is one node describing the page and the selection.
//! - Keyboard: F6 / Shift+F6 move the keyboard between the regions of the window (top bar,
//!   tools, side panels, canvas), focusing a region's first control; Tab / Shift+Tab then
//!   move between controls (on the canvas, Tab still cycles layers), Enter or Space presses
//!   the focused one, and Esc gives the keyboard back to the canvas.

use egui::{Id, Key, Rect, Response, Role, WidgetInfo};

use super::Gui;
use crate::mcp_server::UserEvent;

/// The window's regions, in F6 order. The canvas is where the keyboard goes back to.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Region {
    Canvas,
    TopBar,
    Tools,
    Side,
}

const ORDER: [Region; 4] = [Region::Canvas, Region::TopBar, Region::Tools, Region::Side];

/// The region a widget at `r` is in, given the canvas area.
pub fn region_of(r: Rect, canvas: Rect) -> Region {
    let c = r.center();
    if c.y < canvas.top() {
        Region::TopBar
    } else if c.x < canvas.left() {
        Region::Tools
    } else if c.x > canvas.right() {
        Region::Side
    } else {
        Region::Canvas
    }
}

/// The region after (or, `back`, before) `from` in F6 order.
pub fn next_region(from: Region, back: bool) -> Region {
    let i = ORDER.iter().position(|r| *r == from).unwrap_or(0);
    let n = ORDER.len();
    ORDER[if back { (i + n - 1) % n } else { (i + 1) % n }]
}

/// Says what a custom-painted control is (role, name, and selected state when it has one).
pub fn info(resp: &Response, kind: Role, label: &str, selected: Option<bool>) {
    let enabled = resp.enabled();
    resp.widget_info(|| match selected {
        Some(on) => WidgetInfo::selected(kind, enabled, on, label),
        None => WidgetInfo::labeled(kind, enabled, label),
    });
}

fn canvas_id() -> Id {
    Id::unique("rf-canvas")
}

/// Where the canvas was in the last frame (screen points), for F6.
fn canvas_rect_id() -> Id {
    Id::unique("rf-canvas-rect")
}

/// The canvas as one node for screen readers: its name says the page and the selection.
pub fn canvas_node(ui: &egui::Ui, rect: Rect, page: &str, selected: usize) {
    ui.ctx().data_mut(|d| d.insert_temp(canvas_rect_id(), rect));
    let label = match selected {
        0 => format!("Canvas, page {page}, nothing selected"),
        1 => format!("Canvas, page {page}, 1 layer selected"),
        n => format!("Canvas, page {page}, {n} layers selected"),
    };
    ui.ctx().accesskit_node_builder(canvas_id(), |b| {
        b.set_role(Role::Canvas);
        b.set_label(label);
        b.set_bounds(egui::accesskit::Rect { x0: rect.left().into(), y0: rect.top().into(), x1: rect.right().into(), y1: rect.bottom().into() });
    });
}

/// F6 / Shift+F6 and Esc, before egui sees the frame's input: moves the keyboard to the
/// next region's first enabled control, or (canvas, Esc on a control) gives it up.
/// Consumes the keys it uses.
pub fn region_keys(ctx: &egui::Context, raw: &mut egui::RawInput) {
    let mut moves = Vec::new();
    raw.events.retain(|e| match e {
        egui::Event::Key { key: Key::F6, pressed: true, modifiers, .. } => {
            moves.push(Some(modifiers.shift));
            false
        }
        egui::Event::Key { key: Key::F6, .. } => false,
        egui::Event::Key { key: Key::Escape, pressed: true, .. } if focused_control(ctx).is_some() => {
            moves.push(None);
            false
        }
        _ => true,
    });
    let Some(canvas) = ctx.data(|d| d.get_temp::<Rect>(canvas_rect_id())) else { return };
    for m in moves {
        let focused = ctx.memory(|mem| mem.focused());
        let to = match m {
            Some(back) => {
                let from = focused.and_then(|id| widget_rect(ctx, id)).map_or(Region::Canvas, |r| region_of(r, canvas));
                next_region(from, back)
            }
            None => Region::Canvas,
        };
        let target = if to == Region::Canvas { None } else { first_control(ctx, to, canvas) };
        ctx.memory_mut(|mem| match (target, focused) {
            (Some(id), _) => mem.request_focus(id),
            (None, Some(id)) => mem.surrender_focus(id),
            (None, None) => {}
        });
    }
}

/// The focused widget, unless it is a text field (Esc there is the field's).
fn focused_control(ctx: &egui::Context) -> Option<Id> {
    if ctx.text_edit_focused() {
        return None;
    }
    ctx.memory(|m| m.focused())
}

fn widget_rect(ctx: &egui::Context, id: Id) -> Option<Rect> {
    ctx.viewport(|vp| vp.prev_pass.widgets.get(id).map(|w| w.interact_rect))
}

/// The first focusable, enabled widget of `region` in the last frame (panel layer only,
/// in layout order).
fn first_control(ctx: &egui::Context, region: Region, canvas: Rect) -> Option<Id> {
    ctx.viewport(|vp| {
        vp.prev_pass
            .widgets
            .layers()
            .filter(|(layer, _)| layer.order == egui::Order::Background)
            .flat_map(|(_, ws)| ws.iter())
            .find(|w| w.enabled && w.sense.is_focusable() && w.interact_rect.is_positive() && region_of(w.interact_rect, canvas) == region)
            .map(|w| w.id)
    })
}

/// The browser build has no screen-reader bridge (AccessKit's winit adapter is desktop only).
#[cfg(target_arch = "wasm32")]
impl Gui {
    pub fn init_access(&mut self, _: &winit::event_loop::ActiveEventLoop, _: &winit::window::Window, _: winit::event_loop::EventLoopProxy<UserEvent>) {}
}

#[cfg(not(target_arch = "wasm32"))]
impl Gui {
    /// Connects the window to the system's accessibility API (screen readers). Call before
    /// the window is first shown.
    pub fn init_access(&mut self, event_loop: &winit::event_loop::ActiveEventLoop, window: &winit::window::Window, proxy: winit::event_loop::EventLoopProxy<UserEvent>) {
        self.state.init_accesskit(event_loop, window, proxy);
    }

    /// A screen reader's request: send the tree, run an action (press, focus) or stop.
    /// True when the UI should redraw.
    pub fn on_access(&mut self, event: egui_winit::accesskit_winit::WindowEvent) -> bool {
        use egui_winit::accesskit_winit::WindowEvent as E;
        match event {
            E::InitialTreeRequested => self.ctx.enable_accesskit(),
            E::ActionRequested(req) => self.state.on_accesskit_action_request(req),
            E::AccessibilityDeactivated => self.ctx.disable_accesskit(),
        }
        true
    }
}

#[cfg(not(target_arch = "wasm32"))]
impl From<egui_winit::accesskit_winit::Event> for UserEvent {
    fn from(e: egui_winit::accesskit_winit::Event) -> Self {
        UserEvent::Access(e.window_event)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use egui::{pos2, Event, Modifiers, RawInput};

    #[test]
    fn regions_follow_the_canvas_and_f6_cycles_them() {
        let canvas = Rect::from_min_max(pos2(40.0, 30.0), pos2(800.0, 600.0));
        let at = |x, y| region_of(Rect::from_center_size(pos2(x, y), egui::vec2(10.0, 10.0)), canvas);
        assert_eq!(at(400.0, 10.0), Region::TopBar);
        assert_eq!(at(20.0, 300.0), Region::Tools);
        assert_eq!(at(900.0, 300.0), Region::Side);
        assert_eq!(at(400.0, 300.0), Region::Canvas);
        assert_eq!(next_region(Region::Canvas, false), Region::TopBar);
        assert_eq!(next_region(Region::Side, false), Region::Canvas);
        assert_eq!(next_region(Region::Canvas, true), Region::Side);
    }

    fn key(k: Key, shift: bool) -> Event {
        let modifiers = if shift { Modifiers::SHIFT } else { Modifiers::NONE };
        Event::Key { key: k, physical_key: None, pressed: true, repeat: false, modifiers }
    }

    /// A frame with a top bar button, a tool button and a side button around a canvas.
    fn frame(ctx: &egui::Context, events: Vec<Event>) -> Vec<&'static str> {
        let mut raw = RawInput { screen_rect: Some(Rect::from_min_size(pos2(0.0, 0.0), egui::vec2(1000.0, 700.0))), events, ..Default::default() };
        region_keys(ctx, &mut raw);
        let mut clicked = Vec::new();
        let mut full = ctx.run_ui(raw, |ui| {
            egui::Panel::top("t").show(ui, |ui| {
                if ui.button("Top").clicked() {
                    clicked.push("top");
                }
            });
            egui::Panel::left("l").show(ui, |ui| {
                if ui.button("Tool").clicked() {
                    clicked.push("tool");
                }
            });
            egui::Panel::right("r").show(ui, |ui| {
                if ui.button("Side").clicked() {
                    clicked.push("side");
                }
            });
            let r = ui.available_rect_before_wrap();
            canvas_node(ui, r, "Page 1", 0);
        });
        full.textures_delta.clear();
        clicked
    }

    #[test]
    fn f6_focuses_each_region_and_esc_gives_the_keyboard_back() {
        let ctx = egui::Context::default();
        frame(&ctx, vec![]);
        frame(&ctx, vec![]);
        frame(&ctx, vec![key(Key::F6, false)]);
        assert!(ctx.memory(|m| m.focused()).is_some(), "the top bar's button has the keyboard");
        assert_eq!(frame(&ctx, vec![key(Key::Enter, false)]), ["top"]);
        frame(&ctx, vec![key(Key::F6, false)]);
        assert_eq!(frame(&ctx, vec![key(Key::Enter, false)]), ["tool"]);
        frame(&ctx, vec![key(Key::F6, false)]);
        assert_eq!(frame(&ctx, vec![key(Key::Enter, false)]), ["side"]);
        frame(&ctx, vec![key(Key::F6, false)]);
        assert!(ctx.memory(|m| m.focused()).is_none(), "back on the canvas");
        frame(&ctx, vec![key(Key::F6, true)]);
        assert_eq!(frame(&ctx, vec![key(Key::Enter, false)]), ["side"], "Shift+F6 goes backwards");
        frame(&ctx, vec![key(Key::Escape, false)]);
        assert!(ctx.memory(|m| m.focused()).is_none());
    }
}
