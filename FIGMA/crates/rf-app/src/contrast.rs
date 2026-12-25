//! WCAG 2 contrast of a text layer against what is behind it, worked out from the document:
//! the fills under the centre of the text, composited over the page background. A gradient
//! behind counts with its least favourable stop; an image cannot be judged. Blend modes,
//! effects and strokes are not taken into account.

use kurbo::Point;
use rf_model::{Color, Document, NodeId, NodeProps, Paint};
use rf_scene::{draw_order_in, fill_covers, page_of, world_transform};

use crate::colour_space::to_linear;

fn luminance(c: Color) -> f32 {
    0.2126 * to_linear(c.r) + 0.7152 * to_linear(c.g) + 0.0722 * to_linear(c.b)
}

/// The contrast ratio of two opaque colours, 1 to 21.
pub fn ratio(a: Color, b: Color) -> f32 {
    let (a, b) = (luminance(a), luminance(b));
    (a.max(b) + 0.05) / (a.min(b) + 0.05)
}

/// `top` at `alpha` over the opaque colour `under`.
fn over(top: Color, alpha: f32, under: Color) -> Color {
    let a = (top.a * alpha).clamp(0.0, 1.0);
    let mix = |t: f32, u: f32| t * a + u * (1.0 - a);
    Color { r: mix(top.r, under.r), g: mix(top.g, under.g), b: mix(top.b, under.b), a: 1.0 }
}

/// The colours a paint can show at some point of it; empty for an image.
fn paint_colours(paint: &Paint) -> (Vec<Color>, f32) {
    match paint {
        Paint::Styled { paint, opacity, .. } => {
            let (colours, o) = paint_colours(paint);
            (colours, o * opacity)
        }
        Paint::Solid(c) => (vec![*c], 1.0),
        Paint::LinearGradient(g) | Paint::RadialGradient(g) | Paint::AngularGradient(g) => (g.stops.iter().map(|s| s.color).collect(), 1.0),
        Paint::Image(_) => (Vec::new(), 1.0),
    }
}

/// The darkest and the lightest colour that may be behind `point` under layer `text`;
/// `None` over an image.
fn behind(doc: &Document, page: NodeId, text: NodeId, point: Point) -> Option<[Color; 2]> {
    let background = doc.get(page)?.page_background();
    let mut under = Some([background; 2]);
    for id in draw_order_in(doc, page).into_iter().take_while(|id| *id != text) {
        let Some(n) = doc.get(id) else { continue };
        if n.is_mask || n.fills.is_empty() || !fill_covers(doc, id, point) {
            continue;
        }
        for paint in n.fills.iter().filter(|p| p.visible()) {
            let (colours, opacity) = paint_colours(paint);
            let alpha = opacity * n.opacity;
            if colours.is_empty() {
                under = None;
                continue;
            }
            // An opaque paint hides whatever was below, known or not.
            let hides = colours.iter().all(|c| c.a * alpha >= 1.0);
            let Some(below) = under.or_else(|| hides.then_some([background; 2])) else { continue };
            let mixed: Vec<Color> = colours.iter().flat_map(|c| below.map(|b| over(*c, alpha, b))).collect();
            let lum = |a: &&Color, b: &&Color| luminance(**a).total_cmp(&luminance(**b));
            under = Some([*mixed.iter().min_by(lum)?, *mixed.iter().max_by(lum)?]);
        }
    }
    under
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Check {
    /// The worst ratio over the text's colours.
    pub ratio: f32,
    /// Every part of the text is large by WCAG's measure (24 px, or 18.66 px bold).
    pub large: bool,
}

impl Check {
    pub fn aa(self) -> bool {
        self.ratio >= if self.large { 3.0 } else { 4.5 }
    }

    pub fn aaa(self) -> bool {
        self.ratio >= if self.large { 4.5 } else { 7.0 }
    }
}

/// The contrast of text layer `id`; `None` when it is not a text layer or its colour or
/// what is behind it cannot be told (an image, a gradient on the text, no fill).
pub fn of_text(doc: &Document, id: NodeId) -> Option<Check> {
    let n = doc.get(id)?;
    let NodeProps::Text(t) = &n.props else { return None };
    let centre = world_transform(doc, id)? * Point::new(n.size.width / 2.0, n.size.height / 2.0);
    let under = behind(doc, page_of(doc, id)?, id, centre)?;
    // The layer's own colour: its front-most visible fill.
    let own = n.fills.iter().rev().find(|p| p.visible()).and_then(|p| match p.base() {
        Paint::Solid(c) => Some((*c, paint_colours(p).1)),
        _ => None,
    });
    let mut colours: Vec<(Color, f32)> = Vec::new();
    let mut large = true;
    let is_large = |size: f64, weight: u16| size >= 24.0 || size >= 18.66 && weight >= 700;
    // Characters not covered by a run keep the layer's size, weight and colour.
    let covered: usize = t.runs.iter().map(|r| r.end.saturating_sub(r.start)).sum();
    if t.runs.is_empty() || covered < t.content.len() {
        colours.push(own?);
        large &= is_large(t.font_size, t.weight);
    }
    for run in &t.runs {
        colours.push(run.style.fill.map(|c| (c, 1.0)).or(own)?);
        large &= is_large(run.style.font_size.unwrap_or(t.font_size), run.style.weight.unwrap_or(t.weight));
    }
    let worst = colours
        .iter()
        .map(|(c, alpha)| {
            let [dark, light] = under;
            let shown = |b| over(*c, alpha * n.opacity, b);
            // A text colour between the two extremes can match the background somewhere.
            let l = luminance(shown(dark));
            if luminance(dark) < l && l < luminance(light) && dark != light {
                return 1.0;
            }
            ratio(shown(dark), dark).min(ratio(shown(light), light))
        })
        .fold(f32::INFINITY, f32::min);
    worst.is_finite().then_some(Check { ratio: worst, large })
}

#[cfg(test)]
mod tests {
    use super::*;
    use kurbo::{Affine, Size};
    use rf_model::{Gradient, GradientStop, NewNode, NodeKind, TextProps};

    const WHITE: Color = Color { r: 1.0, g: 1.0, b: 1.0, a: 1.0 };
    const BLACK: Color = Color { r: 0.0, g: 0.0, b: 0.0, a: 1.0 };

    fn grey(v: u8) -> Color {
        let v = f32::from(v) / 255.0;
        Color { r: v, g: v, b: v, a: 1.0 }
    }

    /// A frame with fill `behind` holding a black (or `ink`) text of `size`.
    fn page(behind: Vec<Paint>, ink: Color, size: f64) -> (Document, NodeId) {
        let mut doc = Document::new(1);
        let root = doc.first_page();
        let mut frame = NewNode::new(NodeKind::Frame, "f", Size::new(200.0, 100.0));
        frame.fills = behind;
        let frame = doc.insert(root, 0, frame).unwrap();
        let mut text = NewNode::new(NodeKind::Text, "t", Size::new(50.0, 20.0));
        text.transform = Affine::translate((10.0, 10.0));
        text.fills = vec![Paint::Solid(ink)];
        text.props = NodeProps::Text(TextProps::new("Hi", size));
        let text = doc.insert(frame, 0, text).unwrap();
        (doc, text)
    }

    #[test]
    fn wcag_ratios_and_levels() {
        assert!((ratio(BLACK, WHITE) - 21.0).abs() < 0.01);
        // #767676 on white is the lightest AA grey.
        assert!((ratio(grey(0x76), WHITE) - 4.54).abs() < 0.02);
        let (doc, t) = page(vec![Paint::Solid(WHITE)], grey(0x76), 14.0);
        let c = of_text(&doc, t).unwrap();
        assert!(c.aa() && !c.aaa() && !c.large);
        let (doc, t) = page(vec![Paint::Solid(WHITE)], grey(0x90), 30.0);
        let c = of_text(&doc, t).unwrap();
        assert!(c.large && c.aa() && !c.aaa(), "{c:?}");
    }

    #[test]
    fn what_is_behind_is_composited_and_gradients_count_their_worst_stop() {
        // Half-transparent black over the frame's white is a mid grey.
        let half = Paint::Solid(Color { a: 0.5, ..BLACK });
        let (doc, t) = page(vec![Paint::Solid(WHITE), half], WHITE, 14.0);
        assert!((of_text(&doc, t).unwrap().ratio - ratio(WHITE, grey(128))).abs() < 0.1);
        let stops = vec![GradientStop { offset: 0.0, color: WHITE }, GradientStop { offset: 1.0, color: grey(0x40) }];
        let gradient = Paint::LinearGradient(Gradient { stops, start: Point::ZERO, end: Point::new(1.0, 0.0) });
        let (doc, t) = page(vec![gradient], BLACK, 14.0);
        assert!((of_text(&doc, t).unwrap().ratio - ratio(BLACK, grey(0x40))).abs() < 0.01);
        assert_eq!(of_text(&doc, doc.get(t).unwrap().parent.unwrap()), None, "not a text layer");
    }
}
