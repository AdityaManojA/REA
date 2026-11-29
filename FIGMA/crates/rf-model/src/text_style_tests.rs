use super::*;

fn bold() -> RunStyle {
    RunStyle { weight: Some(700), ..Default::default() }
}

fn red() -> RunStyle {
    RunStyle { fill: Some(Color { r: 1.0, g: 0.0, b: 0.0, a: 1.0 }), ..Default::default() }
}

fn run(start: usize, end: usize, style: RunStyle) -> StyleRun {
    StyleRun { start, end, style }
}

fn text(s: &str) -> TextProps {
    TextProps::new(s, 16.0)
}

#[test]
fn apply_style_splits_merges_and_drops_values_equal_to_the_node() {
    let mut p = text("Hello world");
    assert!(p.apply_style(0..5, &StyleEdit::Weight(700)));
    assert_eq!(p.runs, [run(0, 5, bold())]);
    // Overlapping the end extends the same style; equal neighbours merge into one run.
    assert!(p.apply_style(3..8, &StyleEdit::Weight(700)));
    assert_eq!(p.runs, [run(0, 8, bold())]);
    assert!(!p.apply_style(1..4, &StyleEdit::Weight(700)), "no change");
    // A second property inside splits the run in three.
    assert!(p.apply_style(2..4, &StyleEdit::Italic(true)));
    let both = RunStyle { italic: Some(true), ..bold() };
    assert_eq!(p.runs, [run(0, 2, bold()), run(2, 4, both), run(4, 8, bold())]);
    // The node's own value is no override: setting it back removes the runs.
    assert!(p.apply_style(0..11, &StyleEdit::Weight(400)));
    assert!(p.apply_style(0..11, &StyleEdit::Italic(false)));
    assert!(p.runs.is_empty());
    assert!(p.is_valid());
    // Not a char range: refused.
    let mut e = text("\u{e9}t\u{e9}");
    assert!(!e.apply_style(1..2, &StyleEdit::Weight(700)));
    assert!(!e.apply_style(0..9, &StyleEdit::Weight(700)));
    assert!(!e.apply_style(2..2, &StyleEdit::Weight(700)), "empty");
    assert!(e.runs.is_empty());
}

#[test]
fn whole_node_edits_set_the_node_value_and_clear_overrides() {
    let mut p = text("abcdef");
    p.apply_style(0..3, &StyleEdit::FontSize(30.0));
    p.apply_style(2..6, &StyleEdit::Fill(red().fill));
    assert!(p.apply_style_to_all(&StyleEdit::FontSize(20.0)));
    assert_eq!((p.font_size, p.runs.clone()), (20.0, vec![run(2, 6, red())]));
    assert!(p.apply_style_to_all(&StyleEdit::Fill(None)));
    assert!(p.runs.is_empty());
    assert!(!p.apply_style_to_all(&StyleEdit::FontSize(20.0)));
}

#[test]
fn insert_and_delete_move_runs_with_the_text() {
    let mut p = text("abcdef");
    p.apply_style(2..4, &StyleEdit::Weight(700));
    // Before the run: it shifts.
    assert!(p.replace_range(0..0, "XY", &RunStyle::default()));
    assert_eq!((p.content.as_str(), p.runs.clone()), ("XYabcdef", vec![run(4, 6, bold())]));
    // Typed inside with the run's style: it grows.
    assert!(p.replace_range(5..5, "Z", &bold()));
    assert_eq!((p.content.as_str(), p.runs.clone()), ("XYabcZdef", vec![run(4, 7, bold())]));
    // Typed inside with another style: it splits.
    assert!(p.replace_range(5..5, "-", &RunStyle::default()));
    assert_eq!(p.runs, [run(4, 5, bold()), run(6, 8, bold())]);
    // A deletion across the gap rejoins the pieces.
    assert!(p.replace_range(5..6, "", &RunStyle::default()));
    assert_eq!((p.content.as_str(), p.runs.clone()), ("XYabcZdef", vec![run(4, 7, bold())]));
    // Deleting across the run's start shortens it; deleting all of it removes it.
    assert!(p.replace_range(3..5, "", &RunStyle::default()));
    assert_eq!((p.content.as_str(), p.runs.clone()), ("XYaZdef", vec![run(3, 5, bold())]));
    assert!(p.replace_range(2..6, "", &RunStyle::default()));
    assert_eq!((p.content.as_str(), p.runs.clone()), ("XYf", vec![]));
    // Replacing a selection: the new text gets the given style.
    assert!(p.replace_range(0..3, "new", &red()));
    assert_eq!(p.runs, [run(0, 3, red())]);
    assert!(!p.replace_range(1..9, "", &RunStyle::default()), "out of bounds");
    assert!(p.is_valid());
}

#[test]
fn multibyte_text_keeps_runs_on_char_boundaries() {
    let mut p = text("a\u{1F600}e\u{301}z");
    let emoji = 1..5;
    assert!(p.apply_style(emoji.clone(), &StyleEdit::Underline(true)));
    assert!(!p.replace_range(2..2, "x", &RunStyle::default()), "inside the emoji");
    assert!(p.replace_range(5..5, "\u{e9}", &p.caret_style(5)));
    assert_eq!(p.runs, [run(1, 7, RunStyle { underline: Some(true), ..Default::default() })]);
    assert!(p.is_valid());
}

#[test]
fn caret_style_is_the_style_before_the_caret() {
    let mut p = text("abcd");
    p.apply_style(0..2, &StyleEdit::Weight(700));
    assert_eq!(p.caret_style(0), bold(), "at the start: the first character");
    assert_eq!(p.caret_style(2), bold());
    assert_eq!(p.caret_style(3), RunStyle::default());
    assert_eq!(p.style_at(2), RunStyle::default());
    assert_eq!(p.style_at(99), RunStyle::default());
}

#[test]
fn styles_in_reports_mixed_properties() {
    let mut p = text("abcdef");
    p.apply_style(2..4, &StyleEdit::Weight(700));
    p.apply_style(3..6, &StyleEdit::Fill(red().fill));
    let (s, m) = p.styles_in(0..2);
    assert_eq!((s.weight, m.any()), (400, false));
    let (s, m) = p.styles_in(1..4);
    assert_eq!(s.weight, 400);
    assert!(m.weight && m.fill && !m.font_size && !m.family);
    let (s, m) = p.styles_in(3..3);
    assert_eq!((s.weight, s.fill, m.any()), (700, None, false), "caret: style before it");
}

#[test]
fn set_content_keeps_styles_of_the_unchanged_parts() {
    let mut p = text("Hello world");
    p.apply_style(6..11, &StyleEdit::Weight(700));
    p.set_content("Hello big world".into());
    assert_eq!(p.runs, [run(10, 15, bold())]);
    p.set_content("Hello big wor".into());
    assert_eq!(p.runs, [run(10, 13, bold())]);
    p.set_content("Hello big worrrr".into());
    assert_eq!(p.runs, [run(10, 16, bold())], "typed at the end of the run");
    p.set_content(String::new());
    assert!(p.runs.is_empty());
    // Repeated characters and multibyte text stay char aligned.
    let mut q = text("\u{e9}\u{e9}\u{e9}");
    q.apply_style(0..6, &StyleEdit::Italic(true));
    q.set_content("\u{e9}\u{e9}".into());
    assert!(q.is_valid(), "{:?}", q.runs);
    q.set_content("x\u{e8}".into());
    assert!(q.is_valid(), "{:?}", q.runs);
}

#[test]
fn validation_rejects_bad_runs() {
    let ok = |runs: Vec<StyleRun>| TextProps { runs, ..text("ab\u{e9}cd") }.is_valid();
    assert!(ok(vec![run(0, 2, bold()), run(2, 4, red())]));
    assert!(!ok(vec![run(0, 2, bold()), run(2, 4, bold())]), "equal neighbours not merged");
    assert!(!ok(vec![run(2, 4, red()), run(0, 2, bold())]), "unsorted");
    assert!(!ok(vec![run(0, 3, bold()), run(2, 4, red())]), "overlap");
    assert!(!ok(vec![run(0, 3, bold())]), "inside a char");
    assert!(!ok(vec![run(0, 7, bold())]), "past the end");
    assert!(!ok(vec![run(1, 1, bold())]), "empty range");
    assert!(!ok(vec![run(0, 1, RunStyle::default())]), "no overrides");
    for bad in [
        RunStyle { weight: Some(50), ..Default::default() },
        RunStyle { font_size: Some(f64::NAN), ..Default::default() },
        RunStyle { font_size: Some(0.5), ..Default::default() },
        RunStyle { letter_spacing: Some(1001.0), ..Default::default() },
        RunStyle { family: Some("f".repeat(MAX_FAMILY_CHARS + 1)), ..Default::default() },
        RunStyle { fill: Some(Color { r: 2.0, g: 0.0, b: 0.0, a: 1.0 }), ..Default::default() },
    ] {
        assert!(!ok(vec![run(0, 1, bad.clone())]), "{bad:?}");
    }
    let many: Vec<StyleRun> = (0..=MAX_STYLE_RUNS).map(|i| run(i, i + 1, RunStyle { weight: Some(100 + (i % 2) as u16 * 100), ..Default::default() })).collect();
    let long = TextProps { runs: many, ..text(&"x".repeat(MAX_STYLE_RUNS + 1)) };
    assert!(!long.is_valid());
    // normalize_runs repairs what it can.
    let mut p = TextProps { runs: vec![run(2, 4, red()), run(0, 2, red()), run(3, 5, bold()), run(0, 7, bold())], ..text("ab\u{e9}cd") };
    p.normalize_runs();
    assert_eq!(p.runs, [run(0, 4, red())]);
}

#[test]
fn single_style_files_load_unchanged_and_runs_round_trip() {
    let old = r#"{"content":"a","font_size":12.0,"align":"Left","auto_resize":"Height"}"#;
    let p: TextProps = serde_json::from_str(old).unwrap();
    assert!(p.runs.is_empty());
    let json = serde_json::to_string(&p).unwrap();
    assert!(!json.contains("runs"), "no field written for single-style text: {json}");
    let mut q = text("abc");
    q.apply_style(1..3, &StyleEdit::Fill(red().fill));
    let json = serde_json::to_string(&q).unwrap();
    assert!(json.contains(r#""runs":[{"start":1,"end":3,"style":{"fill""#), "{json}");
    assert_eq!(serde_json::from_str::<TextProps>(&json).unwrap(), q);
}
