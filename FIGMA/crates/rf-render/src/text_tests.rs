//! Line height, spacing, case, decorations, justification, vertical alignment, auto-resize
//! boxes and the layout cache.

use super::*;
use crate::{build_scene_with, render_offscreen, BackendChoice, RenderError};
use kurbo::Vec2;
use rf_model::{Color, Document, NewNode, NodeKind, NodeProps, Paint};
use rf_scene::Viewport;

const VIEW: Viewport = Viewport { pan: Vec2::ZERO, zoom: 1.0 };

/// A layouter with fonts, or None (after printing SKIPPED) when none resolve.
fn fonts() -> Option<TextLayouter> {
    let mut l = TextLayouter::new();
    if l.layout(&TextProps::new("I", 20.0), f64::INFINITY).has_glyphs() {
        Some(l)
    } else {
        println!("SKIPPED: no font");
        None
    }
}

fn p(content: &str, size: f64) -> TextProps {
    TextProps::new(content, size)
}

#[test]
fn line_height_sets_the_distance_between_lines() {
    let Some(mut l) = fonts() else { return };
    let auto = l.layout(&p("a\nb", 20.0), f64::INFINITY).height();
    let tall = l.layout(&TextProps { line_height: LineHeight::Percent(300.0), ..p("a\nb", 20.0) }, f64::INFINITY).height();
    let px = l.layout(&TextProps { line_height: LineHeight::Px(40.0), ..p("a\nb", 20.0) }, f64::INFINITY).height();
    let pct = l.layout(&TextProps { line_height: LineHeight::Percent(100.0), ..p("a\nb", 20.0) }, f64::INFINITY).height();
    println!("two lines: auto {auto}, 300% {tall}, 40px {px}, 100% {pct}");
    assert!(tall > auto * 2.0, "{tall} vs {auto}");
    assert!((px - 80.0).abs() < 0.5, "{px}");
    assert!((pct - 40.0).abs() < 0.5, "{pct}");
    // Baselines move apart by the line height.
    let ys = l.layout(&TextProps { line_height: LineHeight::Px(40.0), ..p("a\nb", 20.0) }, f64::INFINITY).glyph_ys();
    assert!((ys[ys.len() - 1] - ys[0] - 40.0).abs() < 0.5, "{ys:?}");
}

#[test]
fn letter_spacing_widens_and_negative_tightens() {
    let Some(mut l) = fonts() else { return };
    let w = |l: &mut TextLayouter, s: f32| l.layout(&TextProps { letter_spacing: s, ..p("abcdef", 20.0) }, f64::INFINITY).width();
    let (base, wide, tight) = (w(&mut l, 0.0), w(&mut l, 5.0), w(&mut l, -2.0));
    println!("widths: {base} {wide} {tight}");
    assert!((wide - base - 30.0).abs() <= 1.5, "6 letters x 5: {base} -> {wide}");
    assert!(tight < base - 8.0, "{base} -> {tight}");
}

#[test]
fn case_changes_the_glyphs_not_the_content() {
    let Some(mut l) = fonts() else { return };
    let lower = p("hello world", 20.0);
    let upper = TextProps { case: TextCase::Upper, ..lower.clone() };
    let (a, b) = (l.layout(&lower, f64::INFINITY), l.layout(&upper, f64::INFINITY));
    assert!(b.width() > a.width(), "capitals are wider: {} vs {}", a.width(), b.width());
    assert_ne!(a.glyph_xs(), b.glyph_xs(), "different advances");
    assert_eq!(upper.content, "hello world");
    let title = TextProps { case: TextCase::Title, ..lower.clone() };
    let t = l.layout(&title, f64::INFINITY);
    assert!(t.width() > a.width() && t.width() < b.width(), "two capitals only");
}

#[test]
fn decorations_sit_under_and_through_the_text() {
    let Some(mut l) = fonts() else { return };
    let base = p("Hxxx", 40.0);
    assert!(l.layout(&base, f64::INFINITY).decoration_rects().is_empty());
    let under = l.layout(&TextProps { underline: true, ..base.clone() }, f64::INFINITY);
    let strike = l.layout(&TextProps { strikethrough: true, ..base.clone() }, f64::INFINITY);
    let (u, s) = (under.decoration_rects(), strike.decoration_rects());
    let baseline = under.glyph_ys()[0] as f64;
    println!("baseline {baseline}, underline {u:?}, strike {s:?}");
    assert_eq!((u.len(), s.len()), (1, 1));
    assert!(u[0].y0 > baseline && u[0].y0 < baseline + 10.0, "underline just below the baseline");
    assert!(s[0].y1 < baseline - 5.0 && s[0].y0 > baseline - 30.0, "strikethrough through the x-height");
    assert!(u[0].width() >= under.width() - 1.0, "spans the text");
    let both = l.layout(&TextProps { underline: true, strikethrough: true, ..base }, f64::INFINITY);
    assert_eq!(both.decoration_rects().len(), 2);
}

/// Renders one black text node at (10,10) on white; None (after printing SKIPPED) without an
/// adapter.
fn render(l: &mut TextLayouter, props: &TextProps, size: Size, w: u32, h: u32) -> Option<Vec<u8>> {
    let mut doc = Document::new(1);
    let mut n = NewNode::new(NodeKind::Text, "t", size);
    n.transform = Affine::translate((10.0, 10.0));
    n.props = NodeProps::Text(props.clone());
    n.fills = vec![Paint::Solid(Color { r: 0.0, g: 0.0, b: 0.0, a: 1.0 })];
    doc.insert(doc.first_page(), 0, n).unwrap();
    let mut scene = Scene::new();
    build_scene_with(&doc, &VIEW, l, &mut scene);
    let white = vello::peniko::Color::from_rgba8(255, 255, 255, 255);
    match render_offscreen(BackendChoice::Auto, &scene, w, h, white) {
        Ok(px) => Some(px),
        Err(RenderError::NoAdapter(_)) => {
            println!("SKIPPED: no GPU adapter");
            None
        }
        Err(e) => panic!("offscreen render failed: {e}"),
    }
}

fn dark(pixels: &[u8], w: u32, x: f64, y: f64) -> bool {
    let i = (y as usize * w as usize + x as usize) * 4;
    pixels[i] < 100 && pixels[i + 1] < 100 && pixels[i + 2] < 100
}

#[test]
fn offscreen_underline_and_strikethrough_add_dark_rows() {
    let Some(mut l) = fonts() else { return };
    let plain = p("IIII", 80.0);
    let size = measure_text(&plain, f64::INFINITY);
    let (w, h) = (256u32, 160u32);
    let decorated = TextProps { underline: true, strikethrough: true, ..plain.clone() };
    let rects = l.layout(&decorated, f64::INFINITY).decoration_rects();
    // Between the first two stems: only a decoration can be dark there.
    let xs = l.layout(&plain, f64::INFINITY).glyph_stems();
    let gap = 10.0 + (xs[0].0 + xs[1].0) / 2.0;
    let Some(before) = render(&mut l, &plain, size, w, h) else { return };
    let after = render(&mut l, &decorated, size, w, h).expect("adapter present");
    for r in &rects {
        let y = 10.0 + (r.y0 + r.y1) / 2.0;
        assert!(!dark(&before, w, gap, y), "plain text has no ink at ({gap},{y})");
        assert!(dark(&after, w, gap, y), "decoration at ({gap},{y})");
    }
    assert_eq!(rects.len(), 2);
}

#[test]
fn justify_stretches_all_but_the_last_line_to_the_width() {
    let Some(mut l) = fonts() else { return };
    let text = "aa bb cc dd ee ff gg hh ii jj kk ll mm nn";
    let right_edge = |l: &mut TextLayouter, align| {
        let layout = l.layout(&TextProps { align, ..p(text, 20.0) }, 200.0);
        let ys = layout.glyph_ys();
        let stems = layout.glyph_stems();
        let first: Vec<f64> = stems.iter().zip(&ys).filter(|(_, y)| **y == ys[0]).map(|(s, _)| s.0).collect();
        let last: Vec<f64> = stems.iter().zip(&ys).filter(|(_, y)| **y == ys[ys.len() - 1]).map(|(s, _)| s.0).collect();
        (first.iter().cloned().fold(0.0, f64::max), last.iter().cloned().fold(0.0, f64::max))
    };
    let (left_first, left_last) = right_edge(&mut l, TextAlign::Left);
    let (just_first, just_last) = right_edge(&mut l, TextAlign::Justify);
    println!("first line ends: left {left_first}, justify {just_first}; last: {left_last} {just_last}");
    // The line's last glyph (its trailing space hangs past the edge) ends at the width.
    assert!(just_first > 195.0 && just_first < 210.0, "{just_first}");
    assert!(just_first > left_first + 3.0, "{left_first} -> {just_first}");
    assert!((just_last - left_last).abs() < 0.5, "the last line stays left");
}

#[test]
fn vertical_align_moves_the_text_inside_a_fixed_box() {
    let Some(mut l) = fonts() else { return };
    let props = |v| TextProps { vertical_align: v, auto_resize: TextAutoResize::Fixed, ..p("IIII", 40.0) };
    let layout = l.layout(&props(TextVerticalAlign::Top), f64::INFINITY);
    let text_h = layout.height();
    assert_eq!(layout.offset_in_box(TextVerticalAlign::Top, 140.0), 0.0);
    assert!((layout.offset_in_box(TextVerticalAlign::Middle, 140.0) - (140.0 - text_h) / 2.0).abs() < 1e-9);
    assert!((layout.offset_in_box(TextVerticalAlign::Bottom, 140.0) - (140.0 - text_h)).abs() < 1e-9);
    assert!(layout.offset_in_box(TextVerticalAlign::Bottom, text_h - 10.0) < 0.0, "overflow sticks out above");
    // On screen: the stems are where the offset puts them, and not at the top.
    let stems = layout.glyph_stems();
    let size = Size::new(layout.width(), 140.0);
    let (w, h) = (200u32, 170u32);
    let Some(top) = render(&mut l, &props(TextVerticalAlign::Top), size, w, h) else { return };
    let bottom = render(&mut l, &props(TextVerticalAlign::Bottom), size, w, h).unwrap();
    let shift = 140.0 - text_h;
    for (x, y) in stems {
        assert!(dark(&top, w, 10.0 + x, 10.0 + y) && !dark(&top, w, 10.0 + x, 10.0 + y + shift));
        assert!(dark(&bottom, w, 10.0 + x, 10.0 + y + shift) && !dark(&bottom, w, 10.0 + x, 10.0 + y));
    }
}

#[test]
fn paragraph_spacing_adds_space_between_paragraphs_only() {
    let Some(mut l) = fonts() else { return };
    let one = l.layout(&p("a b c", 20.0), 10.0).height(); // wraps: three lines, one paragraph
    let spaced_one = l.layout(&TextProps { paragraph_spacing: 30.0, ..p("a b c", 20.0) }, 10.0).height();
    assert!((spaced_one - one).abs() < 0.01, "no gap inside a paragraph: {one} vs {spaced_one}");
    let three = l.layout(&p("a\nb\nc", 20.0), f64::INFINITY).height();
    let spaced = l.layout(&TextProps { paragraph_spacing: 30.0, ..p("a\nb\nc", 20.0) }, f64::INFINITY);
    assert!((spaced.height() - three - 60.0).abs() < 0.5, "two gaps: {three} -> {}", spaced.height());
    // Centred paragraphs share one axis (the widest paragraph's), as without spacing.
    let centred = |s: f32| {
        let layout = TextLayouter::new().layout(&TextProps { paragraph_spacing: s, align: TextAlign::Center, ..p("wide line\nx", 20.0) }, f64::INFINITY);
        (layout.width(), layout.glyph_xs().last().copied().unwrap())
    };
    let (a, b) = (centred(0.0), centred(12.0));
    assert!((a.0 - b.0).abs() < 1e-9 && (a.1 - b.1).abs() < 0.5, "{a:?} vs {b:?}");
}

#[test]
fn no_font_fallback_heights_follow_line_height_and_spacing() {
    let mut l = TextLayouter::without_fonts();
    let mut two = |props: TextProps| l.layout(&props, 100.0).height();
    assert!((two(p("a\nb", 20.0)) - 48.0).abs() < 1e-9);
    assert!((two(TextProps { line_height: LineHeight::Px(30.0), ..p("a\nb", 20.0) }) - 60.0).abs() < 1e-9);
    assert!((two(TextProps { line_height: LineHeight::Percent(150.0), ..p("a\nb", 20.0) }) - 60.0).abs() < 1e-9);
    assert!((two(TextProps { paragraph_spacing: 10.0, ..p("a\nb", 20.0) }) - 58.0).abs() < 1e-9);
    let mut l = TextLayouter::without_fonts();
    let decorated = l.layout(&TextProps { underline: true, strikethrough: true, ..p("ab", 20.0) }, 100.0);
    assert!(!decorated.has_glyphs() && decorated.decoration_rects().is_empty(), "draws nothing");
}

#[test]
fn auto_resize_modes_decide_the_box_on_content_change() {
    let Some(_) = fonts() else { return };
    let short = p("Hi", 20.0);
    let long = p("Hello there, a much longer line", 20.0);
    let start = fit_text_box(&short, Size::ZERO);
    assert_eq!(start, measure_text(&short, f64::INFINITY));
    // Auto width: grows with the content.
    let grown = fit_text_box(&long, start);
    assert!(grown.width > start.width * 3.0 && (grown.height - start.height).abs() < 0.5, "{start:?} -> {grown:?}");
    // Auto height: keeps the width, wraps, grows downwards.
    let wrapped = fit_text_box(&TextProps { auto_resize: TextAutoResize::Height, ..long.clone() }, Size::new(80.0, 10.0));
    assert!(wrapped.width == 80.0 && wrapped.height > start.height * 2.5, "{wrapped:?}");
    // Fixed: keeps the box whatever the content.
    let fixed = Size::new(50.0, 7.0);
    assert_eq!(fit_text_box(&TextProps { auto_resize: TextAutoResize::Fixed, ..long }, fixed), fixed);
    // Inference for older files.
    assert_eq!(infer_auto_resize(&short, start), TextAutoResize::WidthAndHeight);
    assert_eq!(infer_auto_resize(&short, Size::new(start.width + 30.0, start.height)), TextAutoResize::Height);
}

#[test]
fn cache_tells_every_field_apart() {
    let mut l = TextLayouter::without_fonts();
    let base = p("cache", 20.0);
    let variants = [
        TextProps { content: "other".into(), ..base.clone() },
        TextProps { font_size: 21.0, ..base.clone() },
        TextProps { align: TextAlign::Justify, ..base.clone() },
        TextProps { family: "Roboto".into(), ..base.clone() },
        TextProps { weight: 700, ..base.clone() },
        TextProps { italic: true, ..base.clone() },
        TextProps { line_height: LineHeight::Px(20.0), ..base.clone() },
        TextProps { line_height: LineHeight::Percent(20.0), ..base.clone() },
        TextProps { letter_spacing: 1.0, ..base.clone() },
        TextProps { paragraph_spacing: 1.0, ..base.clone() },
        TextProps { case: TextCase::Upper, ..base.clone() },
        TextProps { underline: true, ..base.clone() },
        TextProps { strikethrough: true, ..base.clone() },
        TextProps { vertical_align: TextVerticalAlign::Bottom, ..base.clone() },
        TextProps { auto_resize: TextAutoResize::Fixed, ..base.clone() },
        TextProps { runs: vec![rf_model::StyleRun { start: 0, end: 2, style: rf_model::RunStyle { weight: Some(700), ..Default::default() } }], ..base.clone() },
        TextProps { runs: vec![rf_model::StyleRun { start: 0, end: 3, style: rf_model::RunStyle { weight: Some(700), ..Default::default() } }], ..base.clone() },
    ];
    l.layout_cached(&base, 100.0);
    l.layout_cached(&base, 100.0);
    assert_eq!(l.cache_len(), 1);
    l.layout_cached(&base, 101.0);
    for v in &variants {
        l.layout_cached(v, 100.0);
    }
    assert_eq!(l.cache_len(), 2 + variants.len());
}
