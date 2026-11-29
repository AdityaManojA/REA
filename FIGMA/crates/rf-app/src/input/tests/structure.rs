//! Nested frames on the canvas: clicks step in one level at a time, layers dropped on a
//! frame go into it (and out of it onto empty canvas), clipped-away parts are not hit.

use super::*;

/// Artboard A (0,0 400x400) > frame F1 (50,50 200x200) > frame F2 (100,100 in F1, 80x80) >
/// rect R (20,20 in F2, 30x30); a loose square S on the page at (600,100) 50x50.
fn nested() -> (Input, [NodeId; 5]) {
    let mut doc = Document::new(1);
    let page = doc.first_page();
    let mut add = |parent: NodeId, kind: NodeKind, x: f64, y: f64, w: f64, h: f64| {
        let mut n = NewNode::new(kind, "n", Size::new(w, h));
        n.transform = Affine::translate((x, y));
        n.fills.push(Paint::Solid(Color { r: 0.5, g: 0.5, b: 0.5, a: 1.0 }));
        let i = doc.children(parent).len();
        doc.insert(parent, i, n).unwrap()
    };
    let a = add(page, NodeKind::Frame, 0.0, 0.0, 400.0, 400.0);
    let f1 = add(a, NodeKind::Frame, 50.0, 50.0, 200.0, 200.0);
    let f2 = add(f1, NodeKind::Frame, 100.0, 100.0, 80.0, 80.0);
    let r = add(f2, NodeKind::RoundedRectangle, 20.0, 20.0, 30.0, 30.0);
    let s = add(page, NodeKind::RoundedRectangle, 600.0, 100.0, 50.0, 50.0);
    let mut i = Input::new(Editor::new(doc), Viewport { pan: Vec2::ZERO, zoom: 1.0 });
    i.opts.snap_objects = false;
    i.opts.snap_pixels = false;
    (i, [a, f1, f2, r, s])
}

#[test]
fn clicks_step_into_nested_frames_one_level_at_a_time() {
    let (mut i, [_, f1, f2, r, _]) = nested();
    let at = (180.0, 180.0); // inside R
    click_at(&mut i, at, NONE);
    assert_eq!(i.editor.selection(), &[f1], "the outermost child of the artboard");
    click_at(&mut i, at, NONE);
    assert_eq!(i.editor.selection(), &[f2], "double-click steps in");
    i.last_click = None;
    click_at(&mut i, at, NONE);
    assert_eq!(i.editor.selection(), &[f2], "a single click stays at that level");
    click_at(&mut i, at, NONE);
    assert_eq!(i.editor.selection(), &[r]);
    i.last_click = None;
    click_at(&mut i, (10.0, 10.0), NONE);
    click_at(&mut i, at, CTRL);
    assert_eq!(i.editor.selection(), &[r], "Ctrl+click: the deepest layer");
}

#[test]
fn a_layer_dragged_onto_a_frame_goes_inside_and_out_again() {
    let (mut i, [a, _, f2, _, s]) = nested();
    let page = i.editor.current_page();
    i.pointer_down((620.0, 120.0).into(), Button::Left, NONE);
    i.pointer_move((400.0, 160.0).into());
    i.pointer_move((170.0, 170.0).into());
    assert_eq!(i.scope_bounds(), world_bounds(i.editor.doc(), f2), "the frame it would go into is outlined");
    i.pointer_up((170.0, 170.0).into(), Button::Left);
    assert_eq!(i.editor.doc().get(s).unwrap().parent, Some(f2));
    assert_eq!(origin(&i, s), Point::new(150.0, 150.0), "same place on screen");
    // Out onto empty canvas: back on the page; between, onto the artboard's own area.
    drag(&mut i, (170.0, 170.0), (370.0, 370.0), NONE);
    assert_eq!(i.editor.doc().get(s).unwrap().parent, Some(a));
    drag(&mut i, (370.0, 370.0), (570.0, 370.0), NONE);
    assert_eq!(i.editor.doc().get(s).unwrap().parent, Some(page));
    assert_eq!(origin(&i, s), Point::new(550.0, 350.0));
    // Each move with its reparenting is one undo step.
    i.key(KeyIn::Char('z'), CTRL);
    assert_eq!(i.editor.doc().get(s).unwrap().parent, Some(a));
    assert_eq!(origin(&i, s), Point::new(350.0, 350.0));
    i.key(KeyIn::Char('z'), CTRL);
    i.key(KeyIn::Char('z'), CTRL);
    assert_eq!(i.editor.doc().get(s).unwrap().parent, Some(page));
    assert_eq!(origin(&i, s), Point::new(600.0, 100.0));
    assert!(!i.editor.can_undo());
}

#[test]
fn clipped_away_parts_are_not_clicked() {
    let (mut i, [a, f1, _, _, _]) = nested();
    // A rect inside F1 that hangs out of it to the right (F1 spans x 50..250).
    let mut doc = i.editor.doc().clone();
    let mut n = NewNode::new(NodeKind::RoundedRectangle, "wide", Size::new(300.0, 20.0));
    n.transform = Affine::translate((10.0, 10.0));
    n.fills.push(Paint::Solid(Color { r: 1.0, g: 0.0, b: 0.0, a: 1.0 }));
    doc.insert(f1, 0, n).unwrap();
    doc.get_mut(a).unwrap().clips_content = false;
    i.editor.replace_document(doc.clone());
    click_at(&mut i, (300.0, 65.0), NONE);
    assert!(i.editor.selection().is_empty(), "clipped by F1");
    i.last_click = None;
    doc.get_mut(f1).unwrap().clips_content = false;
    i.editor.replace_document(doc);
    click_at(&mut i, (300.0, 65.0), NONE);
    assert_eq!(i.editor.selection(), &[f1], "clip off: the overflow is hit");
}
