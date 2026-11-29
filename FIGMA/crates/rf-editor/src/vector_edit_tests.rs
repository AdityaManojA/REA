//! Point editing: the anchor model's maths and the editor commands that store paths.

use super::*;
use kurbo::{Rect, Shape};
use rf_model::Document;

fn pt(x: f64, y: f64) -> Point {
    Point::new(x, y)
}

fn square() -> BezPath {
    let mut p = BezPath::new();
    p.move_to((0.0, 0.0));
    p.line_to((100.0, 0.0));
    p.line_to((100.0, 100.0));
    p.line_to((0.0, 100.0));
    p.close_path();
    p
}

fn r(sub: usize, index: usize) -> PointRef {
    PointRef { sub, index }
}

#[test]
fn paths_round_trip_through_anchors() {
    let mut p = square();
    p.move_to((200.0, 0.0));
    p.curve_to((210.0, -20.0), (240.0, -20.0), (250.0, 0.0));
    p.quad_to((260.0, 30.0), (200.0, 0.0));
    p.close_path();
    let v = VectorPath::from_bez(&p);
    assert_eq!(v.subpaths.len(), 2);
    assert_eq!(v.len(), 6, "the explicit segment back to the start is folded into the first anchor");
    assert!(v.subpaths.iter().all(|s| s.closed));
    let back = v.to_bez();
    // Same geometry: the area and bounds of each subpath agree (the quad became a cubic).
    assert!((back.area() - p.area()).abs() < 1e-9, "{back:?}");
    let (a, b) = (back.bounding_box(), p.bounding_box());
    assert!((a.x0 - b.x0).abs() + (a.y0 - b.y0).abs() + (a.x1 - b.x1).abs() + (a.y1 - b.y1).abs() < 1e-9, "{a:?} {b:?}");
    assert_eq!(VectorPath::from_bez(&back), v, "stable");
    // Plain polylines come back element for element.
    assert_eq!(VectorPath::from_bez(&square()).to_bez(), square());
    // Smooth anchors are detected from opposite handles.
    let mut s = BezPath::new();
    s.move_to((0.0, 0.0));
    s.curve_to((0.0, 0.0), (40.0, -10.0), (50.0, 0.0));
    s.curve_to((60.0, 10.0), (100.0, 0.0), (100.0, 0.0));
    let v = VectorPath::from_bez(&s);
    assert!(v.subpaths[0].anchors[1].smooth && !v.subpaths[0].anchors[0].smooth);
    assert_eq!(v.subpaths[0].anchors[0].h_out, None, "a handle on its anchor is none");
}

#[test]
fn moving_handles_mirrors_smooth_points_and_alt_breaks_symmetry() {
    let mut s = BezPath::new();
    s.move_to((0.0, 0.0));
    s.curve_to((0.0, 0.0), (40.0, 0.0), (50.0, 0.0));
    s.curve_to((60.0, 0.0), (100.0, 0.0), (100.0, 0.0));
    let mut v = VectorPath::from_bez(&s);
    v.move_handle(r(0, 1), Part::Out, pt(50.0, 20.0), false);
    let a = v.subpaths[0].anchors[1];
    assert_eq!((a.h_out, a.h_in, a.smooth), (Some(pt(50.0, 20.0)), Some(pt(50.0, -20.0)), true), "mirrored");
    v.move_handle(r(0, 1), Part::In, pt(30.0, 0.0), true);
    let a = v.subpaths[0].anchors[1];
    assert_eq!((a.h_in, a.h_out, a.smooth), (Some(pt(30.0, 0.0)), Some(pt(50.0, 20.0)), false), "Alt: only this one, now a corner");
    // Moving an anchor carries its handles.
    v.move_anchors(&[r(0, 1)], Vec2::new(5.0, 5.0));
    let a = v.subpaths[0].anchors[1];
    assert_eq!((a.p, a.h_in, a.h_out), (pt(55.0, 5.0), Some(pt(35.0, 5.0)), Some(pt(55.0, 25.0))));
}

#[test]
fn inserting_on_a_segment_keeps_the_shape() {
    let mut v = VectorPath::from_bez(&square());
    let hit = v.hit_segment(pt(50.0, 1.0), 2.0).unwrap();
    assert_eq!((hit.sub, hit.index), (0, 0));
    let new = v.insert(hit).unwrap();
    assert_eq!(new, r(0, 1));
    assert!((v.subpaths[0].anchors[1].p - pt(50.0, 0.0)).hypot() < 1e-9);
    assert!(!v.subpaths[0].anchors[1].smooth, "a corner on a straight segment");
    // The closing segment (last → first) inserts at the end.
    let hit = v.hit_segment(pt(0.0, 50.0), 2.0).unwrap();
    assert_eq!(v.insert(hit), Some(r(0, 5)));
    assert!((v.to_bez().area().abs() - 10_000.0).abs() < 1e-6);
    // A curve is split exactly (de Casteljau): same points along it, new point smooth.
    let mut c = BezPath::new();
    c.move_to((0.0, 0.0));
    c.curve_to((0.0, 50.0), (100.0, 50.0), (100.0, 0.0));
    let before = c.clone();
    let mut v = VectorPath::from_bez(&c);
    let mid = kurbo::CubicBez::new(pt(0.0, 0.0), pt(0.0, 50.0), pt(100.0, 50.0), pt(100.0, 0.0)).eval(0.5);
    let hit = v.hit_segment(mid, 0.5).unwrap();
    assert!((hit.t - 0.5).abs() < 1e-6);
    v.insert(hit).unwrap();
    let a = v.subpaths[0].anchors[1];
    assert!(a.smooth && (a.p - mid).hypot() < 1e-6);
    let after = v.to_bez();
    for t in [0.1, 0.3, 0.7, 0.9] {
        let p = kurbo::CubicBez::new(pt(0.0, 0.0), pt(0.0, 50.0), pt(100.0, 50.0), pt(100.0, 0.0)).eval(t);
        let d = after.segments().map(|s| s.nearest(p, 1e-9).distance_sq).fold(f64::INFINITY, f64::min);
        assert!(d < 1e-12, "t={t}: {d}");
    }
    assert!((after.bounding_box().area() - before.bounding_box().area()).abs() < 1e-9);
    assert_eq!(v.hit_segment(pt(50.0, 80.0), 2.0), None, "far from every segment");
}

#[test]
fn deleting_points_and_toggling_smooth() {
    let mut v = VectorPath::from_bez(&square());
    v.delete(&[r(0, 1)]);
    assert_eq!(v.len(), 3);
    assert!(v.subpaths[0].closed, "still a closed triangle");
    assert_eq!(v.to_bez().area().abs(), 5_000.0);
    v.delete(&[r(0, 0), r(0, 1)]);
    assert_eq!(v.len(), 0, "one point left is no path");
    // Double-click toggles: a corner gets opposite handles a third of the way to its
    // neighbours along their line; again: back to a corner.
    let mut v = VectorPath::from_bez(&square());
    v.toggle_smooth(r(0, 1));
    let a = v.subpaths[0].anchors[1];
    assert!(a.smooth);
    let (i, o) = (a.h_in.unwrap() - a.p, a.h_out.unwrap() - a.p);
    assert!(i.cross(o).abs() < 1e-9 && i.dot(o) < 0.0, "opposite");
    assert!((i.hypot() - 100.0 / 3.0).abs() < 1e-9 && (o.hypot() - 100.0 / 3.0).abs() < 1e-9);
    v.toggle_smooth(r(0, 1));
    assert_eq!(v, VectorPath::from_bez(&square()));
    // Hits: handles of the shown set first, then the nearest anchor.
    let mut v = VectorPath::from_bez(&square());
    v.toggle_smooth(r(0, 2));
    let shown = v.shown_handles(&[r(0, 2)]);
    assert_eq!(shown.len(), 2);
    let (_, part, h) = shown[0];
    assert_eq!(v.hit(h, 1.0, &shown), Some((r(0, 2), part)));
    assert_eq!(v.hit(pt(99.0, 1.0), 3.0, &shown), Some((r(0, 1), Part::Anchor)));
    assert_eq!(v.hit(pt(50.0, 50.0), 3.0, &shown), None);
}

/// A page holding vector V: a 100×100 square at (20,30) rotated 30°.
fn rotated() -> (Editor, NodeId) {
    let mut doc = Document::new(1);
    let mut n = NewNode::new(NodeKind::Vector, "V", Size::new(100.0, 100.0));
    n.props = NodeProps::Vector { path: square() };
    n.transform = Affine::translate((20.0, 30.0)) * Affine::rotate(0.5);
    n.fills.push(Paint::Solid(Color { r: 1.0, g: 0.0, b: 0.0, a: 1.0 }));
    let id = doc.insert(doc.first_page(), 0, n).unwrap();
    (Editor::new(doc), id)
}

fn world_points(e: &Editor, id: NodeId) -> Vec<Point> {
    let t = rf_scene::world_transform(e.doc(), id).unwrap();
    let (v, _) = e.vector_path(id).unwrap();
    v.refs().map(|r| t * v.anchor(r).unwrap().p).collect()
}

#[test]
fn storing_an_edited_path_keeps_the_shape_in_place_and_bounds_tight() {
    let (mut e, id) = rotated();
    let before = world_points(&e, id);
    let (mut v, frame) = e.vector_path(id).unwrap();
    // Drag the first point up and left, out of the old bounds.
    v.move_anchors(&[r(0, 0)], Vec2::new(-30.0, -10.0));
    assert!(e.set_vector_path(id, frame, &v.to_bez()));
    let n = e.doc().get(id).unwrap();
    let NodeProps::Vector { path } = &n.props else { panic!() };
    let bb = path.bounding_box();
    assert!(bb.origin().distance(Point::ORIGIN) < 1e-9, "path starts at the node's origin: {bb:?}");
    assert!((n.size.width - bb.width()).abs() < 1e-9 && (n.size.height - bb.height()).abs() < 1e-9, "size is the path's");
    let after = world_points(&e, id);
    let moved = (Affine::rotate(0.5) * Point::new(-30.0, -10.0)).to_vec2();
    assert!((after[0] - (before[0] + moved)).hypot() < 1e-9, "the dragged point went where it was dragged");
    for k in 1..4 {
        assert!((after[k] - before[k]).hypot() < 1e-9, "point {k} did not move on screen");
    }
    // One undo step, and undo puts the old geometry back.
    assert!(e.undo());
    assert_eq!(world_points(&e, id), before);
    assert_eq!(e.doc().get(id).unwrap().size, Size::new(100.0, 100.0));
    assert!(e.redo());
    assert_eq!(world_points(&e, id), after);
}

#[test]
fn a_drag_session_is_one_undo_step_and_bad_input_is_refused() {
    let (mut e, id) = rotated();
    let (v0, frame) = e.vector_path(id).unwrap();
    let steps = e.undo.len();
    e.begin_paint_edit();
    for k in 1..=5 {
        let mut v = v0.clone();
        v.move_anchors(&[r(0, 2)], Vec2::new(k as f64 * 4.0, 0.0));
        assert!(e.set_vector_path(id, frame, &v.to_bez()));
    }
    e.end_paint_edit();
    assert_eq!(e.undo.len(), steps + 1, "the whole drag is one step");
    // Refused: not a vector, a non-invertible frame, non-finite points.
    let mut doc = e.doc().clone();
    let rect = doc.insert(doc.first_page(), 1, NewNode::new(NodeKind::RoundedRectangle, "r", Size::new(5.0, 5.0))).unwrap();
    e.replace_document(doc);
    assert!(!e.set_vector_path(rect, Affine::IDENTITY, &square()));
    assert!(!e.set_vector_path(id, Affine::scale(0.0), &square()));
    let mut bad = square();
    bad.line_to((f64::NAN, 0.0));
    assert!(!e.set_vector_path(id, frame, &bad));
    assert!(e.vector_path(rect).is_none());
}

#[test]
fn the_pen_result_is_a_normal_vector_node() {
    let mut doc = Document::new(1);
    let mut a = NewNode::new(NodeKind::Frame, "A", Size::new(400.0, 300.0));
    a.transform = Affine::translate((100.0, 100.0));
    let a = doc.insert(doc.first_page(), 0, a).unwrap();
    let mut e = Editor::new(doc);
    // Closed, on the artboard: grey fill, inside the artboard, world position kept.
    let mut tri = BezPath::new();
    tri.move_to((150.0, 150.0));
    tri.line_to((250.0, 150.0));
    tri.line_to((200.0, 220.0));
    tri.close_path();
    let id = e.add_vector(&tri).unwrap();
    let n = e.doc().get(id).unwrap();
    assert_eq!((n.kind, n.parent, n.name.as_str(), n.fills.len(), n.strokes.len()), (NodeKind::Vector, Some(a), "Vector 1", 1, 0));
    assert_eq!(rf_scene::world_bounds(e.doc(), id), Some(Rect::new(150.0, 150.0, 250.0, 220.0)));
    assert_eq!(n.size, Size::new(100.0, 70.0));
    assert_eq!(e.selection(), &[id]);
    // Open, on the canvas: a black stroke, no fill.
    let mut line = BezPath::new();
    line.move_to((-50.0, 0.0));
    line.curve_to((-40.0, -20.0), (-10.0, -20.0), (0.0, 0.0));
    let open = e.add_vector(&line).unwrap();
    let n = e.doc().get(open).unwrap();
    assert_eq!((n.parent, n.fills.len(), n.strokes.len()), (Some(e.current_page()), 0, 1));
    // One step each.
    assert!(e.undo());
    assert!(e.doc().get(open).is_none() && e.doc().get(id).is_some());
    let mut one = BezPath::new();
    one.move_to((0.0, 0.0));
    assert_eq!(e.add_vector(&one), None, "a single point");
}
