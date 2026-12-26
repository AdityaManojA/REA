//! Layout grids on frames (wave 8): square cells, columns and rows, several per frame. An
//! editing aid: drawn over the frame and snapped to, never exported or rendered.

use serde::{Deserialize, Deserializer, Serialize};

use crate::Color;

/// Inclusive cell-size range of a square layout grid, world units.
pub const MIN_GRID_CELL: f64 = 1.0;
pub const MAX_GRID_CELL: f64 = 10_000.0;
/// A frame has at most this many layout grids.
pub const MAX_LAYOUT_GRIDS: usize = 8;
/// Most columns or rows one grid draws.
const MAX_TRACKS: u32 = 200;
/// Margin, gutter and track size are in `0..=` this.
const MAX_LENGTH: f64 = 100_000.0;

/// What a layout grid draws.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub enum GridKind {
    /// Square cells of `cell` units from the frame's top-left corner.
    #[default]
    Cells,
    Columns,
    Rows,
}

/// Where columns or rows sit: stretched across the frame (between the margins), or of a fixed
/// `size` against the start (left, top), the centre or the end (right, bottom).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub enum GridAlign {
    #[default]
    Stretch,
    Start,
    Center,
    End,
}

fn is_zero(v: &f64) -> bool {
    *v == 0.0
}

/// One layout grid. Columns and rows: `count` tracks (`None`: as many as fit, each `size`
/// wide or more), `gutter` apart; stretched ones fill the frame less `margin` on each side,
/// the others are `size` wide and `margin` from the start or end edge (the centre ignores it).
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct LayoutGrid {
    #[serde(default, skip_serializing_if = "is_cells")]
    pub kind: GridKind,
    /// Square cells only: the cell size.
    #[serde(default, skip_serializing_if = "is_zero")]
    pub cell: f64,
    pub color: Color,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub count: Option<u32>,
    #[serde(default, skip_serializing_if = "is_stretch")]
    pub align: GridAlign,
    #[serde(default, skip_serializing_if = "is_zero")]
    pub size: f64,
    #[serde(default, skip_serializing_if = "is_zero")]
    pub margin: f64,
    #[serde(default, skip_serializing_if = "is_zero")]
    pub gutter: f64,
}

fn is_cells(k: &GridKind) -> bool {
    *k == GridKind::Cells
}

fn is_stretch(a: &GridAlign) -> bool {
    *a == GridAlign::Stretch
}

const RED: Color = Color { r: 1.0, g: 0.0, b: 0.0, a: 0.1 };

impl Default for LayoutGrid {
    /// 10-unit cells in translucent red.
    fn default() -> Self {
        LayoutGrid { kind: GridKind::Cells, cell: 10.0, color: RED, count: None, align: GridAlign::Stretch, size: 0.0, margin: 0.0, gutter: 0.0 }
    }
}

impl LayoutGrid {
    /// Five stretched columns (or rows) with a 20-unit gutter, as Figma starts them.
    pub fn tracks_of(kind: GridKind) -> Self {
        LayoutGrid { kind, cell: 0.0, count: Some(5), size: 80.0, gutter: 20.0, ..Default::default() }
    }

    pub fn is_valid(&self) -> bool {
        let c = self.color;
        if ![c.r, c.g, c.b, c.a].iter().all(|v| (0.0..=1.0).contains(v)) {
            return false;
        }
        if self.kind == GridKind::Cells {
            return (MIN_GRID_CELL..=MAX_GRID_CELL).contains(&self.cell);
        }
        let len = |v: f64| v.is_finite() && (0.0..=MAX_LENGTH).contains(&v);
        // The track size matters unless the tracks stretch to a given count.
        let sized = self.align != GridAlign::Stretch || self.count.is_none();
        len(self.size) && len(self.margin) && len(self.gutter) && (!sized || self.size >= MIN_GRID_CELL) && self.count.is_none_or(|n| (1..=MAX_TRACKS).contains(&n))
    }

    /// The (start, end) of each column or row along an axis that starts at `origin` and is
    /// `length` long, those meeting the frame; none for square cells.
    pub fn tracks(&self, origin: f64, length: f64) -> Vec<(f64, f64)> {
        if self.kind == GridKind::Cells || !length.is_finite() || length <= 0.0 {
            return Vec::new();
        }
        let (gutter, stretch) = (self.gutter, self.align == GridAlign::Stretch);
        let room = match self.align {
            GridAlign::Stretch => length - 2.0 * self.margin,
            GridAlign::Center => length,
            _ => length - self.margin,
        };
        let n = self.count.unwrap_or_else(|| (((room + gutter) / (self.size + gutter).max(1.0)).floor().max(1.0) as u32).min(MAX_TRACKS));
        let width = if stretch { (room - f64::from(n - 1) * gutter) / f64::from(n) } else { self.size };
        if width.is_nan() || width <= 0.0 {
            return Vec::new();
        }
        let total = f64::from(n) * width + f64::from(n - 1) * gutter;
        let first = origin
            + match self.align {
                GridAlign::Stretch | GridAlign::Start => self.margin,
                GridAlign::Center => (length - total) / 2.0,
                GridAlign::End => length - self.margin - total,
            };
        (0..n)
            .map(|i| first + f64::from(i) * (width + gutter))
            .map(|a| (a, a + width))
            .filter(|(a, b)| *b > origin && *a < origin + length)
            .collect()
    }
}

/// Serde for the grids of a node: a list, or the single grid older files hold; one square
/// grid is written as that single object, so files without column or row grids stay as they
/// were.
pub(crate) mod one_or_many {
    use super::*;
    use serde::Serializer;

    pub fn serialize<S: Serializer>(v: &[LayoutGrid], s: S) -> Result<S::Ok, S::Error> {
        match v {
            [g] if g.kind == GridKind::Cells => g.serialize(s),
            _ => v.serialize(s),
        }
    }

    pub fn deserialize<'de, D: Deserializer<'de>>(d: D) -> Result<Vec<LayoutGrid>, D::Error> {
        #[derive(Deserialize)]
        #[serde(untagged)]
        enum Repr {
            Many(Vec<LayoutGrid>),
            One(LayoutGrid),
        }
        Ok(match Repr::deserialize(d)? {
            Repr::Many(v) => v,
            Repr::One(g) => vec![g],
        })
    }
}

/// True when every grid is valid and there are at most `MAX_LAYOUT_GRIDS`.
pub fn valid_grids(grids: &[LayoutGrid]) -> bool {
    grids.len() <= MAX_LAYOUT_GRIDS && grids.iter().all(LayoutGrid::is_valid)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tracks_stretch_fixed_and_auto() {
        let mut g = LayoutGrid::tracks_of(GridKind::Columns);
        g.count = Some(4);
        g.margin = 10.0;
        g.gutter = 20.0;
        // 400 wide: room 380, four columns with three 20 gutters: 80 wide.
        assert_eq!(g.tracks(0.0, 400.0), vec![(10.0, 90.0), (110.0, 190.0), (210.0, 290.0), (310.0, 390.0)]);
        assert_eq!(g.tracks(100.0, 400.0)[0], (110.0, 190.0), "from the frame's origin");
        g.align = GridAlign::Start;
        g.size = 50.0;
        assert_eq!(g.tracks(0.0, 400.0)[1], (80.0, 130.0));
        g.align = GridAlign::End;
        assert_eq!(g.tracks(0.0, 400.0)[3], (340.0, 390.0));
        g.align = GridAlign::Center;
        // total 4 * 50 + 3 * 20 = 260: starts at 70.
        assert_eq!(g.tracks(0.0, 400.0)[0], (70.0, 120.0));
        g.align = GridAlign::Stretch;
        g.count = None;
        g.margin = 0.0;
        g.size = 80.0;
        // (400 + 20) / (80 + 20) = 4 columns, stretched to 85.
        let t = g.tracks(0.0, 400.0);
        assert_eq!((t.len(), t[0], t[3].1), (4, (0.0, 85.0), 400.0));
        assert!(LayoutGrid::default().tracks(0.0, 400.0).is_empty(), "square cells have no tracks");
    }

    #[test]
    fn validity_and_old_single_grid_file() {
        assert!(LayoutGrid::default().is_valid());
        assert!(LayoutGrid::tracks_of(GridKind::Rows).is_valid());
        let bad = |f: fn(&mut LayoutGrid)| {
            let mut g = LayoutGrid::tracks_of(GridKind::Columns);
            f(&mut g);
            !g.is_valid()
        };
        assert!(bad(|g| g.count = Some(0)) && bad(|g| g.count = Some(201)) && bad(|g| g.gutter = -1.0) && bad(|g| g.margin = f64::NAN));
        assert!(bad(|g| (g.align, g.size) = (GridAlign::Start, 0.0)) && bad(|g| (g.count, g.size) = (None, 0.0)));
        assert!(!LayoutGrid { cell: 0.5, ..Default::default() }.is_valid());
        assert!(!valid_grids(&[LayoutGrid::default(); MAX_LAYOUT_GRIDS + 1]));
        #[derive(Serialize, Deserialize)]
        struct Holder {
            #[serde(default, with = "one_or_many")]
            grids: Vec<LayoutGrid>,
        }
        let one = r#"{"grids":{"cell":8.0,"color":{"r":1.0,"g":0.0,"b":0.0,"a":0.1}}}"#;
        let old: Holder = serde_json::from_str(one).unwrap();
        assert_eq!(old.grids, vec![LayoutGrid { cell: 8.0, ..Default::default() }]);
        assert_eq!(serde_json::to_string(&old).unwrap(), one, "one square grid is the old object");
        let g = LayoutGrid::tracks_of(GridKind::Columns);
        for grids in [vec![g], vec![LayoutGrid::default(), g]] {
            let back: Holder = serde_json::from_str(&serde_json::to_string(&Holder { grids: grids.clone() }).unwrap()).unwrap();
            assert_eq!(back.grids, grids);
        }
    }
}
