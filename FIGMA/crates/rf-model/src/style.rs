//! Shared styles (wave 4, part 2): named paint, text and effect values kept on the document
//! and referenced by nodes.
//!
//! Write-through: applying a style copies its value into the node's own fields (`fills`,
//! `strokes`, `TextProps`, `effects`); `Node::style_refs` only remembers the link. Editing a
//! style rewrites every node that uses it (on every page) in the same undo step. Editing a
//! linked property by hand detaches that reference (settle stage 2); editing part of a text's
//! runs does not detach its text style. Deleting a style keeps the values and clears the
//! references. A `/` in a name groups styles in the UI ("Brand/Primary").

use serde::{Deserialize, Serialize};

use std::collections::BTreeMap;

use crate::{valid_effects, valid_grids, Color, Effect, LayoutGrid, LineHeight, NodeId, Paint, VariableId, RunStyle, TextCase, TextProps, MAX_PAINTS, MAX_SPACING};

/// A document holds at most this many styles.
pub const MAX_STYLES: usize = 1000;
/// Style names are 1..=this many chars.
pub const MAX_STYLE_NAME_CHARS: usize = 200;

/// Id of a style; allocated from the document's id counter (`Document::alloc_id`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(transparent)]
pub struct StyleId(pub NodeId);

/// What a style holds, without its value.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum StyleKind {
    Paint,
    Text,
    Effect,
    /// The layout grids of a frame.
    Grid,
}

/// A text style: the character style of `RunStyle` (without `fill`, which belongs to paint
/// styles) plus the paragraph settings a text style carries. `None` leaves that property of
/// the text as it is. Applying it sets the text's own values and drops the runs' overrides of
/// the properties it sets.
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct TextStyleValue {
    /// Family, weight, italic, size, underline, strikethrough, letter spacing.
    pub chars: RunStyle,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub line_height: Option<LineHeight>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub paragraph_spacing: Option<f32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub case: Option<TextCase>,
}

impl TextStyleValue {
    /// Every property of `p`'s own (node-level) style.
    pub fn from_text(p: &TextProps) -> Self {
        TextStyleValue {
            chars: RunStyle {
                family: Some(p.family.clone()),
                weight: Some(p.weight),
                italic: Some(p.italic),
                font_size: Some(p.font_size),
                fill: None,
                underline: Some(p.underline),
                strikethrough: Some(p.strikethrough),
                letter_spacing: Some(p.letter_spacing),
            },
            line_height: Some(p.line_height),
            paragraph_spacing: Some(p.paragraph_spacing),
            case: Some(p.case),
        }
    }

    /// The values within the limits `TextProps::is_valid` applies; no fill.
    pub fn is_valid(&self) -> bool {
        self.chars.is_valid()
            && self.chars.fill.is_none()
            && self.line_height.is_none_or(LineHeight::is_valid)
            && self.paragraph_spacing.is_none_or(|v| v.is_finite() && (0.0..=MAX_SPACING).contains(&v))
    }
}

/// A style's value.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub enum StyleValue {
    /// A list of paints, used as fills or as stroke paints (bottom to top).
    Paint(Vec<Paint>),
    Text(TextStyleValue),
    Effect(Vec<Effect>),
    /// A frame's layout grids.
    Grid(Vec<LayoutGrid>),
}

impl StyleValue {
    pub fn kind(&self) -> StyleKind {
        match self {
            StyleValue::Paint(_) => StyleKind::Paint,
            StyleValue::Text(_) => StyleKind::Text,
            StyleValue::Effect(_) => StyleKind::Effect,
            StyleValue::Grid(_) => StyleKind::Grid,
        }
    }

    /// Passes the checks node values of the same kind pass: at most `MAX_PAINTS` valid
    /// paints, a valid text style, valid effects, valid grids.
    pub fn is_valid(&self) -> bool {
        match self {
            StyleValue::Paint(p) => p.len() <= MAX_PAINTS && p.iter().all(Paint::is_valid),
            StyleValue::Text(t) => t.is_valid(),
            StyleValue::Effect(e) => valid_effects(e),
            StyleValue::Grid(g) => valid_grids(g),
        }
    }

    /// The colour of solid paint (paint style) or shadow (effect style) `i`, when it has one.
    pub fn color_at(&self, i: usize) -> Option<Color> {
        match self {
            StyleValue::Paint(p) => match p.get(i) {
                Some(Paint::Solid(c)) => Some(*c),
                _ => None,
            },
            StyleValue::Effect(e) => match e.get(i) {
                Some(Effect::DropShadow { color, .. } | Effect::InnerShadow { color, .. }) => Some(*color),
                _ => None,
            },
            StyleValue::Text(_) | StyleValue::Grid(_) => None,
        }
    }

    /// Sets the colour `color_at(i)` reads; false when there is none.
    pub fn set_bound_color(&mut self, i: usize, c: Color) -> bool {
        match self {
            StyleValue::Paint(p) => match p.get_mut(i) {
                Some(Paint::Solid(x)) => {
                    *x = c;
                    true
                }
                _ => false,
            },
            StyleValue::Effect(e) => match e.get_mut(i) {
                Some(Effect::DropShadow { color, .. } | Effect::InnerShadow { color, .. }) => {
                    *color = c;
                    true
                }
                _ => false,
            },
            StyleValue::Text(_) | StyleValue::Grid(_) => false,
        }
    }
}

/// A named style on the document.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Style {
    pub id: StyleId,
    pub name: String,
    pub value: StyleValue,
    /// Colours bound to colour variables: paint or effect index to variable. The value holds
    /// the colours in the variables' first modes; layers using the style get them in their
    /// own mode. Written as pairs, only when used.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty", with = "crate::pairs")]
    pub bindings: BTreeMap<usize, VariableId>,
}

impl Style {
    /// A name of 1..=`MAX_STYLE_NAME_CHARS` chars and a valid value.
    pub fn is_valid(&self) -> bool {
        let n = self.name.chars().count();
        (1..=MAX_STYLE_NAME_CHARS).contains(&n) && self.value.is_valid() && self.bindings.keys().all(|i| self.value.color_at(*i).is_some())
    }
}

/// The styles a node's properties are linked to. `fill` and `stroke` refer to paint styles
/// (the stroke style sets the paints of the node's strokes, keeping their widths and
/// options), `text` to a text style (text nodes only), `effect` to an effect style, `grid` to a
/// layout grid style (frames only).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct StyleRefs {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub fill: Option<StyleId>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub stroke: Option<StyleId>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub text: Option<StyleId>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub effect: Option<StyleId>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub grid: Option<StyleId>,
}

impl StyleRefs {
    /// No reference at all: what files omit.
    pub fn is_empty(&self) -> bool {
        *self == StyleRefs::default()
    }

    /// Each reference with the kind of style it must point to.
    pub fn iter(&self) -> impl Iterator<Item = (StyleId, StyleKind)> {
        [(self.fill, StyleKind::Paint), (self.stroke, StyleKind::Paint), (self.text, StyleKind::Text), (self.effect, StyleKind::Effect), (self.grid, StyleKind::Grid)]
            .into_iter()
            .filter_map(|(id, k)| id.map(|id| (id, k)))
    }

    /// Replaces each reference with `f(reference)`; `None` drops it.
    pub fn retain_map(&mut self, mut f: impl FnMut(StyleId) -> Option<StyleId>) {
        for slot in [&mut self.fill, &mut self.stroke, &mut self.text, &mut self.effect, &mut self.grid] {
            *slot = slot.and_then(&mut f);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Color, EffectKind};

    fn sid(seq: u32) -> StyleId {
        StyleId(NodeId { session: 1, seq })
    }

    #[test]
    fn values_validity_kinds_and_round_trip() {
        let red = Paint::Solid(Color { r: 1.0, g: 0.0, b: 0.0, a: 1.0 });
        let styles = [
            Style { id: sid(5), name: "Brand/Red".into(), value: StyleValue::Paint(vec![red.clone()]), bindings: Default::default() },
            Style { id: sid(6), name: "Body".into(), value: StyleValue::Text(TextStyleValue::from_text(&TextProps::new("x", 14.0))), bindings: Default::default() },
            Style { id: sid(7), name: "Shadow".into(), value: StyleValue::Effect(vec![Effect::new(EffectKind::DropShadow)]), bindings: Default::default() },
            Style { id: sid(8), name: "Layout/Cols".into(), value: StyleValue::Grid(vec![LayoutGrid::tracks_of(crate::GridKind::Columns)]), bindings: Default::default() },
        ];
        for s in &styles {
            assert!(s.is_valid(), "{s:?}");
            let back: Style = serde_json::from_str(&serde_json::to_string(s).unwrap()).unwrap();
            assert_eq!(&back, s);
        }
        assert_eq!(styles.iter().map(|s| s.value.kind()).collect::<Vec<_>>(), [StyleKind::Paint, StyleKind::Text, StyleKind::Effect, StyleKind::Grid]);
        assert!(!Style { name: String::new(), ..styles[0].clone() }.is_valid());
        assert!(!Style { name: "x".repeat(MAX_STYLE_NAME_CHARS + 1), ..styles[0].clone() }.is_valid());
        assert!(!StyleValue::Paint(vec![red; MAX_PAINTS + 1]).is_valid());
        assert!(!StyleValue::Grid(vec![LayoutGrid { cell: 0.0, ..Default::default() }]).is_valid());
        let mut t = TextStyleValue::default();
        assert!(t.is_valid());
        t.chars.fill = Some(Color { r: 0.0, g: 0.0, b: 0.0, a: 1.0 });
        assert!(!t.is_valid(), "colour belongs to paint styles");
        assert!(!TextStyleValue { paragraph_spacing: Some(-1.0), ..Default::default() }.is_valid());
        assert!(!TextStyleValue { line_height: Some(LineHeight::Px(0.0)), ..Default::default() }.is_valid());
        // The id is written as the node id it wraps.
        assert_eq!(serde_json::to_string(&sid(5)).unwrap(), r#"{"session":1,"seq":5}"#);
    }

    #[test]
    fn refs_default_iterate_and_remap() {
        let mut r = StyleRefs::default();
        assert!(r.is_empty());
        assert_eq!(serde_json::to_string(&r).unwrap(), "{}");
        r.fill = Some(sid(1));
        r.text = Some(sid(2));
        assert_eq!(r.iter().collect::<Vec<_>>(), [(sid(1), StyleKind::Paint), (sid(2), StyleKind::Text)]);
        r.retain_map(|id| (id != sid(1)).then_some(sid(9)));
        assert_eq!(r, StyleRefs { text: Some(sid(9)), ..Default::default() });
    }
}
