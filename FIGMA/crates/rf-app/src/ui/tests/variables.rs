//! The Variables window, the bind buttons and the frame mode dropdown, driven with simulated
//! input; every edit is applied the way the app does (`VariableEdit::apply`).

use super::*;
use rf_model::{BindField, Document, NewNode, NodeProps, Paint, VarKind, VarScope, VarValue};

use super::super::variables_panel::{self, VariableEdit};

fn rgb(v: f32) -> Color {
    Color { r: v, g: v, b: v, a: 1.0 }
}

/// A frame holding a rectangle (fill, stroke) and a text; the editor measures text trivially.
fn doc() -> (Editor, NodeId, NodeId, NodeId) {
    let mut d = Document::new(1);
    let page = d.first_page();
    let mut n = NewNode::new(NodeKind::Frame, "Card", kurbo::Size::new(300.0, 300.0));
    n.fills.push(Paint::Solid(rgb(1.0)));
    let frame = d.insert(page, 0, n).unwrap();
    let mut n = NewNode::new(NodeKind::RoundedRectangle, "Box", kurbo::Size::new(40.0, 20.0));
    n.fills.push(Paint::Solid(rgb(0.5)));
    n.strokes.push(rf_model::Stroke::new(Paint::Solid(rgb(0.2)), 1.0));
    let rect = d.insert(frame, 0, n).unwrap();
    let mut n = NewNode::new(NodeKind::Text, "Label", kurbo::Size::new(50.0, 15.0));
    n.props = NodeProps::Text(TextProps::new("Hi", 10.0));
    let text = d.insert(frame, 1, n).unwrap();
    (Editor::new(d), frame, rect, text)
}

/// Applies the variable actions of `acts`; returns how many were accepted.
fn apply(ed: &mut Editor, acts: &[Action]) -> usize {
    acts.iter().filter(|a| matches!(a, Action::VariableEdit(e) if e.clone().apply(ed).is_ok())).count()
}

fn warm(ed: &Editor, ctx: &egui::Context) {
    for _ in 0..3 {
        tall_frame(ctx, &model(ed), vec![]);
    }
}

fn press_enter_after(ed: &Editor, ctx: &egui::Context, text: &str) -> Vec<Action> {
    let m = model(ed);
    let mut acts = tall_frame(ctx, &m, vec![Event::Text(text.into())]);
    acts.extend(tall_frame(ctx, &m, vec![key(egui::Key::Enter)]));
    acts.extend(tall_frame(ctx, &m, vec![]));
    acts.retain(|a| *a != Action::EndGesture);
    acts
}

fn data(ed: &Editor) -> &rf_model::DocData {
    ed.doc().data()
}

#[test]
fn the_window_makes_collections_modes_and_variables_one_undo_step_each() {
    let (mut ed, ..) = doc();
    let ctx = ctx();
    assert!(!variables_panel::is_open(&ctx));
    warm(&ed, &ctx);
    assert!(rect_of(&ctx, "variables window").is_none(), "closed until asked");
    variables_panel::toggle(&ctx);
    assert!(variables_panel::is_open(&ctx));
    warm(&ed, &ctx);
    let acts = tall_click(&ed, &ctx, "var collection add");
    assert_eq!(acts, [Action::VariableEdit(VariableEdit::CreateCollection)]);
    assert_eq!(apply(&mut ed, &acts), 1);
    assert_eq!((data(&ed).variables.len(), data(&ed).variables[0].name.as_str()), (1, "Collection 1"));
    warm(&ed, &ctx);
    let acts = tall_click(&ed, &ctx, "var mode add");
    assert_eq!(apply(&mut ed, &acts), 1);
    assert_eq!(data(&ed).variables[0].modes.iter().map(|m| m.name.as_str()).collect::<Vec<_>>(), ["Mode 1", "Mode 2"]);
    for kind in [VarKind::Color, VarKind::Number, VarKind::String, VarKind::Boolean] {
        let acts = tall_click(&ed, &ctx, &format!("var add {kind:?}"));
        assert_eq!(apply(&mut ed, &acts), 1, "{kind:?}");
    }
    let vars = &data(&ed).variables[0].variables;
    assert_eq!(vars.iter().map(|v| v.kind).collect::<Vec<_>>(), [VarKind::Color, VarKind::Number, VarKind::String, VarKind::Boolean]);
    assert_eq!(vars.iter().map(|v| v.name.as_str()).collect::<Vec<_>>(), ["Colour 1", "Number 1", "String 1", "Boolean 1"]);
    // Six commands: six undo steps, and the data stays valid.
    assert!(data(&ed).variables[0].is_valid());
    let mut steps = 0;
    while ed.undo() {
        steps += 1;
    }
    assert_eq!(steps, 6);
}

#[test]
fn names_are_renamed_by_typing_and_a_clash_changes_nothing() {
    let (mut ed, ..) = doc();
    let (col, mode) = ed.create_collection("Theme").unwrap();
    let v = ed.create_variable(col, "bg", VarKind::Color, None).unwrap();
    ed.create_variable(col, "fg", VarKind::Color, None).unwrap();
    let ctx = ctx();
    variables_panel::toggle(&ctx);
    warm(&ed, &ctx);
    // Variable name: click, select all, type, Enter.
    tall_click(&ed, &ctx, "var name 0");
    let m = model(&ed);
    tall_frame(&ctx, &m, vec![Event::Key { key: egui::Key::A, physical_key: None, pressed: true, repeat: false, modifiers: egui::Modifiers::COMMAND }]);
    let acts = press_enter_after(&ed, &ctx, "surface");
    assert_eq!(acts, [Action::VariableEdit(VariableEdit::RenameVariable { variable: v, name: "surface".into() })]);
    assert_eq!(apply(&mut ed, &acts), 1);
    assert_eq!(data(&ed).variable(v).unwrap().1.name, "surface");
    // The mode's name.
    warm(&ed, &ctx);
    tall_click(&ed, &ctx, "var mode name 0");
    tall_frame(&ctx, &model(&ed), vec![Event::Key { key: egui::Key::A, physical_key: None, pressed: true, repeat: false, modifiers: egui::Modifiers::COMMAND }]);
    let acts = press_enter_after(&ed, &ctx, "Day");
    assert_eq!(acts, [Action::VariableEdit(VariableEdit::RenameMode { collection: col, mode, name: "Day".into() })]);
    assert_eq!(apply(&mut ed, &acts), 1);
    // A name another variable has is refused: no step, the old name stays.
    warm(&ed, &ctx);
    tall_click(&ed, &ctx, "var name 0");
    tall_frame(&ctx, &model(&ed), vec![Event::Key { key: egui::Key::A, physical_key: None, pressed: true, repeat: false, modifiers: egui::Modifiers::COMMAND }]);
    let acts = press_enter_after(&ed, &ctx, "fg");
    assert_eq!(acts.len(), 1);
    assert_eq!(apply(&mut ed, &acts), 0);
    assert_eq!(data(&ed).variable(v).unwrap().1.name, "surface");
}

#[test]
fn value_editors_set_numbers_booleans_and_text() {
    let (mut ed, ..) = doc();
    let (col, m1) = ed.create_collection("Theme").unwrap();
    let m2 = ed.add_mode(col, "Dark").unwrap();
    let n = ed.create_variable(col, "n", VarKind::Number, Some(VarValue::Number(10.0))).unwrap();
    let s = ed.create_variable(col, "s", VarKind::String, Some(VarValue::String("a".into()))).unwrap();
    let b = ed.create_variable(col, "b", VarKind::Boolean, None).unwrap();
    ed.create_variable(col, "c", VarKind::Color, None).unwrap();
    let ctx = ctx();
    variables_panel::toggle(&ctx);
    warm(&ed, &ctx);
    assert!(rect_of(&ctx, "var value 3 0").is_some() && rect_of(&ctx, "var value 3 1").is_some(), "a swatch per mode");
    // A drag on a number is one step, in the clicked mode only.
    let acts = tall_drag(&ed, &ctx, "var value 0 1", 30.0);
    assert_eq!(apply(&mut ed, &acts), 1, "{acts:?}");
    let v = data(&ed).variable(n).unwrap().1;
    assert_eq!(v.values[&m1], VarValue::Number(10.0));
    assert!(matches!(v.values[&m2], VarValue::Number(x) if x > 10.0), "{:?}", v.values[&m2]);
    // Text: type into the second mode's field.
    warm(&ed, &ctx);
    tall_click(&ed, &ctx, "var value 1 1");
    let acts = press_enter_after(&ed, &ctx, "bc");
    assert_eq!(acts.len(), 1, "{acts:?}");
    assert_eq!(apply(&mut ed, &acts), 1);
    assert!(matches!(&data(&ed).variable(s).unwrap().1.values[&m2], VarValue::String(t) if t.contains("bc")));
    // A checkbox.
    warm(&ed, &ctx);
    let acts = tall_click(&ed, &ctx, "var value 2 0");
    assert_eq!(acts, [Action::VariableEdit(VariableEdit::SetValue { variable: b, mode: m1, value: VarValue::Boolean(true) })]);
    assert_eq!(apply(&mut ed, &acts), 1);
}

#[test]
fn delete_buttons_remove_a_variable_a_mode_and_a_collection() {
    let (mut ed, ..) = doc();
    let (col, _) = ed.create_collection("Theme").unwrap();
    let dark = ed.add_mode(col, "Dark").unwrap();
    ed.create_variable(col, "n", VarKind::Number, None).unwrap();
    let ctx = ctx();
    variables_panel::toggle(&ctx);
    warm(&ed, &ctx);
    let acts = tall_click(&ed, &ctx, "var delete 0");
    assert_eq!(apply(&mut ed, &acts), 1);
    assert!(data(&ed).variables[0].variables.is_empty());
    warm(&ed, &ctx);
    let acts = tall_click(&ed, &ctx, "var mode delete 1");
    assert_eq!(acts, [Action::VariableEdit(VariableEdit::DeleteMode { collection: col, mode: dark })]);
    assert_eq!(apply(&mut ed, &acts), 1);
    warm(&ed, &ctx);
    let acts = tall_click(&ed, &ctx, "var collection delete");
    assert_eq!(apply(&mut ed, &acts), 1);
    assert!(data(&ed).variables.is_empty());
    warm(&ed, &ctx);
    assert!(rect_of(&ctx, "var collection add").is_some(), "the window stays, empty");
}

/// "Theme" (Light, Dark) with colour `bg` (white, black), number `w` (40, 90) and string `t`.
fn themed() -> (Editor, NodeId, NodeId, NodeId, rf_model::CollectionId, [rf_model::ModeId; 2]) {
    let (mut ed, frame, rect, text) = doc();
    let (col, light) = ed.create_collection("Theme").unwrap();
    ed.rename_mode(col, light, "Light").unwrap();
    let dark = ed.add_mode(col, "Dark").unwrap();
    let bg = ed.create_variable(col, "bg", VarKind::Color, Some(VarValue::Color(rgb(1.0)))).unwrap();
    let w = ed.create_variable(col, "w", VarKind::Number, Some(VarValue::Number(40.0))).unwrap();
    ed.create_variable(col, "t", VarKind::String, Some(VarValue::String("x".into()))).unwrap();
    ed.create_variable(col, "on", VarKind::Boolean, None).unwrap();
    ed.set_variable_value(bg, dark, VarValue::Color(rgb(0.0))).unwrap();
    ed.set_variable_value(w, dark, VarValue::Number(90.0)).unwrap();
    (ed, frame, rect, text, col, [light, dark])
}

#[test]
fn bind_buttons_bind_show_the_name_and_unbind() {
    let (mut ed, _, rect, text, col, _) = themed();
    let ctx = ctx();
    // Nothing selected, or several layers selected: no bind buttons.
    warm(&ed, &ctx);
    assert!(rect_of(&ctx, "bind fill_1").is_none());
    ed.select_ids(&[rect, text], false);
    warm(&ed, &ctx);
    assert!(rect_of(&ctx, "bind fill_1").is_none() && rect_of(&ctx, "bind w").is_none());
    ed.select_ids(&[rect], false);
    warm(&ed, &ctx);
    for key in ["bind w", "bind h", "bind radius", "bind fill_1", "bind stroke_1", "bind stroke_w", "bind opacity", "bind visible"] {
        assert!(rect_of(&ctx, key).is_some(), "{key}");
    }
    assert!(rect_of(&ctx, "bind size").is_none(), "a rectangle has no font size");
    // Fill: the menu lists the colour variables only.
    tall_click(&ed, &ctx, "bind fill_1");
    assert!(rect_of(&ctx, "bind item fill_1 bg").is_some());
    assert!(rect_of(&ctx, "bind item fill_1 w").is_none() && rect_of(&ctx, "bind unbind fill_1").is_none());
    let bg = data(&ed).variables[0].variables[0].id;
    let acts = tall_click(&ed, &ctx, "bind item fill_1 bg");
    assert_eq!(acts, [Action::VariableEdit(VariableEdit::Bind { id: rect, field: BindField::Fill(0), variable: bg })]);
    assert_eq!(apply(&mut ed, &acts), 1);
    assert_eq!(ed.doc().get(rect).unwrap().fills, [Paint::Solid(rgb(1.0))], "the value is written at once");
    // Bound: the menu offers Unbind.
    warm(&ed, &ctx);
    tall_click(&ed, &ctx, "bind fill_1");
    let acts = tall_click(&ed, &ctx, "bind unbind fill_1");
    assert_eq!(acts, [Action::VariableEdit(VariableEdit::Unbind { id: rect, field: BindField::Fill(0) })]);
    assert_eq!(apply(&mut ed, &acts), 1);
    assert!(ed.doc().get(rect).unwrap().bindings.is_empty());
    // Width takes number variables.
    warm(&ed, &ctx);
    tall_click(&ed, &ctx, "bind w");
    assert!(rect_of(&ctx, "bind item w w").is_some() && rect_of(&ctx, "bind item w bg").is_none());
    let acts = tall_click(&ed, &ctx, "bind item w w");
    assert_eq!(apply(&mut ed, &acts), 1);
    assert_eq!(ed.doc().get(rect).unwrap().size.width, 40.0);
    assert_eq!(col, data(&ed).variables[0].id);
    // Text: font size and content.
    ed.select_ids(&[text], false);
    warm(&ed, &ctx);
    assert!(rect_of(&ctx, "bind size").is_some() && rect_of(&ctx, "bind text").is_some());
    assert!(!ed.can_bind(text, BindField::Fill(0)), "this text has no fill");
}

#[test]
fn a_frames_mode_dropdown_switches_the_bound_values_in_one_step() {
    let (mut ed, frame, rect, _, col, [light, dark]) = themed();
    let bg = data(&ed).variables[0].variables[0].id;
    ed.bind(&[rect], BindField::Fill(0), bg).unwrap();
    let ctx = ctx();
    // A layer that is not a frame has no mode dropdown.
    ed.select_ids(&[rect], false);
    warm(&ed, &ctx);
    assert!(rect_of(&ctx, "frame mode Theme").is_none());
    ed.select_ids(&[frame], false);
    warm(&ed, &ctx);
    tall_click(&ed, &ctx, "frame mode Theme");
    tall_frame(&ctx, &model(&ed), vec![]);
    assert!(rect_of(&ctx, "frame mode inherit Theme").is_some() && rect_of(&ctx, "frame mode item Theme Light").is_some());
    let acts = tall_click(&ed, &ctx, "frame mode item Theme Dark");
    assert_eq!(acts, [Action::VariableEdit(VariableEdit::SetMode { id: frame, collection: col, mode: Some(dark) })]);
    assert_eq!(apply(&mut ed, &acts), 1);
    assert_eq!(ed.doc().get(rect).unwrap().fills, [Paint::Solid(rgb(0.0))]);
    assert_eq!(ed.node_mode(rect, col), Some(dark));
    // Back to inheriting.
    warm(&ed, &ctx);
    tall_click(&ed, &ctx, "frame mode Theme");
    let acts = tall_click(&ed, &ctx, "frame mode inherit Theme");
    assert_eq!(acts, [Action::VariableEdit(VariableEdit::SetMode { id: frame, collection: col, mode: None })]);
    assert_eq!(apply(&mut ed, &acts), 1);
    assert_eq!(ed.doc().get(rect).unwrap().fills, [Paint::Solid(rgb(1.0))]);
    assert_eq!(ed.node_mode(rect, col), Some(light));
    // One undo per switch.
    assert!(ed.undo());
    assert_eq!(ed.doc().get(rect).unwrap().fills, [Paint::Solid(rgb(0.0))]);
    assert!(ed.undo());
    assert_eq!(ed.doc().get(rect).unwrap().fills, [Paint::Solid(rgb(1.0))]);
}

#[test]
fn the_palette_lists_the_window_and_a_selected_layers_panel_opens_it() {
    let cmd = crate::palette::commands().into_iter().find(|c| c.id == "view.variables").expect("a palette entry");
    assert_eq!(cmd.action, Action::Panel(crate::palette::PanelAction::Variables));
    let (mut ed, frame, ..) = doc();
    let ctx = ctx();
    warm(&ed, &ctx);
    assert!(rect_of(&ctx, "variables open").is_none(), "nothing selected: no section");
    ed.select_ids(&[frame], false);
    warm(&ed, &ctx);
    let acts = tall_click(&ed, &ctx, "variables open");
    assert_eq!(acts, [Action::Panel(crate::palette::PanelAction::Variables)]);
    toggle_variables_window(&ctx);
    assert!(variables_panel::is_open(&ctx));
    toggle_variables_window(&ctx);
    assert!(!variables_panel::is_open(&ctx));
}

#[test]
fn a_frame_with_auto_layout_gets_gap_and_padding_bind_buttons() {
    let (mut ed, frame, ..) = themed();
    let ctx = ctx();
    ed.select_ids(&[frame], false);
    warm(&ed, &ctx);
    assert!(rect_of(&ctx, "bind gap").is_none(), "no auto layout yet");
    assert!(ed.set_layout(frame, Some(rf_model::AutoLayout::default())));
    warm(&ed, &ctx);
    for key in ["bind gap", "bind pad_l", "bind pad_t", "bind pad_r", "bind pad_b"] {
        assert!(rect_of(&ctx, key).is_some(), "{key}");
    }
}

#[test]
fn the_alias_and_scope_menus_edit_one_variable_and_the_pickers_follow_the_scopes() {
    let (mut ed, _, rect, _, col, [_, dark]) = themed();
    let bg = data(&ed).variables[0].variables[0].id;
    let w = data(&ed).variables[0].variables[1].id;
    let accent = ed.create_variable(col, "brand/accent", VarKind::Color, Some(VarValue::Color(rgb(0.3)))).unwrap();
    let ctx = ctx();
    variables_panel::toggle(&ctx);
    warm(&ed, &ctx);
    // Alias: the second mode's menu lists the other colour variables, not the variable itself.
    tall_click(&ed, &ctx, "var alias 0 1");
    assert!(rect_of(&ctx, "var alias item 0 1 brand/accent").is_some() && rect_of(&ctx, "var alias item 0 1 w").is_none());
    assert!(rect_of(&ctx, "var alias clear 0 1").is_none(), "nothing to clear yet");
    let acts = tall_click(&ed, &ctx, "var alias item 0 1 brand/accent");
    assert_eq!(acts, [Action::VariableEdit(VariableEdit::SetAlias { variable: bg, mode: dark, target: Some(accent) })]);
    assert_eq!(apply(&mut ed, &acts), 1);
    assert_eq!(data(&ed).variable(bg).unwrap().1.values[&dark], VarValue::Color(rgb(0.3)));
    warm(&ed, &ctx);
    // The accent may not follow bg any more (a cycle): its own menu leaves bg out.
    tall_click(&ed, &ctx, "var alias 4 0");
    assert!(rect_of(&ctx, "var alias item 4 0 bg").is_none());
    let acts = tall_click(&ed, &ctx, "var alias 0 1");
    assert!(acts.is_empty());
    let acts = tall_click(&ed, &ctx, "var alias clear 0 1");
    assert_eq!(acts, [Action::VariableEdit(VariableEdit::SetAlias { variable: bg, mode: dark, target: None })]);
    assert_eq!(apply(&mut ed, &acts), 1);
    // Scopes: turning one off from "All" leaves the others of the type on.
    warm(&ed, &ctx);
    tall_click(&ed, &ctx, "var scopes 1");
    let acts = tall_click(&ed, &ctx, "var scope 1 opacity");
    assert_eq!(apply(&mut ed, &acts), 1);
    let scopes = &data(&ed).variable(w).unwrap().1.scopes;
    assert_eq!(scopes.len(), 5);
    assert!(!scopes.contains(&VarScope::Opacity));
    // The bind menus list only variables whose scopes allow the property.
    let gap = ed.create_variable(col, "gap", VarKind::Number, None).unwrap();
    ed.set_variable_scopes(gap, &[VarScope::Spacing]).unwrap();
    ed.select_ids(&[rect], false);
    warm(&ed, &ctx);
    tall_click(&ed, &ctx, "bind w");
    assert!(rect_of(&ctx, "bind item w w").is_some(), "w is not limited");
    assert!(rect_of(&ctx, "bind item w gap").is_none(), "gap is limited to spacing");
}

#[test]
fn variables_with_a_group_prefix_sit_under_a_header_and_a_style_colour_binds() {
    let (mut ed, _, rect, _, col, _) = themed();
    ed.create_variable(col, "brand/accent", VarKind::Color, Some(VarValue::Color(rgb(0.3)))).unwrap();
    let ctx = ctx();
    variables_panel::toggle(&ctx);
    warm(&ed, &ctx);
    let y = |k: &str| rect_of(&ctx, k).unwrap_or_else(|| panic!("{k}")).center().y;
    assert!(y("var name 0") < y("var name 4"), "ungrouped variables come first, the group after");
    // A paint style's colour has a bind menu in the style editor.
    ed.select_ids(&[rect], false);
    let style = ed.create_style(rect, rf_editor::StyleSlot::Fill, "Surface").unwrap();
    warm(&ed, &ctx);
    tall_click(&ed, &ctx, "style Surface edit");
    warm(&ed, &ctx);
    tall_click(&ed, &ctx, "style Surface bind 0");
    let bg = data(&ed).variables[0].variables[0].id;
    assert!(rect_of(&ctx, "style Surface bind item 0 w").is_none(), "colour variables only");
    let acts = tall_click(&ed, &ctx, "style Surface bind item 0 bg");
    assert_eq!(acts, [Action::StyleEdit(crate::ui::styles_panel::StyleEdit::BindColor { style, index: 0, variable: Some(bg) })]);
    assert!(matches!(&acts[0], Action::StyleEdit(e) if e.clone().apply(&mut ed)));
    assert_eq!(data(&ed).style(style).unwrap().bindings.get(&0), Some(&bg));
}
