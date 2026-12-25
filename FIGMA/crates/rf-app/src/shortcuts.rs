//! The keyboard shortcuts window (F1, Help > Keyboard shortcuts, the "Shortcuts…" button):
//! every command of the palette's table (`palette::commands`) with its keys, searchable.
//! Generated from that one table, so it cannot drift from what the keys do.

use egui::{Key, Modifiers, RichText};

use crate::palette::{commands, score};
use crate::ui::{record_rect, Action};

/// Mouse and modifier gestures on the canvas (not commands, so not in the table).
const GESTURES: [(&str, &str); 14] = [
    ("Draw squares and circles / from the centre", "Shift / Alt while drawing"),
    ("Select a group as a whole / the deepest layer", "Click / Ctrl+click"),
    ("Step into a group / out of it", "Double-click or Enter / Esc"),
    ("Next / previous layer", "Tab / Shift+Tab"),
    ("Pick from every layer under the pointer", "Right click"),
    ("Rename the selected layers together", "Ctrl+R"),
    ("Copy while moving / keep the ratio while resizing", "Alt+drag / Shift"),
    ("Pan / zoom", "Space+drag, middle drag / Ctrl+wheel"),
    ("Nudge (10 units with Shift)", "Arrows"),
    ("Rotate (15 degree steps with Shift) / show the rotation origin", "Drag outside a corner / Shift+O"),
    ("Layer opacity 10–100%", "1–9, 0"),
    ("Measure / add a guide / drag without snapping", "Alt+hover / drag from a ruler / Ctrl"),
    ("Pen: corner / smooth point / close / finish", "Click / drag / click the first point / Enter, Esc, double-click"),
    ("Edit a vector's points / break a handle's symmetry", "Double-click or Enter / Alt+drag a handle"),
];

#[derive(Debug, Clone, Default)]
struct State {
    query: String,
    focus: bool,
    /// The search field had the keyboard at the end of the last frame (egui drops focus on
    /// Esc before widgets see it).
    typing: bool,
}

fn state_id() -> egui::Id {
    egui::Id::unique("rf-shortcuts")
}

/// Shows the window, or hides it when it is open.
pub fn toggle(ctx: &egui::Context) {
    ctx.data_mut(|d| {
        if d.get_temp::<State>(state_id()).is_some() {
            d.remove::<State>(state_id());
        } else {
            d.insert_temp(state_id(), State { focus: true, ..State::default() });
        }
    });
}

#[cfg(test)]
pub fn is_open(ctx: &egui::Context) -> bool {
    ctx.data(|d| d.get_temp::<State>(state_id()).is_some())
}

/// True when `query` matches a row's label or keys (empty: every row).
fn matches(query: &str, label: &str, keys: &str) -> bool {
    let q = query.trim().to_lowercase();
    q.is_empty() || score(&q, label).is_some() || keys.to_lowercase().contains(&q)
}

/// Section heading of a command id ("edit.copy" → "Edit").
fn section(id: &str) -> &'static str {
    match id.split('.').next().unwrap_or("") {
        "file" => "File",
        "edit" => "Edit",
        "arrange" => "Arrange",
        "shape" => "Shapes",
        "align" => "Align",
        "tool" => "Tools",
        "view" => "View",
        "page" => "Pages",
        "help" => "Help",
        _ => "Other",
    }
}

/// Draws the window when it is open. It only shows; nothing is run from it.
pub fn show(ctx: &egui::Context, _out: &mut Vec<Action>) {
    let Some(mut st) = ctx.data(|d| d.get_temp::<State>(state_id())) else { return };
    let mut open = true;
    let mut close = false;
    egui::Window::new("Keyboard shortcuts")
        .open(&mut open)
        .collapsible(false)
        .resizable(true)
        .default_size([400.0, 460.0])
        .show(ctx, |ui| {
            let r = ui.add(egui::TextEdit::singleline(&mut st.query).hint_text("Search commands or keys").desired_width(f32::INFINITY));
            record_rect(ui, "shortcuts query", r.rect);
            if std::mem::take(&mut st.focus) {
                r.request_focus();
            }
            close = (st.typing || r.has_focus()) && ui.input_mut(|i| i.consume_key(Modifiers::NONE, Key::Escape));
            st.typing = r.has_focus();
            ui.separator();
            egui::ScrollArea::vertical().auto_shrink([false, false]).show(ui, |ui| {
                let cmds = commands();
                let shown: Vec<_> = cmds.iter().filter(|c| matches(&st.query, c.label, c.keys)).collect();
                // Sections in table order; each a two-column grid.
                let mut sections: Vec<&str> = shown.iter().map(|c| section(c.id)).collect();
                sections.dedup();
                for heading in sections {
                    ui.add_space(4.0);
                    ui.label(RichText::new(heading).strong());
                    egui::Grid::new(("rf-shortcuts", heading)).num_columns(2).striped(true).show(ui, |ui| {
                        for cmd in shown.iter().filter(|c| section(c.id) == heading) {
                            let r = row(ui, cmd.label, if cmd.keys.is_empty() { "—" } else { cmd.keys });
                            record_rect(ui, &format!("shortcut {}", cmd.id), r);
                        }
                    });
                }
                let gestures: Vec<_> = GESTURES.iter().filter(|(l, k)| matches(&st.query, l, k)).collect();
                if !gestures.is_empty() {
                    ui.add_space(4.0);
                    ui.label(RichText::new("Canvas").strong());
                    egui::Grid::new("rf-shortcuts-canvas").num_columns(2).striped(true).show(ui, |ui| {
                        for (label, keys) in gestures {
                            row(ui, label, keys);
                        }
                    });
                }
                if shown.is_empty() && !GESTURES.iter().any(|(l, k)| matches(&st.query, l, k)) {
                    ui.label(RichText::new("No matching command").weak());
                }
            });
        });
    ctx.data_mut(|d| {
        if close || !open {
            d.remove::<State>(state_id());
        } else {
            d.insert_temp(state_id(), st);
        }
    });
}

/// One grid row: the command, then its keys. Returns the row's rect.
fn row(ui: &mut egui::Ui, label: &str, keys: &str) -> egui::Rect {
    let a = ui.label(label).rect;
    let b = ui.label(RichText::new(keys).monospace().weak()).rect;
    ui.end_row();
    a.union(b)
}
