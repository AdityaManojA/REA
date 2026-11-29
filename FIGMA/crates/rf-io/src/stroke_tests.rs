//! Stroke options on disk and on the clipboard.

use super::*;
use kurbo::Size;
use rf_model::{ArrowHead, Color, NewNode, NodeKind, Stroke, StrokeAlign, StrokeCap, StrokeJoin, StrokeSides};
use serde_json::{json, Value};

fn black() -> Paint {
    Paint::Solid(Color { r: 0.0, g: 0.0, b: 0.0, a: 1.0 })
}

fn doc_with(s: Stroke) -> Document {
    let mut d = Document::new(1);
    let root = d.first_page();
    let mut n = NewNode::new(NodeKind::RoundedRectangle, "r", Size::new(10.0, 10.0));
    n.strokes.push(s);
    d.insert(root, 0, n).unwrap();
    d
}

fn first_stroke(d: &Document) -> Stroke {
    d.get(d.children(d.first_page())[0]).unwrap().strokes[0].clone()
}

#[test]
fn stroke_options_round_trip() {
    let mut s = Stroke::new(black(), 3.0);
    s.align = StrokeAlign::Outside;
    s.cap = StrokeCap::Square;
    s.join = StrokeJoin::Miter;
    s.miter_limit = 10.0;
    s.dashes = vec![8.0, 4.0, 2.0, 4.0];
    s.dash_offset = 1.5;
    s.start_arrow = ArrowHead::Circle;
    s.end_arrow = ArrowHead::Line;
    s.sides = Some(StrokeSides { top: 1.0, right: 2.0, bottom: 3.0, left: 4.0 });
    let back = document_from_str(&document_to_string(&doc_with(s.clone())).unwrap()).unwrap();
    assert_eq!(first_stroke(&back), s);
    let clip = clipboard_to_string(&doc_with(s.clone())).unwrap();
    assert_eq!(first_stroke(&clipboard_from_str(&clip).unwrap().unwrap()), s);
}

#[test]
fn old_strokes_without_options_load_with_the_old_look() {
    let text = document_to_string(&doc_with(Stroke::new(black(), 2.0))).unwrap();
    assert!(!text.contains("align") && !text.contains("miter"), "default options are not written");
    // A stroke exactly as files wrote it before the options existed.
    let mut v: Value = serde_json::from_str(&text).unwrap();
    let nodes = v["document"]["nodes"].as_array_mut().unwrap();
    let n = nodes.iter_mut().find(|n| n["strokes"].as_array().is_some_and(|s| !s.is_empty())).unwrap();
    n["strokes"] = json!([{"paint": {"Solid": {"r": 0.0, "g": 0.0, "b": 0.0, "a": 1.0}}, "width": 2.0}]);
    let d = document_from_str(&v.to_string()).unwrap();
    assert_eq!(first_stroke(&d), Stroke::new(black(), 2.0));
    assert_eq!(first_stroke(&d).kurbo_style(2.0), kurbo::Stroke::new(2.0));
}

#[test]
fn invalid_stroke_options_are_rejected_on_load() {
    let base: Value = serde_json::from_str(&document_to_string(&doc_with(Stroke::new(black(), 2.0))).unwrap()).unwrap();
    for (field, value) in [
        ("miter_limit", json!(0.5)),
        ("dashes", json!([4.0])),
        ("dashes", json!([4.0, -1.0])),
        ("dashes", json!([1.0, 1.0, 1.0, 1.0, 1.0, 1.0, 1.0, 1.0, 1.0])),
        ("dash_offset", json!(1e300)),
        ("sides", json!({"top": -1.0, "right": 0.0, "bottom": 0.0, "left": 0.0})),
        ("width", json!(1e9)),
    ] {
        let mut v = base.clone();
        let nodes = v["document"]["nodes"].as_array_mut().unwrap();
        let n = nodes.iter_mut().find(|n| n["strokes"].as_array().is_some_and(|s| !s.is_empty())).unwrap();
        n["strokes"][0][field] = value.clone();
        let r = document_from_str(&v.to_string());
        assert!(matches!(r, Err(IoError::Invalid(_))), "{field} = {value}: {r:?}");
    }
    let mut v = base;
    let nodes = v["document"]["nodes"].as_array_mut().unwrap();
    let n = nodes.iter_mut().find(|n| n["strokes"].as_array().is_some_and(|s| !s.is_empty())).unwrap();
    n["strokes"][0]["cap"] = json!("Pointy");
    assert!(matches!(document_from_str(&v.to_string()), Err(IoError::Parse(_))), "unknown cap");
}

#[test]
fn export_bounds_include_the_whole_stroke() {
    let mut s = Stroke::new(black(), 4.0);
    s.align = StrokeAlign::Outside;
    s.join = StrokeJoin::Miter;
    let b = export_bounds(&doc_with(s)).unwrap();
    assert!((b.x0 + 4.0).abs() < 0.05 && (b.x1 - 14.0).abs() < 0.05, "{b:?}");
}
