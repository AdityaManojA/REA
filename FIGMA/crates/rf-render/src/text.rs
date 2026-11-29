//! Plain text layout with parley and glyph drawing into a vello scene. Fonts come from the
//! bundled set (`crate::fonts`, registered into each layouter) plus the system fonts via
//! fontique. An empty or unknown family resolves to the bundled default (Inter). A layouter
//! made without any fonts lays out no glyphs, draws nothing, and its height falls back to an
//! estimate.

use kurbo::{Affine, Size};
use crate::fonts::{register_bundled, DEFAULT_FAMILY, FALLBACK_FAMILY};
use parley::{
    Alignment, AlignmentOptions, FontContext, FontFamily, FontFamilyName, FontStyle, FontWeight, GenericFamily,
    Layout, LayoutContext, PositionedLayoutItem, StyleProperty,
};
use std::borrow::Cow;
use rf_model::{TextAlign, TextProps, MAX_FONT_SIZE, MIN_FONT_SIZE};
use std::cell::RefCell;
use std::collections::HashMap;
use vello::peniko::{BrushRef, StyleRef};
use vello::Scene;

/// Line height as a multiple of the font size, used only when no font is available.
const FALLBACK_LINE_HEIGHT: f64 = 1.2;

/// (content, font size bits, align, wrap width bits, family, weight, italic)
type CacheKey = (String, u64, TextAlign, u64, String, u16, bool);

/// Owns the font database and layout scratch space. Creating one scans the system fonts and
/// registers the bundled ones, so make one and reuse it.
pub struct TextLayouter {
    fonts: FontContext,
    scratch: LayoutContext<()>,
    /// Layouts drawn by `build_scene_with`, with a "used since the last sweep" flag. Only the
    /// layouts used in the latest build are kept, so the cache holds about one per text node.
    cache: HashMap<CacheKey, (TextLayout, bool)>,
}

impl Default for TextLayouter {
    fn default() -> Self {
        Self::new()
    }
}

impl TextLayouter {
    pub fn new() -> Self {
        let mut fonts = FontContext::new();
        register_bundled(&mut fonts.collection);
        TextLayouter { fonts, scratch: LayoutContext::new(), cache: HashMap::new() }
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
    /// aligned within it. A font size or weight outside the valid range is clamped. The
    /// family stack is: `props.family` (if set), the default family, the fallback family,
    /// then the system sans-serif, so an unknown family renders in the default.
    pub fn layout(&mut self, props: &TextProps, wrap_width: f64) -> TextLayout {
        let font_size = if props.font_size.is_finite() {
            props.font_size.clamp(MIN_FONT_SIZE, MAX_FONT_SIZE)
        } else {
            MIN_FONT_SIZE
        };
        let text = props.content.as_str();
        let mut builder = self.scratch.ranged_builder(&mut self.fonts, text, 1.0, false);
        builder.push_default(StyleProperty::FontSize(font_size as f32));
        let mut stack: Vec<FontFamilyName<'_>> = Vec::with_capacity(4);
        if !props.family.is_empty() {
            stack.push(FontFamilyName::Named(Cow::Borrowed(props.family.as_str())));
        }
        stack.push(FontFamilyName::named(DEFAULT_FAMILY));
        stack.push(FontFamilyName::named(FALLBACK_FAMILY));
        stack.push(FontFamilyName::Generic(GenericFamily::SansSerif));
        builder.push_default(StyleProperty::FontFamily(FontFamily::List(Cow::Owned(stack))));
        let weight = props.weight.clamp(rf_model::MIN_FONT_WEIGHT, rf_model::MAX_FONT_WEIGHT);
        builder.push_default(StyleProperty::FontWeight(FontWeight::new(f32::from(weight))));
        if props.italic {
            builder.push_default(StyleProperty::FontStyle(FontStyle::Italic));
        }
        let mut layout = builder.build(text);
        let align = match props.align {
            TextAlign::Left => Alignment::Left,
            TextAlign::Center => Alignment::Center,
            TextAlign::Right => Alignment::Right,
        };
        layout.set_alignment(align, AlignmentOptions::default());
        let max = (wrap_width.is_finite() && wrap_width >= 0.0).then_some(wrap_width as f32);
        layout.break_all_lines(max);
        let lines = text.split('\n').count() as f64;
        TextLayout { layout, fallback_height: lines * font_size * FALLBACK_LINE_HEIGHT }
    }

    /// Like [`TextLayouter::layout`], reusing the layout from the previous build when the
    /// inputs are identical.
    pub(crate) fn layout_cached(&mut self, props: &TextProps, wrap_width: f64) -> &TextLayout {
        let key = (
            props.content.clone(),
            props.font_size.to_bits(),
            props.align,
            wrap_width.to_bits(),
            props.family.clone(),
            props.weight,
            props.italic,
        );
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

pub struct TextLayout {
    layout: Layout<()>,
    fallback_height: f64,
}

impl TextLayout {
    /// True when at least one glyph run was shaped with a real font.
    pub fn has_glyphs(&self) -> bool {
        self.runs().next().is_some()
    }

    /// Height of the laid-out text; with no font, an estimate from the line count.
    pub fn height(&self) -> f64 {
        if self.has_glyphs() {
            f64::from(self.layout.height())
        } else {
            self.fallback_height
        }
    }

    /// Width of the widest line, trailing spaces included, rounded up so that wrapping at
    /// this width gives the same lines.
    pub fn width(&self) -> f64 {
        f64::from(self.layout.full_width()).ceil()
    }

    /// Draws every glyph run with `transform` (layout space: origin at the box's top-left,
    /// y down) using `brush` filled or stroked per `style`. Draws nothing without fonts. A
    /// run whose font has no italic face gets the faux-italic skew fontique suggests.
    pub fn draw<'a>(
        &self,
        scene: &mut Scene,
        transform: Affine,
        brush: impl Into<BrushRef<'a>>,
        style: impl Into<StyleRef<'a>>,
    ) {
        let (brush, style) = (brush.into(), style.into());
        for run in self.runs() {
            let r = run.run();
            let coords: Vec<i16> = r.normalized_coords().iter().map(|c| c.to_bits()).collect();
            let skew = r.synthesis().skew().map(|deg| Affine::skew(f64::from(deg).to_radians().tan(), 0.0));
            scene
                .draw_glyphs(r.font())
                .transform(transform)
                .glyph_transform(skew)
                .font_size(r.font_size())
                .normalized_coords(&coords)
                .brush(brush)
                .draw(
                    style,
                    run.positioned_glyphs().map(|g| vello::Glyph { id: g.id, x: g.x, y: g.y }),
                );
        }
    }

    fn runs(&self) -> impl Iterator<Item = parley::GlyphRun<'_, ()>> + '_ {
        self.layout.lines().flat_map(|line| {
            line.items().filter_map(|item| match item {
                PositionedLayoutItem::GlyphRun(run) if !run.run().font().data.as_ref().is_empty() => Some(run),
                _ => None,
            })
        })
    }

    /// Per glyph: (centre of its advance, mid-height between baseline and 0.35 em above it),
    /// in layout space (tests).
    #[cfg(test)]
    pub(crate) fn glyph_stems(&self) -> Vec<(f64, f64)> {
        self.runs()
            .flat_map(|r| {
                let em = r.run().font_size();
                r.positioned_glyphs().map(move |g| (f64::from(g.x + g.advance / 2.0), f64::from(g.y - 0.35 * em))).collect::<Vec<_>>()
            })
            .collect()
    }

    /// Per run: (font data id, font index, normalized coords, glyph ids) (tests).
    #[cfg(test)]
    #[allow(clippy::type_complexity)]
    pub(crate) fn run_fonts(&self) -> Vec<(u64, u32, Vec<i16>, Vec<u32>)> {
        self.runs()
            .map(|r| {
                let font = r.run().font();
                let coords = r.run().normalized_coords().iter().map(|c| c.to_bits()).collect();
                (font.data.id(), font.index, coords, r.positioned_glyphs().map(|g| g.id).collect())
            })
            .collect()
    }

    /// Glyph x positions in layout space, in visual order (tests).
    #[cfg(test)]
    pub(crate) fn glyph_xs(&self) -> Vec<f32> {
        self.runs().flat_map(|r| r.positioned_glyphs().map(|g| g.x).collect::<Vec<_>>()).collect()
    }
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
