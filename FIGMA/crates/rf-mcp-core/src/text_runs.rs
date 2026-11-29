//! Style runs of text nodes in tool calls: character offsets (not bytes), hex colours.

use crate::{err, format_color, parse_color, round3, ToolResult};
use rf_model::{
    RunStyle, StyleRun, TextProps, MAX_FAMILY_CHARS, MAX_FONT_SIZE, MAX_FONT_WEIGHT, MAX_SPACING, MAX_STYLE_RUNS,
    MIN_FONT_SIZE, MIN_FONT_WEIGHT,
};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

/// Characters `start..end` of the content (character offsets, end exclusive) with their own
/// style; fields left out use the text's own.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct TextRun {
    pub start: usize,
    pub end: usize,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub family: Option<String>,
    /// 100..=900.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub weight: Option<u16>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub italic: Option<bool>,
    /// 1..=2000.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub font_size: Option<f64>,
    /// "#RRGGBB" or "#RRGGBBAA", drawn instead of the node's fills.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub color: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub underline: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub strikethrough: Option<bool>,
    /// -1000..=1000.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub letter_spacing: Option<f64>,
}

/// `runs` as the model's (byte offsets), checked against `p`'s content; neighbours with
/// equal styles are merged.
pub(crate) fn to_model(p: &TextProps, runs: &[TextRun]) -> ToolResult<Vec<StyleRun>> {
    if runs.len() > MAX_STYLE_RUNS {
        return err(format!("text.runs has {} runs", runs.len()), format!("at most {MAX_STYLE_RUNS}"));
    }
    let starts: Vec<usize> = p.content.char_indices().map(|(i, _)| i).chain([p.content.len()]).collect();
    let chars = starts.len() - 1;
    let mut out: Vec<StyleRun> = Vec::with_capacity(runs.len());
    for (k, r) in runs.iter().enumerate() {
        if r.start >= r.end || r.end > chars {
            return err(
                format!("text.runs[{k}] = {}..{} is not a character range of the content ({chars} characters)", r.start, r.end),
                "use start < end <= the number of characters; offsets count characters, not bytes",
            );
        }
        let bad = |what: &str| err(format!("text.runs[{k}].{what} is out of range"), "see the field's limits in the schema");
        let style = RunStyle {
            family: match &r.family {
                Some(f) if f.chars().count() > MAX_FAMILY_CHARS || f.chars().any(char::is_control) => return bad("family"),
                f => f.as_ref().map(|f| f.trim().to_owned()),
            },
            weight: match r.weight {
                Some(w) if !(MIN_FONT_WEIGHT..=MAX_FONT_WEIGHT).contains(&w) => return bad("weight"),
                w => w,
            },
            italic: r.italic,
            font_size: match r.font_size {
                Some(v) if !(v.is_finite() && (MIN_FONT_SIZE..=MAX_FONT_SIZE).contains(&v)) => return bad("font_size"),
                v => v,
            },
            fill: r.color.as_deref().map(parse_color).transpose()?,
            underline: r.underline,
            strikethrough: r.strikethrough,
            letter_spacing: match r.letter_spacing {
                Some(v) if !(v.is_finite() && v.abs() <= f64::from(MAX_SPACING)) => return bad("letter_spacing"),
                v => v.map(|v| v as f32),
            },
        };
        if style.is_empty() {
            return err(format!("text.runs[{k}] sets no style"), "give at least one of family, weight, italic, font_size, color, underline, strikethrough, letter_spacing");
        }
        out.push(StyleRun { start: starts[r.start], end: starts[r.end], style });
    }
    out.sort_by_key(|r| r.start);
    if out.array_windows().any(|[a, b]: &[StyleRun; 2]| a.end > b.start) {
        return err("text.runs overlap", "give each character at most one run");
    }
    let mut q = TextProps { runs: out, ..p.clone() };
    q.normalize_runs();
    Ok(q.runs)
}

/// The runs of `p` with character offsets.
pub(crate) fn from_model(p: &TextProps) -> Vec<TextRun> {
    let starts: Vec<usize> = p.content.char_indices().map(|(i, _)| i).collect();
    let char_at = |b: usize| starts.partition_point(|s| *s < b);
    p.runs
        .iter()
        .map(|r| {
            let s = &r.style;
            TextRun {
                start: char_at(r.start),
                end: char_at(r.end),
                family: s.family.clone(),
                weight: s.weight,
                italic: s.italic,
                font_size: s.font_size,
                color: s.fill.map(format_color),
                underline: s.underline,
                strikethrough: s.strikethrough,
                letter_spacing: s.letter_spacing.map(|v| round3(f64::from(v))),
            }
        })
        .collect()
}
