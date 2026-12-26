//! Components in the panels, driven with simulated input: Layers icons, the Assets list,
//! the instance section, and the shortcuts; edits applied the way the app does.

use super::*;
use rf_model::{ComponentLink, Document, NewNode, OverrideField, Paint};

use super::super::components_panel::ComponentEdit;
use crate::input::{edit_command, KeyIn, Mods};
use crate::palette::PanelAction;

/// A main component "Card" (holding a rectangle) on the page and an instance of it; a
/// second main "Chip".
fn doc() -> (Editor, NodeId, NodeId, NodeId) {
    let mut d = Document::new(1);
    let page = d.first_page();
    let card = d.insert(page, 0, NewNode::new(NodeKind::Frame, "Card", kurbo::Size::new(100.0, 60.0))).unwrap();
    d.insert(card, 0, NewNode::new(NodeKind::RoundedRectangle, "Box", kurbo::Size::new(40.0, 20.0))).unwrap();
    let mut n = NewNode::new(NodeKind::Frame, "Chip", kurbo::Size::new(30.0, 10.0));
    n.transform = kurbo::Affine::translate((0.0, 200.0));
    let chip = d.insert(page, 1, n).unwrap();
    d.insert(chip, 0, NewNode::new(NodeKind::Ellipse, "Dot", kurbo::Size::new(5.0, 5.0))).unwrap();
    d.get_mut(card).unwrap().link = Some(ComponentLink::Main);
    d.get_mut(chip).unwrap().link = Some(ComponentLink::Main);
    let mut ed = Editor::new(d);
    let inst = ed.create_instance(card, kurbo::Point::new(400.0, 100.0)).unwrap();
    (ed, card, chip, inst)
}

fn apply(ed: &mut Editor, acts: &[Action]) -> usize {
    acts.iter().filter(|a| matches!(a, Action::ComponentEdit(e) if e.clone().apply(ed, kurbo::Point::new(500.0, 500.0)).is_ok())).count()
}

#[test]
fn layers_show_component_and_instance_icons() {
    let (ed, card, _, inst) = doc();
    let ctx = ctx();
    for _ in 0..2 {
        tall_frame(&ctx, &model(&ed), vec![]);
    }
    assert!(rect_of(&ctx, &format!("component icon {card:?}")).is_some());
    assert!(rect_of(&ctx, &format!("component icon {inst:?}")).is_some());
    let inner = ed.doc().get(inst).unwrap().children[0];
    assert!(rect_of(&ctx, &format!("component icon {inner:?}")).is_none(), "an instance's layers keep their own icons");
    // The rows carry the link.
    let rows = rows(ed.doc(), ed.current_page());
    assert_eq!(rows.iter().find(|r| r.id == inst).unwrap().link, Some(ComponentLink::Instance { main: card }));
}

#[test]
fn assets_list_inserts_an_instance_at_the_view_centre() {
    let (mut ed, card, chip, _) = doc();
    let ctx = ctx();
    tall_frame(&ctx, &model(&ed), vec![]);
    let acts = tall_click(&ed, &ctx, &format!("asset {chip:?}"));
    assert_eq!(acts, [Action::ComponentEdit(ComponentEdit::Insert { main: chip })]);
    assert_eq!(apply(&mut ed, &acts), 1);
    let new = ed.selection()[0];
    let n = ed.doc().get(new).unwrap();
    assert_eq!(n.link, Some(ComponentLink::Instance { main: chip }));
    assert_eq!(rf_scene::world_bounds(ed.doc(), new).unwrap().center(), kurbo::Point::new(500.0, 500.0));
    assert!(rect_of(&ctx, &format!("asset {card:?}")).is_some());
}

#[test]
fn instance_section_goes_to_main_detaches_resets_and_swaps() {
    let (mut ed, card, chip, inst) = doc();
    ed.select_ids(&[inst], false);
    let ctx = ctx();
    tall_frame(&ctx, &model(&ed), vec![]);
    assert!(rect_of(&ctx, "instance heading").is_some());
    assert_eq!(tall_click(&ed, &ctx, "go to main"), [Action::Panel(PanelAction::FindGo(card))]);
    assert_eq!(tall_click(&ed, &ctx, "detach"), [Action::Edit(EditCmd::Detach)]);
    // Reset is disabled without overrides.
    assert_eq!(tall_click(&ed, &ctx, "reset overrides"), []);
    let inner = ed.doc().get(inst).unwrap().children[0];
    ed.select_ids(&[inner], false);
    ed.set_fills(vec![Paint::Solid(Color { r: 1.0, g: 0.0, b: 0.0, a: 1.0 })]);
    assert_eq!(ed.doc().get(inner).unwrap().overrides, vec![OverrideField::Fills]);
    tall_frame(&ctx, &model(&ed), vec![]);
    assert_eq!(tall_click(&ed, &ctx, "reset overrides"), [Action::Edit(EditCmd::ResetOverrides)]);
    assert!(rect_of(&ctx, "detach").is_some(), "shown for an inner layer, disabled");
    assert_eq!(tall_click(&ed, &ctx, "detach"), []);
    // Swap: open the dropdown, pick Chip.
    ed.select_ids(&[inst], false);
    tall_frame(&ctx, &model(&ed), vec![]);
    assert_eq!(tall_click(&ed, &ctx, "swap"), []);
    let m = model(&ed);
    tall_frame(&ctx, &m, vec![]);
    let popup = egui::Popup::is_any_open(&ctx);
    assert!(popup);
    let at = rect_of(&ctx, &format!("swap to {chip:?}")).unwrap().center();
    let press = |pressed| Event::PointerButton { pos: at, button: PointerButton::Primary, pressed, modifiers: Default::default() };
    let mut found = tall_frame(&ctx, &m, vec![Event::PointerMoved(at), press(true)]);
    found.extend(tall_frame(&ctx, &m, vec![press(false)]));
    found.retain(|a| *a != Action::EndGesture);
    assert_eq!(found, [Action::ComponentEdit(ComponentEdit::Swap { instance: inst, main: chip })]);
    assert_eq!(apply(&mut ed, &found), 1);
    assert_eq!(ed.doc().get(inst).unwrap().link, Some(ComponentLink::Instance { main: chip }));
    // A main component shows its heading only.
    ed.select_ids(&[card], false);
    tall_frame(&ctx, &model(&ed), vec![]);
    tall_frame(&ctx, &model(&ed), vec![]);
}

#[test]
fn shortcuts_and_commands_through_the_input_layer() {
    let m = |ctrl, alt| Mods { ctrl, alt, ..Default::default() };
    assert_eq!(edit_command(KeyIn::Char('k'), m(true, true)), Some(EditCmd::CreateComponent));
    assert_eq!(edit_command(KeyIn::Char('b'), m(true, true)), Some(EditCmd::Detach));
    let (ed, card, _, inst) = doc();
    let mut input = crate::input::Input::new(ed, rf_scene::Viewport { pan: kurbo::Vec2::ZERO, zoom: 1.0 });
    input.editor.select_ids(&[card], false);
    input.run(EditCmd::Detach);
    assert_eq!(input.notice.as_deref(), Some(rf_editor::ComponentError::NotInstance.to_string().as_str()));
    input.editor.select_ids(&[inst], false);
    input.run(EditCmd::GoToMain);
    assert_eq!(input.editor.selection(), [card]);
    input.editor.select_ids(&[inst], false);
    input.run(EditCmd::Detach);
    assert_eq!((input.notice.as_ref(), input.editor.doc().get(inst).unwrap().link), (None, None));
    // Delete inside an instance: refused, the reason shows.
    let i2 = input.editor.create_instance(card, kurbo::Point::new(0.0, 400.0)).unwrap();
    let inner = input.editor.doc().get(i2).unwrap().children[0];
    input.editor.select_ids(&[inner], false);
    input.run(EditCmd::Delete);
    assert!(input.editor.doc().get(inner).is_some());
    assert!(input.editor.take_refusal().is_some_and(|r| r.contains("inside an instance")));
    // Ctrl+Alt+K on a plain frame.
    input.editor.select_ids(&[i2], false);
    input.run(EditCmd::Detach);
    input.run(EditCmd::CreateComponent);
    assert_eq!(input.editor.doc().get(i2).unwrap().link, Some(ComponentLink::Main));
}

#[test]
fn variants_in_a_set_frame_swap_by_property() {
    use super::super::components_panel::{variant_for, variant_props};
    assert_eq!(variant_props("Size=Large, State=Hover"), Some(vec![("Size".into(), "Large".into()), ("State".into(), "Hover".into())]));
    assert_eq!(variant_props("Button"), None);
    assert_eq!(variant_props("Size="), None);
    // A set frame holding four variants of a button.
    let mut d = Document::new(1);
    let page = d.first_page();
    let set = d.insert(page, 0, NewNode::new(NodeKind::Frame, "Button", kurbo::Size::new(400.0, 200.0))).unwrap();
    let mut ids = Vec::new();
    for (i, name) in ["Size=Small, State=Rest", "Size=Small, State=Hover", "Size=Large, State=Rest", "Size=Large, State=Hover"].iter().enumerate() {
        let mut n = NewNode::new(NodeKind::Frame, *name, kurbo::Size::new(50.0, 20.0));
        n.transform = kurbo::Affine::translate((10.0 + 60.0 * i as f64, 10.0));
        let v = d.insert(set, i, n).unwrap();
        d.insert(v, 0, NewNode::new(NodeKind::RoundedRectangle, "Bg", kurbo::Size::new(50.0, 20.0))).unwrap();
        d.get_mut(v).unwrap().link = Some(ComponentLink::Main);
        ids.push(v);
    }
    let mut ed = Editor::new(d);
    let set_list = super::super::components_panel::variants(&ed, ids[0]);
    assert_eq!(set_list.len(), 4);
    let cur = variant_props("Size=Small, State=Rest").unwrap();
    assert_eq!(variant_for(&set_list, &cur, "State", "Hover"), Some(ids[1]));
    assert_eq!(variant_for(&set_list, &cur, "Size", "Large"), Some(ids[2]));
    let inst = ed.create_instance(ids[0], kurbo::Point::new(800.0, 100.0)).unwrap();
    // An override survives the variant change (same structure).
    let bg = ed.doc().get(inst).unwrap().children[0];
    ed.select_ids(&[bg], false);
    ed.set_opacity(0.5);
    ed.select_ids(&[inst], false);
    let ctx = ctx();
    tall_frame(&ctx, &model(&ed), vec![]);
    assert_eq!(tall_click(&ed, &ctx, "variant State"), []);
    let m = model(&ed);
    tall_frame(&ctx, &m, vec![]);
    let at = rect_of(&ctx, "variant State=Hover").unwrap().center();
    let press = |pressed| Event::PointerButton { pos: at, button: PointerButton::Primary, pressed, modifiers: Default::default() };
    let mut acts = tall_frame(&ctx, &m, vec![Event::PointerMoved(at), press(true)]);
    acts.extend(tall_frame(&ctx, &m, vec![press(false)]));
    acts.retain(|a| *a != Action::EndGesture);
    assert_eq!(acts, [Action::ComponentEdit(ComponentEdit::Swap { instance: inst, main: ids[1] })]);
    assert_eq!(apply(&mut ed, &acts), 1);
    assert_eq!(ed.doc().get(inst).unwrap().link, Some(ComponentLink::Instance { main: ids[1] }));
    assert_eq!(ed.doc().get(bg).unwrap().opacity, 0.5);
    // A main outside a set has no variants.
    assert!(super::super::components_panel::variants(&ed, inst).is_empty());
}

#[test]
fn component_properties_in_the_panel_define_bind_and_set_values() {
    use rf_model::{PropDef, PropValue};
    let (mut ed, card, _, inst) = doc();
    let ctx = ctx();
    // A main: add a boolean property.
    ed.select_ids(&[card], false);
    let acts = tall_click(&ed, &ctx, "add Boolean property");
    assert_eq!(acts, [Action::ComponentEdit(ComponentEdit::AddProp { main: card, def: PropDef::new("Property 1", PropValue::Bool(true)), layer: None })]);
    assert_eq!(apply(&mut ed, &acts), 1);
    tall_frame(&ctx, &model(&ed), vec![]);
    assert!(rect_of(&ctx, "property Property 1 default").is_some());
    // A layer of the main: bind its visibility to it.
    let bx = ed.doc().get(card).unwrap().children[0];
    ed.select_ids(&[bx], false);
    tall_frame(&ctx, &model(&ed), vec![]);
    assert_eq!(tall_click(&ed, &ctx, "bind Visible"), []);
    let m = model(&ed);
    tall_frame(&ctx, &m, vec![]);
    let at = rect_of(&ctx, "bind Visible to Property 1").unwrap().center();
    let press = |pressed| Event::PointerButton { pos: at, button: PointerButton::Primary, pressed, modifiers: Default::default() };
    let mut acts = tall_frame(&ctx, &m, vec![Event::PointerMoved(at), press(true)]);
    acts.extend(tall_frame(&ctx, &m, vec![press(false)]));
    acts.retain(|a| *a != Action::EndGesture);
    assert_eq!(acts, [Action::ComponentEdit(ComponentEdit::Bind { layer: bx, name: "Property 1".into(), on: true })]);
    assert_eq!(apply(&mut ed, &acts), 1);
    // The instance: untick it.
    ed.select_ids(&[inst], false);
    let key = format!("value {inst:?} Property 1");
    let acts = tall_click(&ed, &ctx, &key);
    assert_eq!(acts, [Action::ComponentEdit(ComponentEdit::SetValue { instance: inst, name: "Property 1".into(), value: Some(PropValue::Bool(false)) })]);
    assert_eq!(apply(&mut ed, &acts), 1);
    let inner = ed.doc().get(inst).unwrap().children[0];
    assert!(!ed.doc().get(inner).unwrap().visible);
    assert_eq!(tall_click(&ed, &ctx, &format!("{key} reset")).len(), 1);
    // Push to main: disabled without overrides.
    assert_eq!(tall_click(&ed, &ctx, "push to main"), []);
    // Delete the main: Restore main brings it back.
    ed.select_ids(&[card], false);
    ed.delete_selection();
    ed.select_ids(&[inst], false);
    let acts = tall_click(&ed, &ctx, "restore main");
    assert_eq!(acts, [Action::ComponentEdit(ComponentEdit::Restore { instance: inst })]);
    assert_eq!(apply(&mut ed, &acts), 1);
    assert_eq!(ed.doc().get(card).unwrap().link, Some(ComponentLink::Main));
}
