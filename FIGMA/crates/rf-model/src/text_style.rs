//! Mixed styles inside one text node: a sorted list of style runs over the content.
//!
//! A run overrides some of the node's own character style (family, weight, italic, size,
//! fill colour, underline, strikethrough, letter spacing) for a byte range of `content`.
//! Text outside every run uses the node's style. Runs are kept normalised: in bounds, on
//! char boundaries, non-empty, non-overlapping, sorted, with at least one override each, and
//! adjacent runs with equal styles merged. Paragraph-level settings (alignment, line height,
//! paragraph spacing, case, box) stay on the node.

use crate::paint::valid_color;
use crate::{Color, TextProps, MAX_FAMILY_CHARS, MAX_FONT_SIZE, MAX_FONT_WEIGHT, MAX_SPACING, MIN_FONT_SIZE, MIN_FONT_WEIGHT};
use serde::{Deserialize, Serialize};
use std::ops::Range;

/// A text holds at most this many style runs.
pub const MAX_STYLE_RUNS: usize = 10_000;

/// Character style overrides; `None` keeps the node's own value.
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
pub struct RunStyle {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub family: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub weight: Option<u16>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub italic: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub font_size: Option<f64>,
    /// A solid colour drawn instead of the node's fills.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub fill: Option<Color>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub underline: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub strikethrough: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub letter_spacing: Option<f32>,
}

impl RunStyle {
    /// No overrides at all.
    pub fn is_empty(&self) -> bool {
        *self == RunStyle::default()
    }

    /// Every override within the limits `TextProps::is_valid` applies to the node's own
    /// values (a fill colour with channels in 0..=1).
    pub fn is_valid(&self) -> bool {
        self.family.as_ref().is_none_or(|f| f.chars().count() <= MAX_FAMILY_CHARS)
            && self.weight.is_none_or(|w| (MIN_FONT_WEIGHT..=MAX_FONT_WEIGHT).contains(&w))
            && self.font_size.is_none_or(|s| s.is_finite() && (MIN_FONT_SIZE..=MAX_FONT_SIZE).contains(&s))
            && self.fill.as_ref().is_none_or(valid_color)
            && self.letter_spacing.is_none_or(|v| v.is_finite() && v.abs() <= MAX_SPACING)
    }
}

/// Overrides for content bytes `start..end`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct StyleRun {
    pub start: usize,
    pub end: usize,
    pub style: RunStyle,
}

/// One character-style change, for a range or for the whole node.
#[derive(Debug, Clone, PartialEq)]
pub enum StyleEdit {
    Family(String),
    Weight(u16),
    Italic(bool),
    FontSize(f64),
    /// `None` returns to the node's fills.
    Fill(Option<Color>),
    Underline(bool),
    Strikethrough(bool),
    LetterSpacing(f32),
}

impl StyleEdit {
    /// Sets the override in `s`, or clears it when the value is the node's own (`base`).
    pub fn apply_to(&self, s: &mut RunStyle, base: &TextProps) {
        fn set<T: PartialEq + Clone>(slot: &mut Option<T>, v: &T, own: &T) {
            *slot = (v != own).then(|| v.clone());
        }
        match self {
            StyleEdit::Family(v) => set(&mut s.family, v, &base.family),
            StyleEdit::Weight(v) => set(&mut s.weight, v, &base.weight),
            StyleEdit::Italic(v) => set(&mut s.italic, v, &base.italic),
            StyleEdit::FontSize(v) => set(&mut s.font_size, v, &base.font_size),
            StyleEdit::Fill(v) => s.fill = *v,
            StyleEdit::Underline(v) => set(&mut s.underline, v, &base.underline),
            StyleEdit::Strikethrough(v) => set(&mut s.strikethrough, v, &base.strikethrough),
            StyleEdit::LetterSpacing(v) => set(&mut s.letter_spacing, v, &base.letter_spacing),
        }
    }

    /// Sets the node's own value (a fill has none: the node's fills stay) and drops this
    /// property's override from `s`.
    fn apply_base(&self, p: &mut TextProps) {
        match self.clone() {
            StyleEdit::Family(v) => p.family = v,
            StyleEdit::Weight(v) => p.weight = v,
            StyleEdit::Italic(v) => p.italic = v,
            StyleEdit::FontSize(v) => p.font_size = v,
            StyleEdit::Fill(_) => {}
            StyleEdit::Underline(v) => p.underline = v,
            StyleEdit::Strikethrough(v) => p.strikethrough = v,
            StyleEdit::LetterSpacing(v) => p.letter_spacing = v,
        }
    }

    fn clear(&self, s: &mut RunStyle) {
        match self {
            StyleEdit::Family(_) => s.family = None,
            StyleEdit::Weight(_) => s.weight = None,
            StyleEdit::Italic(_) => s.italic = None,
            StyleEdit::FontSize(_) => s.font_size = None,
            StyleEdit::Fill(_) => s.fill = None,
            StyleEdit::Underline(_) => s.underline = None,
            StyleEdit::Strikethrough(_) => s.strikethrough = None,
            StyleEdit::LetterSpacing(_) => s.letter_spacing = None,
        }
    }
}

/// A character style with every value filled in (node value or override).
#[derive(Debug, Clone, PartialEq)]
pub struct ResolvedStyle {
    pub family: String,
    pub weight: u16,
    pub italic: bool,
    pub font_size: f64,
    /// `None`: the node's fills.
    pub fill: Option<Color>,
    pub underline: bool,
    pub strikethrough: bool,
    pub letter_spacing: f32,
}

/// Which properties differ within a range (shown as "Mixed").
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct MixedStyle {
    pub family: bool,
    pub weight: bool,
    pub italic: bool,
    pub font_size: bool,
    pub fill: bool,
    pub underline: bool,
    pub strikethrough: bool,
    pub letter_spacing: bool,
}

impl MixedStyle {
    pub fn any(&self) -> bool {
        *self != MixedStyle::default()
    }
}

/// Piecewise style covering the whole content: (start, end, overrides).
type Segments = Vec<(usize, usize, RunStyle)>;

impl TextProps {
    /// `start..end` lies in `content` on char boundaries (empty allowed).
    pub fn is_char_range(&self, r: &Range<usize>) -> bool {
        r.start <= r.end && r.end <= self.content.len() && self.content.is_char_boundary(r.start) && self.content.is_char_boundary(r.end)
    }

    /// Runs normalised (see the module docs), at most `MAX_STYLE_RUNS`, each override valid.
    pub fn runs_valid(&self) -> bool {
        let mut prev: Option<&StyleRun> = None;
        for r in &self.runs {
            let ordered = prev.is_none_or(|p| p.end < r.start || (p.end == r.start && p.style != r.style));
            if !(ordered && r.start < r.end && self.is_char_range(&(r.start..r.end)) && !r.style.is_empty() && r.style.is_valid()) {
                return false;
            }
            prev = Some(r);
        }
        self.runs.len() <= MAX_STYLE_RUNS
    }

    /// Overrides of the character starting at byte `i` (none past the end).
    pub fn style_at(&self, i: usize) -> RunStyle {
        let k = self.runs.partition_point(|r| r.end <= i);
        self.runs.get(k).filter(|r| r.start <= i).map(|r| r.style.clone()).unwrap_or_default()
    }

    /// The style text typed at `caret` gets: that of the character before it, or at the
    /// start of the text that of the first character.
    pub fn caret_style(&self, caret: usize) -> RunStyle {
        match self.content.get(..caret).and_then(|s| s.char_indices().next_back()) {
            Some((i, _)) => self.style_at(i),
            None => self.style_at(0),
        }
    }

    /// `s` filled in with this node's own values.
    pub fn resolve(&self, s: &RunStyle) -> ResolvedStyle {
        ResolvedStyle {
            family: s.family.clone().unwrap_or_else(|| self.family.clone()),
            weight: s.weight.unwrap_or(self.weight),
            italic: s.italic.unwrap_or(self.italic),
            font_size: s.font_size.unwrap_or(self.font_size),
            fill: s.fill,
            underline: s.underline.unwrap_or(self.underline),
            strikethrough: s.strikethrough.unwrap_or(self.strikethrough),
            letter_spacing: s.letter_spacing.unwrap_or(self.letter_spacing),
        }
    }

    /// The style of the first character of `range` and which properties change within it.
    /// An empty range reports the style typing there would get (`caret_style`).
    pub fn styles_in(&self, range: Range<usize>) -> (ResolvedStyle, MixedStyle) {
        if range.is_empty() {
            return (self.resolve(&self.caret_style(range.start)), MixedStyle::default());
        }
        let mut styles = self.segments().into_iter().filter(|(a, b, _)| *a < range.end && *b > range.start).map(|(_, _, s)| self.resolve(&s));
        let first = styles.next().unwrap_or_else(|| self.resolve(&RunStyle::default()));
        let mut m = MixedStyle::default();
        for s in styles {
            m.family |= s.family != first.family;
            m.weight |= s.weight != first.weight;
            m.italic |= s.italic != first.italic;
            m.font_size |= s.font_size != first.font_size;
            m.fill |= s.fill != first.fill;
            m.underline |= s.underline != first.underline;
            m.strikethrough |= s.strikethrough != first.strikethrough;
            m.letter_spacing |= s.letter_spacing != first.letter_spacing;
        }
        (first, m)
    }

    /// Replaces `range` of the content with `text` styled `style`; the runs after it move
    /// with the text. False (nothing changed) when `range` is not a char range.
    pub fn replace_range(&mut self, range: Range<usize>, text: &str, style: &RunStyle) -> bool {
        if !self.is_char_range(&range) {
            return false;
        }
        let delta = text.len() as isize - range.len() as isize;
        let mut segs = Segments::new();
        for (a, b, s) in self.segments() {
            if a < range.start {
                segs.push((a, b.min(range.start), s.clone()));
            }
            if b > range.end {
                let shift = |x: usize| x.max(range.end).wrapping_add_signed(delta);
                segs.push((shift(a), shift(b), s));
            }
        }
        let at = segs.partition_point(|(a, _, _)| *a < range.start);
        segs.insert(at, (range.start, range.start + text.len(), style.clone()));
        self.content.replace_range(range, text);
        self.set_segments(segs);
        true
    }

    /// Applies `edit` to the characters in `range`. False when nothing changed or `range`
    /// is not a char range.
    pub fn apply_style(&mut self, range: Range<usize>, edit: &StyleEdit) -> bool {
        if !self.is_char_range(&range) || range.is_empty() {
            return false;
        }
        let mut segs = Segments::new();
        for (a, b, s) in self.segments() {
            for (x, y) in [(a, b.min(range.start)), (a.max(range.start), b.min(range.end)), (a.max(range.end), b)] {
                if x < y {
                    let mut s = s.clone();
                    if x >= range.start && y <= range.end {
                        edit.apply_to(&mut s, self);
                    }
                    segs.push((x, y, s));
                }
            }
        }
        let before = self.runs.clone();
        self.set_segments(segs);
        self.runs != before
    }

    /// Applies `edit` to the whole text: the node's own value changes and every run's
    /// override of that property goes (a fill only drops the overrides: the node's fills are
    /// its own colour). False when nothing changed.
    pub fn apply_style_to_all(&mut self, edit: &StyleEdit) -> bool {
        let before = self.clone();
        edit.apply_base(self);
        for r in &mut self.runs {
            edit.clear(&mut r.style);
        }
        self.normalize_runs();
        *self != before
    }

    /// Sets the content to `new`, keeping the styles of the unchanged start and end; the
    /// changed middle takes the style of its first replaced character (or of the text
    /// before it when nothing was replaced).
    pub fn set_content(&mut self, new: String) {
        let old = self.content.as_str();
        let prefix: usize = old.chars().zip(new.chars()).take_while(|(a, b)| a == b).map(|(c, _)| c.len_utf8()).sum();
        let max_suffix = (old.len() - prefix).min(new.len() - prefix);
        let suffix: usize = old[prefix..]
            .chars()
            .rev()
            .zip(new[prefix..].chars().rev())
            .take_while(|(a, b)| a == b)
            .map(|(c, _)| c.len_utf8())
            .scan(0, |n, l| {
                *n += l;
                (*n <= max_suffix).then_some(l)
            })
            .sum();
        let range = prefix..old.len() - suffix;
        let style = if range.is_empty() { self.caret_style(prefix) } else { self.style_at(prefix) };
        let replaced = self.replace_range(range, &new[prefix..new.len() - suffix], &style);
        debug_assert!(replaced, "prefix and suffix are char aligned");
    }

    /// Drops runs that are out of bounds, off char boundaries, empty or without overrides,
    /// sorts them and merges neighbours with equal styles. Overlaps keep the earlier run.
    pub fn normalize_runs(&mut self) {
        let mut runs = std::mem::take(&mut self.runs);
        runs.sort_by_key(|r| r.start);
        let mut end = 0;
        runs.retain(|r| {
            let keep = r.start >= end && r.start < r.end && self.is_char_range(&(r.start..r.end)) && !r.style.is_empty();
            if keep {
                end = r.end;
            }
            keep
        });
        let mut out: Vec<StyleRun> = Vec::with_capacity(runs.len());
        for r in runs {
            match out.last_mut() {
                Some(last) if last.end == r.start && last.style == r.style => last.end = r.end,
                _ => out.push(r),
            }
        }
        self.runs = out;
    }

    /// The runs as pieces covering the whole content, gaps as empty styles.
    fn segments(&self) -> Segments {
        let mut out = Segments::with_capacity(self.runs.len() * 2 + 1);
        let mut at = 0;
        for r in &self.runs {
            if r.start > at {
                out.push((at, r.start, RunStyle::default()));
            }
            out.push((r.start, r.end, r.style.clone()));
            at = r.end;
        }
        if at < self.content.len() {
            out.push((at, self.content.len(), RunStyle::default()));
        }
        out
    }

    fn set_segments(&mut self, segs: Segments) {
        self.runs = segs.into_iter().filter(|(a, b, _)| a < b).map(|(start, end, style)| StyleRun { start, end, style }).collect();
        self.normalize_runs();
    }
}

#[cfg(test)]
#[path = "text_style_tests.rs"]
mod tests;
