//! Glyph runs for export agree with the glyphs the canvas draws.

use super::*;
use crate::text::TextLayouter;
use rf_model::{LineHeight, TextAlign};

fn export(props: &TextProps, wrap: f64) -> (Vec<GlyphRun>, TextLayout) {
    let layout = TextLayouter::bundled_only().layout(props, wrap);
    (layout.glyph_runs(props), layout)
}

/// Absolute pen positions of every exported glyph, in layout space.
fn positions(runs: &[GlyphRun]) -> Vec<(f32, f32)> {
    let mut out = Vec::new();
    for r in runs {
        let mut x = r.origin.0;
        for g in &r.glyphs {
            out.push((x + g.x, r.origin.1 + g.y));
            x += g.advance;
        }
    }
    out
}

#[test]
fn exported_glyphs_sit_where_the_canvas_draws_them() {
    for align in [TextAlign::Left, TextAlign::Center, TextAlign::Right, TextAlign::Justify] {
        let props = TextProps {
            align,
            letter_spacing: 1.5,
            line_height: LineHeight::Px(30.0),
            paragraph_spacing: 6.0,
            ..TextProps::new("The quick brown fox jumps\nover the lazy dog, again and again", 18.0)
        };
        let (runs, layout) = export(&props, 140.0);
        let (xs, ys) = (layout.glyph_xs(), layout.glyph_ys());
        let got = positions(&runs);
        assert_eq!(got.len(), xs.len(), "{align:?}: same glyph count");
        for (i, (x, y)) in got.iter().enumerate() {
            assert!((x - xs[i]).abs() < 0.01 && (y - ys[i]).abs() < 0.01, "{align:?} glyph {i}: ({x}, {y}) vs ({}, {})", xs[i], ys[i]);
        }
    }
}

#[test]
fn glyphs_map_back_to_the_text_and_runs_split_by_style() {
    let mut props = TextProps::new("Hello world", 20.0);
    props.runs.push(rf_model::StyleRun {
        start: 6,
        end: 11,
        style: rf_model::RunStyle {
            fill: Some(rf_model::Color { r: 1.0, g: 0.0, b: 0.0, a: 1.0 }),
            underline: Some(true),
            ..Default::default()
        },
    });
    let (runs, _) = export(&props, f64::INFINITY);
    assert!(runs.len() >= 2, "a coloured run is its own glyph run: {}", runs.len());
    let text: String = runs.iter().flat_map(|r| r.glyphs.iter().map(move |g| r.text[g.text.clone()].to_string())).collect();
    assert_eq!(text, "Hello world");
    assert_eq!(runs.iter().filter(|r| r.fill.is_some()).count(), 1);
    assert!(runs.iter().any(|r| !r.decorations.is_empty()), "the underline");
    assert!(runs.iter().all(|r| r.font_size == 20.0 && !r.font.as_ref().as_ref().is_empty()));
}
