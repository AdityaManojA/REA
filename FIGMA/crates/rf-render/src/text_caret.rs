//! Caret, selection and hit-testing on a laid-out text, for on-canvas editing, and the
//! overlay that draws them.
//!
//! Positions are byte offsets into the node's content (`TextProps::content`) with an
//! affinity (`upstream`: the caret belongs to the character before it, e.g. at the end of a
//! wrapped line). Geometry is in layout space: the text's top-left before vertical alignment,
//! y down. Movement, hit-testing and word boundaries are parley's (clusters, so a base letter
//! with its combining marks and an emoji sequence move as one); case changes and paragraph
//! spacing (several parley layouts) are mapped here.

use crate::text::{with_layouter, TextLayout};
use kurbo::{Affine, Line, Point, Rect, Stroke};
use parley::{Affinity, Cursor, Selection};
use rf_model::{Document, NodeId, NodeProps, TextProps};
use rf_scene::Viewport;
use std::ops::Range;
use vello::peniko::{Color, Fill};
use vello::Scene;

/// Line height of a caret in a text without fonts, as a multiple of the font size.
const FALLBACK_CARET: f64 = 1.2;

/// A caret movement (arrow keys, Home / End).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CaretMove {
    /// One cluster, visually.
    Left,
    Right,
    /// To the previous / next word boundary, visually.
    WordLeft,
    WordRight,
    /// Start / end of the visual line.
    LineStart,
    LineEnd,
    /// The line above / below at the same x (start / end of the text past the first / last line).
    Up,
    Down,
}

fn affinity(upstream: bool) -> Affinity {
    if upstream {
        Affinity::Upstream
    } else {
        Affinity::Downstream
    }
}

impl TextLayout {
    /// Content offset → displayed-string offset.
    fn to_display(&self, c: usize) -> usize {
        match &self.map {
            None => c,
            Some(m) => m[m.partition_point(|(x, _)| *x < c).min(m.len() - 1)].1,
        }
    }

    /// Displayed-string offset → the content char boundary at or before it.
    fn to_content(&self, d: usize) -> usize {
        match &self.map {
            None => d,
            Some(m) => m[m.partition_point(|(_, y)| *y <= d).max(1) - 1].0,
        }
    }

    fn display_len(&self) -> usize {
        self.paras.last().map_or(0, |p| p.start + p.len)
    }

    /// Length of the content this was laid out from.
    pub fn content_len(&self) -> usize {
        self.to_content(self.display_len())
    }

    /// The paragraph holding displayed offset `d` and the offset inside it.
    fn locate(&self, d: usize) -> (usize, usize) {
        let last = self.paras.len().saturating_sub(1);
        let p = self.paras.iter().position(|q| d <= q.start + q.len).unwrap_or(last);
        let q = &self.paras[p];
        (p, d.saturating_sub(q.start).min(q.len))
    }

    /// The paragraph and parley cursor at content offset `c`.
    fn cursor(&self, c: usize, upstream: bool) -> (usize, Cursor) {
        let (p, local) = self.locate(self.to_display(c));
        (p, Cursor::from_byte_index(&self.paras[p].layout, local, affinity(upstream)))
    }

    fn content_of(&self, p: usize, cur: Cursor) -> (usize, bool) {
        (self.to_content(self.paras[p].start + cur.index()), cur.affinity() == Affinity::Upstream)
    }

    /// The caret position nearest `pt` (layout space).
    pub fn hit(&self, pt: Point) -> (usize, bool) {
        let last = self.paras.len().saturating_sub(1);
        let p = self.paras.iter().position(|q| (pt.y as f32) < q.top + q.layout.height()).unwrap_or(last);
        let q = &self.paras[p];
        self.content_of(p, Cursor::from_point(&q.layout, pt.x as f32, pt.y as f32 - q.top))
    }

    /// The caret at `c` as a zero-width rect spanning its line (layout space).
    pub fn caret_rect(&self, c: usize, upstream: bool) -> Rect {
        let (p, cur) = self.cursor(c, upstream);
        let q = &self.paras[p];
        let b = cur.geometry(&q.layout, 0.0);
        let top = f64::from(q.top);
        if b.y1 - b.y0 > 1e-6 {
            Rect::new(b.x0, b.y0 + top, b.x0, b.y1 + top)
        } else {
            Rect::new(b.x0, top, b.x0, top + self.font_size * FALLBACK_CARET)
        }
    }

    /// Highlight rects of content range `r`, one or more per line (layout space).
    pub fn selection_rects(&self, r: Range<usize>) -> Vec<Rect> {
        let (ds, de) = (self.to_display(r.start), self.to_display(r.end));
        let mut out = Vec::new();
        for q in &self.paras {
            let (a, b) = (ds.max(q.start), de.min(q.start + q.len));
            if a >= b {
                continue;
            }
            let l = &q.layout;
            let sel = Selection::new(
                Cursor::from_byte_index(l, a - q.start, Affinity::Downstream),
                Cursor::from_byte_index(l, b - q.start, Affinity::Upstream),
            );
            let top = f64::from(q.top);
            out.extend(sel.geometry(l).into_iter().map(|(g, _)| Rect::new(g.x0, g.y0 + top, g.x1, g.y1 + top)));
        }
        out
    }

    /// Where `m` takes the caret at `c`. `column` is the x an Up / Down run started at (keep
    /// it across consecutive vertical moves); the third value is the x to keep.
    pub fn move_caret(&self, c: usize, upstream: bool, m: CaretMove, column: Option<f64>) -> (usize, bool, f64) {
        let caret = self.caret_rect(c, upstream);
        let x = column.unwrap_or(caret.x0);
        let (to, up) = match m {
            CaretMove::Up | CaretMove::Down => return self.vertical(c, caret, x, m == CaretMove::Down),
            CaretMove::LineStart | CaretMove::LineEnd => {
                let (p, cur) = self.cursor(c, upstream);
                let l = &self.paras[p].layout;
                let s = Selection::from(cur);
                let s = if m == CaretMove::LineStart { s.line_start(l, false) } else { s.line_end(l, false) };
                self.content_of(p, s.focus())
            }
            _ => self.step(c, upstream, m),
        };
        (to, up, self.caret_rect(to, up).x0)
    }

    /// Left / Right / word steps: parley's visual moves, hopping to the neighbouring
    /// paragraph at a paragraph's edge, and past displayed bytes that map into one content
    /// character (a case change that grew it).
    fn step(&self, c: usize, upstream: bool, m: CaretMove) -> (usize, bool) {
        let back = matches!(m, CaretMove::Left | CaretMove::WordLeft);
        let mut d = self.to_display(c);
        let mut aff = affinity(upstream);
        for _ in 0..8 {
            let (p, local) = self.locate(d);
            let q = &self.paras[p];
            let l = &q.layout;
            let cur = Cursor::from_byte_index(l, local, aff);
            let next = match m {
                CaretMove::Left => cur.previous_visual(l),
                CaretMove::Right => cur.next_visual(l),
                CaretMove::WordLeft => cur.previous_visual_word(l),
                _ => cur.next_visual_word(l),
            };
            let (nd, naff) = if next != cur {
                (q.start + next.index(), next.affinity())
            } else if back && p > 0 {
                let prev = &self.paras[p - 1];
                (prev.start + prev.len, Affinity::Downstream)
            } else if !back && p + 1 < self.paras.len() {
                (self.paras[p + 1].start, Affinity::Downstream)
            } else {
                return (c, upstream);
            };
            let nc = self.to_content(nd);
            if nc != c || nd == d {
                return (nc, naff == Affinity::Upstream);
            }
            d = nd;
            aff = naff;
        }
        (c, upstream)
    }

    /// Up / Down from the caret rect `caret` at column `x`.
    fn vertical(&self, c: usize, caret: Rect, x: f64, down: bool) -> (usize, bool, f64) {
        let lines: Vec<(f64, f64)> = self
            .paras
            .iter()
            .flat_map(|q| q.layout.lines().map(move |l| (f64::from(q.top + l.metrics().block_min_coord), f64::from(q.top + l.metrics().block_max_coord))))
            .collect();
        let mid = (caret.y0 + caret.y1) / 2.0;
        let at = lines.iter().position(|(_, b)| mid < *b).unwrap_or(lines.len().saturating_sub(1));
        let target = if down { at + 1 } else { at.wrapping_sub(1) };
        match lines.get(target) {
            Some((a, b)) => {
                let (to, up) = self.hit(Point::new(x, (a + b) / 2.0));
                (to, up, x)
            }
            None if down => (self.content_len().max(c), false, x),
            None => (0, false, x),
        }
    }

    /// The word (or run of spaces or punctuation) under `pt` (layout space).
    pub fn word_at(&self, pt: Point) -> Range<usize> {
        let (c, _) = self.hit(pt);
        let (p, _) = self.locate(self.to_display(c));
        let q = &self.paras[p];
        let r = Selection::word_from_point(&q.layout, pt.x as f32, pt.y as f32 - q.top).text_range();
        self.to_content(q.start + r.start)..self.to_content(q.start + r.end)
    }

    /// Start of what Backspace removes before `c` in `content`: a whole emoji sequence or
    /// line break, otherwise one character (so a combining mark goes on its own).
    pub fn delete_before(&self, content: &str, c: usize) -> usize {
        let Some((prev, _)) = content.get(..c).and_then(|s| s.char_indices().next_back()) else { return 0 };
        let (p, local) = self.locate(self.to_display(c));
        let q = &self.paras[p];
        if local > 0 {
            let cur = Cursor::from_byte_index(&q.layout, local, Affinity::Upstream);
            if let Some(cl) = cur.upstream_cluster(&q.layout).filter(|cl| cl.is_emoji() || cl.is_hard_line_break()) {
                let start = self.to_content(q.start + cl.text_range().start);
                if start < c {
                    return start.min(prev);
                }
            }
        }
        prev
    }

    /// End of what Delete removes after `c` in `content`: the next cluster (a character with
    /// its combining marks, an emoji sequence), at least one character.
    pub fn delete_after(&self, content: &str, c: usize) -> usize {
        let Some(next) = content.get(c..).and_then(|s| s.chars().next()).map(|ch| c + ch.len_utf8()) else { return c };
        let (p, local) = self.locate(self.to_display(c));
        let q = &self.paras[p];
        let cur = Cursor::from_byte_index(&q.layout, local, Affinity::Downstream);
        match cur.downstream_cluster(&q.layout) {
            Some(cl) if local < q.len => self.to_content(q.start + cl.text_range().end).max(next),
            _ => next,
        }
    }

    /// The previous (`back`) or next word boundary in logical order (Ctrl+Backspace /
    /// Ctrl+Delete); a paragraph edge steps over the line break.
    pub fn word_boundary(&self, c: usize, back: bool) -> usize {
        let d = self.to_display(c);
        let (p, local) = self.locate(d);
        let q = &self.paras[p];
        let cur = Cursor::from_byte_index(&q.layout, local, Affinity::Downstream);
        let next = if back { cur.previous_logical_word(&q.layout) } else { cur.next_logical_word(&q.layout) };
        let nd = match (next.index() == local, back) {
            (false, _) => q.start + next.index(),
            (true, true) if p > 0 => q.start - 1,
            (true, false) if p + 1 < self.paras.len() => q.start + q.len + 1,
            _ => d,
        };
        self.to_content(nd)
    }
}

/// Runs `f` with the layout of text node `id` (as drawn, through this thread's layouter),
/// its props and its layout-to-world transform (vertical alignment included). `None` when
/// `id` is not a text node.
pub fn with_node_layout<R>(doc: &Document, id: NodeId, f: impl FnOnce(&TextLayout, &TextProps, Affine) -> R) -> Option<R> {
    let n = doc.get(id)?;
    let NodeProps::Text(p) = &n.props else { return None };
    let world = rf_scene::world_transform(doc, id)?;
    Some(with_layouter(|l| {
        let layout = l.layout_cached(p, n.size.width);
        let off = layout.offset_in_box(p.vertical_align, n.size.height);
        f(layout, p, world * Affine::translate((0.0, off)))
    }))
}

/// What the text-edit overlay shows.
#[derive(Debug, Clone, PartialEq)]
pub struct TextEditMarks {
    pub node: NodeId,
    /// Highlighted content range (empty: none).
    pub selection: Range<usize>,
    /// The caret: content offset and affinity.
    pub caret: (usize, bool),
    /// Blink phase: the caret is drawn only when true.
    pub caret_visible: bool,
    /// Text being composed by an input method: underlined.
    pub compose: Option<Range<usize>>,
    /// Misspelt words (spell check): a red wavy underline each.
    pub misspelt: Vec<Range<usize>>,
}

/// Selection highlight colour (over the glyphs) and the caret colour.
const SELECTION: Color = Color::from_rgba8(0x1F, 0x78, 0xE6, 0x55);
const CARET: Color = Color::from_rgba8(0x1F, 0x78, 0xE6, 0xFF);
/// Spell check underline colour.
const MISSPELT: Color = Color::from_rgba8(0xE6, 0x38, 0x36, 0xFF);

/// Appends the selection highlight, composition underline and caret of `marks` to `out`.
/// `view` maps world to the target's pixels; `px` is the target's pixels per logical pixel
/// (the caret stays `px` wide at any zoom). Works at any rotation and nesting.
pub fn build_text_edit_overlay(doc: &Document, marks: &TextEditMarks, view: &Viewport, px: f64, out: &mut Scene) {
    with_node_layout(doc, marks.node, |layout, _, to_world| {
        let t = view.to_affine() * to_world;
        for r in layout.selection_rects(marks.selection.clone()) {
            out.fill(Fill::NonZero, t, SELECTION, None, &r);
        }
        let line = |a: Point, b: Point, out: &mut Scene| out.stroke(&Stroke::new(px.max(1.0)), Affine::IDENTITY, CARET, None, &Line::new(t * a, t * b));
        if let Some(c) = &marks.compose {
            for r in layout.selection_rects(c.clone()) {
                line(Point::new(r.x0, r.y1), Point::new(r.x1, r.y1), out);
            }
        }
        for range in &marks.misspelt {
            for r in layout.selection_rects(range.clone()) {
                out.stroke(&Stroke::new(px.max(1.0)), Affine::IDENTITY, MISSPELT, None, &wavy(t * Point::new(r.x0, r.y1), t * Point::new(r.x1, r.y1), px));
            }
        }
        if marks.caret_visible {
            let r = layout.caret_rect(marks.caret.0, marks.caret.1);
            line(Point::new(r.x0, r.y0), Point::new(r.x0, r.y1), out);
        }
    });
}

/// A zigzag from `a` to `b` in target pixels: 2 logical pixels per step, 1.5 high, on the
/// side of the line away from the text (below it, at any rotation).
fn wavy(a: Point, b: Point, px: f64) -> kurbo::BezPath {
    let d = b - a;
    let len = d.hypot();
    let mut path = kurbo::BezPath::new();
    path.move_to(a);
    if len < 1e-6 {
        return path;
    }
    let (along, side) = (d / len, kurbo::Vec2::new(-d.y, d.x) / len);
    let step = 2.0 * px.max(0.5);
    let n = (len / step).ceil().max(1.0) as usize;
    for i in 1..=n {
        let at = a + along * (len * i as f64 / n as f64);
        let up = if i % 2 == 1 { 1.5 * px.max(0.5) } else { 0.0 };
        path.line_to(at + side * up);
    }
    path
}

#[cfg(test)]
#[path = "text_caret_tests.rs"]
mod tests;
