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
