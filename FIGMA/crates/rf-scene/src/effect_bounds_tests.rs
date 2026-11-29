//! Visual bounds grow to hold shadows and blurs.

use kurbo::{Affine, Rect, Size, Vec2};
use rf_model::{Color, Document, Effect, EffectKind, NewNode, NodeKind};

use crate::visual_bounds;

fn shadow(offset: (f64, f64), blur: f64, spread: f64) -> Effect {
    Effect::DropShadow { color: Color { r: 0.0, g: 0.0, b: 0.0, a: 1.0 }, offset: Vec2::from(offset), blur, spread, visible: true, show_behind: false }
}

#[test]
fn shadows_and_layer_blur_grow_the_visual_bounds() {
    let mut doc = Document::new(1);
    let page = doc.first_page();
    let mut n = NewNode::new(NodeKind::Ellipse, "e", Size::new(10.0, 10.0));
    n.transform = Affine::translate((100.0, 100.0));
    let id = doc.insert(page, 0, n).unwrap();
    assert_eq!(visual_bounds(&doc, id), Some(Rect::new(100.0, 100.0, 110.0, 110.0)));
    doc.get_mut(id).unwrap().effects = vec![shadow((20.0, 0.0), 4.0, 1.0)];
    assert_eq!(visual_bounds(&doc, id), Some(Rect::new(100.0, 93.0, 137.0, 117.0)));
    doc.get_mut(id).unwrap().effects = vec![shadow((20.0, 0.0), 4.0, 1.0).with_visible(false), Effect::new(EffectKind::InnerShadow)];
    assert_eq!(visual_bounds(&doc, id), Some(Rect::new(100.0, 100.0, 110.0, 110.0)), "hidden and inner effects do not grow it");
    // Twice as large in world space: the shadow scales with the node.
    doc.get_mut(id).unwrap().transform = Affine::translate((100.0, 100.0)) * Affine::scale(2.0);
    doc.get_mut(id).unwrap().effects = vec![Effect::LayerBlur { radius: 2.0, visible: true }];
    assert_eq!(visual_bounds(&doc, id), Some(Rect::new(94.0, 94.0, 126.0, 126.0)));
}

#[test]
fn a_group_shadow_covers_its_children() {
    let mut doc = Document::new(1);
    let page = doc.first_page();
    let g = doc.insert(page, 0, NewNode::new(NodeKind::Group, "g", Size::new(1.0, 1.0))).unwrap();
    let mut c = NewNode::new(NodeKind::Ellipse, "c", Size::new(10.0, 10.0));
    c.transform = Affine::translate((50.0, 0.0));
    doc.insert(g, 0, c).unwrap();
    doc.get_mut(g).unwrap().effects = vec![shadow((0.0, 10.0), 0.0, 0.0)];
    let b = visual_bounds(&doc, g).unwrap();
    let want = Rect::new(0.0, 0.0, 60.0, 20.0);
    assert!([b.x0 - want.x0, b.y0 - want.y0, b.x1 - want.x1, b.y1 - want.y1].iter().all(|d| d.abs() < 1e-9), "{b:?}");
}
