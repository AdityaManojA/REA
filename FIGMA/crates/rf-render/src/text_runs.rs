//! A laid-out text as plain glyph runs (font, glyph ids, positions, source text), for
//! exporters that write the glyphs themselves (PDF) instead of drawing into a vello scene.
//! Positions come from the same parley layout `draw` uses, so exported text matches the canvas.

use std::ops::Range;
use std::sync::Arc;

use crate::text::{display_text, with_layouter, TextLayout};
use kurbo::Rect;
use rf_model::{Document, NodeId, NodeProps, TextProps};

/// One glyph: its id, its advance and offset (layout units, pen-relative) and the bytes of
/// the run's `text` it stands for.
#[derive(Debug, Clone, PartialEq)]
pub struct RunGlyph {
    pub id: u32,
    pub advance: f32,
    pub x: f32,
    pub y: f32,
    pub text: Range<usize>,
}

/// Consecutive glyphs of one font and style on one line. Layout space: the text's top-left
/// before vertical alignment, y down.
#[derive(Clone)]
pub struct GlyphRun {
    /// The font file (shared, not copied) and the face in it.
    pub font: Arc<dyn AsRef<[u8]> + Send + Sync>,
    pub font_index: u32,
    /// Identifies the font file: equal ids are the same data.
    pub font_id: u64,
    /// Variable-font axes (tag, value) the run was shaped with.
    pub variations: Vec<([u8; 4], f32)>,
    pub font_size: f32,
    /// Horizontal shear (x per unit y up) for a face without italics.
    pub skew: Option<f32>,
    /// The run's own fill colour (straight RGBA); `None`: the node's fills.
    pub fill: Option<[f32; 4]>,
    /// Pen start (x) and baseline (y).
    pub origin: (f32, f32),
    /// What the glyphs' `text` ranges index into (the paragraph as laid out).
    pub text: Arc<str>,
    pub glyphs: Vec<RunGlyph>,
    /// Underline and strikethrough rects.
    pub decorations: Vec<Rect>,
}

impl TextLayout {
    /// Every glyph run of this layout, line by line. `props` must be what it was laid out
    /// from. Empty without fonts.
    pub fn glyph_runs(&self, props: &TextProps) -> Vec<GlyphRun> {
        let (shown, _) = display_text(props);
        let mut out = Vec::new();
        for para in &self.paras {
            let text: Arc<str> = Arc::from(shown.get(para.start..para.start + para.len).unwrap_or(""));
            for line in para.layout.lines() {
                let m = line.metrics();
                let (base, mut x) = (para.top + m.baseline, m.offset);
                for run in line.runs() {
                    let font = run.font();
                    let data = font.data.clone();
                    if data.as_ref().is_empty() {
                        continue;
                    }
                    let (bytes, font_id) = data.into_raw_parts();
                    let size = run.font_size();
                    let synth = run.synthesis();
                    let skew = synth.skew().map(|deg| f64::from(deg).to_radians().tan() as f32);
                    let variations = synth.variation_settings().iter().map(|(t, v)| (t.into_bytes(), *v)).collect::<Vec<_>>();
                    let fm = run.font_metrics();
                    let mut cur: Option<GlyphRun> = None;
                    let flush =
                        |cur: &mut Option<GlyphRun>, out: &mut Vec<GlyphRun>| out.extend(cur.take().filter(|r| !r.glyphs.is_empty()));
                    for cluster in run.visual_clusters() {
                        let style = &para.layout.styles()[usize::from(cluster.style_index())];
                        let fill = style.brush.0;
                        if cur.as_ref().is_some_and(|r| r.fill != fill) {
                            flush(&mut cur, &mut out);
                        }
                        let r = cur.get_or_insert_with(|| GlyphRun {
                            font: bytes.clone(),
                            font_index: font.index,
                            font_id,
                            variations: variations.clone(),
                            font_size: size,
                            skew,
                            fill,
                            origin: (x, base),
                            text: text.clone(),
                            glyphs: Vec::new(),
                            decorations: Vec::new(),
                        });
                        let start = x;
                        if cluster.is_ligature_continuation() {
                            if let Some(g) = r.glyphs.last_mut() {
                                g.text.end = cluster.text_range().end;
                            }
                        }
                        for g in cluster.glyphs() {
                            r.glyphs.push(RunGlyph { id: g.id, advance: g.advance, x: g.x, y: g.y, text: cluster.text_range() });
                            x += g.advance;
                        }
                        // Decorations span the cluster, from the run font's own metrics.
                        for (on, off, sz) in [
                            (style.underline.is_some(), fm.underline_offset, fm.underline_size),
                            (style.strikethrough.is_some(), fm.strikethrough_offset, fm.strikethrough_size),
                        ] {
                            if on {
                                let top = f64::from(base - off);
                                r.decorations.push(Rect::new(f64::from(start), top, f64::from(x), top + f64::from(sz).max(1.0)));
                            }
                        }
                    }
                    flush(&mut cur, &mut out);
                }
            }
        }
        out
    }
}

/// The glyph runs of text node `id` and the downward shift of its text in its box (vertical
/// alignment), both in the node's layout space. `None` when `id` is not a text node.
pub fn node_glyph_runs(doc: &Document, id: NodeId) -> Option<(Vec<GlyphRun>, f64)> {
    let n = doc.get(id)?;
    let NodeProps::Text(p) = &n.props else { return None };
    Some(with_layouter(|l| {
        let layout = l.layout_cached(p, n.size.width);
        (layout.glyph_runs(p), layout.offset_in_box(p.vertical_align, n.size.height))
    }))
}

#[cfg(test)]
#[path = "text_runs_tests.rs"]
mod tests;
