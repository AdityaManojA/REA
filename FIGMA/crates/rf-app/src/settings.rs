//! Interface settings kept between runs: the theme and the widths of the side panels, in
//! `ui.json` in rf's per-user folder.

use std::path::PathBuf;

use serde_json::{json, Value};

const SIDE: &str = "rf-side";
const CHAT: &str = "rf-chat";

#[derive(Debug, Clone, Default, PartialEq)]
pub struct Settings {
    pub light: bool,
    /// Widths of the right-hand and assistant panels; `None` until one was dragged.
    pub side_width: Option<f32>,
    pub chat_width: Option<f32>,
    /// Where they are saved; `None` (tests) saves nowhere.
    path: Option<PathBuf>,
}

/// rf's per-user folder (beside the log and the MCP discovery file); none in the browser.
pub fn rf_dir() -> Option<PathBuf> {
    #[cfg(not(target_arch = "wasm32"))]
    {
        let var = |k: &str| std::env::var(k).ok();
        rf_mcp::discovery::rf_dir(cfg!(windows), var("LOCALAPPDATA").as_deref(), var("XDG_CACHE_HOME").as_deref(), var("HOME").as_deref())
    }
    #[cfg(target_arch = "wasm32")]
    None
}

/// `ui.json` in rf's per-user folder.
pub fn default_path() -> Option<PathBuf> {
    rf_dir().map(|d| d.join("ui.json"))
}

fn width_id(panel: &str) -> egui::Id {
    egui::Id::unique(("rf-panel-width", panel))
}

/// The width panel `panel` starts with.
pub fn width(ctx: &egui::Context, panel: &str, default: f32) -> f32 {
    ctx.data(|d| d.get_temp::<f32>(width_id(panel))).unwrap_or(default)
}

/// Notes the width panel `panel` was just shown with.
pub fn record_width(ctx: &egui::Context, panel: &str, width: f32) {
    ctx.data_mut(|d| d.insert_temp(width_id(panel), width.round()));
}

impl Settings {
    /// The settings stored at `path`; defaults where it is missing or unreadable.
    pub fn load(path: PathBuf) -> Self {
        let v: Value = std::fs::read(&path).ok().and_then(|b| serde_json::from_slice(&b).ok()).unwrap_or_default();
        let number = |key: &str| v[key].as_f64().filter(|w| (100.0..=2000.0).contains(w)).map(|w| w as f32);
        Settings { light: v["light"].as_bool().unwrap_or(false), side_width: number("side_width"), chat_width: number("chat_width"), path: Some(path) }
    }

    pub fn save(&self) {
        let Some(path) = &self.path else { return };
        let body = json!({"light": self.light, "side_width": self.side_width, "chat_width": self.chat_width});
        if let Some(dir) = path.parent() {
            let _ = std::fs::create_dir_all(dir);
        }
        if let Err(e) = rf_io::atomic_write(path, body.to_string().as_bytes()) {
            rlog!("rf: could not save the interface settings: {e}");
        }
    }

    /// Gives a new UI context the stored theme and widths.
    pub fn publish(&self, ctx: &egui::Context) {
        crate::ui::theme::set_light(ctx, self.light);
        for (panel, w) in [(SIDE, self.side_width), (CHAT, self.chat_width)] {
            if let Some(w) = w {
                record_width(ctx, panel, w);
            }
        }
    }

    /// Saves the panel widths once a drag on a panel edge is over.
    pub fn keep_widths(&mut self, ctx: &egui::Context) {
        if ctx.input(|i| i.pointer.any_down()) {
            return;
        }
        let now = |panel| ctx.data(|d| d.get_temp::<f32>(width_id(panel)));
        let (side, chat) = (now(SIDE).or(self.side_width), now(CHAT).or(self.chat_width));
        if (side, chat) != (self.side_width, self.chat_width) {
            (self.side_width, self.chat_width) = (side, chat);
            self.save();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn settings_round_trip_and_tolerate_a_bad_file() {
        let path = std::env::temp_dir().join(format!("rf-ui-settings-{}.json", std::process::id()));
        std::fs::write(&path, "not json").unwrap();
        let mut s = Settings::load(path.clone());
        assert_eq!((s.light, s.side_width), (false, None));
        (s.light, s.side_width) = (true, Some(320.0));
        s.save();
        assert_eq!(Settings::load(path.clone()), s);
        std::fs::remove_file(&path).unwrap();
    }
}
