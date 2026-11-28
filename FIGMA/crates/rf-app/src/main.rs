//! rf phase 1: a window that renders the demo document, with pan and zoom.
//!
//! Redraws happen only when input changes the view or the window changes.

use std::process::ExitCode;
use std::sync::Arc;

use kurbo::{Point, Vec2};
use rf_model::Document;
use rf_render::{build_scene, demo_document, BackendChoice, Renderer};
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
/// Zoom factor per logical pixel of Ctrl+scroll: exp(40 * 0.0025) ≈ 1.105 per notch.
const ZOOM_PER_PX: f64 = 0.0025;

struct App {
    backend: BackendChoice,
    doc: Document,
    /// In logical pixels; scaled by the window's scale factor at render time.
    view: Viewport,
    scale: f64,
    scene: Scene,
    window: Option<Arc<Window>>,
    renderer: Option<Renderer>,
    error: Option<String>,
    modifiers: ModifiersState,
    space_down: bool,
    left_down: bool,
    middle_down: bool,
    /// Last cursor position, logical pixels.
    cursor: Point,
}

impl App {
    fn new(backend: BackendChoice) -> Self {
        Self {
            backend,
            doc: demo_document(),
            view: Viewport { pan: Vec2::new(40.0, 40.0), zoom: 1.0 },
            scale: 1.0,
            scene: Scene::new(),
            window: None,
            renderer: None,
            error: None,
            modifiers: ModifiersState::empty(),
            space_down: false,
            left_down: false,
            middle_down: false,
            cursor: Point::ZERO,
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

    fn panning(&self) -> bool {
        self.middle_down || (self.space_down && self.left_down)
    }

    fn render(&mut self, event_loop: &ActiveEventLoop) {
        let Some(renderer) = &mut self.renderer else { return };
        let physical = Viewport { pan: self.view.pan * self.scale, zoom: self.view.zoom * self.scale };
        self.scene.reset();
        build_scene(&self.doc, &physical, &mut self.scene);
        if let Err(e) = renderer.render(&self.scene, BACKGROUND) {
            self.fail(event_loop, e.to_string());
        }
    }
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
        match event {
            WindowEvent::CloseRequested => event_loop.exit(),
            WindowEvent::Resized(size) => {
                if let Some(r) = &mut self.renderer {
                    r.resize(size.width, size.height);
                }
                self.redraw();
            }
            WindowEvent::ScaleFactorChanged { scale_factor, .. } => {
                // winit follows this with a Resized event carrying the new physical size.
                self.scale = scale_factor;
                self.redraw();
            }
            WindowEvent::RedrawRequested => self.render(event_loop),
            WindowEvent::ModifiersChanged(m) => self.modifiers = m.state(),
            WindowEvent::KeyboardInput { event, .. } => {
                if event.logical_key == Key::Named(NamedKey::Space) {
                    self.space_down = event.state == ElementState::Pressed;
                }
            }
            WindowEvent::Focused(false) => {
                self.space_down = false;
                self.left_down = false;
                self.middle_down = false;
            }
            WindowEvent::MouseInput { state, button, .. } => {
                let down = state == ElementState::Pressed;
                match button {
                    MouseButton::Left => self.left_down = down,
                    MouseButton::Middle => self.middle_down = down,
                    _ => {}
                }
            }
            WindowEvent::CursorMoved { position, .. } => {
                let p = Point::new(position.x / self.scale, position.y / self.scale);
                if self.panning() {
                    self.view.pan += p - self.cursor;
                    self.redraw();
                }
                self.cursor = p;
            }
            WindowEvent::MouseWheel { delta, .. } => {
                let d = match delta {
                    MouseScrollDelta::LineDelta(x, y) => Vec2::new(x as f64, y as f64) * LINE_PX,
                    MouseScrollDelta::PixelDelta(p) => Vec2::new(p.x, p.y) / self.scale,
                };
                if self.modifiers.control_key() {
                    self.view.zoom_about(self.cursor, (d.y * ZOOM_PER_PX).exp());
                } else {
                    self.view.pan += d;
                }
                self.redraw();
            }
            WindowEvent::PinchGesture { delta, .. } => {
                self.view.zoom_about(self.cursor, 1.0 + delta);
                self.redraw();
            }
            _ => {}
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
