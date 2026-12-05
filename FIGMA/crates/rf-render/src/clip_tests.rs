//! Clip content: a frame's children are drawn inside its (rounded) outline only.

use super::*;
use kurbo::{Size, Vec2};
use rf_model::{Color as RfColor, NewNode, NodeKind, Paint};

const VIEW: Viewport = Viewport { pan: Vec2::ZERO, zoom: 1.0 };

fn solid(r: f32, g: f32, b: f32) -> Paint {
    Paint::Solid(RfColor { r, g, b, a: 1.0 })
}

fn node(kind: NodeKind, x: f64, y: f64, w: f64, h: f64, paint: Paint) -> NewNode {
    let mut n = NewNode::new(kind, "n", Size::new(w, h));
    n.transform = Affine::translate((x, y));
    n.fills = vec![paint];
    n
}

/// Frame F (0,0 40x40, blue) holding a red 40x40 square at (20,20); a green 10x10 square
/// at (44,44) after F on the page. Returns the document and F.
fn fixture() -> (Document, NodeId) {
    let mut d = Document::new(1);
    let page = d.first_page();
    let f = d.insert(page, 0, node(NodeKind::Frame, 0.0, 0.0, 40.0, 40.0, solid(0.0, 0.0, 1.0))).unwrap();
    d.insert(f, 0, node(NodeKind::RoundedRectangle, 20.0, 20.0, 40.0, 40.0, solid(1.0, 0.0, 0.0))).unwrap();
    d.insert(page, 1, node(NodeKind::RoundedRectangle, 44.0, 44.0, 10.0, 10.0, solid(0.0, 1.0, 0.0))).unwrap();
    (d, f)
}

/// 64x64 RGBA over black, or `None` (printed) when there is no GPU adapter.
fn render(doc: &Document) -> Option<Vec<u8>> {
    let mut scene = Scene::new();
    build_scene(doc, &VIEW, &mut scene);
    match render_offscreen(BackendChoice::Auto, &scene, 64, 64, vello::peniko::Color::from_rgba8(0, 0, 0, 255)) {
        Ok(p) => Some(p),
        Err(RenderError::NoAdapter(_)) => {
            println!("SKIPPED: clip pixel checks: no GPU adapter");
            None
        }
        Err(e) => panic!("offscreen render failed: {e}"),
    }
}

fn px(p: &[u8], x: usize, y: usize) -> [u8; 4] {
    let i = (y * 64 + x) * 4;
    [p[i], p[i + 1], p[i + 2], p[i + 3]]
}

#[test]
fn children_are_clipped_to_the_frame_and_later_siblings_are_not() {
    let (mut doc, f) = fixture();
    // The scene builds either way (also without a GPU).
    let mut scene = Scene::new();
    build_scene(&doc, &VIEW, &mut scene);
    let Some(p) = render(&doc) else { return };
    assert_eq!(px(&p, 30, 30), [255, 0, 0, 255], "the child inside the frame");
    assert_eq!(px(&p, 10, 10), [0, 0, 255, 255], "the frame's own fill");
    assert_eq!(px(&p, 50, 30), [0, 0, 0, 255], "the child outside the frame is clipped");
    assert_eq!(px(&p, 48, 48), [0, 255, 0, 255], "a later sibling is drawn unclipped");
    doc.get_mut(f).unwrap().clips_content = false;
    let p = render(&doc).expect("rendered above");
    assert_eq!(px(&p, 50, 30), [255, 0, 0, 255], "clip content off: the child overflows");
}

#[test]
fn rounded_frames_clip_their_corners() {
    let (mut doc, f) = fixture();
    doc.get_mut(f).unwrap().props = NodeProps::RoundedRect { radii: [16.0; 4] };
    let Some(p) = render(&doc) else { return };
    assert_eq!(px(&p, 38, 38), [0, 0, 0, 255], "outside the rounded bottom-right corner");
    assert_eq!(px(&p, 1, 1), [0, 0, 0, 255], "the frame's own fill is rounded too");
    assert_eq!(px(&p, 30, 30), [255, 0, 0, 255]);
}

/// A section draws its fill like a frame but never clips: a child reaching outside it shows.
#[test]
fn a_section_draws_its_fill_and_does_not_clip() {
    let (mut doc, f) = fixture();
    doc.get_mut(f).unwrap().kind = NodeKind::Section;
    doc.get_mut(f).unwrap().clips_content = false;
    let Some(p) = render(&doc) else { return };
    assert_eq!(px(&p, 10, 10), [0, 0, 255, 255], "the section's own fill");
    assert_eq!(px(&p, 30, 30), [255, 0, 0, 255], "the child inside");
    assert_eq!(px(&p, 50, 30), [255, 0, 0, 255], "the child outside is not clipped");
}
