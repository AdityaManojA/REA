//! Off-screen pixel tests of image fills. Sample points are chosen at texel centres, where
//! bilinear sampling returns the texel's own colour. Each test skips (printing SKIPPED)
//! when there is no GPU adapter.

use std::io::Cursor;
use std::sync::Arc;

use kurbo::{Affine, Size, Vec2};
use rf_model::{
    Color, Document, Gradient, GradientStop, ImageBlob, ImageFormat, ImagePaint, ImageScaleMode, NewNode, NodeKind, Paint,
    PaintKind,
};
use rf_scene::Viewport;
use vello::Scene;

use crate::{build_scene, render_offscreen, scene_stats, BackendChoice, RenderError};

const VIEW: Viewport = Viewport { pan: Vec2::ZERO, zoom: 1.0 };
const N: usize = 100;
/// The node: 80 × 40 at (10, 30).
const AT: (f64, f64) = (10.0, 30.0);

/// Texel (i, j) of the 4 × 4 test image: every texel a different colour.
fn texel(i: usize, j: usize) -> [u8; 3] {
    [(i * 80) as u8, (j * 80) as u8, 200]
}

fn test_png() -> Vec<u8> {
    let img = image::RgbaImage::from_fn(4, 4, |x, y| {
        let [r, g, b] = texel(x as usize, y as usize);
        image::Rgba([r, g, b, 255])
    });
    let mut out = Vec::new();
    img.write_to(&mut Cursor::new(&mut out), image::ImageFormat::Png).unwrap();
    out
}

/// A document with one 80 × 40 rectangle at `AT` filled with `fills` (the test image's
/// paints refer to it as `$img`, filled in here).
fn doc_with(fills: impl FnOnce(rf_model::ImageId) -> Vec<Paint>) -> Document {
    let mut doc = Document::new(1);
    let bytes: Arc<[u8]> = test_png().into();
    let id = doc.add_image(ImageBlob { format: ImageFormat::Png, width: 4, height: 4, bytes }).unwrap();
    let mut n = NewNode::new(NodeKind::RoundedRectangle, "img", Size::new(80.0, 40.0));
    n.transform = Affine::translate(AT);
    n.fills = fills(id);
    doc.insert(doc.first_page(), 0, n).unwrap();
    doc
}

fn image_paint(id: rf_model::ImageId, mode: ImageScaleMode) -> ImagePaint {
    ImagePaint::new(id, mode)
}

fn render(doc: &Document) -> Option<Vec<u8>> {
    let mut scene = Scene::new();
    build_scene(doc, &VIEW, &mut scene);
    let bg = vello::peniko::Color::from_rgba8(255, 255, 255, 255);
    match render_offscreen(BackendChoice::Auto, &scene, N as u32, N as u32, bg) {
        Ok(p) => Some(p),
        Err(RenderError::NoAdapter(_)) => {
            println!("SKIPPED: no GPU adapter");
            None
        }
        Err(e) => panic!("offscreen render failed: {e}"),
    }
}

/// The pixel at node-local (x, y).
fn px(p: &[u8], x: f64, y: f64) -> [u8; 3] {
    let (x, y) = ((x + AT.0) as usize, (y + AT.1) as usize);
    let i = (y * N + x) * 4;
    [p[i], p[i + 1], p[i + 2]]
}

#[track_caller]
fn assert_near(got: [u8; 3], want: [u8; 3], tol: u8, what: &str) {
    assert!(got.iter().zip(want).all(|(a, b)| a.abs_diff(b) <= tol), "{what}: got {got:?}, want {want:?} ±{tol}");
}

/// Renders one mode and checks texel (i, j) at node-local `at(i, j)` for every listed texel.
fn check_mode(paint: impl FnOnce(rf_model::ImageId) -> ImagePaint, texels: &[(usize, usize)], at: impl Fn(usize, usize) -> (f64, f64)) -> Option<Vec<u8>> {
    let doc = doc_with(|id| vec![Paint::Image(paint(id))]);
    let p = render(&doc)?;
    for &(i, j) in texels {
        let (x, y) = at(i, j);
        assert_near(px(&p, x, y), texel(i, j), 12, &format!("texel ({i},{j}) at local ({x},{y})"));
    }
    Some(p)
}

fn all(is: std::ops::Range<usize>, js: std::ops::Range<usize>) -> Vec<(usize, usize)> {
    is.flat_map(|i| js.clone().map(move |j| (i, j))).collect()
}

#[test]
fn fill_covers_the_box_cropping_top_and_bottom() {
    // Scale 20 (80 / 4), centred: offset y -20, so rows 0 and 3 are cut off.
    check_mode(|id| image_paint(id, ImageScaleMode::Fill), &all(0..4, 1..3), |i, j| (20.0 * i as f64 + 10.0, 20.0 * j as f64 - 10.0));
}

#[test]
fn fit_is_contained_and_centred_leaving_the_sides_empty() {
    // Scale 10 (40 / 4), offset x 20.
    let Some(p) = check_mode(|id| image_paint(id, ImageScaleMode::Fit), &all(0..4, 0..4), |i, j| (20.0 + 10.0 * i as f64 + 5.0, 10.0 * j as f64 + 5.0))
    else {
        return;
    };
    assert_near(px(&p, 8.0, 20.0), [255, 255, 255], 2, "left of the image is empty");
    assert_near(px(&p, 72.0, 20.0), [255, 255, 255], 2, "right of the image is empty");
}

#[test]
fn tile_repeats_at_its_scale() {
    // Scale 10: two 40 × 40 tiles side by side.
    let tile = |id| ImagePaint { scale: 10.0, ..image_paint(id, ImageScaleMode::Tile) };
    let doc = doc_with(|id| vec![Paint::Image(tile(id))]);
    let Some(p) = render(&doc) else { return };
    for k in 0..2 {
        for (i, j) in all(0..4, 0..4) {
            let (x, y) = (40.0 * k as f64 + 10.0 * i as f64 + 5.0, 10.0 * j as f64 + 5.0);
            assert_near(px(&p, x, y), texel(i, j), 12, &format!("tile {k} texel ({i},{j})"));
        }
    }
}

#[test]
fn crop_places_the_image_by_its_transform() {
    // The image's unit square maps to node units (2u - 0.5, 2v - 0.5): texels 40 × 20 local,
    // starting at (-40, -20); only the middle texels show.
    let crop = |id| ImagePaint { crop: Affine::scale(2.0) * Affine::translate((-0.25, -0.25)), ..image_paint(id, ImageScaleMode::Crop) };
    check_mode(crop, &all(1..3, 1..3), |i, j| (40.0 * i as f64 - 20.0, 20.0 * j as f64 - 10.0));
}

#[test]
fn image_opacity_and_a_gradient_stacked_above() {
    // 50% image over the white background.
    let doc = doc_with(|id| vec![Paint::Image(image_paint(id, ImageScaleMode::Fill)).with_style(0.5, true)]);
    assert_eq!(scene_stats(&doc, &VIEW).fills, 1);
    let Some(p) = render(&doc) else { return };
    let half = |c: [u8; 3]| c.map(|v| ((u16::from(v) + 255) / 2) as u8);
    assert_near(px(&p, 30.0, 10.0), half(texel(1, 1)), 12, "half-transparent image");
    // A gradient of half-transparent red above the image: red over the texel.
    let red = Color { r: 1.0, g: 0.0, b: 0.0, a: 0.5 };
    let g = Gradient::new(PaintKind::Linear, vec![GradientStop::new(0.0, red), GradientStop::new(1.0, red)]);
    let doc = doc_with(|id| vec![Paint::Image(image_paint(id, ImageScaleMode::Fill)), Paint::LinearGradient(g)]);
    assert_eq!(scene_stats(&doc, &VIEW).fills, 2);
    let Some(p) = render(&doc) else { return };
    for (i, j) in [(1, 1), (2, 2)] {
        let [r, g, b] = texel(i, j);
        let want = [((u16::from(r) + 255) / 2) as u8, g / 2, b / 2];
        assert_near(px(&p, 20.0 * i as f64 + 10.0, 20.0 * j as f64 - 10.0), want, 12, "red over the image");
    }
    // A hidden image and a missing image draw nothing.
    let doc = doc_with(|id| vec![Paint::Image(image_paint(id, ImageScaleMode::Fill)).with_style(1.0, false)]);
    assert_eq!(scene_stats(&doc, &VIEW).fills, 0);
    let doc = doc_with(|_| vec![Paint::Image(image_paint(rf_model::ImageId::of(b"none"), ImageScaleMode::Fill))]);
    let Some(p) = render(&doc) else { return };
    assert_near(px(&p, 40.0, 20.0), [255, 255, 255], 1, "missing image");
}

#[test]
fn adjustments_change_the_drawn_pixels_and_png_export_bytes() {
    // Saturation -1: every texel becomes its own luma grey.
    let grey = |id| ImagePaint { adjust: rf_model::ImageAdjust { saturation: -1.0, ..Default::default() }, ..image_paint(id, ImageScaleMode::Fill) };
    let doc = doc_with(|id| vec![Paint::Image(grey(id))]);
    let ip = doc.get(doc.children(doc.first_page())[0]).unwrap().fills[0].image().unwrap().clone();
    let png = crate::adjusted_png(&doc, &ip).expect("adjusted png");
    let d = crate::decode_image(&png).unwrap();
    assert_eq!((d.width, d.height), (4, 4));
    assert!(d.rgba.chunks(4).all(|p| p[0] == p[1] && p[1] == p[2]));
    assert!(crate::adjusted_png(&doc, &image_paint(ip.image.clone(), ImageScaleMode::Fill)).is_none());
    let Some(p) = render(&doc) else { return };
    let [r, g, b] = px(&p, 30.0, 10.0);
    assert!(r.abs_diff(g) <= 3 && g.abs_diff(b) <= 3, "grey: {r} {g} {b}");
}
