//! A fixed document with one node of each drawable kind, used by the app and tests.

use kurbo::{Affine, BezPath, Size};
use rf_model::{Color, Document, NewNode, NodeId, NodeKind, NodeProps, Paint, Stroke, TextProps};

fn solid(r: f32, g: f32, b: f32) -> Paint {
    Paint::Solid(Color { r, g, b, a: 1.0 })
}

fn stroke(r: f32, g: f32, b: f32, width: f64) -> Stroke {
    Stroke { paint: solid(r, g, b), width, ..Default::default() }
}

fn add(doc: &mut Document, parent: NodeId, node: NewNode) -> NodeId {
    let index = doc.children(parent).len();
    doc.insert(parent, index, node)
        .expect("demo document parent exists and index is in range")
}

fn node(kind: NodeKind, name: &str, x: f64, y: f64, w: f64, h: f64) -> NewNode {
    let mut n = NewNode::new(kind, name, Size::new(w, h));
    n.transform = Affine::translate((x, y));
    n
}

pub fn demo_document() -> Document {
    let mut doc = Document::new(1);
    let root = doc.first_page();

    let mut frame = node(NodeKind::Frame, "Artboard", 0.0, 0.0, 900.0, 600.0);
    frame.fills = vec![solid(1.0, 1.0, 1.0)];
    frame.strokes = vec![stroke(0.75, 0.75, 0.78, 1.0)];
    let frame = add(&mut doc, root, frame);

    let mut rr = node(NodeKind::RoundedRectangle, "Rounded rectangle", 40.0, 40.0, 220.0, 140.0);
    rr.props = NodeProps::RoundedRect { radii: [24.0, 24.0, 8.0, 8.0] };
    rr.fills = vec![solid(0.90, 0.22, 0.21)];
    add(&mut doc, frame, rr);

    let mut ellipse = node(NodeKind::Ellipse, "Ellipse", 320.0, 40.0, 220.0, 140.0);
    ellipse.fills = vec![solid(0.12, 0.47, 0.90)];
    ellipse.strokes = vec![stroke(0.05, 0.20, 0.45, 4.0)];
    add(&mut doc, frame, ellipse);

    let mut star = node(NodeKind::Star, "Star", 600.0, 30.0, 170.0, 170.0);
    star.props = NodeProps::Star { points: 5, inner_ratio: 0.45 };
    star.fills = vec![solid(0.98, 0.76, 0.18)];
    star.strokes = vec![stroke(0.55, 0.40, 0.0, 3.0)];
    add(&mut doc, frame, star);

    let mut poly = node(NodeKind::RegularPolygon, "Hexagon", 40.0, 240.0, 180.0, 160.0);
    poly.props = NodeProps::RegularPolygon { sides: 6 };
    poly.fills = vec![solid(0.20, 0.66, 0.33)];
    add(&mut doc, frame, poly);

    // Lines are horizontal in local space; direction lives in the transform.
    let run = kurbo::Vec2::new(200.0, 140.0);
    let mut line = node(NodeKind::Line, "Line", 260.0, 250.0, run.hypot(), 0.0);
    line.transform *= Affine::rotate(run.atan2());
    line.strokes = vec![stroke(0.15, 0.15, 0.15, 6.0)];
    add(&mut doc, frame, line);

    let mut path = BezPath::new();
    path.move_to((0.0, 80.0));
    path.curve_to((40.0, -20.0), (120.0, 180.0), (180.0, 60.0));
    path.quad_to((200.0, 140.0), (90.0, 150.0));
    path.close_path();
    let mut vector = node(NodeKind::Vector, "Vector", 500.0, 240.0, 200.0, 160.0);
    vector.props = NodeProps::Vector { path };
    vector.fills = vec![solid(0.56, 0.27, 0.68)];
    vector.strokes = vec![stroke(0.25, 0.08, 0.35, 2.0)];
    add(&mut doc, frame, vector);

    // Text box: wraps at 560; height measured from the system font (an estimate without one).
    let title = TextProps { auto_resize: rf_model::TextAutoResize::Height, ..TextProps::new("rf \u{2014} a small vector editor", 40.0) };
    let box_size = crate::measure_text(&title, 560.0);
    let mut text = node(NodeKind::Text, "Title", 40.0, 450.0, box_size.width, box_size.height);
    text.props = NodeProps::Text(title);
    text.fills = vec![solid(0.10, 0.10, 0.12)];
    add(&mut doc, frame, text);

    // Nested groups, each rotated, to exercise transform composition.
    let mut outer = node(NodeKind::Group, "Rotated group", 760.0, 420.0, 0.0, 0.0);
    outer.transform *= Affine::rotate(20f64.to_radians());
    let outer = add(&mut doc, frame, outer);
    let mut inner = node(NodeKind::Group, "Nested group", 0.0, 0.0, 0.0, 0.0);
    inner.transform = Affine::rotate(25f64.to_radians());
    let inner = add(&mut doc, outer, inner);
    let mut a = node(NodeKind::RoundedRectangle, "Nested square", -40.0, -40.0, 80.0, 80.0);
    a.props = NodeProps::RoundedRect { radii: [10.0; 4] };
    a.fills = vec![solid(0.0, 0.62, 0.62)];
    add(&mut doc, inner, a);
    let mut b = node(NodeKind::Ellipse, "Nested dot", 50.0, -15.0, 30.0, 30.0);
    b.fills = vec![solid(0.95, 0.45, 0.10)];
    add(&mut doc, inner, b);

    doc
}
