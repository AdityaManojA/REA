//! Clip content and constraints in Properties; dragging rows in the Layers list.

use super::*;
use rf_model::{Constraint, Constraints, Document, NewNode};

/// Artboard A (with rect "r" then ellipse "e" in front), then artboard B in front.
/// Layers rows: B, A, e, r.
fn doc() -> (Editor, [NodeId; 4]) {
    let mut d = Document::new(1);
    let page = d.first_page();
    let mut add = |parent: NodeId, kind: NodeKind, x: f64| {
        let mut n = NewNode::new(kind, "n", kurbo::Size::new(100.0, 100.0));
        n.transform = kurbo::Affine::translate((x, 0.0));
        n.fills.push(rf_model::Paint::Solid(Color { r: 0.5, g: 0.5, b: 0.5, a: 1.0 }));
        let i = d.children(parent).len();
        d.insert(parent, i, n).unwrap()
    };
    let a = add(page, NodeKind::Frame, 0.0);
    let r = add(a, NodeKind::RoundedRectangle, 10.0);
    let e = add(a, NodeKind::Ellipse, 20.0);
    let b = add(page, NodeKind::Frame, 300.0);
    (Editor::new(d), [a, r, e, b])
}

fn apply(ed: &mut Editor, acts: &[Action]) -> usize {
    acts.iter().filter(|a| matches!(a, Action::Structure(s) if s.apply(ed))).count()
}

#[test]
fn clip_content_checkbox_and_constraint_menus_edit_one_step_each() {
    let (mut ed, [a, r, ..]) = doc();
    let ctx = ctx();
    ed.select_ids(&[a], false);
    let acts = tall_click(&ed, &ctx, "clip content");
    assert_eq!(acts, [Action::Structure(StructureEdit::Clip { id: a, on: false })]);
    assert_eq!(apply(&mut ed, &acts), 1);
    assert!(!ed.doc().get(a).unwrap().clips_content);
    assert!(rect_of(&ctx, "constraint h").is_none(), "an artboard has no constraints");
    // A layer in a frame: its constraints, no clip checkbox.
    ed.select_ids(&[r], false);
    let ctx = self::ctx();
    tall_click(&ed, &ctx, "constraint h");
    let acts = tall_click(&ed, &ctx, "constraint h Left & right");
    let want = Constraints { horizontal: Constraint::Stretch, vertical: Constraint::Min };
    assert_eq!(acts, [Action::Structure(StructureEdit::Constraints { id: r, constraints: want })]);
    assert_eq!(apply(&mut ed, &acts), 1);
    assert!(rect_of(&ctx, "clip content").is_none());
    let ctx = self::ctx();
    tall_click(&ed, &ctx, "constraint v");
    let acts = tall_click(&ed, &ctx, "constraint v Bottom");
    assert_eq!(apply(&mut ed, &acts), 1);
    assert_eq!(ed.doc().get(r).unwrap().constraints, Constraints { horizontal: Constraint::Stretch, vertical: Constraint::Max });
    assert!(ed.undo());
    assert_eq!(ed.doc().get(r).unwrap().constraints, want, "one step each");
    // Frames show a corner radius.
    ed.select_ids(&[a], false);
    assert_eq!(summarize(&ed).unwrap().radius, Value::Same(0.0));
}

/// Presses row `from`, drags in small steps to `to` (logical pixels), releases there.
fn drag_row(ed: &Editor, ctx: &egui::Context, from: usize, to: Pos2) -> Vec<Action> {
    let m = model(ed);
    tall_frame(ctx, &m, vec![]);
    let at = rect_of(ctx, &format!("layer {from}")).expect("row").center();
    let button = |pos, pressed| Event::PointerButton { pos, button: PointerButton::Primary, pressed, modifiers: Default::default() };
    let mut acts = tall_frame(ctx, &m, vec![Event::PointerMoved(at), button(at, true)]);
    for step in 1..=6 {
        acts.extend(tall_frame(ctx, &m, vec![Event::PointerMoved(at + (to - at) * step as f32 / 6.0)]));
    }
    acts.extend(tall_frame(ctx, &m, vec![button(to, false)]));
    acts.retain(|a| *a != Action::EndGesture);
    acts
}

fn row_point(ctx: &egui::Context, i: usize, frac: f32) -> Pos2 {
    let r = rect_of(ctx, &format!("layer {i}")).expect("row");
    Pos2::new(r.center().x, r.top() + r.height() * frac)
}

#[test]
fn dragging_a_row_reorders_or_nests_it_as_one_step() {
    let (mut ed, [a, r, e, b]) = doc();
    let ctx = ctx();
    tall_frame(&ctx, &model(&ed), vec![]);
    // r (row 3) above e (row 2): in front of e.
    let acts = drag_row(&ed, &ctx, 3, row_point(&ctx, 2, 0.2));
    assert_eq!(acts, [Action::Structure(StructureEdit::Move { id: r, parent: a, index: 1 })]);
    assert_eq!(apply(&mut ed, &acts), 1);
    assert_eq!(ed.doc().children(a), [e, r]);
    // Rows are now B, A, r, e: e (row 3) into B (row 0).
    tall_frame(&ctx, &model(&ed), vec![]);
    let acts = drag_row(&ed, &ctx, 3, row_point(&ctx, 0, 0.5));
    assert_eq!(acts, [Action::Structure(StructureEdit::Move { id: e, parent: b, index: 0 })]);
    assert_eq!(apply(&mut ed, &acts), 1);
    assert_eq!(ed.doc().get(e).unwrap().parent, Some(b));
    assert!(ed.undo());
    assert_eq!(ed.doc().children(a), [e, r], "one undo step");
}

#[test]
fn a_row_is_never_dropped_into_itself_and_a_click_still_selects() {
    let (ed, [a, ..]) = doc();
    let ctx = ctx();
    tall_frame(&ctx, &model(&ed), vec![]);
    // A (row 1) next to its own children e (row 2) and r (row 3): nothing.
    assert_eq!(drag_row(&ed, &ctx, 1, row_point(&ctx, 3, 0.2)), []);
    assert_eq!(drag_row(&ed, &ctx, 1, row_point(&ctx, 2, 0.8)), []);
    let acts = click(&ctx, &model(&ed), row_point(&ctx, 1, 0.5));
    assert_eq!(acts, [Action::Select { id: a, add: false }]);
}

/// A page of 400 rectangles: more rows than the list shows.
fn long_list() -> (Editor, Vec<NodeId>) {
    let mut d = Document::new(1);
    let page = d.first_page();
    for k in 0..400 {
        d.insert(page, k, NewNode::new(NodeKind::RoundedRectangle, format!("r{k}"), kurbo::Size::new(10.0, 10.0))).unwrap();
    }
    let order = crate::layers::order(&d, page).into_iter().map(|(id, _)| id).collect();
    (Editor::new(d), order)
}

#[test]
fn a_long_layers_list_builds_only_the_rows_in_view_at_their_places() {
    let (ed, _) = long_list();
    let (ctx, m, size) = (ctx(), model(&ed), egui::vec2(W, H));
    frame(&ctx, &m, size, vec![]);
    let (page0, row0) = (rect_of(&ctx, "page 0").unwrap(), rect_of(&ctx, "layer 0").unwrap());
    let stride = rect_of(&ctx, "layer 1").unwrap().top() - row0.top();
    assert!(rect_of(&ctx, "layer 399").is_none(), "rows out of view are not built");
    // Scrolled to the end, the last row is where the whole list would put it.
    let region = rect_of(&ctx, "pages layers region").unwrap();
    let wheel = Event::MouseWheel { unit: egui::MouseWheelUnit::Point, delta: egui::vec2(0.0, -5000.0), phase: egui::TouchPhase::Move, source: egui::MouseWheelSource::Wheel, modifiers: Default::default() };
    for _ in 0..5 {
        frame(&ctx, &m, size, vec![Event::PointerMoved(region.center()), wheel.clone()]);
    }
    for _ in 0..100 {
        frame(&ctx, &m, size, vec![]);
    }
    let shift = page0.top() - rect_of(&ctx, "page 0").unwrap().top();
    let last = rect_of(&ctx, "layer 399").expect("built once in view");
    assert!((last.top() - (row0.top() - shift + 399.0 * stride)).abs() < 0.5, "{last:?} {row0:?} {shift}");
    assert!((region.bottom() - last.bottom()).abs() < stride, "the list ends at the region's bottom: {last:?} {region:?}");
}

#[test]
fn tab_walks_the_layers_list_past_the_rows_in_view() {
    let (ed, order) = long_list();
    let (ctx, m, size) = (ctx(), model(&ed), egui::vec2(W, H));
    let focus = |ctx: &egui::Context| ctx.data(|d| d.get_temp::<NodeId>(egui::Id::unique("rf-layer-focus")));
    let tab = |shift: bool| Event::Key { key: egui::Key::Tab, physical_key: None, pressed: true, repeat: false, modifiers: egui::Modifiers { shift, ..Default::default() } };
    frame(&ctx, &m, size, vec![]);
    let mut tabs = 0;
    while focus(&ctx).is_none() {
        frame(&ctx, &m, size, vec![tab(false)]);
        tabs += 1;
        assert!(tabs < 500, "Tab never reached the layers list");
    }
    assert_eq!(focus(&ctx), Some(order[0]));
    // Each row takes three: the row, its eye, its lock.
    for (k, id) in order.iter().enumerate().take(61).skip(1) {
        for _ in 0..3 {
            frame(&ctx, &m, size, vec![tab(false)]);
        }
        assert_eq!(focus(&ctx), Some(*id), "row {k}");
    }
    frame(&ctx, &m, size, vec![tab(true)]);
    frame(&ctx, &m, size, vec![]);
    assert_eq!(focus(&ctx), Some(order[59]), "Shift+Tab goes back to the lock of the row before");
}

#[test]
fn a_row_being_renamed_keeps_its_field_when_scrolled_out_of_view() {
    let (ed, order) = long_list();
    let (ctx, m, size) = (ctx(), model(&ed), egui::vec2(W, H));
    frame(&ctx, &m, size, vec![]);
    let at = rect_of(&ctx, "layer 0").unwrap().center();
    let press = |pressed| Event::PointerButton { pos: at, button: PointerButton::Primary, pressed, modifiers: Default::default() };
    for e in [vec![Event::PointerMoved(at), press(true)], vec![press(false)], vec![press(true)], vec![press(false)], vec![], vec![]] {
        frame(&ctx, &m, size, e);
    }
    assert!(ctx.egui_wants_keyboard_input(), "rename field focused");
    let region = rect_of(&ctx, "pages layers region").unwrap();
    let wheel = Event::MouseWheel { unit: egui::MouseWheelUnit::Point, delta: egui::vec2(0.0, -3000.0), phase: egui::TouchPhase::Move, source: egui::MouseWheelSource::Wheel, modifiers: Default::default() };
    let mut acts = frame(&ctx, &m, size, vec![Event::PointerMoved(region.center()), wheel]).0.actions;
    for _ in 0..60 {
        acts.extend(frame(&ctx, &m, size, vec![]).0.actions);
    }
    assert!(rect_of(&ctx, "layer 0").unwrap().bottom() < region.top(), "row 0 scrolled away");
    assert!(ctx.egui_wants_keyboard_input(), "the field keeps the keyboard");
    acts.extend(frame(&ctx, &m, size, vec![Event::Text("x".into())]).0.actions);
    acts.extend(frame(&ctx, &m, size, vec![Event::Key { key: egui::Key::Enter, physical_key: None, pressed: true, repeat: false, modifiers: Default::default() }]).0.actions);
    acts.extend(frame(&ctx, &m, size, vec![]).0.actions);
    let renames: Vec<&Action> = acts.iter().filter(|a| matches!(a, Action::Rename { .. })).collect();
    assert_eq!(renames, [&Action::Rename { id: order[0], name: "x".into() }]);
}
