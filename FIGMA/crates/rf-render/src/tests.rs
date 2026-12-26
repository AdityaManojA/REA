use super::*;
use kurbo::{Size, Vec2};
use rf_model::{Color as RfColor, NewNode, NodeKind, Paint, Stroke, TextAlign, TextProps};
use rf_scene::draw_order;

const VIEW: Viewport = Viewport { pan: Vec2::ZERO, zoom: 1.0 };

fn red() -> Paint {
    Paint::Solid(RfColor { r: 1.0, g: 0.0, b: 0.0, a: 1.0 })
}

/// 64x64 canvas: a red 30x30 square at (10,10) with a stroke, plus an invisible
/// rectangle (one fill, one stroke) that must not be drawn or counted.
fn fixture() -> Document {
    let mut doc = Document::new(1);
    let root = doc.first_page();
    let mut sq = NewNode::new(NodeKind::RoundedRectangle, "red", Size::new(30.0, 30.0));
    sq.transform = Affine::translate((10.0, 10.0));
    sq.fills = vec![red()];
    sq.strokes = vec![Stroke { paint: red(), width: 1.0, ..Default::default() }];
    doc.insert(root, 0, sq).unwrap();
    let mut hidden = NewNode::new(NodeKind::Frame, "hidden", Size::new(64.0, 64.0));
    hidden.fills = vec![red()];
    hidden.strokes = vec![Stroke { paint: red(), width: 2.0, ..Default::default() }];
    let hidden = doc.insert(root, 1, hidden).unwrap();
    doc.get_mut(hidden).unwrap().visible = false;
    doc
}

#[test]
fn stats_count_visible_paints_only() {
    assert_eq!(scene_stats(&fixture(), &VIEW), SceneStats { fills: 1, strokes: 1, layers: 0 });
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
        NodeKind::Text,
    ] {
        assert!(kinds.contains(&k), "demo is missing {k:?}");
    }
    let stats = scene_stats(&doc, &VIEW);
    assert_eq!(stats, SceneStats { fills: 9, strokes: 5, layers: 0 });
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

/// Ruler guides, smart-guide lines and measurements are 1 px lines in their own colours;
/// a guide crosses the whole canvas, over the document.
#[test]
fn offscreen_overlay_guides_and_snap_lines() {
    let mut scene = Scene::new();
    build_scene(&fixture(), &VIEW, &mut scene);
    let overlay = Overlay {
        guides: vec![
            GuideMark { axis: rf_model::GuideAxis::X, position: 30.0, active: false },
            GuideMark { axis: rf_model::GuideAxis::Y, position: 50.0, active: true },
        ],
        snap_lines: vec![kurbo::Line::new((5.0, 45.0), (5.0, 60.0))],
        measures: vec![kurbo::Line::new((45.0, 5.0), (60.0, 5.0))],
        ..Default::default()
    };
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
    let px = |x: usize, y: usize| pixels[(y * 64 + x) * 4..(y * 64 + x) * 4 + 4].to_vec();
    let rgba = |c: vello::peniko::Color| c.to_rgba8().to_u8_array().to_vec();
    assert_eq!(px(30, 2), rgba(GUIDE_COLOR), "vertical guide above the square");
    assert_eq!(px(30, 25), rgba(GUIDE_COLOR), "the guide is drawn over the document");
    assert_eq!(px(60, 50), rgba(GUIDE_ACTIVE), "the dragged guide");
    assert_eq!(px(5, 52), rgba(SNAP_COLOR), "alignment line");
    assert_eq!(px(52, 5), rgba(MEASURE_COLOR), "measurement");
    assert_eq!(px(20, 58), vec![0, 0, 0, 255], "background");
}

/// Finding: `render_offscreen` returns STRAIGHT (non-premultiplied) alpha. A 50%-alpha red
/// rectangle over a transparent background reads back as (255, 0, 0, ~128); premultiplied
/// would be (~128, 0, 0, ~128). So its output can go straight to `write_png`.
#[test]
fn offscreen_output_is_straight_alpha() {
    let mut doc = Document::new(1);
    let root = doc.first_page();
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

// ---- text ----

/// A layouter with system fonts, or None (after printing SKIPPED) when none resolve.
fn font_layouter() -> Option<TextLayouter> {
    let mut l = TextLayouter::new();
    if l.layout(&TextProps::new("I", 20.0), f64::INFINITY).has_glyphs() {
        Some(l)
    } else {
        println!("SKIPPED: no system font");
        None
    }
}

fn props(content: &str, size: f64, align: TextAlign) -> TextProps {
    TextProps { content: content.into(), font_size: size, align, ..TextProps::new("", size) }
}

#[test]
fn text_height_grows_as_wrap_width_shrinks() {
    let Some(mut l) = font_layouter() else { return };
    let p = props("the quick brown fox jumps over the lazy dog", 20.0, TextAlign::Left);
    let wide = l.layout(&p, 10_000.0).height();
    let narrow = l.layout(&p, 120.0).height();
    let one_word = l.layout(&p, 1.0).height();
    println!("heights: wide {wide}, narrow {narrow}, per-word {one_word}");
    assert!(wide > 15.0 && wide < 40.0, "one line at 20px: {wide}");
    assert!(narrow > 2.0 * wide, "{narrow} vs {wide}");
    assert!(one_word > narrow);
    // Explicit newlines add lines; the natural width re-wraps to the same lines.
    let two = l.layout(&props("a\nb", 20.0, TextAlign::Left), 10_000.0).height();
    assert!((two - 2.0 * wide).abs() < 1.0, "{two} vs 2x{wide}");
    let natural = measure_text(&p, f64::INFINITY);
    assert!(natural.width > 200.0 && natural.width < 10_000.0, "{natural:?}");
    assert_eq!(measure_text(&p, natural.width), natural, "no extra wrap at the natural width");
    assert_eq!(measure_text(&p, 120.0), Size::new(120.0, narrow));
}

#[test]
fn text_alignment_shifts_glyphs() {
    let Some(mut l) = font_layouter() else { return };
    let xs = |l: &mut TextLayouter, a| l.layout(&props("Hi", 20.0, a), 300.0).glyph_xs();
    let (left, center, right) = (xs(&mut l, TextAlign::Left), xs(&mut l, TextAlign::Center), xs(&mut l, TextAlign::Right));
    println!("first glyph x: left {}, center {}, right {}", left[0], center[0], right[0]);
    assert_eq!(left.len(), 2);
    assert!(left[0].abs() < 1.0);
    let w = l.layout(&props("Hi", 20.0, TextAlign::Left), 300.0).width() as f32;
    assert!((center[0] - (300.0 - w) / 2.0).abs() < 2.0, "{center:?} w {w}");
    assert!((right[0] - (300.0 - w)).abs() < 2.0, "{right:?} w {w}");
}

/// Black "IIII" at 100px on white: each I's stem is dark, outside the box is background.
#[test]
fn offscreen_text_pixels() {
    offscreen_text_pixels_for(props("IIII", 100.0, TextAlign::Left));
}

/// The same in a bundled non-default family, bold italic.
#[test]
fn offscreen_text_pixels_bundled_family() {
    offscreen_text_pixels_for(TextProps {
        family: "JetBrains Mono".into(),
        weight: 700,
        italic: true,
        ..props("IIII", 100.0, TextAlign::Left)
    });
}

fn offscreen_text_pixels_for(p: TextProps) {
    let Some(mut l) = font_layouter() else { return };
    let size = measure_text(&p, f64::INFINITY);
    let mut doc = Document::new(1);
    let mut n = NewNode::new(NodeKind::Text, "t", size);
    n.transform = Affine::translate((10.0, 10.0));
    n.props = rf_model::NodeProps::Text(p.clone());
    n.fills = vec![Paint::Solid(RfColor { r: 0.0, g: 0.0, b: 0.0, a: 1.0 })];
    doc.insert(doc.first_page(), 0, n).unwrap();
    let mut scene = Scene::new();
    build_scene_with(&doc, &VIEW, &mut l, &mut scene);
    let (w, h) = (256usize, 160usize);
    assert!(size.width + 10.0 < w as f64 && size.height + 10.0 < h as f64, "{size:?}");
    let white = vello::peniko::Color::from_rgba8(255, 255, 255, 255);
    let pixels = match render_offscreen(BackendChoice::Auto, &scene, w as u32, h as u32, white) {
        Ok(p) => p,
        Err(RenderError::NoAdapter(_)) => {
            println!("SKIPPED: no GPU adapter");
            return;
        }
        Err(e) => panic!("offscreen render failed: {e}"),
    };
    let px = |x: f64, y: f64| {
        let i = (y as usize * w + x as usize) * 4;
        <[u8; 4]>::try_from(&pixels[i..i + 4]).unwrap()
    };
    let layout = l.layout(&p, f64::INFINITY);
    let stems = layout.glyph_stems();
    assert_eq!(stems.len(), 4);
    for (x, y) in stems {
        let c = px(10.0 + x, 10.0 + y);
        assert!(c[0] < 64 && c[1] < 64 && c[2] < 64, "stem at ({x},{y}) is {c:?}");
    }
    assert_eq!(px(10.0 + size.width + 5.0, 10.0 + size.height / 2.0), [255, 255, 255, 255], "right of the box");
    assert_eq!(px(5.0, 5.0), [255, 255, 255, 255], "above-left of the box");
}

#[test]
fn text_without_fonts_draws_nothing_and_does_not_panic() {
    let mut l = TextLayouter::without_fonts();
    let p = props("Hello\nworld", 20.0, TextAlign::Center);
    let layout = l.layout(&p, 100.0);
    assert!(!layout.has_glyphs());
    assert!((layout.height() - 48.0).abs() < 1e-9, "fallback 2 lines x 1.2 x 20: {}", layout.height());
    let mut doc = Document::new(1);
    let mut n = NewNode::new(NodeKind::Text, "t", Size::new(100.0, 48.0));
    n.props = rf_model::NodeProps::Text(p);
    n.fills = vec![red()];
    n.strokes = vec![Stroke { paint: red(), width: 1.0, ..Default::default() }];
    let id = doc.insert(doc.first_page(), 0, n).unwrap();
    let before = rf_scene::world_bounds(&doc, id);
    let mut scene = Scene::new();
    build_scene_with(&doc, &VIEW, &mut l, &mut scene);
    assert_eq!(rf_scene::world_bounds(&doc, id), before);
    assert_eq!(rf_scene::world_bounds(&doc, id), Some(kurbo::Rect::new(0.0, 0.0, 100.0, 48.0)));
    // Empty content and odd inputs are fine with or without fonts.
    for wrap in [0.0, -5.0, f64::NAN, f64::INFINITY] {
        let _ = l.layout(&props("", 20.0, TextAlign::Right), wrap).height();
        let _ = measure_text(&props("", f64::NAN, TextAlign::Right), wrap);
    }
}

/// Decides whether layouts need caching: times a full build of 200 text nodes.
#[test]
fn many_text_nodes_build_time() {
    let Some(mut l) = font_layouter() else { return };
    let mut doc = Document::new(1);
    for i in 0..200 {
        let p = props(&format!("Text node number {i} with a few words to wrap"), 14.0, TextAlign::Left);
        let mut n = NewNode::new(NodeKind::Text, "t", Size::new(150.0, 40.0));
        n.transform = Affine::translate(((i % 20) as f64 * 160.0, (i / 20) as f64 * 50.0));
        n.props = rf_model::NodeProps::Text(p);
        n.fills = vec![red()];
        doc.insert(doc.first_page(), i, n).unwrap();
    }
    let mut scene = Scene::new();
    build_scene_with(&doc, &VIEW, &mut l, &mut scene); // warm-up: font loading
    let t = std::time::Instant::now();
    for _ in 0..5 {
        scene.reset();
        build_scene_with(&doc, &VIEW, &mut l, &mut scene);
    }
    let per = t.elapsed() / 5;
    println!("200 text nodes: {per:?} per build_scene (cached)");
    assert!(per < std::time::Duration::from_secs(2), "{per:?}");
    assert_eq!(l.cache_len(), 200);
    // Uncached cost, for comparison.
    let t = std::time::Instant::now();
    for id in draw_order(&doc) {
        let n = doc.get(id).unwrap();
        if let rf_model::NodeProps::Text(p) = &n.props {
            let _ = l.layout(p, n.size.width);
        }
    }
    println!("200 text nodes: {:?} to lay out uncached", t.elapsed());
    // Edited text replaces its entry instead of piling up; hidden nodes drop out.
    let first = draw_order(&doc)[0];
    if let rf_model::NodeProps::Text(p) = &mut doc.get_mut(first).unwrap().props {
        p.content.push('!');
    }
    build_scene_with(&doc, &VIEW, &mut l, &mut scene);
    assert_eq!(l.cache_len(), 200);
    doc.get_mut(first).unwrap().visible = false;
    build_scene_with(&doc, &VIEW, &mut l, &mut scene);
    assert_eq!(l.cache_len(), 199);
}

/// A layout grid draws its lines in its colour, only inside the frame, and a huge frame
/// zoomed far in stays cheap (only on-screen lines are built).
#[test]
fn offscreen_overlay_layout_grid() {
    let grid = |frame, cell| GridMark { frame, shape: GridShape::Cells(cell), color: vello::peniko::Color::from_rgba8(0, 255, 0, 255) };
    let mut huge = Scene::new();
    let o = Overlay { grids: vec![grid(kurbo::Rect::new(0.0, 0.0, 1.0e6, 1.0e6), 1.0)], ..Default::default() };
    build_overlay(&o, &Viewport { pan: Vec2::ZERO, zoom: 256.0 }, &mut huge);
    assert!(huge.encoding().n_paths < 200, "{} paths", huge.encoding().n_paths);
    let mut scene = Scene::new();
    let o = Overlay { grids: vec![grid(kurbo::Rect::new(0.0, 0.0, 40.0, 40.0), 10.0)], ..Default::default() };
    build_overlay(&o, &VIEW, &mut scene);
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
    assert_eq!(px(10, 5), [0, 255, 0, 255], "grid line at x 10");
    assert_eq!(px(5, 30), [0, 255, 0, 255], "grid line at y 30");
    assert_eq!(px(5, 5), [0, 0, 0, 255], "inside a cell");
    assert_eq!(px(10, 50), [0, 0, 0, 255], "outside the frame");
}

/// Column and row grids are filled bands in their colour, only inside the frame.
#[test]
fn offscreen_overlay_column_and_row_grids() {
    let green = vello::peniko::Color::from_rgba8(0, 255, 0, 255);
    let frame = kurbo::Rect::new(10.0, 10.0, 50.0, 50.0);
    let mut scene = Scene::new();
    let o = Overlay {
        grids: vec![
            GridMark { frame, shape: GridShape::Columns(vec![(10.0, 20.0), (30.0, 40.0)]), color: green },
            GridMark { frame, shape: GridShape::Rows(vec![(40.0, 50.0)]), color: green },
        ],
        ..Default::default()
    };
    build_overlay(&o, &VIEW, &mut scene);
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
    assert_eq!(px(15, 25), [0, 255, 0, 255], "inside the first column");
    assert_eq!(px(35, 20), [0, 255, 0, 255], "inside the second column");
    assert_eq!(px(25, 20), [0, 0, 0, 255], "between the columns");
    assert_eq!(px(25, 45), [0, 255, 0, 255], "inside the row");
    assert_eq!(px(25, 35), [0, 0, 0, 255], "above the row");
    assert_eq!(px(15, 55), [0, 0, 0, 255], "below the frame");
    assert_eq!(px(5, 25), [0, 0, 0, 255], "left of the frame");
}

/// Two pages with different content: only the page asked for is drawn, over its own
/// background colour.
#[test]
fn only_the_given_page_is_drawn_over_its_background() {
    let mut doc = fixture();
    let mut page = NewNode::new(NodeKind::Page, "Page 2", Size::ZERO);
    page.fills = vec![Paint::Solid(RfColor { r: 0.0, g: 1.0, b: 0.0, a: 1.0 })];
    let p2 = doc.insert(doc.root(), 1, page).unwrap();
    let mut blue = NewNode::new(NodeKind::Ellipse, "blue", Size::new(20.0, 20.0));
    blue.transform = Affine::translate((40.0, 40.0));
    blue.fills = vec![Paint::Solid(RfColor { r: 0.0, g: 0.0, b: 1.0, a: 1.0 })];
    doc.insert(p2, 0, blue).unwrap();
    let p1 = doc.first_page();
    assert_eq!(page_background(&doc, p2).to_rgba8().to_u8_array(), [0, 255, 0, 255]);
    assert_eq!(page_background(&doc, p1).to_rgba8().to_u8_array(), [30, 30, 32, 255], "default: the canvas colour");
    let draw = |page: NodeId| {
        let mut scene = Scene::new();
        build_page_scene(&doc, page, &VIEW, &mut scene);
        render_offscreen(BackendChoice::Auto, &scene, 64, 64, page_background(&doc, page))
    };
    let (one, two) = match (draw(p1), draw(p2)) {
        (Ok(a), Ok(b)) => (a, b),
        (Err(RenderError::NoAdapter(_)), _) | (_, Err(RenderError::NoAdapter(_))) => {
            println!("SKIPPED: no GPU adapter");
            return;
        }
        (Err(e), _) | (_, Err(e)) => panic!("offscreen render failed: {e}"),
    };
    let px = |p: &[u8], x: usize, y: usize| p[(y * 64 + x) * 4..(y * 64 + x) * 4 + 4].to_vec();
    assert_eq!(px(&one, 25, 25), [255, 0, 0, 255], "page 1: the red square");
    assert_eq!(px(&one, 50, 50), [30, 30, 32, 255], "page 1: no blue ellipse, its background");
    assert_eq!(px(&two, 25, 25), [0, 255, 0, 255], "page 2: no red square, its green background");
    assert_eq!(px(&two, 50, 50), [0, 0, 255, 255], "page 2: the blue ellipse");
}
