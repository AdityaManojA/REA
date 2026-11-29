//! Shared styles (wave 4, part 2): the document's paint, text and effect styles, applying one to
//! the selection, detaching, creating one from the selection, renaming, editing and deleting. (Not
//! `rf_model::StyleEdit`, which is a text-run edit.)
//!
//! Owned by wave 4, part 2. `styles_section` is already called from the right panel
//! (`pages_panel::properties_region`) at the end of the region, with or without a selection; fill
//! it in and add the edits to `StyleEdit` (`Action::StyleEdit` carries them; `main.rs` applies them
//! with `StyleEdit::apply`).

use super::{Action, Editor, Model, Ui};

/// A change made in this section. No variants yet: part 2 adds them.
#[derive(Debug, Clone, PartialEq)]
pub enum StyleEdit {}

impl StyleEdit {
    /// Runs the edit on the editor: one undo step; false when nothing changed.
    pub fn apply(self, _ed: &mut Editor) -> bool {
        match self {}
    }
}

/// Draws the section and pushes `Action::StyleEdit` for what the user changes. Empty until part 2.
pub(super) fn styles_section(_ui: &mut Ui, _m: &Model, _out: &mut Vec<Action>) {}
