//! Components (wave 4, part 3): create a component from the selection, create an instance, go to
//! the main, detach, reset overrides, swap.
//!
//! Owned by wave 4, part 3. `components_section` is already called from the right panel
//! (`pages_panel::properties_region`) for every selection, above the main properties; fill it in
//! and add the edits to `ComponentEdit` (`Action::ComponentEdit` carries them; `main.rs` applies
//! them with `ComponentEdit::apply`).

use super::{Action, Editor, Model, Ui};

/// A change made in this section. No variants yet: part 3 adds them.
#[derive(Debug, Clone, PartialEq)]
pub enum ComponentEdit {}

impl ComponentEdit {
    /// Runs the edit on the editor: one undo step; false when nothing changed.
    pub fn apply(self, _ed: &mut Editor) -> bool {
        match self {}
    }
}

/// Draws the section and pushes `Action::ComponentEdit` for what the user changes. Empty until part 3.
pub(super) fn components_section(_ui: &mut Ui, _m: &Model, _out: &mut Vec<Action>) {}
