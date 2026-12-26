//! Tests for the frame tool, polygons and stars, per-corner radii.

use super::*;

/// An artboard A at (0,0) 400×300 and nothing else.
fn board() -> (Editor, NodeId) {
    let mut doc = Document::new(1);
    let mut a = NewNode::new(NodeKind::Frame, "A", Size::new(400.0, 300.0));
    a.fills.push(Paint::Solid(Color { r: 1.0, g: 1.0, b: 1.0, a: 1.0 }));
    let a = doc.insert(doc.first_page(), 0, a).unwrap();
    (Editor::new(doc), a)
}

fn steps(e: &Editor) -> usize {
    e.undo.len()
}

fn props(e: &Editor, id: NodeId) -> NodeProps {
    e.doc().get(id).unwrap().props.clone()
}

#[test]
fn add_frame_on_canvas_is_an_artboard_inside_a_frame_it_nests() {
    let (mut e, a) = board();
    let root = e.doc().first_page();
    let f = e.add_frame(Rect::new(700.0, 500.0, 500.0, 400.0)).unwrap();
    let n = e.doc().get(f).unwrap();
    assert_eq!((n.kind, n.parent, n.name.as_str()), (NodeKind::Frame, Some(root), "Frame 1"));
    assert_eq!((n.fills.len(), n.strokes.len()), (1, 0), "white artboard");
    assert!(rf_scene::is_artboard(e.doc(), f));
    assert_eq!(world_bounds(e.doc(), f), Some(Rect::new(500.0, 400.0, 700.0, 500.0)));
    assert_eq!(e.selection(), &[f]);
    // Inside artboard A: nested there, outlined, unfilled; inside that one: nested deeper.
    let g = e.add_frame(Rect::new(20.0, 20.0, 220.0, 120.0)).unwrap();
    let n = e.doc().get(g).unwrap();
    assert_eq!((n.parent, n.name.as_str(), n.fills.len(), n.strokes.len()), (Some(a), "Frame 2", 0, 1));
    assert!(rf_scene::is_container(e.doc(), g), "nested frames are containers");
    let h = e.add_frame(Rect::new(30.0, 30.0, 60.0, 60.0)).unwrap();
    assert_eq!(e.doc().get(h).unwrap().parent, Some(g));
    assert_eq!(world_bounds(e.doc(), h), Some(Rect::new(30.0, 30.0, 60.0, 60.0)));
    // One undo step each, redo brings them back the same.
    let after = e.doc().clone();
    assert!(e.undo() && e.undo());
    assert!(e.doc().get(g).is_none() && e.doc().get(h).is_none());
    assert_eq!(e.selection(), &[f]);
    assert!(e.redo() && e.redo());
    assert_eq!(e.doc(), &after);
    // A hidden frame is not a host; degenerate and invalid rects are refused.
    assert!(e.set_visible(g, false));
    let k = e.add_frame(Rect::new(30.0, 30.0, 60.0, 60.0)).unwrap();
    assert_eq!(e.doc().get(k).unwrap().parent, Some(a));
    let before = steps(&e);
    for r in [Rect::new(0.0, 0.0, 0.5, 50.0), Rect::new(0.0, 0.0, 50.0, 0.0), Rect::new(f64::NAN, 0.0, 5.0, 5.0)] {
        assert_eq!(e.add_frame(r), None, "{r:?}");
    }
    assert_eq!(steps(&e), before);
}

#[test]
fn polygon_and_star_tools_create_named_shapes_with_undo() {
    let (mut e, a) = board();
    let p = e.add_shape(ShapeKind::Polygon, Rect::new(10.0, 10.0, 70.0, 60.0)).unwrap();
    let s = e.add_shape(ShapeKind::Star, Rect::new(100.0, 10.0, 160.0, 60.0)).unwrap();
    let p2 = e.add_shape(ShapeKind::Polygon, Rect::new(200.0, 10.0, 260.0, 60.0)).unwrap();
    for (id, kind, name) in [(p, NodeKind::RegularPolygon, "Polygon 1"), (s, NodeKind::Star, "Star 1"), (p2, NodeKind::RegularPolygon, "Polygon 2")] {
        let n = e.doc().get(id).unwrap();
        assert_eq!((n.kind, n.name.as_str(), n.parent), (kind, name, Some(a)));
        assert_eq!(n.fills.len(), 1);
    }
    assert_eq!(props(&e, p), NodeProps::RegularPolygon { sides: 3 });
    assert_eq!(props(&e, s), NodeProps::Star { points: 5, inner_ratio: 0.5 });
    assert_eq!(e.doc().get(s).unwrap().size, Size::new(60.0, 50.0), "inscribed in the dragged box");
    assert!(e.undo() && e.undo());
    assert!(e.doc().get(s).is_none() && e.doc().get(p).is_some());
    assert!(e.redo());
    assert_eq!(props(&e, s), NodeProps::Star { points: 5, inner_ratio: 0.5 });
}

#[test]
fn point_count_and_star_ratio_clamp_apply_to_their_kinds_and_are_one_step() {
    let (mut e, _) = board();
    let p = e.add_shape(ShapeKind::Polygon, Rect::new(10.0, 10.0, 70.0, 60.0)).unwrap();
    let s = e.add_shape(ShapeKind::Star, Rect::new(100.0, 10.0, 160.0, 60.0)).unwrap();
    let r = e.add_shape(ShapeKind::Rectangle, Rect::new(200.0, 10.0, 260.0, 60.0)).unwrap();
    e.select_ids(&[p, s, r], false);
    let before = steps(&e);
    e.set_point_count(8);
    assert_eq!(props(&e, p), NodeProps::RegularPolygon { sides: 8 });
    assert_eq!(props(&e, s), NodeProps::Star { points: 8, inner_ratio: 0.5 });
    assert_eq!(props(&e, r), NodeProps::RoundedRect { radii: [0.0; 4] }, "other kinds untouched");
    assert_eq!(steps(&e), before + 1);
    e.set_point_count(8);
    assert_eq!(steps(&e), before + 1, "unchanged: no step");
    e.set_point_count(1000);
    assert_eq!(props(&e, p), NodeProps::RegularPolygon { sides: 60 });
    e.set_point_count(0);
    assert_eq!(props(&e, p), NodeProps::RegularPolygon { sides: 3 });
    e.set_star_ratio(0.0);
    assert_eq!(props(&e, s), NodeProps::Star { points: 3, inner_ratio: 0.05 });
    e.set_star_ratio(2.0);
    assert_eq!(props(&e, s), NodeProps::Star { points: 3, inner_ratio: 0.95 });
    let n = steps(&e);
    e.set_star_ratio(f64::NAN);
    assert_eq!(steps(&e), n);
    // A drag on the field (one property-edit session) is one step.
    e.begin_paint_edit();
    for v in [0.3, 0.35, 0.4] {
        e.set_star_ratio(v);
    }
    for c in [4, 5, 6] {
        e.set_point_count(c);
    }
    e.end_paint_edit();
    assert_eq!(steps(&e), n + 1);
    assert!(e.undo());
    assert_eq!(props(&e, s), NodeProps::Star { points: 3, inner_ratio: 0.95 });
    assert_eq!(props(&e, p), NodeProps::RegularPolygon { sides: 3 });
}

#[test]
fn ellipse_arcs_are_set_per_value_and_clamped() {
    let (mut e, _) = board();
    let el = e.add_shape(ShapeKind::Ellipse, Rect::new(200.0, 10.0, 240.0, 50.0)).unwrap();
    let r = e.add_shape(ShapeKind::Rectangle, Rect::new(10.0, 10.0, 110.0, 50.0)).unwrap();
    e.select_ids(&[el, r], false);
    let before = steps(&e);
    e.set_ellipse_arc(None, Some(90.0), None);
    assert_eq!(props(&e, el), NodeProps::EllipseArc { start: 0.0, sweep: 90.0, inner_ratio: 0.0 });
    assert_eq!(props(&e, r), NodeProps::RoundedRect { radii: [0.0; 4] }, "other kinds untouched");
    e.set_ellipse_arc(Some(-45.0), None, Some(0.5));
    assert_eq!(props(&e, el), NodeProps::EllipseArc { start: 315.0, sweep: 90.0, inner_ratio: 0.5 });
    e.set_ellipse_arc(None, Some(500.0), Some(2.0));
    assert_eq!(props(&e, el), NodeProps::EllipseArc { start: 315.0, sweep: 360.0, inner_ratio: 1.0 });
    e.set_ellipse_arc(Some(f64::NAN), None, None);
    assert_eq!(steps(&e), before + 3, "non-finite ignored");
    // Back to the whole ellipse: plain `Ellipse` again.
    e.set_ellipse_arc(Some(0.0), Some(360.0), Some(0.0));
    assert_eq!(props(&e, el), NodeProps::Ellipse);
    assert!(e.undo());
    assert_eq!(props(&e, el), NodeProps::EllipseArc { start: 315.0, sweep: 360.0, inner_ratio: 1.0 });
}

#[test]
fn corner_radii_are_set_per_corner_and_clamped() {
    let (mut e, _) = board();
    let r = e.add_shape(ShapeKind::Rectangle, Rect::new(10.0, 10.0, 110.0, 50.0)).unwrap();
    let el = e.add_shape(ShapeKind::Ellipse, Rect::new(200.0, 10.0, 240.0, 50.0)).unwrap();
    e.select_ids(&[r, el], false);
    let before = steps(&e);
    e.set_corner_radii([1.0, 2.0, 3.0, 4.0]);
    assert_eq!(props(&e, r), NodeProps::RoundedRect { radii: [1.0, 2.0, 3.0, 4.0] });
    assert_eq!(props(&e, el), NodeProps::Ellipse);
    // Each corner clamps to 0..=half the shorter side (20).
    e.set_corner_radii([-5.0, 50.0, 20.0, 0.0]);
    assert_eq!(props(&e, r), NodeProps::RoundedRect { radii: [0.0, 20.0, 20.0, 0.0] });
    e.set_corner_radii([1.0, f64::INFINITY, 1.0, 1.0]);
    assert_eq!(steps(&e), before + 2, "non-finite ignored");
    assert!(e.undo());
    assert_eq!(props(&e, r), NodeProps::RoundedRect { radii: [1.0, 2.0, 3.0, 4.0] });
    // The uniform setter still makes them all equal.
    e.set_corner_radius(5.0);
    assert_eq!(props(&e, r), NodeProps::RoundedRect { radii: [5.0; 4] });
}

#[test]
fn shape_commands_are_ignored_while_busy() {
    let (mut e, _) = board();
    let s = e.add_shape(ShapeKind::Star, Rect::new(100.0, 10.0, 160.0, 60.0)).unwrap();
    e.begin_move();
    e.set_point_count(9);
    e.set_star_ratio(0.2);
    assert_eq!(e.add_frame(Rect::new(0.0, 0.0, 50.0, 50.0)), None);
    e.end_drag();
    assert_eq!(props(&e, s), NodeProps::Star { points: 5, inner_ratio: 0.5 });
}
