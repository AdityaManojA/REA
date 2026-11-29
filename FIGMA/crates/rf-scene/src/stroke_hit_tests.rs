//! Hit-testing and visual bounds follow the drawn stroke.

use super::*;
use rf_model::{Color, NewNode, Paint, Stroke, StrokeAlign};

fn doc(align: StrokeAlign) -> (Document, NodeId) {
    let mut d = Document::new(1);
    let mut n = NewNode::new(NodeKind::RoundedRectangle, "r", kurbo::Size::new(100.0, 100.0));
    n.transform = Affine::translate((50.0, 50.0));
    let mut s = Stroke::new(Paint::Solid(Color { r: 0.0, g: 0.0, b: 0.0, a: 1.0 }), 10.0);
    s.align = align;
    n.strokes.push(s);
    let id = d.insert(d.first_page(), 0, n).unwrap();
    (d, id)
}

#[test]
fn hit_testing_matches_each_alignment() {
    // Left edge at world x = 50; no fill, zero tolerance.
    for (align, hits, misses) in [
        (StrokeAlign::Inside, [52.0, 58.0], [47.0, 62.0]),
        (StrokeAlign::Center, [46.0, 54.0], [43.0, 57.0]),
        (StrokeAlign::Outside, [42.0, 48.0], [38.0, 53.0]),
    ] {
        let (d, id) = doc(align);
        for x in hits {
            assert_eq!(hit_test(&d, Point::new(x, 100.0), 0.0), Some(id), "{align:?} x={x}");
        }
        for x in misses {
            assert_eq!(hit_test(&d, Point::new(x, 100.0), 0.0), None, "{align:?} x={x}");
        }
    }
}

#[test]
fn visual_bounds_include_the_stroke_and_world_bounds_do_not() {
    for (align, grow) in [(StrokeAlign::Inside, 0.0), (StrokeAlign::Center, 5.0), (StrokeAlign::Outside, 10.0)] {
        let (d, id) = doc(align);
        assert_eq!(world_bounds(&d, id), Some(Rect::new(50.0, 50.0, 150.0, 150.0)));
        let v = visual_bounds(&d, id).unwrap();
        assert!((v.x0 - (50.0 - grow)).abs() < 0.1 && (v.x1 - (150.0 + grow)).abs() < 0.1, "{align:?} {v:?}");
    }
}
