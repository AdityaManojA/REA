//! Component properties (wave 8) in the component section: a main's description and
//! properties (add, rename, default, remove), a main layer's bindings (and exposing a nested
//! instance), an instance's property values (with those of its exposed nested instances),
//! Push to main and Restore main.

use egui::{Id, RichText};
use rf_editor::binding_main;
use rf_model::{exposed_instances, is_instance, ComponentLink, Node, NodeId, NodeProps, PropDef, PropValue};

use super::components_panel::ComponentEdit;
use super::variables_panel::name_field_raw;
use super::{test_rect, Action, Editor, Ui, TEXT_WEAK};

fn edit(out: &mut Vec<Action>, e: ComponentEdit) {
    out.push(Action::ComponentEdit(e));
}

fn kind_word(v: &PropValue) -> &'static str {
    match v {
        PropValue::Bool(_) => "Boolean",
        PropValue::Text(_) => "Text",
        PropValue::Swap(_) => "Instance",
    }
}

/// A name for a new property: "Property N", unused in `main`.
fn new_name(ed: &Editor, main: NodeId) -> String {
    let comp = ed.doc().get(main).map(|m| m.comp.clone()).unwrap_or_default();
    (1..).map(|i| format!("Property {i}")).find(|n| comp.def(n).is_none()).unwrap_or_default()
}

/// The editor of a value of `v`'s type: a checkbox, a text field or a dropdown of main
/// components (`preferred` first). Returns the new value once the user is done with it.
fn value_editor(ui: &mut Ui, ed: &Editor, key: &str, v: &PropValue, preferred: &[NodeId]) -> Option<PropValue> {
    match v {
        PropValue::Bool(b) => {
            let mut on = *b;
            let r = ui.checkbox(&mut on, "");
            test_rect(ui, key, r.rect);
            (r.changed() && on != *b).then_some(PropValue::Bool(on))
        }
        PropValue::Text(t) => name_field_raw(ui, Id::unique(("rf-prop-value", key)), t, key).map(PropValue::Text),
        PropValue::Swap(m) => {
            let doc = ed.doc();
            let name = |id: NodeId| doc.get(id).map_or("(missing)", |n| n.name.as_str()).to_string();
            let mut mains: Vec<NodeId> = preferred.iter().copied().filter(|p| doc.get(*p).is_some()).collect();
            mains.extend(ed.main_components().into_iter().filter(|c| !preferred.contains(c)));
            let mut picked = None;
            let combo = egui::ComboBox::from_id_salt(("rf-prop-swap", key)).width(110.0).selected_text(name(*m)).show_ui(ui, |ui| {
                for c in mains {
                    let r = ui.add(egui::Button::selectable(c == *m, name(c)));
                    test_rect(ui, &format!("{key} to {c:?}"), r.rect);
                    if r.clicked() && c != *m {
                        picked = Some(PropValue::Swap(c));
                    }
                }
            });
            test_rect(ui, key, combo.response.rect);
            picked
        }
    }
}

/// A main component: its description and properties, and buttons adding new ones.
pub(super) fn main_rows(ui: &mut Ui, ed: &Editor, main: &Node, out: &mut Vec<Action>) {
    let id = main.id;
    ui.horizontal(|ui| {
        ui.label(RichText::new("Description").color(TEXT_WEAK));
        if let Some(text) = name_field_raw(ui, Id::unique(("rf-comp-desc", id)), &main.comp.description, "component description") {
            edit(out, ComponentEdit::Describe { main: id, text });
        }
    });
    for d in &main.comp.defs {
        let key = format!("property {}", d.name);
        ui.horizontal(|ui| {
            if let Some(name) = name_field_raw(ui, Id::unique(("rf-prop-name", id, d.name.as_str())), &d.name, &format!("{key} name")) {
                edit(out, ComponentEdit::EditProp { main: id, name: d.name.clone(), def: PropDef { name, ..d.clone() } });
            }
            ui.label(RichText::new(kind_word(&d.value)).small().color(TEXT_WEAK));
            if let Some(value) = value_editor(ui, ed, &format!("{key} default"), &d.value, &d.preferred) {
                edit(out, ComponentEdit::EditProp { main: id, name: d.name.clone(), def: PropDef { value, ..d.clone() } });
            }
            let r = ui.small_button("Remove").on_hover_text("Remove the property, its bindings and the instances' values");
            test_rect(ui, &format!("{key} remove"), r.rect);
            if r.clicked() {
                edit(out, ComponentEdit::RemoveProp { main: id, name: d.name.clone() });
            }
        });
    }
    ui.horizontal(|ui| {
        ui.label(RichText::new("Add property").color(TEXT_WEAK));
        let mut add = |ui: &mut Ui, label: &str, value: Option<PropValue>| {
            let r = ui.add_enabled(value.is_some(), egui::Button::new(label).small());
            test_rect(ui, &format!("add {label} property"), r.rect);
            if let (true, Some(value)) = (r.clicked(), value) {
                edit(out, ComponentEdit::AddProp { main: id, def: PropDef::new(new_name(ed, id), value), layer: None });
            }
        };
        add(ui, "Boolean", Some(PropValue::Bool(true)));
        add(ui, "Text", Some(PropValue::Text(String::new())));
        // An instance swap needs a main to show by default: the first other one.
        add(ui, "Instance", ed.main_components().into_iter().find(|m| *m != id).map(PropValue::Swap));
    });
}

/// A layer of a main component: a binding per property type it can show (or a new property
/// made from it), and for a nested instance whether it is exposed.
pub(super) fn layer_rows(ui: &mut Ui, ed: &Editor, n: &Node, out: &mut Vec<Action>) {
    let Some(main) = binding_main(ed.doc(), n.id) else { return };
    let defs = ed.doc().get(main).map(|m| m.comp.defs.clone()).unwrap_or_default();
    let mut kinds = vec![("Visible", PropValue::Bool(true))];
    if let NodeProps::Text(t) = &n.props {
        kinds.push(("Text", PropValue::Text(t.content.clone())));
    }
    if let Some(ComponentLink::Instance { main: m }) = n.link {
        kinds.push(("Instance", PropValue::Swap(m)));
    }
    ui.label(RichText::new("Component properties").strong());
    for (label, like) in kinds {
        let options: Vec<&PropDef> = defs.iter().filter(|d| d.value.same_kind(&like)).collect();
        let bound = options.iter().find(|d| n.comp.binds.contains(&d.name)).map(|d| d.name.clone());
        ui.horizontal(|ui| {
            ui.label(RichText::new(label).color(TEXT_WEAK));
            let combo = egui::ComboBox::from_id_salt(("rf-bind", n.id, label)).width(110.0).selected_text(bound.as_deref().unwrap_or("None")).show_ui(ui, |ui| {
                let r = ui.add(egui::Button::selectable(bound.is_none(), "None"));
                test_rect(ui, &format!("bind {label} to none"), r.rect);
                if let (true, Some(b)) = (r.clicked(), &bound) {
                    edit(out, ComponentEdit::Bind { layer: n.id, name: b.clone(), on: false });
                }
                for d in &options {
                    let r = ui.add(egui::Button::selectable(bound.as_deref() == Some(d.name.as_str()), d.name.as_str()));
                    test_rect(ui, &format!("bind {label} to {}", d.name), r.rect);
                    if r.clicked() && bound.as_deref() != Some(d.name.as_str()) {
                        edit(out, ComponentEdit::Bind { layer: n.id, name: d.name.clone(), on: true });
                    }
                }
            });
            test_rect(ui, &format!("bind {label}"), combo.response.rect);
            let r = ui.small_button("New").on_hover_text("Make a property from this layer and bind it");
            test_rect(ui, &format!("new {label} property"), r.rect);
            if r.clicked() {
                edit(out, ComponentEdit::AddProp { main, def: PropDef::new(new_name(ed, main), like.clone()), layer: Some(n.id) });
            }
        });
    }
    if is_instance(n) && n.origin.is_none() {
        let mut on = n.comp.exposed;
        let r = ui.checkbox(&mut on, "Expose its properties").on_hover_text("Show this nested instance's properties on the main's instances");
        test_rect(ui, "expose nested instance", r.rect);
        if r.changed() {
            edit(out, ComponentEdit::Expose { instance: n.id, on });
        }
    }
}

/// The property values of instance node `inst` (none when its main has no properties).
fn value_rows(ui: &mut Ui, ed: &Editor, inst: NodeId, title: Option<&str>, out: &mut Vec<Action>) {
    let values = ed.property_values(inst);
    if values.is_empty() {
        return;
    }
    if let Some(t) = title {
        ui.label(RichText::new(t).color(TEXT_WEAK).small());
    }
    let own = ed.doc().get(inst).map(|n| n.comp.values.clone()).unwrap_or_default();
    for (d, v) in values {
        let key = format!("value {inst:?} {}", d.name);
        ui.horizontal(|ui| {
            let r = ui.label(&d.name);
            if !d.description.is_empty() {
                r.on_hover_text(&d.description);
            }
            if let Some(value) = value_editor(ui, ed, &key, &v, &d.preferred) {
                edit(out, ComponentEdit::SetValue { instance: inst, name: d.name.clone(), value: Some(value) });
            }
            if own.contains_key(&d.name) {
                let r = ui.small_button("Reset").on_hover_text("Back to the main's default");
                test_rect(ui, &format!("{key} reset"), r.rect);
                if r.clicked() {
                    edit(out, ComponentEdit::SetValue { instance: inst, name: d.name.clone(), value: None });
                }
            }
        });
    }
}

/// An instance: its property values, those of its exposed nested instances, and Push to
/// main / Restore main on an outer instance.
pub(super) fn instance_rows(ui: &mut Ui, ed: &Editor, n: &Node, main: NodeId, out: &mut Vec<Action>) {
    let outer = n.origin.is_none();
    value_rows(ui, ed, n.id, None, out);
    if !outer {
        return;
    }
    for nested in exposed_instances(ed.doc(), n.id) {
        let name = ed.doc().get(nested).map_or(String::new(), |c| c.name.clone());
        value_rows(ui, ed, nested, Some(&name), out);
    }
    ui.horizontal(|ui| {
        if ed.doc().get(main).is_none() {
            let r = ui.button("Restore main").on_hover_text("Recreate the deleted main component from this instance");
            test_rect(ui, "restore main", r.rect);
            if r.clicked() {
                edit(out, ComponentEdit::Restore { instance: n.id });
            }
        } else {
            let any = super::components_panel::has_overrides(ed, n.id);
            let r = ui.add_enabled(any, egui::Button::new("Push to main")).on_hover_text("Write this instance's overrides into the main component");
            test_rect(ui, "push to main", r.rect);
            if r.clicked() {
                edit(out, ComponentEdit::Push { instance: n.id });
            }
        }
    });
}
