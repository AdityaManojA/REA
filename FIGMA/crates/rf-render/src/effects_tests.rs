//! Effects drawn by the real renderer. Pixel checks are skipped, loudly, without an adapter.

use super::*;
use crate::gpu::{read_back, Gpu};
use crate::{build_scene, render_offscreen, BackendChoice};
use kurbo::Size;
use rf_model::{Color as RfColor, EffectKind, NewNode, NodeId, Paint};
use rf_scene::Viewport;

const N: usize = 96;
const VIEW: Viewport = Viewport { pan: Vec2::ZERO, zoom: 1.0 };
const RED: RfColor = RfColor { r: 1.0, g: 0.0, b: 0.0, a: 1.0 };
const BLUE: RfColor = RfColor { r: 0.0, g: 0.0, b: 1.0, a: 1.0 };

fn drop(color: RfColor, offset: (f64, f64), blur: f64, spread: f64) -> Effect {
    Effect::DropShadow { color, offset: offset.into(), blur, spread, visible: true, show_behind: false }
}

fn inner(color: RfColor, offset: (f64, f64), blur: f64, spread: f64) -> Effect {
    Effect::InnerShadow { color, offset: offset.into(), blur, spread, visible: true }
}

/// A page with one `kind` node of 32 × 32 at (24, 24), filled `fill`, with `effects`.
fn doc_with(kind: NodeKind, fill: Paint, effects: Vec<Effect>) -> (Document, NodeId) {
    let mut doc = Document::new(1);
    let page = doc.first_page();
    let mut n = NewNode::new(kind, "shape", Size::new(32.0, 32.0));
    n.transform = Affine::translate((24.0, 24.0));
    n.fills = vec![fill];
    let id = doc.insert(page, 0, n).unwrap();
    doc.get_mut(id).unwrap().effects = effects;
    (doc, id)
}

fn render_view(doc: &Document, view: &Viewport) -> Option<Vec<u8>> {
    let mut scene = Scene::new();
    build_scene(doc, view, &mut scene);
    match render_offscreen(BackendChoice::Auto, &scene, N as u32, N as u32, peniko::Color::WHITE) {
        Ok(p) => Some(p),
        Err(RenderError::NoAdapter(_)) => {
            println!("SKIPPED: no GPU adapter; effect pixel checks not run");
            None
        }
        Err(e) => panic!("render failed: {e}"),
    }
}

fn render(doc: &Document) -> Option<Vec<u8>> {
    render_view(doc, &VIEW)
}

fn px(p: &[u8], x: usize, y: usize) -> [u8; 4] {
    p[(y * N + x) * 4..(y * N + x) * 4 + 4].try_into().unwrap()
}

/// How far a pixel is from white (0 = white, 765 = black).
fn ink(p: &[u8], x: usize, y: usize) -> u32 {
    let c = px(p, x, y);
    765 - (u32::from(c[0]) + u32::from(c[1]) + u32::from(c[2]))
}

fn solid(c: RfColor) -> Paint {
    Paint::Solid(c)
}

const BLACK: RfColor = RfColor { r: 0.0, g: 0.0, b: 0.0, a: 1.0 };

#[test]
fn rectangle_shadow_offset_falloff_and_colour() {
    // Hard red shadow 10 px to the right.
    let (doc, _) = doc_with(NodeKind::RoundedRectangle, solid(BLUE), vec![drop(RED, (10.0, 0.0), 0.0, 0.0)]);
    let Some(p) = render(&doc) else { return };
    assert_eq!(px(&p, 40, 40), [0, 0, 255, 255], "the node covers its shadow");
    assert_eq!(px(&p, 62, 40), [255, 0, 0, 255], "shadow beyond the node's right edge");
    assert_eq!(px(&p, 20, 40), [255, 255, 255, 255], "nothing left of the node");
    assert_eq!(px(&p, 40, 20), [255, 255, 255, 255], "nothing above");
    // Blurred black shadow straight below: falls off away from the edge.
    let (doc, _) = doc_with(NodeKind::RoundedRectangle, solid(BLUE), vec![drop(BLACK, (0.0, 0.0), 8.0, 0.0)]);
    let Some(p) = render(&doc) else { return };
    let row: Vec<u32> = (56..70).map(|x| ink(&p, x, 40)).collect();
    assert!(row.windows(2).all(|w| w[0] >= w[1]), "monotone falloff {row:?}");
    // Edge at x = 56: about half; 3 sigma (12) out: nearly nothing.
    assert!((300..470).contains(&row[0]), "{row:?}");
    assert!(ink(&p, 69, 40) < 15, "{row:?}");
}

#[test]
fn spread_grows_the_shadow() {
    let (doc, _) = doc_with(NodeKind::RoundedRectangle, solid(BLUE), vec![drop(RED, (0.0, 0.0), 0.0, 4.0)]);
    let Some(p) = render(&doc) else { return };
    assert_eq!(px(&p, 21, 40), [255, 0, 0, 255], "within the 4 px spread");
    assert_eq!(px(&p, 18, 40), [255, 255, 255, 255], "beyond it");
}

#[test]
fn ellipse_shadow_follows_the_shape() {
    let (doc, _) = doc_with(NodeKind::Ellipse, solid(BLUE), vec![drop(RED, (20.0, 20.0), 0.0, 0.0)]);
    let Some(p) = render(&doc) else { return };
    assert_eq!(px(&p, 40, 40), [0, 0, 255, 255], "the ellipse");
    assert_eq!(px(&p, 66, 66), [255, 0, 0, 255], "its shadow's centre region beyond it");
    // The corner of the shadow's box is outside the shifted ellipse.
    assert_eq!(px(&p, 75, 75), [255, 255, 255, 255], "round, not a box");
    // Spread grows it along the outline.
    let (doc, _) = doc_with(NodeKind::Ellipse, solid(BLUE), vec![drop(RED, (20.0, 20.0), 0.0, 6.0)]);
    let Some(p) = render(&doc) else { return };
    assert_eq!(px(&p, 79, 60), [255, 0, 0, 255], "rim pushed out by the spread");
}

#[test]
fn shadow_behind_transparent_areas_is_cut_out_unless_asked() {
    let half = solid(RfColor { a: 0.5, ..BLUE });
    let (mut doc, id) = doc_with(NodeKind::Ellipse, half, vec![drop(RED, (4.0, 0.0), 0.0, 0.0)]);
    let Some(p) = render(&doc) else { return };
    let c = px(&p, 40, 40);
    assert!(c[0] > 120 && c[2] > 250 && c[1] > 120, "only the half-blue node over white: {c:?}");
    // The shadow follows the node's alpha: half strength.
    let c = px(&p, 58, 40);
    assert!(c[0] == 255 && (120..136).contains(&c[1]), "the shadow beside it: {c:?}");
    let Effect::DropShadow { show_behind, .. } = &mut doc.get_mut(id).unwrap().effects[0] else { unreachable!() };
    *show_behind = true;
    let Some(p) = render(&doc) else { return };
    let c = px(&p, 40, 40);
    assert!(c[0] > 120 && c[1] < 80, "the (half) red shadow shows through: {c:?}");
}

#[test]
fn inner_shadows_stay_inside_the_shape() {
    for kind in [NodeKind::RoundedRectangle, NodeKind::Ellipse] {
        let (doc, _) = doc_with(kind, solid(BLUE), vec![inner(RED, (0.0, 6.0), 0.0, 0.0)]);
        let Some(p) = render(&doc) else { return };
        assert_eq!(px(&p, 40, 26), [255, 0, 0, 255], "{kind:?}: top inside edge shadowed");
        assert_eq!(px(&p, 40, 52), [0, 0, 255, 255], "{kind:?}: bottom inside edge clear");
        for (x, y) in [(40, 20), (40, 58), (20, 40), (60, 40)] {
            assert_eq!(px(&p, x, y), [255, 255, 255, 255], "{kind:?}: nothing outside at {x},{y}");
        }
    }
}

#[test]
fn layer_blur_softens_edges() {
    let (doc, _) = doc_with(NodeKind::RoundedRectangle, solid(BLACK), vec![Effect::LayerBlur { radius: 8.0, visible: true }]);
    let Some(p) = render(&doc) else { return };
    assert!(ink(&p, 40, 40) > 750, "centre stays black");
    let edge = ink(&p, 24, 40);
    assert!((300..470).contains(&edge), "edge about half: {edge}");
    assert!(ink(&p, 20, 40) > 30 && ink(&p, 20, 40) < edge, "blurred out past the edge");
    assert!(ink(&p, 10, 40) < 10);
    // The node's inner shadow is part of what is blurred.
    let (doc, _) = doc_with(NodeKind::Ellipse, solid(BLUE), vec![inner(RED, (0.0, 10.0), 0.0, 0.0), Effect::LayerBlur { radius: 1.0, visible: true }]);
    let Some(p) = render(&doc) else { return };
    let top = px(&p, 40, 29);
    assert!(top[0] > 200 && top[2] < 60, "red inner shadow at the top: {top:?}");
    assert_eq!(px(&p, 40, 50), [0, 0, 255, 255], "blue below it");
}

#[test]
fn hidden_effects_draw_nothing() {
    let plain = doc_with(NodeKind::Star, solid(BLUE), vec![]).0;
    let all: Vec<Effect> = [drop(RED, (5.0, 5.0), 4.0, 2.0), inner(RED, (0.0, 4.0), 4.0, 0.0), Effect::new(EffectKind::LayerBlur)]
        .into_iter()
        .map(|e| e.with_visible(false))
        .chain([Effect::new(EffectKind::BackgroundBlur)])
        .collect();
    let hidden = doc_with(NodeKind::Star, solid(BLUE), all).0;
    let (Some(a), Some(b)) = (render(&plain), render(&hidden)) else { return };
    assert!(a == b, "hidden effects (and a background blur over nothing) change nothing");
}

/// A page with a red rectangle (left) and a blue one (right) meeting at x = `split`, a node of
/// `kind` 32 × 32 at (32, 32) with no fill and `effects` over them, and a small green
/// square over the node at (52, 52).
fn backdrop_doc(kind: NodeKind, split: f64, effects: Vec<Effect>) -> Document {
    let mut doc = Document::new(1);
    let page = doc.first_page();
    for (i, (x, w, c)) in [(0.0, split, RED), (split, N as f64 - split, BLUE)].into_iter().enumerate() {
        let mut n = NewNode::new(NodeKind::RoundedRectangle, "back", Size::new(w, N as f64));
        n.transform = Affine::translate((x, 0.0));
        n.fills = vec![solid(c)];
        doc.insert(page, i, n).unwrap();
    }
    let mut n = NewNode::new(kind, "glass", Size::new(32.0, 32.0));
    n.transform = Affine::translate((32.0, 32.0));
    let id = doc.insert(page, 2, n).unwrap();
    doc.get_mut(id).unwrap().effects = effects;
    let mut top = NewNode::new(NodeKind::RoundedRectangle, "top", Size::new(8.0, 8.0));
    top.transform = Affine::translate((52.0, 52.0));
    top.fills = vec![solid(RfColor { r: 0.0, g: 1.0, b: 0.0, a: 1.0 })];
    doc.insert(page, 3, top).unwrap();
    doc
}

#[test]
fn background_blur_blurs_what_is_behind_inside_the_shape() {
    let Some(p) = render(&backdrop_doc(NodeKind::RoundedRectangle, 48.0, vec![Effect::BackgroundBlur { radius: 8.0, visible: true }])) else { return };
    let c = px(&p, 47, 40);
    assert!(c[0] > 60 && c[2] > 60 && c[0] < 200 && c[2] < 200, "red and blue mixed at the edge between them: {c:?}");
    assert_eq!(px(&p, 47, 20), [255, 0, 0, 255], "sharp above the node");
    assert_eq!(px(&p, 48, 20), [0, 0, 255, 255]);
    assert_eq!(px(&p, 34, 40), [255, 0, 0, 255], "far from the edge, the same colour");
    assert_eq!(px(&p, 55, 55), [0, 255, 0, 255], "layers above the node stay sharp");
    let row: Vec<u8> = (40..56).map(|x| px(&p, x, 40)[0]).collect();
    assert!(row.windows(2).all(|w| w[0] >= w[1]), "red fades into blue: {row:?}");
    // An ellipse blurs only inside its outline: its box corners stay sharp.
    let Some(p) = render(&backdrop_doc(NodeKind::Ellipse, 36.0, vec![Effect::BackgroundBlur { radius: 8.0, visible: true }])) else { return };
    assert_eq!(px(&p, 35, 34), [255, 0, 0, 255], "outside the ellipse, by its box corner");
    let c = px(&p, 35, 48);
    assert!(c[0] < 200 && c[2] > 60, "inside it, blurred: {c:?}");
    // Hidden: nothing happens.
    let hidden = backdrop_doc(NodeKind::Ellipse, 36.0, vec![Effect::BackgroundBlur { radius: 8.0, visible: false }]);
    let Some(p) = render(&hidden) else { return };
    assert_eq!(px(&p, 35, 48), [255, 0, 0, 255]);
    // Over the edge of what is behind it, the canvas colour is not erased: the blurred
    // drawing fades into it.
    let mut doc = backdrop_doc(NodeKind::RoundedRectangle, 48.0, vec![Effect::BackgroundBlur { radius: 8.0, visible: true }]);
    let back = doc.children(doc.first_page())[1];
    doc.get_mut(back).unwrap().size.width = 8.0;
    let Some(p) = render(&doc) else { return };
    let c = px(&p, 62, 40);
    assert!(c[3] == 255 && c[0] > 150 && c[1] > 150 && c[2] > 200, "light blue over the white canvas: {c:?}");
}

#[test]
fn groups_text_and_nested_effects_draw() {
    let mut doc = Document::new(1);
    let page = doc.first_page();
    let mut g = NewNode::new(NodeKind::Group, "g", Size::new(32.0, 32.0));
    g.transform = Affine::translate((24.0, 24.0));
    let g = doc.insert(page, 0, g).unwrap();
    let mut child = NewNode::new(NodeKind::Ellipse, "c", Size::new(32.0, 32.0));
    child.fills = vec![solid(BLUE)];
    let child = doc.insert(g, 0, child).unwrap();
    doc.get_mut(child).unwrap().effects = vec![drop(RED, (0.0, 0.0), 0.0, 3.0)];
    // The group's shape includes the child's shadow (3 px out): an offset of 8 shows 5 px.
    doc.get_mut(g).unwrap().effects = vec![drop(BLACK, (30.0, 0.0), 0.0, 0.0), inner(BLACK, (0.0, 8.0), 0.0, 0.0)];
    let Some(p) = render(&doc) else { return };
    assert_eq!(px(&p, 40, 40), [0, 0, 255, 255], "the child");
    assert_eq!(px(&p, 40, 57), [255, 0, 0, 255], "the child's own spread shadow");
    assert_eq!(px(&p, 70, 40), [0, 0, 0, 255], "the group's shadow, from its children");
    assert_eq!(px(&p, 40, 26), [0, 0, 0, 255], "the group's inner shadow over its children");
    // Text casts a shadow from its glyphs.
    let mut doc = Document::new(1);
    let mut t = NewNode::new(NodeKind::Text, "t", Size::new(80.0, 40.0));
    t.props = NodeProps::Text(rf_model::TextProps::new("II", 32.0));
    t.fills = vec![solid(BLUE)];
    t.transform = Affine::translate((8.0, 8.0));
    let t = doc.insert(doc.first_page(), 0, t).unwrap();
    doc.get_mut(t).unwrap().effects = vec![drop(RED, (0.0, 40.0), 0.0, 0.0)];
    let Some(p) = render(&doc) else { return };
    let red = (0..N).flat_map(|x| (48..N).map(move |y| (x, y))).filter(|&(x, y)| px(&p, x, y) == [255, 0, 0, 255]).count();
    assert!(red > 30, "glyph-shaped shadow below the text: {red} px");
}

#[test]
fn zoomed_and_rotated_shadows_land_in_place() {
    let (mut doc, id) = doc_with(NodeKind::Ellipse, solid(BLUE), vec![drop(RED, (10.0, 0.0), 0.0, 0.0)]);
    // Zoom 1.5: the node covers 36..84, the shadow reaches 15 px further right.
    let view = Viewport { pan: Vec2::ZERO, zoom: 1.5 };
    let Some(p) = render_view(&doc, &view) else { return };
    assert_eq!(px(&p, 88, 60), [255, 0, 0, 255]);
    assert_eq!(px(&p, 30, 60), [255, 255, 255, 255]);
    // Rotated 90° about its centre: the offset turns with the node (now downwards).
    doc.get_mut(id).unwrap().transform = Affine::translate((40.0, 40.0)) * Affine::rotate(std::f64::consts::FRAC_PI_2) * Affine::translate((-16.0, -16.0));
    let Some(p) = render(&doc) else { return };
    assert_eq!(px(&p, 40, 62), [255, 0, 0, 255], "below");
    assert_eq!(px(&p, 62, 40), [255, 255, 255, 255], "not to the right");
}

#[test]
fn results_are_reused_until_something_they_depend_on_changes() {
    let mut gpu = match Gpu::headless() {
        Ok(g) => g,
        Err(RenderError::NoAdapter(_)) => return println!("SKIPPED: no GPU adapter; effect cache checks not run"),
        Err(e) => panic!("{e}"),
    };
    let (mut doc, id) = doc_with(NodeKind::Ellipse, solid(BLUE), vec![drop(RED, (10.0, 0.0), 4.0, 0.0)]);
    let target = gpu.target(N as u32, N as u32, wgpu::TextureUsages::COPY_SRC);
    let view = target.create_view(&Default::default());
    let frame = |doc: &Document, v: &Viewport, gpu: &mut Gpu| {
        let mut scene = Scene::new();
        build_scene(doc, v, &mut scene);
        gpu.render(&scene, &view, N as u32, N as u32, peniko::Color::WHITE).unwrap();
        gpu.effects.rendered
    };
    assert_eq!(frame(&doc, &VIEW, &mut gpu), 1);
    let first = read_back(&gpu.device, &gpu.queue, &target).unwrap();
    assert_eq!(frame(&doc, &VIEW, &mut gpu), 1, "same scene: reused");
    assert!(read_back(&gpu.device, &gpu.queue, &target).unwrap() == first, "and drawn the same");
    let panned = Viewport { pan: Vec2::new(-7.0, 3.0), zoom: 1.0 };
    assert_eq!(frame(&doc, &panned, &mut gpu), 1, "panning reuses it");
    assert_eq!(px(&read_back(&gpu.device, &gpu.queue, &target).unwrap(), 59, 43), px(&first, 66, 40), "moved with the view");
    let near = Viewport { pan: Vec2::ZERO, zoom: 1.02 };
    assert_eq!(frame(&doc, &near, &mut gpu), 1, "a small zoom change stays in its step");
    doc.get_mut(id).unwrap().transform = Affine::translate((30.0, 24.0));
    assert_eq!(frame(&doc, &VIEW, &mut gpu), 1, "moving the node reuses it");
    // Unrelated edits elsewhere keep it.
    let mut other = NewNode::new(NodeKind::RoundedRectangle, "other", Size::new(4.0, 4.0));
    other.fills = vec![solid(RED)];
    let page = doc.first_page();
    doc.insert(page, 1, other).unwrap();
    assert_eq!(frame(&doc, &VIEW, &mut gpu), 1, "an unrelated new node does not re-blur");
    doc.get_mut(id).unwrap().fills = vec![solid(RED)];
    assert_eq!(frame(&doc, &VIEW, &mut gpu), 2, "a paint change re-renders");
    doc.get_mut(id).unwrap().effects = vec![drop(RED, (10.0, 0.0), 6.0, 0.0)];
    assert_eq!(frame(&doc, &VIEW, &mut gpu), 3, "an effect change re-renders");
    assert_eq!(frame(&doc, &Viewport { pan: Vec2::ZERO, zoom: 2.0 }, &mut gpu), 4, "a zoom step re-renders");
    assert_eq!(gpu.effects.cache.len(), 1, "only what the latest frame used is kept");
    doc.get_mut(id).unwrap().effects.clear();
    frame(&doc, &VIEW, &mut gpu);
    assert!(gpu.effects.cache.is_empty());
}

#[test]
fn background_blur_follows_what_is_behind() {
    let mut gpu = match Gpu::headless() {
        Ok(g) => g,
        Err(RenderError::NoAdapter(_)) => return println!("SKIPPED: no GPU adapter; background blur cache checks not run"),
        Err(e) => panic!("{e}"),
    };
    let mut doc = backdrop_doc(NodeKind::Ellipse, 48.0, vec![Effect::BackgroundBlur { radius: 8.0, visible: true }]);
    let target = gpu.target(N as u32, N as u32, wgpu::TextureUsages::COPY_SRC);
    let view = target.create_view(&Default::default());
    let frame = |doc: &Document, gpu: &mut Gpu| {
        let mut scene = Scene::new();
        build_scene(doc, &VIEW, &mut scene);
        gpu.render(&scene, &view, N as u32, N as u32, peniko::Color::WHITE).unwrap();
        (gpu.effects.rendered, read_back(&gpu.device, &gpu.queue, &target).unwrap())
    };
    assert_eq!(frame(&doc, &mut gpu).0, 1);
    assert_eq!(frame(&doc, &mut gpu).0, 1, "same scene: reused");
    let top = doc.children(doc.first_page())[3];
    doc.get_mut(top).unwrap().transform = Affine::translate((40.0, 40.0));
    let (n, p) = frame(&doc, &mut gpu);
    assert_eq!(n, 2, "a layer above changes the key too (the page is hashed whole)");
    assert_eq!(px(&p, 42, 42), [0, 255, 0, 255], "and stays sharp over the blur");
    let back = doc.children(doc.first_page())[1];
    doc.get_mut(back).unwrap().fills = vec![solid(RED)];
    let (n, p) = frame(&doc, &mut gpu);
    assert_eq!(n, 3, "a change behind re-blurs");
    assert_eq!(px(&p, 48, 56), [255, 0, 0, 255], "all red behind now");
}

/// The off-screen path gives the same pixels when vello runs its stages on the CPU (as it
/// does on WARP).
#[test]
fn cpu_stages_draw_the_same_effects() {
    let gpus = (Gpu::headless(), Gpu::headless_with_cpu_stages());
    let (Ok(mut gpu), Ok(mut cpu)) = gpus else { return println!("SKIPPED: no GPU adapter; CPU-stage effect checks not run") };
    let (doc, id) = doc_with(NodeKind::Ellipse, solid(BLUE), vec![drop(RED, (10.0, 10.0), 6.0, 2.0), inner(BLACK, (0.0, 4.0), 2.0, 0.0)]);
    let mut blurred = doc.clone();
    blurred.get_mut(id).unwrap().effects.push(Effect::LayerBlur { radius: 3.0, visible: true });
    for doc in [doc, blurred] {
        let pixels = |gpu: &mut Gpu| {
            let target = gpu.target(N as u32, N as u32, wgpu::TextureUsages::COPY_SRC);
            let mut scene = Scene::new();
            build_scene(&doc, &VIEW, &mut scene);
            gpu.render(&scene, &target.create_view(&Default::default()), N as u32, N as u32, peniko::Color::WHITE).unwrap();
            read_back(&gpu.device, &gpu.queue, &target).unwrap()
        };
        let (a, b) = (pixels(&mut gpu), pixels(&mut cpu));
        let worst = a.iter().zip(&b).map(|(x, y)| x.abs_diff(*y)).max().unwrap();
        assert!(worst <= 2, "largest channel difference {worst}");
        assert!(ink(&b, 60, 60) > 100, "the shadow is there");
    }
}

/// Timing of large blurs (run by hand: `cargo test -p rf-render blur_cost -- --ignored --nocapture`).
#[test]
#[ignore = "timing only"]
fn blur_cost() {
    let Ok(mut gpu) = Gpu::headless() else { return println!("SKIPPED: no GPU adapter") };
    println!("adapter: {:?}", gpu.adapter.get_info());
    let target = gpu.target(1024, 1024, wgpu::TextureUsages::COPY_SRC);
    let view = target.create_view(&Default::default());
    let cases: [(&str, NodeKind, f64, Effect); 3] = [
        ("layer blur 250 on 1000x800", NodeKind::RoundedRectangle, 1000.0, Effect::LayerBlur { radius: 250.0, visible: true }),
        ("drop shadow blur 40 on a 1000x800 ellipse", NodeKind::Ellipse, 1000.0, drop(BLACK, (0.0, 20.0), 40.0, 0.0)),
        ("layer blur 2 on 4000x3200", NodeKind::Star, 4000.0, Effect::LayerBlur { radius: 2.0, visible: true }),
    ];
    for (name, kind, w, e) in cases {
        let mut doc = Document::new(1);
        let mut n = NewNode::new(kind, "n", Size::new(w, w * 0.8));
        n.fills = vec![solid(BLUE)];
        let id = doc.insert(doc.first_page(), 0, n).unwrap();
        doc.get_mut(id).unwrap().effects = vec![e];
        for pass in ["first (renders and blurs)", "cached"] {
            let start = std::time::Instant::now();
            let mut scene = Scene::new();
            build_scene(&doc, &VIEW, &mut scene);
            gpu.render(&scene, &view, 1024, 1024, peniko::Color::WHITE).unwrap();
            read_back(&gpu.device, &gpu.queue, &target).unwrap();
            println!("{name}, {pass}: {:?}", start.elapsed());
        }
    }
}

/// Rendering an effect between frames keeps what vello's image atlas holds: earlier effect
/// results and image fills.
#[test]
fn new_effects_keep_cached_ones_and_image_fills() {
    use std::sync::Arc;
    let mut gpu = match Gpu::headless() {
        Ok(g) => g,
        Err(RenderError::NoAdapter(_)) => return println!("SKIPPED: no GPU adapter; atlas checks not run"),
        Err(e) => panic!("{e}"),
    };
    let img = image::RgbaImage::from_fn(4, 4, |_, _| image::Rgba([0, 255, 0, 255]));
    let mut png = Vec::new();
    img.write_to(&mut std::io::Cursor::new(&mut png), image::ImageFormat::Png).unwrap();
    let shadow = drop(RED, (10.0, 10.0), 0.0, 0.0);
    for later in [inner(BLACK, (0.0, 4.0), 2.0, 0.0), Effect::LayerBlur { radius: 3.0, visible: true }] {
        for effects in [vec![shadow], vec![shadow, later]] {
            let (mut doc, _) = doc_with(NodeKind::Ellipse, solid(BLUE), effects);
            let bytes: Arc<[u8]> = png.clone().into();
            let iid = doc.add_image(rf_model::ImageBlob { format: rf_model::ImageFormat::Png, width: 4, height: 4, bytes }).unwrap();
            let mut n = NewNode::new(NodeKind::RoundedRectangle, "img", Size::new(16.0, 16.0));
            n.fills = vec![Paint::Image(rf_model::ImagePaint::new(iid, rf_model::ImageScaleMode::Fill))];
            doc.insert(doc.first_page(), 1, n).unwrap();
            let target = gpu.target(N as u32, N as u32, wgpu::TextureUsages::COPY_SRC);
            let mut scene = Scene::new();
            build_scene(&doc, &VIEW, &mut scene);
            gpu.render(&scene, &target.create_view(&Default::default()), N as u32, N as u32, peniko::Color::WHITE).unwrap();
            let p = read_back(&gpu.device, &gpu.queue, &target).unwrap();
            assert_eq!(px(&p, 8, 8), [0, 255, 0, 255], "the image fill");
            assert_eq!(px(&p, 58, 58), [255, 0, 0, 255], "the cached shadow");
        }
    }
}
