//! Caret movement, deletion ranges, selection geometry and hit-testing (bundled fonts only),
//! the layout of mixed styles, and pixel tests for mixed fills and the edit overlay.

use super::*;
use crate::text::TextLayouter;
use crate::{build_scene_with, render_offscreen, BackendChoice, RenderError};
use kurbo::Vec2;
use rf_model::{Color as RfColor, NewNode, NodeKind, Paint, StyleEdit, TextCase};

fn layouter() -> TextLayouter {
    TextLayouter::bundled_only()
}

fn p(s: &str) -> TextProps {
    TextProps::new(s, 20.0)
}

/// Caret positions visited by repeated `m` from `from` until it stops moving.
fn walk(t: &TextLayout, from: usize, m: CaretMove) -> Vec<usize> {
    let (mut c, mut up, mut out) = (from, false, vec![from]);
    for _ in 0..64 {
        let (n, u, _) = t.move_caret(c, up, m, None);
        if (n, u) == (c, up) {
            break;
        }
        if n != c {
            out.push(n);
        }
        (c, up) = (n, u);
    }
    out
}

#[test]
fn arrows_step_over_whole_graphemes() {
    let mut l = layouter();
    let cases: [(&str, &[usize]); 4] = [
        ("e\u{301}x", &[0, 3, 4]),
        ("a\u{1F44D}\u{1F3FD}b", &[0, 1, 9, 10]),
        ("a\u{1F468}\u{200D}\u{1F469}\u{200D}\u{1F467}b", &[0, 1, 19, 20]),
        ("ab\ncd", &[0, 1, 2, 3, 4, 5]),
    ];
    for (s, stops) in cases {
        let t = l.layout(&p(s), f64::INFINITY);
        assert_eq!(walk(&t, 0, CaretMove::Right), stops, "{s:?} right");
        let mut back = stops.to_vec();
        back.reverse();
        assert_eq!(walk(&t, s.len(), CaretMove::Left), back, "{s:?} left");
    }
}

#[test]
fn backspace_and_delete_ranges() {
    let mut l = layouter();
    let s = "e\u{301}x\u{1F44D}\u{1F3FD}";
    let t = l.layout(&p(s), f64::INFINITY);
    assert_eq!(t.delete_before(s, 3), 1, "a combining mark goes on its own");
    assert_eq!(t.delete_before(s, 4), 3);
    assert_eq!(t.delete_before(s, s.len()), 4, "an emoji with its modifier goes at once");
    assert_eq!(t.delete_before(s, 0), 0);
    assert_eq!(t.delete_after(s, 0), 3, "forward delete takes the letter with its mark");
    assert_eq!(t.delete_after(s, 4), s.len());
    assert_eq!(t.delete_after(s, s.len()), s.len());
    let s = "ab\ncd";
    let t = l.layout(&TextProps { paragraph_spacing: 8.0, ..p(s) }, f64::INFINITY);
    assert_eq!((t.delete_before(s, 3), t.delete_after(s, 2)), (2, 3), "the line break between paragraphs");
}

#[test]
fn word_moves_and_word_deletion() {
    let mut l = layouter();
    let s = "hello big world";
    let t = l.layout(&p(s), f64::INFINITY);
    assert_eq!(walk(&t, 0, CaretMove::WordRight), [0, 5, 9, 15]);
    assert_eq!(walk(&t, 15, CaretMove::WordLeft), [15, 10, 6, 0]);
    assert_eq!((t.word_boundary(15, true), t.word_boundary(9, true), t.word_boundary(0, false)), (10, 6, 6));
    let mid_big = Point::new(t.caret_rect(7, false).x0, 10.0);
    assert_eq!(t.word_at(mid_big), 6..9);
    // Across paragraphs (paragraph spacing: separate layouts) the boundary is the line break.
    let s = "ab\ncd";
    let t = l.layout(&TextProps { paragraph_spacing: 8.0, ..p(s) }, f64::INFINITY);
    assert_eq!((t.word_boundary(3, true), t.word_boundary(2, false)), (2, 3));
}

#[test]
fn lines_up_down_home_end() {
    let mut l = layouter();
    let s = "aaa bbb ccc";
    let t = l.layout(&p(s), 50.0);
    let y = |c: usize, up: bool| t.caret_rect(c, up).y0;
    assert!(y(4, false) > y(4, true), "a wrap point is at the end of one line or the start of the next");
    assert_eq!(t.move_caret(0, false, CaretMove::LineEnd, None).0, 4);
    assert!(t.move_caret(0, false, CaretMove::LineEnd, None).1, "end of line: upstream");
    assert_eq!(t.move_caret(5, false, CaretMove::LineStart, None).0, 4);
    let (down, _, x) = t.move_caret(1, false, CaretMove::Down, None);
    assert_eq!(down, 5);
    let (down2, _, _) = t.move_caret(down, false, CaretMove::Down, Some(x));
    assert_eq!(down2, 9, "the column is kept");
    assert_eq!(t.move_caret(9, false, CaretMove::Down, None).0, s.len(), "past the last line: the end");
    assert_eq!(t.move_caret(2, false, CaretMove::Up, None).0, 0, "above the first line: the start");
    // Paragraphs laid out apart: Up / Down cross the gap.
    let t = l.layout(&TextProps { paragraph_spacing: 30.0, ..p("ab\ncd") }, f64::INFINITY);
    assert_eq!(t.move_caret(1, false, CaretMove::Down, None).0, 4);
    assert_eq!(t.move_caret(4, false, CaretMove::Up, None).0, 1);
    assert!(t.caret_rect(3, false).y0 >= t.caret_rect(2, false).y1 + 29.0);
}

#[test]
fn hit_testing_finds_every_caret_position() {
    let mut l = layouter();
    for props in [
        p("Hello wide world"),
        TextProps { case: TextCase::Upper, ..p("stra\u{df}e x") },
        TextProps { paragraph_spacing: 12.0, ..p("ab\ncd e") },
        TextProps { letter_spacing: 6.0, ..p("a\u{1F600}b") },
    ] {
        let t = l.layout(&props, f64::INFINITY);
        let stops = walk(&t, 0, CaretMove::Right);
        assert_eq!(*stops.last().unwrap(), props.content.len(), "{props:?}");
        for &c in &stops {
            assert!(props.content.is_char_boundary(c));
            let r = t.caret_rect(c, false);
            assert_eq!(t.hit(Point::new(r.x0 + 0.5, (r.y0 + r.y1) / 2.0)).0, c, "{:?} at {c}", props.content);
        }
        // Far outside: the nearest end.
        assert_eq!(t.hit(Point::new(-50.0, -50.0)).0, 0);
        assert_eq!(t.hit(Point::new(5000.0, 5000.0)).0, props.content.len());
    }
}

#[test]
fn case_change_that_grows_a_character_keeps_carets_on_content_boundaries() {
    let mut l = layouter();
    let props = TextProps { case: TextCase::Upper, ..p("stra\u{df}e") };
    let t = l.layout(&props, f64::INFINITY);
    assert_eq!(walk(&t, 0, CaretMove::Right), [0, 1, 2, 3, 4, 6, 7], "\u{df} shows as SS but is one character");
    assert_eq!(walk(&t, 7, CaretMove::Left), [7, 6, 4, 3, 2, 1, 0]);
    let between_the_ss = t.caret_rect(4, false).x0 + 2.0 * (t.caret_rect(6, false).x0 - t.caret_rect(4, false).x0) / 5.0;
    assert_eq!(t.hit(Point::new(between_the_ss, 10.0)).0, 4);
    assert_eq!(t.selection_rects(4..6).len(), 1);
}

#[test]
fn right_to_left_text_moves_and_selects_without_breaking_content() {
    let mut l = layouter();
    let s = "\u{5D0}\u{5D1} ab \u{5D2}";
    let t = l.layout(&p(s), f64::INFINITY);
    let mut seen = std::collections::BTreeSet::new();
    for m in [CaretMove::Left, CaretMove::Right, CaretMove::WordLeft, CaretMove::WordRight, CaretMove::LineStart, CaretMove::LineEnd] {
        for from in [0, 2, 5, s.len()] {
            for c in walk(&t, from, m) {
                assert!(s.is_char_boundary(c) && c <= s.len(), "{m:?} from {from}: {c}");
                seen.insert(c);
            }
        }
    }
    assert!(seen.len() >= 6, "{seen:?}");
    assert!(!t.selection_rects(0..s.len()).is_empty());
    assert_eq!(t.delete_before(s, 2), 0);
}

#[test]
fn selection_rects_cover_each_line() {
    let mut l = layouter();
    let t = l.layout(&p("aaa bbb ccc"), 50.0);
    let rects = t.selection_rects(1..10);
    assert_eq!(rects.len(), 3, "{rects:?}");
    assert!(rects[0].y1 <= rects[1].y0 + 0.5 && rects[1].y1 <= rects[2].y0 + 0.5);
    assert!(t.selection_rects(3..3).is_empty());
    let t = l.layout(&TextProps { paragraph_spacing: 10.0, ..p("ab\ncd") }, f64::INFINITY);
    assert_eq!(t.selection_rects(1..4).len(), 2);
}

#[test]
fn empty_text_has_a_caret_and_nowhere_to_go() {
    let mut l = layouter();
    let t = l.layout(&p(""), f64::INFINITY);
    let r = t.caret_rect(0, false);
    assert!(r.height() > 10.0, "{r:?}");
    for m in [CaretMove::Left, CaretMove::Right, CaretMove::Up, CaretMove::Down, CaretMove::WordLeft, CaretMove::LineEnd] {
        assert_eq!(t.move_caret(0, false, m, None).0, 0);
    }
    assert_eq!(t.hit(Point::new(30.0, 30.0)).0, 0);
    assert_eq!((t.delete_before("", 0), t.delete_after("", 0), t.word_boundary(0, true)), (0, 0, 0));
    let without = TextLayouter::without_fonts().layout(&p("ab"), f64::INFINITY);
    assert!(without.caret_rect(1, false).height() > 10.0, "a caret even without fonts");
}

#[test]
fn style_runs_change_the_layout() {
    let mut l = layouter();
    let plain = p("Hello world");
    let mut bold = plain.clone();
    bold.apply_style(6..11, &StyleEdit::Weight(800));
    let mut big = plain.clone();
    big.apply_style(0..5, &StyleEdit::FontSize(40.0));
    let mut serif = plain.clone();
    serif.apply_style(0..5, &StyleEdit::Family("Source Serif 4".into()));
    let base = l.layout(&plain, f64::INFINITY);
    let b = l.layout(&bold, f64::INFINITY);
    assert!(b.width() > base.width());
    assert_eq!(b.glyph_xs()[..6], base.glyph_xs()[..6], "the unstyled start is unchanged");
    assert!(l.layout(&big, f64::INFINITY).height() > base.height() * 1.5);
    let fonts = l.layout(&serif, f64::INFINITY).run_fonts();
    assert!(fonts.len() >= 2 && fonts[0].0 != fonts[fonts.len() - 1].0, "two fonts in one line");
    // Caret positions follow the styled glyphs.
    let wide = l.layout(&TextProps { letter_spacing: 0.0, ..bold.clone() }, f64::INFINITY);
    assert!(wide.caret_rect(11, true).x0 > base.caret_rect(11, true).x0);
    // A run in a case-changed text maps through the case change.
    let mut up = TextProps { case: TextCase::Upper, ..p("\u{df}\u{df}ab") };
    up.apply_style(4..6, &StyleEdit::FontSize(60.0));
    assert!(l.layout(&up, f64::INFINITY).height() > 60.0);
}

// ---- pixels ----

/// Renders `doc` at `view` (plus `extra`) on white; None (after printing SKIPPED) without an
/// adapter.
fn render(doc: &Document, view: &Viewport, extra: impl FnOnce(&mut Scene), w: u32, h: u32) -> Option<Vec<u8>> {
    let mut scene = Scene::new();
    build_scene_with(doc, view, &mut layouter(), &mut scene);
    extra(&mut scene);
    match render_offscreen(BackendChoice::Auto, &scene, w, h, Color::from_rgba8(255, 255, 255, 255)) {
        Ok(px) => Some(px),
        Err(RenderError::NoAdapter(_)) => {
            println!("SKIPPED: no GPU adapter");
            None
        }
        Err(e) => panic!("offscreen render failed: {e}"),
    }
}

fn px(pixels: &[u8], w: u32, x: f64, y: f64) -> [u8; 4] {
    let i = (y as usize * w as usize + x as usize) * 4;
    [pixels[i], pixels[i + 1], pixels[i + 2], pixels[i + 3]]
}

fn text_doc(props: TextProps, transform: Affine) -> (Document, NodeId) {
    let mut doc = Document::new(1);
    let size = crate::measure_text(&props, f64::INFINITY);
    let mut n = NewNode::new(NodeKind::Text, "t", size);
    n.transform = transform;
    n.props = NodeProps::Text(props);
    n.fills = vec![Paint::Solid(RfColor { r: 0.0, g: 0.0, b: 0.0, a: 1.0 })];
    let id = doc.insert(doc.first_page(), 0, n).unwrap();
    (doc, id)
}

#[test]
fn offscreen_mixed_fill_colours() {
    let mut props = TextProps::new("IIII", 60.0);
    props.apply_style(2..4, &StyleEdit::Fill(Some(RfColor { r: 1.0, g: 0.0, b: 0.0, a: 1.0 })));
    let (doc, _) = text_doc(props.clone(), Affine::translate((4.0, 4.0)));
    let stems = layouter().layout(&props, f64::INFINITY).glyph_stems();
    let view = Viewport { pan: Vec2::ZERO, zoom: 1.0 };
    let Some(pixels) = render(&doc, &view, |_| {}, 128, 80) else { return };
    let (black, red) = (stems[0], stems[3]);
    let a = px(&pixels, 128, 4.0 + black.0, 4.0 + black.1);
    let b = px(&pixels, 128, 4.0 + red.0, 4.0 + red.1);
    assert!(a[0] < 80 && a[1] < 80 && a[2] < 80, "first stems black: {a:?}");
    assert!(b[0] > 200 && b[1] < 80 && b[2] < 80, "last stems red: {b:?}");
}

#[test]
fn offscreen_caret_and_selection_follow_zoom_and_rotation() {
    let props = TextProps::new("abcd", 20.0);
    let rot = Affine::translate((60.0, 20.0)) * Affine::rotate(std::f64::consts::FRAC_PI_2);
    let (doc, id) = text_doc(props, rot);
    let view = Viewport { pan: Vec2::new(-20.0, 0.0), zoom: 1.5 };
    let marks = TextEditMarks { node: id, selection: 1..3, caret: (3, false), caret_visible: true, compose: None, misspelt: Vec::new() };
    let (caret, sel) = with_node_layout(&doc, id, |l, _, to_world| {
        let r = l.caret_rect(3, false);
        let s = l.selection_rects(1..3)[0];
        let t = view.to_affine() * to_world;
        (t * Point::new(r.x0, (r.y0 + r.y1) / 2.0), t * Point::new(s.center().x, s.y0 + 2.0))
    })
    .unwrap();
    let Some(pixels) = render(&doc, &view, |s| build_text_edit_overlay(&doc, &marks, &view, 1.0, s), 128, 128) else { return };
    let blue = |c: [u8; 4]| i32::from(c[2]) - i32::from(c[0]) > 40;
    // Rotated a quarter turn: the caret is a horizontal line at its (screen) point.
    assert!(blue(px(&pixels, 128, caret.x, caret.y)), "caret at {caret:?}: {:?}", px(&pixels, 128, caret.x, caret.y));
    assert!(blue(px(&pixels, 128, sel.x, sel.y)), "selection at {sel:?}: {:?}", px(&pixels, 128, sel.x, sel.y));
    let hidden = TextEditMarks { selection: 0..0, caret_visible: false, ..marks };
    let Some(none) = render(&doc, &view, |s| build_text_edit_overlay(&doc, &hidden, &view, 1.0, s), 128, 128) else { return };
    assert!(!blue(px(&none, 128, caret.x, caret.y)), "blink off: no caret");
}

#[test]
fn misspelt_words_get_a_red_underline() {
    let props = TextProps::new("abcd", 20.0);
    let (doc, id) = text_doc(props, Affine::translate((10.0, 10.0)));
    let view = Viewport { pan: Vec2::ZERO, zoom: 2.0 };
    let marks = TextEditMarks { node: id, selection: 0..0, caret: (0, false), caret_visible: false, compose: None, misspelt: std::iter::once(0..4).collect() };
    let under = with_node_layout(&doc, id, |l, _, to_world| {
        let s = l.selection_rects(0..4)[0];
        view.to_affine() * to_world * Point::new(s.center().x, s.y1)
    })
    .unwrap();
    let Some(pixels) = render(&doc, &view, |s| build_text_edit_overlay(&doc, &marks, &view, 1.0, s), 128, 128) else { return };
    let red = |c: [u8; 4]| i32::from(c[0]) - i32::from(c[2]) > 40;
    let near = (-1..=3).any(|dy| red(px(&pixels, 128, under.x, under.y + f64::from(dy))));
    assert!(near, "red under the word at {under:?}");
}
