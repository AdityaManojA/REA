//! Components (wave 4, part 3) in the right panel: the instance (or main component) section
//! above the properties, the Assets list of main components on every page (click inserts an
//! instance at the view centre), and the component / instance icons of the Layers list.
//! Create component (Ctrl+Alt+K), Detach (Ctrl+Alt+B), Go to main and Reset overrides are
//! `EditCmd`s (palette and shortcuts too); see `Input::component_command`.

use egui::{Color32, Painter, Pos2, Rect, Shape, Stroke};
use kurbo::Point;
use rf_editor::ComponentError;
use rf_model::{is_instance, outer_instance, would_cycle, ComponentLink, NodeId, PropDef, PropValue};

use super::{test_rect, Action, EditCmd, Editor, Model, Ui, TEXT_WEAK};
use crate::input::Input;
use crate::palette::PanelAction;

/// Components' colour (icons, headings).
pub(super) const COMPONENT: Color32 = Color32::from_rgb(163, 102, 255);

/// A change made in this panel.
#[derive(Debug, Clone, PartialEq)]
pub enum ComponentEdit {
    /// An instance of main component `main` at the view centre.
    Insert { main: NodeId },
    /// Outer instance `instance` now mirrors main component `main`.
    Swap { instance: NodeId, main: NodeId },
    /// Component properties (wave 8).
    AddProp { main: NodeId, def: PropDef, layer: Option<NodeId> },
    EditProp { main: NodeId, name: String, def: PropDef },
    RemoveProp { main: NodeId, name: String },
    Bind { layer: NodeId, name: String, on: bool },
    SetValue { instance: NodeId, name: String, value: Option<PropValue> },
    Describe { main: NodeId, text: String },
    Expose { instance: NodeId, on: bool },
    Push { instance: NodeId },
    Restore { instance: NodeId },
}

impl ComponentEdit {
    /// Runs the edit on the editor (one undo step); `centre` is the view centre in world
    /// space. True when something changed.
    pub fn apply(self, ed: &mut Editor, centre: Point) -> Result<bool, ComponentError> {
        match self {
            ComponentEdit::Insert { main } => ed.create_instance(main, centre).map(|_| true),
            ComponentEdit::Swap { instance, main } => ed.swap(instance, main).map(|()| true),
            ComponentEdit::AddProp { main, def, layer } => ed.add_property(main, def, layer).map(|()| true),
            ComponentEdit::EditProp { main, name, def } => ed.edit_property(main, &name, def).map(|()| true),
            ComponentEdit::RemoveProp { main, name } => ed.remove_property(main, &name).map(|()| true),
            ComponentEdit::Bind { layer, name, on } => ed.bind_property(layer, &name, on).map(|()| true),
            ComponentEdit::SetValue { instance, name, value } => ed.set_property_value(instance, &name, value).map(|()| true),
            ComponentEdit::Describe { main, text } => ed.set_component_description(main, &text).map(|()| true),
            ComponentEdit::Expose { instance, on } => ed.set_exposed(instance, on).map(|()| true),
            ComponentEdit::Push { instance } => ed.push_to_main(instance).map(|()| true),
            ComponentEdit::Restore { instance } => ed.restore_main(instance).map(|_| true),
        }
    }
}

impl Input {
    /// Create component, detach, go to main, reset overrides on the selection; a refusal
    /// becomes the notice.
    pub(crate) fn component_command(&mut self, cmd: EditCmd) {
        let sel = self.editor.selection().to_vec();
        let result = match cmd {
            EditCmd::CreateComponent => self.editor.create_component().map(|_| ()),
            EditCmd::Detach => self.editor.detach(&sel).map(|_| ()),
            EditCmd::ResetOverrides => match sel.iter().copied().filter(|id| outer_instance(self.editor.doc(), *id).is_some()).collect::<Vec<_>>() {
                ids if ids.is_empty() => Err(ComponentError::NotInstance),
                ids => ids.into_iter().try_for_each(|id| self.editor.reset_overrides(id)),
            },
            EditCmd::GoToMain => match sel.first().and_then(|id| self.editor.instance_main(*id)) {
                Some(main) if self.editor.doc().get(main).is_none() => Err(ComponentError::MainMissing),
                Some(main) => {
                    if let Some(page) = rf_scene::page_of(self.editor.doc(), main) {
                        self.go_to_page(page);
                    }
                    self.editor.select_ids(&[main], false);
                    if let Some(b) = rf_scene::node_bounds(self.editor.doc(), main) {
                        self.view = crate::find::reveal(self.view, self.canvas, b);
                    }
                    Ok(())
                }
                None => Err(ComponentError::NotInstance),
            },
            _ => Ok(()),
        };
        self.notice = result.err().map(|e| e.to_string());
    }
}

/// Draws the component icon of `link` in `r` (four diamonds for a main component, one
/// hollow diamond for an instance); false (nothing drawn) for other layers.
pub(super) fn paint_link_icon(p: &Painter, r: Rect, link: Option<ComponentLink>) -> bool {
    let diamond = |c: Pos2, s: f32| vec![Pos2::new(c.x, c.y - s), Pos2::new(c.x + s, c.y), Pos2::new(c.x, c.y + s), Pos2::new(c.x - s, c.y)];
    let c = r.center();
    match link {
        Some(ComponentLink::Main) => {
            for (dx, dy) in [(0.0, -3.0), (3.0, 0.0), (0.0, 3.0), (-3.0, 0.0)] {
                p.add(Shape::convex_polygon(diamond(Pos2::new(c.x + dx, c.y + dy), 2.2), COMPONENT, Stroke::NONE));
            }
            true
        }
        Some(ComponentLink::Instance { .. }) => {
            p.add(Shape::closed_line(diamond(c, 5.0), Stroke::new(1.3, COMPONENT)));
            true
        }
        None => false,
    }
}

/// The instance section (main name, Go to main, Detach, Reset overrides, swap) or the main
/// component's heading, for one selected layer.
pub(super) fn components_section(ui: &mut Ui, m: &Model, out: &mut Vec<Action>) {
    let ed = m.editor;
    let doc = ed.doc();
    let [id] = ed.selection() else { return };
    let Some(n) = doc.get(*id) else { return };
    if n.link == Some(ComponentLink::Main) {
        let count = instance_count(ed, *id).unwrap_or(0);
        ui.horizontal(|ui| {
            ui.label(egui::RichText::new("Main component").strong().color(COMPONENT));
            ui.label(egui::RichText::new(format!("{count} instance{}", if count == 1 { "" } else { "s" })).color(TEXT_WEAK));
        });
        super::component_props_panel::main_rows(ui, ed, n, out);
        ui.separator();
        return;
    }
    if rf_editor::binding_main(doc, *id).is_some() {
        super::component_props_panel::layer_rows(ui, ed, n, out);
        ui.separator();
    }
    let Some(main) = ed.instance_main(*id) else { return };
    let main_name = doc.get(main).map_or("(missing)", |m| m.name.as_str());
    let outer = is_instance(n) && n.origin.is_none();
    let r = ui.label(egui::RichText::new(format!("Instance of {main_name}")).strong().color(COMPONENT));
    test_rect(ui, "instance heading", r.rect);
    if !n.overrides.is_empty() {
        let list: Vec<String> = n.overrides.iter().map(|f| format!("{f:?}")).collect();
        ui.label(egui::RichText::new(format!("Overrides: {}", list.join(", "))).small().color(TEXT_WEAK));
    }
    ui.horizontal(|ui| {
        let b = ui.add_enabled(doc.get(main).is_some(), egui::Button::new("Go to main")).on_hover_text("Select the main component");
        test_rect(ui, "go to main", b.rect);
        if b.clicked() {
            out.push(Action::Panel(PanelAction::FindGo(main)));
        }
        let b = ui.add_enabled(outer, egui::Button::new("Detach")).on_hover_text("Make it a plain frame (Ctrl+Alt+B)");
        test_rect(ui, "detach", b.rect);
        if b.clicked() {
            out.push(Action::Edit(EditCmd::Detach));
        }
        let any = if outer { has_overrides(ed, *id) } else { !n.overrides.is_empty() };
        let b = ui.add_enabled(any, egui::Button::new("Reset")).on_hover_text("Reset overrides: take every value from the main again");
        test_rect(ui, "reset overrides", b.rect);
        if b.clicked() {
            out.push(Action::Edit(EditCmd::ResetOverrides));
        }
    });
    if is_instance(n) {
        super::component_props_panel::instance_rows(ui, ed, n, main, out);
    }
    if outer {
        variant_rows(ui, ed, *id, main, out);
        ui.horizontal(|ui| {
            ui.label(egui::RichText::new("Swap").color(TEXT_WEAK));
            let parent = n.parent;
            let combo = egui::ComboBox::from_id_salt(("rf-swap", *id)).width(150.0).selected_text(main_name).show_ui(ui, |ui| {
                for other in ed.main_components() {
                    let allowed = parent.is_none_or(|p| !would_cycle(doc, other, p));
                    let name = doc.get(other).map_or("", |m| m.name.as_str());
                    let r = ui.add_enabled(allowed, egui::Button::selectable(other == main, name));
                    test_rect(ui, &format!("swap to {other:?}"), r.rect);
                    if r.clicked() && other != main {
                        out.push(Action::ComponentEdit(ComponentEdit::Swap { instance: *id, main: other }));
                    }
                }
            });
            test_rect(ui, "swap", combo.response.rect);
        });
    }
    ui.separator();
}

pub(super) use rf_editor::variant_for;
#[cfg(test)]
pub(super) use rf_editor::variant_props;

/// The variants of `main` (see `rf_editor::variant_options`).
pub(super) fn variants(ed: &Editor, main: NodeId) -> Vec<(NodeId, Vec<(String, String)>)> {
    rf_editor::variant_options(ed.doc(), main)
}

/// One dropdown per variant property of instance `inst` (of `main`); picking a value swaps.
fn variant_rows(ui: &mut Ui, ed: &Editor, inst: NodeId, main: NodeId, out: &mut Vec<Action>) {
    let set = variants(ed, main);
    let Some((_, current)) = set.iter().find(|(id, _)| *id == main).cloned() else { return };
    for (key, value) in &current {
        let mut values: Vec<&str> = Vec::new();
        for (_, p) in &set {
            if let Some((_, v)) = p.iter().find(|(k, _)| k == key).filter(|(_, v)| !values.contains(&v.as_str())) {
                values.push(v);
            }
        }
        ui.horizontal(|ui| {
            ui.label(egui::RichText::new(key).color(TEXT_WEAK));
            let combo = egui::ComboBox::from_id_salt(("rf-variant", inst, key.as_str())).width(120.0).selected_text(value.as_str()).show_ui(ui, |ui| {
                for v in &values {
                    let r = ui.add(egui::Button::selectable(*v == value, *v));
                    test_rect(ui, &format!("variant {key}={v}"), r.rect);
                    if r.clicked() && *v != value {
                        if let Some(target) = variant_for(&set, &current, key, v) {
                            out.push(Action::ComponentEdit(ComponentEdit::Swap { instance: inst, main: target }));
                        }
                    }
                }
            });
            test_rect(ui, &format!("variant {key}"), combo.response.rect);
        });
    }
}

/// How many outer instances main component `main` has (all pages).
fn instance_count(ed: &Editor, main: NodeId) -> Option<usize> {
    let doc = ed.doc();
    let mut stack = vec![doc.root()];
    let mut count = 0;
    while let Some(id) = stack.pop() {
        let n = doc.get(id)?;
        count += usize::from(n.link == Some(ComponentLink::Instance { main }) && n.origin.is_none());
        stack.extend(n.children.iter().copied());
    }
    Some(count)
}

/// True when any node of `id`'s subtree has overrides.
pub(super) fn has_overrides(ed: &Editor, id: NodeId) -> bool {
    let doc = ed.doc();
    let mut stack = vec![id];
    while let Some(cur) = stack.pop() {
        let Some(n) = doc.get(cur) else { continue };
        if !n.overrides.is_empty() {
            return true;
        }
        stack.extend(n.children.iter().copied());
    }
    false
}

/// "Assets": every main component of the document (nothing when there is none); a click
/// inserts an instance of it at the view centre (on the current page).
pub(super) fn assets_section(ui: &mut Ui, m: &Model, out: &mut Vec<Action>) {
    let ed = m.editor;
    let mains = ed.main_components();
    if mains.is_empty() {
        return;
    }
    ui.add_space(4.0);
    ui.separator();
    ui.label(egui::RichText::new("Assets").strong());
    for main in mains {
        let Some(n) = ed.doc().get(main) else { continue };
        let (rect, resp) = ui.allocate_exact_size(egui::vec2(ui.available_width(), super::ROW_H), egui::Sense::click());
        if resp.hovered() {
            ui.painter().rect_filled(rect, 2.0, super::HOVER);
        }
        let icon = Rect::from_center_size(Pos2::new(rect.left() + 10.0, rect.center().y), egui::vec2(11.0, 11.0));
        paint_link_icon(ui.painter(), icon, Some(ComponentLink::Main));
        let text = Rect::from_min_max(Pos2::new(icon.right() + 6.0, rect.top()), rect.max);
        super::pages_panel::paint_elided(ui, text, &n.name, *super::TEXT);
        test_rect(ui, &format!("asset {main:?}"), rect);
        if resp.on_hover_text("Insert an instance at the view centre").clicked() {
            out.push(Action::ComponentEdit(ComponentEdit::Insert { main }));
        }
    }
}
