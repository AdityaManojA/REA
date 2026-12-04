//! Plain text layout with parley and glyph drawing into a vello scene. Fonts come from the
//! bundled set (`crate::fonts`, registered into each layouter) plus the system fonts via
//! fontique. An empty or unknown family resolves to the bundled default (Inter). A layouter
//! made without any fonts lays out no glyphs, draws nothing, and its height falls back to an
//! estimate.
//!
//! parley does line height, letter spacing, justification and marks the underline and
//! strikethrough spans; this module adds case (applied to the laid-out string), paragraph
//! spacing (paragraphs laid out separately and stacked), drawing the decorations from the
//! font metrics, vertical alignment in a fixed box and the auto-resize box rules.
//!
//! Style runs (`TextProps::runs`) become ranged parley styles; a run's own fill colour is
//! its glyph runs' brush. Caret, selection and hit-testing on a layout: `text_caret`.

use kurbo::{Affine, Rect, Size};
use crate::fonts::{register_bundled, DEFAULT_FAMILY, FALLBACK_FAMILY};
use parley::{
    Alignment, AlignmentOptions, FontContext, FontFamily, FontFamilyName, FontStyle, FontWeight, GenericFamily,
    Layout, LayoutContext, PositionedLayoutItem, RangedBuilder, StyleProperty,
};
use std::borrow::Cow;
use std::ops::Range;
use rf_model::{
    LineHeight, RunStyle, TextAlign, TextAutoResize, TextCase, TextProps, TextVerticalAlign, MAX_FONT_SIZE, MIN_FONT_SIZE,
};
use std::cell::RefCell;
use std::collections::HashMap;
use vello::peniko::{BrushRef, StyleRef};
use vello::Scene;

/// Line height as a multiple of the font size, used only when no font is available.
const FALLBACK_LINE_HEIGHT: f64 = 1.2;
/// A box this close (world units) to its text's unwrapped width was "auto width" in files
/// written before auto-resize modes existed.
const LEGACY_AUTO_WIDTH_TOL: f64 = 0.5;

/// Brush of parley's glyph runs: a style run's own fill colour (straight RGBA), or `None`
/// for the node's fills.
#[derive(Clone, Copy, PartialEq, Default, Debug)]
pub(crate) struct RunFill(pub(crate) Option<[f32; 4]>);

/// Every field of `TextProps` (floats as bits) plus the wrap width: equal keys lay out alike.
#[derive(Clone, PartialEq, Eq, Hash)]
struct CacheKey {
    content: String,
    font_size: u64,
    align: TextAlign,
    wrap: u64,
    family: String,
    weight: u16,
    italic: bool,
    /// (kind, value bits)
    line_height: (u8, u32),
    letter_spacing: u32,
    paragraph_spacing: u32,
    case: TextCase,
    underline: bool,
    strikethrough: bool,
    vertical_align: TextVerticalAlign,
    auto_resize: TextAutoResize,
    /// The style runs as text (`Debug` writes floats exactly).
    runs: String,
}

impl CacheKey {
    fn new(p: &TextProps, wrap: f64) -> Self {
        let line_height = match p.line_height {
            LineHeight::Auto => (0, 0),
            LineHeight::Percent(v) => (1, v.to_bits()),
            LineHeight::Px(v) => (2, v.to_bits()),
        };
        CacheKey {
            content: p.content.clone(),
            font_size: p.font_size.to_bits(),
            align: p.align,
            wrap: wrap.to_bits(),
            family: p.family.clone(),
            weight: p.weight,
            italic: p.italic,
            line_height,
            letter_spacing: p.letter_spacing.to_bits(),
            paragraph_spacing: p.paragraph_spacing.to_bits(),
            case: p.case,
            underline: p.underline,
            strikethrough: p.strikethrough,
            vertical_align: p.vertical_align,
            auto_resize: p.auto_resize,
            runs: if p.runs.is_empty() { String::new() } else { format!("{:?}", p.runs) },
        }
    }
}

/// Owns the font database and layout scratch space. Creating one scans the system fonts and
/// registers the bundled ones, so make one and reuse it.
pub struct TextLayouter {
    fonts: FontContext,
    scratch: LayoutContext<RunFill>,
    /// Layouts drawn by `build_scene_with`, with a "used since the last sweep" flag. Only the
    /// layouts used in the latest build are kept, so the cache holds about one per text node.
    cache: HashMap<CacheKey, (TextLayout, bool)>,
}

impl Default for TextLayouter {
    fn default() -> Self {
        Self::new()
    }
}

/// Font size clamped to the valid range (NaN: the minimum).
fn clamped_font_size(props: &TextProps) -> f64 {
    if props.font_size.is_finite() {
        props.font_size.clamp(MIN_FONT_SIZE, MAX_FONT_SIZE)
    } else {
        MIN_FONT_SIZE
    }
}

impl TextLayouter {
    pub fn new() -> Self {
        let mut fonts = FontContext::new();
        register_bundled(&mut fonts.collection);
        TextLayouter { fonts, scratch: LayoutContext::new(), cache: HashMap::new() }
    }

    /// A layouter that sees only the bundled fonts (tests independent of the machine).
    #[cfg(test)]
    pub(crate) fn bundled_only() -> Self {
        use parley::fontique::{Collection, CollectionOptions, SourceCache};
        let mut collection = Collection::new(CollectionOptions { shared: false, system_fonts: false });
        register_bundled(&mut collection);
        TextLayouter { fonts: FontContext { collection, source_cache: SourceCache::default() }, scratch: LayoutContext::new(), cache: HashMap::new() }
    }

    /// A layouter that sees no fonts at all (tests the no-font path on any machine).
    #[cfg(test)]
    pub(crate) fn without_fonts() -> Self {
        use parley::fontique::{Collection, CollectionOptions, SourceCache};
        let collection = Collection::new(CollectionOptions { shared: false, system_fonts: false });
        TextLayouter {
            fonts: FontContext { collection, source_cache: SourceCache::default() },
            scratch: LayoutContext::new(),
            cache: HashMap::new(),
        }
    }

    /// Lays `props` out with lines wrapped at `wrap_width` (non-finite: no wrapping) and
    /// aligned within it. A font size or weight outside the valid range is clamped, as are
    /// out-of-range spacings and line heights. The family stack is: `props.family` (if set),
    /// the default family, the fallback family, then the system sans-serif, so an unknown
    /// family renders in the default. With paragraph spacing each paragraph is laid out on
    /// its own and they are stacked with that gap. Style runs override the node's character
    /// style over their ranges (invalid runs are ignored).
    pub fn layout(&mut self, props: &TextProps, wrap_width: f64) -> TextLayout {
        let font_size = clamped_font_size(props);
        let (shown, map) = display_text(props);
        let spacing = if props.paragraph_spacing.is_finite() { props.paragraph_spacing.clamp(0.0, rf_model::MAX_SPACING) } else { 0.0 };
        let max = (wrap_width.is_finite() && wrap_width >= 0.0).then_some(wrap_width as f32);
        let mut pieces: Vec<(usize, &str)> = Vec::new();
        if spacing > 0.0 {
            let mut start = 0;
            for t in shown.split('\n') {
                pieces.push((start, t));
                start += t.len() + 1;
            }
        } else {
            pieces.push((0, &shown));
        }
        let runs = display_runs(props, map.as_deref());
        let mut paras: Vec<Para> = pieces
            .iter()
            .map(|&(start, t)| Para { layout: self.layout_one(props, font_size, t, start, &runs, max), top: 0.0, start, len: t.len() })
            .collect();
        if paras.len() > 1 {
            if max.is_none() && props.align != TextAlign::Left {
                // Align every paragraph within the widest one, as one layout would.
                let widest = paras.iter().map(|p| p.layout.full_width()).fold(0.0, f32::max).ceil();
                for p in &mut paras {
                    p.layout.break_all_lines(Some(widest));
                }
            }
            let mut y = 0.0;
            for p in &mut paras {
                p.top = y;
                y += p.layout.height() + spacing;
            }
        }
        let lines = shown.split('\n').count() as f64;
        let line = match props.line_height {
            LineHeight::Percent(v) if LineHeight::Percent(v).is_valid() => font_size * f64::from(v) / 100.0,
            LineHeight::Px(v) if LineHeight::Px(v).is_valid() => f64::from(v),
            _ => font_size * FALLBACK_LINE_HEIGHT,
        };
        let gaps = (paras.len() - 1) as f64 * f64::from(spacing);
        TextLayout { paras, fallback_height: lines * line + gaps, map, font_size }
    }

    /// One paragraph: `text` starts at byte `start` of the displayed string; `runs` are in
    /// displayed-string bytes.
    fn layout_one(
        &mut self,
        props: &TextProps,
        font_size: f64,
        text: &str,
        start: usize,
        runs: &[(Range<usize>, &RunStyle)],
        max: Option<f32>,
    ) -> Layout<RunFill> {
        let mut builder = self.scratch.ranged_builder(&mut self.fonts, text, 1.0, false);
        builder.push_default(StyleProperty::FontSize(font_size as f32));
        builder.push_default(StyleProperty::FontFamily(family_stack(&props.family)));
        let weight = props.weight.clamp(rf_model::MIN_FONT_WEIGHT, rf_model::MAX_FONT_WEIGHT);
        builder.push_default(StyleProperty::FontWeight(FontWeight::new(f32::from(weight))));
        if props.italic {
            builder.push_default(StyleProperty::FontStyle(FontStyle::Italic));
        }
        let line_height = match props.line_height {
            LineHeight::Percent(v) if props.line_height.is_valid() => parley::LineHeight::FontSizeRelative(v / 100.0),
            LineHeight::Px(v) if props.line_height.is_valid() => parley::LineHeight::Absolute(v),
            _ => parley::LineHeight::NORMAL,
        };
        builder.push_default(StyleProperty::LineHeight(line_height));
        if props.letter_spacing.is_finite() && props.letter_spacing != 0.0 {
            let s = props.letter_spacing.clamp(-rf_model::MAX_SPACING, rf_model::MAX_SPACING);
            builder.push_default(StyleProperty::LetterSpacing(s));
        }
        if props.underline {
            builder.push_default(StyleProperty::Underline(true));
        }
        if props.strikethrough {
            builder.push_default(StyleProperty::Strikethrough(true));
        }
        for (r, style) in runs {
            let (a, b) = (r.start.max(start), r.end.min(start + text.len()));
            if a < b {
                push_run(&mut builder, a - start..b - start, style);
            }
        }
        let mut layout = builder.build(text);
        let align = match props.align {
            TextAlign::Left => Alignment::Left,
            TextAlign::Center => Alignment::Center,
            TextAlign::Right => Alignment::Right,
            TextAlign::Justify => Alignment::Justify,
        };
        layout.set_alignment(align, AlignmentOptions::default());
        layout.break_all_lines(max);
        layout
    }

    /// Like [`TextLayouter::layout`], reusing the layout from the previous build when the
    /// inputs are identical.
    pub(crate) fn layout_cached(&mut self, props: &TextProps, wrap_width: f64) -> &TextLayout {
        let key = CacheKey::new(props, wrap_width);
        if !self.cache.contains_key(&key) {
            let layout = self.layout(props, wrap_width);
            self.cache.insert(key.clone(), (layout, true));
        }
        let entry = self.cache.get_mut(&key).expect("inserted above");
        entry.1 = true;
        &entry.0
    }

    /// Drops cached layouts not used since the last sweep; call after each build.
    pub(crate) fn sweep_cache(&mut self) {
        self.cache.retain(|_, (_, used)| std::mem::take(used));
    }

    #[cfg(test)]
    pub(crate) fn cache_len(&self) -> usize {
        self.cache.len()
    }
}

/// The family stack for `family`: it (if set), the default family, the fallback family,
/// then the system sans-serif.
fn family_stack(family: &str) -> FontFamily<'static> {
    let mut stack: Vec<FontFamilyName<'static>> = Vec::with_capacity(4);
    if !family.is_empty() {
        stack.push(FontFamilyName::Named(Cow::Owned(family.to_owned())));
    }
    stack.push(FontFamilyName::named(DEFAULT_FAMILY));
    stack.push(FontFamilyName::named(FALLBACK_FAMILY));
    stack.push(FontFamilyName::Generic(GenericFamily::SansSerif));
    FontFamily::List(Cow::Owned(stack))
}

/// The overrides of one style run over `range` (paragraph bytes), clamped like the node's.
fn push_run(b: &mut RangedBuilder<'_, RunFill>, range: Range<usize>, s: &RunStyle) {
    if let Some(f) = &s.family {
        b.push(StyleProperty::FontFamily(family_stack(f)), range.clone());
    }
    if let Some(w) = s.weight {
        let w = w.clamp(rf_model::MIN_FONT_WEIGHT, rf_model::MAX_FONT_WEIGHT);
        b.push(StyleProperty::FontWeight(FontWeight::new(f32::from(w))), range.clone());
    }
    if let Some(i) = s.italic {
        b.push(StyleProperty::FontStyle(if i { FontStyle::Italic } else { FontStyle::Normal }), range.clone());
    }
    if let Some(v) = s.font_size.filter(|v| v.is_finite()) {
        b.push(StyleProperty::FontSize(v.clamp(MIN_FONT_SIZE, MAX_FONT_SIZE) as f32), range.clone());
    }
    if let Some(c) = s.fill {
        b.push(StyleProperty::Brush(RunFill(Some([c.r, c.g, c.b, c.a]))), range.clone());
    }
    if let Some(u) = s.underline {
        b.push(StyleProperty::Underline(u), range.clone());
    }
    if let Some(st) = s.strikethrough {
        b.push(StyleProperty::Strikethrough(st), range.clone());
    }
    if let Some(v) = s.letter_spacing.filter(|v| v.is_finite()) {
        b.push(StyleProperty::LetterSpacing(v.clamp(-rf_model::MAX_SPACING, rf_model::MAX_SPACING)), range);
    }
}

/// The string that is laid out (the content in the text's case) and, when its byte offsets
/// differ from the content's, the pairs (content offset, displayed offset) at every content
/// char boundary, both ends included. Case is applied per character, so every character
/// maps to its own piece of the displayed string.
pub(crate) fn display_text(p: &TextProps) -> (Cow<'_, str>, Option<Vec<(usize, usize)>>) {
    if p.case == TextCase::Original {
        return (Cow::Borrowed(&p.content), None);
    }
    let mut out = String::with_capacity(p.content.len());
    let mut map = Vec::with_capacity(p.content.len() + 1);
    let mut start = true;
    // The offsets are the content's when every character became one of the same length.
    let mut same = true;
    for (i, c) in p.content.char_indices() {
        let at = out.len();
        map.push((i, at));
        match p.case {
            TextCase::Upper => out.extend(c.to_uppercase()),
            TextCase::Lower => out.extend(c.to_lowercase()),
            TextCase::Title if start && c.is_alphanumeric() => out.extend(c.to_uppercase()),
            _ => out.push(c),
        }
        same &= out.len() - at == c.len_utf8() && out[at..].chars().count() == 1;
        start = c.is_whitespace();
    }
    map.push((p.content.len(), out.len()));
    (Cow::Owned(out), (!same).then_some(map))
}

/// The valid style runs of `p` in displayed-string bytes.
fn display_runs<'p>(p: &'p TextProps, map: Option<&[(usize, usize)]>) -> Vec<(Range<usize>, &'p RunStyle)> {
    let to = |c: usize| map.map_or(c, |m| m[m.partition_point(|(x, _)| *x < c).min(m.len() - 1)].1);
    p.runs
        .iter()
        .filter(|r| r.start < r.end && p.is_char_range(&(r.start..r.end)) && r.style.is_valid())
        .map(|r| (to(r.start)..to(r.end), &r.style))
        .collect()
}

/// One paragraph's layout, its top (layout space) and its bytes in the displayed string.
pub(crate) struct Para {
    pub(crate) layout: Layout<RunFill>,
    pub(crate) top: f32,
    pub(crate) start: usize,
    pub(crate) len: usize,
}

/// One laid-out text: its paragraphs (one unless paragraph spacing is set) with their tops.
pub struct TextLayout {
    pub(crate) paras: Vec<Para>,
    fallback_height: f64,
    /// Content to displayed-string offsets (see `display_text`); `None` = the same.
    pub(crate) map: Option<Vec<(usize, usize)>>,
    /// The node's (clamped) font size.
    pub(crate) font_size: f64,
}

impl TextLayout {
    /// True when at least one glyph run was shaped with a real font.
    pub fn has_glyphs(&self) -> bool {
        self.runs().next().is_some()
    }

    /// Height of the laid-out text; with no font, an estimate from the line count.
    pub fn height(&self) -> f64 {
        if self.has_glyphs() {
            self.paras.last().map_or(0.0, |p| f64::from(p.top + p.layout.height()))
        } else {
            self.fallback_height
        }
    }

    /// Width of the widest line, trailing spaces included, rounded up so that wrapping at
    /// this width gives the same lines.
    pub fn width(&self) -> f64 {
        f64::from(self.paras.iter().map(|p| p.layout.full_width()).fold(0.0, f32::max)).ceil()
    }

    /// Downward shift of the text inside a box `box_height` tall, per `align` (negative when
    /// the text is taller than the box and not top-aligned).
    pub fn offset_in_box(&self, align: TextVerticalAlign, box_height: f64) -> f64 {
        let spare = box_height - self.height();
        match align {
            TextVerticalAlign::Top => 0.0,
            TextVerticalAlign::Middle => spare / 2.0,
            TextVerticalAlign::Bottom => spare,
        }
    }

    /// Draws every glyph run, then its underline and strikethrough, with `transform` (layout
    /// space: origin at the box's top-left, y down) using `brush` filled or stroked per
    /// `style`. Draws nothing without fonts. A run whose font has no italic face gets the
    /// faux-italic skew fontique suggests. Decorations use the run font's own position and
    /// thickness.
    pub fn draw<'a>(
        &self,
        scene: &mut Scene,
        transform: Affine,
        brush: impl Into<BrushRef<'a>>,
        style: impl Into<StyleRef<'a>>,
    ) {
        self.draw_with_brush_transform(scene, transform, brush, None, style);
    }

    /// [`TextLayout::draw`] with `brush_transform` (relative to `transform`) placing the
    /// brush, e.g. a gradient spanning the node's box. Filling skips glyph runs with their
    /// own fill colour: [`TextLayout::draw_run_fills`] draws those.
    pub fn draw_with_brush_transform<'a>(
        &self,
        scene: &mut Scene,
        transform: Affine,
        brush: impl Into<BrushRef<'a>>,
        brush_transform: Option<Affine>,
        style: impl Into<StyleRef<'a>>,
    ) {
        let (brush, style) = (brush.into(), style.into());
        let fill = matches!(style, StyleRef::Fill(_));
        for (run, top) in self.runs().filter(|(r, _)| !(fill && r.style().brush.0.is_some())) {
            let t = transform * Affine::translate((0.0, f64::from(top)));
            let bt = brush_transform.map(|b| Affine::translate((0.0, -f64::from(top))) * b);
            draw_run(scene, &run, t, brush, bt, style);
        }
    }

    /// Fills the glyph runs that have their own fill colour (style runs) with it.
    pub fn draw_run_fills(&self, scene: &mut Scene, transform: Affine) {
        for (run, top) in self.runs() {
            let Some([r, g, b, a]) = run.style().brush.0 else { continue };
            let t = transform * Affine::translate((0.0, f64::from(top)));
            let colour = vello::peniko::Color::new([r, g, b, a]);
            draw_run(scene, &run, t, BrushRef::Solid(colour), None, StyleRef::Fill(vello::peniko::Fill::NonZero));
        }
    }

    /// Glyph runs with real fonts, each with the top of its paragraph.
    fn runs(&self) -> impl Iterator<Item = (parley::GlyphRun<'_, RunFill>, f32)> + '_ {
        self.paras.iter().flat_map(|p| {
            let top = p.top;
            p.layout.lines().flat_map(move |line| {
                line.items().filter_map(move |item| match item {
                    PositionedLayoutItem::GlyphRun(run) if !run.run().font().data.as_ref().is_empty() => Some((run, top)),
                    _ => None,
                })
            })
        })
    }


    /// Underline and strikethrough rects of every run, in layout space (tests).
    #[cfg(test)]
    pub(crate) fn decoration_rects(&self) -> Vec<Rect> {
        self.runs()
            .flat_map(|(r, top)| decorations(&r).into_iter().map(move |d| d + kurbo::Vec2::new(0.0, f64::from(top))))
            .collect()
    }

    /// Per glyph: (centre of its advance, mid-height between baseline and 0.35 em above it),
    /// in layout space (tests).
    #[cfg(test)]
    pub(crate) fn glyph_stems(&self) -> Vec<(f64, f64)> {
        self.runs()
            .flat_map(|(r, top)| {
                let em = r.run().font_size();
                r.positioned_glyphs().map(move |g| (f64::from(g.x + g.advance / 2.0), f64::from(top + g.y - 0.35 * em))).collect::<Vec<_>>()
            })
            .collect()
    }

    /// Per run: (font data id, font index, normalized coords, glyph ids) (tests).
    #[cfg(test)]
    #[allow(clippy::type_complexity)]
    pub(crate) fn run_fonts(&self) -> Vec<(u64, u32, Vec<i16>, Vec<u32>)> {
        self.runs()
            .map(|(r, _)| {
                let font = r.run().font();
                let coords = r.run().normalized_coords().iter().map(|c| c.to_bits()).collect();
                (font.data.id(), font.index, coords, r.positioned_glyphs().map(|g| g.id).collect())
            })
            .collect()
    }

    /// Glyph x positions in layout space, in visual order (tests).
    #[cfg(test)]
    pub(crate) fn glyph_xs(&self) -> Vec<f32> {
        self.runs().flat_map(|(r, _)| r.positioned_glyphs().map(|g| g.x).collect::<Vec<_>>()).collect()
    }

    /// Glyph baselines (layout space), one per glyph (tests).
    #[cfg(test)]
    pub(crate) fn glyph_ys(&self) -> Vec<f32> {
        self.runs().flat_map(|(r, top)| r.positioned_glyphs().map(move |g| top + g.y).collect::<Vec<_>>()).collect()
    }
}

/// Draws one glyph run (with its underline and strikethrough) with `t` placing its
/// paragraph. A run whose font has no italic face gets the faux-italic skew fontique
/// suggests.
fn draw_run(scene: &mut Scene, run: &parley::GlyphRun<'_, RunFill>, t: Affine, brush: BrushRef<'_>, bt: Option<Affine>, style: StyleRef<'_>) {
    let r = run.run();
    let coords: Vec<i16> = r.normalized_coords().iter().map(|c| c.to_bits()).collect();
    let skew = r.synthesis().skew().map(|deg| Affine::skew(f64::from(deg).to_radians().tan(), 0.0));
    scene
        .draw_glyphs(r.font())
        .transform(t)
        .glyph_transform(skew)
        .font_size(r.font_size())
        .normalized_coords(&coords)
        .brush(brush)
        .brush_transform(bt)
        .draw(style, run.positioned_glyphs().map(|g| vello::Glyph { id: g.id, x: g.x, y: g.y }));
    for rect in decorations(run) {
        match style {
            StyleRef::Fill(f) => scene.fill(f, t, brush, bt, &rect),
            StyleRef::Stroke(s) => scene.stroke(s, t, brush, bt, &rect),
        }
    }
}

/// Underline and strikethrough rects of `run` (layout space of its paragraph). Font offsets
/// are measured upward from the baseline to the top of the line.
fn decorations(run: &parley::GlyphRun<'_, RunFill>) -> Vec<Rect> {
    let style = run.style();
    let m = run.run().font_metrics();
    let (x0, x1) = (f64::from(run.offset()), f64::from(run.offset() + run.advance()));
    let base = f64::from(run.baseline());
    let mut out = Vec::new();
    let mut add = |offset: f32, size: f32| {
        let size = f64::from(size).max(1.0);
        let top = base - f64::from(offset);
        out.push(Rect::new(x0, top, x1, top + size));
    };
    if style.underline.is_some() {
        add(m.underline_offset, m.underline_size);
    }
    if style.strikethrough.is_some() {
        add(m.strikethrough_offset, m.strikethrough_size);
    }
    out
}

thread_local! {
    static LAYOUTER: RefCell<Option<TextLayouter>> = const { RefCell::new(None) };
}

/// Runs `f` with this thread's shared layouter (created on first use).
pub(crate) fn with_layouter<R>(f: impl FnOnce(&mut TextLayouter) -> R) -> R {
    LAYOUTER.with_borrow_mut(|l| f(l.get_or_insert_with(TextLayouter::new)))
}

/// Box size for `props` wrapped at `wrap_width`: `(wrap_width, laid-out height)`. With a
/// non-finite `wrap_width` (no wrapping) the width is the natural width of the widest line.
/// Needs no GPU; uses a per-thread layouter.
pub fn measure_text(props: &TextProps, wrap_width: f64) -> Size {
    with_layouter(|l| {
        let layout = l.layout(props, wrap_width);
        let width = if wrap_width.is_finite() { wrap_width.max(0.0) } else { layout.width() };
        Size::new(width, layout.height())
    })
}

/// The box `props` should have per its auto-resize mode, given its `current` box:
/// `WidthAndHeight` fits the unwrapped text, `Height` keeps the width and fits the height,
/// `Fixed` keeps `current`.
pub fn fit_text_box(props: &TextProps, current: Size) -> Size {
    match props.auto_resize {
        TextAutoResize::WidthAndHeight => measure_text(props, f64::INFINITY),
        TextAutoResize::Height => measure_text(props, current.width),
        TextAutoResize::Fixed => current,
    }
}

/// The mode a text box saved before auto-resize modes existed behaves like: `WidthAndHeight`
/// when its width is (within half a unit) its text's unwrapped width, else `Height`.
pub fn infer_auto_resize(props: &TextProps, size: Size) -> TextAutoResize {
    let unwrapped = TextProps { auto_resize: TextAutoResize::WidthAndHeight, ..props.clone() };
    if (measure_text(&unwrapped, f64::INFINITY).width - size.width).abs() <= LEGACY_AUTO_WIDTH_TOL {
        TextAutoResize::WidthAndHeight
    } else {
        TextAutoResize::Height
    }
}

#[cfg(test)]
#[path = "text_tests.rs"]
mod text_tests;
