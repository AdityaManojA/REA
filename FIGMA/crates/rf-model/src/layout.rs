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
//! - Wrap is greedy, in either direction (rows for a horizontal layout, columns for a
//!   vertical one); under wrap `Fill` on the primary axis acts as `Hug`.
//! - Baseline alignment (horizontal layouts): texts line up their first baselines, other
//!   children their bottom edges (an auto-layout frame: its first child's baseline).
//! - Strokes in layout: children take the room of their strokes' outer parts too.
//! - Grid (wave 8): `columns` × `rows` tracks, each fixed, hug (its largest one-track child)
//!   or a share (`fr`) of the room left; `gap` between columns, `cross_gap` between rows.
//!   Children go in their `LayoutItem::cell`, else in the next free cell row by row (more
//!   rows, which hug, are added as needed). A child aligns in its cell by `main_align`
//!   (across) and `cross_align` (down); `Fill` stretches it over its cell. Children that
//!   span several tracks do not size hugging tracks.

use serde::{Deserialize, Serialize};

/// Gaps, padding and min/max sizes lie in 0..=this (world units).
pub const MAX_LAYOUT_LENGTH: f64 = 100_000.0;

/// Grids have at most this many columns and rows; cells and spans lie within them.
pub const MAX_GRID_TRACKS: u16 = 100;

/// `fr` weights of grid tracks lie in (0, this].
pub const MAX_FR: f64 = 1_000.0;

/// The primary axis of an auto-layout frame.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
pub enum LayoutDirection {
    /// A row, left to right.
    #[default]
    Horizontal,
    /// A column, top to bottom.
    Vertical,
    /// A grid of `AutoLayout::columns` and `rows`.
    Grid,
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
    /// Horizontal layouts: first text baselines line up (else as `Start`).
    Baseline,
}

/// The size of one grid column or row.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub enum Track {
    /// This many world units.
    Fixed(f64),
    /// The largest child that sits in this track alone.
    Hug,
    /// This share of the room the other tracks leave (as `Hug` when the frame hugs).
    Fr(f64),
}

impl Track {
    /// A number (fixed), `hug` or `<n>fr`, as `label` writes it; `None` for anything else.
    pub fn parse(text: &str) -> Option<Track> {
        let t = text.trim().to_ascii_lowercase();
        if t == "hug" {
            return Some(Track::Hug);
        }
        match t.strip_suffix("fr") {
            Some(f) => f.trim().parse().ok().map(Track::Fr),
            None => t.parse().ok().map(Track::Fixed),
        }
    }

    /// `100`, `hug` or `1fr`.
    pub fn label(&self) -> String {
        let n = |v: f64| format!("{}", (v * 1000.0).round() / 1000.0);
        match *self {
            Track::Fixed(v) => n(v),
            Track::Hug => "hug".into(),
            Track::Fr(f) => format!("{}fr", n(f)),
        }
    }

    pub fn is_valid(&self) -> bool {
        match *self {
            Track::Fixed(v) => length_ok(v),
            Track::Hug => true,
            Track::Fr(f) => f.is_finite() && f > 0.0 && f <= MAX_FR,
        }
    }
}

/// Where a child sits in a grid: column and row from 0, spanning `column_span` × `row_span`
/// tracks (at least 1).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct GridCell {
    pub column: u16,
    pub row: u16,
    #[serde(default = "one")]
    pub column_span: u16,
    #[serde(default = "one")]
    pub row_span: u16,
}

fn one() -> u16 {
    1
}

impl GridCell {
    /// A one-track cell.
    pub fn at(column: u16, row: u16) -> Self {
        GridCell { column, row, column_span: 1, row_span: 1 }
    }

    /// Spans at least 1 and the whole cell within `MAX_GRID_TRACKS`.
    pub fn is_valid(&self) -> bool {
        let fits = |at: u16, span: u16| span >= 1 && u32::from(at) + u32::from(span) <= u32::from(MAX_GRID_TRACKS);
        fits(self.column, self.column_span) && fits(self.row, self.row_span)
    }
}

fn length_ok(v: f64) -> bool {
    v.is_finite() && (0.0..=MAX_LAYOUT_LENGTH).contains(&v)
}

/// A frame's auto layout. Only frames have one (`Node::layout`).
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct AutoLayout {
    pub direction: LayoutDirection,
    /// Children flow onto further rows (columns in a vertical layout) when one is full.
    pub wrap: bool,
    /// Space between neighbouring children along the primary axis.
    pub gap: f64,
    /// Space between rows (columns in a vertical layout) when wrapping; between rows in a grid.
    pub cross_gap: f64,
    /// Inner space: left, top, right, bottom.
    pub padding: [f64; 4],
    pub main_align: MainAlign,
    pub cross_align: CrossAlign,
    /// Children's strokes take room in the layout (the parts outside their boxes).
    #[serde(skip_serializing_if = "crate::structure::is_false")]
    pub strokes_in_layout: bool,
    /// Grid only: the columns, left to right (none: one hugging column).
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub columns: Vec<Track>,
    /// Grid only: the rows, top to bottom (more hugging rows are added as needed).
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub rows: Vec<Track>,
}

impl AutoLayout {
    /// Gap, cross gap and padding finite and within 0..=`MAX_LAYOUT_LENGTH`; at most
    /// `MAX_GRID_TRACKS` valid columns and rows.
    pub fn is_valid(&self) -> bool {
        let tracks = |t: &[Track]| t.len() <= usize::from(MAX_GRID_TRACKS) && t.iter().all(Track::is_valid);
        length_ok(self.gap) && length_ok(self.cross_gap) && self.padding.iter().all(|p| length_ok(*p)) && tracks(&self.columns) && tracks(&self.rows)
    }

    /// A horizontal or vertical layout that wraps (grids place by cells instead).
    pub fn wraps(&self) -> bool {
        self.wrap && self.direction != LayoutDirection::Grid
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
    /// In a grid: the cell (else the next free one).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub cell: Option<GridCell>,
}

fn is_fixed(m: &SizeMode) -> bool {
    *m == SizeMode::Fixed
}

impl LayoutItem {
    /// Fixed on both axes, in flow, no limits: what files omit.
    pub fn is_default(&self) -> bool {
        *self == LayoutItem::default()
    }

    /// Every limit finite and within 0..=`MAX_LAYOUT_LENGTH`, each min at most its max, and
    /// a valid cell.
    pub fn is_valid(&self) -> bool {
        let ok = |v: Option<f64>| v.is_none_or(length_ok);
        let ordered = |lo: Option<f64>, hi: Option<f64>| match (lo, hi) {
            (Some(lo), Some(hi)) => lo <= hi,
            _ => true,
        };
        [self.min_w, self.max_w, self.min_h, self.max_h].into_iter().all(ok)
            && self.cell.is_none_or(|c| c.is_valid())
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
        let full = LayoutItem { size_h: SizeMode::Fill, size_v: SizeMode::Hug, absolute: true, min_w: Some(1.0), max_w: Some(2.0), min_h: None, max_h: Some(3.0), cell: Some(GridCell::at(1, 2)) };
        assert!(full.is_valid());
        let back: LayoutItem = serde_json::from_str(&serde_json::to_string(&full).unwrap()).unwrap();
        assert_eq!(back, full);
        let l = AutoLayout { direction: LayoutDirection::Vertical, wrap: true, gap: 8.0, cross_gap: 4.0, padding: [1.0, 2.0, 3.0, 4.0], main_align: MainAlign::SpaceBetween, cross_align: CrossAlign::End, ..Default::default() };
        let back: AutoLayout = serde_json::from_str(&serde_json::to_string(&l).unwrap()).unwrap();
        assert_eq!(back, l);
        assert_eq!(serde_json::from_str::<AutoLayout>("{}").unwrap(), AutoLayout::default());
    }

    #[test]
    fn grids_strokes_and_baseline_round_trip_and_old_layouts_still_load() {
        let old = r#"{"direction":"Horizontal","wrap":false,"gap":4.0,"cross_gap":0.0,"padding":[0.0,0.0,0.0,0.0],"main_align":"Start","cross_align":"Center"}"#;
        let l: AutoLayout = serde_json::from_str(old).unwrap();
        assert_eq!(serde_json::to_string(&l).unwrap(), old, "new fields are not written when unused");
        let g = AutoLayout {
            direction: LayoutDirection::Grid,
            cross_align: CrossAlign::Baseline,
            strokes_in_layout: true,
            columns: vec![Track::Fixed(40.0), Track::Hug, Track::Fr(2.0)],
            rows: vec![Track::Fr(1.0)],
            ..Default::default()
        };
        assert!(g.is_valid() && !g.wraps());
        let back: AutoLayout = serde_json::from_str(&serde_json::to_string(&g).unwrap()).unwrap();
        assert_eq!(back, g);
        assert!(!AutoLayout { columns: vec![Track::Fr(0.0)], ..Default::default() }.is_valid());
        assert!(!AutoLayout { rows: vec![Track::Fixed(-1.0)], ..Default::default() }.is_valid());
        assert!(!AutoLayout { columns: vec![Track::Hug; 101], ..Default::default() }.is_valid());
        for t in [Track::Fixed(12.5), Track::Hug, Track::Fr(2.0)] {
            assert_eq!(Track::parse(&t.label()), Some(t));
        }
        assert_eq!(Track::parse(" 1.5 FR "), Some(Track::Fr(1.5)));
        assert_eq!(Track::parse("auto"), None);
        let cell: GridCell = serde_json::from_str(r#"{"column":1,"row":0}"#).unwrap();
        assert_eq!(cell, GridCell::at(1, 0), "spans default to 1");
        assert!(!GridCell { column_span: 0, ..cell }.is_valid());
        assert!(!GridCell { row: 99, row_span: 2, ..cell }.is_valid());
        assert!(!LayoutItem { cell: Some(GridCell { column_span: 0, ..cell }), ..Default::default() }.is_valid());
    }
}
