//! Clip content and selection through nested frames.

use super::*;
use rf_model::{Color, NewNode, Paint};

fn fill() -> Paint {
    Paint::Solid(Color { r: 0.0, g: 0.0, b: 0.0, a: 1.0 })
}

fn node(kind: NodeKind, x: f64, y: f64, w: f64, h: f64) -> NewNode {
    let mut n = NewNode::new(kind, "n", kurbo::Size::new(w, h));
    n.transform = Affine::translate((x, y));
    n.fills.push(fill());
    n
}

/// Artboard A (0,0 100x100) > frame F1 (10,10 50x50) > frame F2 (20,20 in F1, 20x20) >
/// rect R (10,10 in F2, 40x40: it overflows both frames).
fn nested() -> (Document, [NodeId; 4]) {
    let mut d = Document::new(1);
    let a = d.insert(d.first_page(), 0, node(NodeKind::Frame, 0.0, 0.0, 100.0, 100.0)).unwrap();
    let f1 = d.insert(a, 0, node(NodeKind::Frame, 10.0, 10.0, 50.0, 50.0)).unwrap();
    let f2 = d.insert(f1, 0, node(NodeKind::Frame, 20.0, 20.0, 20.0, 20.0)).unwrap();
    let r = d.insert(f2, 0, node(NodeKind::RoundedRectangle, 10.0, 10.0, 40.0, 40.0)).unwrap();
    (d, [a, f1, f2, r])
}

#[test]
fn new_frames_clip_and_other_nodes_do_not() {
    let (d, [a, f1, f2, r]) = nested();
    assert!([a, f1, f2].iter().all(|id| clips(d.get(*id).unwrap())));
    assert!(!clips(d.get(r).unwrap()));
}

#[test]
fn clipped_away_parts_are_not_hit() {
    let (mut d, [a, f1, f2, r]) = nested();
    let at = |x: f64, y: f64| Point::new(x, y);
    // R spans world 40..80; F2 spans 30..50, F1 10..60.
    assert_eq!(hit_test(&d, at(45.0, 45.0), 0.0), Some(r), "inside every frame");
    assert_eq!(hit_test(&d, at(55.0, 55.0), 0.0), Some(f1), "R is clipped by F2: F1's fill is hit");
    assert!(clipped_out(&d, r, at(55.0, 55.0)) && !clipped_out(&d, r, at(45.0, 45.0)));
    // F2 stops clipping: R shows up to F1's edge, not beyond.
    d.get_mut(f2).unwrap().clips_content = false;
    assert_eq!(hit_test(&d, at(55.0, 55.0), 0.0), Some(r));
    assert_eq!(hit_test(&d, at(70.0, 70.0), 0.0), None, "clipped by F1; the artboard's interior is canvas");
    d.get_mut(f1).unwrap().clips_content = false;
    assert_eq!(hit_test(&d, at(70.0, 70.0), 0.0), Some(r));
    // The artboard clips too.
    d.get_mut(r).unwrap().transform = Affine::translate((60.0, 60.0));
    assert_eq!(hit_test(&d, at(105.0, 105.0), 0.0), None);
    d.get_mut(a).unwrap().clips_content = false;
    assert_eq!(hit_test(&d, at(105.0, 105.0), 0.0), Some(r));
}

#[test]
fn rounded_frames_clip_to_their_corners() {
    let mut d = Document::new(1);
    let mut f = node(NodeKind::Frame, 0.0, 0.0, 100.0, 100.0);
    f.props = NodeProps::RoundedRect { radii: [40.0; 4] };
    let a = d.insert(d.first_page(), 0, f).unwrap();
    let r = d.insert(a, 0, node(NodeKind::RoundedRectangle, 0.0, 0.0, 100.0, 100.0)).unwrap();
    assert_eq!(hit_test(&d, Point::new(3.0, 3.0), 0.0), None, "outside the rounded corner");
    assert_eq!(hit_test(&d, Point::new(50.0, 3.0), 0.0), Some(r));
}

#[test]
fn clicks_select_one_level_at_a_time_and_ctrl_the_deepest() {
    let (mut d, [a, f1, f2, r]) = nested();
    let p = Point::new(45.0, 45.0);
    assert_eq!(select_target(&d, p, 0.0, None, false), Some(f1), "the artboard's child");
    assert_eq!(select_target(&d, p, 0.0, Some(f1), false), Some(f2));
    assert_eq!(select_target(&d, p, 0.0, Some(f2), false), Some(r));
    assert_eq!(select_target(&d, p, 0.0, None, true), Some(r));
    assert!(is_container(&d, f1) && is_container(&d, f2) && !is_container(&d, a));
    // A group inside a nested frame is taken as a whole.
    let g = d.insert(f2, 1, NewNode::new(NodeKind::Group, "g", kurbo::Size::ZERO)).unwrap();
    let gr = d.insert(g, 0, node(NodeKind::RoundedRectangle, 0.0, 0.0, 5.0, 5.0)).unwrap();
    let q = Point::new(32.0, 32.0);
    assert_eq!(select_target(&d, q, 0.0, Some(f2), false), Some(g));
    assert_eq!(select_target(&d, q, 0.0, Some(g), false), Some(gr));
    assert_eq!(select_target(&d, q, 0.0, None, true), Some(gr));
}
