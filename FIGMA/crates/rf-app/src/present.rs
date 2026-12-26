//! The presenter (wave 6): plays the current page's prototype in the window, in place of
//! the canvas and panels. The editor, its view and selection stay as they were; closing
//! the presenter shows them again.
//!
//! The prototype plays on its own copy of the document (`rf_proto::Player`); what is on
//! screen is composed as a small document (`rf_proto::Display`) and drawn with the same
//! scene building as the canvas. Pointer positions are window logical pixels, mapped to the
//! screen space of the prototype through the presenter's view.

use std::sync::Arc;
use crate::time::{Duration, Instant};

use kurbo::{Point, Rect, Vec2};
use rf_editor::Editor;
use rf_model::{Color, NodeId};
use rf_proto::Player;
use rf_scene::Viewport;

/// Space kept around the screen (or device) by Fit, logical pixels.
const FIT_MARGIN: f64 = 32.0;
/// Behind the prototype when the page sets no background.
pub const DEFAULT_BACKGROUND: Color = Color {
    r: 0.11,
    g: 0.11,
    b: 0.12,
    a: 1.0,
};
const BODY: Color = Color {
    r: 0.07,
    g: 0.07,
    b: 0.08,
    a: 1.0,
};

/// A device body drawn around the screen: its name, the margin around the screen and the
/// corner radius.
pub const DEVICES: [(&str, f64, f64); 3] = [
    ("Phone", 14.0, 44.0),
    ("Tablet", 22.0, 28.0),
    ("Desktop", 10.0, 8.0),
];

/// How the screen is scaled into the window.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Zoom {
    /// As large as fits (never larger than 100% would need: also scales up small screens).
    Fit,
    /// 100%.
    Actual,
}

/// What the presenter's bar asked for.
#[derive(Debug, Clone, PartialEq)]
pub enum PresentAction {
    Close,
    Restart,
    Back,
    /// Start again from this frame (a flow's start).
    Flow(NodeId),
    Device(Option<String>),
    Zoom(Zoom),
    /// Hide the opened links.
    DismissLinks,
}

pub struct Presenter {
    pub player: Player,
    /// The page's flows: name and start.
    pub flows: Vec<(String, NodeId)>,
    pub device: Option<String>,
    pub zoom: Zoom,
    /// The area below the bar, logical pixels.
    pub area: Rect,
    last_tick: Instant,
    /// Where the pointer is (logical pixels).
    cursor: Point,
    /// Links the prototype opened, shown until dismissed.
    pub links: Vec<String>,
}

/// The top-level frame holding `id` (itself included).
fn top_level(ed: &Editor, id: NodeId) -> Option<NodeId> {
    let doc = ed.doc();
    let mut cur = doc.get(id)?;
    loop {
        let p = cur.parent?;
        if doc.is_page(p) {
            return Some(cur.id);
        }
        cur = doc.get(p)?;
    }
}

impl Presenter {
    /// Starts the current page's prototype: from the top-level frame of the selection, else
    /// the first flow, else the first top-level frame. `Err`: there is nothing to play.
    pub fn start(ed: &Editor, area: Rect) -> Result<Presenter, String> {
        let page = ed.current_page();
        let doc = ed.doc();
        let preferred = ed.selection().first().and_then(|id| top_level(ed, *id));
        let start = rf_proto::start_of(doc, page, preferred)
            .ok_or("Nothing to present: this page has no top-level frame.")?;
        let measure: rf_editor::TextMeasure =
            Arc::new(|p, wrap| rf_render::measure_text(p, wrap.unwrap_or(f64::INFINITY)));
        let player = Player::new(doc, page, start, Some(measure))?;
        let flows = doc
            .get(page)
            .map(|n| {
                n.proto
                    .flows
                    .iter()
                    .filter(|f| rf_editor::is_screen(doc, f.start))
                    .map(|f| (f.name.clone(), f.start))
                    .collect()
            })
            .unwrap_or_default();
        let device = player
            .settings()
            .device
            .clone()
            .filter(|d| DEVICES.iter().any(|(n, ..)| n.eq_ignore_ascii_case(d)));
        Ok(Presenter {
            player,
            flows,
            device,
            zoom: Zoom::Fit,
            area,
            last_tick: Instant::now(),
            cursor: Point::ZERO,
            links: Vec::new(),
        })
    }

    /// The name of the frame on screen.
    pub fn screen_name(&self) -> String {
        self.player
            .doc()
            .get(self.player.screen())
            .map(|n| n.name.clone())
            .unwrap_or_default()
    }

    pub fn background(&self) -> Color {
        self.player
            .settings()
            .background
            .unwrap_or(DEFAULT_BACKGROUND)
    }

    /// The device body's margin and radius, if one is shown.
    fn body(&self) -> Option<(f64, f64)> {
        let d = self.device.as_deref()?;
        DEVICES
            .iter()
            .find(|(n, ..)| n.eq_ignore_ascii_case(d))
            .map(|(_, m, r)| (*m, *r))
    }

    /// Screen space → window logical pixels.
    pub fn view(&self) -> Viewport {
        let size = self.player.screen_size();
        let margin = self.body().map_or(0.0, |(m, _)| m);
        let (w, h) = (size.width + 2.0 * margin, size.height + 2.0 * margin);
        let zoom = match self.zoom {
            Zoom::Actual => 1.0,
            Zoom::Fit if w > 0.0 && h > 0.0 => {
                let z = ((self.area.width() - 2.0 * FIT_MARGIN) / w)
                    .min((self.area.height() - 2.0 * FIT_MARGIN) / h);
                if z.is_finite() && z > 0.01 {
                    z
                } else {
                    1.0
                }
            }
            Zoom::Fit => 1.0,
        };
        let c = self.area.center().to_vec2();
        Viewport {
            pan: c - Vec2::new(size.width, size.height) * (zoom / 2.0),
            zoom,
        }
    }

    fn to_screen(&self, p: Point) -> Point {
        self.view().screen_to_world(p)
    }

    /// What to draw now (screen space): the device body, then the prototype.
    pub fn display(&self) -> rf_proto::Display {
        let size = self.player.screen_size();
        let under: Vec<(Rect, f64, Color)> = self
            .body()
            .map(|(m, r)| {
                (
                    Rect::from_origin_size(Point::ZERO, size).inflate(m, m),
                    r,
                    BODY,
                )
            })
            .into_iter()
            .collect();
        self.player.frame(&under)
    }

    /// Hotspot outlines to draw now (window logical pixels).
    pub fn hints(&mut self) -> Vec<Rect> {
        if !self.player.hints_showing() {
            return Vec::new();
        }
        let a = self.view().to_affine();
        self.player
            .hotspots()
            .into_iter()
            .map(|r| a.transform_rect_bbox(r))
            .collect()
    }

    /// Moves the prototype's clock to now.
    pub fn tick(&mut self, now: Instant) {
        let ms = now.saturating_duration_since(self.last_tick).as_secs_f64() * 1000.0;
        self.last_tick = now;
        self.player.advance(ms);
        self.collect_links();
    }

    /// When the window must be drawn again without input: every frame while a transition
    /// plays, else when the next timer is due.
    pub fn wake(&self, now: Instant) -> Option<Instant> {
        let at = self.player.next_wake()?;
        let ms = (at - self.player.now()).max(0.0);
        if self.player.is_animating() {
            return Some(now);
        }
        now.checked_add(Duration::from_secs_f64(ms / 1000.0))
    }

    fn collect_links(&mut self) {
        for l in self.player.take_links() {
            if !self.links.contains(&l) {
                crate::files::open_url(&l);
                self.links.push(l);
            }
        }
    }

    pub fn pointer_move(&mut self, p: Point) {
        self.cursor = p;
        let s = self.to_screen(p);
        self.player.pointer_move(s);
        self.collect_links();
    }

    pub fn pointer_down(&mut self) {
        let s = self.to_screen(self.cursor);
        self.player.pointer_down(s);
        self.collect_links();
    }

    pub fn pointer_up(&mut self) {
        let s = self.to_screen(self.cursor);
        self.player.pointer_up(s);
        self.collect_links();
    }

    /// Wheel `delta` in logical pixels as the canvas gets it (positive: up / left).
    pub fn wheel(&mut self, delta: Vec2) -> bool {
        let s = self.to_screen(self.cursor);
        let zoom = self.view().zoom.max(1e-6);
        self.player.wheel(s, -delta / zoom)
    }

    pub fn key(&mut self, key: &str) -> bool {
        let ran = self.player.key(key);
        self.collect_links();
        ran
    }

    /// Applies a bar action; false for Close (the caller ends the presentation).
    pub fn apply(&mut self, a: PresentAction) -> bool {
        match a {
            PresentAction::Close => return false,
            PresentAction::Restart => self.player.restart(),
            PresentAction::Back => self.player.back(),
            PresentAction::Flow(start) => self.player.restart_from(start),
            PresentAction::Device(d) => self.device = d,
            PresentAction::Zoom(z) => self.zoom = z,
            PresentAction::DismissLinks => self.links.clear(),
        }
        true
    }
}

/// The key name the prototype's key triggers use for a winit key, with modifiers
/// (`"Shift+K"`, `"ArrowRight"`); `None` for keys they cannot name.
pub fn key_name(
    key: &winit::keyboard::Key,
    ctrl: bool,
    alt: bool,
    shift: bool,
    meta: bool,
) -> Option<String> {
    use winit::keyboard::{Key, NamedKey};
    let name = match key {
        Key::Named(
            NamedKey::Shift | NamedKey::Control | NamedKey::Alt | NamedKey::Super | NamedKey::Meta,
        ) => return None,
        Key::Named(n) => format!("{n:?}"),
        Key::Character(s) => s.to_uppercase(),
        _ => return None,
    };
    let mods = [
        ("Ctrl", ctrl),
        ("Alt", alt),
        ("Shift", shift),
        ("Meta", meta),
    ];
    let mut parts: Vec<&str> = mods.iter().filter(|(_, on)| *on).map(|(m, _)| *m).collect();
    parts.push(&name);
    Some(parts.join("+"))
}

// ---- the app's side ----

impl crate::App {
    /// Present button, Ctrl+Alt+Enter: starts the presenter (or says why not). True: redraw.
    pub(crate) fn start_present(&mut self) -> bool {
        self.props.end(&mut self.input.editor);
        self.input.end_text_edit();
        self.input.cancel();
        match Presenter::start(&self.input.editor, self.canvas) {
            Ok(p) => self.present = Some(p),
            Err(e) => self.input.notice = Some(e),
        }
        true
    }

    /// Ctrl+Alt+Enter (macOS: Command works as Ctrl), outside the presenter.
    pub(crate) fn is_present_key(&self, e: &winit::event::KeyEvent) -> bool {
        use winit::keyboard::{Key, NamedKey};
        self.present.is_none()
            && e.state == winit::event::ElementState::Pressed
            && !e.repeat
            && e.logical_key == Key::Named(NamedKey::Enter)
            && crate::command_key(self.modifiers)
            && self.modifiers.alt_key()
    }

    /// Input while presenting: `Some(redraw)` when the presenter took the event, `None` for
    /// events the app handles as always (window, focus, modifiers, drawing).
    pub(crate) fn present_event(&mut self, event: &winit::event::WindowEvent) -> Option<bool> {
        use winit::event::{ElementState, MouseButton, WindowEvent};
        use winit::keyboard::{Key, NamedKey};
        let over_ui = self
            .gui
            .as_ref()
            .is_some_and(|g| g.ctx().is_pointer_over_egui() || g.ctx().egui_wants_pointer_input());
        let typing = self
            .gui
            .as_ref()
            .is_some_and(|g| g.ctx().egui_wants_keyboard_input());
        let m = self.modifiers;
        let scale = self.scale;
        let p = self.present.as_mut()?;
        Some(match event {
            WindowEvent::KeyboardInput { event, .. } => {
                if event.state != ElementState::Pressed || event.repeat || typing {
                    return Some(false);
                }
                if event.logical_key == Key::Named(NamedKey::Escape) {
                    self.present = None;
                    return Some(true);
                }
                let Some(name) = key_name(
                    &event.logical_key,
                    m.control_key(),
                    m.alt_key(),
                    m.shift_key(),
                    m.super_key(),
                ) else {
                    return Some(false);
                };
                p.key(&name)
            }
            WindowEvent::MouseInput {
                state,
                button: MouseButton::Left,
                ..
            } => match state {
                ElementState::Pressed if over_ui => false,
                ElementState::Pressed => {
                    p.pointer_down();
                    true
                }
                ElementState::Released => {
                    p.pointer_up();
                    true
                }
            },
            WindowEvent::MouseInput { .. } => false,
            WindowEvent::CursorMoved { position, .. } => {
                p.pointer_move(Point::new(position.x / scale, position.y / scale));
                true
            }
            WindowEvent::MouseWheel { delta, .. } if !over_ui => {
                let shift = m.shift_key() && !m.control_key();
                p.wheel(crate::scroll_delta(*delta, scale, shift))
            }
            WindowEvent::MouseWheel { .. }
            | WindowEvent::PinchGesture { .. }
            | WindowEvent::DroppedFile(_) => false,
            _ => return None,
        })
    }

    /// Draws one frame of the presenter: its bar, then the prototype as it is now.
    pub(crate) fn render_present(&mut self, event_loop: &winit::event_loop::ActiveEventLoop) {
        let (Some(renderer), Some(gui), Some(window), Some(p)) = (
            &mut self.renderer,
            &mut self.gui,
            &self.window,
            &mut self.present,
        ) else {
            return;
        };
        let now = Instant::now();
        p.tick(now);
        let model = crate::ui::present_panel::PresentModel {
            flows: p.flows.clone(),
            screen: p.player.screen(),
            screen_name: p.screen_name(),
            can_back: !p.player.history().is_empty() || !p.player.overlays().is_empty(),
            device: p.device.clone(),
            zoom: p.zoom,
            hints: p.hints(),
            links: p.links.clone(),
        };
        let ((actions, area), repaint) = gui.run_present(window, &model);
        if area.width() > 0.0 && area.height() > 0.0 {
            p.area = area;
        }
        let view = p.view();
        let physical = Viewport {
            pan: view.pan * self.scale,
            zoom: view.zoom * self.scale,
        };
        self.scene.reset();
        let shown = p.display();
        let size = window.inner_size();
        let screen = Rect::new(0.0, 0.0, f64::from(size.width), f64::from(size.height));
        rf_render::build_visible_scene(&shown.doc, shown.page, &physical, screen, &mut self.scene);
        let bg = p.background();
        let bg = vello::peniko::Color::new([bg.r, bg.g, bg.b, bg.a]);
        let drawn = renderer.render_with(&self.scene, bg, |t| {
            gui.painter
                .paint(t.device, t.queue, t.encoder, t.view, t.size)
        });
        let wake = p.wake(Instant::now());
        self.repaint_at = [repaint.and_then(|d| now.checked_add(d)), wake]
            .into_iter()
            .flatten()
            .min();
        if let Err(e) = drawn {
            return self.fail(event_loop, e.to_string());
        }
        let mut changed = false;
        for a in actions {
            changed = true;
            let keep = self.present.as_mut().is_some_and(|p| p.apply(a));
            if !keep {
                self.present = None;
            }
        }
        if changed {
            self.redraw();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use kurbo::{Affine, Size};
    use rf_model::{
        Document, Interaction, NewNode, NodeKind, Paint, ProtoAction, Transition, Trigger,
    };

    fn doc() -> (Document, NodeId, NodeId) {
        let mut doc = Document::new(1);
        let page = doc.first_page();
        let mut f = NewNode::new(NodeKind::Frame, "Home", Size::new(400.0, 800.0));
        f.fills = vec![Paint::Solid(Color {
            r: 1.0,
            g: 1.0,
            b: 1.0,
            a: 1.0,
        })];
        let a = doc.insert(page, 0, f.clone()).unwrap();
        f.name = "Next".into();
        f.transform = Affine::translate((1000.0, 0.0));
        let b = doc.insert(page, 1, f).unwrap();
        doc.get_mut(a)
            .unwrap()
            .proto
            .interactions
            .push(Interaction {
                trigger: Trigger::Click,
                actions: vec![ProtoAction::Navigate {
                    to: b,
                    transition: Transition::default(),
                    preserve_scroll: false,
                }],
            });
        (doc, a, b)
    }

    #[test]
    fn starts_from_the_selected_frame_and_maps_the_window_to_the_screen() {
        let (d, a, b) = doc();
        let mut ed = Editor::new(d);
        let area = Rect::new(0.0, 40.0, 1000.0, 940.0);
        assert_eq!(Presenter::start(&ed, area).unwrap().player.screen(), a);
        ed.select_ids(&[b], false);
        let mut p = Presenter::start(&ed, area).unwrap();
        assert_eq!(p.screen_name(), "Next");
        p.apply(PresentAction::Flow(a));
        // Fit: 800 tall in 900 - 64.
        let v = p.view();
        assert!((v.zoom - 836.0 / 800.0).abs() < 1e-9);
        let c = v.to_affine() * Point::new(200.0, 400.0);
        assert!((c - area.center()).hypot() < 1e-9, "centred");
        p.apply(PresentAction::Zoom(Zoom::Actual));
        assert_eq!(p.view().zoom, 1.0);
        // A click in the window lands on the screen under it.
        p.pointer_move(area.center());
        p.pointer_down();
        p.pointer_up();
        assert_eq!(p.player.screen(), b);
        assert!(p.apply(PresentAction::Back));
        assert_eq!(p.player.screen(), a);
        assert!(!p.apply(PresentAction::Close));
        // A device body is drawn under the screen.
        p.apply(PresentAction::Device(Some("Phone".into())));
        let d = p.display();
        assert_eq!(d.doc.children(d.page).len(), 2);
        assert!(Presenter::start(&Editor::new(Document::new(1)), area).is_err());
    }

    #[test]
    fn keys_are_named_as_key_triggers_name_them() {
        use winit::keyboard::{Key, NamedKey};
        assert_eq!(
            key_name(&Key::Character("k".into()), false, false, true, false).as_deref(),
            Some("Shift+K")
        );
        assert_eq!(
            key_name(&Key::Named(NamedKey::ArrowRight), true, true, false, false).as_deref(),
            Some("Ctrl+Alt+ArrowRight")
        );
        assert_eq!(
            key_name(&Key::Named(NamedKey::Shift), false, false, true, false),
            None
        );
    }
}
