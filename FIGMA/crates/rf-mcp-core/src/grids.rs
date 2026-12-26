//! Layout grids (wave 8) in tool input and output: square cells, columns and rows on frames.

use rf_model::{valid_grids, GridAlign, GridKind, LayoutGrid, MAX_GRID_CELL, MAX_LAYOUT_GRIDS, MIN_GRID_CELL};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use crate::{err, format_color, parse_color, round3, ToolResult};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "lowercase")]
pub enum GridKindIo {
    /// Square cells.
    Grid,
    Columns,
    Rows,
}

/// Where columns or rows sit: stretched across the frame between the margins, or `size` wide
/// against the start (left, top), the centre or the end (right, bottom).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "lowercase")]
pub enum GridAlignIo {
    Stretch,
    Start,
    Center,
    End,
}

/// One layout grid of a frame. Drawn on the canvas and snapped to; never exported.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct LayoutGridIo {
    pub kind: GridKindIo,
    /// Square grids: the cell size, 1..=10000 (default 10).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub cell: Option<f64>,
    /// "#RRGGBBAA" (default translucent red).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub color: Option<String>,
    /// Columns and rows: how many, 1..=200 (default 5); 0 = as many as fit, each `size` wide
    /// or more.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub count: Option<u32>,
    /// Columns and rows (default stretch).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub align: Option<GridAlignIo>,
    /// Columns and rows: the width (height) of each; used when align is not stretch or count is 0 (default 80).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub size: Option<f64>,
    /// Columns and rows: the margin on each side when stretched; the offset from the start
    /// or end edge otherwise (default 0; unused when centred).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub margin: Option<f64>,
    /// Columns and rows: the space between them (default 20).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub gutter: Option<f64>,
}

/// Model grids from a `layout_grids` parameter (at most `MAX_LAYOUT_GRIDS`).
pub(crate) fn grids_param(v: &Option<Vec<LayoutGridIo>>) -> ToolResult<Option<Vec<LayoutGrid>>> {
    let Some(list) = v else { return Ok(None) };
    if list.len() > MAX_LAYOUT_GRIDS {
        return err(format!("at most {MAX_LAYOUT_GRIDS} layout grids per frame, got {}", list.len()), "remove some grids");
    }
    list.iter().enumerate().map(|(i, g)| grid_from(&format!("layout_grids[{i}]"), g)).collect::<ToolResult<Vec<_>>>().map(Some)
}

fn grid_from(what: &str, io: &LayoutGridIo) -> ToolResult<LayoutGrid> {
    let kind = match io.kind {
        GridKindIo::Grid => GridKind::Cells,
        GridKindIo::Columns => GridKind::Columns,
        GridKindIo::Rows => GridKind::Rows,
    };
    let tracks = kind != GridKind::Cells;
    let wrong = if tracks {
        [("cell", io.cell.is_some())]
    } else {
        // `count` ... `gutter` belong to columns and rows.
        [("count, align, size, margin or gutter", io.count.is_some() || io.align.is_some() || io.size.is_some() || io.margin.is_some() || io.gutter.is_some())]
    };
    if let Some((f, _)) = wrong.iter().find(|(_, on)| *on) {
        return err(format!("{what}: {f} does not apply to kind {:?}", io.kind), "cell is for kind grid; count, align, size, margin and gutter for columns and rows");
    }
    let mut g = if tracks { LayoutGrid::tracks_of(kind) } else { LayoutGrid::default() };
    if let Some(c) = &io.color {
        g.color = parse_color(c)?;
    }
    g.cell = io.cell.unwrap_or(g.cell);
    if let Some(n) = io.count {
        g.count = (n > 0).then_some(n);
    }
    g.align = match io.align {
        None => g.align,
        Some(GridAlignIo::Stretch) => GridAlign::Stretch,
        Some(GridAlignIo::Start) => GridAlign::Start,
        Some(GridAlignIo::Center) => GridAlign::Center,
        Some(GridAlignIo::End) => GridAlign::End,
    };
    g.size = io.size.unwrap_or(g.size);
    g.margin = io.margin.unwrap_or(g.margin);
    g.gutter = io.gutter.unwrap_or(g.gutter);
    if !valid_grids(&[g]) {
        return err(
            format!("{what} has a value out of range"),
            format!("cell {MIN_GRID_CELL}..={MAX_GRID_CELL}; count 0..=200; size at least {MIN_GRID_CELL} (when it is used); margin, gutter and size 0..=100000; colour channels 0..=1"),
        );
    }
    Ok(g)
}

/// The grid as reported by `get_nodes` and `list_styles` (every field that applies).
pub(crate) fn grid_out(g: &LayoutGrid) -> LayoutGridIo {
    let tracks = g.kind != GridKind::Cells;
    LayoutGridIo {
        kind: match g.kind {
            GridKind::Cells => GridKindIo::Grid,
            GridKind::Columns => GridKindIo::Columns,
            GridKind::Rows => GridKindIo::Rows,
        },
        cell: (!tracks).then_some(round3(g.cell)),
        color: Some(format_color(g.color)),
        count: tracks.then_some(g.count.unwrap_or(0)),
        align: tracks.then_some(match g.align {
            GridAlign::Stretch => GridAlignIo::Stretch,
            GridAlign::Start => GridAlignIo::Start,
            GridAlign::Center => GridAlignIo::Center,
            GridAlign::End => GridAlignIo::End,
        }),
        size: tracks.then_some(round3(g.size)),
        margin: tracks.then_some(round3(g.margin)),
        gutter: tracks.then_some(round3(g.gutter)),
    }
}

pub(crate) fn grids_out(g: &[LayoutGrid]) -> Vec<LayoutGridIo> {
    g.iter().map(grid_out).collect()
}
