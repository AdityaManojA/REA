//! Boolean operations, flatten, outline stroke and masks.

use super::*;
use kurbo::{Circle, PathEl, Point, Rect};
use rf_model::{Color, Document, Paint, Stroke, TextProps};

fn rect(x0: f64, y0: f64, x1: f64, y1: f64) -> BezPath {
    Rect::new(x0, y0, x1, y1).to_path(0.1)
}

fn circle(x: f64, y: f64, r: f64) -> BezPath {
    Circle::new((x, y), r).to_path(0.01)
}

fn area_of(p: &BezPath) -> f64 {
    p.area().abs()
}

fn close(got: f64, want: f64, rel: f64) {
    assert!((got - want).abs() <= want.abs() * rel + 1e-6, "got {got}, want {want}");
}

fn inside(p: &BezPath, x: f64, y: f64) -> bool {
    p.contains(Point::new(x, y))
}

#[test]
fn overlapping_squares_all_four_ops() {
    let (a, b) = (rect(0.0, 0.0, 100.0, 100.0), rect(50.0, 50.0, 150.0, 150.0));
    let paths = [a, b];
    let u = boolean_path(BoolOp::Union, &paths).unwrap();
    close(area_of(&u), 17_500.0, 1e-9);
    assert!(inside(&u, 10.0, 10.0) && inside(&u, 140.0, 140.0) && !inside(&u, 140.0, 10.0));
    let s = boolean_path(BoolOp::Subtract, &paths).unwrap();
    close(area_of(&s), 7_500.0, 1e-9);
    assert!(inside(&s, 10.0, 10.0) && !inside(&s, 75.0, 75.0) && !inside(&s, 140.0, 140.0));
    let i = boolean_path(BoolOp::Intersect, &paths).unwrap();
    close(area_of(&i), 2_500.0, 1e-9);
    assert!(inside(&i, 75.0, 75.0) && !inside(&i, 10.0, 10.0));
    let x = boolean_path(BoolOp::Exclude, &paths).unwrap();
    close(area_of(&x), 15_000.0, 1e-9);
    assert!(inside(&x, 10.0, 10.0) && inside(&x, 140.0, 140.0) && !inside(&x, 75.0, 75.0));
    // Straight edges stay straight: no curves in a result made of squares.
    assert!(u.elements().iter().all(|e| !matches!(e, PathEl::CurveTo(..))), "{u:?}");
}

#[test]
fn overlapping_circles_keep_curves_with_few_points() {
    // Lens of two r=50 circles 50 apart: 2r²acos(d/2r) − (d/2)√(4r²−d²).
    let (r, d) = (50.0_f64, 50.0_f64);
    let lens = 2.0 * r * r * (d / (2.0 * r)).acos() - d / 2.0 * (4.0 * r * r - d * d).sqrt();
    let disc = std::f64::consts::PI * r * r;
    let paths = [circle(0.0, 0.0, r), circle(d, 0.0, r)];
    let u = boolean_path(BoolOp::Union, &paths).unwrap();
    close(area_of(&u), 2.0 * disc - lens, 2e-3);
    let s = boolean_path(BoolOp::Subtract, &paths).unwrap();
    close(area_of(&s), disc - lens, 2e-3);
    assert!(inside(&s, -40.0, 0.0) && !inside(&s, 25.0, 0.0));
    let i = boolean_path(BoolOp::Intersect, &paths).unwrap();
    close(area_of(&i), lens, 2e-3);
    assert!(inside(&i, 25.0, 0.0) && !inside(&i, -40.0, 0.0));
    let x = boolean_path(BoolOp::Exclude, &paths).unwrap();
    close(area_of(&x), 2.0 * (disc - lens), 2e-3);
    assert!(!inside(&x, 25.0, 0.0) && inside(&x, 90.0, 0.0));
    // Refitted: curves, and far fewer points than the flattened polyline.
    assert!(u.elements().iter().any(|e| matches!(e, PathEl::CurveTo(..))));
    assert!(u.elements().len() < 40, "{} elements", u.elements().len());
}

#[test]
fn disjoint_and_nested_inputs() {
    let disjoint = [rect(0.0, 0.0, 10.0, 10.0), rect(20.0, 0.0, 30.0, 10.0)];
    close(area_of(&boolean_path(BoolOp::Union, &disjoint).unwrap()), 200.0, 1e-9);
    close(area_of(&boolean_path(BoolOp::Subtract, &disjoint).unwrap()), 100.0, 1e-9);
    close(area_of(&boolean_path(BoolOp::Exclude, &disjoint).unwrap()), 200.0, 1e-9);
    assert_eq!(boolean_path(BoolOp::Intersect, &disjoint), None, "nothing in common");
    // A small square inside a big one.
    let nested = [rect(0.0, 0.0, 100.0, 100.0), rect(40.0, 40.0, 60.0, 60.0)];
    close(area_of(&boolean_path(BoolOp::Union, &nested).unwrap()), 10_000.0, 1e-9);
    close(area_of(&boolean_path(BoolOp::Intersect, &nested).unwrap()), 400.0, 1e-9);
    for op in [BoolOp::Subtract, BoolOp::Exclude] {
        let ring = boolean_path(op, &nested).unwrap();
        // A hole: the outer boundary and the inner one wind opposite ways.
        close(area_of(&ring), 9_600.0, 1e-9);
        assert!(inside(&ring, 10.0, 10.0) && !inside(&ring, 50.0, 50.0), "{op:?}");
    }
    // The inner one first: subtracting the big one leaves nothing.
    assert_eq!(boolean_path(BoolOp::Subtract, &[rect(40.0, 40.0, 60.0, 60.0), rect(0.0, 0.0, 100.0, 100.0)]), None);
    // Three inputs fold left to right.
    let three = [rect(0.0, 0.0, 30.0, 10.0), rect(10.0, 0.0, 20.0, 10.0), rect(25.0, 0.0, 30.0, 10.0)];
    close(area_of(&boolean_path(BoolOp::Subtract, &three).unwrap()), 150.0, 1e-9);
    assert_eq!(boolean_path(BoolOp::Union, &[]), None);
}

fn solid(r: f32, g: f32, b: f32) -> Paint {
    Paint::Solid(Color { r, g, b, a: 1.0 })
}

fn shape(doc: &mut Document, parent: NodeId, kind: NodeKind, r: Rect, paint: Paint) -> NodeId {
    let mut n = NewNode::new(kind, "s", r.size());
    n.transform = Affine::translate(r.origin().to_vec2());
    n.fills.push(paint);
    let i = doc.children(parent).len();
    doc.insert(parent, i, n).unwrap()
}

/// An artboard holding [red square, blue ellipse, green square] and a text node.
fn scene() -> (Editor, [NodeId; 5]) {
    let mut doc = Document::new(1);
    let page = doc.first_page();
    let a = shape(&mut doc, page, NodeKind::Frame, Rect::new(0.0, 0.0, 400.0, 400.0), solid(1.0, 1.0, 1.0));
    let r = shape(&mut doc, a, NodeKind::RoundedRectangle, Rect::new(10.0, 10.0, 110.0, 110.0), solid(1.0, 0.0, 0.0));
    let e = shape(&mut doc, a, NodeKind::Ellipse, Rect::new(60.0, 10.0, 160.0, 110.0), solid(0.0, 0.0, 1.0));
    let g = shape(&mut doc, a, NodeKind::RoundedRectangle, Rect::new(300.0, 300.0, 350.0, 350.0), solid(0.0, 1.0, 0.0));
    let mut t = NewNode::new(NodeKind::Text, "t", Size::new(50.0, 20.0));
    t.props = NodeProps::Text(TextProps::new("hi", 12.0));
    let t = doc.insert(a, 3, t).unwrap();
    (Editor::new(doc), [a, r, e, g, t])
}

#[test]
fn a_boolean_replaces_its_inputs_with_one_vector_in_one_step() {
    let (mut ed, [a, r, e, g, _]) = scene();
    let before = ed.doc().clone();
    ed.select_ids(&[e, r], false);
    let u = ed.boolean_selection(BoolOp::Union).unwrap();
    let n = ed.doc().get(u).unwrap();
    assert_eq!((n.kind, n.parent, n.name.as_str()), (NodeKind::Vector, Some(a), "Union"));
    assert_eq!(n.fills, vec![solid(1.0, 0.0, 0.0)], "the bottom input's paint");
    assert_eq!(ed.doc().children(a), &[u, g, ed.doc().children(a)[2]], "where the front-most input was");
    assert!(ed.doc().get(r).is_none() && ed.doc().get(e).is_none());
    assert_eq!(ed.selection(), &[u]);
    let wb = rf_scene::world_bounds(ed.doc(), u).unwrap();
    assert!((wb.x0 - 10.0).abs() < 0.05 && (wb.x1 - 160.0).abs() < 0.05 && (wb.y1 - 110.0).abs() < 0.05, "{wb:?}");
    // The world shape: inside both, inside each, not outside.
    let hit = |x: f64, y: f64| rf_scene::hit_test(ed.doc(), Point::new(x, y), 0.0) == Some(u);
    assert!(hit(20.0, 20.0) && hit(150.0, 60.0) && !hit(155.0, 15.0));
    assert!(ed.undo());
    for id in [a, r, e, g] {
        assert_eq!(ed.doc().get(id), before.get(id), "undo restores {id:?}");
    }
    assert!(ed.doc().get(u).is_none());
    assert_eq!(ed.selection(), &[e, r]);
    assert!(ed.redo());
    assert!(ed.doc().get(u).is_some());
}

#[test]
fn groups_count_as_their_contents_and_refusals_change_nothing() {
    let (mut ed, [a, r, e, g, t]) = scene();
    ed.select_ids(&[r, e], false);
    let group = ed.group_selection().unwrap();
    ed.select_ids(&[group, g], false);
    let s = ed.boolean_selection(BoolOp::Subtract).unwrap();
    // The group (red square ∪ ellipse) minus the green square, which does not overlap it.
    let n = ed.doc().get(s).unwrap();
    assert_eq!(n.fills, vec![solid(1.0, 0.0, 0.0)], "the bottom group's first painted layer");
    let NodeProps::Vector { path } = &n.props else { panic!() };
    let disc = std::f64::consts::PI * 50.0 * 50.0;
    // Square 100², disc, overlap of the square's right half with the disc's left half.
    let overlap = 50.0 * 100.0 - (100.0 * 100.0 - disc) / 2.0;
    close(area_of(path), 10_000.0 + disc - overlap, 2e-3);
    let before = ed.doc().clone();
    for (sel, op, want) in [
        (vec![s], BoolOp::Union, ShapeError::NeedTwo),
        (vec![], BoolOp::Union, ShapeError::NothingSelected),
        (vec![s, t], BoolOp::Union, ShapeError::Text),
        (vec![s, a], BoolOp::Union, ShapeError::Artboard),
    ] {
        ed.select_ids(&sel, false);
        if sel.is_empty() {
            ed.clear_selection();
        }
        assert_eq!(ed.boolean_selection(op), Err(want), "{sel:?}");
    }
    // Disjoint inputs have no intersection.
    let mut doc = before.clone();
    let far = shape(&mut doc, a, NodeKind::Ellipse, Rect::new(380.0, 0.0, 390.0, 10.0), solid(0.0, 0.0, 0.0));
    ed.replace_document(doc.clone());
    ed.select_ids(&[s, far], false);
    assert_eq!(ed.boolean_selection(BoolOp::Intersect), Err(ShapeError::Empty));
    assert_eq!(ed.doc(), &doc);
    assert!(ShapeError::Text.to_string().contains("Text"));
}

#[test]
fn flatten_and_outline_stroke() {
    let (mut ed, [a, r, e, _, t]) = scene();
    ed.select_ids(&[r], false);
    let f = ed.flatten_selection().unwrap();
    let n = ed.doc().get(f).unwrap();
    assert_eq!((n.kind, n.fills.clone(), n.name.as_str()), (NodeKind::Vector, vec![solid(1.0, 0.0, 0.0)], "s"));
    assert_eq!(rf_scene::world_bounds(ed.doc(), f), Some(Rect::new(10.0, 10.0, 110.0, 110.0)));
    assert!(ed.undo());
    ed.select_ids(&[t], false);
    assert_eq!(ed.flatten_selection(), Err(ShapeError::Text));
    // Outline stroke: a 10-unit centred stroke on the ellipse becomes a ring above it, filled
    // with the stroke's paint; the ellipse keeps its fill and loses the stroke.
    let mut doc = ed.doc().clone();
    doc.get_mut(e).unwrap().strokes = vec![Stroke { paint: solid(0.0, 0.0, 0.0), width: 10.0, ..Default::default() }];
    ed.replace_document(doc);
    ed.select_ids(&[r], false);
    assert_eq!(ed.outline_stroke_selection(), Err(ShapeError::NoStroke));
    ed.select_ids(&[e], false);
    let made = ed.outline_stroke_selection().unwrap();
    assert_eq!(made.len(), 1);
    let ring = ed.doc().get(made[0]).unwrap();
    assert_eq!(ring.fills, vec![solid(0.0, 0.0, 0.0)]);
    let NodeProps::Vector { path } = &ring.props else { panic!() };
    let want = std::f64::consts::PI * (55.0 * 55.0 - 45.0 * 45.0);
    close(area_of(path), want, 5e-3);
    let kids = ed.doc().children(a);
    assert_eq!(kids.iter().position(|c| *c == made[0]), kids.iter().position(|c| *c == e).map(|i| i + 1), "just above");
    assert!(ed.doc().get(e).unwrap().strokes.is_empty());
    assert!(ed.undo());
    assert_eq!(ed.doc().get(e).unwrap().strokes.len(), 1);
    assert!(ed.doc().get(made[0]).is_none());
}

#[test]
fn arcs_flatten_and_combine_as_their_outline() {
    let (mut ed, [_, r, e, _, _]) = scene();
    let mut doc = ed.doc().clone();
    // A half donut: the lower half (0° to 180°, clockwise from the right) of the ring.
    doc.get_mut(e).unwrap().props = rf_model::ellipse_props(0.0, 180.0, 0.5);
    ed.replace_document(doc);
    ed.select_ids(&[e], false);
    let f = ed.flatten_selection().unwrap();
    let NodeProps::Vector { path } = &ed.doc().get(f).unwrap().props else { panic!() };
    let half_ring = std::f64::consts::PI * (50.0 * 50.0 - 25.0 * 25.0) / 2.0;
    close(area_of(path), half_ring, 5e-3);
    let hit = |ed: &Editor, id, x: f64, y: f64| rf_scene::hit_test(ed.doc(), Point::new(x, y), 0.0) == Some(id);
    assert!(hit(&ed, f, 110.0, 100.0) && !hit(&ed, f, 110.0, 65.0) && !hit(&ed, f, 150.0, 30.0), "ring, hole, missing half");
    assert!(ed.undo());
    // Union with the square: the donut's hole stays a hole where the square does not cover it.
    ed.select_ids(&[r, e], false);
    let u = ed.boolean_selection(BoolOp::Union).unwrap();
    assert!(hit(&ed, u, 20.0, 20.0) && hit(&ed, u, 150.0, 70.0) && !hit(&ed, u, 125.0, 65.0) && !hit(&ed, u, 150.0, 30.0));
}

#[test]
fn masks_toggle_as_one_step_and_refuse_what_has_no_outline() {
    let (mut ed, [a, r, e, _, t]) = scene();
    ed.select_ids(&[r], false);
    assert_eq!(ed.toggle_mask_selection(), Ok(true));
    assert!(ed.doc().get(r).unwrap().is_mask);
    assert_eq!(rf_scene::masks_of(ed.doc(), e), vec![r]);
    assert!(ed.undo());
    assert!(!ed.doc().get(r).unwrap().is_mask);
    assert!(ed.redo());
    assert_eq!(ed.toggle_mask_selection(), Ok(true), "all masks: turns them off");
    assert!(!ed.doc().get(r).unwrap().is_mask);
    assert_eq!(ed.set_mask(&[r], false), Ok(false), "unchanged");
    assert_eq!(ed.set_mask(&[t], true), Err(ShapeError::NotAShape));
    assert_eq!(ed.set_mask(&[a], true), Err(ShapeError::Artboard));
    assert_eq!(ed.set_mask(&[r, t], true), Err(ShapeError::NotAShape), "all or nothing");
    assert!(!ed.doc().get(r).unwrap().is_mask);
    // Copies keep the flag.
    assert_eq!(ed.set_mask(&[e], true), Ok(true));
    ed.select_ids(&[e], false);
    ed.duplicate_selection();
    let copy = ed.selection()[0];
    assert!(copy != e && ed.doc().get(copy).unwrap().is_mask);
}

fn count(p: &BezPath) -> (usize, usize) {
    let curves = p.elements().iter().filter(|e| matches!(e, PathEl::CurveTo(..) | PathEl::QuadTo(..))).count();
    let lines = p.elements().iter().filter(|e| matches!(e, PathEl::LineTo(..))).count();
    (curves, lines)
}

#[test]
fn curves_stay_curves_and_areas_are_analytic() {
    // Two circles of radius 50, centres 50 apart: lens = 2r²acos(d/2r) - d/2·sqrt(4r²-d²).
    let (a, b) = (Circle::new((0.0, 0.0), 50.0).to_path(0.01), Circle::new((50.0, 0.0), 50.0).to_path(0.01));
    let lens = 2.0 * 2500.0 * 0.5_f64.acos() - 25.0 * (10_000.0_f64 - 2500.0).sqrt();
    let disc = std::f64::consts::PI * 2500.0;
    let u = boolean_path(BoolOp::Union, &[a.clone(), b.clone()]).unwrap();
    close(area_of(&u), 2.0 * disc - lens, 1e-3);
    let (curves, lines) = count(&u);
    assert!(curves >= 2 && lines == 0 && u.elements().len() <= 16, "{curves} curves, {lines} lines, {} elements", u.elements().len());
    let i = boolean_path(BoolOp::Intersect, &[a.clone(), b.clone()]).unwrap();
    close(area_of(&i), lens, 1e-3);
    assert!(count(&i).1 == 0 && i.elements().len() <= 12);
    let x = boolean_path(BoolOp::Exclude, &[a, b]).unwrap();
    close(area_of(&x), 2.0 * (disc - lens), 1e-3);
}

#[test]
fn subtracting_a_circle_from_a_square_keeps_both_kinds_of_segment() {
    let s = boolean_path(BoolOp::Subtract, &[rect(0.0, 0.0, 100.0, 100.0), Circle::new((100.0, 50.0), 30.0).to_path(0.01)]).unwrap();
    // The square minus the half disc that sticks into it.
    close(area_of(&s), 10_000.0 - std::f64::consts::PI * 900.0 / 2.0, 1e-3);
    let (curves, lines) = count(&s);
    assert!(curves >= 1 && lines >= 3 && s.elements().len() <= 16, "{curves} curves, {lines} lines");
    assert!(inside(&s, 10.0, 50.0) && !inside(&s, 95.0, 50.0) && inside(&s, 95.0, 5.0));
}

#[test]
fn a_ring_from_two_circles_is_two_curved_contours() {
    let ring = boolean_path(BoolOp::Subtract, &[Circle::new((0.0, 0.0), 50.0).to_path(0.01), Circle::new((0.0, 0.0), 30.0).to_path(0.01)])
        .unwrap();
    close(area_of(&ring), std::f64::consts::PI * (2500.0 - 900.0), 1e-3);
    assert!(count(&ring).1 == 0 && ring.elements().len() <= 14, "{} elements", ring.elements().len());
    assert!(!inside(&ring, 0.0, 0.0) && inside(&ring, 40.0, 0.0));
}

#[test]
fn open_and_degenerate_inputs_are_filled_like_closed_ones() {
    let mut open = BezPath::new();
    open.move_to((0.0, 0.0));
    open.line_to((10.0, 0.0));
    open.line_to((10.0, 10.0));
    open.line_to((0.0, 10.0));
    open.move_to((50.0, 50.0));
    let u = boolean_path(BoolOp::Union, &[open, rect(5.0, 5.0, 20.0, 20.0)]).unwrap();
    close(area_of(&u), 100.0 + 225.0 - 25.0, 1e-9);
}
