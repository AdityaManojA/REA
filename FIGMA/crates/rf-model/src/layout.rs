//! Auto layout (wave 4, part 1): a frame that places its children in a row or a column,
//! and how each child sizes itself inside such a frame.
//!
//! Write-through: the layout pass computes positions and sizes and writes them into the
//! children's (and the frame's) real `transform` and `size`; nothing reads these settings
//! to draw. The pass runs only after an edit (never on load), in the editor's settle stage.
//!
//! Semantics (from the plan):
//! - Children are placed in `children` order (the back-most child first), skipping hidden
//!   children and children with `LayoutItem::absolute` (those keep their constraints).
//! - A rotated child is placed by its bounding box and treated as `Fixed`; groups are opaque
//!   (sized by their contents).
//! - `Hug` on the frame fits its content plus padding; `Fill` on a child shares the free
//!   space of the primary axis equally (clamped by min/max, iteratively), and on the cross
//!   axis stretches to the frame's inner size. `Fill` without an auto-layout parent acts as
//!   `Fixed`; `Hug` on a node that is not an auto-layout frame or a text is ignored.
//! - Text: `Hug` = auto width and height; `Fill` width with hug height = auto height
//!   (re-measured).
//! - Wrap is horizontal only, greedy; under wrap `Fill` on the primary axis acts as `Hug`.

use serde::{Deserialize, Serialize};

/// Gaps, padding and min/max sizes lie in 0..=this (world units).
pub const MAX_LAYOUT_LENGTH: f64 = 100_000.0;

/// The primary axis of an auto-layout frame.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
pub enum LayoutDirection {
    /// A row, left to right.
    #[default]
    Horizontal,
    /// A column, top to bottom.
    Vertical,
}

/// Placement along the primary axis.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
pub enum MainAlign {
    #[default]
    Start,
    Center,
    End,
    /// Equal gaps between the children, first and last at the padding (the gap is unused).
    SpaceBetween,
}

/// Placement across the primary axis.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
pub enum CrossAlign {
    #[default]
    Start,
    Center,
    End,
}

fn length_ok(v: f64) -> bool {
    v.is_finite() && (0.0..=MAX_LAYOUT_LENGTH).contains(&v)
}

/// A frame's auto layout. Only frames have one (`Node::layout`).
#[derive(Debug, Clone, Copy, PartialEq, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct AutoLayout {
    pub direction: LayoutDirection,
    /// Horizontal layouts only: children flow onto further rows when the row is full.
    pub wrap: bool,
    /// Space between neighbouring children along the primary axis.
    pub gap: f64,
    /// Space between rows when wrapping.
    pub cross_gap: f64,
    /// Inner space: left, top, right, bottom.
    pub padding: [f64; 4],
    pub main_align: MainAlign,
    pub cross_align: CrossAlign,
}

impl AutoLayout {
    /// Gap, cross gap and padding finite and within 0..=`MAX_LAYOUT_LENGTH`.
    pub fn is_valid(&self) -> bool {
        length_ok(self.gap) && length_ok(self.cross_gap) && self.padding.iter().all(|p| length_ok(*p))
    }
}

/// How a node sizes one axis inside (or as) an auto-layout frame.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
pub enum SizeMode {
    /// Keeps its own size.
    #[default]
    Fixed,
    /// Fits its content (an auto-layout frame or a text).
    Hug,
    /// Takes a share of the parent's free space (needs an auto-layout parent).
    Fill,
}

/// A node's settings as an auto-layout child (and, for an auto-layout frame, its own
/// hug/fixed sizing). Every node has one; the default (fixed, in flow, no limits) is not
/// written to files.
#[derive(Debug, Clone, Copy, PartialEq, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct LayoutItem {
    #[serde(skip_serializing_if = "is_fixed")]
    pub size_h: SizeMode,
    #[serde(skip_serializing_if = "is_fixed")]
    pub size_v: SizeMode,
    /// Ignored by the parent's auto layout: positioned freely, following its constraints.
    #[serde(skip_serializing_if = "crate::structure::is_false")]
    pub absolute: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub min_w: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub max_w: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub min_h: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub max_h: Option<f64>,
}

fn is_fixed(m: &SizeMode) -> bool {
    *m == SizeMode::Fixed
}

impl LayoutItem {
    /// Fixed on both axes, in flow, no limits: what files omit.
    pub fn is_default(&self) -> bool {
        *self == LayoutItem::default()
    }

    /// Every limit finite and within 0..=`MAX_LAYOUT_LENGTH`, and each min at most its max.
    pub fn is_valid(&self) -> bool {
        let ok = |v: Option<f64>| v.is_none_or(length_ok);
        let ordered = |lo: Option<f64>, hi: Option<f64>| match (lo, hi) {
            (Some(lo), Some(hi)) => lo <= hi,
            _ => true,
        };
        [self.min_w, self.max_w, self.min_h, self.max_h].into_iter().all(ok)
            && ordered(self.min_w, self.max_w)
            && ordered(self.min_h, self.max_h)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn defaults_validity_and_round_trip() {
        assert!(AutoLayout::default().is_valid());
        assert!(!AutoLayout { gap: -1.0, ..Default::default() }.is_valid());
        assert!(!AutoLayout { padding: [0.0, f64::NAN, 0.0, 0.0], ..Default::default() }.is_valid());
        assert!(!AutoLayout { cross_gap: MAX_LAYOUT_LENGTH + 1.0, ..Default::default() }.is_valid());
        let item = LayoutItem::default();
        assert!(item.is_default() && item.is_valid());
        assert_eq!(serde_json::to_string(&item).unwrap(), "{}");
        assert!(!LayoutItem { min_w: Some(10.0), max_w: Some(5.0), ..item }.is_valid());
        assert!(!LayoutItem { min_h: Some(-1.0), ..item }.is_valid());
        let full = LayoutItem { size_h: SizeMode::Fill, size_v: SizeMode::Hug, absolute: true, min_w: Some(1.0), max_w: Some(2.0), min_h: None, max_h: Some(3.0) };
        assert!(full.is_valid());
        let back: LayoutItem = serde_json::from_str(&serde_json::to_string(&full).unwrap()).unwrap();
        assert_eq!(back, full);
        let l = AutoLayout { direction: LayoutDirection::Vertical, wrap: true, gap: 8.0, cross_gap: 4.0, padding: [1.0, 2.0, 3.0, 4.0], main_align: MainAlign::SpaceBetween, cross_align: CrossAlign::End };
        let back: AutoLayout = serde_json::from_str(&serde_json::to_string(&l).unwrap()).unwrap();
        assert_eq!(back, l);
        assert_eq!(serde_json::from_str::<AutoLayout>("{}").unwrap(), AutoLayout::default());
    }
}
