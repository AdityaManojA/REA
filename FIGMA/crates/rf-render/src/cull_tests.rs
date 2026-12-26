//! Culling: a scene built for the part of the page on screen draws exactly what the whole
//! page's scene draws there, and leaves the rest out.

use super::*;
use kurbo::{BezPath, Rect, Size, Vec2};
use rf_model::{Color as RfColor, Effect, NewNode, NodeKind, Paint, Stroke, StrokeAlign, TextProps};

const N: u32 = 64;
const SCREEN: Rect = Rect::new(0.0, 0.0, N as f64, N as f64);

fn solid(r: f32, g: f32, b: f32) -> Paint {
    Paint::Solid(RfColor { r, g, b, a: 1.0 })
}

fn shape(kind: NodeKind, x: f64, y: f64, w: f64, h: f64, fill: Paint) -> NewNode {
    let mut n = NewNode::new(kind, "n", Size::new(w, h));
    n.transform = Affine::translate((x, y));
    n.fills = vec![fill];
    n
}

/// Adds `n` as the last child of `parent`, then sets what `NewNode` does not carry.
fn add(d: &mut Document, parent: NodeId, n: NewNode, set: impl FnOnce(&mut Node)) -> NodeId {
    let at = d.get(parent).unwrap().children.len();
    let id = d.insert(parent, at, n).unwrap();
    set(d.get_mut(id).unwrap());
    id
}

/// Layers around a 64 × 64 screen; most lie off it with something that reaches in.
fn fixture() -> Document {
    let (red, green, blue) = (solid(1.0, 0.0, 0.0), solid(0.0, 1.0, 0.0), solid(0.0, 0.0, 1.0));
    let mut d = Document::new(1);
    let page = d.first_page();
    let keep = |_: &mut Node| {};
    // A clipping frame half on screen; its child pokes out of it and is clipped.
    let f = add(&mut d, page, shape(NodeKind::Frame, -20.0, 4.0, 40.0, 20.0, blue.clone()), keep);
    add(&mut d, f, shape(NodeKind::RoundedRectangle, 10.0, 10.0, 60.0, 30.0, red.clone()), keep);
    // A frame off screen that does not clip: its child shows.
    let open = add(&mut d, page, shape(NodeKind::Frame, -60.0, 30.0, 30.0, 10.0, green.clone()), |n| n.clips_content = false);
    add(&mut d, open, shape(NodeKind::Ellipse, 50.0, 0.0, 12.0, 12.0, red.clone()), keep);
    // A thick outside stroke reaching in from a box off screen.
    let mut s = shape(NodeKind::RoundedRectangle, 70.0, 10.0, 20.0, 20.0, green.clone());
    s.strokes = vec![Stroke { paint: red.clone(), width: 12.0, align: StrokeAlign::Outside, ..Default::default() }];
    add(&mut d, page, s, keep);
    // A drop shadow cast on screen from below it, and a layer blur spilling in from the left.
    let black = RfColor { r: 0.0, g: 0.0, b: 0.0, a: 1.0 };
    let shadow = Effect::DropShadow { color: black, offset: Vec2::new(0.0, -20.0), blur: 4.0, spread: 0.0, visible: true, show_behind: false };
    add(&mut d, page, shape(NodeKind::RoundedRectangle, 30.0, 70.0, 16.0, 16.0, blue.clone()), |n| n.effects = vec![shadow]);
    let blur = Effect::LayerBlur { radius: 6.0, visible: true };
    add(&mut d, page, shape(NodeKind::Ellipse, -24.0, 44.0, 20.0, 16.0, red.clone()), |n| n.effects = vec![blur]);
    // Texts drawn outside their boxes: lines below a short box above the screen, and a word
    // wider than a narrow box left of it.
    let mut lines = shape(NodeKind::Text, 2.0, -40.0, 60.0, 10.0, solid(0.0, 0.0, 0.0));
    lines.props = NodeProps::Text(TextProps::new("A\nB\nC\nD", 16.0));
    add(&mut d, page, lines, keep);
    let mut wide = shape(NodeKind::Text, -50.0, 50.0, 10.0, 20.0, green.clone());
    wide.props = NodeProps::Text(TextProps::new("WWWWWWWW", 14.0));
    add(&mut d, page, wide, keep);
    // A vector whose path lies right of its box (which is off screen).
    let mut path = BezPath::new();
    path.move_to((40.0, 0.0));
    path.line_to((50.0, 0.0));
    path.line_to((45.0, 8.0));
    path.close_path();
    let mut v = shape(NodeKind::Vector, -36.0, 56.0, 4.0, 4.0, blue.clone());
    v.props = NodeProps::Vector { path };
    add(&mut d, page, v, keep);
    // A half-transparent group whose (stale) box is off screen and whose child is not.
    let mut g = NewNode::new(NodeKind::Group, "g", Size::new(4.0, 4.0));
    g.transform = Affine::translate((-40.0, -40.0));
    let g = add(&mut d, page, g, |n| n.opacity = 0.5);
    add(&mut d, g, shape(NodeKind::RoundedRectangle, 76.0, 76.0, 12.0, 12.0, green.clone()), keep);
    // A group off screen casting its child's shadow on screen.
    let mut g = NewNode::new(NodeKind::Group, "g", Size::new(4.0, 4.0));
    g.transform = Affine::translate((-40.0, -40.0));
    let below = Effect::DropShadow { color: black, offset: Vec2::new(0.0, 8.0), blur: 0.0, spread: 0.0, visible: true, show_behind: false };
    let g = add(&mut d, page, g, |n| n.effects = vec![below]);
    add(&mut d, g, shape(NodeKind::RoundedRectangle, 90.0, 44.0, 10.0, 10.0, green.clone()), keep);
    // A mask off screen clipping a sibling that would show.
    let masked = add(&mut d, page, NewNode::new(NodeKind::Group, "m", Size::new(64.0, 64.0)), keep);
    add(&mut d, masked, shape(NodeKind::RoundedRectangle, 70.0, 0.0, 10.0, 10.0, blue), |n| n.is_mask = true);
    add(&mut d, masked, shape(NodeKind::RoundedRectangle, 40.0, 40.0, 30.0, 30.0, red), keep);
    // Far away: an artboard with content.
    let far = add(&mut d, page, shape(NodeKind::Frame, 500.0, 500.0, 100.0, 100.0, green), keep);
    add(&mut d, far, shape(NodeKind::Ellipse, 10.0, 10.0, 50.0, 50.0, solid(1.0, 1.0, 0.0)), keep);
    d
}

fn pixels(scene: &Scene) -> Option<Vec<u8>> {
    match render_offscreen(BackendChoice::Auto, scene, N, N, vello::peniko::Color::WHITE) {
        Ok(p) => Some(p),
        Err(RenderError::NoAdapter(_)) => {
            println!("SKIPPED: culling pixel checks: no GPU adapter");
            None
        }
        Err(e) => panic!("offscreen render failed: {e}"),
    }
}

#[test]
fn a_scene_for_the_screen_draws_the_same_pixels_as_the_whole_page() {
    let doc = fixture();
    let page = doc.first_page();
    let views = [(0.0, 0.0, 1.0), (10.0, -6.0, 1.0), (-14.0, 9.0, 1.0), (30.0, 20.0, 0.5), (-20.0, -10.0, 2.0), (-500.0, -500.0, 1.0)];
    for (x, y, zoom) in views {
        let view = Viewport { pan: Vec2::new(x, y), zoom };
        // Each scene is rendered before the next is built (effects wait on this thread).
        let mut full = Scene::new();
        build_page_scene(&doc, page, &view, &mut full);
        let Some(want) = pixels(&full) else { return };
        let mut part = Scene::new();
        build_visible_scene(&doc, page, &view, SCREEN, &mut part);
        let got = pixels(&part).expect("rendered above");
        assert!(part.encoding().n_paths < full.encoding().n_paths, "view {view:?}: something is left out");
        // GPUs may round a channel by a step or two when the scene's paths differ (seen on Metal);
        // a culling mistake leaves out or adds whole shapes, far above this.
        let close = |a: &[u8], b: &[u8]| a.iter().zip(b).all(|(x, y)| x.abs_diff(*y) <= 3);
        let differ = want.chunks(4).zip(got.chunks(4)).filter(|(a, b)| !close(a, b)).count();
        assert_eq!(differ, 0, "view {view:?}: {differ} pixels differ");
    }
}

#[test]
fn layers_off_screen_are_left_out_of_the_scene() {
    let mut doc = Document::new(1);
    let page = doc.first_page();
    let mut frames = Vec::new();
    for i in 0..50 {
        let f = doc.insert(page, i, shape(NodeKind::Frame, i as f64 * 100.0, 0.0, 80.0, 80.0, solid(0.0, 0.0, 1.0))).unwrap();
        for k in 0..3 {
            let mut t = shape(NodeKind::Text, 4.0, 4.0 + 20.0 * k as f64, 70.0, 16.0, solid(0.0, 0.0, 0.0));
            t.props = NodeProps::Text(TextProps::new("Row", 12.0));
            doc.insert(f, k, t).unwrap();
        }
        frames.push(f);
    }
    let view = Viewport { pan: Vec2::new(10.0, 10.0), zoom: 1.0 };
    let mut part = Scene::new();
    build_visible_scene(&doc, page, &view, SCREEN, &mut part);
    // Only the first frame shows: the scene is the whole page's with the others hidden.
    let mut first = doc.clone();
    for f in &frames[1..] {
        first.get_mut(*f).unwrap().visible = false;
    }
    let mut want = Scene::new();
    build_page_scene(&first, page, &view, &mut want);
    let (a, b) = (want.encoding(), part.encoding());
    assert!(a.n_paths > 0);
    assert_eq!((a.n_paths, a.n_clips, &a.path_data, &a.draw_data), (b.n_paths, b.n_clips, &b.path_data, &b.draw_data));
    // Panned away from everything: nothing at all.
    let mut none = Scene::new();
    build_visible_scene(&doc, page, &Viewport { pan: Vec2::new(0.0, 500.0), zoom: 1.0 }, SCREEN, &mut none);
    assert_eq!(none.encoding().n_paths, 0);
}
