//! Shared styles (wave 4, part 2): the "Local styles" list (grouped by `/` in the names, with
//! create, rename, edit and delete) and the compact style picker beside the Fill, Stroke, Text,
//! Effects and Layout grid sections. (Not `rf_model::StyleEdit`, which is a text-run edit.)
//!
//! Every control reports a [`StyleEdit`] (`Action::StyleEdit`); `main.rs` applies it with
//! [`StyleEdit::apply`], one undo step each.
//!
//! The pickers sit deep inside other panels' functions, which do not carry the editor. Once a
//! frame [`publish`] stores what they need ([`Picker`]) in egui's memory and [`style_picker`]
//! reads it, so the other panels only call one function with the slot.

use std::collections::BTreeMap;

use egui::{Color32, Id, RichText, Sense};
use rf_editor::{value_of, StyleSlot};
use rf_model::{Document, Node, NodeProps, Paint, Style, StyleId, StyleKind, StyleValue};

use super::{from_c32, test_rect, to_c32, Action, Editor, Model, Ui, TEXT_WEAK};

/// A change made in this section.
#[derive(Debug, Clone, PartialEq)]
pub enum StyleEdit {
    /// A style from the first selected layer that has values for `slot`, linking that layer.
    /// `None` names it "Fill style 1" and so on.
    Create { slot: StyleSlot, name: Option<String> },
    /// Link the selection's `slot` to the style (its value is written into the layers).
    Apply { slot: StyleSlot, style: StyleId },
    /// Unlink the selection's `slot`; the values stay.
    Detach(StyleSlot),
    /// Unlink every style of the selection (one undo step).
    DetachAll,
    Rename { style: StyleId, name: String },
    Delete(StyleId),
    /// Redefine the style; every layer using it follows.
    SetValue { style: StyleId, value: StyleValue },
    /// Redefine the style from the first selected layer's current values.
    UpdateFromSelection(StyleId),
    /// Bind the solid colour `index` to a colour variable (`None`: unbind).
    BindColor { style: StyleId, index: usize, variable: Option<rf_model::VariableId> },
}

/// The selected layers that count (no page, no root).
fn selected(ed: &Editor) -> Vec<&Node> {
    let doc = ed.doc();
    ed.selection().iter().filter(|id| !rf_scene::is_page_or_root(doc, **id)).filter_map(|id| doc.get(*id)).collect()
}

/// "Fill style 3": the lowest number above every "<base> <n>" the document has.
fn default_name(doc: &Document, slot: StyleSlot) -> String {
    let base = match slot {
        StyleSlot::Fill => "Fill style",
        StyleSlot::Stroke => "Stroke style",
        StyleSlot::Text => "Text style",
        StyleSlot::Effect => "Effect style",
        StyleSlot::Grid => "Layout grid style",
    };
    let highest = doc
        .data()
        .styles
        .values()
        .filter_map(|s| s.name.strip_prefix(base)?.strip_prefix(' ')?.parse::<u32>().ok())
        .max()
        .unwrap_or(0);
    format!("{base} {}", highest + 1)
}

impl StyleEdit {
    /// Runs the edit on the editor: one undo step; false when nothing changed.
    pub fn apply(self, ed: &mut Editor) -> bool {
        let selection = ed.selection().to_vec();
        match self {
            StyleEdit::Create { slot, name } => {
                let Some(node) = selected(ed).into_iter().find(|n| value_of(n, slot).is_some()).map(|n| n.id) else { return false };
                let name = name.unwrap_or_else(|| default_name(ed.doc(), slot));
                ed.create_style(node, slot, &name).is_ok()
            }
            StyleEdit::Apply { slot, style } => ed.apply_style(&selection, slot, style).is_ok_and(|n| n > 0),
            StyleEdit::Detach(slot) => ed.detach_style(&selection, slot) > 0,
            StyleEdit::DetachAll => {
                if !ed.begin_group("Detach styles") {
                    return false;
                }
                let n: usize = StyleSlot::ALL.into_iter().map(|slot| ed.detach_style(&selection, slot)).sum();
                ed.end_group();
                n > 0
            }
            StyleEdit::Rename { style, name } => ed.rename_style(style, &name).is_ok(),
            StyleEdit::Delete(style) => ed.delete_style(style).is_ok(),
            StyleEdit::SetValue { style, value } => ed.update_style(style, value).is_ok(),
            StyleEdit::BindColor { style, index, variable } => ed.bind_style_color(style, index, variable).is_ok(),
            StyleEdit::UpdateFromSelection(style) => {
                let Some(kind) = ed.doc().data().style(style).map(|s| s.value.kind()) else { return false };
                let nodes = selected(ed);
                let slot = match kind {
                    StyleKind::Paint if nodes.iter().any(|n| n.style_refs.stroke == Some(style)) => StyleSlot::Stroke,
                    StyleKind::Paint => StyleSlot::Fill,
                    StyleKind::Text => StyleSlot::Text,
                    StyleKind::Effect => StyleSlot::Effect,
                    StyleKind::Grid => StyleSlot::Grid,
                };
                let value = nodes.iter().find_map(|n| value_of(n, slot));
                value.is_some_and(|v| ed.update_style(style, v).is_ok())
            }
        }
    }
}

// ---- the picker beside the Fill, Stroke, Text and Effects sections ----

/// What a slot's picker shows for the selection.
#[derive(Debug, Clone, PartialEq)]
enum SlotState {
    /// No selected layer has this property (a text style with no text selected).
    Hidden,
    /// Every layer is linked to this style, or to none.
    Same(Option<StyleId>),
    Mixed,
}

/// What the pickers need, published once a frame.
#[derive(Debug, Clone, PartialEq)]
struct Picker {
    slots: [SlotState; StyleSlot::ALL.len()],
    /// (id, name, kind) of every style, by name.
    styles: Vec<(StyleId, String, StyleKind)>,
}

fn picker_id() -> Id {
    Id::unique("rf-style-picker")
}

fn slot_index(slot: StyleSlot) -> usize {
    StyleSlot::ALL.iter().position(|s| *s == slot).unwrap_or(0)
}

fn picker_of(ed: &Editor) -> Picker {
    let nodes = selected(ed);
    let slots = StyleSlot::ALL.map(|slot| {
        let mut refs = nodes
            .iter()
            .filter(|n| match slot {
                StyleSlot::Text => matches!(n.props, NodeProps::Text(_)),
                StyleSlot::Grid => n.kind == rf_model::NodeKind::Frame,
                _ => true,
            })
            .map(|n| slot.get(&n.style_refs));
        match refs.next() {
            None => SlotState::Hidden,
            Some(first) if refs.all(|r| r == first) => SlotState::Same(first),
            Some(_) => SlotState::Mixed,
        }
    });
    let mut styles: Vec<_> = ed.doc().data().styles.values().map(|s| (s.id, s.name.clone(), s.value.kind())).collect();
    styles.sort_by(|a, b| a.1.cmp(&b.1).then(a.0.cmp(&b.0)));
    Picker { slots, styles }
}

/// Stores what [`style_picker`] shows this frame. Call before the sections that hold pickers.
pub(super) fn publish(ui: &mut Ui, ed: &Editor) {
    let p = picker_of(ed);
    ui.ctx().data_mut(|d| d.insert_temp(picker_id(), p));
}

/// The part of `name` after its last '/'.
fn leaf(name: &str) -> &str {
    name.rsplit_once('/').map_or(name, |(_, l)| l)
}

fn short(name: &str, max: usize) -> String {
    if name.chars().count() <= max {
        name.to_string()
    } else {
        format!("{}…", name.chars().take(max.saturating_sub(1)).collect::<String>())
    }
}

/// A compact button showing the style `slot` is linked to ("Style" when none, "Mixed"), with a
/// menu to apply one (of the right kind) or detach. Nothing when the selection has no such
/// property or [`publish`] has not run.
pub(super) fn style_picker(ui: &mut Ui, slot: StyleSlot, out: &mut Vec<Action>) {
    let Some(p) = ui.ctx().data(|d| d.get_temp::<Picker>(picker_id())) else { return };
    let state = p.slots[slot_index(slot)].clone();
    let current = match state {
        SlotState::Hidden => return,
        SlotState::Same(s) => s,
        SlotState::Mixed => None,
    };
    let name = current.and_then(|id| p.styles.iter().find(|s| s.0 == id)).map(|s| leaf(&s.1).to_string());
    let label = match (&name, &state) {
        (Some(n), _) => short(n, 14),
        (None, SlotState::Mixed) => "Mixed".to_string(),
        (None, _) => "Style".to_string(),
    };
    let key = slot.name();
    let menu = ui.menu_button(RichText::new(label).small(), |ui| {
        let mut any = false;
        for (id, name, kind) in &p.styles {
            if *kind != slot.kind() {
                continue;
            }
            any = true;
            let r = ui.selectable_label(current == Some(*id), name);
            test_rect(ui, &format!("{key} style item {name}"), r.rect);
            if r.clicked() {
                out.push(Action::StyleEdit(StyleEdit::Apply { slot, style: *id }));
                ui.close();
            }
        }
        if !any {
            ui.label(RichText::new("No styles of this kind yet").color(TEXT_WEAK));
        }
        let linked = state != SlotState::Same(None);
        if ui.add_enabled(linked, egui::Button::new("Detach")).on_hover_text("Keep the values, drop the link").clicked() {
            out.push(Action::StyleEdit(StyleEdit::Detach(slot)));
            ui.close();
        }
    });
    let tip = match &name {
        Some(n) => format!("Style: {n}"),
        None => format!("Apply a {key} style"),
    };
    let r = menu.response.on_hover_text(tip);
    test_rect(ui, &format!("{key} style"), r.rect);
}

// ---- the Local styles list ----

/// Splits styles into groups by the part of the name before the last '/', ungrouped first.
fn grouped(styles: &BTreeMap<StyleId, Style>) -> Vec<(String, Vec<&Style>)> {
    let mut groups: BTreeMap<String, Vec<&Style>> = BTreeMap::new();
    for s in styles.values() {
        let group = s.name.rsplit_once('/').map_or("", |(g, _)| g).to_string();
        groups.entry(group).or_default().push(s);
    }
    for v in groups.values_mut() {
        v.sort_by(|a, b| leaf(&a.name).cmp(leaf(&b.name)).then(a.id.cmp(&b.id)));
    }
    groups.into_iter().collect()
}

/// A swatch (paint styles), "Aa" (text) or "fx" (effects) for the row.
fn badge(ui: &mut Ui, s: &Style) {
    let (rect, _) = ui.allocate_exact_size(egui::vec2(18.0, 16.0), Sense::hover());
    match &s.value {
        StyleValue::Paint(p) => {
            let c = match p.first().map(Paint::base) {
                Some(Paint::Solid(c)) => to_c32(*c),
                _ => Color32::from_gray(120),
            };
            ui.painter().rect_filled(rect.shrink2(egui::vec2(1.0, 1.0)), 3.0, c);
        }
        StyleValue::Text(_) => _ = ui.painter().text(rect.center(), egui::Align2::CENTER_CENTER, "Aa", egui::FontId::proportional(11.0), TEXT_WEAK),
        StyleValue::Effect(_) => _ = ui.painter().text(rect.center(), egui::Align2::CENTER_CENTER, "fx", egui::FontId::proportional(11.0), TEXT_WEAK),
        StyleValue::Grid(_) => _ = ui.painter().text(rect.center(), egui::Align2::CENTER_CENTER, "gr", egui::FontId::proportional(11.0), TEXT_WEAK),
    }
}

fn open_id(id: StyleId) -> Id {
    Id::unique(("rf-style-open", id))
}

/// Draws the section and pushes `Action::StyleEdit` for what the user changes.
pub(super) fn styles_section(ui: &mut Ui, m: &Model, out: &mut Vec<Action>) {
    let styles = &m.editor.doc().data().styles;
    let nodes = selected(m.editor);
    // Nothing to list and nothing to make a style of: keep the panel short.
    if styles.is_empty() && nodes.is_empty() {
        return;
    }
    ui.add_space(6.0);
    ui.separator();
    ui.horizontal(|ui| {
        ui.label(RichText::new("Local styles").strong());
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            let menu = ui.menu_button("+", |ui| {
                let items = [
                    (StyleSlot::Fill, "Fill style from selection"),
                    (StyleSlot::Stroke, "Stroke style from selection"),
                    (StyleSlot::Text, "Text style from selection"),
                    (StyleSlot::Effect, "Effect style from selection"),
                    (StyleSlot::Grid, "Layout grid style from selection"),
                ];
                for (slot, label) in items {
                    let usable = nodes.iter().any(|n| value_of(n, slot).is_some());
                    let r = ui.add_enabled(usable, egui::Button::new(label));
                    test_rect(ui, &format!("styles add {}", slot.name()), r.rect);
                    if r.clicked() {
                        out.push(Action::StyleEdit(StyleEdit::Create { slot, name: None }));
                        ui.close();
                    }
                }
            });
            let r = menu.response.on_hover_text("Make a style from the selected layer's values");
            test_rect(ui, "styles add", r.rect);
            let linked = nodes.iter().any(|n| !n.style_refs.is_empty());
            let b = ui.add_enabled(linked, egui::Button::new(RichText::new("Detach").small())).on_hover_text("Detach every style of the selection");
            test_rect(ui, "styles detach all", b.rect);
            if b.clicked() {
                out.push(Action::StyleEdit(StyleEdit::DetachAll));
            }
        });
    });
    if styles.is_empty() {
        ui.label(RichText::new("No styles yet: select a layer and use +").color(TEXT_WEAK).small());
        return;
    }
    for (group, list) in grouped(styles) {
        if !group.is_empty() {
            ui.label(RichText::new(&group).color(TEXT_WEAK).small());
        }
        for s in list {
            ui.push_id(("style", s.id), |ui| style_row(ui, m, s, !nodes.is_empty(), out));
        }
    }
}

fn style_row(ui: &mut Ui, m: &Model, s: &Style, can_apply: bool, out: &mut Vec<Action>) {
    let key = format!("style {}", s.name);
    let open = ui.data(|d| d.get_temp::<bool>(open_id(s.id))).unwrap_or(false);
    ui.horizontal(|ui| {
        badge(ui, s);
        ui.label(leaf(&s.name));
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            let e = ui.small_button(if open { "Done" } else { "Edit" });
            test_rect(ui, &format!("{key} edit"), e.rect);
            if e.clicked() {
                ui.data_mut(|d| d.insert_temp(open_id(s.id), !open));
            }
            let slots: &[(StyleSlot, &str)] = match s.value.kind() {
                StyleKind::Paint => &[(StyleSlot::Stroke, "Stroke"), (StyleSlot::Fill, "Fill")],
                StyleKind::Text => &[(StyleSlot::Text, "Apply")],
                StyleKind::Effect => &[(StyleSlot::Effect, "Apply")],
                StyleKind::Grid => &[(StyleSlot::Grid, "Apply")],
            };
            for (slot, label) in slots {
                let b = ui.add_enabled(can_apply, egui::Button::new(RichText::new(*label).small()));
                test_rect(ui, &format!("{key} apply {}", slot.name()), b.rect);
                if b.on_hover_text("Apply to the selection").clicked() {
                    out.push(Action::StyleEdit(StyleEdit::Apply { slot: *slot, style: s.id }));
                }
            }
        });
    });
    if open {
        style_editor(ui, m, s, &key, out);
    }
}

/// The inline editor of one style: name, solid colours or text size, update from the selection,
/// delete. Values are drafted while the pointer is down and committed as one step when it is up.
fn style_editor(ui: &mut Ui, m: &Model, s: &Style, key: &str, out: &mut Vec<Action>) {
    ui.indent(("style-editor", s.id), |ui| {
        let name_key = Id::unique(("rf-style-name", s.id));
        let mut name = ui.data(|d| d.get_temp::<String>(name_key)).unwrap_or_else(|| s.name.clone());
        let field = ui.add(egui::TextEdit::singleline(&mut name).desired_width(f32::INFINITY));
        test_rect(ui, &format!("{key} name"), field.rect);
        ui.data_mut(|d| d.insert_temp(name_key, name.clone()));
        if field.lost_focus() && name != s.name {
            out.push(Action::StyleEdit(StyleEdit::Rename { style: s.id, name: name.clone() }));
        }
        if field.lost_focus() {
            ui.data_mut(|d| d.remove_temp::<String>(name_key));
        }
        match &s.value {
            StyleValue::Paint(paints) => paint_colours(ui, m.editor.doc().data(), s, paints, key, out),
            StyleValue::Text(t) => text_size(ui, s, t, key, out),
            StyleValue::Effect(_) => {}
            StyleValue::Grid(grids) => {
                let id = s.id;
                super::grid_panel::grid_rows(ui, Id::unique(("rf-style-grid", id)), grids, &|g| Action::StyleEdit(StyleEdit::SetValue { style: id, value: StyleValue::Grid(g) }), out);
            }
        }
        ui.horizontal(|ui| {
            let has = selected(m.editor).iter().any(|n| StyleSlot::ALL.iter().any(|slot| slot.kind() == s.value.kind() && value_of(n, *slot).is_some()));
            let u = ui.add_enabled(has, egui::Button::new(RichText::new("Update from selection").small()));
            test_rect(ui, &format!("{key} update"), u.rect);
            if u.on_hover_text("Redefine this style as the selected layer's values; every layer using it follows").clicked() {
                out.push(Action::StyleEdit(StyleEdit::UpdateFromSelection(s.id)));
            }
            let d = ui.small_button("Delete").on_hover_text("Layers keep their values");
            test_rect(ui, &format!("{key} delete"), d.rect);
            if d.clicked() {
                out.push(Action::StyleEdit(StyleEdit::Delete(s.id)));
            }
        });
    });
}

/// One colour button per solid paint; a change is committed when the pointer is released.
fn paint_colours(ui: &mut Ui, data: &rf_model::DocData, s: &Style, paints: &[Paint], key: &str, out: &mut Vec<Action>) {
    ui.horizontal(|ui| {
        for (i, p) in paints.iter().enumerate() {
            let Paint::Solid(c) = p.base() else { continue };
            let draft_key = Id::unique(("rf-style-colour", s.id, i));
            let draft = ui.data(|d| d.get_temp::<Color32>(draft_key));
            let mut c32 = draft.unwrap_or_else(|| to_c32(*c));
            let r = egui::color_picker::color_edit_button_srgba(ui, &mut c32, egui::color_picker::Alpha::OnlyBlend);
            test_rect(ui, &format!("{key} colour {i}"), r.rect);
            if r.changed() {
                ui.data_mut(|d| d.insert_temp(draft_key, c32));
            }
            let down = ui.input(|i| i.pointer.any_down());
            if !down && ui.data(|d| d.get_temp::<Color32>(draft_key)).is_some() {
                ui.data_mut(|d| d.remove_temp::<Color32>(draft_key));
                let mut new = paints.to_vec();
                new[i] = p.with_base(Paint::Solid(from_c32(c32)));
                if new != paints {
                    out.push(Action::StyleEdit(StyleEdit::SetValue { style: s.id, value: StyleValue::Paint(new) }));
                }
            }
            bind_colour(ui, data, s, i, key, out);
        }
    });
}

/// A small menu beside a style colour: the colour variables to bind it to (those whose scopes
/// allow fills), and Unbind. Shows the bound variable's name.
fn bind_colour(ui: &mut Ui, data: &rf_model::DocData, s: &Style, i: usize, key: &str, out: &mut Vec<Action>) {
    if s.value.color_at(i).is_none() {
        return;
    }
    let bound = s.bindings.get(&i).copied();
    let name = bound.and_then(|v| data.variable(v)).map(|(_, v)| v.name.as_str());
    let colours = |c: &rf_model::VariableCollection| -> Vec<(rf_model::VariableId, String)> {
        c.variables.iter().filter(|v| v.kind == rf_model::VarKind::Color && v.allows_scope(rf_model::VarScope::Fill)).map(|v| (v.id, v.name.clone())).collect()
    };
    if bound.is_none() && data.variables.iter().all(|c| colours(c).is_empty()) {
        return;
    }
    let text = RichText::new(name.unwrap_or("Var")).small();
    let text = if bound.is_some() { text.color(super::ACCENT) } else { text };
    let menu = ui.menu_button(text, |ui| {
        for c in &data.variables {
            let list = colours(c);
            if list.is_empty() {
                continue;
            }
            ui.label(RichText::new(&c.name).color(TEXT_WEAK).small());
            for (id, vname) in list {
                let r = ui.selectable_label(bound == Some(id), &vname);
                test_rect(ui, &format!("{key} bind item {i} {vname}"), r.rect);
                if r.clicked() {
                    out.push(Action::StyleEdit(StyleEdit::BindColor { style: s.id, index: i, variable: Some(id) }));
                    ui.close();
                }
            }
        }
        if bound.is_some() {
            ui.separator();
            let r = ui.button("Unbind");
            test_rect(ui, &format!("{key} unbind {i}"), r.rect);
            if r.clicked() {
                out.push(Action::StyleEdit(StyleEdit::BindColor { style: s.id, index: i, variable: None }));
                ui.close();
            }
        }
    });
    test_rect(ui, &format!("{key} bind {i}"), menu.response.rect);
    menu.response.on_hover_text("Bind this colour to a colour variable; layers show it in their own mode");
}

/// The font size of a text style, committed when the pointer is released (a drag) or the typed
/// value is accepted: the value is drafted meanwhile.
fn text_size(ui: &mut Ui, s: &Style, t: &rf_model::TextStyleValue, key: &str, out: &mut Vec<Action>) {
    let Some(size) = t.chars.font_size else {
        ui.label(RichText::new("Sets no font size").color(TEXT_WEAK).small());
        return;
    };
    ui.horizontal(|ui| {
        ui.label(RichText::new("Size").color(TEXT_WEAK));
        let draft_key = Id::unique(("rf-style-size", s.id));
        let mut v = ui.data(|d| d.get_temp::<f64>(draft_key)).unwrap_or(size);
        let r = ui.add(egui::DragValue::new(&mut v).speed(0.5).range(rf_model::MIN_FONT_SIZE..=rf_model::MAX_FONT_SIZE).max_decimals(1).update_while_editing(false));
        test_rect(ui, &format!("{key} size"), r.rect);
        if r.changed() {
            ui.data_mut(|d| d.insert_temp(draft_key, v));
        }
        if !ui.input(|i| i.pointer.any_down()) {
            if let Some(v) = ui.data(|d| d.get_temp::<f64>(draft_key)) {
                ui.data_mut(|d| d.remove_temp::<f64>(draft_key));
                if v != size {
                    let mut new = t.clone();
                    new.chars.font_size = Some(v);
                    out.push(Action::StyleEdit(StyleEdit::SetValue { style: s.id, value: StyleValue::Text(new) }));
                }
            }
        }
    });
}
