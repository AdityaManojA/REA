//! The Scripts window (wave 11): saved, named batches of tool calls (the same tools the
//! assistant uses), kept in the document so they travel with the file. List, edit the JSON,
//! save, rename, delete and run; a run is one undo step.

use egui::{Color32, RichText};
use rf_editor::Editor;
use rf_model::Script;

use crate::palette::PanelAction;
use crate::ui::{record_rect, Action};
use crate::App;

const WEAK: Color32 = Color32::from_rgb(150, 150, 156);

/// Ready-made scripts offered under "Examples".
pub const EXAMPLES: [(&str, &str); 3] = [
    (
        "Rename layers",
        "[\n  {\"tool\": \"update\", \"each\": true, \"params\": {\"id\": \"$selected\", \"name\": \"Item $n\"}}\n]",
    ),
    (
        "12-column grid",
        "[\n  {\"tool\": \"update\", \"each\": true, \"params\": {\"id\": \"$selected\", \"layout_grids\": [\n    {\"kind\": \"columns\", \"count\": 12, \"gutter\": 20, \"margin\": 40}\n  ]}}\n]",
    ),
    (
        "Card",
        "[\n  {\"tool\": \"batch\", \"params\": {\"label\": \"Card\", \"ops\": [\n    {\"tool\": \"create\", \"params\": {\"kind\": \"frame\", \"name\": \"Card\", \"x\": 0, \"y\": 0, \"w\": 320, \"h\": 200, \"fill\": \"#FFFFFF\"}},\n    {\"tool\": \"create\", \"params\": {\"kind\": \"text\", \"parent\": \"$1\", \"x\": 24, \"y\": 24, \"text\": {\"content\": \"Title\"}}}\n  ]}}\n]",
    ),
];

/// Commands of the Scripts window.
#[derive(Debug, Clone, PartialEq)]
pub enum ScriptCmd {
    Toggle,
    /// Save `source` as `name` (replacing script `index`, else adding one).
    Save { index: Option<usize>, name: String, source: String },
    Delete(usize),
    /// Run `source` (labelled `name`) on the document as one undo step.
    Run { name: String, source: String },
}

/// The window's state, kept in egui's memory while it is open.
#[derive(Debug, Clone, Default)]
struct State {
    /// The script being edited (`None`: a new one).
    index: Option<usize>,
    name: String,
    source: String,
    /// The result of the last run or save.
    message: String,
}

fn state_id() -> egui::Id {
    egui::Id::unique("rf-scripts-window")
}

pub fn toggle(ctx: &egui::Context) {
    ctx.data_mut(|d| {
        if d.get_temp::<State>(state_id()).is_some() {
            d.remove::<State>(state_id());
        } else {
            d.insert_temp(state_id(), State { name: "New script".into(), source: "[\n]".into(), ..State::default() });
        }
    });
}

#[cfg(test)]
pub fn is_open(ctx: &egui::Context) -> bool {
    ctx.data(|d| d.get_temp::<State>(state_id()).is_some())
}

/// Shows `text` under the editor (the result of a run or a save).
pub fn set_message(ctx: &egui::Context, text: String) {
    ctx.data_mut(|d| {
        if let Some(mut st) = d.get_temp::<State>(state_id()) {
            st.message = text;
            d.insert_temp(state_id(), st);
        }
    });
}

/// Selects script `index` for editing.
fn select(st: &mut State, scripts: &[Script], index: usize) {
    if let Some(s) = scripts.get(index) {
        *st = State { index: Some(index), name: s.name.clone(), source: s.source.clone(), message: String::new() };
    }
}

fn act(c: ScriptCmd) -> Action {
    Action::Panel(PanelAction::Script(c))
}

/// Draws the window when it is open.
pub fn show(ctx: &egui::Context, ed: &Editor, out: &mut Vec<Action>) {
    let Some(mut st) = ctx.data(|d| d.get_temp::<State>(state_id())) else { return };
    let scripts = ed.scripts();
    // The edited script was deleted or the list changed under it (undo).
    if st.index.is_some_and(|i| scripts.get(i).is_none_or(|s| s.name != st.name && s.source != st.source)) {
        st.index = None;
    }
    let mut open = true;
    egui::Window::new("Scripts").open(&mut open).collapsible(false).resizable(true).default_size([560.0, 380.0]).show(ctx, |ui| {
        record_rect(ui, "scripts window", ui.max_rect());
        ui.horizontal_top(|ui| {
            ui.vertical(|ui| {
                ui.set_width(150.0);
                ui.label(RichText::new("Saved in this file").color(WEAK).small());
                for (i, s) in scripts.iter().enumerate() {
                    let r = ui.selectable_label(st.index == Some(i), &s.name);
                    record_rect(ui, &format!("scripts item {i}"), r.rect);
                    if r.clicked() {
                        select(&mut st, scripts, i);
                    }
                }
                if scripts.is_empty() {
                    ui.label(RichText::new("None yet").color(WEAK).small());
                }
                ui.add_space(6.0);
                let r = ui.button("New");
                record_rect(ui, "scripts new", r.rect);
                if r.clicked() {
                    st = State { name: "New script".into(), source: "[\n]".into(), ..State::default() };
                }
                egui::ComboBox::from_id_salt("rf-script-examples").selected_text("Examples").width(130.0).show_ui(ui, |ui| {
                    for (name, source) in EXAMPLES {
                        if ui.selectable_label(false, name).clicked() {
                            st = State { name: name.into(), source: source.into(), ..State::default() };
                        }
                    }
                });
            });
            ui.separator();
            ui.vertical(|ui| {
                ui.horizontal(|ui| {
                    ui.label(RichText::new("Name").color(WEAK));
                    let r = ui.add(egui::TextEdit::singleline(&mut st.name).desired_width(220.0).char_limit(rf_model::MAX_SCRIPT_NAME_CHARS));
                    record_rect(ui, "scripts name", r.rect);
                });
                let r = ui.add(egui::TextEdit::multiline(&mut st.source).code_editor().desired_rows(12).desired_width(f32::INFINITY));
                record_rect(ui, "scripts source", r.rect);
                ui.label(
                    RichText::new("A list of tool calls: {\"tool\": name, \"params\": {...}}. \"$selected\" is the first selected layer; \"each\": true runs a call for each selected layer (\"$n\" = 1, 2, ...).")
                        .color(WEAK)
                        .small(),
                );
                ui.horizontal(|ui| {
                    let r = ui.button("Run").on_hover_text("Run on this document as one undo step");
                    record_rect(ui, "scripts run", r.rect);
                    if r.clicked() {
                        out.push(act(ScriptCmd::Run { name: st.name.trim().to_string(), source: st.source.clone() }));
                    }
                    let r = ui.button("Save").on_hover_text("Save in this file (replaces the script being edited)");
                    record_rect(ui, "scripts save", r.rect);
                    if r.clicked() {
                        out.push(act(ScriptCmd::Save { index: st.index, name: st.name.trim().to_string(), source: st.source.clone() }));
                    }
                    if let Some(i) = st.index {
                        let r = ui.button("Delete");
                        record_rect(ui, "scripts delete", r.rect);
                        if r.clicked() {
                            out.push(act(ScriptCmd::Delete(i)));
                            st = State { name: "New script".into(), source: "[\n]".into(), ..State::default() };
                        }
                    }
                });
                if !st.message.is_empty() {
                    ui.label(RichText::new(&st.message).small());
                }
            });
        });
    });
    ctx.data_mut(|d| {
        if open {
            d.insert_temp(state_id(), st);
        } else {
            d.remove::<State>(state_id());
        }
    });
}

/// The scripts after saving `source` as `name` over script `index` (or as a new one);
/// `Err` with a message when it does not parse or the name is taken or empty.
pub fn saved(scripts: &[Script], index: Option<usize>, name: &str, source: &str) -> Result<(Vec<Script>, usize), String> {
    if name.is_empty() {
        return Err("Give the script a name.".into());
    }
    rf_mcp_core::parse_script(source).map_err(|e| format!("{}: {}", e.message, e.hint))?;
    let mut out = scripts.to_vec();
    let at = index.filter(|i| *i < out.len()).or_else(|| out.iter().position(|s| s.name == name));
    if out.iter().enumerate().any(|(i, s)| s.name == name && Some(i) != at) {
        return Err(format!("Another script is named {name}."));
    }
    let script = Script { name: name.to_string(), source: source.to_string() };
    if !script.is_valid() {
        return Err("The script is too long or its name is.".into());
    }
    let i = match at {
        Some(i) => {
            out[i] = script;
            i
        }
        None => {
            out.push(script);
            out.len() - 1
        }
    };
    Ok((out, i))
}

impl App {
    /// Runs a Scripts window command; true when something visible changed.
    pub(crate) fn script_cmd(&mut self, cmd: ScriptCmd) -> bool {
        self.props.end(&mut self.input.editor);
        self.input.end_text_edit();
        let ctx = self.gui.as_ref().map(|g| g.ctx().clone());
        let message = match cmd {
            ScriptCmd::Toggle => {
                ctx.iter().for_each(toggle);
                return true;
            }
            ScriptCmd::Save { index, name, source } => match saved(self.input.editor.scripts(), index, &name, &source) {
                Ok((scripts, i)) => {
                    self.input.editor.set_scripts(scripts);
                    if let Some(c) = &ctx {
                        c.data_mut(|d| {
                            if let Some(mut st) = d.get_temp::<State>(state_id()) {
                                st.index = Some(i);
                                d.insert_temp(state_id(), st);
                            }
                        });
                    }
                    format!("Saved {name}")
                }
                Err(e) => e,
            },
            ScriptCmd::Delete(i) => {
                let mut s = self.input.editor.scripts().to_vec();
                if i < s.len() {
                    s.remove(i);
                    self.input.editor.set_scripts(s);
                }
                "Deleted".into()
            }
            ScriptCmd::Run { name, source } => self.run_script(&name, &source),
        };
        if let Some(c) = &ctx {
            set_message(c, message);
        }
        true
    }

    /// Runs `source` through the tool dispatch as one undo step labelled with `name`; returns
    /// a message for the window.
    fn run_script(&mut self, name: &str, source: &str) -> String {
        let calls: serde_json::Value = match serde_json::from_str(source) {
            Ok(v) => v,
            Err(e) => return format!("The script is not valid JSON: {e}"),
        };
        // A saved script under this name with this source runs by name (its undo step says so).
        let saved = self.input.editor.scripts().iter().any(|s| s.name == name && s.source == source);
        let args = if saved { serde_json::json!({ "name": name }) } else { serde_json::json!({ "calls": calls }) };
        let mut host = crate::mcp_server::AppHost { backend: self.backend, view: &mut self.input.view, canvas: self.canvas, player: &mut self.assistant.player };
        let mut ctx = rf_mcp_core::Ctx::new(&mut self.input.editor, self.path.as_deref(), &mut host);
        let out = rf_mcp_core::call_tool(&mut ctx, rf_mcp_core::Mode::Live, "run_script", args);
        if out.is_error {
            return out.text().to_string();
        }
        let ran = serde_json::from_str::<serde_json::Value>(out.text()).ok().and_then(|v| v["ran"].as_u64()).unwrap_or(0);
        format!("Ran {ran} calls (one undo step)")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn examples_parse_and_saving_checks_names_and_json() {
        for (name, source) in EXAMPLES {
            assert!(rf_mcp_core::parse_script(source).is_ok(), "{name}");
        }
        let (s, i) = saved(&[], None, "Grid", EXAMPLES[1].1).unwrap();
        assert_eq!((s.len(), i), (1, 0));
        let (s2, i) = saved(&s, Some(0), "Grid 2", "[]").unwrap();
        assert_eq!((s2.len(), i, s2[0].name.as_str()), (1, 0, "Grid 2"));
        assert!(saved(&s, None, "", "[]").is_err());
        assert!(saved(&s, None, "X", "{").is_err());
        let (two, _) = saved(&s, None, "Other", "[]").unwrap();
        assert!(saved(&two, Some(1), "Grid", "[]").unwrap_err().contains("Another script"));
    }
}
