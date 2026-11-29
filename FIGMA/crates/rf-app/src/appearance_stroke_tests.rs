//! Stroke options in the properties panel's model: summary, edits, one undo step each.

use crate::appearance::*;
use crate::props::{PaintEdit, Props, Value};
use kurbo::{Affine, Size};
use rf_editor::Editor;
use rf_model::{ArrowHead, Color, Document, NewNode, NodeId, NodeKind, Paint, Stroke, StrokeAlign, StrokeCap, StrokeSides};

/// Two selected rectangles with one black stroke each (b's is 3 wide and dashed).
fn setup(kind: NodeKind) -> (Editor, NodeId, NodeId) {
    let mut doc = Document::new(1);
    let root = doc.first_page();
    let black = Paint::Solid(Color { r: 0.0, g: 0.0, b: 0.0, a: 1.0 });
    let mut a = NewNode::new(kind, "a", Size::new(20.0, 20.0));
    a.strokes = vec![Stroke::new(black.clone(), 1.0)];
    let a = doc.insert(root, 0, a).unwrap();
    let mut b = NewNode::new(kind, "b", Size::new(20.0, 20.0));
    b.transform = Affine::translate((50.0, 0.0));
    let mut s = Stroke::new(black, 3.0);
    s.dashes = vec![2.0, 2.0];
    b.strokes = vec![s];
    let b = doc.insert(root, 1, b).unwrap();
    let mut ed = Editor::new(doc);
    ed.select_ids(&[a, b], false);
    (ed, a, b)
}

fn item(ed: &Editor) -> Item {
    let List::Items(v) = summarize(ed).unwrap().strokes else { panic!("same count") };
    v[0].clone()
}

fn run(ed: &mut Editor, p: &mut Props, e: ItemEdit, dragging: bool) {
    p.set_paint(ed, PaintEdit::Appearance(AppearanceEdit::Item(ListKind::Stroke, 0, e)), dragging);
}

fn steps(ed: &mut Editor) -> usize {
    let mut n = 0;
    while ed.undo() {
        n += 1;
    }
    for _ in 0..n {
        ed.redo();
    }
    n
}

#[test]
fn options_are_summarised_with_mixed_values() {
    let (ed, ..) = setup(NodeKind::RoundedRectangle);
    let o = item(&ed).stroke.unwrap();
    assert_eq!((o.align, o.cap), (Value::Same(StrokeAlign::Center), Value::Same(StrokeCap::Round)));
    assert_eq!(o.dashes, Value::Mixed);
    let a = summarize(&ed).unwrap();
    assert!(a.per_side && !a.open_paths);
    let (ed, ..) = setup(NodeKind::Line);
    let a = summarize(&ed).unwrap();
    assert!(a.open_paths && !a.per_side);
}

#[test]
fn each_option_edit_is_one_step_and_keeps_the_rest() {
    let (mut ed, a, b) = setup(NodeKind::RoundedRectangle);
    let mut p = Props::default();
    run(&mut ed, &mut p, ItemEdit::Align(StrokeAlign::Inside), false);
    run(&mut ed, &mut p, ItemEdit::Cap(StrokeCap::Butt), false);
    run(&mut ed, &mut p, ItemEdit::Dashes(Dashes::new(&[8.0, 4.0, 2.0, 4.0]).unwrap()), false);
    // A drag on the miter limit is one step.
    for v in [5.0, 6.0, 7.0] {
        run(&mut ed, &mut p, ItemEdit::MiterLimit(v), true);
    }
    p.end(&mut ed);
    assert_eq!(steps(&mut ed), 4);
    for id in [a, b] {
        let s = &ed.doc().get(id).unwrap().strokes[0];
        assert_eq!((s.align, s.cap, s.miter_limit), (StrokeAlign::Inside, StrokeCap::Butt, 7.0));
        assert_eq!(s.dashes, [8.0, 4.0, 2.0, 4.0]);
    }
    assert_eq!(ed.doc().get(b).unwrap().strokes[0].width, 3.0, "widths stay per node");
    // Invalid values change nothing.
    run(&mut ed, &mut p, ItemEdit::Dashes(Dashes::new(&[1.0]).unwrap()), false);
    run(&mut ed, &mut p, ItemEdit::MiterLimit(f64::NAN), false);
    assert_eq!(steps(&mut ed), 4);
}

#[test]
fn per_side_and_arrows() {
    let (mut ed, a, _) = setup(NodeKind::RoundedRectangle);
    let mut p = Props::default();
    run(&mut ed, &mut p, ItemEdit::PerSide(true), false);
    assert_eq!(ed.doc().get(a).unwrap().strokes[0].sides, Some(StrokeSides::all(1.0)));
    run(&mut ed, &mut p, ItemEdit::SideWidth(Side::Left, 6.0), false);
    assert_eq!(ed.doc().get(a).unwrap().strokes[0].sides.unwrap().left, 6.0);
    run(&mut ed, &mut p, ItemEdit::Width(2.0), false);
    assert_eq!(ed.doc().get(a).unwrap().strokes[0].sides, Some(StrokeSides::all(2.0)), "width sets every side");
    run(&mut ed, &mut p, ItemEdit::PerSide(false), false);
    assert_eq!(ed.doc().get(a).unwrap().strokes[0].sides, None);
    let (mut ed, a, _) = setup(NodeKind::Line);
    run(&mut ed, &mut p, ItemEdit::EndArrow(ArrowHead::Triangle), false);
    assert_eq!(ed.doc().get(a).unwrap().strokes[0].end_arrow, ArrowHead::Triangle);
    // Paint edits keep the options.
    run(&mut ed, &mut p, ItemEdit::Opacity(0.5), false);
    assert_eq!(ed.doc().get(a).unwrap().strokes[0].end_arrow, ArrowHead::Triangle);
}
