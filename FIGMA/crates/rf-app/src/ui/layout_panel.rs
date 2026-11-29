//! Auto layout in Properties (wave 4, part 1): direction, gap, padding, alignment, wrap for a
//! frame; hug / fill / fixed, min / max and absolute position for a layer inside an auto-layout
//! frame.
//!
//! Owned by wave 4, part 1. `layout_section` is already called from the right panel
//! (`pages_panel::properties_region`) for every selection, right after the main properties
//! (position, size, appearance); fill it in and add the edits to `LayoutEdit` (`Action::LayoutEdit`
//! carries them; `main.rs` applies them with `LayoutEdit::apply`).

use super::{Action, Editor, Model, Ui};

/// A change made in this section. No variants yet: part 1 adds them.
#[derive(Debug, Clone, PartialEq)]
pub enum LayoutEdit {}

impl LayoutEdit {
    /// Runs the edit on the editor: one undo step; false when nothing changed.
    pub fn apply(self, _ed: &mut Editor) -> bool {
        match self {}
    }
}

/// Draws the section and pushes `Action::LayoutEdit` for what the user changes. Empty until part 1.
pub(super) fn layout_section(_ui: &mut Ui, _m: &Model, _out: &mut Vec<Action>) {}
