//! Variables (wave 4, part 4): the floating Variables window (collections, modes, variables
//! and their values per mode), compact bind buttons next to a selected layer's bindable
//! properties, and a frame's mode per collection.
//!
//! `variables_section` is called from the right panel (`pages_panel::properties_region`): a
//! one-line header with the button that opens the window, a mode dropdown per collection for
//! a selected frame, and the bind buttons of auto-layout gap and padding. `bind_row` puts the
//! other bind buttons under their property controls (`ui::properties`). `window` draws the
//! Variables window when it is open (`toggle`, palette entry "Variables…"). Every change is a
//! `VariableEdit` (`Action::VariableEdit`; `main.rs` applies it with `VariableEdit::apply`),
//! one undo step each.

use egui::{Align, Id, Key, Layout, RichText, TextEdit};
use rf_editor::{Editor, VariableError};
use rf_model::{
    BindField, CollectionId, Color, DocData, ModeId, NodeId, NodeKind, PaddingSide, VarKind, VarScope, VarValue, VariableCollection, VariableId,
};

use super::{from_c32, test_rect, to_c32, Action, Model, Ui, TEXT_WEAK};

/// A change made in this section.
#[derive(Debug, Clone, PartialEq)]
pub enum VariableEdit {
    /// A new collection named "Collection N" with one mode.
    CreateCollection,
    RenameCollection { id: CollectionId, name: String },
    DeleteCollection(CollectionId),
    /// A new mode named "Mode N".
    AddMode(CollectionId),
    RenameMode { collection: CollectionId, mode: ModeId, name: String },
    DeleteMode { collection: CollectionId, mode: ModeId },
    /// A new variable named "<Type> N" of `kind`.
    CreateVariable { collection: CollectionId, kind: VarKind },
    RenameVariable { variable: VariableId, name: String },
    SetValue { variable: VariableId, mode: ModeId, value: VarValue },
    DeleteVariable(VariableId),
    Bind { id: NodeId, field: BindField, variable: VariableId },
    Unbind { id: NodeId, field: BindField },
    /// `None`: inherit.
    SetMode { id: NodeId, collection: CollectionId, mode: Option<ModeId> },
    /// The variable's value in `mode` follows `target` (`None`: its own value again).
    SetAlias { variable: VariableId, mode: ModeId, target: Option<VariableId> },
    /// Allows or forbids binding the variable to `scope`.
    SetScope { variable: VariableId, scope: VarScope, on: bool },
}

/// "<base> N" with the smallest N >= 1 no name in `taken` has.
fn numbered<'a>(base: &str, taken: impl Iterator<Item = &'a str> + Clone) -> String {
    (1..).map(|n| format!("{base} {n}")).find(|c| !taken.clone().any(|t| t == c)).expect("a free number exists")
}

fn kind_word(kind: VarKind) -> &'static str {
    match kind {
        VarKind::Color => "Colour",
        VarKind::Number => "Number",
        VarKind::String => "String",
        VarKind::Boolean => "Boolean",
    }
}

/// The scopes that mean something for a variable of `kind`.
fn scopes_for(kind: VarKind) -> &'static [VarScope] {
    match kind {
        VarKind::Color => &[VarScope::Fill, VarScope::Stroke, VarScope::Effect],
        VarKind::Number => &[VarScope::Size, VarScope::Spacing, VarScope::CornerRadius, VarScope::Opacity, VarScope::StrokeWidth, VarScope::Text],
        VarKind::String => &[VarScope::Text],
        VarKind::Boolean => &[VarScope::Visible],
    }
}

impl VariableEdit {
    /// Runs the edit on the editor: one undo step. The error says why it was refused (a name
    /// already used, a limit reached); nothing changed then.
    pub fn apply(self, ed: &mut Editor) -> Result<(), VariableError> {
        let data = ed.doc().data().clone();
        match self {
            VariableEdit::CreateCollection => {
                let name = numbered("Collection", data.variables.iter().map(|c| c.name.as_str()));
                ed.create_collection(&name).map(drop)
            }
            VariableEdit::RenameCollection { id, name } => ed.rename_collection(id, &name),
            VariableEdit::DeleteCollection(id) => ed.delete_collection(id),
            VariableEdit::AddMode(c) => {
                let taken = data.collection(c).map(|c| c.modes.iter().map(|m| m.name.clone()).collect::<Vec<_>>()).unwrap_or_default();
                let name = numbered("Mode", taken.iter().map(String::as_str));
                ed.add_mode(c, &name).map(drop)
            }
            VariableEdit::RenameMode { collection, mode, name } => ed.rename_mode(collection, mode, &name),
            VariableEdit::DeleteMode { collection, mode } => ed.delete_mode(collection, mode),
            VariableEdit::CreateVariable { collection, kind } => {
                let taken = data.collection(collection).map(|c| c.variables.iter().map(|v| v.name.clone()).collect::<Vec<_>>()).unwrap_or_default();
                let name = numbered(kind_word(kind), taken.iter().map(String::as_str));
                ed.create_variable(collection, &name, kind, None).map(drop)
            }
            VariableEdit::RenameVariable { variable, name } => ed.rename_variable(variable, &name),
            VariableEdit::SetValue { variable, mode, value } => ed.set_variable_value(variable, mode, value),
            VariableEdit::DeleteVariable(v) => ed.delete_variable(v),
            VariableEdit::Bind { id, field, variable } => ed.bind(&[id], field, variable).map(drop),
            VariableEdit::Unbind { id, field } => ed.unbind(&[id], field).map(drop),
            VariableEdit::SetMode { id, collection, mode } => ed.set_frame_mode(&[id], collection, mode).map(drop),
            VariableEdit::SetAlias { variable, mode, target } => ed.set_variable_alias(variable, mode, target),
            VariableEdit::SetScope { variable, scope, on } => {
                let Some((_, v)) = data.variable(variable) else { return Err(VariableError::NoVariable) };
                // "All" (no scopes) turns into every scope of the type, minus the one turned off.
                let mut scopes = if v.scopes.is_empty() { scopes_for(v.kind).to_vec() } else { v.scopes.clone() };
                scopes.retain(|s| *s != scope);
                if on {
                    scopes.push(scope);
                }
                if scopes.len() == scopes_for(v.kind).len() {
                    scopes.clear();
                }
                ed.set_variable_scopes(variable, &scopes)
            }
        }
    }
}

// ---- the window ----

/// Which collection the window shows, and a request to show the newest one (after "+").
#[derive(Debug, Clone, Default)]
struct State {
    collection: Option<CollectionId>,
    select_last: bool,
}

fn state_id() -> Id {
    Id::unique("rf-variables-window")
}

/// Opens the Variables window, or closes it when it is open.
pub fn toggle(ctx: &egui::Context) {
    ctx.data_mut(|d| {
        if d.get_temp::<State>(state_id()).is_some() {
            d.remove::<State>(state_id());
        } else {
            d.insert_temp(state_id(), State::default());
        }
    });
}

#[cfg(test)]
pub fn is_open(ctx: &egui::Context) -> bool {
    ctx.data(|d| d.get_temp::<State>(state_id()).is_some())
}

/// Draws the window when it is open.
pub(super) fn window(ctx: &egui::Context, ed: &Editor, out: &mut Vec<Action>) {
    let Some(mut st) = ctx.data(|d| d.get_temp::<State>(state_id())) else { return };
    let mut open = true;
    let cols = &ed.doc().data().variables;
    if std::mem::take(&mut st.select_last) {
        st.collection = cols.last().map(|c| c.id);
    }
    egui::Window::new("Variables").open(&mut open).collapsible(false).resizable(true).default_size([640.0, 360.0]).show(ctx, |ui| {
        test_rect(ui, "variables window", ui.max_rect());
        window_body(ui, ed.doc().data(), &mut st, out);
    });
    ctx.data_mut(|d| {
        if open {
            d.insert_temp(state_id(), st);
        } else {
            d.remove::<State>(state_id());
        }
    });
}

fn window_body(ui: &mut Ui, data: &DocData, st: &mut State, out: &mut Vec<Action>) {
    let cols = &data.variables;
    let current = st.collection.and_then(|id| cols.iter().find(|c| c.id == id)).or(cols.first());
    ui.horizontal(|ui| {
        ui.label(RichText::new("Collection").color(TEXT_WEAK));
        let combo = egui::ComboBox::from_id_salt("rf-var-collection")
            .selected_text(current.map_or("None", |c| c.name.as_str()))
            .show_ui(ui, |ui| {
                for c in cols {
                    let r = ui.selectable_label(Some(c.id) == current.map(|c| c.id), &c.name);
                    test_rect(ui, &format!("var collection item {}", c.name), r.rect);
                    if r.clicked() {
                        st.collection = Some(c.id);
                    }
                }
            });
        test_rect(ui, "var collection select", combo.response.rect);
        let add = ui.small_button("+").on_hover_text("New collection");
        test_rect(ui, "var collection add", add.rect);
        if add.clicked() {
            st.select_last = true;
            out.push(Action::VariableEdit(VariableEdit::CreateCollection));
        }
        let Some(c) = current else { return };
        if let Some(name) = name_field(ui, Id::unique(("rf-var-cname", c.id)), &c.name, 140.0, "var collection name") {
            out.push(Action::VariableEdit(VariableEdit::RenameCollection { id: c.id, name }));
        }
        let del = ui.small_button("Delete").on_hover_text("Delete the collection; bound properties keep their current values");
        test_rect(ui, "var collection delete", del.rect);
        if del.clicked() {
            out.push(Action::VariableEdit(VariableEdit::DeleteCollection(c.id)));
        }
        let ex = ui.small_button("Export…").on_hover_text("Save this collection as JSON design tokens");
        test_rect(ui, "var tokens export", ex.rect);
        if ex.clicked() {
            out.push(Action::Io(crate::files::IoCmd::ExportTokens(c.id)));
        }
    });
    ui.separator();
    let Some(c) = current else {
        ui.label(RichText::new("No collections yet. Press + to make one (for example Theme with the modes Light and Dark).").color(TEXT_WEAK));
        return;
    };
    egui::ScrollArea::both().auto_shrink([false, true]).max_height((ui.available_height() - 34.0).max(60.0)).show(ui, |ui| table(ui, data, c, out));
    ui.add_space(4.0);
    ui.horizontal(|ui| {
        let im = ui.small_button("Import…").on_hover_text("Read JSON design tokens into a collection (made when missing)");
        test_rect(ui, "var tokens import", im.rect);
        if im.clicked() {
            out.push(Action::Io(crate::files::IoCmd::ImportTokens));
        }
        ui.label(RichText::new("Add variable").color(TEXT_WEAK));
        for kind in [VarKind::Color, VarKind::Number, VarKind::String, VarKind::Boolean] {
            let r = ui.small_button(kind_word(kind));
            test_rect(ui, &format!("var add {kind:?}"), r.rect);
            if r.clicked() {
                out.push(Action::VariableEdit(VariableEdit::CreateVariable { collection: c.id, kind }));
            }
        }
    });
}

/// The table: one row per variable, one column per mode.
fn table(ui: &mut Ui, data: &DocData, c: &VariableCollection, out: &mut Vec<Action>) {
    egui::Grid::new(("rf-var-table", c.id)).num_columns(c.modes.len() + 3).striped(true).spacing([8.0, 4.0]).show(ui, |ui| {
        ui.label(RichText::new("Name").color(TEXT_WEAK));
        for (i, m) in c.modes.iter().enumerate() {
            ui.horizontal(|ui| {
                if let Some(name) = name_field(ui, Id::unique(("rf-var-mname", m.id)), &m.name, 90.0, &format!("var mode name {i}")) {
                    out.push(Action::VariableEdit(VariableEdit::RenameMode { collection: c.id, mode: m.id, name }));
                }
                if c.modes.len() > 1 {
                    let r = ui.small_button("×").on_hover_text("Delete this mode and its values");
                    test_rect(ui, &format!("var mode delete {i}"), r.rect);
                    if r.clicked() {
                        out.push(Action::VariableEdit(VariableEdit::DeleteMode { collection: c.id, mode: m.id }));
                    }
                }
            });
        }
        let add = ui.small_button("+ Mode").on_hover_text("Add a mode; its values start as the first mode's");
        test_rect(ui, "var mode add", add.rect);
        if add.clicked() {
            out.push(Action::VariableEdit(VariableEdit::AddMode(c.id)));
        }
        ui.end_row();
        let mut group = None;
        for (vi, v) in grouped(c) {
            // Variables whose names share a "Group/" prefix sit under a header, like styles.
            let g = rf_model::split_group(&v.name).0;
            if group != Some(g) {
                group = Some(g);
                if !g.is_empty() {
                    ui.label(RichText::new(g).color(TEXT_WEAK).small());
                    for _ in 0..c.modes.len() + 2 {
                        ui.label("");
                    }
                    ui.end_row();
                }
            }
            ui.horizontal(|ui| {
                kind_icon(ui, v.kind);
                if let Some(name) = name_field(ui, Id::unique(("rf-var-vname", v.id)), &v.name, 120.0, &format!("var name {vi}")) {
                    out.push(Action::VariableEdit(VariableEdit::RenameVariable { variable: v.id, name }));
                }
            });
            for (mi, m) in c.modes.iter().enumerate() {
                let Some(value) = v.values.get(&m.id) else {
                    ui.label("");
                    continue;
                };
                ui.horizontal(|ui| {
                    let target = v.aliases.get(&m.id).and_then(|t| data.variable(*t));
                    match target {
                        Some((tc, tv)) => _ = ui.label(RichText::new(format!("→ {}", shorten(&tv.name, 14))).color(super::ACCENT)).on_hover_text(format!("Follows {}/{}", tc.name, tv.name)),
                        None => {
                            let key = format!("var value {vi} {mi}");
                            if let Some(new) = value_editor(ui, Id::unique(("rf-var-value", v.id, m.id)), value, &key) {
                                out.push(Action::VariableEdit(VariableEdit::SetValue { variable: v.id, mode: m.id, value: new }));
                            }
                        }
                    }
                    alias_menu(ui, data, c, v, m.id, (vi, mi), target.is_some(), out);
                });
            }
            scope_menu(ui, v, vi, out);
            let del = ui.small_button("×").on_hover_text("Delete the variable; bound properties keep their current values");
            test_rect(ui, &format!("var delete {vi}"), del.rect);
            if del.clicked() {
                out.push(Action::VariableEdit(VariableEdit::DeleteVariable(v.id)));
            }
            ui.end_row();
        }
    });
    if c.variables.is_empty() {
        ui.add_space(4.0);
        ui.label(RichText::new("No variables in this collection yet.").color(TEXT_WEAK));
    }
}

/// Variables in table order: ungrouped first, then by group name; original order within a
/// group. Pairs the position in the collection with the variable.
fn grouped(c: &VariableCollection) -> Vec<(usize, &rf_model::Variable)> {
    let mut v: Vec<_> = c.variables.iter().enumerate().collect();
    v.sort_by_key(|(_, v)| rf_model::split_group(&v.name).0);
    v
}

/// The "alias" button of one value: a menu of the variables of the same type this one may
/// follow (any collection; not itself or one that follows it), and "Own value".
#[allow(clippy::too_many_arguments)]
fn alias_menu(ui: &mut Ui, data: &DocData, c: &VariableCollection, v: &rf_model::Variable, mode: ModeId, at: (usize, usize), aliased: bool, out: &mut Vec<Action>) {
    let menu = ui.menu_button(RichText::new("⇄").small(), |ui| {
        if aliased {
            let r = ui.button("Own value");
            test_rect(ui, &format!("var alias clear {} {}", at.0, at.1), r.rect);
            if r.clicked() {
                out.push(Action::VariableEdit(VariableEdit::SetAlias { variable: v.id, mode, target: None }));
                ui.close();
            }
            ui.separator();
        }
        for tc in &data.variables {
            let list: Vec<_> = tc.variables.iter().filter(|t| t.kind == v.kind && !data.alias_reaches(t.id, v.id)).collect();
            if list.is_empty() {
                continue;
            }
            ui.label(RichText::new(&tc.name).color(TEXT_WEAK).small());
            for t in list {
                let r = ui.selectable_label(v.aliases.get(&mode) == Some(&t.id), &t.name);
                test_rect(ui, &format!("var alias item {} {} {}", at.0, at.1, t.name), r.rect);
                if r.clicked() {
                    out.push(Action::VariableEdit(VariableEdit::SetAlias { variable: v.id, mode, target: Some(t.id) }));
                    ui.close();
                }
            }
        }
    });
    test_rect(ui, &format!("var alias {} {}", at.0, at.1), menu.response.rect);
    menu.response.on_hover_text(format!("Make this value follow another {} variable of {}", kind_word(v.kind).to_lowercase(), c.name));
}

/// The scope button of a variable: which properties it may be bound to.
fn scope_menu(ui: &mut Ui, v: &rf_model::Variable, vi: usize, out: &mut Vec<Action>) {
    let label = if v.scopes.is_empty() { "All".to_string() } else { format!("{} scope{}", v.scopes.len(), if v.scopes.len() == 1 { "" } else { "s" }) };
    let menu = ui.menu_button(RichText::new(label).small(), |ui| {
        for scope in scopes_for(v.kind) {
            let mut on = v.allows_scope(*scope);
            let r = ui.checkbox(&mut on, scope.name().replace('_', " "));
            test_rect(ui, &format!("var scope {vi} {}", scope.name()), r.rect);
            if r.changed() {
                out.push(Action::VariableEdit(VariableEdit::SetScope { variable: v.id, scope: *scope, on }));
            }
        }
    });
    test_rect(ui, &format!("var scopes {vi}"), menu.response.rect);
    menu.response.on_hover_text("What this variable may be bound to (the bind menus only list matching variables)");
}

/// A small icon for a variable type: a colour dot, "#", "Aa", or a toggle.
fn kind_icon(ui: &mut Ui, kind: VarKind) {
    let (rect, resp) = ui.allocate_exact_size(egui::vec2(20.0, 16.0), egui::Sense::hover());
    let p = ui.painter();
    let weak = TEXT_WEAK;
    match kind {
        VarKind::Color => {
            p.circle_filled(rect.center(), 6.0, egui::Color32::from_rgb(214, 96, 77));
            p.circle_stroke(rect.center(), 6.0, egui::Stroke::new(1.0, weak));
        }
        VarKind::Number => _ = p.text(rect.center(), egui::Align2::CENTER_CENTER, "#", egui::FontId::monospace(13.0), weak),
        VarKind::String => _ = p.text(rect.center(), egui::Align2::CENTER_CENTER, "Aa", egui::FontId::proportional(11.0), weak),
        VarKind::Boolean => {
            let pill = egui::Rect::from_center_size(rect.center(), egui::vec2(16.0, 9.0));
            p.rect_stroke(pill, 4.5, egui::Stroke::new(1.0, weak), egui::StrokeKind::Middle);
            p.circle_filled(egui::pos2(pill.right() - 4.5, pill.center().y), 2.5, weak);
        }
    }
    resp.on_hover_text(kind_word(kind));
}

/// A single-line text field showing `current`; returns the new text when the user finishes
/// (focus leaves) with something else. Esc cancels. While focused the typed text lives in
/// egui's memory under `key`.
fn name_field(ui: &mut Ui, key: Id, current: &str, width: f32, rect_key: &str) -> Option<String> {
    let kept = ui.data(|d| d.get_temp::<String>(key));
    let mut text = kept.clone().unwrap_or_else(|| current.to_string());
    let r = ui.add(TextEdit::singleline(&mut text).desired_width(width));
    test_rect(ui, rect_key, r.rect);
    let escaped = ui.input(|i| i.key_pressed(Key::Escape));
    if r.has_focus() && !escaped {
        ui.data_mut(|d| d.insert_temp(key, text.clone()));
    }
    if r.lost_focus() || escaped {
        ui.data_mut(|d| d.remove::<String>(key));
        return (!escaped && kept.is_some() && text.trim() != current).then_some(text);
    }
    None
}

/// The editor of one value: a colour swatch, a number, a text field or a checkbox. Returns the
/// new value once the user is done with it (a colour or number drag continues to its end, so
/// one gesture is one undo step).
fn value_editor(ui: &mut Ui, key: Id, value: &VarValue, rect_key: &str) -> Option<VarValue> {
    match value {
        VarValue::Color(c) => colour_value(ui, key, *c, rect_key).map(VarValue::Color),
        VarValue::Number(n) => number_value(ui, key, *n, rect_key).map(VarValue::Number),
        VarValue::String(s) => name_field_raw(ui, key, s, rect_key).map(VarValue::String),
        VarValue::Boolean(b) => {
            let mut on = *b;
            let r = ui.checkbox(&mut on, "");
            test_rect(ui, rect_key, r.rect);
            (r.changed() && on != *b).then_some(VarValue::Boolean(on))
        }
    }
}

/// `name_field` for a string value: not trimmed, may be empty.
pub(super) fn name_field_raw(ui: &mut Ui, key: Id, current: &str, rect_key: &str) -> Option<String> {
    let kept = ui.data(|d| d.get_temp::<String>(key));
    let mut text = kept.clone().unwrap_or_else(|| current.to_string());
    let r = ui.add(TextEdit::singleline(&mut text).desired_width(110.0));
    test_rect(ui, rect_key, r.rect);
    let escaped = ui.input(|i| i.key_pressed(Key::Escape));
    if r.has_focus() && !escaped {
        ui.data_mut(|d| d.insert_temp(key, text.clone()));
    }
    if r.lost_focus() || escaped {
        ui.data_mut(|d| d.remove::<String>(key));
        return (!escaped && kept.is_some() && text != current).then_some(text);
    }
    None
}

fn colour_value(ui: &mut Ui, key: Id, c: Color, rect_key: &str) -> Option<Color> {
    let pending = ui.data(|d| d.get_temp::<egui::Color32>(key));
    let mut c32 = pending.unwrap_or_else(|| to_c32(c));
    let r = egui::color_picker::color_edit_button_srgba(ui, &mut c32, egui::color_picker::Alpha::OnlyBlend);
    test_rect(ui, rect_key, r.rect);
    if r.changed() {
        ui.data_mut(|d| d.insert_temp(key, c32));
    }
    // Apply once the pointer is up: a drag in the picker is one step.
    let pending = ui.data(|d| d.get_temp::<egui::Color32>(key))?;
    if ui.input(|i| i.pointer.any_down()) {
        return None;
    }
    ui.data_mut(|d| d.remove::<egui::Color32>(key));
    (pending != to_c32(c)).then(|| from_c32(pending))
}

fn number_value(ui: &mut Ui, key: Id, n: f64, rect_key: &str) -> Option<f64> {
    let mut v = ui.data(|d| d.get_temp::<f64>(key)).unwrap_or(n);
    let r = ui.add_sized([70.0, 20.0], egui::DragValue::new(&mut v).speed(0.25).max_decimals(3).update_while_editing(false));
    test_rect(ui, rect_key, r.rect);
    if r.dragged() {
        ui.data_mut(|d| d.insert_temp(key, v));
        return None;
    }
    ui.data_mut(|d| d.remove::<f64>(key));
    ((r.drag_stopped() || r.changed()) && v != n && v.is_finite()).then_some(v)
}

// ---- the section in the properties panel ----

/// For one selected layer: the header with the button that opens the window, a mode dropdown
/// per collection for a frame, and the bind buttons of auto-layout gap and padding.
pub(super) fn variables_section(ui: &mut Ui, m: &Model, out: &mut Vec<Action>) {
    // With no layer or several selected there is nothing to bind: the palette opens the window.
    let &[id] = m.editor.selection() else { return };
    let Some(n) = m.editor.doc().get(id) else { return };
    ui.add_space(4.0);
    ui.horizontal(|ui| {
        ui.label(RichText::new("Variables").strong());
        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
            let r = ui.small_button("Edit…").on_hover_text("Open the Variables window (quick actions: Variables…)");
            test_rect(ui, "variables open", r.rect);
            if r.clicked() {
                out.push(Action::Panel(crate::palette::PanelAction::Variables));
            }
        });
    });
    if n.kind == NodeKind::Frame {
        frame_modes(ui, m.editor, id, out);
    }
    bind_row(ui, m, Group::Layout, out);
}

/// One dropdown per collection: the frame's own mode, or inherit (shown with what it inherits).
fn frame_modes(ui: &mut Ui, ed: &Editor, id: NodeId, out: &mut Vec<Action>) {
    let Some(node) = ed.doc().get(id) else { return };
    for c in &ed.doc().data().variables {
        let own = node.var_modes.get(&c.id).copied().filter(|m| c.has_mode(*m));
        let effective = ed.node_mode(id, c.id).and_then(|m| c.modes.iter().find(|x| x.id == m)).map_or("", |m| m.name.as_str());
        let shown = if own.is_some() { effective.to_string() } else { format!("{effective} (inherited)") };
        ui.horizontal(|ui| {
            ui.label(RichText::new(&c.name).color(TEXT_WEAK)).on_hover_text("Mode of this collection for the frame and what is inside it");
            let combo = egui::ComboBox::from_id_salt(("rf-frame-mode", c.id)).selected_text(shown).show_ui(ui, |ui| {
                let r = ui.selectable_label(own.is_none(), "Inherit");
                test_rect(ui, &format!("frame mode inherit {}", c.name), r.rect);
                if r.clicked() && own.is_some() {
                    out.push(Action::VariableEdit(VariableEdit::SetMode { id, collection: c.id, mode: None }));
                }
                for mode in &c.modes {
                    let r = ui.selectable_label(own == Some(mode.id), &mode.name);
                    test_rect(ui, &format!("frame mode item {} {}", c.name, mode.name), r.rect);
                    if r.clicked() && own != Some(mode.id) {
                        out.push(Action::VariableEdit(VariableEdit::SetMode { id, collection: c.id, mode: Some(mode.id) }));
                    }
                }
            });
            test_rect(ui, &format!("frame mode {}", c.name), combo.response.rect);
        });
    }
}

// ---- bind buttons ----

/// Which row of bind buttons.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Group {
    /// Width, height, corner radius.
    Size,
    /// Font size and text content.
    Text,
    /// Fills, strokes, stroke width, opacity, visibility.
    Appearance,
    /// Auto-layout gap and padding.
    Layout,
}

/// The fields of `group` the layer can have bound.
fn group_fields(ed: &Editor, id: NodeId, group: Group) -> Vec<BindField> {
    let Some(n) = ed.doc().get(id) else { return Vec::new() };
    let mut all = match group {
        Group::Size => vec![BindField::Width, BindField::Height, BindField::CornerRadius],
        Group::Text => vec![BindField::FontSize, BindField::TextContent],
        Group::Appearance => {
            let fills = (0..n.fills.len()).map(BindField::Fill);
            let strokes = (0..n.strokes.len()).map(BindField::Stroke);
            fills.chain(strokes).chain([BindField::StrokeWidth, BindField::Opacity, BindField::Visible]).collect()
        }
        Group::Layout if n.layout.is_some() => {
            let sides = [PaddingSide::Left, PaddingSide::Top, PaddingSide::Right, PaddingSide::Bottom];
            std::iter::once(BindField::Gap).chain(sides.map(BindField::Padding)).collect()
        }
        Group::Layout => Vec::new(),
    };
    all.retain(|f| ed.can_bind(id, *f));
    all
}

fn field_label(f: BindField) -> String {
    match f {
        BindField::Fill(i) => format!("Fill {}", i + 1),
        BindField::Stroke(i) => format!("Stroke {}", i + 1),
        BindField::Width => "W".into(),
        BindField::Height => "H".into(),
        BindField::Gap => "Gap".into(),
        BindField::Padding(PaddingSide::Left) => "Pad L".into(),
        BindField::Padding(PaddingSide::Top) => "Pad T".into(),
        BindField::Padding(PaddingSide::Right) => "Pad R".into(),
        BindField::Padding(PaddingSide::Bottom) => "Pad B".into(),
        BindField::CornerRadius => "Radius".into(),
        BindField::Opacity => "Opacity".into(),
        BindField::StrokeWidth => "Stroke W".into(),
        BindField::FontSize => "Size".into(),
        BindField::TextContent => "Text".into(),
        BindField::Visible => "Visible".into(),
    }
}

/// Key of a bind button in tests.
fn field_key(f: BindField) -> String {
    field_label(f).to_lowercase().replace(' ', "_")
}

/// A row of compact bind buttons for the single selected layer: one per bindable field of
/// `group` that has a matching variable (or is bound already). A button shows the field and,
/// once bound, the variable's name; it opens a menu of the matching variables and Unbind.
/// Nothing is drawn without variables, or for no or several selected layers.
pub(super) fn bind_row(ui: &mut Ui, m: &Model, group: Group, out: &mut Vec<Action>) {
    let &[id] = m.editor.selection() else { return };
    let data = m.editor.doc().data();
    if data.variables.iter().all(|c| c.variables.is_empty()) {
        return;
    }
    let Some(node) = m.editor.doc().get(id) else { return };
    let fields: Vec<BindField> = group_fields(m.editor, id, group)
        .into_iter()
        .filter(|f| node.bindings.contains_key(f) || data.variables.iter().any(|c| c.variables.iter().any(|v| v.kind == f.kind() && v.allows(*f))))
        .collect();
    if fields.is_empty() {
        return;
    }
    ui.horizontal_wrapped(|ui| {
        ui.spacing_mut().item_spacing.x = 3.0;
        ui.label(RichText::new("Bind").color(TEXT_WEAK).small());
        for f in fields {
            bind_button(ui, m.editor, id, f, out);
        }
    });
}

fn bind_button(ui: &mut Ui, ed: &Editor, id: NodeId, field: BindField, out: &mut Vec<Action>) {
    let data = ed.doc().data();
    let bound = ed.doc().get(id).and_then(|n| n.bindings.get(&field)).copied();
    let name = bound.and_then(|v| data.variable(v)).map(|(_, v)| v.name.as_str());
    let label = match name {
        Some(n) => format!("{}: {}", field_label(field), shorten(n, 14)),
        None => field_label(field),
    };
    let hover = match name {
        Some(n) => format!("{} is bound to {n}", field_label(field)),
        None => format!("Bind {} to a variable", field_label(field)),
    };
    let key = field_key(field);
    let text = RichText::new(label).small();
    let text = if bound.is_some() { text.color(super::ACCENT) } else { text };
    let menu = ui.menu_button(text, |ui| {
        for c in &data.variables {
            let list: Vec<_> = c.variables.iter().filter(|v| v.kind == field.kind() && v.allows(field)).collect();
            if list.is_empty() {
                continue;
            }
            ui.label(RichText::new(&c.name).color(TEXT_WEAK).small());
            for v in list {
                let r = ui.selectable_label(bound == Some(v.id), &v.name);
                test_rect(ui, &format!("bind item {key} {}", v.name), r.rect);
                if r.clicked() {
                    out.push(Action::VariableEdit(VariableEdit::Bind { id, field, variable: v.id }));
                    ui.close();
                }
            }
        }
        if bound.is_some() {
            ui.separator();
            let r = ui.button("Unbind");
            test_rect(ui, &format!("bind unbind {key}"), r.rect);
            if r.clicked() {
                out.push(Action::VariableEdit(VariableEdit::Unbind { id, field }));
                ui.close();
            }
        }
    });
    test_rect(ui, &format!("bind {key}"), menu.response.rect);
    menu.response.on_hover_text(hover);
}

fn shorten(s: &str, max: usize) -> String {
    if s.chars().count() <= max {
        s.to_string()
    } else {
        format!("{}…", s.chars().take(max.saturating_sub(1)).collect::<String>())
    }
}
