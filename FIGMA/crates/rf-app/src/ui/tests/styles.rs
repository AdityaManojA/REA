use super::*;
use rf_editor::StyleSlot;
use rf_model::{Color, NodeProps, Paint, StyleValue};

/// Applies the style actions of `acts` as the app does; returns how many changed something.
fn apply_styles_ui(ed: &mut Editor, acts: &[Action]) -> usize {
    acts.iter()
        .filter_map(|a| match a {
            Action::StyleEdit(e) => Some(e.clone().apply(ed)),
            _ => None,
        })
        .filter(|changed| *changed)
        .count()
}

fn style_acts(acts: &[Action]) -> Vec<StyleEdit> {
    acts.iter().filter_map(|a| if let Action::StyleEdit(e) = a { Some(e.clone()) } else { None }).collect()
}

fn style_named(ed: &Editor, name: &str) -> rf_model::Style {
    ed.doc().data().styles.values().find(|s| s.name == name).unwrap_or_else(|| panic!("no style {name}")).clone()
}

fn y_of(ctx: &egui::Context, key: &str) -> f32 {
    rect_of(ctx, key).unwrap_or_else(|| panic!("no widget {key}")).center().y
}

#[test]
fn the_plus_menu_makes_styles_from_the_selection_one_step_each() {
    let (mut ed, id) = with_rect();
    let ctx = ctx();
    tall_click(&ed, &ctx, "styles add");
    // All four entries are listed; the ones with nothing to take from the layer are disabled.
    assert!(rect_of(&ctx, "styles add fill").is_some() && rect_of(&ctx, "styles add text").is_some());
    let acts = tall_click(&ed, &ctx, "styles add fill");
    assert_eq!(style_acts(&acts), [StyleEdit::Create { slot: StyleSlot::Fill, name: None }]);
    let before = undo_depth(&mut ed);
    ed.select_ids(&[id], false);
    assert_eq!(apply_styles_ui(&mut ed, &acts), 1);
    ed.select_ids(&[id], false);
    let s = style_named(&ed, "Fill style 1");
    assert_eq!(ed.doc().get(id).unwrap().style_refs.fill, Some(s.id));
    assert_eq!(undo_depth(&mut ed), before + 1);
    ed.select_ids(&[id], false);
    // Creating another numbers it on.
    assert!(StyleEdit::Create { slot: StyleSlot::Fill, name: None }.apply(&mut ed));
    style_named(&ed, "Fill style 2");
    // Nothing to make a text or effect style of: the menu items are disabled and do nothing.
    assert!(!StyleEdit::Create { slot: StyleSlot::Text, name: None }.apply(&mut ed));
    assert!(!StyleEdit::Create { slot: StyleSlot::Effect, name: None }.apply(&mut ed));
}

#[test]
fn the_picker_beside_fill_applies_and_detaches() {
    let (mut ed, id) = with_rect();
    let red = Paint::Solid(Color { r: 1.0, g: 0.0, b: 0.0, a: 1.0 });
    ed.select_ids(&[id], false);
    ed.set_fills(vec![red.clone()]);
    assert!(StyleEdit::Create { slot: StyleSlot::Fill, name: Some("Brand/Red".into()) }.apply(&mut ed));
    let sid = style_named(&ed, "Brand/Red").id;
    // Another rectangle on the same page with a different fill.
    let other = rows(ed.doc(), ed.current_page()).into_iter().map(|r| r.id).find(|i| *i != id && ed.doc().get(*i).is_some_and(|n| n.kind == NodeKind::RoundedRectangle)).unwrap();
    ed.select_ids(&[other], false);
    let ctx = ctx();
    tall_frame(&ctx, &model(&ed), vec![]);
    assert!(rect_of(&ctx, "fill style").is_some() && rect_of(&ctx, "stroke style").is_some() && rect_of(&ctx, "effect style").is_some());
    assert!(rect_of(&ctx, "text style").is_none(), "a rectangle has no text style");
    tall_click(&ed, &ctx, "fill style");
    assert!(rect_of(&ctx, "fill style item Brand/Red").is_some());
    let acts = tall_click(&ed, &ctx, "fill style item Brand/Red");
    assert_eq!(style_acts(&acts), [StyleEdit::Apply { slot: StyleSlot::Fill, style: sid }]);
    assert_eq!(apply_styles_ui(&mut ed, &acts), 1);
    ed.select_ids(&[other], false);
    assert_eq!(ed.doc().get(other).unwrap().fills, [red]);
    // Applied: the menu offers Detach.
    tall_click(&ed, &ctx, "fill style");
    assert!(rect_of(&ctx, "fill style item Brand/Red").is_some());
    // A stroke style cannot be picked from the paint list of the effects: only paint styles show.
    tall_click(&ed, &ctx, "effect style");
    assert!(rect_of(&ctx, "effect style item Brand/Red").is_none(), "other kinds are not offered");
    // Detach through the section's own button.
    let acts = tall_click(&ed, &ctx, "styles detach all");
    assert_eq!(style_acts(&acts), [StyleEdit::DetachAll]);
    assert_eq!(apply_styles_ui(&mut ed, &acts), 1);
    assert!(ed.doc().get(other).unwrap().style_refs.is_empty());
}

#[test]
fn the_text_picker_appears_for_text() {
    let (mut ed, t) = with_text();
    let ctx = ctx();
    tall_frame(&ctx, &model(&ed), vec![]);
    assert!(rect_of(&ctx, "text style").is_some());
    ed.commit_text_edit();
    assert!(StyleEdit::Create { slot: StyleSlot::Text, name: Some("Type/Body".into()) }.apply(&mut ed));
    ed.select_ids(&[t], false);
    tall_frame(&ctx, &model(&ed), vec![]);
    let acts = tall_click(&ed, &ctx, "text style");
    assert!(style_acts(&acts).is_empty(), "opening the menu changes nothing");
    assert!(rect_of(&ctx, "text style item Type/Body").is_some());
}

#[test]
fn the_list_groups_by_slash_and_each_row_edits_renames_and_deletes() {
    let (mut ed, id) = with_rect();
    ed.select_ids(&[id], false);
    for name in ["Plain", "Brand/Secondary", "Brand/Primary"] {
        assert!(ed.create_style(id, StyleSlot::Fill, name).is_ok());
    }
    let ctx = ctx();
    tall_frame(&ctx, &model(&ed), vec![]);
    let (plain, primary, secondary) = (y_of(&ctx, "style Plain edit"), y_of(&ctx, "style Brand/Primary edit"), y_of(&ctx, "style Brand/Secondary edit"));
    assert!(plain < primary && primary < secondary, "ungrouped first, then the group sorted: {plain} {primary} {secondary}");
    // Apply buttons.
    let acts = tall_click(&ed, &ctx, "style Plain apply stroke");
    assert_eq!(style_acts(&acts), [StyleEdit::Apply { slot: StyleSlot::Stroke, style: style_named(&ed, "Plain").id }]);
    // Edit opens the editor with name, colour, update and delete.
    tall_click(&ed, &ctx, "style Plain edit");
    tall_frame(&ctx, &model(&ed), vec![]);
    for k in ["name", "colour 0", "update", "delete"] {
        assert!(rect_of(&ctx, &format!("style Plain {k}")).is_some(), "{k}");
    }
    // Rename: type a new name and leave the field.
    let at = rect_of(&ctx, "style Plain name").unwrap().center();
    let press = |pressed| Event::PointerButton { pos: at, button: PointerButton::Primary, pressed, modifiers: Default::default() };
    let m = model(&ed);
    tall_frame(&ctx, &m, vec![Event::PointerMoved(at), press(true)]);
    tall_frame(&ctx, &m, vec![press(false)]);
    let sel_all = Event::Key { key: egui::Key::A, physical_key: None, pressed: true, repeat: false, modifiers: egui::Modifiers::COMMAND };
    tall_frame(&ctx, &m, vec![sel_all]);
    tall_frame(&ctx, &m, vec![Event::Text("Plain 2".into())]);
    let mut acts = tall_frame(&ctx, &m, vec![key(egui::Key::Enter)]);
    acts.extend(tall_frame(&ctx, &m, vec![]));
    let sid = style_named(&ed, "Plain").id;
    assert!(style_acts(&acts).contains(&StyleEdit::Rename { style: sid, name: "Plain 2".into() }), "{acts:?}");
    assert_eq!(apply_styles_ui(&mut ed, &acts), 1);
    style_named(&ed, "Plain 2");
    // Update from selection after the layer's fill changed.
    ed.select_ids(&[id], false);
    ed.set_fill(Color { r: 0.0, g: 0.0, b: 1.0, a: 1.0 });
    let acts = tall_click(&ed, &ctx, "style Plain 2 update");
    assert_eq!(style_acts(&acts), [StyleEdit::UpdateFromSelection(sid)]);
    assert_eq!(apply_styles_ui(&mut ed, &acts), 1);
    assert_eq!(style_named(&ed, "Plain 2").value, StyleValue::Paint(vec![Paint::Solid(Color { r: 0.0, g: 0.0, b: 1.0, a: 1.0 })]));
    // Delete.
    ed.select_ids(&[id], false);
    let acts = tall_click(&ed, &ctx, "style Plain 2 delete");
    assert_eq!(style_acts(&acts), [StyleEdit::Delete(sid)]);
    assert_eq!(apply_styles_ui(&mut ed, &acts), 1);
    assert!(ed.doc().data().style(sid).is_none());
    assert_eq!(ed.doc().data().styles.len(), 2);
}

#[test]
fn a_text_style_size_drag_commits_one_edit() {
    let (mut ed, t) = with_text();
    ed.commit_text_edit();
    ed.select_ids(&[t], false);
    assert!(ed.create_style(t, StyleSlot::Text, "Type/Body").is_ok());
    let sid = style_named(&ed, "Type/Body").id;
    // Nothing selected keeps the properties short, so the list is in view.
    ed.clear_selection();
    let ctx = ctx();
    tall_frame(&ctx, &model(&ed), vec![]);
    assert!(rect_of(&ctx, "style Type/Body size").is_none(), "the editor is closed until Edit is clicked");
    tall_click(&ed, &ctx, "style Type/Body edit");
    tall_frame(&ctx, &model(&ed), vec![]);
    let acts = tall_drag(&ed, &ctx, "style Type/Body size", 30.0);
    let edits = style_acts(&acts);
    assert_eq!(edits.len(), 1, "committed once, when the drag ends: {edits:?}");
    let StyleEdit::SetValue { style, value: StyleValue::Text(v) } = &edits[0] else { panic!("{edits:?}") };
    assert_eq!(*style, sid);
    assert!(v.chars.font_size.unwrap() > 24.0);
    assert_eq!(apply_styles_ui(&mut ed, &acts), 1);
    let NodeProps::Text(p) = &ed.doc().get(t).unwrap().props else { panic!() };
    assert_eq!(Some(p.font_size), v.chars.font_size, "the text follows its style");
}

#[test]
fn palette_commands_make_and_detach_styles() {
    let (mut ed, id) = with_rect();
    let cmds = crate::palette::commands();
    let find = |cid: &str| cmds.iter().find(|c| c.id == cid).unwrap_or_else(|| panic!("{cid}"));
    for cid in ["style.create_fill", "style.create_stroke", "style.create_text", "style.create_effect", "style.detach"] {
        assert!(find(cid).when.holds(&ed), "{cid} needs a selection");
    }
    assert!(!find("style.detach").when.holds(&Editor::new(demo_document())));
    let Action::StyleEdit(create) = find("style.create_fill").action.clone() else { panic!() };
    ed.select_ids(&[id], false);
    assert!(create.apply(&mut ed));
    assert!(ed.doc().get(id).unwrap().style_refs.fill.is_some());
    let Action::StyleEdit(detach) = find("style.detach").action.clone() else { panic!() };
    assert!(detach.apply(&mut ed));
    assert!(ed.doc().get(id).unwrap().style_refs.is_empty());
    assert_eq!(ed.doc().data().styles.len(), 1, "detaching keeps the style");
}
