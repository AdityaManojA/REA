//! rf phase 2: a window that renders the demo document and edits it: select, move,
//! resize, create shapes, delete, undo. Input logic lives in `input.rs`.
//!
//! Redraws happen only when input changes something or the window changes.

mod input;

use std::process::ExitCode;
use std::sync::Arc;

use input::{Button, Input, KeyIn, Mods};
use kurbo::{Point, Vec2};
use rf_editor::Editor;
use rf_render::{build_overlay, build_scene, demo_document, BackendChoice, Renderer};
use rf_scene::Viewport;
use vello::peniko::Color;
use vello::Scene;
use winit::application::ApplicationHandler;
use winit::dpi::LogicalSize;
use winit::event::{ElementState, MouseButton, MouseScrollDelta, WindowEvent};
use winit::event_loop::{ActiveEventLoop, EventLoop};
use winit::keyboard::{Key, ModifiersState, NamedKey};
use winit::window::{Window, WindowId};

const USAGE: &str = "usage: rf [--backend auto|vulkan|dx12|gl]";
const BACKGROUND: Color = Color::from_rgba8(232, 232, 236, 255);
/// Logical pixels scrolled per wheel notch.
const LINE_PX: f64 = 40.0;

struct App {
    backend: BackendChoice,
    input: Input,
    scale: f64,
    scene: Scene,
    window: Option<Arc<Window>>,
    renderer: Option<Renderer>,
    error: Option<String>,
    modifiers: ModifiersState,
    title: String,
}

impl App {
    fn new(backend: BackendChoice) -> Self {
        let view = Viewport { pan: Vec2::new(40.0, 40.0), zoom: 1.0 };
        Self {
            backend,
            input: Input::new(Editor::new(demo_document()), view),
            scale: 1.0,
            scene: Scene::new(),
            window: None,
            renderer: None,
            error: None,
            modifiers: ModifiersState::empty(),
            title: String::new(),
        }
    }

    fn fail(&mut self, event_loop: &ActiveEventLoop, msg: String) {
        self.error = Some(msg);
        event_loop.exit();
    }

    fn redraw(&self) {
        if let Some(w) = &self.window {
            w.request_redraw();
        }
    }

    fn mods(&self) -> Mods {
        Mods { shift: self.modifiers.shift_key(), ctrl: self.modifiers.control_key() }
    }

    fn render(&mut self, event_loop: &ActiveEventLoop) {
        let Some(renderer) = &mut self.renderer else { return };
        let view = self.input.view;
        let physical = Viewport { pan: view.pan * self.scale, zoom: view.zoom * self.scale };
        self.scene.reset();
        build_scene(self.input.editor.doc(), &physical, &mut self.scene);
        build_overlay(&self.input.overlay(), &physical, &mut self.scene);
        if let Err(e) = renderer.render(&self.scene, BACKGROUND) {
            return self.fail(event_loop, e.to_string());
        }
        let title = self.input.title();
        if title != self.title {
            if let Some(w) = &self.window {
                w.set_title(&title);
            }
            self.title = title;
        }
    }
}

/// Wheel delta in logical pixels. A notched wheel scrolls `LINE_PX` per notch, vertically,
/// or horizontally with Shift (Windows does not swap axes itself). Touchpad pixel deltas are
/// used as they come.
fn scroll_delta(delta: MouseScrollDelta, scale: f64, shift: bool) -> Vec2 {
    match delta {
        MouseScrollDelta::LineDelta(x, y) if shift && x == 0.0 => Vec2::new(y as f64, 0.0) * LINE_PX,
        MouseScrollDelta::LineDelta(x, y) => Vec2::new(x as f64, y as f64) * LINE_PX,
        MouseScrollDelta::PixelDelta(p) => Vec2::new(p.x, p.y) / scale,
    }
}

/// Maps a winit key to the input state machine's key, if it is one we use.
fn key_in(key: &Key) -> Option<KeyIn> {
    Some(match key {
        Key::Named(NamedKey::Escape) => KeyIn::Escape,
        Key::Named(NamedKey::Delete | NamedKey::Backspace) => KeyIn::Delete,
        Key::Named(NamedKey::ArrowLeft) => KeyIn::Left,
        Key::Named(NamedKey::ArrowRight) => KeyIn::Right,
        Key::Named(NamedKey::ArrowUp) => KeyIn::Up,
        Key::Named(NamedKey::ArrowDown) => KeyIn::Down,
        Key::Character(s) => KeyIn::Char(s.chars().next()?.to_ascii_lowercase()),
        _ => return None,
    })
}

impl ApplicationHandler for App {
    fn resumed(&mut self, event_loop: &ActiveEventLoop) {
        if self.window.is_some() {
            return;
        }
        let attrs = Window::default_attributes()
            .with_title("rf")
            .with_inner_size(LogicalSize::new(1200.0, 800.0));
        let window = match event_loop.create_window(attrs) {
            Ok(w) => Arc::new(w),
            Err(e) => return self.fail(event_loop, format!("could not create a window: {e}")),
        };
        eprintln!("rf: window created");
        self.scale = window.scale_factor();
        let size = window.inner_size();
        match Renderer::new(window.clone(), size.width, size.height, self.backend) {
            Ok(r) => {
                eprintln!("rf: rendering with {}", r.adapter_info());
                self.renderer = Some(r);
            }
            Err(e) => return self.fail(event_loop, e.to_string()),
        }
        window.request_redraw();
        self.window = Some(window);
    }

    fn window_event(&mut self, event_loop: &ActiveEventLoop, _id: WindowId, event: WindowEvent) {
        let changed = match event {
            WindowEvent::CloseRequested => {
                event_loop.exit();
                false
            }
            WindowEvent::Resized(size) => {
                if let Some(r) = &mut self.renderer {
                    r.resize(size.width, size.height);
                }
                true
            }
            WindowEvent::ScaleFactorChanged { scale_factor, .. } => {
                // winit follows this with a Resized event carrying the new physical size.
                self.scale = scale_factor;
                true
            }
            WindowEvent::RedrawRequested => {
                self.render(event_loop);
                false
            }
            WindowEvent::ModifiersChanged(m) => {
                self.modifiers = m.state();
                self.input.set_mods(self.mods())
            }
            WindowEvent::KeyboardInput { event, .. } => {
                let pressed = event.state == ElementState::Pressed;
                if event.logical_key == Key::Named(NamedKey::Space) {
                    self.input.space(pressed);
                    false
                } else {
                    match key_in(&event.logical_key) {
                        Some(k) if pressed => self.input.key(k, self.mods()),
                        _ => false,
                    }
                }
            }
            WindowEvent::Focused(false) => {
                // A Ctrl/Shift released in another window must not stay held here (a stuck
                // Ctrl turns the wheel into zoom).
                self.modifiers = ModifiersState::empty();
                self.input.blur();
                true
            }
            WindowEvent::MouseInput { state, button, .. } => {
                let button = match button {
                    MouseButton::Left => Button::Left,
                    MouseButton::Middle => Button::Middle,
                    _ => return,
                };
                let at = self.input.cursor();
                match state {
                    ElementState::Pressed => self.input.pointer_down(at, button, self.mods()),
                    ElementState::Released => self.input.pointer_up(at, button),
                }
            }
            WindowEvent::CursorMoved { position, .. } => {
                let p = Point::new(position.x / self.scale, position.y / self.scale);
                self.input.pointer_move(p)
            }
            WindowEvent::MouseWheel { delta, .. } => {
                let shift = self.modifiers.shift_key() && !self.modifiers.control_key();
                let d = scroll_delta(delta, self.scale, shift);
                self.input.wheel(d, self.modifiers.control_key())
            }
            WindowEvent::PinchGesture { delta, .. } => self.input.pinch(delta),
            _ => false,
        };
        if changed {
            self.redraw();
        }
    }
}

fn parse_args() -> Result<BackendChoice, String> {
    let mut backend = BackendChoice::Auto;
    let mut args = std::env::args().skip(1);
    while let Some(arg) = args.next() {
        let value = match arg.as_str() {
            "--backend" => args.next().ok_or("--backend needs a value")?,
            "-h" | "--help" => return Err(String::new()),
            _ => match arg.strip_prefix("--backend=") {
                Some(v) => v.to_string(),
                None => return Err(format!("unknown argument: {arg}")),
            },
        };
        backend = BackendChoice::parse(&value).ok_or(format!("unknown backend: {value}"))?;
    }
    Ok(backend)
}

fn main() -> ExitCode {
    let backend = match parse_args() {
        Ok(b) => b,
        Err(msg) => {
            if !msg.is_empty() {
                eprintln!("rf: {msg}");
            }
            eprintln!("{USAGE}");
            return if msg.is_empty() { ExitCode::SUCCESS } else { ExitCode::from(2) };
        }
    };
    // Startup progress goes to stderr so a hard crash can be located from the log.
    eprintln!("rf: starting ({backend:?})");
    let event_loop = match EventLoop::new() {
        Ok(l) => l,
        Err(e) => {
            eprintln!("rf: error: could not start the window system: {e}");
            return ExitCode::FAILURE;
        }
    };
    let mut app = App::new(backend);
    if let Err(e) = event_loop.run_app(&mut app) {
        eprintln!("rf: error: {e}");
        return ExitCode::FAILURE;
    }
    match app.error {
        Some(e) => {
            eprintln!("rf: error: {e}");
            ExitCode::FAILURE
        }
        None => ExitCode::SUCCESS,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use winit::dpi::PhysicalPosition;

    #[test]
    fn wheel_notch_pans_vertically_shift_horizontally_touchpad_as_is() {
        let line = MouseScrollDelta::LineDelta(0.0, -1.0);
        assert_eq!(scroll_delta(line, 2.0, false), Vec2::new(0.0, -LINE_PX));
        assert_eq!(scroll_delta(line, 2.0, true), Vec2::new(-LINE_PX, 0.0));
        let tilt = MouseScrollDelta::LineDelta(1.0, 0.0);
        assert_eq!(scroll_delta(tilt, 1.0, true), Vec2::new(LINE_PX, 0.0));
        let pad = MouseScrollDelta::PixelDelta(PhysicalPosition::new(6.0, -4.0));
        assert_eq!(scroll_delta(pad, 2.0, true), Vec2::new(3.0, -2.0));
    }
}
