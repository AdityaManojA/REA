//! The quick-actions palette (Ctrl+K or Ctrl+/): a search field over
//! every command of the registry (`commands`), fuzzy-matched, each with its shortcut; Enter runs the selected one.

use std::path::PathBuf;

use egui::{Align2, Key, Modifiers, RichText};
use rf_editor::Editor;
use rf_model::NodeId;

use crate::ui::Action;

/// Commands of the palette, find/replace and version panels, applied by the app.
#[derive(Debug, Clone, PartialEq)]
pub enum PanelAction {
    /// Show (or hide) the quick-actions palette.
    Palette,
    /// Show the find and replace panel.
    Find,
    /// Ask for a version name (after a first save), then store a snapshot.
    SaveVersion,
    /// Show the version history panel.
    History,
    /// Show (or hide) the keyboard shortcuts window.
    Shortcuts,
    /// Show (or hide) the Variables window.
    Variables,
    /// Show (or hide) the Icons panel (`icons`).
    Icons,
    /// Place a bundled icon, by name, at the centre of the view.
    PlaceIcon(String),
    /// Spell check (`spell`): replace a misspelt word of the text being edited.
    SpellFix { node: NodeId, range: std::ops::Range<usize>, text: String },
    /// Add a word to the user's dictionary.
    SpellLearn(String),
    /// Turn spell check on or off.
    SpellToggle,
    /// Choose a Hunspell dictionary file.
    SpellDictionary,
    SelectAll,
    /// Open the panel that renames the selected layers.
    Rename,
    /// Switch between the dark and the light theme.
    LightTheme,
    /// New layer names, as one undo step.
    RenameLayers(Vec<(NodeId, String)>),
    /// Select a match and bring it into view.
    FindGo(NodeId),
    /// New text content per node, as one undo step.
    Replace(Vec<(NodeId, String)>),
    /// Store a snapshot named so.
    SaveVersionNamed(String),
    VersionPreview(PathBuf),
    VersionRestore(PathBuf),
    VersionDelete(PathBuf),
    /// The Libraries window (wave 11).
    Library(crate::libraries::LibraryCmd),
    /// The Scripts window (wave 11).
    Script(crate::scripts_panel::ScriptCmd),
    /// The Collaboration window (wave 13).
    Collab(crate::collab_app::CollabCmd),
}

pub use crate::commands::{commands, Command};

/// Fuzzy score of `query` against `label`: `None` unless the query's characters appear in
/// order (case-insensitive). Each matched character scores 1, plus 3 at the start of a word
/// and 2 right after the previous match; a label that starts with the query gets 10 more.
pub fn score(query: &str, label: &str) -> Option<u32> {
    let q: Vec<char> = query.trim().to_lowercase().chars().filter(|c| !c.is_whitespace()).collect();
    if q.is_empty() {
        return Some(0);
    }
    let l: Vec<char> = label.to_lowercase().chars().collect();
    let mut total = 0;
    let mut at = 0;
    let mut last: Option<usize> = None;
    for qc in q {
        // Prefer the next word start holding the character, else its next occurrence.
        let word_start = |i: usize| i == 0 || !l[i - 1].is_alphanumeric();
        let next = (at..l.len()).find(|&i| l[i] == qc && word_start(i) && last.is_none_or(|p| i != p + 1));
        let near = (at..l.len()).find(|&i| l[i] == qc)?;
        // A consecutive match beats jumping to a later word start.
        let i = if last.is_some_and(|p| near == p + 1) { near } else { next.unwrap_or(near) };
        total += 1 + if word_start(i) { 3 } else { 0 } + if last.is_some_and(|p| i == p + 1) { 2 } else { 0 };
        last = Some(i);
        at = i + 1;
    }
    if label.to_lowercase().starts_with(&query.trim().to_lowercase()) {
        total += 10;
    }
    Some(total)
}

/// Indices into `cmds` of the commands matching `query`, best first (table order on ties).
pub fn filter(cmds: &[Command], query: &str) -> Vec<usize> {
    let mut hits: Vec<(u32, usize)> = cmds.iter().enumerate().filter_map(|(i, c)| score(query, c.label).map(|s| (s, i))).collect();
    hits.sort_by(|a, b| b.0.cmp(&a.0).then(a.1.cmp(&b.1)));
    hits.into_iter().map(|(_, i)| i).collect()
}

/// The palette's state, kept in egui's memory while it is open.
#[derive(Debug, Clone, Default)]
struct State {
    query: String,
    selected: usize,
    /// Give the search field the keyboard this frame.
    focus: bool,
    /// The search field had the keyboard at the end of the last frame (egui drops focus
    /// on Esc before widgets see it).
    typing: bool,
}

fn state_id() -> egui::Id {
    egui::Id::unique("rf-palette")
}

/// Shows the palette, or hides it when it is open.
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

/// Draws the palette when it is open; a chosen command goes to `out` and closes it.
pub fn show(ctx: &egui::Context, ed: &Editor, out: &mut Vec<Action>) {
    let Some(mut st) = ctx.data(|d| d.get_temp::<State>(state_id())) else { return };
    let cmds = commands();
    let hits = filter(&cmds, &st.query);
    let mut close = false;
    let mut moved = false;
    egui::Window::new("Quick actions")
        .title_bar(false)
        .resizable(false)
        .collapsible(false)
        .anchor(Align2::CENTER_TOP, [0.0, 72.0])
        .fixed_size([380.0, 320.0])
        .show(ctx, |ui| {
            let field = egui::Id::unique("rf-palette-field");
            let focused = ui.memory(|mem| mem.has_focus(field));
            if focused {
                let (down, up, enter) = ui.input_mut(|i| {
                    (i.consume_key(Modifiers::NONE, Key::ArrowDown), i.consume_key(Modifiers::NONE, Key::ArrowUp), i.consume_key(Modifiers::NONE, Key::Enter))
                });
                if down && st.selected + 1 < hits.len() {
                    st.selected += 1;
                }
                if up {
                    st.selected = st.selected.saturating_sub(1);
                }
                moved = down || up;
                if enter {
                    // The selected command, or the first enabled one below it.
                    let pick = hits.iter().skip(st.selected).find(|i| cmds[**i].when.holds(ed));
                    if let Some(i) = pick {
                        out.push(cmds[*i].action.clone());
                    }
                    close = true;
                }
            }
            close |= st.typing && ui.input_mut(|i| i.consume_key(Modifiers::NONE, Key::Escape));
            let r = ui.add(egui::TextEdit::singleline(&mut st.query).id(field).hint_text("Search commands").desired_width(f32::INFINITY));
            crate::ui::record_rect(ui, "palette query", r.rect);
            if r.changed() {
                st.selected = 0;
            }
            if std::mem::take(&mut st.focus) {
                r.request_focus();
            }
            st.typing = r.has_focus();
            ui.separator();
            egui::ScrollArea::vertical().max_height(260.0).show(ui, |ui| {
                if hits.is_empty() {
                    ui.label(RichText::new("No matching command").weak());
                }
                for (row, i) in hits.iter().enumerate() {
                    let cmd = &cmds[*i];
                    let enabled = cmd.when.holds(ed);
                    let button = egui::Button::selectable(row == st.selected, cmd.label).shortcut_text(cmd.keys);
                    let resp = ui.add_enabled(enabled, button.min_size(egui::vec2(ui.available_width(), 0.0)));
                    crate::ui::record_rect(ui, &format!("palette {}", cmd.id), resp.rect);
                    if row == st.selected && moved {
                        resp.scroll_to_me(None);
                    }
                    if resp.clicked() {
                        out.push(cmd.action.clone());
                        close = true;
                    }
                }
            });
        });
    ctx.data_mut(|d| {
        if close {
            d.remove::<State>(state_id());
        } else {
            d.insert_temp(state_id(), st);
        }
    });
}

#[cfg(test)]
#[path = "palette_tests.rs"]
mod tests;
