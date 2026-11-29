//! Off-screen pixel tests of paints, gradients, layer opacity and blend modes. Each skips
//! (printing SKIPPED) when there is no GPU adapter.

use kurbo::{Affine, Size, Vec2};
use rf_model::{
    BlendMode, Color, Document, Gradient, GradientStop, NewNode, NodeId, NodeKind, Paint, PaintKind, Stroke, TextProps,
};
use rf_scene::Viewport;
use vello::Scene;

use crate::{build_scene, measure_text, render_offscreen, scene_stats, BackendChoice, RenderError};

const VIEW: Viewport = Viewport { pan: Vec2::ZERO, zoom: 1.0 };
const N: usize = 100;

fn rgb(r: u8, g: u8, b: u8) -> Color {
    let f = |v: u8| f32::from(v) / 255.0;
    Color { r: f(r), g: f(g), b: f(b), a: 1.0 }
}

fn solid(r: u8, g: u8, b: u8) -> Paint {
    Paint::Solid(rgb(r, g, b))
}

fn stops(a: Color, b: Color) -> Vec<GradientStop> {
    vec![GradientStop::new(0.0, a), GradientStop::new(1.0, b)]
}

/// A rectangle at (x, y) of size w×h under `parent`.
fn rect(doc: &mut Document, parent: NodeId, x: f64, y: f64, w: f64, h: f64, fills: Vec<Paint>) -> NodeId {
    let mut n = NewNode::new(NodeKind::RoundedRectangle, "r", Size::new(w, h));
    n.transform = Affine::translate((x, y));
    n.fills = fills;
    let i = doc.children(parent).len();
    doc.insert(parent, i, n).unwrap()
}

/// N×N straight-alpha RGBA over an opaque white background, or None when there is no adapter.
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

fn px(p: &[u8], x: usize, y: usize) -> [u8; 3] {
    let i = (y * N + x) * 4;
    [p[i], p[i + 1], p[i + 2]]
}

fn near(got: [u8; 3], want: [u8; 3], tol: u8) -> bool {
    got.iter().zip(want).all(|(a, b)| a.abs_diff(b) <= tol)
}

#[track_caller]
fn assert_near(got: [u8; 3], want: [u8; 3], tol: u8, what: &str) {
    assert!(near(got, want, tol), "{what}: got {got:?}, want {want:?} ±{tol}");
}

#[test]
fn stacked_fills_composite_bottom_to_top_and_hidden_ones_are_skipped() {
    let mut doc = Document::new(1);
    let root = doc.first_page();
    let green_quarter = Paint::Solid(rgb(0, 255, 0)).with_style(0.25, true);
    rect(&mut doc, root, 0.0, 0.0, 50.0, 100.0, vec![solid(255, 0, 0), green_quarter]);
    // Right half: red, then a hidden blue and a zero-opacity blue: still pure red.
    let hidden = solid(0, 0, 255).with_style(1.0, false);
    let clear = solid(0, 0, 255).with_style(0.0, true);
    rect(&mut doc, root, 50.0, 0.0, 50.0, 100.0, vec![solid(255, 0, 0), hidden, clear]);
    assert_eq!(scene_stats(&doc, &VIEW).fills, 3, "hidden and transparent paints are not drawn");
    let Some(p) = render(&doc) else { return };
    // Green at 25% over red: (191, 64, 0). The reverse order would give (64, 191, 0).
    assert_near(px(&p, 25, 50), [191, 64, 0], 3, "green over red");
    assert_near(px(&p, 75, 50), [255, 0, 0], 1, "hidden paints not drawn");
}

#[test]
fn linear_gradient_runs_from_start_to_end_colour() {
    let mut doc = Document::new(1);
    let root = doc.first_page();
    let g = Gradient::new(PaintKind::Linear, stops(rgb(255, 0, 0), rgb(0, 0, 255)));
    rect(&mut doc, root, 0.0, 0.0, 100.0, 50.0, vec![Paint::LinearGradient(g)]);
    // Below: the same at 90° (top to bottom) scaled into a 100×50 box.
    let g = Gradient::linear_at(90.0, stops(rgb(255, 0, 0), rgb(0, 0, 255)));
    rect(&mut doc, root, 0.0, 50.0, 100.0, 50.0, vec![Paint::LinearGradient(g)]);
    let Some(p) = render(&doc) else { return };
    assert_near(px(&p, 0, 25), [255, 0, 0], 6, "left edge");
    assert_near(px(&p, 99, 25), [0, 0, 255], 6, "right edge");
    let mid = px(&p, 50, 25);
    assert!(mid[0] > 90 && mid[0] < 165 && mid[2] > 90 && mid[2] < 165, "middle is in between: {mid:?}");
    assert_near(px(&p, 50, 50), [255, 0, 0], 8, "90°: top edge");
    assert_near(px(&p, 50, 99), [0, 0, 255], 8, "90°: bottom edge");
}

#[test]
fn radial_gradient_centre_and_edge() {
    let mut doc = Document::new(1);
    let root = doc.first_page();
    let g = Gradient::new(PaintKind::Radial, stops(rgb(255, 255, 0), rgb(0, 0, 0)));
    rect(&mut doc, root, 0.0, 0.0, 100.0, 100.0, vec![Paint::RadialGradient(g)]);
    let Some(p) = render(&doc) else { return };
    assert_near(px(&p, 50, 50), [255, 255, 0], 8, "centre");
    assert_near(px(&p, 50, 99), [0, 0, 0], 8, "edge (radius = half the box)");
    assert_near(px(&p, 2, 2), [0, 0, 0], 2, "corner pads with the last stop");
    let q = px(&p, 75, 50);
    assert!(q[0] > 90 && q[0] < 170 && q[2] < 5, "half way: {q:?}");
}

#[test]
fn angular_gradient_sweeps_clockwise_from_the_start_direction() {
    let mut doc = Document::new(1);
    let root = doc.first_page();
    let g = Gradient::new(PaintKind::Angular, stops(rgb(255, 0, 0), rgb(0, 0, 255)));
    rect(&mut doc, root, 0.0, 0.0, 100.0, 100.0, vec![Paint::AngularGradient(g)]);
    let Some(p) = render(&doc) else { return };
    let just_below = px(&p, 95, 52); // a few degrees clockwise of the start direction
    let just_above = px(&p, 95, 47); // almost a full turn
    let left = px(&p, 5, 50); // half a turn
    let down = px(&p, 50, 95); // a quarter turn
    println!("angular: below {just_below:?} above {just_above:?} left {left:?} down {down:?}");
    assert!(just_below[0] > 230 && just_below[2] < 25, "start colour: {just_below:?}");
    assert!(just_above[2] > 230 && just_above[0] < 25, "end colour: {just_above:?}");
    assert!(left[0].abs_diff(left[2]) < 20 && left[0] > 100, "half way: {left:?}");
    assert!(down[0] > down[2] + 60, "a quarter turn is still mostly the start colour: {down:?}");
}

#[test]
fn gradient_stroke() {
    let mut doc = Document::new(1);
    let root = doc.first_page();
    let id = rect(&mut doc, root, 10.0, 10.0, 80.0, 80.0, vec![]);
    let g = Gradient::new(PaintKind::Linear, stops(rgb(255, 0, 0), rgb(0, 0, 255)));
    doc.get_mut(id).unwrap().strokes = vec![Stroke { paint: Paint::LinearGradient(g), width: 8.0, ..Default::default() }];
    let Some(p) = render(&doc) else { return };
    let (l, r) = (px(&p, 10, 50), px(&p, 90, 50));
    assert!(l[0] > 220 && l[2] < 40, "left side red: {l:?}");
    assert!(r[2] > 220 && r[0] < 40, "right side blue: {r:?}");
    assert_near(px(&p, 50, 50), [255, 255, 255], 0, "no fill inside");
}

#[test]
fn gradient_text_fill_spans_the_text_box() {
    let props = TextProps::new("IIIIIIIIII", 60.0);
    let size = measure_text(&props, f64::INFINITY);
    if size.width < 20.0 {
        println!("SKIPPED: no system font");
        return;
    }
    let mut doc = Document::new(1);
    let root = doc.first_page();
    let mut n = NewNode::new(NodeKind::Text, "t", size);
    n.props = rf_model::NodeProps::Text(props);
    n.transform = Affine::translate((2.0, 2.0));
    n.fills = vec![Paint::LinearGradient(Gradient::new(PaintKind::Linear, stops(rgb(255, 0, 0), rgb(0, 0, 255))))];
    doc.insert(root, 0, n).unwrap();
    let Some(p) = render(&doc) else { return };
    // Leftmost and rightmost glyph pixels inside the canvas along the middle row.
    let y = (2.0 + size.height / 2.0).min(N as f64 - 1.0) as usize;
    let inked: Vec<(usize, [u8; 3])> = (0..N).map(|x| (x, px(&p, x, y))).filter(|(_, c)| c[1] < 100).collect();
    assert!(inked.len() > 4, "glyphs drawn: {inked:?}");
    // Fully inked pixels (antialiased edges mix with the white background): the red share
    // r / (r + b) falls from 1 at the box's left edge to 0 at its right, linearly in x.
    let solid: Vec<(usize, [u8; 3])> = inked.iter().copied().filter(|(_, c)| c[1] < 10).collect();
    assert!(solid.len() > 4, "{inked:?}");
    for (x, c) in [solid[0], solid[solid.len() - 1]] {
        let share = f64::from(c[0]) / (f64::from(c[0]) + f64::from(c[2])).max(1.0);
        let want = 1.0 - (x as f64 + 0.5 - 2.0) / size.width;
        println!("text gradient at x {x}: {c:?} red share {share:.2}, want {want:.2}");
        assert!((share - want).abs() < 0.08, "x {x}: {c:?} share {share:.2} want {want:.2}");
    }
}

#[test]
fn group_opacity_composites_the_group_as_a_whole() {
    let mut doc = Document::new(1);
    let root = doc.first_page();
    let g = doc.insert(root, 0, NewNode::new(NodeKind::Group, "g", Size::ZERO)).unwrap();
    rect(&mut doc, g, 10.0, 10.0, 50.0, 50.0, vec![solid(0, 0, 0)]);
    rect(&mut doc, g, 40.0, 40.0, 50.0, 50.0, vec![solid(0, 0, 0)]);
    doc.get_mut(g).unwrap().opacity = 0.5;
    assert_eq!(scene_stats(&doc, &VIEW).layers, 1);
    let Some(p) = render(&doc) else { return };
    let (one, overlap) = (px(&p, 20, 20), px(&p, 50, 50));
    assert_near(one, [128, 128, 128], 3, "single shape at 50%");
    assert_eq!(one, overlap, "the overlap is not darker: the group is composited once");
    assert_near(px(&p, 95, 5), [255, 255, 255], 0, "background");
    // Zero opacity: nothing drawn at all.
    doc.get_mut(g).unwrap().opacity = 0.0;
    assert_eq!(scene_stats(&doc, &VIEW), crate::SceneStats::default());
}

// ---- blend modes against the W3C formulas ----

fn lum(c: [f64; 3]) -> f64 {
    0.3 * c[0] + 0.59 * c[1] + 0.11 * c[2]
}

fn clip_color(c: [f64; 3]) -> [f64; 3] {
    let l = lum(c);
    let n = c[0].min(c[1]).min(c[2]);
    let x = c[0].max(c[1]).max(c[2]);
    let mut c = c;
    if n < 0.0 {
        c = c.map(|v| l + (v - l) * l / (l - n));
    }
    if x > 1.0 {
        c = c.map(|v| l + (v - l) * (1.0 - l) / (x - l));
    }
    c
}

fn set_lum(c: [f64; 3], l: f64) -> [f64; 3] {
    let d = l - lum(c);
    clip_color(c.map(|v| v + d))
}

fn sat(c: [f64; 3]) -> f64 {
    c[0].max(c[1]).max(c[2]) - c[0].min(c[1]).min(c[2])
}

fn set_sat(c: [f64; 3], s: f64) -> [f64; 3] {
    let (mx, mn) = (c[0].max(c[1]).max(c[2]), c[0].min(c[1]).min(c[2]));
    if mx > mn {
        c.map(|v| (v - mn) * s / (mx - mn))
    } else {
        [0.0; 3]
    }
}

/// W3C Compositing and Blending Level 1, opaque source over opaque backdrop.
fn reference(mode: BlendMode, b: [f64; 3], s: [f64; 3]) -> [f64; 3] {
    let sep = |f: fn(f64, f64) -> f64| [f(b[0], s[0]), f(b[1], s[1]), f(b[2], s[2])];
    fn hard_light(b: f64, s: f64) -> f64 {
        if s <= 0.5 { b * 2.0 * s } else { let s2 = 2.0 * s - 1.0; b + s2 - b * s2 }
    }
    match mode {
        BlendMode::Normal => s,
        BlendMode::Multiply => sep(|b, s| b * s),
        BlendMode::Screen => sep(|b, s| b + s - b * s),
        BlendMode::Overlay => sep(|b, s| hard_light(s, b)),
        BlendMode::Darken => sep(f64::min),
        BlendMode::Lighten => sep(f64::max),
        BlendMode::ColorDodge => sep(|b, s| if b == 0.0 { 0.0 } else if s >= 1.0 { 1.0 } else { (b / (1.0 - s)).min(1.0) }),
        BlendMode::ColorBurn => sep(|b, s| if b >= 1.0 { 1.0 } else if s <= 0.0 { 0.0 } else { 1.0 - ((1.0 - b) / s).min(1.0) }),
        BlendMode::HardLight => sep(hard_light),
        BlendMode::SoftLight => sep(|b, s| {
            if s <= 0.5 {
                b - (1.0 - 2.0 * s) * b * (1.0 - b)
            } else {
                let d = if b <= 0.25 { ((16.0 * b - 12.0) * b + 4.0) * b } else { b.sqrt() };
                b + (2.0 * s - 1.0) * (d - b)
            }
        }),
        BlendMode::Difference => sep(|b, s| (b - s).abs()),
        BlendMode::Exclusion => sep(|b, s| b + s - 2.0 * b * s),
        BlendMode::Hue => set_lum(set_sat(s, sat(b)), lum(b)),
        BlendMode::Saturation => set_lum(set_sat(b, sat(s)), lum(b)),
        BlendMode::Color => set_lum(s, lum(b)),
        BlendMode::Luminosity => set_lum(b, lum(s)),
    }
}

/// Every blend mode: a 50×100 source rect over a full-canvas backdrop, compared with the W3C
/// formula (in the sRGB-encoded values, as browsers blend). Multiply and Screen are also
/// checked against hand-computed values.
#[test]
fn blend_modes_match_the_w3c_formulas() {
    let unit = |c: [u8; 3]| c.map(|v| f64::from(v) / 255.0);
    let mut failures = Vec::new();
    for (backdrop, source) in [([200u8, 120, 40], [60u8, 180, 230]), ([100, 150, 200], [50, 40, 30])] {
        let mut doc = Document::new(1);
        let root = doc.first_page();
        rect(&mut doc, root, 0.0, 0.0, 100.0, 100.0, vec![solid(backdrop[0], backdrop[1], backdrop[2])]);
        let top = rect(&mut doc, root, 0.0, 0.0, 50.0, 100.0, vec![solid(source[0], source[1], source[2])]);
        for mode in BlendMode::ALL {
            doc.get_mut(top).unwrap().blend_mode = mode;
            let Some(p) = render(&doc) else { return };
            let want = reference(mode, unit(backdrop), unit(source)).map(|v| (v.clamp(0.0, 1.0) * 255.0).round() as u8);
            let got = px(&p, 25, 50);
            assert_near(px(&p, 75, 50), backdrop, 0, "outside the source the backdrop is untouched");
            println!("{:<11} got {got:?} want {want:?}", mode.name());
            if !near(got, want, 3) {
                failures.push(format!("{} over {backdrop:?}: got {got:?} want {want:?}", mode.name()));
            }
            if backdrop == [200, 120, 40] && mode == BlendMode::Multiply {
                assert_near(got, [47, 85, 36], 2, "multiply by hand");
            }
            if backdrop == [200, 120, 40] && mode == BlendMode::Screen {
                assert_near(got, [213, 215, 234], 2, "screen by hand");
            }
        }
    }
    assert!(failures.is_empty(), "{failures:#?}");
}

#[test]
fn blend_mode_applies_to_a_group_with_its_children() {
    let mut doc = Document::new(1);
    let root = doc.first_page();
    rect(&mut doc, root, 0.0, 0.0, 100.0, 100.0, vec![solid(255, 128, 0)]);
    let g = doc.insert(root, 1, NewNode::new(NodeKind::Group, "g", Size::ZERO)).unwrap();
    rect(&mut doc, g, 0.0, 0.0, 50.0, 100.0, vec![solid(128, 128, 255)]);
    doc.get_mut(g).unwrap().blend_mode = BlendMode::Multiply;
    let Some(p) = render(&doc) else { return };
    assert_near(px(&p, 25, 50), [128, 64, 0], 2, "child multiplied with the backdrop");
}
