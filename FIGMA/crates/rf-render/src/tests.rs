use super::*;
use kurbo::{Size, Vec2};
use rf_model::{Color as RfColor, NewNode, NodeKind, Stroke};

const VIEW: Viewport = Viewport { pan: Vec2::ZERO, zoom: 1.0 };

fn red() -> Paint {
    Paint::Solid(RfColor { r: 1.0, g: 0.0, b: 0.0, a: 1.0 })
}

/// 64x64 canvas: a red 30x30 square at (10,10) with a stroke, plus an invisible
/// rectangle (one fill, one stroke) that must not be drawn or counted.
fn fixture() -> Document {
    let mut doc = Document::new(1);
    let root = doc.root();
    let mut sq = NewNode::new(NodeKind::RoundedRectangle, "red", Size::new(30.0, 30.0));
    sq.transform = Affine::translate((10.0, 10.0));
    sq.fills = vec![red()];
    sq.strokes = vec![Stroke { paint: red(), width: 1.0 }];
    doc.insert(root, 0, sq).unwrap();
    let mut hidden = NewNode::new(NodeKind::Frame, "hidden", Size::new(64.0, 64.0));
    hidden.fills = vec![red()];
    hidden.strokes = vec![Stroke { paint: red(), width: 2.0 }];
    let hidden = doc.insert(root, 1, hidden).unwrap();
    doc.get_mut(hidden).unwrap().visible = false;
    doc
}

#[test]
fn stats_count_visible_paints_only() {
    assert_eq!(scene_stats(&fixture(), &VIEW), SceneStats { fills: 1, strokes: 1 });
}

#[test]
fn demo_document_builds_and_has_every_drawable_kind() {
    let doc = demo_document();
    let mut scene = Scene::new();
    build_scene(&doc, &VIEW, &mut scene);
    let kinds: Vec<NodeKind> = draw_order(&doc).iter().map(|id| doc.get(*id).unwrap().kind).collect();
    for k in [
        NodeKind::Frame,
        NodeKind::Group,
        NodeKind::RoundedRectangle,
        NodeKind::Vector,
        NodeKind::Star,
        NodeKind::Line,
        NodeKind::Ellipse,
        NodeKind::RegularPolygon,
    ] {
        assert!(kinds.contains(&k), "demo is missing {k:?}");
    }
    let stats = scene_stats(&doc, &VIEW);
    assert_eq!(stats, SceneStats { fills: 8, strokes: 5 });
}

/// Real GPU render of the fixture. Skips (with a message) when no adapter exists.
#[test]
fn offscreen_render_pixels() {
    let mut scene = Scene::new();
    build_scene(&fixture(), &VIEW, &mut scene);
    let bg = vello::peniko::Color::from_rgba8(0, 0, 255, 255);
    let pixels = match render_offscreen(BackendChoice::Auto, &scene, 64, 64, bg) {
        Ok(p) => p,
        Err(RenderError::NoAdapter(_)) => {
            println!("SKIPPED: no GPU adapter");
            return;
        }
        Err(e) => panic!("offscreen render failed: {e}"),
    };
    let px = |x: usize, y: usize| &pixels[(y * 64 + x) * 4..(y * 64 + x) * 4 + 4];
    assert_eq!(px(25, 25), [255, 0, 0, 255], "inside the red square");
    assert_eq!(px(55, 55), [0, 0, 255, 255], "background");
}

/// The selection outline is a 1 px blue line on the bounds edge, drawn over the document.
#[test]
fn offscreen_overlay_selection_outline() {
    let mut scene = Scene::new();
    build_scene(&fixture(), &VIEW, &mut scene);
    let overlay = Overlay { selection: Some(kurbo::Rect::new(10.0, 10.0, 40.0, 40.0)), ..Default::default() };
    build_overlay(&overlay, &VIEW, &mut scene);
    let bg = vello::peniko::Color::from_rgba8(0, 0, 0, 255);
    let pixels = match render_offscreen(BackendChoice::Auto, &scene, 64, 64, bg) {
        Ok(p) => p,
        Err(RenderError::NoAdapter(_)) => {
            println!("SKIPPED: no GPU adapter");
            return;
        }
        Err(e) => panic!("offscreen render failed: {e}"),
    };
    let px = |x: usize, y: usize| &pixels[(y * 64 + x) * 4..(y * 64 + x) * 4 + 4];
    assert_eq!(px(10, 18), [24, 119, 242, 255], "left edge of the selection outline");
    assert_eq!(px(25, 25), [255, 0, 0, 255], "interior is untouched");
    assert_eq!(px(25, 10), [255, 255, 255, 255], "top-middle handle is white");
}

/// Finding: `render_offscreen` returns STRAIGHT (non-premultiplied) alpha. A 50%-alpha red
/// rectangle over a transparent background reads back as (255, 0, 0, ~128); premultiplied
/// would be (~128, 0, 0, ~128). So its output can go straight to `write_png`.
#[test]
fn offscreen_output_is_straight_alpha() {
    let mut doc = Document::new(1);
    let root = doc.root();
    let mut n = NewNode::new(NodeKind::RoundedRectangle, "half", Size::new(30.0, 30.0));
    n.fills = vec![Paint::Solid(RfColor { r: 1.0, g: 0.0, b: 0.0, a: 0.5 })];
    doc.insert(root, 0, n).unwrap();
    let mut scene = Scene::new();
    build_scene(&doc, &VIEW, &mut scene);
    let clear = vello::peniko::Color::from_rgba8(0, 0, 0, 0);
    let pixels = match render_offscreen(BackendChoice::Auto, &scene, 64, 64, clear) {
        Ok(p) => p,
        Err(RenderError::NoAdapter(_)) => {
            println!("SKIPPED: no GPU adapter");
            return;
        }
        Err(e) => panic!("offscreen render failed: {e}"),
    };
    let px = |x: usize, y: usize| &pixels[(y * 64 + x) * 4..(y * 64 + x) * 4 + 4];
    let [r, g, b, a] = <[u8; 4]>::try_from(px(15, 15)).unwrap();
    println!("pixel = {:?}", [r, g, b, a]);
    assert!((i32::from(a) - 128).abs() <= 1, "alpha {a}");
    assert!(r >= 254, "red {r}: straight alpha keeps 255, premultiplied would be ~128");
    assert_eq!((g, b), (0, 0));
    assert_eq!(px(50, 50)[3], 0, "outside the shape stays fully transparent");
}
