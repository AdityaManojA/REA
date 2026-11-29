use super::*;
use crate::{Document, NewNode};
use kurbo::Size;

fn black() -> Paint {
    Paint::Solid(Color { r: 0.0, g: 0.0, b: 0.0, a: 1.0 })
}

fn node(kind: NodeKind, w: f64, h: f64) -> Node {
    let mut d = Document::new(1);
    let root = d.first_page();
    let id = d.insert(root, 0, NewNode::new(kind, "n", Size::new(w, h))).unwrap();
    d.get(id).unwrap().clone()
}

fn rect() -> Node {
    node(NodeKind::RoundedRectangle, 100.0, 50.0)
}

fn line(len: f64) -> Node {
    node(NodeKind::Line, len, 0.0)
}

fn with(f: impl FnOnce(&mut Stroke)) -> Stroke {
    let mut s = Stroke::new(black(), 10.0);
    f(&mut s);
    s
}

/// Area covered (non-zero) by sampling a unit grid over -20..120 x -20..70.
fn covered(p: &BezPath) -> f64 {
    let mut n = 0;
    for y in -20..70 {
        for x in -20..120 {
            n += usize::from(p.winding(Point::new(f64::from(x) + 0.5, f64::from(y) + 0.5)) != 0);
        }
    }
    n as f64
}

fn close(a: f64, b: f64) -> bool {
    (a - b).abs() < 0.05
}

#[test]
fn defaults_match_the_old_look_and_old_json_loads() {
    let s: Stroke = serde_json::from_str(r#"{"paint":{"Solid":{"r":0.0,"g":0.0,"b":0.0,"a":1.0}},"width":2.0}"#).unwrap();
    assert_eq!(s, Stroke::new(black(), 2.0));
    assert_eq!(s.kurbo_style(2.0), kurbo::Stroke::new(2.0), "round caps and joins, solid");
    let json = serde_json::to_string(&s).unwrap();
    assert!(!json.contains("align") && !json.contains("dashes") && !json.contains("miter"), "{json}");
    let full = with(|s| {
        s.align = StrokeAlign::Outside;
        s.dashes = vec![4.0, 2.0];
        s.end_arrow = ArrowHead::Triangle;
        s.sides = Some(StrokeSides::all(1.0));
    });
    assert_eq!(serde_json::from_str::<Stroke>(&serde_json::to_string(&full).unwrap()).unwrap(), full);
    assert_eq!(Stroke::default().width, 1.0);
}

#[test]
fn bounds_per_alignment_on_a_rectangle() {
    let mut n = rect();
    for (align, grow) in [(StrokeAlign::Inside, 0.0), (StrokeAlign::Center, 5.0), (StrokeAlign::Outside, 10.0)] {
        n.strokes = vec![with(|s| {
            s.align = align;
            s.join = StrokeJoin::Miter;
        })];
        let b = strokes_bounds(&n).unwrap();
        assert!(close(b.x0, -grow) && close(b.y0, -grow) && close(b.x1, 100.0 + grow) && close(b.y1, 50.0 + grow), "{align:?} {b:?}");
    }
    n.strokes[0].paint = black().with_style(1.0, false);
    assert_eq!(strokes_bounds(&n), None, "hidden strokes draw nothing");
}

#[test]
fn hit_region_per_alignment() {
    let n = rect();
    let at = |align, x: f64| stroke_contains(&n, &with(|s| s.align = align), Point::new(x, 25.0), 0.0);
    // The left edge is x = 0: inside covers 0..10, centre -5..5, outside -10..0.
    assert!(at(StrokeAlign::Inside, 8.0) && !at(StrokeAlign::Inside, -2.0));
    assert!(at(StrokeAlign::Center, 4.0) && at(StrokeAlign::Center, -4.0) && !at(StrokeAlign::Center, 7.0));
    assert!(at(StrokeAlign::Outside, -8.0) && !at(StrokeAlign::Outside, 2.0) && !at(StrokeAlign::Outside, -12.0));
    // Outline area: the centred band of a 100x50 rect at width 10 with mitred corners.
    let outline = stroke_outline(&n, &with(|s| s.join = StrokeJoin::Miter), 0.01);
    assert!((covered(&outline) - (110.0 * 60.0 - 90.0 * 40.0)).abs() < 60.0, "{}", covered(&outline));
}

#[test]
fn open_paths_are_always_centred() {
    let l = line(100.0);
    let s = with(|s| s.align = StrokeAlign::Inside);
    assert_eq!(effective_align(&l, &s), StrokeAlign::Center);
    assert_eq!(stroke_parts(&l, &s, 0.1).clip, StrokeClip::None);
    assert!(is_open_path(&l) && !is_open_path(&rect()));
}

#[test]
fn dashes_split_the_outline() {
    let l = line(100.0);
    let s = with(|s| {
        s.cap = StrokeCap::Butt;
        s.dashes = vec![10.0, 10.0];
    });
    let out = stroke_outline(&l, &s, 0.1);
    let pieces = out.elements().iter().filter(|e| matches!(e, PathEl::MoveTo(_))).count();
    assert_eq!(pieces, 5, "100 units of 10-on 10-off");
    assert!(!valid_dashes(&[4.0]) && !valid_dashes(&[4.0, 0.0]) && !valid_dashes(&[1.0; 9]) && valid_dashes(&[]));
    assert_eq!(parse_dashes("8, 4 2,4"), Some(vec![8.0, 4.0, 2.0, 4.0]));
    assert_eq!(parse_dashes(""), Some(vec![]));
    assert_eq!(parse_dashes("1, x"), None);
    assert_eq!(parse_dashes(&format_dashes(&[8.0, 4.5])), Some(vec![8.0, 4.5]));
}

#[test]
fn caps_extend_open_ends() {
    let l = line(100.0);
    let b = |cap| stroke_outline(&l, &with(|s| s.cap = cap), 0.01).bounding_box();
    assert!(close(b(StrokeCap::Butt).x0, 0.0) && close(b(StrokeCap::Butt).x1, 100.0));
    assert!(close(b(StrokeCap::Square).x0, -5.0) && close(b(StrokeCap::Round).x1, 105.0));
}

#[test]
fn arrowhead_tip_lands_on_the_end_and_shortens_the_shaft() {
    let l = line(100.0);
    for head in [ArrowHead::Triangle, ArrowHead::Line, ArrowHead::Circle, ArrowHead::Square] {
        let s = with(|s| {
            s.cap = StrokeCap::Butt;
            s.end_arrow = head;
        });
        let parts = stroke_parts(&l, &s, 0.01);
        let shaft = parts.centreline.bounding_box();
        assert!(close(shaft.x0, 0.0) && shaft.x1 < 100.0 - 1.0, "{head:?} shaft {shaft:?}");
        let tip = parts.filled.bounding_box();
        assert!(close(tip.x1, 100.0), "{head:?} tip {tip:?}");
        assert!(stroke_contains(&l, &s, Point::new(99.0, 0.0), 0.0), "{head:?}");
    }
    let s = with(|s| s.start_arrow = ArrowHead::Triangle);
    assert!(close(stroke_parts(&l, &s, 0.01).filled.bounding_box().x0, 0.0));
    assert!(stroke_parts(&rect(), &with(|s| s.end_arrow = ArrowHead::Triangle), 0.1).filled.elements().is_empty(), "closed shapes have no arrowheads");
}

#[test]
fn per_side_widths() {
    let mut n = rect();
    let sides = StrokeSides { top: 0.0, right: 4.0, bottom: 0.0, left: 10.0 };
    let s = with(|s| {
        s.align = StrokeAlign::Inside;
        s.sides = Some(sides);
    });
    let out = stroke_outline(&n, &s, 0.1);
    assert_eq!(covered(&out), 50.0 * 14.0);
    assert!(stroke_contains(&n, &s, Point::new(5.0, 25.0), 0.0) && !stroke_contains(&n, &s, Point::new(50.0, 1.0), 0.0));
    n.strokes = vec![s.clone()];
    assert_eq!(strokes_bounds(&n).unwrap(), Rect::new(0.0, 0.0, 100.0, 50.0));
    n.props = NodeProps::RoundedRect { radii: [4.0, 0.0, 0.0, 0.0] };
    assert!(!supports_sides(&n));
    assert!(stroke_parts(&n, &s, 0.1).filled.elements().is_empty(), "ignored with rounded corners");
    assert!(supports_sides(&node(NodeKind::Frame, 1.0, 1.0)) && !supports_sides(&node(NodeKind::Ellipse, 1.0, 1.0)));
}

#[test]
fn option_validation() {
    assert!(Stroke::new(black(), 1.0).options_valid());
    for bad in [
        with(|s| s.width = -1.0),
        with(|s| s.width = f64::NAN),
        with(|s| s.miter_limit = 0.5),
        with(|s| s.miter_limit = f64::INFINITY),
        with(|s| s.dashes = vec![1.0]),
        with(|s| s.dashes = vec![1.0, -1.0]),
        with(|s| s.dash_offset = f64::NAN),
        with(|s| s.sides = Some(StrokeSides { top: -1.0, ..StrokeSides::all(1.0) })),
    ] {
        assert!(!bad.options_valid(), "{bad:?}");
    }
}
