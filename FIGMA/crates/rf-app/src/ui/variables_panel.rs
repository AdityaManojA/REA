//! Variables (wave 4, part 4): collections, modes and variables of the document; binding a selected
//! layer's property; a frame's mode per collection.
//!
//! Owned by wave 4, part 4. `variables_section` is already called from the right panel
//! (`pages_panel::properties_region`) at the end of the region, after the styles, with or without a
//! selection; fill it in and add the edits to `VariableEdit` (`Action::VariableEdit` carries them;
//! `main.rs` applies them with `VariableEdit::apply`).

use super::{Action, Editor, Model, Ui};

/// A change made in this section. No variants yet: part 4 adds them.
#[derive(Debug, Clone, PartialEq)]
pub enum VariableEdit {}

impl VariableEdit {
    /// Runs the edit on the editor: one undo step; false when nothing changed.
    pub fn apply(self, _ed: &mut Editor) -> bool {
        match self {}
    }
}

/// Draws the section and pushes `Action::VariableEdit` for what the user changes. Empty until part 4.
pub(super) fn variables_section(_ui: &mut Ui, _m: &Model, _out: &mut Vec<Action>) {}
