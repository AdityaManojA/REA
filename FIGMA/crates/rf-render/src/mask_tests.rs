//! Masks: a layer used as a mask is not drawn and clips the siblings above it.

use super::*;
use kurbo::{Size, Vec2};
use rf_model::{Color as RfColor, NewNode, NodeKind, Paint};

const VIEW: Viewport = Viewport { pan: Vec2::ZERO, zoom: 1.0 };

fn rect(x: f64, y: f64, w: f64, h: f64, [r, g, b]: [f32; 3]) -> NewNode {
    let mut n = NewNode::new(NodeKind::RoundedRectangle, "n", Size::new(w, h));
    n.transform = Affine::translate((x, y));
    n.fills = vec![Paint::Solid(RfColor { r, g, b, a: 1.0 })];
    n
}

#[test]
fn a_mask_clips_the_siblings_above_it_and_is_not_drawn() {
    let mut d = Document::new(1);
    let page = d.first_page();
    let g = d.insert(page, 0, NewNode::new(NodeKind::Group, "g", Size::new(32.0, 32.0))).unwrap();
    d.insert(g, 0, rect(24.0, 0.0, 8.0, 8.0, [1.0, 1.0, 0.0])).unwrap();
    let m = d.insert(g, 1, rect(0.0, 0.0, 16.0, 32.0, [0.0, 0.0, 1.0])).unwrap();
    d.insert(g, 2, rect(0.0, 0.0, 32.0, 16.0, [1.0, 0.0, 0.0])).unwrap();
    d.insert(page, 1, rect(20.0, 20.0, 8.0, 8.0, [0.0, 1.0, 0.0])).unwrap();
    d.get_mut(m).unwrap().is_mask = true;
    let mut scene = Scene::new();
    build_scene(&d, &VIEW, &mut scene);
    let p = match render_offscreen(BackendChoice::Auto, &scene, 32, 32, vello::peniko::Color::from_rgba8(0, 0, 0, 255)) {
        Ok(p) => p,
        Err(RenderError::NoAdapter(_)) => {
            println!("SKIPPED: mask pixel checks: no GPU adapter");
            return;
        }
        Err(e) => panic!("offscreen render failed: {e}"),
    };
    let px = |x: usize, y: usize| {
        let i = (y * 32 + x) * 4;
        [p[i], p[i + 1], p[i + 2], p[i + 3]]
    };
    assert_eq!(px(8, 8), [255, 0, 0, 255], "inside the mask");
    assert_eq!(px(20, 12), [0, 0, 0, 255], "outside the mask: clipped away");
    assert_eq!(px(28, 4), [255, 255, 0, 255], "a sibling below the mask is not masked");
    assert_eq!(px(8, 24), [0, 0, 0, 255], "the mask itself is not drawn");
    assert_eq!(px(24, 24), [0, 255, 0, 255], "a layer outside the masked group is not masked");
}
