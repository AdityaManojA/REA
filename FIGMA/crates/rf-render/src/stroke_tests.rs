//! Off-screen pixel tests of stroke options. Each skips (with a message) without a GPU adapter.

use crate::{build_scene, render_offscreen, BackendChoice, RenderError};
use kurbo::{Affine, Size, Vec2};
use rf_model::{ArrowHead, Color, Document, NewNode, NodeKind, Paint, Stroke, StrokeAlign, StrokeCap};
use rf_scene::Viewport;
use vello::Scene;

const N: usize = 100;
const BG: [u8; 3] = [0, 0, 255];
const RED: [u8; 3] = [255, 0, 0];

fn red() -> Paint {
    Paint::Solid(Color { r: 1.0, g: 0.0, b: 0.0, a: 1.0 })
}

fn doc_with(kind: NodeKind, at: (f64, f64), size: (f64, f64), s: Stroke) -> Document {
    let mut doc = Document::new(1);
    let root = doc.first_page();
    let mut n = NewNode::new(kind, "n", Size::new(size.0, size.1));
    n.transform = Affine::translate(at);
    n.strokes = vec![s];
    doc.insert(root, 0, n).unwrap();
    doc
}

fn render(doc: &Document) -> Option<Vec<u8>> {
    let mut scene = Scene::new();
    build_scene(doc, &Viewport { pan: Vec2::ZERO, zoom: 1.0 }, &mut scene);
    let bg = vello::peniko::Color::from_rgba8(0, 0, 255, 255);
    match render_offscreen(BackendChoice::Auto, &scene, N as u32, N as u32, bg) {
        Ok(p) => Some(p),
        Err(RenderError::NoAdapter(_)) => {
            println!("SKIPPED: no GPU adapter");
            None
        }
        Err(e) => panic!("offscreen render failed: {e}"),
    }
}

fn px(p: &[u8], x: usize, y: usize) -> [u8; 3] {
    let i = (y * N + x) * 4;
    [p[i], p[i + 1], p[i + 2]]
}

fn stroke(f: impl FnOnce(&mut Stroke)) -> Stroke {
    let mut s = Stroke::new(red(), 10.0);
    f(&mut s);
    s
}

#[test]
fn alignment_places_the_band() {
    // Rectangle 20..80 with a 10-wide stroke; sample on the left edge row y = 50.
    for (align, red_at, blue_at) in [
        (StrokeAlign::Inside, [21, 28], [18, 32]),
        (StrokeAlign::Center, [16, 24], [13, 27]),
        (StrokeAlign::Outside, [12, 18], [8, 22]),
    ] {
        let doc = doc_with(NodeKind::RoundedRectangle, (20.0, 20.0), (60.0, 60.0), stroke(|s| s.align = align));
        let Some(p) = render(&doc) else { return };
        for x in red_at {
            assert_eq!(px(&p, x, 50), RED, "{align:?} x={x}");
        }
        for x in blue_at {
            assert_eq!(px(&p, x, 50), BG, "{align:?} x={x}");
        }
        assert_eq!(px(&p, 50, 50), BG, "{align:?} interior unfilled");
    }
}

#[test]
fn dash_gaps_show_the_background() {
    // Horizontal line y = 50 from x = 10, dashes 10 on / 10 off, butt caps.
    let doc = doc_with(NodeKind::Line, (10.0, 50.0), (80.0, 0.0), stroke(|s| {
        s.cap = StrokeCap::Butt;
        s.dashes = vec![10.0, 10.0];
    }));
    let Some(p) = render(&doc) else { return };
    assert_eq!(px(&p, 15, 50), RED, "first dash");
    assert_eq!(px(&p, 25, 50), BG, "first gap");
    assert_eq!(px(&p, 35, 50), RED, "second dash");
}

#[test]
fn round_caps_extend_past_butt_caps() {
    let at = |cap| {
        let doc = doc_with(NodeKind::Line, (20.0, 50.0), (60.0, 0.0), stroke(|s| s.cap = cap));
        render(&doc).map(|p| (px(&p, 83, 50), px(&p, 17, 50)))
    };
    let Some(butt) = at(StrokeCap::Butt) else { return };
    assert_eq!(butt, (BG, BG));
    assert_eq!(at(StrokeCap::Round).unwrap(), (RED, RED));
}

#[test]
fn triangle_arrowhead_is_drawn_at_the_end() {
    // Line from x = 10 to 90 at y = 50, width 4: the head is 12 long and 12 wide.
    let doc = doc_with(NodeKind::Line, (10.0, 50.0), (80.0, 0.0), stroke(|s| {
        s.width = 4.0;
        s.cap = StrokeCap::Butt;
        s.end_arrow = ArrowHead::Triangle;
    }));
    let Some(p) = render(&doc) else { return };
    assert_eq!(px(&p, 80, 47), RED, "head wider than the shaft");
    assert_eq!(px(&p, 50, 47), BG, "shaft is 4 wide");
    assert_eq!(px(&p, 92, 50), BG, "nothing past the tip");
}
