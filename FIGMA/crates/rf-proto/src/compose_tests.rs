use kurbo::{Affine, Point, Rect, Size, Vec2};
use rf_model::{Color, Document, NewNode, NodeId, NodeKind, NodeProps, Paint};

use super::*;

fn add(doc: &mut Document, parent: NodeId, name: &str, x: f64, y: f64, w: f64) -> NodeId {
    let mut n = NewNode::new(NodeKind::RoundedRectangle, name, Size::new(w, w));
    n.transform = Affine::translate((x, y));
    n.fills = vec![Paint::Solid(Color {
        r: 0.0,
        g: 0.0,
        b: 0.0,
        a: 1.0,
    })];
    let i = doc.children(parent).len();
    doc.insert(parent, i, n).unwrap()
}

fn screen(doc: &mut Document, name: &str) -> NodeId {
    let page = doc.first_page();
    let mut n = NewNode::new(NodeKind::Frame, name, Size::new(400.0, 400.0));
    n.transform = Affine::translate((1000.0, 1000.0));
    let i = doc.children(page).len();
    doc.insert(page, i, n).unwrap()
}

fn names(d: &Display, parent: NodeId) -> Vec<(String, f32)> {
    d.doc
        .children(parent)
        .iter()
        .map(|c| d.doc.get(*c).unwrap())
        .map(|n| (n.name.clone(), n.opacity))
        .collect()
}

#[test]
fn layers_match_by_name_and_place() {
    let mut doc = Document::new(1);
    let (a, b) = (screen(&mut doc, "A"), screen(&mut doc, "B"));
    let a1 = add(&mut doc, a, "Dot", 0.0, 0.0, 10.0);
    let a2 = add(&mut doc, a, "Dot", 50.0, 0.0, 10.0);
    add(&mut doc, a, "Gone", 0.0, 0.0, 10.0);
    let b0 = add(&mut doc, b, "New", 0.0, 0.0, 10.0);
    let b1 = add(&mut doc, b, "Dot", 100.0, 0.0, 10.0);
    let b2 = add(&mut doc, b, "Dot", 200.0, 0.0, 10.0);
    let mut pairs = HashMap::new();
    match_trees(&doc, a, &doc, b, &mut pairs);
    assert_eq!(pairs.get(&b), Some(&a), "the screens themselves pair");
    assert_eq!(
        (pairs.get(&b1), pairs.get(&b2), pairs.get(&b0)),
        (Some(&a1), Some(&a2), None),
        "the k-th of a name pairs with the k-th"
    );
}

#[test]
fn smart_animate_tweens_matched_layers_and_dissolves_the_rest() {
    let mut doc = Document::new(1);
    let (a, b) = (screen(&mut doc, "A"), screen(&mut doc, "B"));
    add(&mut doc, a, "Gone", 300.0, 300.0, 10.0);
    let from = add(&mut doc, a, "Box", 0.0, 0.0, 10.0);
    add(&mut doc, b, "New", 0.0, 300.0, 10.0);
    let to = add(&mut doc, b, "Box", 100.0, 50.0, 30.0);
    {
        let n = doc.get_mut(to).unwrap();
        n.fills = vec![Paint::Solid(Color {
            r: 1.0,
            g: 1.0,
            b: 1.0,
            a: 1.0,
        })];
        n.props = NodeProps::RoundedRect { radii: [8.0; 4] };
        n.opacity = 0.5;
        n.transform *= Affine::rotate(std::f64::consts::FRAC_PI_2);
    }
    let _ = from;
    let scroll = Scroll::new();
    let shot = |root| Shot {
        doc: &doc,
        root,
        at: Vec2::ZERO,
        opacity: 1.0,
        scroll: &scroll,
    };
    let d = Display::new(&[Part::Smart {
        from: shot(a),
        to: shot(b),
        p: 0.5,
        layer: Layer::Screen,
    }]);
    let root = d.doc.children(d.page)[0];
    assert_eq!(
        names(&d, root),
        vec![
            ("Gone".into(), 0.5),
            ("New".into(), 0.5),
            ("Box".into(), 0.75)
        ],
        "outgoing-only layers keep their place and fade out"
    );
    let bx = d.doc.get(d.doc.children(root)[2]).unwrap();
    assert_eq!(bx.transform.translation(), Vec2::new(50.0, 25.0));
    assert_eq!(bx.size, Size::new(20.0, 20.0));
    let angle = bx.transform.as_coeffs()[1].atan2(bx.transform.as_coeffs()[0]);
    assert!((angle - std::f64::consts::FRAC_PI_4).abs() < 1e-9);
    assert!(matches!(bx.fills[0], Paint::Solid(c) if (c.r - 0.5).abs() < 1e-6));
    assert_eq!(bx.props, NodeProps::RoundedRect { radii: [4.0; 4] });
    // Past the end (a spring or back curve): it overshoots.
    let d = Display::new(&[Part::Smart {
        from: shot(a),
        to: shot(b),
        p: 1.2,
        layer: Layer::Screen,
    }]);
    let root = d.doc.children(d.page)[0];
    assert!(
        (d.doc
            .get(d.doc.children(root)[2])
            .unwrap()
            .transform
            .translation()
            .x
            - 120.0)
            .abs()
            < 1e-9
    );
    // Hits read the `to` side's ids.
    assert_eq!(d.hits(Point::new(390.0, 390.0)), vec![b]);
}

#[test]
fn frames_are_placed_backgrounds_drawn_and_hits_stop_at_the_top_frame() {
    let mut doc = Document::new(1);
    let (a, b) = (screen(&mut doc, "A"), screen(&mut doc, "B"));
    let under = add(&mut doc, a, "Under", 0.0, 0.0, 100.0);
    let over = add(&mut doc, b, "Over", 0.0, 0.0, 10.0);
    let scroll = Scroll::new();
    let d = Display::new(&[
        Part::Frame(
            Shot {
                doc: &doc,
                root: a,
                at: Vec2::ZERO,
                opacity: 1.0,
                scroll: &scroll,
            },
            Layer::Screen,
        ),
        Part::Rect {
            rect: Rect::new(0.0, 0.0, 400.0, 400.0),
            radius: 0.0,
            color: Color {
                r: 0.0,
                g: 0.0,
                b: 0.0,
                a: 0.5,
            },
        },
        Part::Frame(
            Shot {
                doc: &doc,
                root: b,
                at: Vec2::new(50.0, 50.0),
                opacity: 1.0,
                scroll: &scroll,
            },
            Layer::Overlay(0),
        ),
    ]);
    assert_eq!(d.doc.children(d.page).len(), 3);
    assert_eq!(d.hits(Point::new(55.0, 55.0)), vec![over, b]);
    assert_eq!(
        d.hits(Point::new(60.0, 70.0)),
        vec![b],
        "the overlay hides what is under it"
    );
    assert_eq!(d.hits(Point::new(20.0, 20.0)), vec![under, a]);
    assert_eq!(d.layer_at(Point::new(60.0, 70.0)), Some(Layer::Overlay(0)));
    assert_eq!(d.bounds_of(over), Some(Rect::new(50.0, 50.0, 60.0, 60.0)));
}
