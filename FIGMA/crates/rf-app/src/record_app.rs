//! Prototype recording from the app (wave 11): plays the current page's prototype from a
//! flow's start, headless, for `SECONDS` at `FPS` and saves it as an animated GIF the user
//! names. The same recorder serves the MCP tool `prototype_record` (which also takes
//! scripted inputs); from the app only what plays by itself (after-delay timers and their
//! transitions) is recorded.

use crate::files;
use crate::App;

/// Length and frame rate of a recording made from the app.
pub const SECONDS: f64 = 5.0;
pub const FPS: f64 = 15.0;

impl App {
    /// Records `flow` (by name; `None`: the page's default start) to a GIF file the user
    /// picks; reports the result in the status notice or an error dialog.
    pub(crate) fn record_gif(&mut self, flow: Option<String>) {
        let ed = &self.input.editor;
        let (doc, page) = (ed.doc(), ed.current_page());
        let preferred = flow.as_ref().and_then(|name| doc.get(page)?.proto.flows.iter().find(|f| f.name == *name).map(|f| f.start));
        let Some(start) = rf_proto::start_of(doc, page, preferred) else {
            return self.error_dialog("There is no frame on this page to record.".into());
        };
        let measure: rf_editor::TextMeasure = std::sync::Arc::new(|p, wrap| rf_render::measure_text(p, wrap.unwrap_or(f64::INFINITY)));
        let mut player = match rf_proto::Player::new(doc, page, start, Some(measure)) {
            Ok(p) => p,
            Err(e) => return self.error_dialog(format!("Could not play the prototype:\n\n{e}")),
        };
        let name = format!("{}.gif", flow.as_deref().unwrap_or("prototype").replace(['/', '\\'], "-"));
        let w = self.dialog_parent();
        let Some(path) = files::pick_gif(w.as_deref(), &name) else { return };
        let backend = self.backend;
        let mut render = |d: &rf_model::Document, pg: rf_model::NodeId, b: kurbo::Rect, s: f64, m: u32| rf_mcp_core::render_rgba(d, pg, b, s, m, backend);
        let opts = rf_mcp_core::RecordOptions { seconds: SECONDS, fps: FPS, scale: 1.0 };
        let rec = match rf_mcp_core::record_gif(&mut player, opts, &[], &mut render) {
            Ok(r) => r,
            Err(e) => return self.error_dialog(format!("Could not record the prototype:\n\n{}", e.message)),
        };
        match std::fs::write(&path, &rec.gif) {
            Ok(()) => {
                self.input.notice = Some(format!("Recorded {} frames ({} x {} px) to {}", rec.frames, rec.width, rec.height, path.display()));
            }
            Err(e) => self.error_dialog(format!("Could not write {}:\n\n{e}", path.display())),
        }
    }
}
