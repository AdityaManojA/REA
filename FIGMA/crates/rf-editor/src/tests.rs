use super::*;
use std::f64::consts::FRAC_PI_2;
use rf_model::{TextAlign, TextProps};

fn grey() -> Color {
    Color { r: 0.5, g: 0.5, b: 0.5, a: 1.0 }
}

fn shape(doc: &mut Document, parent: NodeId, x: f64, y: f64, w: f64, h: f64) -> NodeId {
    // Not a Frame: top-level frames are artboards (edge-only hits, full-containment marquee).
    let mut n = NewNode::new(NodeKind::RoundedRectangle, "n", Size::new(w, h));
    n.transform = Affine::translate((x, y));
    n.fills.push(Paint::Solid(grey()));
    let idx = doc.children(parent).len();
    doc.insert(parent, idx, n).unwrap()
}

fn close(a: f64, b: f64) -> bool {
    (a - b).abs() < 1e-9
}

fn rect_close(a: Rect, b: Rect) -> bool {
    close(a.x0, b.x0) && close(a.y0, b.y0) && close(a.x1, b.x1) && close(a.y1, b.y1)
}

fn snapshot(d: &Document) -> Vec<Node> {
    let mut out = Vec::new();
    let mut st = vec![d.root()];
    while let Some(id) = st.pop() {
        let n = d.get(id).unwrap();
        out.push(n.clone());
        st.extend(n.children.iter().rev());
    }
    assert_eq!(out.len(), d.len(), "orphaned nodes");
    out
}

fn bounds(e: &Editor, id: NodeId) -> Rect {
    world_bounds(e.doc(), id).unwrap()
}

/// Two fills-only boxes a (0,0,50,50), b (100,0,50,50).
fn two() -> (Editor, NodeId, NodeId) {
    let mut d = Document::new(1);
    let r = d.first_page();
    let a = shape(&mut d, r, 0.0, 0.0, 50.0, 50.0);
    let b = shape(&mut d, r, 100.0, 0.0, 50.0, 50.0);
    (Editor::new(d), a, b)
}

#[test]
fn click_select_toggle_and_clear() {
    let (mut e, a, b) = two();
    e.click(Point::new(10.0, 10.0), 0.0, false);
    assert_eq!(e.selection(), &[a]);
    e.click(Point::new(110.0, 10.0), 0.0, false);
    assert_eq!(e.selection(), &[b]);
    e.click(Point::new(10.0, 10.0), 0.0, true);
    assert_eq!(e.selection(), &[b, a]);
    e.click(Point::new(110.0, 10.0), 0.0, true);
    assert_eq!(e.selection(), &[a]);
    e.click(Point::new(500.0, 500.0), 0.0, true);
    assert_eq!(e.selection(), &[a]);
    e.click(Point::new(500.0, 500.0), 0.0, false);
    assert!(e.selection().is_empty());
    assert!(!e.can_undo(), "selection changes are not history");
}

#[test]
fn marquee_skips_locked_invisible_and_includes_nested() {
    let mut d = Document::new(1);
    let r = d.first_page();
    let a = shape(&mut d, r, 0.0, 0.0, 10.0, 10.0);
    let locked = shape(&mut d, r, 20.0, 0.0, 10.0, 10.0);
    let hidden = shape(&mut d, r, 40.0, 0.0, 10.0, 10.0);
    d.get_mut(locked).unwrap().locked = true;
    d.get_mut(hidden).unwrap().visible = false;
    let p = shape(&mut d, r, 200.0, 0.0, 100.0, 100.0);
    let k = shape(&mut d, p, 10.0, 10.0, 10.0, 10.0);
    let mut e = Editor::new(d);
    e.select_in_rect(Rect::new(-5.0, -5.0, 60.0, 15.0), false);
    assert_eq!(e.selection(), &[a]);
    e.select_in_rect(Rect::new(215.0, 15.0, 218.0, 18.0), false);
    assert_eq!(e.selection(), &[p, k]); // nested node hit even though inside its parent
    e.select_in_rect(Rect::new(-5.0, -5.0, 15.0, 15.0), true);
    assert_eq!(e.selection(), &[p, k, a]);
    e.select_in_rect(Rect::new(15.0, 15.0, -5.0, -5.0), false); // reversed corners
    assert_eq!(e.selection(), &[a]);
    e.select_in_rect(Rect::new(-50.0, -50.0, -40.0, -40.0), false);
    assert!(e.selection().is_empty());
}

#[test]
fn move_child_in_rotated_scaled_parent() {
    let mut d = Document::new(1);
    let r = d.first_page();
    let p = shape(&mut d, r, 0.0, 0.0, 50.0, 50.0);
    d.get_mut(p).unwrap().transform =
        Affine::translate((100.0, 50.0)) * Affine::rotate(FRAC_PI_2) * Affine::scale(2.0);
    let k = shape(&mut d, p, 10.0, 0.0, 10.0, 10.0);
    let mut e = Editor::new(d);
    let before = bounds(&e, k);
    let parent_before = e.doc().get(p).unwrap().clone();
    let c = before.center();
    e.click(c, 0.0, false);
    assert_eq!(e.selection(), &[k]);
    e.begin_move();
    e.update_drag(Vec2::new(30.0, 30.0)); // intermediate update must not accumulate
    e.update_drag(Vec2::new(7.0, 3.0));
    e.end_drag();
    let after = bounds(&e, k);
    assert!(rect_close(after, before + Vec2::new(7.0, 3.0)), "{after:?} vs {before:?}");
    assert_eq!(e.doc().get(p).unwrap(), &parent_before);
    assert_eq!(e.doc().get(k).unwrap().size, Size::new(10.0, 10.0));
}

#[test]
fn ancestor_and_descendant_move_once() {
    let mut d = Document::new(1);
    let r = d.first_page();
    let p = shape(&mut d, r, 10.0, 10.0, 100.0, 100.0);
    let k = shape(&mut d, p, 5.0, 5.0, 10.0, 10.0);
    let mut e = Editor::new(d);
    let (pb, kb) = (bounds(&e, p), bounds(&e, k));
    e.select_in_rect(Rect::new(0.0, 0.0, 300.0, 300.0), false);
    assert_eq!(e.selection(), &[p, k]);
    e.begin_move();
    e.update_drag(Vec2::new(10.0, -4.0));
    e.end_drag();
    let d = Vec2::new(10.0, -4.0);
    assert!(rect_close(bounds(&e, p), pb + d));
    assert!(rect_close(bounds(&e, k), kb + d), "descendant moved twice or not at all");
    assert!(e.undo());
    assert!(!e.can_undo());
    assert!(rect_close(bounds(&e, k), kb));
}

fn opposite(h: Handle) -> Handle {
    match h {
        Handle::TopLeft => Handle::BottomRight,
        Handle::Top => Handle::Bottom,
        Handle::TopRight => Handle::BottomLeft,
        Handle::Right => Handle::Left,
        Handle::BottomRight => Handle::TopLeft,
        Handle::Bottom => Handle::Top,
        Handle::BottomLeft => Handle::TopRight,
        Handle::Left => Handle::Right,
    }
}

fn pos(b: Rect, h: Handle) -> Point {
    handle_positions(b).into_iter().find(|(x, _)| *x == h).unwrap().1
}

fn styled_rect() -> (Editor, NodeId) {
    let mut d = Document::new(1);
    let r = d.first_page();
    let mut n = NewNode::new(NodeKind::RoundedRectangle, "r", Size::new(40.0, 20.0));
    n.transform = Affine::translate((100.0, 100.0));
    n.props = rf_model::NodeProps::RoundedRect { radii: [4.0, 3.0, 2.0, 1.0] };
    n.fills.push(Paint::Solid(grey()));
    n.strokes.push(Stroke { paint: Paint::Solid(grey()), width: 3.0, ..Default::default() });
    let id = d.insert(r, 0, n).unwrap();
    let mut e = Editor::new(d);
    e.click(Point::new(120.0, 110.0), 0.0, false);
    assert_eq!(e.selection(), &[id]);
    (e, id)
}

#[test]
fn resize_every_handle_keeps_anchor_and_stroke() {
    let all = [
        Handle::TopLeft, Handle::Top, Handle::TopRight, Handle::Right,
        Handle::BottomRight, Handle::Bottom, Handle::BottomLeft, Handle::Left,
    ];
    for h in all {
        let (mut e, id) = styled_rect();
        let old = bounds(&e, id);
        let before = e.doc().get(id).unwrap().clone();
        e.begin_resize(h);
        e.update_drag(Vec2::new(10.0, 5.0));
        e.end_drag();
        let new = bounds(&e, id);
        let anchor = pos(old, opposite(h));
        let p = pos(new, opposite(h));
        assert!(close(anchor.x, p.x) && close(anchor.y, p.y), "{h:?}: anchor moved {anchor:?} -> {p:?}");
        let n = e.doc().get(id).unwrap();
        assert_eq!(n.strokes, before.strokes, "{h:?}");
        assert_eq!(n.props, before.props, "{h:?}");
        assert_eq!((n.transform.as_coeffs()[0], n.transform.as_coeffs()[3]), (1.0, 1.0));
        let moved = pos(new, h) - pos(old, h);
        let expect = match h {
            Handle::Top | Handle::Bottom => Vec2::new(0.0, 5.0),
            Handle::Left | Handle::Right => Vec2::new(10.0, 0.0),
            _ => Vec2::new(10.0, 5.0),
        };
        assert!(close(moved.x, expect.x) && close(moved.y, expect.y), "{h:?}: {moved:?}");
        assert!(e.undo());
        assert_eq!(e.doc().get(id).unwrap(), &before);
    }
}

#[test]
fn resize_clamps_at_one_unit_and_never_flips() {
    let (mut e, id) = styled_rect();
    let old = bounds(&e, id);
    e.begin_resize(Handle::BottomRight);
    e.update_drag(Vec2::new(-1000.0, -1000.0));
    e.end_drag();
    let b = bounds(&e, id);
    assert!(close(b.width(), 1.0) && close(b.height(), 1.0), "{b:?}");
    assert!(close(b.x0, old.x0) && close(b.y0, old.y0));

    let (mut e, id) = styled_rect();
    let old = bounds(&e, id);
    e.begin_resize(Handle::TopLeft);
    e.update_drag(Vec2::new(1000.0, 1000.0));
    e.end_drag();
    let b = bounds(&e, id);
    assert!(close(b.width(), 1.0) && close(b.height(), 1.0), "{b:?}");
    assert!(close(b.x1, old.x1) && close(b.y1, old.y1));

    let (mut e, id) = styled_rect();
    let old = bounds(&e, id);
    e.begin_resize(Handle::Left);
    e.update_drag(Vec2::new(1000.0, 77.0));
    e.end_drag();
    let b = bounds(&e, id);
    assert!(close(b.width(), 1.0) && close(b.height(), old.height()), "{b:?}");
    assert!(close(b.x1, old.x1));
    assert!(e.doc().get(id).unwrap().size.width >= 1.0);
}

#[test]
fn resize_rotated_node_keeps_anchor_in_world() {
    let mut d = Document::new(1);
    let r = d.first_page();
    let id = shape(&mut d, r, 0.0, 0.0, 40.0, 20.0);
    d.get_mut(id).unwrap().transform = Affine::translate((100.0, 100.0)) * Affine::rotate(0.5);
    let mut e = Editor::new(d);
    e.select_in_rect(Rect::new(0.0, 0.0, 400.0, 400.0), false);
    assert_eq!(e.selection(), &[id]);
    let old = bounds(&e, id);
    e.begin_resize(Handle::BottomRight);
    e.update_drag(Vec2::new(10.0, 6.0));
    e.end_drag();
    let new = bounds(&e, id);
    assert!(close(new.x0, old.x0) && close(new.y0, old.y0), "{old:?} -> {new:?}");
    assert!(close(new.width(), old.width() + 10.0) && close(new.height(), old.height() + 6.0));

    let before = e.doc().get(id).unwrap().clone();
    let old = bounds(&e, id);
    e.begin_resize(Handle::TopLeft);
    e.update_drag(Vec2::new(-8.0, -3.0));
    e.end_drag();
    let new = bounds(&e, id);
    assert!(close(new.x1, old.x1) && close(new.y1, old.y1));
    assert_ne!(e.doc().get(id).unwrap(), &before);
}

#[test]
fn resize_multi_selection_scales_about_anchor() {
    let mut d = Document::new(1);
    let r = d.first_page();
    let a = shape(&mut d, r, 0.0, 0.0, 10.0, 10.0);
    let b = shape(&mut d, r, 30.0, 0.0, 10.0, 10.0);
    let mut e = Editor::new(d);
    e.select_in_rect(Rect::new(-1.0, -1.0, 50.0, 20.0), false);
    assert_eq!(e.selection_bounds(), Some(Rect::new(0.0, 0.0, 40.0, 10.0)));
    e.begin_resize(Handle::BottomRight);
    e.update_drag(Vec2::new(40.0, 10.0));
    e.end_drag();
    assert!(rect_close(bounds(&e, a), Rect::new(0.0, 0.0, 20.0, 20.0)));
    assert!(rect_close(bounds(&e, b), Rect::new(60.0, 0.0, 80.0, 20.0)));
    assert!(e.undo());
    assert!(rect_close(bounds(&e, b), Rect::new(30.0, 0.0, 40.0, 10.0)));
}

#[test]
fn drag_is_one_undo_step_and_cancel_restores() {
    let (mut e, a, _) = two();
    e.click(Point::new(10.0, 10.0), 0.0, false);
    let original = e.doc().clone();
    e.begin_move();
    assert!(e.is_dragging());
    for i in 1..=20 {
        e.update_drag(Vec2::new(i as f64, 2.0 * i as f64));
    }
    assert!(!e.can_undo(), "nothing recorded mid-drag");
    e.end_drag();
    assert!(!e.is_dragging());
    assert!(rect_close(bounds(&e, a), Rect::new(20.0, 40.0, 70.0, 90.0)));
    assert!(e.undo());
    assert!(!e.can_undo());
    assert_eq!(e.doc(), &original);
    assert!(e.redo());
    assert!(rect_close(bounds(&e, a), Rect::new(20.0, 40.0, 70.0, 90.0)));

    // cancel
    let before = e.doc().clone();
    let undo_state = (e.can_undo(), e.can_redo());
    e.begin_resize(Handle::Right);
    e.update_drag(Vec2::new(33.0, 0.0));
    e.cancel_drag();
    assert!(!e.is_dragging());
    assert_eq!(e.doc(), &before);
    assert_eq!((e.can_undo(), e.can_redo()), undo_state);
    e.begin_move();
    e.cancel_drag();
    e.begin_move();
    e.end_drag(); // no update: no change, no step
    assert!(e.undo()); // only the earlier move
    assert!(!e.can_undo());
}

#[test]
fn drag_without_selection_does_nothing() {
    let (mut e, _, _) = two();
    e.begin_move();
    assert!(!e.is_dragging());
    e.update_drag(Vec2::new(5.0, 5.0));
    e.end_drag();
    assert!(!e.can_undo());
}

fn nested() -> (Editor, NodeId, NodeId, NodeId, NodeId, NodeId) {
    let mut d = Document::new(1);
    let r = d.first_page();
    let a = shape(&mut d, r, 0.0, 0.0, 10.0, 10.0);
    let p = shape(&mut d, r, 50.0, 50.0, 100.0, 100.0);
    d.get_mut(p).unwrap().transform = Affine::translate((50.0, 50.0)) * Affine::rotate(0.3);
    let k1 = shape(&mut d, p, 5.0, 5.0, 10.0, 10.0);
    let k2 = shape(&mut d, p, 30.0, 5.0, 10.0, 10.0);
    let k3 = shape(&mut d, p, 60.0, 5.0, 10.0, 10.0);
    let _g = shape(&mut d, k2, 1.0, 1.0, 3.0, 3.0);
    let b = shape(&mut d, r, 300.0, 0.0, 10.0, 10.0);
    let _ = (k1, k3);
    (Editor::new(d), a, p, k2, b, k1)
}

#[test]
fn delete_undo_restores_identical_document() {
    let (mut e, a, p, k2, b, k1) = nested();
    let original = e.doc().clone();
    // delete a nested node with children, a top-level node, and (b) another top-level node
    e.select_in_rect(Rect::new(-1.0, -1.0, 1.0, 1.0), false);
    assert_eq!(e.selection(), &[a]);
    e.click(Point::new(305.0, 5.0), 0.0, true);
    assert_eq!(e.selection(), &[a, b]);
    e.delete_selection();
    assert!(e.doc().get(a).is_none() && e.doc().get(b).is_none());
    assert!(e.selection().is_empty());
    assert!(e.undo());
    assert_eq!(e.doc(), &original);
    assert_eq!(e.selection(), &[a, b]);

    // ancestor and descendant selected: only one remove, whole subtree comes back
    e.clear_selection();
    e.select_in_rect(Rect::new(0.0, 0.0, 1000.0, 1000.0), false);
    assert!(e.selection().contains(&p) && e.selection().contains(&k2));
    e.delete_selection();
    assert_eq!(e.doc().len(), 2, "the root and the page");
    assert!(e.undo());
    assert_eq!(e.doc(), &original);
    assert_eq!(e.doc().children(p).len(), 3);
    assert_eq!(e.doc().children(p)[0], k1);
    assert!(e.selection().iter().all(|id| e.doc().get(*id).is_some()));
}

#[test]
fn delete_undo_redo() {
    let (mut e, a, _p, k2, _b, _k1) = nested();
    let original = e.doc().clone();
    e.click(Point::new(5.0, 5.0), 0.0, false);
    e.delete_selection();
    let after = e.doc().clone();
    assert!(after.get(a).is_none());
    assert!(e.undo());
    assert_eq!(e.doc(), &original);
    assert!(e.redo());
    assert_eq!(e.doc(), &after);
    assert!(e.selection().is_empty());
    assert!(e.undo());
    assert_eq!(e.selection(), &[a]);

    // a middle child with its own child
    e.clear_selection();
    let c = bounds(&e, k2).center();
    e.click(Point::new(c.x + 0.0, c.y + 0.0), 0.0, false);
    let victim = e.selection()[0];
    e.delete_selection();
    assert!(e.doc().get(victim).is_none());
    assert!(e.undo());
    assert_eq!(e.doc(), &original);
}

#[test]
fn set_fill_and_stroke_undo() {
    let (mut e, a, b) = two();
    e.select_in_rect(Rect::new(-1.0, -1.0, 500.0, 500.0), false);
    let original = e.doc().clone();
    let red = Color { r: 1.0, g: 0.0, b: 0.0, a: 1.0 };
    e.set_fill(red);
    for id in [a, b] {
        assert_eq!(e.doc().get(id).unwrap().fills, vec![Paint::Solid(red)]);
    }
    e.set_fill(red); // no-op: records nothing
    let st = Stroke { paint: Paint::Solid(red), width: 4.0, ..Default::default() };
    e.set_stroke(Some(st.clone()));
    assert_eq!(e.doc().get(a).unwrap().strokes, vec![st]);
    e.set_stroke(None);
    assert!(e.doc().get(a).unwrap().strokes.is_empty());
    assert!(e.undo() && e.undo() && e.undo());
    assert_eq!(e.doc(), &original);
    assert!(!e.undo(), "the repeated set_fill must not have added a step");
    assert!(e.redo());
    assert_eq!(e.doc().get(b).unwrap().fills, vec![Paint::Solid(red)]);
}

#[test]
fn add_shape_undo_redo_and_degenerate() {
    let mut e = Editor::new(Document::new(1));
    let original = snapshot(e.doc());
    assert_eq!(e.add_shape(ShapeKind::Rectangle, Rect::new(5.0, 5.0, 5.5, 5.5)), None);
    assert_eq!(e.add_shape(ShapeKind::Line, Rect::new(5.0, 5.0, 5.0, 5.0)), None);
    assert!(!e.can_undo());
    let r = e.add_shape(ShapeKind::Rectangle, Rect::new(60.0, 40.0, 10.0, 10.0)).unwrap(); // reversed
    let l = e.add_shape(ShapeKind::Line, Rect::new(0.0, 0.0, 30.0, 40.0)).unwrap();
    let el = e.add_shape(ShapeKind::Ellipse, Rect::new(0.0, 0.0, 20.0, 20.0)).unwrap();
    let root = e.doc().first_page();
    assert_eq!(e.doc().children(root), &[r, l, el]);
    assert_eq!(e.selection(), &[el]);
    let rn = e.doc().get(r).unwrap();
    assert_eq!(rn.kind, NodeKind::RoundedRectangle);
    assert_eq!(rn.size, Size::new(50.0, 30.0));
    assert_eq!(rn.transform, Affine::translate((10.0, 10.0)));
    assert_eq!(rn.fills, vec![Paint::Solid(grey())]);
    assert!(rn.strokes.is_empty());
    let ln = e.doc().get(l).unwrap();
    assert!(ln.fills.is_empty());
    assert_eq!(ln.strokes.len(), 1);
    assert_eq!(ln.strokes[0].width, 2.0);
    assert_eq!(ln.strokes[0].paint, Paint::Solid(Color { r: 0.0, g: 0.0, b: 0.0, a: 1.0 }));

    let full = snapshot(e.doc());
    assert!(e.undo());
    assert!(e.doc().get(el).is_none());
    assert_eq!(e.selection(), &[l]); // selection before the undone step
    assert!(e.undo() && e.undo());
    assert_eq!(snapshot(e.doc()), original);
    assert!(e.selection().is_empty());
    assert!(e.redo() && e.redo() && e.redo());
    assert_eq!(snapshot(e.doc()), full);
    assert_eq!(e.selection(), &[el]);
    assert!(!e.redo());
}

#[test]
fn new_step_clears_redo() {
    let (mut e, _a, _b) = two();
    e.add_shape(ShapeKind::Ellipse, Rect::new(0.0, 0.0, 10.0, 10.0)).unwrap();
    assert!(e.undo());
    assert!(e.can_redo());
    e.add_shape(ShapeKind::Ellipse, Rect::new(0.0, 0.0, 20.0, 20.0)).unwrap();
    assert!(!e.can_redo());
    assert!(!e.redo());
}

#[test]
fn noops_record_nothing_and_root_is_protected() {
    let (mut e, a, _) = two();
    e.nudge(Vec2::new(5.0, 5.0)); // nothing selected
    e.delete_selection();
    e.set_fill(grey());
    e.set_stroke(None);
    assert!(!e.can_undo());
    e.click(Point::new(5.0, 5.0), 0.0, false);
    e.nudge(Vec2::ZERO);
    e.nudge(Vec2::new(f64::NAN, 0.0));
    e.set_fill(grey()); // already grey
    assert!(!e.can_undo());
    e.nudge(Vec2::new(1.0, 2.0));
    assert!(rect_close(bounds(&e, a), Rect::new(1.0, 2.0, 51.0, 52.0)));
    assert!(e.undo());
    // marquee never selects the root, and the root cannot be deleted
    e.select_in_rect(Rect::new(-1e6, -1e6, 1e6, 1e6), false);
    assert!(!e.selection().contains(&e.doc().first_page()));
    e.delete_selection();
    assert_eq!(e.doc().len(), 2, "the root and the page stay");
}

#[test]
fn undo_restores_selection_and_ignores_input_during_drag() {
    let (mut e, a, b) = two();
    e.click(Point::new(10.0, 10.0), 0.0, false);
    e.click(Point::new(110.0, 10.0), 0.0, true);
    assert_eq!(e.selection(), &[a, b]);
    e.nudge(Vec2::new(3.0, 0.0));
    e.clear_selection();
    assert!(e.undo());
    assert_eq!(e.selection(), &[a, b]);
    e.begin_move();
    e.click(Point::new(500.0, 500.0), 0.0, false);
    e.delete_selection();
    assert_eq!(e.add_shape(ShapeKind::Ellipse, Rect::new(0.0, 0.0, 9.0, 9.0)), None);
    assert!(!e.undo() && !e.redo());
    assert_eq!(e.selection(), &[a, b]);
    e.cancel_drag();
    assert!(e.redo());
}

#[test]
fn handles() {
    let b = Rect::new(10.0, 20.0, 30.0, 60.0);
    let hs = handle_positions(b);
    assert_eq!(hs[0], (Handle::TopLeft, Point::new(10.0, 20.0)));
    assert_eq!(hs[3], (Handle::Right, Point::new(30.0, 40.0)));
    assert_eq!(hs[5], (Handle::Bottom, Point::new(20.0, 60.0)));
    for (h, p) in hs {
        assert_eq!(handle_at(b, p, 0.0), Some(h));
        assert_eq!(handle_at(b, p + Vec2::new(2.0, -2.0), 4.0), Some(h));
    }
    assert_eq!(handle_at(b, Point::new(20.0, 40.0), 4.0), None);
    assert_eq!(handle_at(b, Point::new(f64::NAN, 0.0), 4.0), None);
    // tiny box: nearest handle wins
    let t = Rect::new(0.0, 0.0, 2.0, 2.0);
    assert_eq!(handle_at(t, Point::new(0.1, 0.1), 5.0), Some(Handle::TopLeft));
}

struct Lcg(u64);

impl Lcg {
    fn next(&mut self) -> u64 {
        self.0 = self.0.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
        self.0 >> 33
    }
    fn f(&mut self, lo: f64, hi: f64) -> f64 {
        lo + (self.next() % 100_000) as f64 / 100_000.0 * (hi - lo)
    }
    fn pt(&mut self) -> Point {
        Point::new(self.f(-20.0, 420.0), self.f(-20.0, 420.0))
    }
}

#[test]
fn random_command_sequence_undoes_and_redoes_exactly() {
    let (mut e, ..) = nested();
    let original = snapshot(e.doc());
    let mut rng = Lcg(0x5eed);
    let handles = [
        Handle::TopLeft, Handle::Top, Handle::TopRight, Handle::Right,
        Handle::BottomRight, Handle::Bottom, Handle::BottomLeft, Handle::Left,
    ];
    let mut steps = 0usize;
    let mut most_pages = 1;
    for i in 0..200 {
        let recorded_before = e.undo.len();
        most_pages = most_pages.max(e.doc().pages().len());
        match rng.next() % 30 {
            0 | 1 => {
                let (p, add) = (rng.pt(), rng.next().is_multiple_of(2));
                e.click(p, 3.0, add);
            }
            2 => {
                let (a, b) = (rng.pt(), rng.pt());
                let add = rng.next().is_multiple_of(2);
                e.select_in_rect(Rect::from_points(a, b), add);
            }
            3 | 4 => {
                e.begin_move();
                for _ in 0..3 {
                    let d = Vec2::new(rng.f(-60.0, 60.0), rng.f(-60.0, 60.0));
                    e.update_drag(d);
                }
                e.end_drag();
            }
            5 | 6 => {
                let h = handles[(rng.next() % 8) as usize];
                e.begin_resize(h);
                for _ in 0..3 {
                    let d = Vec2::new(rng.f(-80.0, 80.0), rng.f(-80.0, 80.0));
                    e.update_drag(d);
                }
                e.end_drag();
            }
            7 => {
                let snap = snapshot(e.doc());
                e.begin_move();
                e.update_drag(Vec2::new(rng.f(-50.0, 50.0), 9.0));
                e.cancel_drag();
                assert_eq!(snapshot(e.doc()), snap, "cancel at step {i}");
            }
            8 => e.delete_selection(),
            9 => {
                let c = Color { r: rng.f(0.0, 1.0) as f32, g: 0.2, b: 0.4, a: 1.0 };
                e.set_fill(c);
            }
            10 => {
                let w = rng.f(0.5, 6.0);
                let s = (!rng.next().is_multiple_of(3)).then(|| Stroke { paint: Paint::Solid(grey()), width: w, ..Default::default() });
                e.set_stroke(s);
            }
            12 => {
                // Appearance lists: replace, edit per node, or an over-cap list (ignored).
                let g = Paint::LinearGradient(rf_model::Gradient::linear_at(rng.f(-180.0, 180.0), vec![
                    rf_model::GradientStop::new(0.0, grey()),
                    rf_model::GradientStop::new(1.0, Color { a: 0.0, ..grey() }),
                ]));
                match rng.next() % 4 {
                    0 => e.set_strokes(vec![Stroke { paint: g, width: rng.f(0.0, 4.0), ..Default::default() }; (rng.next() % 3) as usize]),
                    1 => e.edit_fills(|f| f.iter().cloned().chain([g.with_style(0.5, true)]).collect()),
                    2 => e.edit_strokes(|s| s.iter().rev().cloned().collect()),
                    _ => e.set_fills(vec![g; rf_model::MAX_PAINTS + 1]),
                }
            }
            18 => {
                // Layer opacity drag and a blend mode inside one session: one step at most.
                e.begin_paint_edit();
                for _ in 0..3 {
                    e.set_opacity(rng.f(-0.2, 1.2) as f32);
                }
                e.set_blend_mode(rf_model::BlendMode::ALL[(rng.next() % 16) as usize]);
                e.end_paint_edit();
            }
            13 => {
                let ids: Vec<NodeId> = snapshot(e.doc()).iter().map(|n| n.id).filter(|_| rng.next().is_multiple_of(3)).collect();
                e.select_ids(&ids, rng.next().is_multiple_of(2));
            }
            14 => {
                // A property-edit session mixing several commands: one step at most.
                e.begin_paint_edit();
                e.set_fills(Vec::new());
                e.set_corner_radius(rng.f(-5.0, 30.0));
                e.set_rotation(rng.f(-180.0, 180.0));
                e.edit_stroke(|s| Some(Stroke { width: 3.0, paint: s.map_or(Paint::Solid(grey()), |s| s.paint.clone()), ..Default::default() }));
                e.set_fill(grey());
                e.end_paint_edit();
            }
            15 => e.set_rotation(rng.f(-180.0, 180.0)),
            16 => {
                let all = snapshot(e.doc());
                let id = all[(rng.next() as usize) % all.len()].id;
                if rng.next().is_multiple_of(2) {
                    e.set_visible(id, !e.doc().get(id).unwrap().visible);
                } else {
                    e.set_locked(id, !e.doc().get(id).unwrap().locked);
                }
            }
            17 => {
                let all = snapshot(e.doc());
                let id = all[(rng.next() as usize) % all.len()].id;
                e.rename(id, format!("n{i}"));
            }
            11 => match rng.next() % 6 {
                0..=2 => {
                    let kinds = [ShapeKind::Rectangle, ShapeKind::Ellipse, ShapeKind::Line, ShapeKind::Polygon, ShapeKind::Star];
                    let kind = kinds[(rng.next() % 5) as usize];
                    let (a, b) = (rng.pt(), rng.pt());
                    e.add_shape(kind, Rect::from_points(a, b));
                }
                3 => _ = e.add_frame(Rect::from_points(rng.pt(), rng.pt())),
                4 => e.set_corner_radii([rng.f(-5.0, 30.0), rng.f(0.0, 30.0), rng.f(0.0, 30.0), rng.f(0.0, 30.0)]),
                _ if rng.next().is_multiple_of(2) => e.set_point_count((rng.next() % 70) as u32),
                _ => e.set_star_ratio(rng.f(0.0, 1.0)),
            },
            19 => {
                let modes = [AlignMode::Left, AlignMode::HCenter, AlignMode::Right, AlignMode::Top, AlignMode::VMiddle, AlignMode::Bottom];
                e.align(modes[(rng.next() % 6) as usize]);
            }
            20 => _ = e.distribute(if rng.next().is_multiple_of(2) { Axis::Horizontal } else { Axis::Vertical }),
            21 => _ = e.flip(if rng.next().is_multiple_of(2) { Axis::Horizontal } else { Axis::Vertical }),
            22 => _ = e.reorder([ZOrder::Forward, ZOrder::Backward, ZOrder::Front, ZOrder::Back][(rng.next() % 4) as usize]),
            23 => _ = e.group_selection(),
            24 => {
                let root = e.doc().first_page();
                let groups: Vec<NodeId> = snapshot(e.doc()).iter().filter(|n| n.kind == NodeKind::Group && n.id != root).map(|n| n.id).collect();
                if let Some(g) = groups.get((rng.next() as usize) % groups.len().max(1)) {
                    e.select_ids(&[*g], rng.next().is_multiple_of(2));
                }
                e.ungroup_selection();
            }
            25 => {
                if let Some(clip) = e.copy_selection() {
                    e.paste(&clip, Vec2::new(rng.f(-50.0, 50.0), rng.f(-50.0, 50.0)));
                }
            }
            26 => {
                // Alt-drag: duplicate + move is one step; a cancelled one leaves nothing.
                let snap = snapshot(e.doc());
                e.begin_move_duplicate();
                e.update_drag(Vec2::new(rng.f(-40.0, 40.0), rng.f(-40.0, 40.0)));
                if rng.next().is_multiple_of(3) {
                    e.cancel_drag();
                    assert_eq!(snapshot(e.doc()), snap, "cancelled Alt-drag at step {i}");
                } else {
                    e.end_drag();
                }
            }
            27 | 28 => {
                // Page structure: add, duplicate, delete (refused for the last), move.
                let pages = e.doc().pages();
                let pick = pages[(rng.next() as usize) % pages.len()];
                match rng.next() % 6 {
                    0 | 1 => _ = e.add_page(None),
                    2 | 3 => _ = e.duplicate_page(pick),
                    4 => _ = e.delete_page(pick),
                    _ => _ = e.move_page(pick, (rng.next() as usize) % pages.len()),
                }
            }
            29 => {
                // Switching pages (no step), renaming one, its background.
                let pages = e.doc().pages();
                let pick = pages[(rng.next() as usize) % pages.len()];
                match rng.next() % 3 {
                    0 => assert!(e.set_current_page(pick)),
                    1 => _ = e.rename(pick, format!("p{i}")),
                    _ => _ = e.set_page_background(pick, Color { r: rng.f(0.0, 1.0) as f32, g: 0.1, b: 0.2, a: 1.0 }),
                }
            }
            _ => {
                let d = Vec2::new(rng.f(-5.0, 5.0), rng.f(-5.0, 5.0));
                e.nudge(d);
            }
        }
        assert!(e.doc().is_page(e.current_page()), "no current page at {i}");
        let grew = e.undo.len().saturating_sub(recorded_before);
        assert!(grew <= 1, "one command made {grew} steps at {i}");
        steps += grew;
        for id in e.selection() {
            assert!(!e.doc().is_page(*id) && e.doc().get(*id).is_some(), "stale selection at {i}");
            assert_eq!(rf_scene::page_of(e.doc(), *id), Some(e.current_page()), "selection on another page at {i}");
        }
        assert_eq!(snapshot(e.doc()).len(), e.doc().len());
    }
    assert!(steps > 40, "sequence too tame: {steps} steps");
    assert!(most_pages > 2, "page commands ran: at most {most_pages} pages");
    let after = snapshot(e.doc());
    let mut undone = 0;
    while e.undo() {
        undone += 1;
        assert!(e.doc().is_page(e.current_page()));
        for id in e.selection() {
            assert!(e.doc().get(*id).is_some(), "stale selection during undo");
            assert_eq!(rf_scene::page_of(e.doc(), *id), Some(e.current_page()), "selection on another page during undo");
        }
    }
    assert_eq!(undone, steps);
    assert_eq!(snapshot(e.doc()), original);
    for _ in 0..undone {
        assert!(e.redo());
    }
    assert!(!e.redo());
    assert_eq!(snapshot(e.doc()), after);
}

fn pt_close(a: Point, b: Point) -> bool {
    (a - b).hypot() < 1e-9
}

/// World position of a line's start and end.
fn line_ends(e: &Editor, id: NodeId) -> (Point, Point) {
    let t = world_transform(e.doc(), id).unwrap();
    (t * Point::ORIGIN, t * Point::new(e.doc().get(id).unwrap().size.width, 0.0))
}

#[test]
fn add_line_ends_at_release_in_every_direction() {
    let mut e = Editor::new(Document::new(1));
    let from = Point::new(100.0, 100.0);
    for to in [(160.0, 140.0), (40.0, 140.0), (40.0, 60.0), (160.0, 60.0), (170.0, 100.0), (100.0, 20.0)] {
        let to = Point::from(to);
        let id = e.add_line(from, to).unwrap();
        let (a, b) = line_ends(&e, id);
        assert!(pt_close(a, from) && pt_close(b, to), "{to:?}: got {a:?} -> {b:?}");
        let n = e.doc().get(id).unwrap();
        assert_eq!((n.kind, n.size.height), (NodeKind::Line, 0.0));
        assert_eq!(n.strokes, vec![Stroke { paint: Paint::Solid(Color { r: 0.0, g: 0.0, b: 0.0, a: 1.0 }), width: 2.0, ..Default::default() }]);
        assert_eq!(e.selection(), &[id]);
        // the line is hit midway along its own direction
        assert_eq!(rf_scene::hit_test(e.doc(), from.midpoint(to), 1.0), Some(id));
    }
    assert_eq!(e.add_line(from, from + Vec2::new(0.5, 0.5)), None);
    assert_eq!(e.add_line(from, Point::new(f64::NAN, 0.0)), None);
}

#[test]
fn add_line_undo_redo_move_delete() {
    let mut e = Editor::new(Document::new(1));
    let original = snapshot(e.doc());
    let l = e.add_line(Point::new(50.0, 80.0), Point::new(10.0, 0.0)).unwrap();
    let full = snapshot(e.doc());
    assert!(e.undo());
    assert_eq!(snapshot(e.doc()), original);
    assert!(e.selection().is_empty());
    assert!(e.redo());
    assert_eq!(snapshot(e.doc()), full);
    assert_eq!(e.selection(), &[l]);
    e.nudge(Vec2::new(5.0, -5.0));
    let (a, b) = line_ends(&e, l);
    assert!(pt_close(a, Point::new(55.0, 75.0)) && pt_close(b, Point::new(15.0, -5.0)));
    e.delete_selection();
    assert!(e.doc().get(l).is_none());
    assert!(e.undo() && e.undo());
    assert_eq!(snapshot(e.doc()), full);
}

#[test]
fn line_end_handle_lengthens_and_it_stays_a_line() {
    // Steep line running bottom-left to top-right: (0,100) -> (50,0).
    let mut e = Editor::new(Document::new(1));
    let l = e.add_line(Point::new(0.0, 100.0), Point::new(50.0, 0.0)).unwrap();
    e.begin_resize(Handle::TopRight);
    e.update_drag(Vec2::new(50.0, -100.0));
    e.end_drag();
    let (a, b) = line_ends(&e, l);
    assert!(pt_close(a, Point::new(0.0, 100.0)) && pt_close(b, Point::new(100.0, -100.0)), "{a:?} {b:?}");
    let n = e.doc().get(l).unwrap();
    let c = n.transform.as_coeffs();
    assert!(close(c[0] * c[0] + c[1] * c[1], 1.0) && close(c[0], c[3]) && close(c[1], -c[2]), "pure rotation: {c:?}");
    assert_eq!(n.size.height, 0.0);
    // horizontal line (zero-height box): the left handle lengthens it, the y axis is untouched
    let h = e.add_line(Point::new(10.0, 300.0), Point::new(60.0, 300.0)).unwrap();
    e.begin_resize(Handle::Left);
    e.update_drag(Vec2::new(-20.0, 7.0));
    e.end_drag();
    let (a, b) = line_ends(&e, h);
    assert!(pt_close(a, Point::new(-10.0, 300.0)) && pt_close(b, Point::new(60.0, 300.0)), "{a:?} {b:?}");
    assert!(e.undo());
    assert!(pt_close(line_ends(&e, h).0, Point::new(10.0, 300.0)));
}

/// Root: artboard frame (100,100, 400x300) holding child `c` at local (10,10) 20x20.
fn artboard() -> (Editor, NodeId, NodeId) {
    let mut d = Document::new(1);
    let r = d.first_page();
    let mut f = NewNode::new(NodeKind::Frame, "Artboard", Size::new(400.0, 300.0));
    f.transform = Affine::translate((100.0, 100.0));
    f.fills.push(Paint::Solid(grey()));
    let f = d.insert(r, 0, f).unwrap();
    let c = shape(&mut d, f, 10.0, 10.0, 20.0, 20.0);
    (Editor::new(d), f, c)
}

#[test]
fn artboard_click_marquee_and_select_all() {
    let (mut e, f, c) = artboard();
    let root = e.doc.first_page();
    let loose = shape(&mut e.doc, root, 600.0, 0.0, 10.0, 10.0);
    e.click(Point::new(300.0, 250.0), 2.0, false);
    assert!(e.selection().is_empty(), "empty artboard area selects nothing");
    e.click(Point::new(300.0, 101.0), 2.0, false);
    assert_eq!(e.selection(), &[f], "artboard edge selects it");
    e.select_in_rect(Rect::new(105.0, 105.0, 200.0, 200.0), false);
    assert_eq!(e.selection(), &[c], "marquee inside an artboard picks its children only");
    e.select_in_rect(Rect::new(90.0, 90.0, 510.0, 410.0), false);
    assert_eq!(e.selection(), &[f, c], "full containment selects the artboard");
    e.select_all();
    assert_eq!(e.selection(), &[c, loose]);
}

#[test]
fn new_shapes_land_inside_the_artboard_where_drawn() {
    let (mut e, f, _) = artboard();
    let r = e.add_shape(ShapeKind::Rectangle, Rect::new(150.0, 150.0, 200.0, 180.0)).unwrap();
    assert_eq!(e.doc().get(r).unwrap().parent, Some(f));
    assert!(rect_close(bounds(&e, r), Rect::new(150.0, 150.0, 200.0, 180.0)));
    let l = e.add_line(Point::new(450.0, 350.0), Point::new(700.0, 50.0)).unwrap();
    assert_eq!(e.doc().get(l).unwrap().parent, Some(f));
    let (a, b) = line_ends(&e, l);
    assert!(pt_close(a, Point::new(450.0, 350.0)) && pt_close(b, Point::new(700.0, 50.0)));
    let out = e.add_shape(ShapeKind::Ellipse, Rect::new(600.0, 0.0, 620.0, 20.0)).unwrap();
    assert_eq!(e.doc().get(out).unwrap().parent, Some(e.doc().first_page()));
    assert!(e.undo() && e.undo() && e.undo());
    assert_eq!(e.doc().children(f).len(), 1);
}

#[test]
fn duplicate_offsets_copies_as_one_step() {
    let (mut e, f, c) = artboard();
    let _g = shape(&mut e.doc, c, 2.0, 2.0, 5.0, 5.0);
    let original = snapshot(e.doc());
    e.duplicate_selection(); // nothing selected
    assert!(!e.can_undo());
    e.click(Point::new(125.0, 125.0), 0.0, false);
    assert_eq!(e.selection(), &[c]);
    e.duplicate_selection();
    let copy = e.selection()[0];
    assert_ne!(copy, c);
    assert_eq!(e.doc().children(f), &[c, copy]);
    assert_eq!(e.doc().children(copy).len(), 1, "subtree copied");
    assert!(rect_close(bounds(&e, copy), Rect::new(120.0, 120.0, 140.0, 140.0)));
    let full = snapshot(e.doc());
    assert!(e.undo());
    assert_eq!(snapshot(e.doc()), original);
    assert_eq!(e.selection(), &[c]);
    assert!(!e.can_undo(), "one step");
    assert!(e.redo());
    assert_eq!(snapshot(e.doc()), full);
}

#[test]
fn dirty_tracks_undo_position_and_saves() {
    let (mut e, a, _) = two();
    assert!(!e.is_dirty(), "fresh editor is clean");
    e.click(Point::new(5.0, 5.0), 1.0, false);
    assert_eq!(e.selection(), &[a]);
    assert!(!e.is_dirty(), "selection is not an edit");
    e.nudge(Vec2::new(1.0, 0.0));
    assert!(e.is_dirty());
    e.mark_saved();
    assert!(!e.is_dirty());
    e.nudge(Vec2::new(1.0, 0.0));
    assert!(e.is_dirty());
    assert!(e.undo());
    assert!(!e.is_dirty(), "undo back to the saved state is clean");
    assert!(e.undo());
    assert!(e.is_dirty(), "undo past the saved state is dirty");
    assert!(e.redo());
    assert!(!e.is_dirty(), "redo to the saved state is clean");
}

#[test]
fn dirty_after_edit_that_discards_the_saved_state() {
    let (mut e, a, _) = two();
    e.click(Point::new(5.0, 5.0), 1.0, false);
    assert_eq!(e.selection(), &[a]);
    e.nudge(Vec2::new(1.0, 0.0));
    e.nudge(Vec2::new(1.0, 0.0));
    e.mark_saved(); // saved at 2 steps
    assert!(e.undo() && e.undo());
    e.nudge(Vec2::new(0.0, 5.0)); // 1 step again, different content, redo dropped
    e.nudge(Vec2::new(0.0, 5.0)); // 2 steps: same length as the saved state, not the same state
    assert!(e.is_dirty());
    e.mark_saved();
    assert!(!e.is_dirty());
}

#[test]
fn replace_document_resets_selection_history_and_dirty() {
    let (mut e, a, _) = two();
    e.click(Point::new(5.0, 5.0), 1.0, false);
    assert_eq!(e.selection(), &[a]);
    e.nudge(Vec2::new(1.0, 0.0));
    assert!(e.is_dirty() && e.can_undo());
    e.replace_document(Document::new(2));
    assert!(e.selection().is_empty());
    assert!(!e.can_undo() && !e.can_redo());
    assert!(!e.is_dirty());
    assert_eq!(e.doc().len(), 2);
    assert_eq!(e.current_page(), e.doc().first_page());
}

// ---- text ----

fn tp(content: &str) -> TextProps {
    TextProps::new(content, 20.0)
}

fn text_of(e: &Editor, id: NodeId) -> (TextProps, Size) {
    let n = e.doc().get(id).unwrap();
    match &n.props {
        NodeProps::Text(p) => (p.clone(), n.size),
        other => panic!("not text: {other:?}"),
    }
}

#[test]
fn add_text_lands_in_artboard_with_undo_redo() {
    let (mut e, f, _) = artboard();
    let before = snapshot(e.doc());
    assert_eq!(e.add_text(Point::new(150.0, 150.0), tp(""), Size::new(50.0, 20.0)), None, "empty content");
    assert_eq!(e.add_text(Point::new(150.0, 150.0), TextProps::new("x", 0.5), Size::new(50.0, 20.0)), None);
    assert_eq!(e.add_text(Point::new(150.0, 150.0), tp("x"), Size::new(f64::NAN, 20.0)), None);
    assert_eq!(e.add_text(Point::new(f64::INFINITY, 150.0), tp("x"), Size::new(50.0, 20.0)), None);
    assert!(!e.can_undo());
    let t = e.add_text(Point::new(150.0, 160.0), tp("Hello"), Size::new(80.0, 24.0)).unwrap();
    let n = e.doc().get(t).unwrap();
    assert_eq!((n.kind, n.parent), (NodeKind::Text, Some(f)));
    assert_eq!(n.fills, vec![Paint::Solid(Color { r: 0.0, g: 0.0, b: 0.0, a: 1.0 })]);
    assert!(rect_close(bounds(&e, t), Rect::new(150.0, 160.0, 230.0, 184.0)));
    assert_eq!(e.selection(), &[t]);
    let after = snapshot(e.doc());
    assert!(e.undo());
    assert_eq!(snapshot(e.doc()), before);
    assert!(e.selection().is_empty());
    assert!(e.redo());
    assert_eq!(snapshot(e.doc()), after);
    assert_eq!(e.selection(), &[t]);
    // Outside every artboard: root.
    let out = e.add_text(Point::new(700.0, 0.0), tp("x"), Size::new(10.0, 24.0)).unwrap();
    assert_eq!(e.doc().get(out).unwrap().parent, Some(e.doc().first_page()));
}

#[test]
fn set_text_changes_once_and_ignores_noops() {
    let (mut e, _, c) = artboard();
    let t = e.add_text(Point::new(150.0, 150.0), tp("a"), Size::new(80.0, 24.0)).unwrap();
    let steps = e.undo.len();
    assert!(!e.set_text(t, tp("a"), Size::new(80.0, 24.0)), "unchanged");
    assert!(!e.set_text(c, tp("a"), Size::new(80.0, 24.0)), "not a text node");
    assert!(!e.set_text(t, TextProps::new("a", 3000.0), Size::new(80.0, 24.0)), "invalid");
    assert!(!e.set_text(t, tp("a"), Size::new(-1.0, 24.0)), "invalid size");
    assert_eq!(e.undo.len(), steps);
    let mut p = tp("ab");
    p.align = TextAlign::Right;
    assert!(e.set_text(t, p.clone(), Size::new(80.0, 48.0)));
    assert_eq!(e.undo.len(), steps + 1);
    assert_eq!(text_of(&e, t), (p.clone(), Size::new(80.0, 48.0)));
    assert!(e.undo());
    assert_eq!(text_of(&e, t), (tp("a"), Size::new(80.0, 24.0)));
    assert!(e.redo());
    assert_eq!(text_of(&e, t), (p, Size::new(80.0, 48.0)));
}

#[test]
fn text_edit_session_is_one_step_and_cancel_restores() {
    let (mut e, _, c) = artboard();
    let t = e.add_text(Point::new(150.0, 150.0), tp("H"), Size::new(80.0, 24.0)).unwrap();
    let base = snapshot(e.doc());
    let steps = e.undo.len();
    assert!(!e.begin_text_edit(c), "not a text node");
    assert!(!e.update_text_edit(tp("x"), Size::new(1.0, 1.0)), "no session");
    assert!(e.begin_text_edit(t));
    assert_eq!(e.text_editing(), Some(t));
    assert!(!e.begin_text_edit(t), "already editing");
    for s in ["He", "Hel", "Hell", "Hello", "Hello\nworld"] {
        let h = if s.contains('\n') { 48.0 } else { 24.0 };
        assert!(e.update_text_edit(tp(s), Size::new(80.0, h)));
    }
    assert!(!e.update_text_edit(TextProps::new("bad", f64::NAN), Size::new(80.0, 24.0)));
    // Other edits are ignored during the session.
    e.click(Point::new(115.0, 115.0), 0.0, false);
    assert_eq!(e.selection(), &[t]);
    assert!(!e.undo());
    e.begin_move();
    assert!(!e.is_dragging());
    assert!(!e.set_text(t, tp("zzz"), Size::new(80.0, 24.0)));
    assert_eq!(text_of(&e, t), (tp("Hello\nworld"), Size::new(80.0, 48.0)), "live update");
    e.commit_text_edit();
    assert_eq!(e.text_editing(), None);
    assert_eq!(e.undo.len(), steps + 1, "whole session is one step");
    assert!(e.undo());
    assert_eq!(snapshot(e.doc()), base);
    assert!(e.redo());
    assert_eq!(text_of(&e, t).0, tp("Hello\nworld"));

    // Cancel restores exactly and records nothing.
    let base = snapshot(e.doc());
    let steps = e.undo.len();
    assert!(e.begin_text_edit(t));
    assert!(e.update_text_edit(tp("gone"), Size::new(10.0, 99.0)));
    e.cancel_text_edit();
    assert_eq!(snapshot(e.doc()), base);
    assert_eq!(e.undo.len(), steps);
    // A session that ends where it started records nothing.
    assert!(e.begin_text_edit(t));
    assert!(e.update_text_edit(tp("tmp"), Size::new(80.0, 24.0)));
    assert!(e.update_text_edit(tp("Hello\nworld"), Size::new(80.0, 48.0)));
    e.commit_text_edit();
    assert_eq!(e.undo.len(), steps);
}

#[test]
fn text_resize_changes_the_box_and_the_auto_resize_mode_not_glyph_scale() {
    use rf_model::TextAutoResize as M;
    let (mut e, _, _) = artboard();
    let t = e.add_text(Point::new(150.0, 150.0), tp("Hello world"), Size::new(100.0, 24.0)).unwrap();
    let mode = |e: &Editor| text_of(e, t).0.auto_resize;
    assert_eq!(mode(&e), M::WidthAndHeight);
    let lin = |e: &Editor| {
        let c = e.doc().get(t).unwrap().transform.as_coeffs();
        [c[0], c[1], c[2], c[3]]
    };
    let before_lin = lin(&e);
    let steps = e.undo.len();
    // A side handle sets the wrap width: an auto-width box becomes auto height.
    e.begin_resize(Handle::Right);
    e.update_drag(Vec2::new(-40.0, 30.0));
    assert_eq!(text_of(&e, t).1, Size::new(60.0, 24.0));
    assert_eq!(mode(&e), M::Height);
    assert!(e.fit_text_height(t, 48.0), "caller re-measured at the new width");
    assert!(!e.fit_text_height(t, f64::NAN));
    e.end_drag();
    assert_eq!(lin(&e), before_lin, "no glyph scaling");
    assert_eq!(text_of(&e, t).1, Size::new(60.0, 48.0));
    assert!(rect_close(bounds(&e, t), Rect::new(150.0, 150.0, 210.0, 198.0)));
    assert_eq!(e.undo.len(), steps + 1, "resize, height fit and mode change are one step");
    assert!(!e.fit_text_height(t, 10.0), "only during a drag");
    assert!(e.undo());
    assert_eq!((text_of(&e, t).1, mode(&e)), (Size::new(100.0, 24.0), M::WidthAndHeight));
    assert!(e.redo());
    assert_eq!((text_of(&e, t).1, mode(&e)), (Size::new(60.0, 48.0), M::Height));
    assert!(e.undo());
    // A corner or the top / bottom handle sets the height too: a fixed box.
    e.begin_resize(Handle::BottomRight);
    e.update_drag(Vec2::new(-40.0, 30.0));
    e.end_drag();
    assert_eq!((text_of(&e, t).1, mode(&e)), (Size::new(60.0, 54.0), M::Fixed));
    assert!(e.undo());
    e.begin_resize(Handle::Top);
    e.update_drag(Vec2::new(5.0, -30.0));
    e.end_drag();
    assert!(rect_close(bounds(&e, t), Rect::new(150.0, 120.0, 250.0, 174.0)));
    assert_eq!(mode(&e), M::Fixed);
    // A fixed box stays fixed (height kept) when a side handle changes its width.
    e.begin_resize(Handle::Left);
    e.update_drag(Vec2::new(20.0, 5.0));
    e.end_drag();
    assert!(rect_close(bounds(&e, t), Rect::new(170.0, 120.0, 250.0, 174.0)));
    assert_eq!(mode(&e), M::Fixed);
    // A drag that ends where it started records nothing; cancel reverts size and mode.
    assert!(e.undo() && e.undo());
    let steps = e.undo.len();
    e.begin_resize(Handle::Bottom);
    e.update_drag(Vec2::new(0.0, 30.0));
    e.update_drag(Vec2::ZERO);
    e.end_drag();
    assert_eq!((e.undo.len(), mode(&e)), (steps, M::WidthAndHeight));
    e.begin_resize(Handle::Right);
    e.update_drag(Vec2::new(50.0, 0.0));
    assert!(e.fit_text_height(t, 5.0));
    e.cancel_drag();
    assert_eq!((text_of(&e, t).1, mode(&e)), (Size::new(100.0, 24.0), M::WidthAndHeight));
    assert_eq!(lin(&e), before_lin);
}

#[test]
fn text_in_multi_selection_keeps_glyph_scale_and_rotated_text_scales() {
    let (mut e, _, c) = artboard();
    let t = e.add_text(Point::new(150.0, 150.0), tp("Hi"), Size::new(100.0, 24.0)).unwrap();
    e.click(Point::new(115.0, 115.0), 0.0, true); // add c
    assert_eq!(e.selection(), &[t, c]);
    e.begin_resize(Handle::Right);
    e.update_drag(Vec2::new(140.0, 0.0)); // bounds 110..250 -> 110..390: x2
    e.end_drag();
    let n = e.doc().get(t).unwrap();
    let k = n.transform.as_coeffs();
    assert!(close(k[0], 1.0) && close(k[3], 1.0), "{k:?}");
    assert!(close(n.size.width, 200.0) && close(n.size.height, 24.0), "{:?}", n.size);
    assert!(close(bounds(&e, t).x0, 190.0));
    // A rotated text node is transform-scaled like any rotated node.
    let r = e.add_text(Point::new(300.0, 300.0), tp("R"), Size::new(40.0, 20.0)).unwrap();
    e.doc.get_mut(r).unwrap().transform *= Affine::rotate(0.5);
    e.begin_resize(Handle::Right);
    e.update_drag(Vec2::new(30.0, 0.0));
    e.end_drag();
    assert_eq!(text_of(&e, r).1, Size::new(40.0, 20.0));
    assert!(!close(e.doc().get(r).unwrap().transform.determinant(), 1.0), "scaled via transform");
}

#[test]
fn duplicate_and_delete_text() {
    let (mut e, _, _) = artboard();
    let mut p = tp("dup");
    p.align = TextAlign::Center;
    let t = e.add_text(Point::new(150.0, 150.0), p.clone(), Size::new(60.0, 24.0)).unwrap();
    e.duplicate_selection();
    let copy = e.selection()[0];
    assert_ne!(copy, t);
    assert_eq!(text_of(&e, copy), (p, Size::new(60.0, 24.0)));
    e.delete_selection();
    assert!(e.doc().get(copy).is_none());
    assert!(e.undo());
    assert!(e.doc().get(copy).is_some());
}

// ---- default names ----

fn name_of(e: &Editor, id: NodeId) -> String {
    e.doc().get(id).unwrap().name.clone()
}

#[test]
fn default_names_are_numbered_per_base_and_survive_deletes() {
    let (mut e, _, _) = artboard();
    let r1 = e.add_shape(ShapeKind::Rectangle, Rect::new(110.0, 110.0, 140.0, 140.0)).unwrap();
    let el = e.add_shape(ShapeKind::Ellipse, Rect::new(110.0, 110.0, 140.0, 140.0)).unwrap();
    let l1 = e.add_line(Point::new(110.0, 110.0), Point::new(160.0, 110.0)).unwrap();
    let l2 = e.add_shape(ShapeKind::Line, Rect::new(110.0, 110.0, 160.0, 160.0)).unwrap();
    assert_eq!(
        [name_of(&e, r1), name_of(&e, el), name_of(&e, l1), name_of(&e, l2)],
        ["Rectangle 1", "Ellipse 1", "Line 1", "Line 2"]
    );
    // Deleting the middle one never reuses a number that is still taken.
    e.select_ids(&[l1], false);
    e.delete_selection();
    let l3 = e.add_line(Point::new(110.0, 110.0), Point::new(160.0, 110.0)).unwrap();
    assert_eq!(name_of(&e, l3), "Line 3");
    // Deleting the highest one frees its number.
    e.select_ids(&[l3], false);
    e.delete_selection();
    e.select_ids(&[l2], false);
    e.delete_selection();
    let l = e.add_line(Point::new(110.0, 110.0), Point::new(160.0, 110.0)).unwrap();
    assert_eq!(name_of(&e, l), "Line 1");
    let t = e.add_text(Point::new(150.0, 150.0), tp("hi"), Size::new(60.0, 24.0)).unwrap();
    assert_eq!(name_of(&e, t), "Text 1");
}

#[test]
fn default_names_continue_after_a_loaded_document() {
    let (mut e, a, ..) = artboard();
    let mut old = NewNode::new(NodeKind::Line, "Line 7", Size::new(10.0, 0.0));
    old.strokes.push(Stroke { paint: Paint::Solid(grey()), width: 1.0, ..Default::default() });
    let idx = e.doc().children(a).len();
    e.doc.insert(a, idx, old).unwrap();
    let l = e.add_line(Point::new(110.0, 110.0), Point::new(160.0, 110.0)).unwrap();
    assert_eq!(name_of(&e, l), "Line 8");
    // Unnumbered or look-alike names do not count and are never renamed.
    let mut odd = NewNode::new(NodeKind::Ellipse, "Ellipse 9x", Size::new(10.0, 10.0));
    odd.fills.push(Paint::Solid(grey()));
    e.doc.insert(a, idx + 2, odd).unwrap();
    let el = e.add_shape(ShapeKind::Ellipse, Rect::new(110.0, 110.0, 140.0, 140.0)).unwrap();
    assert_eq!(name_of(&e, el), "Ellipse 1");
}

#[test]
fn duplicates_get_the_next_number() {
    let (mut e, _, _) = artboard();
    let r = e.add_shape(ShapeKind::Rectangle, Rect::new(110.0, 110.0, 140.0, 140.0)).unwrap();
    e.duplicate_selection();
    let c1 = e.selection()[0];
    assert_eq!((name_of(&e, r), name_of(&e, c1)), ("Rectangle 1".into(), "Rectangle 2".into()));
    e.duplicate_selection();
    assert_eq!(name_of(&e, e.selection()[0]), "Rectangle 3");
    // A custom name is kept as is.
    assert!(e.rename(r, "Logo".into()));
    e.select_ids(&[r], false);
    e.duplicate_selection();
    assert_eq!(name_of(&e, e.selection()[0]), "Logo");
}

// ---- panel commands ----

#[test]
fn select_ids_reaches_hidden_locked_and_covered_nodes() {
    let (mut e, a, p, k2, b, k1) = nested();
    e.doc.get_mut(a).unwrap().visible = false;
    e.doc.get_mut(b).unwrap().locked = true;
    let root = e.doc().first_page();
    let ghost = NodeId { session: 9, seq: 9 };
    e.select_ids(&[a, root, ghost, b, a], false);
    assert_eq!(e.selection(), &[a, b]);
    e.select_ids(&[k2], true);
    e.select_ids(&[a], true);
    assert_eq!(e.selection(), &[b, k2]);
    e.select_ids(&[p, k1], false);
    assert_eq!(e.selection(), &[p, k1]);
    assert!(!e.can_undo(), "selection is not an undo step");
    e.begin_move();
    e.select_ids(&[a], false);
    assert_eq!(e.selection(), &[p, k1], "ignored while dragging");
    e.end_drag();
}

#[test]
fn set_fills_can_remove_and_restore_fills() {
    let (mut e, a, b) = two();
    e.select_ids(&[a, b], false);
    e.set_fills(Vec::new());
    assert!(e.doc().get(a).unwrap().fills.is_empty() && e.doc().get(b).unwrap().fills.is_empty());
    assert_eq!(e.undo.len(), 1);
    e.set_fills(Vec::new());
    assert_eq!(e.undo.len(), 1, "no-op records nothing");
    assert!(e.undo());
    assert_eq!(e.doc().get(a).unwrap().fills, vec![Paint::Solid(grey())]);
}

#[test]
fn edit_stroke_keeps_each_nodes_other_property() {
    let (mut e, a, b) = two();
    let red = Paint::Solid(Color { r: 1.0, g: 0.0, b: 0.0, a: 1.0 });
    e.doc.get_mut(a).unwrap().strokes = vec![Stroke { paint: red.clone(), width: 5.0, ..Default::default() }];
    e.select_ids(&[a, b], false);
    e.edit_stroke(|s| Some(Stroke { width: 2.0, paint: s.map_or(Paint::Solid(grey()), |s| s.paint.clone()), ..Default::default() }));
    assert_eq!(e.doc().get(a).unwrap().strokes, vec![Stroke { paint: red, width: 2.0, ..Default::default() }]);
    assert_eq!(e.doc().get(b).unwrap().strokes, vec![Stroke { paint: Paint::Solid(grey()), width: 2.0, ..Default::default() }]);
    assert_eq!(e.undo.len(), 1);
}

#[test]
fn corner_radius_clamps_and_skips_other_kinds() {
    let (mut e, a, b) = two();
    e.doc.get_mut(b).unwrap().size = Size::new(50.0, 20.0);
    let ell = {
        let mut n = NewNode::new(NodeKind::Ellipse, "e", Size::new(10.0, 10.0));
        n.transform = Affine::translate((300.0, 0.0));
        let root = e.doc.first_page();
        e.doc.insert(root, 2, n).unwrap()
    };
    let radii = |e: &Editor, id| match e.doc().get(id).unwrap().props {
        NodeProps::RoundedRect { radii } => radii,
        _ => panic!("not a rect"),
    };
    e.select_ids(&[a, b, ell], false);
    e.set_corner_radius(18.0);
    assert_eq!(radii(&e, a), [18.0; 4]);
    assert_eq!(radii(&e, b), [10.0; 4], "half the shorter side");
    assert_eq!(e.doc().get(ell).unwrap().props, NodeProps::Ellipse);
    e.set_corner_radius(-4.0);
    assert_eq!(radii(&e, a), [0.0; 4]);
    e.set_corner_radius(f64::NAN);
    e.set_corner_radius(0.0);
    assert_eq!(e.undo.len(), 2);
    assert!(e.undo());
    assert_eq!(radii(&e, b), [10.0; 4]);
}

#[test]
fn rotation_is_absolute_about_the_centre_and_keeps_scale() {
    let (mut e, a, _) = two();
    e.doc.get_mut(a).unwrap().transform = Affine::translate((0.0, 0.0)) * Affine::scale_non_uniform(2.0, 1.0);
    let before = bounds(&e, a);
    e.select_ids(&[a], false);
    e.set_rotation(90.0);
    let w = world_transform(e.doc(), a).unwrap().as_coeffs();
    assert!(close(w[1].atan2(w[0]).to_degrees(), 90.0));
    let after = bounds(&e, a);
    assert!(pt_close(after.center(), before.center()));
    // 100x50 world box turned a quarter: 50x100.
    assert!(close(after.width(), 50.0) && close(after.height(), 100.0), "{after:?}");
    e.set_rotation(90.0);
    assert_eq!(e.undo.len(), 1, "same angle records nothing");
    e.set_rotation(-30.0);
    let w = world_transform(e.doc(), a).unwrap().as_coeffs();
    assert!(close(w[1].atan2(w[0]).to_degrees(), -30.0));
    assert!(e.undo() && e.undo());
    assert!(rect_close(bounds(&e, a), before));
}

#[test]
fn rotation_inside_a_rotated_parent_sets_the_world_angle() {
    let (mut e, _, p, k2, _, _) = nested();
    e.select_ids(&[k2], false);
    let c = bounds(&e, k2).center();
    e.set_rotation(10.0);
    let w = world_transform(e.doc(), k2).unwrap().as_coeffs();
    assert!(close(w[1].atan2(w[0]).to_degrees(), 10.0));
    assert!(pt_close(bounds(&e, k2).center(), c));
    // Parent and child selected: only the parent turns (the child follows it).
    e.select_ids(&[p, k2], false);
    e.set_rotation(0.0);
    let w = world_transform(e.doc(), p).unwrap().as_coeffs();
    assert!(close(w[1].atan2(w[0]), 0.0));
    assert_eq!(e.undo.len(), 2);
}

#[test]
fn hide_and_lock_are_undoable_and_drop_the_selection() {
    let (mut e, _, p, k2, b, _) = nested();
    e.select_ids(&[k2, b], false);
    assert!(e.set_visible(p, false));
    assert_eq!(e.selection(), &[b], "a selected descendant of a hidden node is dropped");
    assert!(!e.set_visible(p, false), "unchanged");
    assert!(e.set_locked(b, true));
    assert!(e.selection().is_empty());
    assert!(e.doc().get(b).unwrap().locked && !e.doc().get(p).unwrap().visible);
    assert!(!e.set_locked(e.doc().root(), false), "root is protected");
    assert_eq!(e.undo.len(), 2);
    assert!(e.undo());
    assert_eq!(e.selection(), &[b]);
    assert!(!e.doc().get(b).unwrap().locked);
    assert!(e.undo());
    assert_eq!(e.selection(), &[k2, b]);
    assert!(e.doc().get(p).unwrap().visible);
    assert!(e.set_visible(p, false) && e.set_visible(p, true));
    assert_eq!(e.selection(), &[b], "showing again does not reselect");
}

#[test]
fn rename_trims_and_ignores_empty_or_same() {
    let (mut e, a, _) = two();
    assert!(e.rename(a, "  Logo ".into()));
    assert_eq!(e.doc().get(a).unwrap().name, "Logo");
    assert!(!e.rename(a, "Logo".into()));
    assert!(!e.rename(a, "   ".into()));
    assert!(!e.rename(e.doc().root(), "x".into()));
    assert_eq!(e.undo.len(), 1);
    assert!(e.undo());
    assert_eq!(e.doc().get(a).unwrap().name, "n");
    assert!(e.redo());
    assert_eq!(e.doc().get(a).unwrap().name, "Logo");
}

#[test]
fn paint_session_collapses_into_one_step() {
    let (mut e, a, b) = two();
    e.select_ids(&[a, b], false);
    e.set_fill(Color { r: 0.0, g: 0.0, b: 0.0, a: 1.0 }); // an older step
    let base = snapshot(e.doc());
    e.begin_paint_edit();
    for v in [0.1, 0.2, 0.3] {
        e.set_fill(Color { r: v, g: 0.0, b: 0.0, a: 1.0 });
        e.set_corner_radius(f64::from(v) * 10.0);
        e.set_stroke(Some(Stroke { paint: Paint::Solid(grey()), width: f64::from(v), ..Default::default() }));
    }
    e.end_paint_edit();
    assert_eq!(e.undo.len(), 2);
    assert_eq!(e.undo.last().unwrap().ops.len(), 4, "merged per node: paint and corner radius");
    assert!(e.undo());
    assert_eq!(snapshot(e.doc()), base);
    assert!(e.redo());

    // A session that ends where it started leaves nothing, and never pops older steps.
    let steps = e.undo.len();
    e.begin_paint_edit();
    e.set_fills(Vec::new());
    e.set_fill(Color { r: 0.3, g: 0.0, b: 0.0, a: 1.0 });
    e.end_paint_edit();
    assert_eq!(e.undo.len(), steps);
    e.begin_paint_edit();
    e.end_paint_edit();
    assert_eq!(e.undo.len(), steps);

    // Undo or another command mid-session: later changes go to a new step.
    e.begin_paint_edit();
    e.set_fill(grey());
    assert!(e.undo());
    e.set_fill(Color { r: 0.0, g: 1.0, b: 0.0, a: 1.0 });
    e.nudge(Vec2::new(1.0, 0.0));
    e.set_fill(Color { r: 0.0, g: 0.0, b: 1.0, a: 1.0 });
    e.end_paint_edit();
    assert_eq!(e.undo.len(), steps + 3);
    assert!(e.undo());
    assert_eq!(e.doc().get(a).unwrap().fills, vec![Paint::Solid(Color { r: 0.0, g: 1.0, b: 0.0, a: 1.0 })]);
}

#[test]
fn paint_session_back_to_the_saved_state_stays_clean() {
    let (mut e, _, _) = two();
    e.select_all();
    e.begin_paint_edit();
    e.set_fills(Vec::new());
    e.mark_saved();
    e.set_fill(grey());
    e.end_paint_edit();
    assert!(!e.can_undo());
    assert!(!e.is_dirty());
}

#[test]
fn committing_empty_text_deletes_the_node_in_the_same_step() {
    let (mut e, _, _) = artboard();
    let t = e.add_text(Point::new(150.0, 150.0), tp("Hi"), Size::new(40.0, 24.0)).unwrap();
    let base = snapshot(e.doc());
    let steps = e.undo.len();
    assert!(e.begin_text_edit(t));
    assert!(e.update_text_edit(tp(""), Size::new(0.0, 24.0)));
    e.commit_text_edit();
    assert!(e.doc().get(t).is_none());
    assert!(e.selection().is_empty());
    assert_eq!(e.undo.len(), steps + 1);
    assert!(e.undo());
    assert_eq!(snapshot(e.doc()), base);
    assert_eq!(e.selection(), &[t]);
    assert!(e.redo());
    assert!(e.doc().get(t).is_none());
}

// ---- appearance: multiple paints, layer opacity and blend ----

fn solid(r: f32) -> Paint {
    Paint::Solid(Color { r, g: 0.0, b: 0.0, a: 1.0 })
}

#[test]
fn paint_lists_and_layer_edits_are_one_step_each_and_undo_exactly() {
    let (mut e, a, b, ..) = nested();
    e.select_ids(&[a, b], false);
    let before = snapshot(e.doc());
    e.set_fills(vec![solid(0.1), solid(0.2)]);
    e.set_strokes(vec![Stroke { paint: solid(0.3), width: 1.0, ..Default::default() }, Stroke { paint: solid(0.4), width: 2.0, ..Default::default() }]);
    // Per node: hide the top fill only.
    e.edit_fills(|f| f.iter().enumerate().map(|(i, p)| if i == 1 { p.with_style(p.opacity(), false) } else { p.clone() }).collect());
    e.edit_strokes(|s| s.iter().rev().cloned().collect());
    e.set_opacity(0.25);
    e.set_blend_mode(BlendMode::Screen);
    for id in [a, b] {
        let n = e.doc().get(id).unwrap();
        assert_eq!(n.fills, vec![solid(0.1), solid(0.2).with_style(1.0, false)]);
        assert_eq!(n.strokes.iter().map(|s| s.width).collect::<Vec<_>>(), vec![2.0, 1.0]);
        assert_eq!((n.opacity, n.blend_mode), (0.25, BlendMode::Screen));
    }
    assert_eq!(e.undo.len(), 6);
    // Unchanged values and invalid lists make no step.
    e.set_opacity(0.25);
    e.set_opacity(f32::NAN);
    e.set_blend_mode(BlendMode::Screen);
    e.set_fills(vec![solid(0.1); rf_model::MAX_PAINTS + 1]);
    e.set_fills(vec![solid(2.0)]);
    e.set_strokes(vec![Stroke { paint: solid(0.1), width: f64::NAN, ..Default::default() }]);
    assert_eq!(e.undo.len(), 6);
    e.set_opacity(7.0);
    assert_eq!(e.doc().get(a).unwrap().opacity, 1.0, "clamped");
    while e.undo() {}
    assert_eq!(snapshot(e.doc()), before);
}

#[test]
fn an_opacity_drag_in_a_session_is_one_step() {
    let (mut e, a, ..) = nested();
    e.select_ids(&[a], false);
    e.begin_paint_edit();
    for o in [0.9, 0.7, 0.5, 0.3] {
        e.set_opacity(o);
    }
    e.set_blend_mode(BlendMode::Multiply);
    e.edit_fills(|f| f.iter().map(|p| p.with_style(0.5, true)).collect());
    e.end_paint_edit();
    assert_eq!(e.undo.len(), 1);
    assert_eq!(e.doc().get(a).unwrap().opacity, 0.3);
    assert!(e.undo());
    let n = e.doc().get(a).unwrap();
    assert_eq!((n.opacity, n.blend_mode), (1.0, BlendMode::Normal));
    // A session that ends where it began leaves no step.
    e.begin_paint_edit();
    e.set_opacity(0.5);
    e.set_opacity(1.0);
    e.end_paint_edit();
    assert!(e.undo.is_empty());
}

#[test]
fn edit_stroke_keeps_the_strokes_above_the_first() {
    let (mut e, a, ..) = nested();
    e.select_ids(&[a], false);
    e.set_strokes(vec![Stroke { paint: solid(0.1), width: 1.0, ..Default::default() }, Stroke { paint: solid(0.2), width: 2.0, ..Default::default() }]);
    e.edit_stroke(|s| s.map(|s| Stroke { width: 5.0, ..s.clone() }));
    let w: Vec<f64> = e.doc().get(a).unwrap().strokes.iter().map(|s| s.width).collect();
    assert_eq!(w, vec![5.0, 2.0]);
}

#[test]
fn duplicate_and_paste_keep_opacity_and_blend() {
    let (mut e, a, ..) = nested();
    e.select_ids(&[a], false);
    e.set_opacity(0.4);
    e.set_blend_mode(BlendMode::Darken);
    e.duplicate_selection();
    let copy = e.selection()[0];
    assert_ne!(copy, a);
    let n = e.doc().get(copy).unwrap();
    assert_eq!((n.opacity, n.blend_mode), (0.4, BlendMode::Darken));
    let clip = e.copy_selection().unwrap();
    e.paste(&clip, Vec2::new(5.0, 5.0));
    let n = e.doc().get(e.selection()[0]).unwrap();
    assert_eq!((n.opacity, n.blend_mode), (0.4, BlendMode::Darken));
}
