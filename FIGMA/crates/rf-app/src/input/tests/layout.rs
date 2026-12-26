//! Auto layout on the canvas: Shift+A, reordering by dragging with the insertion line, and
//! Ctrl-dropping a layer as absolute.

use super::*;
use rf_model::AutoLayout;

/// An artboard (0,0 400×400) laid out as a row (gap 10) holding squares p (50) and q (30).
fn row() -> (Input, [NodeId; 3]) {
    let mut doc = Document::new(1);
    let page = doc.first_page();
    let mut add = |parent: NodeId, x: f64, w: f64| {
        let kind = if parent == page { NodeKind::Frame } else { NodeKind::RoundedRectangle };
        let mut n = NewNode::new(kind, "n", Size::new(w, w));
        n.transform = Affine::translate((x, 0.0));
        n.fills.push(Paint::Solid(Color { r: 0.5, g: 0.5, b: 0.5, a: 1.0 }));
        let i = doc.children(parent).len();
        doc.insert(parent, i, n).unwrap()
    };
    let a = add(page, 0.0, 400.0);
    let p = add(a, 0.0, 50.0);
    let q = add(a, 200.0, 30.0);
    let mut ed = Editor::new(doc);
    assert!(ed.set_layout(a, Some(AutoLayout { gap: 10.0, ..Default::default() })));
    let mut i = Input::new(ed, Viewport { pan: Vec2::ZERO, zoom: 1.0 });
    i.opts.snap_objects = false;
    i.opts.snap_pixels = false;
    (i, [a, p, q])
}

#[test]
fn dragging_a_child_shows_the_insertion_line_and_reorders_on_release() {
    let (mut i, [a, p, q]) = row();
    assert_eq!(origin(&i, q), Point::new(60.0, 0.0));
    i.pointer_down((25.0, 25.0).into(), Button::Left, NONE);
    i.pointer_move((60.0, 20.0).into());
    i.pointer_move((100.0, 20.0).into());
    let hint = i.layout_drop_hint().expect("over the row, past q's middle");
    assert!((hint.x0 - 95.0).abs() < 1e-6 && hint.width() < 1e-6 && hint.height() == 400.0, "{hint:?}");
    i.pointer_up((100.0, 20.0).into(), Button::Left);
    assert_eq!(i.layout_drop_hint(), None);
    assert_eq!(i.editor.doc().children(a), &[q, p]);
    assert_eq!(origin(&i, q), Point::new(0.0, 0.0));
    assert_eq!(origin(&i, p), Point::new(40.0, 0.0));
    i.key(KeyIn::Char('z'), CTRL);
    assert_eq!(i.editor.doc().children(a), &[p, q], "one undo step");
}

#[test]
fn ctrl_drop_makes_the_layer_absolute_and_shift_a_wraps_the_selection() {
    let (mut i, [a, p, q]) = row();
    i.editor.select_ids(&[p], false);
    drag(&mut i, (25.0, 25.0), (125.0, 225.0), CTRL);
    assert!(i.editor.doc().get(p).unwrap().item.absolute);
    assert_eq!(origin(&i, p), Point::new(100.0, 200.0));
    assert_eq!(origin(&i, q), Point::new(0.0, 0.0), "q took p's place");
    // Shift+A around both: a new auto-layout frame inside the artboard.
    i.editor.select_ids(&[p, q], false);
    assert!(i.key(KeyIn::Char('a'), SHIFT));
    let frame = i.editor.selection()[0];
    assert_ne!(frame, a);
    assert!(i.editor.doc().get(frame).unwrap().layout.is_some());
    assert_eq!(i.editor.doc().get(frame).unwrap().parent, Some(a));
}

#[test]
fn padding_and_gap_handles_drag_with_one_undo_step_each() {
    let (mut i, [a, p, q]) = row();
    i.editor.set_layout(a, Some(AutoLayout { gap: 10.0, padding: [20.0; 4], ..Default::default() }));
    let pad = |i: &Input| i.editor.doc().get(a).unwrap().layout.clone().unwrap();
    assert!(i.overlay().spacing_handles.is_empty(), "only for the selected frame");
    i.editor.select_ids(&[a], false);
    assert_eq!(i.overlay().spacing_handles.len(), 5, "four sides and one gap");
    // Hovering the left padding bar shows its band and value.
    i.pointer_move((10.0, 200.0).into());
    let (o, labels) = i.overlay_and_labels();
    assert_eq!(o.spacing, vec![Rect::new(0.0, 0.0, 20.0, 400.0)]);
    assert!(labels.iter().any(|l| l.text == "20"), "{labels:?}");
    drag(&mut i, (10.0, 200.0), (25.0, 200.0), NONE);
    assert_eq!(pad(&i).padding, [35.0, 20.0, 20.0, 20.0]);
    assert_eq!(origin(&i, p), Point::new(35.0, 20.0));
    assert_eq!(i.editor.selection(), &[a]);
    i.key(KeyIn::Char('z'), CTRL);
    assert_eq!(pad(&i).padding, [20.0; 4], "one undo step");
    // The gap bar sits between p (x 20..70) and q (80..110); dragging it right widens the gap.
    drag(&mut i, (75.0, 45.0), (95.0, 45.0), NONE);
    assert_eq!(pad(&i).gap, 30.0);
    assert_eq!(origin(&i, q), Point::new(100.0, 20.0));
    i.key(KeyIn::Char('z'), CTRL);
    assert_eq!(pad(&i).gap, 10.0);
    // Never below 0; Inspect mode shows no handles.
    drag(&mut i, (10.0, 200.0), (-40.0, 200.0), NONE);
    assert_eq!(pad(&i).padding[0], 0.0);
    i.set_inspect(true);
    i.editor.select_ids(&[a], false);
    assert!(i.overlay().spacing_handles.is_empty());
}
