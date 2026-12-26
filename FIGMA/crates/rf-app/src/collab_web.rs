//! The browser build's stand-in for `collab_app.rs`: collaboration over a local network
//! needs sockets and threads, so in the browser its commands say it needs the desktop app.

use crate::time::Instant;
use crate::ui::{Action, Model};
use crate::App;

/// The commands in the palette and menus (the desktop's window has more, see `collab_app.rs`).
#[derive(Debug, Clone, PartialEq)]
pub enum CollabCmd {
    Toggle,
    Leave,
}

/// No session in the browser.
#[derive(Default)]
pub struct Collab {}

impl Collab {
    pub fn touch(&mut self) {}
}

pub fn show(_: &egui::Context, _: &mut Vec<Action>) {}

pub fn paint(_: &egui::Painter, _: &Model) {}

impl App {
    /// Says that collaboration needs the desktop app.
    pub(crate) fn collab_cmd(&mut self, _: CollabCmd) -> bool {
        self.input.notice = Some(crate::files::desktop_only("Collaboration"));
        true
    }

    pub(crate) fn collab_end(&mut self) {}

    pub(crate) fn collab_tick(&mut self) -> (bool, Option<Instant>) {
        (false, None)
    }
}
