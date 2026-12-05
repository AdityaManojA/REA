//! Shared styles (wave 4, part 2): commands, write-through, detaching, undo.

use super::*;
use rf_model::{Effect, EffectKind, LineHeight, RunStyle, StyleId, StyleKind, StyleRun, StyleValue, TextStyleValue};

fn solid(r: f32, g: f32, b: f32) -> Paint {
    Paint::Solid(Color { r, g, b, a: 1.0 })
}

fn red() -> Paint {
    solid(1.0, 0.0, 0.0)
}

fn blue() -> Paint {
    solid(0.0, 0.0, 1.0)
}

/// Two rectangles on page 1, one on page 2; the first is red, the others green.
struct Fx {
    ed: Editor,
    a: NodeId,
    b: NodeId,
    on_page_2: NodeId,
    page_1: NodeId,
    page_2: NodeId,
}

fn fixture() -> Fx {
    let mut ed = Editor::new(Document::new(1));
    let page_1 = ed.current_page();
    let a = ed.add_shape(ShapeKind::Rectangle, Rect::new(0.0, 0.0, 40.0, 40.0)).unwrap();
    let b = ed.add_shape(ShapeKind::Rectangle, Rect::new(50.0, 0.0, 90.0, 40.0)).unwrap();
    let page_2 = ed.add_page(Some("Two")).unwrap();
    let on_page_2 = ed.add_shape(ShapeKind::Rectangle, Rect::new(0.0, 0.0, 40.0, 40.0)).unwrap();
    ed.set_current_page(page_1);
    for id in [a, b, on_page_2] {
        ed.doc.get_mut(id).unwrap().fills = vec![solid(0.0, 1.0, 0.0)];
    }
    ed.doc.get_mut(a).unwrap().fills = vec![red()];
    Fx { ed, a, b, on_page_2, page_1, page_2 }
}

fn node(ed: &Editor, id: NodeId) -> &Node {
    ed.doc().get(id).unwrap()
}

fn steps(ed: &Editor) -> usize {
    ed.undo.len()
}

fn fake_measure(ed: &mut Editor) {
    ed.set_text_measure(Arc::new(|p: &TextProps, wrap: Option<f64>| {
        let natural = p.content.chars().count() as f64 * p.font_size;
        Size::new(wrap.unwrap_or(natural), p.font_size * 1.5)
    }));
}

#[test]
fn create_apply_and_edit_updates_every_user_on_every_page_in_one_step() {
    let Fx { mut ed, a, b, on_page_2, page_2, .. } = fixture();
    let s = ed.create_style(a, StyleSlot::Fill, "Brand/Primary").unwrap();
    assert_eq!(node(&ed, a).style_refs.fill, Some(s), "the source is linked");
    assert_eq!(ed.doc().data().style(s).unwrap().name, "Brand/Primary");
    // Apply to a node on this page and one on another page.
    assert_eq!(ed.apply_style(&[b], StyleSlot::Fill, s), Ok(1));
    ed.set_current_page(page_2);
    assert_eq!(ed.apply_style(&[on_page_2], StyleSlot::Fill, s), Ok(1));
    assert_eq!(node(&ed, b).fills, [red()]);
    assert_eq!(node(&ed, on_page_2).fills, [red()]);
    ed.set_current_page(ed.doc().pages()[0]);
    let before = steps(&ed);
    ed.update_style(s, StyleValue::Paint(vec![blue()])).unwrap();
    assert_eq!(steps(&ed), before + 1, "one undo step");
    for id in [a, b, on_page_2] {
        assert_eq!(node(&ed, id).fills, [blue()], "{id:?}");
        assert_eq!(node(&ed, id).style_refs.fill, Some(s));
    }
    assert!(ed.undo());
    for id in [a, b, on_page_2] {
        assert_eq!(node(&ed, id).fills, [red()]);
    }
    assert_eq!(ed.doc().data().style(s).unwrap().value, StyleValue::Paint(vec![red()]));
    assert!(ed.redo());
    assert_eq!(node(&ed, on_page_2).fills, [blue()]);
    // Updating to the same value records nothing.
    let n = steps(&ed);
    ed.update_style(s, StyleValue::Paint(vec![blue()])).unwrap();
    assert_eq!(steps(&ed), n);
}

#[test]
fn delete_clears_references_keeps_values_and_is_one_step() {
    let Fx { mut ed, a, b, on_page_2, .. } = fixture();
    let s = ed.create_style(a, StyleSlot::Fill, "Red").unwrap();
    ed.apply_style(&[b], StyleSlot::Fill, s).unwrap();
    let other = ed.create_style(b, StyleSlot::Stroke, "x");
    assert!(other.is_err(), "b has no stroke");
    ed.doc.get_mut(on_page_2).unwrap().style_refs.fill = None;
    let before = steps(&ed);
    ed.delete_style(s).unwrap();
    assert_eq!(steps(&ed), before + 1);
    assert!(ed.doc().data().styles.is_empty());
    for id in [a, b] {
        assert_eq!(node(&ed, id).fills, [red()], "values stay");
        assert!(node(&ed, id).style_refs.is_empty());
    }
    assert!(ed.undo());
    assert_eq!(node(&ed, a).style_refs.fill, Some(s));
    assert_eq!(node(&ed, b).style_refs.fill, Some(s));
    assert!(ed.doc().data().style(s).is_some());
    assert!(ed.redo());
    assert!(ed.doc().data().styles.is_empty());
    assert_eq!(ed.delete_style(s), Err(StyleError::UnknownStyle));
}

#[test]
fn a_manual_edit_detaches_only_the_edited_property() {
    let Fx { mut ed, a, b, .. } = fixture();
    let s = ed.create_style(a, StyleSlot::Fill, "Red").unwrap();
    ed.apply_style(&[b], StyleSlot::Fill, s).unwrap();
    // A stroke is a different property: a style on the fill survives adding one.
    ed.select_ids(&[b], false);
    ed.set_stroke(Some(Stroke::new(blue(), 3.0)));
    assert_eq!(node(&ed, b).style_refs.fill, Some(s));
    ed.set_fill(Color { r: 0.0, g: 0.0, b: 1.0, a: 1.0 });
    assert!(node(&ed, b).style_refs.is_empty(), "detached");
    assert_eq!(node(&ed, b).fills, [blue()], "the edit stands");
    assert_eq!(node(&ed, a).style_refs.fill, Some(s), "other users keep it");
    // One undo reverts the edit and the detach together.
    assert!(ed.undo());
    assert_eq!(node(&ed, b).fills, [red()]);
    assert_eq!(node(&ed, b).style_refs.fill, Some(s));
    assert!(ed.redo());
    assert!(node(&ed, b).style_refs.is_empty());
    // Editing the style no longer reaches the detached node.
    ed.update_style(s, StyleValue::Paint(vec![solid(0.5, 0.5, 0.5)])).unwrap();
    assert_eq!(node(&ed, b).fills, [blue()]);
    assert_eq!(node(&ed, a).fills, [solid(0.5, 0.5, 0.5)]);
}

#[test]
fn a_drag_session_detaches_once_and_redoes_to_the_final_value() {
    let Fx { mut ed, a, b, .. } = fixture();
    let s = ed.create_style(a, StyleSlot::Fill, "Red").unwrap();
    ed.apply_style(&[b], StyleSlot::Fill, s).unwrap();
    ed.select_ids(&[b], false);
    let before = steps(&ed);
    ed.begin_paint_edit();
    for g in [0.2, 0.5, 0.9] {
        ed.set_fill(Color { r: 0.0, g, b: 0.0, a: 1.0 });
    }
    ed.end_paint_edit();
    assert_eq!(steps(&ed), before + 1);
    assert!(node(&ed, b).style_refs.is_empty());
    assert!(ed.undo());
    assert_eq!((node(&ed, b).fills.clone(), node(&ed, b).style_refs.fill), (vec![red()], Some(s)));
    assert!(ed.redo());
    assert_eq!(node(&ed, b).fills, [solid(0.0, 0.9, 0.0)], "not the first frame's value");
    assert!(node(&ed, b).style_refs.is_empty());
}

#[test]
fn stroke_styles_set_paints_and_keep_widths_and_options() {
    let Fx { mut ed, a, b, .. } = fixture();
    ed.select_ids(&[a, b], false);
    ed.set_stroke(Some(Stroke::new(red(), 2.0)));
    ed.select_ids(&[b], false);
    ed.edit_stroke(|s| s.map(|s| Stroke { width: 7.0, dashes: vec![2.0, 2.0], ..s.clone() }));
    let s = ed.create_style(a, StyleSlot::Stroke, "Red line").unwrap();
    assert_eq!(ed.doc().data().style(s).unwrap().value, StyleValue::Paint(vec![red()]));
    ed.update_style(s, StyleValue::Paint(vec![blue()])).unwrap();
    assert_eq!(node(&ed, a).strokes[0].paint, blue());
    ed.apply_style(&[b], StyleSlot::Stroke, s).unwrap();
    let st = &node(&ed, b).strokes[0];
    assert_eq!((st.paint.clone(), st.width, st.dashes.clone()), (blue(), 7.0, vec![2.0, 2.0]));
    // A width edit is not an edit of the paints.
    ed.edit_stroke(|s| s.map(|s| Stroke { width: 1.0, ..s.clone() }));
    assert_eq!(node(&ed, b).style_refs.stroke, Some(s));
    // A paint edit detaches only the stroke reference.
    ed.edit_stroke(|s| s.map(|s| Stroke { paint: red(), ..s.clone() }));
    assert_eq!(node(&ed, b).style_refs.stroke, None);
}

#[test]
fn effect_styles_apply_and_follow_the_style() {
    let Fx { mut ed, a, b, .. } = fixture();
    ed.select_ids(&[a], false);
    ed.set_effects(vec![Effect::new(EffectKind::DropShadow)]);
    let s = ed.create_style(a, StyleSlot::Effect, "Shadow/Card").unwrap();
    ed.apply_style(&[b], StyleSlot::Effect, s).unwrap();
    assert_eq!(node(&ed, b).effects, node(&ed, a).effects);
    let blur = vec![Effect::new(EffectKind::LayerBlur)];
    ed.update_style(s, StyleValue::Effect(blur.clone())).unwrap();
    assert_eq!(node(&ed, a).effects, blur);
    assert_eq!(node(&ed, b).effects, blur);
    ed.select_ids(&[b], false);
    ed.set_effects(Vec::new());
    assert_eq!(node(&ed, b).style_refs.effect, None);
    assert_eq!(node(&ed, a).style_refs.effect, Some(s));
}

fn text(ed: &mut Editor, x: f64, content: &str, size: f64) -> NodeId {
    let props = TextProps::new(content, size);
    let b = ed.measure_text(&props, None).unwrap();
    ed.add_text(kurbo::Point::new(x, 100.0), props, b).unwrap()
}

#[test]
fn text_styles_write_through_remeasure_and_survive_partial_run_edits() {
    let Fx { mut ed, a, .. } = fixture();
    fake_measure(&mut ed);
    let t1 = text(&mut ed, 0.0, "Hello", 10.0);
    let t2 = text(&mut ed, 200.0, "World!", 30.0);
    let props = |ed: &Editor, id| match &node(ed, id).props {
        NodeProps::Text(p) => p.clone(),
        _ => unreachable!(),
    };
    assert_eq!(ed.create_style(a, StyleSlot::Text, "x"), Err(StyleError::NotApplicable(StyleSlot::Text)), "a rectangle has no text style");
    let s = ed.create_style(t1, StyleSlot::Text, "Type/Body").unwrap();
    assert_eq!(ed.apply_style(&[t2, a], StyleSlot::Text, s), Ok(1), "the rectangle is skipped");
    assert_eq!(props(&ed, t2).font_size, 10.0);
    assert_eq!(node(&ed, t2).size, Size::new(60.0, 15.0), "auto width re-measured");
    // Editing the style changes both texts, including size and paragraph settings.
    let mut v = TextStyleValue::from_text(&props(&ed, t1));
    v.chars.font_size = Some(20.0);
    v.chars.weight = Some(700);
    v.line_height = Some(LineHeight::Percent(150.0));
    ed.update_style(s, StyleValue::Text(v.clone())).unwrap();
    for id in [t1, t2] {
        let p = props(&ed, id);
        assert_eq!((p.font_size, p.weight, p.line_height), (20.0, 700, LineHeight::Percent(150.0)));
    }
    assert_eq!(node(&ed, t2).size, Size::new(120.0, 30.0));
    // A partial-run edit does not detach and leaves the node's own values.
    let mut p = props(&ed, t2);
    assert!(p.apply_style(0..2, &rf_model::StyleEdit::FontSize(40.0)));
    assert!(ed.set_text(t2, p, Size::new(120.0, 30.0)));
    assert_eq!(node(&ed, t2).style_refs.text, Some(s));
    // Applying a style drops the runs' overrides of what the style sets.
    ed.apply_style(&[t2], StyleSlot::Text, s).unwrap();
    assert!(props(&ed, t2).runs.is_empty());
    // A whole-text edit detaches.
    let mut p = props(&ed, t2);
    p.font_size = 33.0;
    assert!(ed.set_text(t2, p, Size::new(120.0, 30.0)));
    assert_eq!(node(&ed, t2).style_refs.text, None);
    assert_eq!(node(&ed, t1).style_refs.text, Some(s));
    // Runs with their own weight keep it where the style does not set it.
    let mut p = props(&ed, t1);
    p.runs = vec![StyleRun { start: 0, end: 2, style: RunStyle { italic: Some(true), ..Default::default() } }];
    assert!(ed.set_text(t1, p, Size::new(100.0, 30.0)));
    assert_eq!(props(&ed, t1).runs.len(), 1, "set");
    let mut v = TextStyleValue::default();
    v.chars.font_size = Some(12.0);
    v.paragraph_spacing = Some(4.0);
    let partial = ed.create_style(t1, StyleSlot::Text, "Partial").unwrap();
    ed.update_style(partial, StyleValue::Text(v)).unwrap();
    assert_eq!(props(&ed, t1).runs.len(), 1, "italic run kept");
    assert_eq!(props(&ed, t1).font_size, 12.0);
}

#[test]
fn detach_keeps_values_and_names_and_errors_are_reported() {
    let Fx { mut ed, a, b, .. } = fixture();
    let s = ed.create_style(a, StyleSlot::Fill, "  Padded  ").unwrap();
    assert_eq!(ed.doc().data().style(s).unwrap().name, "Padded");
    ed.apply_style(&[b], StyleSlot::Fill, s).unwrap();
    let before = steps(&ed);
    assert_eq!(ed.detach_style(&[a, b], StyleSlot::Fill), 2);
    assert_eq!(steps(&ed), before + 1);
    assert!(node(&ed, a).style_refs.is_empty() && node(&ed, b).fills == [red()]);
    assert_eq!(ed.detach_style(&[a, b], StyleSlot::Fill), 0);
    assert_eq!(steps(&ed), before + 1, "nothing to detach, no step");
    assert!(ed.undo());
    assert_eq!(node(&ed, a).style_refs.fill, Some(s));
    // Rename.
    ed.rename_style(s, "Brand/Accent").unwrap();
    assert_eq!(ed.doc().data().style(s).unwrap().name, "Brand/Accent");
    assert!(ed.undo());
    assert_eq!(ed.doc().data().style(s).unwrap().name, "Padded");
    assert_eq!(ed.rename_style(s, "  "), Err(StyleError::BadName));
    assert_eq!(ed.rename_style(s, &"n".repeat(201)), Err(StyleError::BadName));
    assert_eq!(ed.create_style(a, StyleSlot::Fill, ""), Err(StyleError::BadName));
    // Kinds must match.
    assert_eq!(ed.apply_style(&[b], StyleSlot::Effect, s), Err(StyleError::WrongKind { expected: StyleKind::Effect, found: StyleKind::Paint }));
    assert!(matches!(ed.update_style(s, StyleValue::Effect(vec![Effect::new(EffectKind::DropShadow)])), Err(StyleError::WrongKind { .. })));
    assert_eq!(ed.update_style(s, StyleValue::Paint(Vec::new())), Err(StyleError::NothingToStyle(StyleSlot::Fill)));
    let ghost = StyleId(NodeId { session: 1, seq: 9999 });
    assert_eq!(ed.apply_style(&[b], StyleSlot::Fill, ghost), Err(StyleError::UnknownStyle));
    // A node with no fills has nothing to make a style of.
    ed.select_ids(&[b], false);
    ed.set_fills(Vec::new());
    assert_eq!(ed.create_style(b, StyleSlot::Fill, "none"), Err(StyleError::NothingToStyle(StyleSlot::Fill)));
    // Pages and the root take no styles.
    let page = ed.current_page();
    assert_eq!(ed.apply_style(&[page], StyleSlot::Fill, s), Err(StyleError::NotApplicable(StyleSlot::Fill)));
}

#[test]
fn the_limit_on_styles_is_enforced() {
    let Fx { mut ed, a, .. } = fixture();
    for i in 0..rf_model::MAX_STYLES {
        let id = StyleId(ed.doc.alloc_id());
        ed.doc.data_mut().styles.insert(id, rf_model::Style { id, name: format!("s{i}"), value: StyleValue::Paint(vec![red()]), bindings: Default::default() });
    }
    assert_eq!(ed.create_style(a, StyleSlot::Fill, "one too many"), Err(StyleError::TooMany));
}

#[test]
fn style_commands_are_refused_while_busy() {
    let Fx { mut ed, a, b, .. } = fixture();
    let s = ed.create_style(a, StyleSlot::Fill, "Red").unwrap();
    ed.select_ids(&[b], false);
    ed.begin_move();
    assert_eq!(ed.apply_style(&[b], StyleSlot::Fill, s), Err(StyleError::Busy));
    assert_eq!(ed.update_style(s, StyleValue::Paint(vec![blue()])), Err(StyleError::Busy));
    assert_eq!(ed.delete_style(s), Err(StyleError::Busy));
    assert_eq!(ed.detach_style(&[a], StyleSlot::Fill), 0);
    ed.cancel_drag();
}

#[test]
fn copy_paste_carries_imports_and_drops_style_references() {
    let Fx { mut ed, a, .. } = fixture();
    let s = ed.create_style(a, StyleSlot::Fill, "Red").unwrap();
    ed.select_ids(&[a], false);
    let clip = ed.copy_selection().unwrap();
    assert_eq!(clip.data().styles.keys().copied().collect::<Vec<_>>(), [s]);
    // Same document: the reference is kept, no style added.
    let pasted = ed.paste(&clip, Vec2::new(0.0, 100.0));
    assert_eq!(node(&ed, pasted[0]).style_refs.fill, Some(s));
    assert_eq!(ed.doc().data().styles.len(), 1);
    // Another document: the style is imported with a fresh id and works there.
    let mut other = Editor::new(Document::new(2));
    let pasted = other.paste(&clip, Vec2::ZERO);
    let imported = node(&other, pasted[0]).style_refs.fill.expect("imported");
    assert_eq!(other.doc().data().style(imported).unwrap().name, "Red");
    other.update_style(imported, StyleValue::Paint(vec![blue()])).unwrap();
    assert_eq!(node(&other, pasted[0]).fills, [blue()]);
    // A clipboard that lacks the style drops the reference and keeps the values.
    let mut bare = clip.clone();
    bare.data_mut().styles.clear();
    let mut third = Editor::new(Document::new(3));
    let pasted = third.paste(&bare, Vec2::ZERO);
    assert!(node(&third, pasted[0]).style_refs.is_empty());
    assert_eq!(node(&third, pasted[0]).fills, [red()]);
    // Duplicating keeps the link, and the copy follows later edits.
    ed.select_ids(&[a], false);
    ed.duplicate_selection();
    let copy = ed.selection()[0];
    ed.update_style(s, StyleValue::Paint(vec![blue()])).unwrap();
    assert_eq!(node(&ed, copy).fills, [blue()]);
}

#[test]
fn settle_never_runs_on_undo_and_pages_are_untouched() {
    let Fx { mut ed, a, page_1, page_2, .. } = fixture();
    let s = ed.create_style(a, StyleSlot::Fill, "Red").unwrap();
    ed.update_style(s, StyleValue::Paint(vec![blue()])).unwrap();
    for p in [page_1, page_2] {
        assert!(node(&ed, p).style_refs.is_empty());
    }
    assert!(ed.undo() && ed.undo());
    assert!(ed.doc().data().styles.is_empty());
    assert!(node(&ed, a).style_refs.is_empty());
    assert_eq!(node(&ed, a).fills, [red()]);
}

#[test]
fn add_style_makes_a_free_standing_style_in_one_step() {
    let Fx { mut ed, a, .. } = fixture();
    let before = steps(&ed);
    let s = ed.add_style("Palette/Blue", StyleValue::Paint(vec![blue()])).unwrap();
    assert_eq!(steps(&ed), before + 1);
    assert!(node(&ed, a).style_refs.is_empty(), "linked to nothing");
    assert_eq!(ed.apply_style(&[a], StyleSlot::Fill, s), Ok(1));
    assert_eq!(node(&ed, a).fills, [blue()]);
    assert_eq!(ed.add_style("", StyleValue::Paint(vec![blue()])), Err(StyleError::BadName));
    assert_eq!(ed.add_style("x", StyleValue::Effect(Vec::new())), Err(StyleError::NothingToStyle(StyleSlot::Effect)));
    assert!(ed.undo() && ed.undo());
    assert!(ed.doc().data().styles.is_empty());
}

#[test]
fn layout_grid_styles_follow_the_style_detach_on_manual_edit_and_are_one_step() {
    use rf_model::{GridKind, LayoutGrid};
    let mut ed = Editor::new(Document::new(1));
    let a = ed.add_frame(Rect::new(0.0, 0.0, 200.0, 100.0)).unwrap();
    let b = ed.add_frame(Rect::new(300.0, 0.0, 500.0, 100.0)).unwrap();
    let r = ed.add_shape(ShapeKind::Rectangle, Rect::new(600.0, 0.0, 640.0, 40.0)).unwrap();
    let cols = vec![LayoutGrid::tracks_of(GridKind::Columns)];
    assert!(matches!(ed.create_style(a, StyleSlot::Grid, "Grids/Twelve"), Err(StyleError::NothingToStyle(_))), "no grids yet");
    assert!(ed.set_layout_grids(a, cols.clone()));
    let s = ed.create_style(a, StyleSlot::Grid, "Grids/Twelve").unwrap();
    assert_eq!(node(&ed, a).style_refs.grid, Some(s));
    assert_eq!(ed.doc().data().style(s).unwrap().value, StyleValue::Grid(cols.clone()));
    assert_eq!(ed.apply_style(&[b, r], StyleSlot::Grid, s), Ok(1), "frames only");
    assert_eq!(node(&ed, b).layout_grids, cols);
    assert_eq!(ed.apply_style(&[b], StyleSlot::Fill, s), Err(StyleError::WrongKind { expected: StyleKind::Paint, found: StyleKind::Grid }));
    assert_eq!(ed.update_style(s, StyleValue::Grid(Vec::new())), Err(StyleError::NothingToStyle(StyleSlot::Grid)), "a grid style needs a grid");
    // Editing the style updates every user in one undo step.
    let rows = vec![LayoutGrid { count: Some(3), ..LayoutGrid::tracks_of(GridKind::Rows) }, LayoutGrid::default()];
    let before = steps(&ed);
    ed.update_style(s, StyleValue::Grid(rows.clone())).unwrap();
    assert_eq!(steps(&ed), before + 1);
    assert_eq!((node(&ed, a).layout_grids.clone(), node(&ed, b).layout_grids.clone()), (rows.clone(), rows.clone()));
    assert!(ed.undo());
    assert_eq!((node(&ed, a).layout_grids.clone(), node(&ed, b).layout_grids.clone()), (cols.clone(), cols.clone()));
    assert!(ed.redo());
    // A manual edit detaches that frame only.
    assert!(ed.set_layout_grids(b, vec![LayoutGrid::default()]));
    assert_eq!(node(&ed, b).style_refs.grid, None);
    assert_eq!(node(&ed, a).style_refs.grid, Some(s));
    assert!(ed.undo());
    assert_eq!(node(&ed, b).style_refs.grid, Some(s), "undo restores the link with the grids");
    // Deleting the style keeps the grids.
    ed.delete_style(s).unwrap();
    assert_eq!(node(&ed, a).layout_grids, rows);
    assert!(node(&ed, a).style_refs.is_empty());
}
