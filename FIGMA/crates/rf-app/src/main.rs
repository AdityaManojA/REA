//! rf: a window that renders a document and edits it: select, move, resize, create shapes,
//! delete, undo, files. Canvas input logic lives in `input.rs`; the panels around the
//! canvas (egui) in `ui.rs`, their property edits in `props.rs`.
//!
//! Redraws happen only when input changes something, the window changes, or the UI asks.

#![cfg_attr(all(windows, not(debug_assertions)), windows_subsystem = "windows")]

#[macro_use]
mod logging;

mod app_panels;
mod appearance;
mod assistant_panel;
#[cfg(test)]
mod appearance_stroke_tests;
mod canvas;
mod colour_space;
mod contrast;
mod effects;
mod clip;
#[cfg(not(target_arch = "wasm32"))]
mod collab_app;
/// The browser has no local network sessions (see `collab_web.rs`).
#[cfg(target_arch = "wasm32")]
#[path = "collab_web.rs"]
mod collab_app;
mod commands;
mod export;
mod files;
mod icons;
mod import;
mod import_figma;
mod inspect;
mod io_app;
mod find;
mod input;
mod layers;
#[cfg(test)]
mod large_file_tests;
mod libraries;
mod mcp_server;
mod palette;
mod present;
#[cfg(not(target_arch = "wasm32"))]
mod print;
mod props;
mod recovery;
mod rename;
mod record_app;
mod snapshots;
mod spell;
mod rulers;
mod select_menu;
mod settings;
mod scripts_panel;
mod shortcuts;
mod text;
mod ui;
#[cfg(target_arch = "wasm32")]
mod web;

/// `std::time` on the desktop; the browser's clock in WebAssembly, where std's panics.
mod time {
    #[cfg(not(target_arch = "wasm32"))]
    pub use std::time::*;
    #[cfg(target_arch = "wasm32")]
    pub use web_time::*;
}

use std::path::PathBuf;
#[cfg(not(target_arch = "wasm32"))]
use std::process::ExitCode;
use std::sync::Arc;
use crate::time::{Duration, Instant};

use canvas::{canvas_gets, Routed};
use files::Unsaved;
use input::{AppCommand, Button, FileAction, Input, KeyIn, Mods};
use kurbo::{Point, Rect, Vec2};
use props::Props;
use rf_editor::Editor;
use rf_render::{build_overlay, build_visible_scene, demo_document, page_background, BackendChoice, Renderer};
use rf_scene::Viewport;
use ui::{Action, Gui};
use vello::Scene;
use winit::application::ApplicationHandler;
#[cfg(not(target_arch = "wasm32"))]
use winit::dpi::LogicalSize;
use winit::event::{ElementState, KeyEvent, MouseButton, MouseScrollDelta, WindowEvent};
#[cfg(not(target_arch = "wasm32"))]
use winit::event_loop::EventLoop;
use winit::event_loop::{ActiveEventLoop, ControlFlow, EventLoopProxy};
use winit::keyboard::{Key, ModifiersState, NamedKey};
#[cfg(not(target_arch = "wasm32"))]
use winit::window::Icon;
use winit::window::{Window, WindowId};

#[cfg(not(target_arch = "wasm32"))]
const USAGE: &str = "usage: rf [--backend auto|vulkan|dx12|gl] [FILE.rf]";
/// Window and taskbar icon: 64x64 RGBA made by `assets/icon/make_icon.py`.
#[cfg(not(target_arch = "wasm32"))]
const ICON_RGBA: &[u8] = include_bytes!("../../../assets/icon/rf-64.rgba");
/// Canvas area before the first UI frame has measured it (only its origin matters).
const NO_PANELS: Rect = Rect::new(0.0, 0.0, 1200.0, 800.0);
/// Logical pixels scrolled per wheel notch.
const LINE_PX: f64 = 40.0;

struct App {
    backend: BackendChoice,
    input: Input,
    scale: f64,
    scene: Scene,
    window: Option<Arc<Window>>,
    renderer: Option<Renderer>,
    gui: Option<Gui>,
    props: Props,
    /// Area between the panels, logical pixels; `input.view`'s pan includes its offset.
    canvas: Rect,
    /// When the UI asked to be redrawn (tooltips, animations); `None` = only on input.
    repaint_at: Option<Instant>,
    /// The pointer was over the UI at the last move.
    pointer_on_ui: bool,
    error: Option<String>,
    modifiers: ModifiersState,
    title: String,
    /// File the document was opened from or last saved to; `None` for an unsaved new document.
    path: Option<PathBuf>,
    /// Set when a blocking dialog ran during this event; see `after_dialogs`.
    dialog_shown: bool,
    /// Top-bar and title name of an untitled preview of a version.
    untitled: Option<String>,
    /// When the last automatic version snapshot was due (see `snapshots::auto_due`).
    last_auto: Instant,
    clipboard: clip::Clipboard,
    /// Auto-save for crash recovery; does nothing until `main` opens it.
    recovery: recovery::Recovery,
    /// Theme and panel widths; saved nowhere until `main` loads them.
    settings: settings::Settings,
    /// Files dropped on the window, imported together after the event batch.
    dropped: Vec<PathBuf>,
    /// Assistant access (the live MCP server); off until the user turns it on.
    assistant: mcp_server::Assistant,
    /// The assistant panel (wave 7): a chat that edits the document through rf's tools.
    chat: assistant_panel::Chat,
    /// Wakes the event loop from the server thread.
    proxy: Option<EventLoopProxy<mcp_server::UserEvent>>,
    /// The prototype presenter, while it is open (it replaces the canvas and panels).
    present: Option<present::Presenter>,
    /// Linked library files (wave 11), checked for changes now and then.
    libraries: libraries::Libraries,
    /// The shared session on the local network, while there is one (wave 13).
    collab: collab_app::Collab,
}

/// The editor on the demo document, measuring text with rf-render (for the settle pass).
fn new_editor() -> Editor {
    let mut ed = Editor::new(demo_document());
    ed.set_text_measure(Arc::new(|p, wrap| rf_render::measure_text(p, wrap.unwrap_or(f64::INFINITY))));
    ed.set_expr_check(Arc::new(rf_proto::kind_of));
    ed
}

impl App {
    fn new(backend: BackendChoice) -> Self {
        Self {
            backend,
            input: Input::new(new_editor(), canvas::initial_view(NO_PANELS)),
            scale: 1.0,
            scene: Scene::new(),
            window: None,
            renderer: None,
            gui: None,
            props: Props::default(),
            canvas: NO_PANELS,
            repaint_at: None,
            pointer_on_ui: false,
            error: None,
            modifiers: ModifiersState::empty(),
            title: String::new(),
            untitled: None,
            last_auto: Instant::now(),
            path: None,
            dialog_shown: false,
            clipboard: clip::Clipboard::new(),
            recovery: recovery::Recovery::default(),
            settings: settings::Settings::default(),
            dropped: Vec::new(),
            assistant: mcp_server::Assistant::default(),
            chat: assistant_panel::Chat::new(App::chat_wake(None)),
            proxy: None,
            present: None,
            libraries: libraries::Libraries::default(),
            collab: collab_app::Collab::default(),
        }
    }

    fn fail(&mut self, event_loop: &ActiveEventLoop, msg: String) {
        rlog!("rf: failing: {msg}");
        #[cfg(target_arch = "wasm32")]
        web::show_message(&format!("rf stopped: {msg}"));
        self.error = Some(msg);
        event_loop.exit();
    }

    fn redraw(&self) {
        if let Some(w) = &self.window {
            w.request_redraw();
        }
    }

    fn mods(&self) -> Mods {
        Mods { shift: self.modifiers.shift_key(), ctrl: command_key(self.modifiers), alt: self.modifiers.alt_key() }
    }

    /// The window as a dialog parent. Every dialog goes through here so `after_dialogs` knows.
    fn dialog_parent(&mut self) -> Option<Arc<Window>> {
        self.dialog_shown = true;
        self.window.clone()
    }

    fn error_dialog(&mut self, text: String) {
        rlog!("rf: error: {}", text.replace('\n', " "));
        let w = self.dialog_parent();
        files::show_error(w.as_deref(), &text);
    }

    /// Dialogs swallow key and focus events, so keys released meanwhile were never seen: reset
    /// modifiers and gestures as focus loss does. Only after a dialog ran, otherwise a Ctrl
    /// that is still held would be forgotten.
    fn after_dialogs(&mut self) -> bool {
        if !std::mem::take(&mut self.dialog_shown) {
            return false;
        }
        self.modifiers = ModifiersState::empty();
        self.input.blur();
        true
    }

    /// Saves to the current path, or asks for one (always when `save_as`). True when saved.
    fn save(&mut self, save_as: bool) -> bool {
        let path = match &self.path {
            Some(p) if !save_as => p.clone(),
            current => {
                let name = files::default_file_name(current.as_deref(), rf_io::FILE_EXTENSION);
                let w = self.dialog_parent();
                match files::pick_save(w.as_deref(), &name) {
                    Some(p) => p,
                    None => return false,
                }
            }
        };
        match files::save_document(self.input.editor.doc(), &path) {
            Ok(()) => {
                self.input.editor.mark_saved();
                self.recovery.clear(Instant::now());
                self.path = Some(path);
                true
            }
            Err(e) => {
                self.error_dialog(format!("Could not save {}:\n\n{e}", path.display()));
                false
            }
        }
    }

    /// True when it is fine to replace or close the document: it is clean, or the user chose
    /// Don't save, or chose Save and the save worked.
    fn confirm_discard(&mut self) -> bool {
        if !self.input.editor.is_dirty() {
            return true;
        }
        let name = files::display_name(self.path.as_deref());
        let w = self.dialog_parent();
        match files::confirm_unsaved(w.as_deref(), &name) {
            Unsaved::Save => self.save(false),
            Unsaved::Discard => true,
            Unsaved::Cancel => false,
        }
    }

    fn install(&mut self, doc: rf_model::Document, path: Option<PathBuf>) {
        // Another document is not the shared one.
        self.collab_end();
        self.recovery.clear(Instant::now());
        self.props = Props::default();
        self.input.editor.replace_document(doc);
        self.input.view = canvas::initial_view(self.canvas);
        self.input.reset_page_views();
        self.input.forget_vector_state();
        self.input.tool = input::Tool::Select;
        self.path = path;
        self.untitled = None;
    }

    fn open(&mut self) {
        if !self.confirm_discard() {
            return;
        }
        let w = self.dialog_parent();
        let Some(path) = files::pick_open(w.as_deref()) else { return };
        match rf_io::load_document(&path) {
            Ok(doc) => self.install(doc, Some(path)),
            Err(e) => self.error_dialog(format!("Could not open {}:\n\n{e}", path.display())),
        }
    }

    #[cfg(not(target_arch = "wasm32"))]
    fn export_png(&mut self) {
        let w = self.dialog_parent();
        let page = self.input.editor.current_page();
        if rf_io::export_bounds_in(self.input.editor.doc(), page).is_none() {
            return files::show_info(w.as_deref(), "Nothing to export");
        }
        let name = files::default_file_name(self.path.as_deref(), "png");
        let Some(path) = files::pick_png(w.as_deref(), &name) else { return };
        let img = match export::render_export(self.input.editor.doc(), page, self.backend) {
            Ok(img) => img,
            Err(e) => return self.error_dialog(e.to_string()),
        };
        match rf_io::write_png(&path, img.width, img.height, &img.rgba) {
            Ok(()) => files::show_info(w.as_deref(), &format!("Exported {} to {}", img.describe(), path.display())),
            Err(e) => self.error_dialog(format!("Could not write {}:\n\n{e}", path.display())),
        }
    }

    fn run_file_action(&mut self, action: FileAction) {
        // Never write or replace a document that is mid-drag or mid-typing.
        self.props.end(&mut self.input.editor);
        self.input.end_text_edit();
        self.input.cancel();
        match action {
            FileAction::Save => _ = self.save(false),
            FileAction::SaveAs => _ = self.save(true),
            FileAction::Open => self.open(),
            FileAction::New => {
                if self.confirm_discard() {
                    self.install(files::new_document(), None);
                }
            }
            FileAction::ExportPng => self.export_settings_or_png(),
        }
    }

    /// Applies one UI action; true when something visible changed.
    fn apply(&mut self, action: Action) -> bool {
        // An open text session makes the editor ignore everything else: every action but the
        // text field's own commits it first (see `Input::end_text_edit`).
        if !is_text_action(&action) {
            self.input.end_text_edit();
        }
        if self.refused_in_inspect(&action) {
            return true;
        }
        let ed = &mut self.input.editor;
        if !matches!(action, Action::Geometry { .. } | Action::Paint { .. } | Action::EndGesture | Action::TextStyle { .. } | Action::LayoutEdit(_)) {
            self.props.end(ed);
        }
        match action {
            Action::File(a) => self.run_file_action(a),
            Action::Undo => {
                ed.undo();
                self.input.sync_page_view();
            }
            Action::Redo => {
                ed.redo();
                self.input.sync_page_view();
            }
            Action::Tool(t) => self.input.set_tool(t),
            Action::ZoomOut => canvas::zoom_by(&mut self.input.view, self.canvas, 1.0 / canvas::ZOOM_STEP),
            Action::ZoomIn => canvas::zoom_by(&mut self.input.view, self.canvas, canvas::ZOOM_STEP),
            Action::Zoom100 => canvas::zoom_to(&mut self.input.view, self.canvas, 1.0),
            Action::Fit => {
                if let Some(v) = canvas::document_bounds(ed.doc(), ed.current_page()).and_then(|b| canvas::fit(b, self.canvas)) {
                    self.input.view = v;
                }
            }
            Action::Select { id, add } => ed.select_ids(&[id], add),
            Action::Edit(cmd) => self.input.run(cmd),
            Action::Command(c) => return self.command(c),
            Action::SetVisible { id, visible } => _ = ed.set_visible(id, visible),
            Action::SetLocked { id, locked } => _ = ed.set_locked(id, locked),
            Action::Rename { id, name } => _ = ed.rename(id, name),
            Action::TextBegin(id) => {
                if ed.text_editing() != Some(id) {
                    ed.commit_text_edit();
                    ed.begin_text_edit(id);
                }
            }
            Action::TextContent { id, content } => {
                if ed.text_editing() != Some(id) {
                    ed.commit_text_edit();
                    ed.begin_text_edit(id);
                }
                if let Some((mut p, _)) = text::text_props(ed, id) {
                    p.set_content(content);
                    text::apply(ed, id, p);
                }
            }
            Action::TextCommit => ed.commit_text_edit(),
            Action::TextStyle { id, edit, dragging } => self.props.set_text_style(ed, id, edit, dragging),
            Action::Geometry { field, value, dragging } => self.props.set_geometry(ed, field, value, dragging),
            Action::Paint { edit, dragging } => self.props.set_paint(ed, edit, dragging),
            Action::View(t) => self.input.toggle(t),
            Action::Panel(a) => return self.panel(a),
            Action::SetGrids { id, grids } => _ = ed.set_layout_grids(id, grids),
            Action::Structure(e) => _ = e.apply(ed),
            Action::LayoutEdit(e) => {
                let dragging = e.dragging();
                self.props.session(ed, dragging, |ed| _ = e.apply(ed));
            }
            Action::StyleEdit(e) => _ = e.apply(ed),
            Action::ComponentEdit(e) => {
                // Instances are placed at the centre of the view.
                let centre = self.input.view.screen_to_world(self.canvas.center());
                self.input.notice = e.apply(ed, centre).err().map(|e| e.to_string());
            }
            Action::VariableEdit(e) => self.input.notice = e.apply(ed).err().map(|e| format!("Variables: {e}")),
            Action::Io(cmd) => return self.run_io(cmd),
            Action::AssistantAccess => return self.toggle_assistant(),
            Action::Chat(cmd) => return self.chat_cmd(cmd),
            Action::Inspect(cmd) => return self.inspect(cmd),
            Action::Proto(e) => {
                if let Err(e) = e.apply(&mut self.input) {
                    self.input.notice = Some(format!("Prototype: {e}"));
                }
            }
            Action::Present => return self.start_present(),
            Action::Page(cmd) => return self.page_cmd(cmd),
            Action::EndGesture => {
                let active = self.props.is_active();
                self.props.end(ed);
                return active;
            }
        }
        true
    }

    /// Runs a clipboard command; true when something visible changed.
    fn command(&mut self, c: AppCommand) -> bool {
        let view = self.input.view;
        let cursor = self.input.cursor();
        let over_canvas = self.canvas.contains(cursor) && !self.ui_wants().pointer;
        let place = clip::Place {
            pointer: over_canvas.then(|| view.screen_to_world(cursor)),
            centre: view.screen_to_world(self.canvas.center()),
            view: self.visible_world(),
        };
        match c {
            AppCommand::Copy => _ = clip::copy(&mut self.input, &mut self.clipboard, false),
            AppCommand::Cut => return clip::copy(&mut self.input, &mut self.clipboard, true),
            AppCommand::Paste => return clip::paste(&mut self.input, &mut self.clipboard, false, place),
            AppCommand::PasteInPlace => return clip::paste(&mut self.input, &mut self.clipboard, true, place),
        }
        false
    }

    fn render(&mut self, event_loop: &ActiveEventLoop) {
        if self.present.is_some() {
            return self.render_present(event_loop);
        }
        self.poll_libraries();
        let (doc_name, doc_title) = (self.doc_name(), self.window_title());
        let (Some(renderer), Some(gui), Some(window)) = (&mut self.renderer, &mut self.gui, &self.window) else {
            return;
        };
        self.props.sync(&self.input.editor);
        self.input.sync_page_view();
        // An edit the editor refused (inside an instance, a component containing itself).
        if let Some(why) = self.input.editor.take_refusal() {
            self.input.notice = Some(why);
        }
        if ui::colour_picker::picking(gui.ctx()) {
            self.input.notice = Some("Eyedropper: click a colour on the canvas, Esc cancels".into());
        }
        let focus_text = std::mem::take(&mut self.input.focus_text);
        let (overlay, labels) = self.input.overlay_and_labels();
        let marks = rulers::Marks {
            view: self.input.view,
            opts: self.input.opts,
            origin: self.input.ruler_origin(),
            selection: self.input.editor.selection_bounds(),
            labels,
            drop_hint: self.input.layout_drop_hint(),
        };
        let model = ui::Model {
            editor: &self.input.editor,
            tool: self.input.tool,
            zoom: self.input.view.zoom,
            file_name: doc_name,
            dirty: self.input.editor.is_dirty(),
            focus_text,
            status: self.input.status(),
            entered: self.input.scope_bounds().map(|b| self.input.view.to_affine().transform_rect_bbox(b)),
            marks,
            assistant: self.assistant.indicator(),
            inspect: self.input.inspect,
            prototype: self.input.prototype,
            chat: Some(&self.chat),
        };
        gui.ime_caret = self.input.text_caret_rect();
        let (frame, repaint) = gui.run(window, &model);
        self.settings.keep_widths(gui.ctx());
        if frame.canvas.width() > 0.0 && frame.canvas != self.canvas {
            self.input.view = canvas::reanchor(self.input.view, self.canvas, frame.canvas);
            self.canvas = frame.canvas;
        }
        self.input.canvas = self.canvas;
        let view = self.input.view;
        let physical = Viewport { pan: view.pan * self.scale, zoom: view.zoom * self.scale };
        self.scene.reset();
        let (doc, page) = (self.input.editor.doc(), self.input.editor.current_page());
        let size = window.inner_size();
        let shown = Rect::new(0.0, 0.0, f64::from(size.width), f64::from(size.height));
        build_visible_scene(doc, page, &physical, shown, &mut self.scene);
        // The eyedropper reads the frame as drawn, so selection marks stay out of it.
        let picking = ui::colour_picker::picking(gui.ctx());
        if !picking {
            build_overlay(&overlay, &physical, &mut self.scene);
            if let Some(marks) = self.input.text_marks(Instant::now()) {
                rf_render::build_text_edit_overlay(doc, &marks, &physical, self.scale, &mut self.scene);
            }
        }
        renderer.set_colour_vision(self.input.opts.colour_vision);
        let drawn = renderer.render_with(&self.scene, page_background(doc, page), |t| gui.painter.paint(t.device, t.queue, t.encoder, t.view, t.size));
        if let Err(e) = drawn {
            return self.fail(event_loop, e.to_string());
        }
        let title = doc_title;
        if title != self.title {
            window.set_title(&title);
            #[cfg(target_arch = "wasm32")]
            web::set_title(&title);
            self.title = title;
        }
        self.repaint_at = repaint.and_then(|d| Instant::now().checked_add(d));
        // The caret blinks while a text is edited on the canvas.
        if let Some(blink) = self.input.next_blink(Instant::now()) {
            self.repaint_at = Some(self.repaint_at.map_or(blink, |t| t.min(blink)));
        }
        // Applied after drawing so dialogs never open mid-frame; the next frame shows them.
        let mut changed = false;
        for a in frame.actions {
            changed |= self.apply(a);
        }
        let after_dialog = self.after_dialogs();
        // A focus request shows its result (the field's caret) in the next frame.
        if changed || after_dialog || focus_text {
            self.redraw();
        }
    }

    /// Puts the UI on the window's renderer and shows the window; fails without a renderer.
    fn attach(&mut self, event_loop: &ActiveEventLoop, window: Arc<Window>, renderer: Result<Renderer, rf_render::RenderError>) {
        match renderer {
            Ok(r) => {
                rlog!("rf: rendering with {}", r.adapter_info());
                let mut gui = Gui::new(&window, r.device(), r.surface_format());
                self.settings.publish(gui.ctx());
                if let Some(p) = &self.proxy {
                    gui.init_access(event_loop, &window, p.clone());
                }
                self.gui = Some(gui);
                self.renderer = Some(r);
            }
            Err(e) => return self.fail(event_loop, e.to_string()),
        }
        window.set_visible(true);
        window.request_redraw();
        self.window = Some(window);
        self.offer_recovery();
    }

    fn ui_wants(&self) -> canvas::UiWants {
        let mut w = self.gui.as_ref().map_or_else(Default::default, |g| g.wants(self.input.cursor(), self.canvas));
        // The text field was asked to take the keyboard but no UI frame has run since.
        w.keyboard |= self.input.focus_text;
        w
    }

    /// Canvas gets `event` (per `canvas_gets`); a property gesture ends first.
    fn route(&mut self, event: Routed) -> bool {
        let ok = canvas_gets(event, self.ui_wants());
        if ok {
            self.props.end(&mut self.input.editor);
        }
        ok
    }
}

/// The text field's own actions, which work on the open text session instead of ending it.
fn is_text_action(action: &Action) -> bool {
    matches!(action, Action::TextBegin(_) | Action::TextContent { .. } | Action::TextCommit | Action::TextStyle { .. } | Action::EndGesture)
        || matches!(action, Action::Panel(palette::PanelAction::SpellFix { .. } | palette::PanelAction::SpellLearn(_)))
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

/// rf's Ctrl: the Control key, and on macOS Command too (where Mac shortcuts are).
fn command_key(m: ModifiersState) -> bool {
    m.control_key() || (cfg!(target_os = "macos") && m.super_key())
}

/// The key a shortcut reads. macOS: Option changes what a letter types (Option+A is "å"), so
/// with Option held a letter is read as itself (winit already does so with Control or Command).
#[cfg(target_os = "macos")]
fn shortcut_key(event: &KeyEvent, alt: bool) -> Key {
    use winit::platform::modifier_supplement::KeyEventExtModifierSupplement;
    match event.key_without_modifiers() {
        Key::Character(c) if alt && c.chars().next().is_some_and(|c| c.is_ascii_alphabetic()) => Key::Character(c),
        _ => event.logical_key.clone(),
    }
}

#[cfg(not(target_os = "macos"))]
fn shortcut_key(event: &KeyEvent, _alt: bool) -> Key {
    event.logical_key.clone()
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
        Key::Named(NamedKey::Tab) => KeyIn::Tab,
        Key::Named(NamedKey::Enter) => KeyIn::Enter,
        Key::Named(NamedKey::PageUp) => KeyIn::PageUp,
        Key::Named(NamedKey::PageDown) => KeyIn::PageDown,
        Key::Named(NamedKey::F1) => KeyIn::F1,
        Key::Character(s) => KeyIn::Char(s.chars().next()?.to_ascii_lowercase()),
        _ => return None,
    })
}

impl ApplicationHandler<mcp_server::UserEvent> for App {
    /// The live server queued tool calls, or the assistant panel's request made progress:
    /// run them here, on the UI thread.
    fn user_event(&mut self, _event_loop: &ActiveEventLoop, event: mcp_server::UserEvent) {
        let changed = match event {
            #[cfg(not(target_arch = "wasm32"))]
            mcp_server::UserEvent::Assistant => self.pump_assistant(),
            mcp_server::UserEvent::Chat => self.step_chat(),
            #[cfg(not(target_arch = "wasm32"))]
            mcp_server::UserEvent::Access(e) => self.gui.as_mut().is_some_and(|g| g.on_access(e)),
            // Handled in `about_to_wait`, which runs next.
            #[cfg(not(target_arch = "wasm32"))]
            mcp_server::UserEvent::Collab => false,
            #[cfg(target_arch = "wasm32")]
            mcp_server::UserEvent::Web => self.web_done(_event_loop),
        };
        // The assistant may have edited the document.
        self.collab.touch();
        if changed {
            self.redraw();
        }
    }

    fn resumed(&mut self, event_loop: &ActiveEventLoop) {
        if self.window.is_some() {
            return;
        }
        #[cfg(not(target_arch = "wasm32"))]
        let attrs = Window::default_attributes()
            .with_title("rf")
            .with_window_icon(Icon::from_rgba(ICON_RGBA.to_vec(), 64, 64).ok())
            .with_inner_size(LogicalSize::new(1200.0, 800.0))
            // Shown once screen-reader support is connected (AccessKit needs that order).
            .with_visible(false);
        // Linux: the app id that names rf.desktop, so desktops on Wayland (which ignore the
        // window icon) show rf's icon and name for the window. X11 gets the same class.
        #[cfg(target_os = "linux")]
        let attrs = winit::platform::wayland::WindowAttributesExtWayland::with_name(attrs, "rf", "rf");
        #[cfg(target_arch = "wasm32")]
        let attrs = web::window_attributes();
        let window = match event_loop.create_window(attrs) {
            Ok(w) => Arc::new(w),
            Err(e) => return self.fail(event_loop, format!("could not create a window: {e}")),
        };
        rlog!("rf: window created");
        self.scale = window.scale_factor();
        // The browser opens the GPU asynchronously: `web_done` attaches the renderer.
        #[cfg(target_arch = "wasm32")]
        {
            web::open_renderer(window.clone());
            self.window = Some(window);
        }
        #[cfg(not(target_arch = "wasm32"))]
        {
            let size = window.inner_size();
            let r = Renderer::new(window.clone(), size.width, size.height, self.backend);
            self.attach(event_loop, window, r);
        }
    }

    /// The system ends rf without a close request (macOS: Quit in the app menu, or logging
    /// out) when rf itself did not ask to exit: unsaved work is kept as a recovery copy, which
    /// the next start offers to restore. (The browser keeps no recovery copies.)
    #[cfg(not(target_arch = "wasm32"))]
    fn exiting(&mut self, event_loop: &ActiveEventLoop) {
        if !event_loop.exiting() {
            self.keep_recovery_copy();
        }
    }

    fn about_to_wait(&mut self, event_loop: &ActiveEventLoop) {
        if self.flush_drops() {
            self.after_dialogs();
            self.redraw();
        }
        let autosave = self.auto_save();
        let (shared, collab) = self.collab_tick();
        if shared {
            self.redraw();
        }
        if self.repaint_at.is_some_and(|t| t <= Instant::now()) {
            self.repaint_at = None;
            self.redraw();
        }
        // An overdue copy still being written is looked at again shortly.
        let autosave = autosave.map(|t| t.max(Instant::now() + Duration::from_secs(1)));
        match self.repaint_at.into_iter().chain(autosave).chain(collab).min() {
            Some(t) => event_loop.set_control_flow(ControlFlow::WaitUntil(t)),
            None => event_loop.set_control_flow(ControlFlow::Wait),
        }
    }

    fn window_event(&mut self, event_loop: &ActiveEventLoop, _id: WindowId, event: WindowEvent) {
        // Input may have changed the document (pointer moves only during a drag).
        if !matches!(event, WindowEvent::RedrawRequested | WindowEvent::CursorMoved { .. }) || self.input.gesture_active() {
            self.collab.touch();
        }
        let ui_repaint = match (&mut self.gui, &self.window) {
            // egui asks to repaint on every redraw: passing that on would never stop drawing.
            _ if matches!(event, WindowEvent::RedrawRequested) => false,
            (Some(g), Some(w)) => g.on_event(w, &event),
            _ => false,
        };
        // Pointer moves over the bare canvas need no UI repaint (egui asks for one on every
        // move); moves over, onto or off the panels do, for hover feedback.
        let ui_repaint = match event {
            WindowEvent::CursorMoved { position, .. } => {
                let p = Point::new(position.x / self.scale, position.y / self.scale);
                let on_ui = self.ui_wants().pointer || !self.canvas.contains(p);
                ui_repaint && (std::mem::replace(&mut self.pointer_on_ui, on_ui) || on_ui)
            }
            _ => ui_repaint,
        };
        if let Some(changed) = self.present_event(&event) {
            if changed {
                self.redraw();
            }
            return;
        }
        if let Some(changed) = self.eyedropper_event(&event) {
            if changed {
                self.redraw();
            }
            return;
        }
        let changed = match event {
            WindowEvent::MouseInput { state: ElementState::Pressed, button: MouseButton::Right, .. } => {
                self.route(Routed::PointerDown) && self.open_select_menu()
            }
            WindowEvent::CloseRequested => {
                if self.confirm_discard() {
                    event_loop.exit();
                }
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
            // While a text is edited on the canvas its keys go to it first.
            WindowEvent::KeyboardInput { event, .. } if self.is_present_key(&event) => self.start_present(),
            WindowEvent::KeyboardInput { event, .. } if self.text_key_event(&event).is_some() => true,
            WindowEvent::Ime(ime) => self.text_ime_event(&ime),
            WindowEvent::KeyboardInput { event, .. } => {
                let pressed = event.state == ElementState::Pressed;
                if event.logical_key == Key::Named(NamedKey::Space) {
                    // A release always reaches the canvas so Space cannot stick.
                    if !pressed || self.route(Routed::Space) {
                        self.input.space(pressed);
                    }
                    false
                } else {
                    match key_in(&shortcut_key(&event, self.modifiers.alt_key())) {
                        Some(k) if pressed && !self.route(Routed::Key(k, self.mods())) => false,
                        // App commands of the registry (dialogs, panels, clipboard, zoom);
                        // one press opens one dialog. Canvas commands go to the canvas.
                        Some(k) if pressed => match commands::app_key(k, self.mods()) {
                            Some(a) if event.repeat && !commands::repeats(&a) => false,
                            Some(a) => self.apply(a),
                            None => self.input.key(k, self.mods()),
                        },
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
                let right = button == MouseButton::Right;
                let button = match button {
                    MouseButton::Left => Some(Button::Left),
                    MouseButton::Middle => Some(Button::Middle),
                    _ => None,
                };
                let at = self.input.cursor();
                // A right-click on a misspelt word being edited: spelling suggestions.
                if right && state == ElementState::Pressed && self.route(Routed::PointerDown) && self.spell_menu(at) {
                    self.redraw();
                }
                match (state, button) {
                    (_, None) => false,
                    (ElementState::Pressed, Some(b)) => {
                        self.route(Routed::PointerDown) && self.input.pointer_down(at, b, self.mods())
                    }
                    // Releases always reach the canvas: a drag started there must end.
                    (ElementState::Released, Some(b)) => self.input.pointer_up(at, b),
                }
            }
            WindowEvent::CursorMoved { position, .. } => {
                let p = Point::new(position.x / self.scale, position.y / self.scale);
                self.input.pointer_move(p)
            }
            WindowEvent::MouseWheel { delta, .. } if self.route(Routed::Wheel) => {
                let ctrl = command_key(self.modifiers);
                let d = scroll_delta(delta, self.scale, self.modifiers.shift_key() && !ctrl);
                self.input.wheel(d, ctrl)
            }
            WindowEvent::PinchGesture { delta, .. } if self.route(Routed::Wheel) => self.input.pinch(delta),
            WindowEvent::DroppedFile(_) if self.input.inspect => {
                self.input.notice = Some(input::READ_ONLY.into());
                true
            }
            WindowEvent::DroppedFile(path) => {
                self.drop_file(path);
                false
            }
            _ => false,
        };
        self.auto_snapshot();
        let after_dialog = self.after_dialogs();
        if changed || after_dialog || ui_repaint {
            self.redraw();
        }
    }
}

/// Command line: the backend and the file to open (the first argument that is not a flag;
/// this is what a double-clicked `.rf` file passes).
#[cfg(not(target_arch = "wasm32"))]
#[derive(Debug, PartialEq)]
struct Cli {
    backend: BackendChoice,
    open: Option<PathBuf>,
}

#[cfg(not(target_arch = "wasm32"))]
fn parse_args(args: impl IntoIterator<Item = String>) -> Result<Cli, String> {
    let mut cli = Cli { backend: BackendChoice::Auto, open: None };
    let mut args = args.into_iter();
    while let Some(arg) = args.next() {
        let value = match arg.as_str() {
            "--backend" => args.next().ok_or("--backend needs a value")?,
            "-h" | "--help" => return Err(String::new()),
            _ if arg.starts_with('-') && arg.len() > 1 => match arg.strip_prefix("--backend=") {
                Some(v) => v.to_string(),
                None => return Err(format!("unknown argument: {arg}")),
            },
            _ => {
                if cli.open.is_some() {
                    return Err(format!("more than one file given: {arg}"));
                }
                cli.open = Some(PathBuf::from(arg));
                continue;
            }
        };
        cli.backend = BackendChoice::parse(&value).ok_or(format!("unknown backend: {value}"))?;
    }
    Ok(cli)
}

/// In the browser the page's script starts the app (`web::start`).
#[cfg(target_arch = "wasm32")]
fn main() {
    web::start();
}

#[cfg(not(target_arch = "wasm32"))]
fn main() -> ExitCode {
    logging::init();
    logging::install_panic_hook();
    let cli = match parse_args(std::env::args().skip(1)) {
        Ok(c) => c,
        Err(msg) => {
            if !msg.is_empty() {
                rlog!("rf: {msg}");
            }
            rlog!("{USAGE}");
            if logging::windowed() {
                logging::show_dialog(&format!("{}{USAGE}", if msg.is_empty() { String::new() } else { format!("{msg}\n\n") }));
            }
            return if msg.is_empty() { ExitCode::SUCCESS } else { ExitCode::from(2) };
        }
    };
    let backend = cli.backend;
    // Startup progress is logged so a hard crash can be located (see `logging.rs`).
    rlog!("rf: starting {} ({backend:?})", env!("CARGO_PKG_VERSION"));
    let event_loop = match EventLoop::<mcp_server::UserEvent>::with_user_event().build() {
        Ok(l) => l,
        Err(e) => {
            logging::fatal(&format!("Could not start the window system: {e}"));
            return ExitCode::FAILURE;
        }
    };
    let mut app = App::new(backend);
    app.proxy = Some(event_loop.create_proxy());
    app.chat = assistant_panel::Chat::new(App::chat_wake(app.proxy.as_ref()));
    if let Some(path) = cli.open {
        match rf_io::load_document(&path) {
            Ok(doc) => {
                rlog!("rf: opened {}", path.display());
                app.install(doc, Some(path));
            }
            Err(e) => {
                // Not fatal: the editor starts with its default document.
                let text = format!("Could not open {}:\n\n{e}", path.display());
                rlog!("rf: error: {}", text.replace('\n', " "));
                if logging::windowed() {
                    logging::show_dialog(&text);
                }
            }
        }
    }
    if let Some(path) = settings::default_path() {
        app.settings = settings::Settings::load(path);
    }
    if let Some(dir) = app_panels::recovery_dir() {
        app.recovery = recovery::Recovery::open(&dir);
    }
    if let Err(e) = event_loop.run_app(&mut app) {
        app.keep_recovery_copy();
        logging::fatal(&format!("The event loop failed: {e}"));
        return ExitCode::FAILURE;
    }
    match app.error.take() {
        Some(e) => {
            app.keep_recovery_copy();
            logging::fatal(&e);
            ExitCode::FAILURE
        }
        None => {
            // The document was saved or given up on in `confirm_discard`.
            app.recovery.close();
            ExitCode::SUCCESS
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use winit::dpi::PhysicalPosition;

    #[test]
    fn control_is_rfs_ctrl_and_on_macos_command_is_too() {
        assert!(command_key(ModifiersState::CONTROL));
        assert!(command_key(ModifiersState::CONTROL | ModifiersState::SHIFT));
        assert_eq!(command_key(ModifiersState::SUPER), cfg!(target_os = "macos"));
        assert!(!command_key(ModifiersState::ALT | ModifiersState::SHIFT));
    }

    #[test]
    fn the_editor_measures_text_with_rf_render_also_after_opening_a_file() {
        let mut app = App::new(BackendChoice::Auto);
        let p = rf_model::TextProps::new("Hello", 20.0);
        let want = rf_render::measure_text(&p, f64::INFINITY);
        assert_eq!(app.input.editor.measure_text(&p, None), Some(want));
        app.install(rf_model::Document::new(1), None);
        assert_eq!(app.input.editor.measure_text(&p, Some(40.0)), Some(rf_render::measure_text(&p, 40.0)));
    }

    #[test]
    fn ui_actions_commit_an_open_text_session_first_except_the_fields_own() {
        let mut app = App::new(BackendChoice::Auto);
        let ed = &mut app.input.editor;
        let t = text::create_with(ed, Point::new(-900.0, -900.0), "Text");
        let other = layers::rows(ed.doc(), ed.current_page()).into_iter().find(|r| r.id != t).unwrap().id;
        let steps = |app: &mut App| {
            let mut n = 0;
            while app.input.editor.undo() {
                n += 1;
            }
            for _ in 0..n {
                app.input.editor.redo();
            }
            n
        };
        let base = steps(&mut app);
        app.apply(Action::TextBegin(t));
        for c in ["A", "AB", "ABC"] {
            app.apply(Action::TextContent { id: t, content: c.into() });
            app.apply(Action::EndGesture);
        }
        assert_eq!(app.input.editor.text_editing(), Some(t), "typing and idle frames keep the session");
        app.apply(Action::Select { id: other, add: false });
        assert_eq!(app.input.editor.selection(), &[other]);
        assert_eq!(app.input.editor.text_editing(), None);
        assert_eq!(steps(&mut app), base + 1, "the whole typing session is one step");
        // Undo from the top bar while typing: commits, then undoes the typing.
        app.apply(Action::TextContent { id: t, content: "XYZ".into() });
        app.apply(Action::Undo);
        assert_eq!(text::text_props(&app.input.editor, t).unwrap().0.content, "ABC");
        // A tool change commits too; emptied text is deleted.
        app.apply(Action::TextContent { id: t, content: String::new() });
        app.apply(Action::Tool(input::Tool::Rectangle));
        assert!(app.input.editor.doc().get(t).is_none());
        assert_eq!(app.input.tool, input::Tool::Rectangle);
    }

    #[test]
    fn zoom_and_clipboard_commands_run_through_the_app() {
        let mut app = App::new(BackendChoice::Auto);
        app.input.view.zoom_about(Point::new(100.0, 100.0), 3.0);
        assert!(app.apply(Action::Zoom100));
        assert!((app.input.view.zoom - 1.0).abs() < 1e-12, "Ctrl+0");
        assert!(app.apply(Action::Fit));
        let want = canvas::fit(canvas::document_bounds(app.input.editor.doc(), app.input.editor.current_page()).unwrap(), app.canvas).unwrap();
        assert_eq!(app.input.view, want, "Ctrl+1");
        app.apply(Action::ZoomIn);
        assert!((app.input.view.zoom - want.zoom * canvas::ZOOM_STEP).abs() < 1e-9);
        app.apply(Action::ZoomOut);
        assert!((app.input.view.zoom - want.zoom).abs() < 1e-9);
        // Copy + paste (the in-process clipboard in tests): one new layer, one undo step.
        let id = layers::rows(app.input.editor.doc(), app.input.editor.current_page())[0].id;
        app.apply(Action::Select { id, add: false });
        let n = app.input.editor.doc().len();
        app.apply(Action::Command(AppCommand::Copy));
        assert!(app.apply(Action::Command(AppCommand::PasteInPlace)));
        assert!(app.input.editor.doc().len() > n);
        assert!(app.input.editor.undo());
        assert_eq!(app.input.editor.doc().len(), n);
        // Edit commands from the menu go through `Input::run`.
        app.apply(Action::Edit(input::EditCmd::Delete));
        assert!(app.input.editor.doc().get(id).is_none());
    }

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

    #[test]
    fn first_non_flag_argument_is_the_file_to_open() {
        let args = |a: &[&str]| parse_args(a.iter().map(|s| s.to_string()));
        assert_eq!(args(&[]).unwrap(), Cli { backend: BackendChoice::Auto, open: None });
        let c = args(&[r"C:\Users\me\My Design.rf"]).unwrap();
        assert_eq!(c.open, Some(PathBuf::from(r"C:\Users\me\My Design.rf")));
        let c = args(&["--backend", "dx12", "a.rf"]).unwrap();
        assert_eq!((c.backend, c.open), (BackendChoice::Dx12, Some(PathBuf::from("a.rf"))));
        let c = args(&["b.rf", "--backend=gl"]).unwrap();
        assert_eq!((c.backend, c.open), (BackendChoice::Gl, Some(PathBuf::from("b.rf"))));
        assert!(args(&["a.rf", "b.rf"]).is_err());
        assert!(args(&["--nope"]).is_err());
        assert!(args(&["--backend"]).is_err());
        assert_eq!(args(&["--help"]), Err(String::new()));
    }
}
