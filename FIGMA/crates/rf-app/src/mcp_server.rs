//! Assistant access: the live MCP server inside the app, so an AI assistant (an MCP client
//! on this computer) can read and edit the open document while the user watches.
//!
//! Off by default and never remembered between runs. The server itself (loopback HTTP,
//! token, Host/Origin checks, limits, discovery file) is `rf_mcp::live`; this module is the
//! app's side: the toggle with its one-time confirmation, the indicator, and running queued
//! tool calls on the UI thread against the app's own editor.
//!
//! Threading: the server thread never touches the editor. It queues each call and wakes the
//! event loop with a user event; `App::pump_assistant` (UI thread) runs at most `PER_WAKE`
//! calls, then wakes itself again if more wait. Each call commits an open text edit first
//! (as every other action does), is refused while the user drags, and is one undo step
//! labelled `LABEL_PREFIX` + its label.

#[cfg(not(target_arch = "wasm32"))]
use std::path::PathBuf;
#[cfg(not(target_arch = "wasm32"))]
use std::sync::{Arc, Mutex};

use kurbo::Rect;
#[cfg(not(target_arch = "wasm32"))]
use rf_mcp::live::{LiveConfig, LiveServer};
use rf_assist::Runner;
use rf_mcp_core::{call_tool, Ctx, Host, Mode, ToolOutput, ToolResult, ViewHost};
use rf_model::{Document, NodeId};
use rf_render::BackendChoice;
use rf_scene::Viewport;

use crate::App;

/// Prepended to the undo label of every assistant edit.
pub const LABEL_PREFIX: &str = "Assistant: ";
/// Calls run per wake of the event loop (the UI stays responsive under a burst).
#[cfg(not(target_arch = "wasm32"))]
const PER_WAKE: usize = 8;

#[cfg(not(target_arch = "wasm32"))]
pub const CONFIRM_TITLE: &str = "Turn on Assistant access?";
#[cfg(not(target_arch = "wasm32"))]
pub const CONFIRM_TEXT: &str = "Assistant access lets an AI assistant on this computer (an MCP client) read and edit \
the open document while rf runs; its edits appear live and each one can be undone. Only programs on this \
computer that know a secret key, new every time rf starts, can connect, and they cannot run programs or \
touch files outside the document's folder.";

/// The event-loop wake-ups: the server has calls waiting; the assistant panel's model
/// request made progress (`assistant_panel`); a screen reader asked something (`ui::access`);
/// in the browser, a task finished (`web.rs`).
#[derive(Debug, Clone, PartialEq)]
pub enum UserEvent {
    #[cfg(not(target_arch = "wasm32"))]
    Assistant,
    Chat,
    #[cfg(not(target_arch = "wasm32"))]
    Access(egui_winit::accesskit_winit::WindowEvent),
    /// Something arrived in the shared session (`collab_app`).
    #[cfg(not(target_arch = "wasm32"))]
    Collab,
    #[cfg(target_arch = "wasm32")]
    Web,
}

/// What the top bar shows while access is on.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Indicator {
    pub addr: String,
    pub calls: u64,
}

impl Indicator {
    pub fn tooltip(&self) -> String {
        format!("Assistant access is on at {} ({} calls served). Click to turn it off.", self.addr, self.calls)
    }
}

#[cfg(not(target_arch = "wasm32"))]
pub type Wake = Arc<dyn Fn() + Send + Sync>;

/// The toggle's state: the running server, and whether the user confirmed this run.
#[derive(Default)]
pub struct Assistant {
    #[cfg(not(target_arch = "wasm32"))]
    server: Option<LiveServer>,
    #[cfg(not(target_arch = "wasm32"))]
    confirmed: bool,
    #[cfg(not(target_arch = "wasm32"))]
    wake: Option<Wake>,
    /// The prototype the assistant is playing (`prototype_*` tools), kept between calls.
    pub(crate) player: Option<rf_proto::Player>,
}

/// The browser has no live server (it needs a socket): access stays off.
#[cfg(target_arch = "wasm32")]
impl Assistant {
    pub fn indicator(&self) -> Option<Indicator> {
        None
    }
}

#[cfg(target_arch = "wasm32")]
impl App {
    pub(crate) fn toggle_assistant(&mut self) -> bool {
        self.input.notice = Some(crate::files::desktop_only("Assistant access"));
        true
    }
}

#[cfg(not(target_arch = "wasm32"))]
impl Assistant {
    pub fn is_on(&self) -> bool {
        self.server.is_some()
    }

    pub fn indicator(&self) -> Option<Indicator> {
        self.server.as_ref().map(|s| Indicator { addr: s.addr().to_string(), calls: s.served() })
    }

    #[cfg(test)]
    pub fn server(&self) -> Option<&LiveServer> {
        self.server.as_ref()
    }

    /// Turns access off, or on: the first time in this run only after `confirm` says yes.
    /// `Err` (with a message for the user) when the server could not start.
    pub fn toggle(&mut self, confirm: impl FnOnce() -> bool, wake: Wake, discovery: Option<PathBuf>) -> Result<(), String> {
        if let Some(mut s) = self.server.take() {
            s.stop();
            rlog!("rf: assistant access off");
            return Ok(());
        }
        if !self.confirmed {
            if !confirm() {
                return Ok(());
            }
            self.confirmed = true;
        }
        let cfg = LiveConfig { discovery, ..LiveConfig::default() };
        let server = LiveServer::start(cfg, wake.clone()).map_err(|e| format!("Could not turn on Assistant access:\n\n{e}"))?;
        rlog!("rf: assistant access on at {} (token: <redacted>)", server.addr());
        self.server = Some(server);
        self.wake = Some(wake);
        Ok(())
    }
}

/// The app's side of a tool call: off-screen rendering with the app's GPU backend (the same
/// path as File > Export, never the window's swapchain) and the canvas view.
pub struct AppHost<'a> {
    pub backend: BackendChoice,
    pub view: &'a mut Viewport,
    pub canvas: Rect,
    pub player: &'a mut Option<rf_proto::Player>,
}

impl Host for AppHost<'_> {
    fn render_rgba(&mut self, doc: &Document, page: NodeId, bounds: Rect, scale: f64, max_side: u32) -> ToolResult<(Vec<u8>, u32, u32, f64)> {
        rf_mcp_core::render_rgba(doc, page, bounds, scale, max_side, self.backend)
    }

    fn player(&mut self) -> Option<&mut Option<rf_proto::Player>> {
        Some(self.player)
    }

    fn view(&mut self) -> Option<ViewHost<'_>> {
        Some(ViewHost { view: self.view, canvas: self.canvas, fit: crate::canvas::fit })
    }
}

/// Native Yes/No confirmation.
#[cfg(not(target_arch = "wasm32"))]
pub fn confirm_dialog(parent: Option<&winit::window::Window>) -> bool {
    let mut d = rfd::MessageDialog::new()
        .set_title(CONFIRM_TITLE)
        .set_level(rfd::MessageLevel::Warning)
        .set_description(CONFIRM_TEXT)
        .set_buttons(rfd::MessageButtons::YesNo);
    if let Some(w) = parent {
        d = d.set_parent(w);
    }
    d.show() == rfd::MessageDialogResult::Yes
}

#[cfg(not(target_arch = "wasm32"))]
impl App {
    /// The toggle (View menu, top-bar dot, palette). True: the UI changed.
    pub(crate) fn toggle_assistant(&mut self) -> bool {
        let wake: Wake = match &self.proxy {
            Some(p) => {
                let p = Mutex::new(p.clone());
                Arc::new(move || _ = p.lock().unwrap_or_else(|e| e.into_inner()).send_event(UserEvent::Assistant))
            }
            None => Arc::new(|| {}),
        };
        let parent = if self.assistant.is_on() { None } else { self.dialog_parent() };
        let r = self.assistant.toggle(|| confirm_dialog(parent.as_deref()), wake, rf_mcp::discovery::default_path());
        if let Err(e) = r {
            self.error_dialog(e);
        }
        true
    }

    /// Runs waiting tool calls on the app's editor. True when any ran (redraw).
    pub(crate) fn pump_assistant(&mut self) -> bool {
        let Some(server) = self.assistant.server.as_ref() else { return false };
        let mut ran = 0;
        let mut runner = AppRunner::new(&mut self.input, &self.props, self.backend, self.canvas, self.path.as_deref(), &mut self.assistant.player);
        let more = server.pump(PER_WAKE, |name, args| {
            ran += 1;
            runner.call(name, args)
        });
        if more {
            if let Some(w) = &self.assistant.wake {
                w();
            }
        }
        ran > 0
    }
}

/// Runs tool calls on the app's editor (the server's and the assistant panel's): one undo
/// step each, labelled `LABEL_PREFIX` + its label.
pub struct AppRunner<'a> {
    input: &'a mut crate::input::Input,
    props: &'a crate::props::Props,
    backend: BackendChoice,
    canvas: Rect,
    path: Option<&'a std::path::Path>,
    player: &'a mut Option<rf_proto::Player>,
}

impl<'a> AppRunner<'a> {
    pub fn new(
        input: &'a mut crate::input::Input,
        props: &'a crate::props::Props,
        backend: BackendChoice,
        canvas: Rect,
        path: Option<&'a std::path::Path>,
        player: &'a mut Option<rf_proto::Player>,
    ) -> Self {
        AppRunner { input, props, backend, canvas, path, player }
    }
}

impl Runner for AppRunner<'_> {
    fn editor(&mut self) -> &mut rf_editor::Editor {
        &mut self.input.editor
    }

    fn call(&mut self, name: &str, args: serde_json::Value) -> ToolOutput {
        // The command registry's tools are the app's own (`commands::mcp_call`).
        if let Some(out) = crate::commands::mcp_call(self.input, self.props.is_active(), name, args.clone()) {
            return out;
        }
        if !rf_mcp_core::is_read_only(name) {
            // An open text session would make the editor refuse the edit: commit it, as
            // every other action does.
            self.input.end_text_edit();
        }
        let busy = self.props.is_active();
        let mut host = AppHost { backend: self.backend, view: &mut self.input.view, canvas: self.canvas, player: &mut *self.player };
        let mut ctx = Ctx::new(&mut self.input.editor, self.path, &mut host).with_label_prefix(LABEL_PREFIX).with_user_busy(busy);
        call_tool(&mut ctx, Mode::Live, name, args)
    }
}

#[cfg(test)]
#[path = "mcp_server_tests.rs"]
mod tests;
