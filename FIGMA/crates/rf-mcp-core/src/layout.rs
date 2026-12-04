//! Auto layout over MCP (wave 4, part 1; wraps either way, baseline alignment, strokes in
//! layout and grids in wave 8): the `layout` and `item` fields of `create`,
//! `update` and `get_nodes` (no tools of its own). `layout` is a frame's auto layout;
//! `item` is how a node sizes itself inside an auto-layout frame (and an auto-layout frame's
//! own hug or fixed sides). Children are placed by the editor's layout pass in the same undo
//! step.

use rf_editor::Editor;
use rf_model::{AutoLayout, CrossAlign, GridCell, LayoutDirection, MainAlign, NodeId, NodeKind, NodeProps, SizeMode, Track, MAX_FR, MAX_GRID_TRACKS, MAX_LAYOUT_LENGTH};
use schemars::JsonSchema;
use serde::{Deserialize, Deserializer, Serialize};
use serde_json::Value;

use crate::dispatch::{Mode, ToolOutput, ToolSpec};
use crate::{check_range, err, round3, Ctx, ToolResult};

/// No tools of its own: the fields live on create, update and get_nodes.
pub(crate) fn tools(_mode: Mode) -> Vec<ToolSpec> {
    Vec::new()
}

/// Runs tool `name` when it is one of `tools`; otherwise hands `args` back.
pub(crate) fn call(_ctx: &mut Ctx<'_>, _name: &str, args: Value) -> Result<ToolOutput, Value> {
    Err(args)
}

/// `Some(None)` for an explicit `null`, `None` when the field is absent.
fn nullable<'de, D: Deserializer<'de>, T: Deserialize<'de>>(d: D) -> Result<Option<Option<T>>, D::Error> {
    Option::<T>::deserialize(d).map(Some)
}

/// The primary axis: a row (left to right) or a column (top to bottom); or a grid of
/// `columns` × `rows`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum DirectionIo {
    Horizontal,
    Vertical,
    Grid,
}

/// Placement along the primary axis; space_between spreads the children (first and last at
/// the padding; gap unused).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum MainAlignIo {
    Start,
    Center,
    End,
    SpaceBetween,
}

/// Placement across the primary axis; baseline (rows only) lines up the first text
/// baselines. In a grid: main_align places children across their cells, cross_align down.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum CrossAlignIo {
    Start,
    Center,
    End,
    Baseline,
}

/// A grid column or row: a number (fixed, in units), "hug" (its largest one-track child) or
/// "<n>fr" (a share of the room left, e.g. "1fr").
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(untagged)]
pub enum TrackIo {
    Fixed(f64),
    Text(String),
}

/// A child's grid cell: column and row from 0, spans from 1 (default 1).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct CellIo {
    pub column: u16,
    pub row: u16,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub column_span: Option<u16>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub row_span: Option<u16>,
}

/// How one side is sized: fixed (its own size), hug (fits its content: auto-layout frames and
/// text) or fill (shares the free space: inside an auto-layout frame only).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum SizingIo {
    Fixed,
    Hug,
    Fill,
}

/// One number for every side, or [left, top, right, bottom].
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(untagged)]
pub enum PaddingIo {
    All(f64),
    Sides([f64; 4]),
}

/// A frame's auto layout: its children placed in a row or column in their layer order (the
/// back-most first). On update only the fields given change. Lengths are 0..=100000.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct LayoutIo {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub direction: Option<DirectionIo>,
    /// Children flow onto further rows (columns, when vertical) when one is full.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub wrap: Option<bool>,
    /// Space between neighbouring children (grid: between columns).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub gap: Option<f64>,
    /// Space between wrapped rows or columns (grid: between rows).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub cross_gap: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub padding: Option<PaddingIo>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub main_align: Option<MainAlignIo>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub cross_align: Option<CrossAlignIo>,
    /// Children's strokes take room in the layout.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub strokes_in_layout: Option<bool>,
    /// Grid columns, left to right (at most 100; none: one hugging column).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub columns: Option<Vec<TrackIo>>,
    /// Grid rows, top to bottom (more hugging rows are added for children that do not fit).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub rows: Option<Vec<TrackIo>>,
}

/// How a node sizes itself in auto layout. On update only the fields given change; null
/// removes a min / max.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ItemIo {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub width: Option<SizingIo>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub height: Option<SizingIo>,
    /// Inside an auto-layout frame: ignored by its layout, placed freely (keeps its constraints).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub absolute: Option<bool>,
    #[serde(default, deserialize_with = "nullable", skip_serializing_if = "Option::is_none")]
    #[schemars(with = "Option<f64>")]
    pub min_w: Option<Option<f64>>,
    #[serde(default, deserialize_with = "nullable", skip_serializing_if = "Option::is_none")]
    #[schemars(with = "Option<f64>")]
    pub max_w: Option<Option<f64>>,
    #[serde(default, deserialize_with = "nullable", skip_serializing_if = "Option::is_none")]
    #[schemars(with = "Option<f64>")]
    pub min_h: Option<Option<f64>>,
    #[serde(default, deserialize_with = "nullable", skip_serializing_if = "Option::is_none")]
    #[schemars(with = "Option<f64>")]
    pub max_h: Option<Option<f64>>,
    /// In a grid: the cell to sit in (null: the next free one).
    #[serde(default, deserialize_with = "nullable", skip_serializing_if = "Option::is_none")]
    #[schemars(with = "Option<CellIo>")]
    pub cell: Option<Option<CellIo>>,
}

fn sizing_out(m: SizeMode) -> SizingIo {
    match m {
        SizeMode::Fixed => SizingIo::Fixed,
        SizeMode::Hug => SizingIo::Hug,
        SizeMode::Fill => SizingIo::Fill,
    }
}

fn sizing_in(m: SizingIo) -> SizeMode {
    match m {
        SizingIo::Fixed => SizeMode::Fixed,
        SizingIo::Hug => SizeMode::Hug,
        SizingIo::Fill => SizeMode::Fill,
    }
}

fn track_out(t: &Track) -> TrackIo {
    match *t {
        Track::Fixed(v) => TrackIo::Fixed(round3(v)),
        Track::Hug | Track::Fr(_) => TrackIo::Text(t.label()),
    }
}

/// `io` as a valid track, or why not.
fn track_in(name: &str, io: &TrackIo) -> ToolResult<Track> {
    let t = match io {
        TrackIo::Fixed(v) => Track::Fixed(length(name, *v)?),
        TrackIo::Text(t) => match Track::parse(t) {
            Some(t) => t,
            None => return err(format!("{name}: {t:?} is not a track"), "give a number (fixed), \"hug\" or \"<n>fr\" such as \"1fr\""),
        },
    };
    if !t.is_valid() {
        return err(format!("{name}: {io:?} is out of range"), format!("fixed sizes lie in 0..={MAX_LAYOUT_LENGTH}, fr shares above 0 and at most {MAX_FR}"));
    }
    Ok(t)
}

fn tracks_in(name: &str, io: &[TrackIo]) -> ToolResult<Vec<Track>> {
    if io.len() > usize::from(MAX_GRID_TRACKS) {
        return err(format!("{name}: {} tracks", io.len()), format!("give at most {MAX_GRID_TRACKS}"));
    }
    io.iter().map(|t| track_in(name, t)).collect()
}

fn cell_in(io: &CellIo) -> GridCell {
    GridCell { column: io.column, row: io.row, column_span: io.column_span.unwrap_or(1), row_span: io.row_span.unwrap_or(1) }
}

fn cell_out(c: &GridCell) -> CellIo {
    let span = |s: u16| (s != 1).then_some(s);
    CellIo { column: c.column, row: c.row, column_span: span(c.column_span), row_span: span(c.row_span) }
}

/// A frame's auto layout for get_nodes (every field; grid tracks for grids only).
pub(crate) fn layout_out(l: &AutoLayout) -> LayoutIo {
    let p = l.padding.map(round3);
    LayoutIo {
        direction: Some(match l.direction {
            LayoutDirection::Horizontal => DirectionIo::Horizontal,
            LayoutDirection::Vertical => DirectionIo::Vertical,
            LayoutDirection::Grid => DirectionIo::Grid,
        }),
        wrap: Some(l.wrap),
        gap: Some(round3(l.gap)),
        cross_gap: Some(round3(l.cross_gap)),
        padding: Some(if p.iter().all(|v| *v == p[0]) { PaddingIo::All(p[0]) } else { PaddingIo::Sides(p) }),
        main_align: Some(match l.main_align {
            MainAlign::Start => MainAlignIo::Start,
            MainAlign::Center => MainAlignIo::Center,
            MainAlign::End => MainAlignIo::End,
            MainAlign::SpaceBetween => MainAlignIo::SpaceBetween,
        }),
        cross_align: Some(match l.cross_align {
            CrossAlign::Start => CrossAlignIo::Start,
            CrossAlign::Center => CrossAlignIo::Center,
            CrossAlign::End => CrossAlignIo::End,
            CrossAlign::Baseline => CrossAlignIo::Baseline,
        }),
        strokes_in_layout: Some(l.strokes_in_layout),
        columns: (l.direction == LayoutDirection::Grid).then(|| l.columns.iter().map(track_out).collect()),
        rows: (l.direction == LayoutDirection::Grid).then(|| l.rows.iter().map(track_out).collect()),
    }
}

/// A node's sizing for get_nodes: for auto-layout frames, nodes inside one, and nodes with
/// settings of their own; sizing as the layout pass sees it.
pub(crate) fn item_out(ed: &Editor, id: NodeId) -> Option<ItemIo> {
    let n = ed.doc().get(id)?;
    if n.layout.is_none() && !ed.in_auto_layout(id) && n.item.is_default() {
        return None;
    }
    let (w, h) = ed.layout_modes(id)?;
    let some = |v: Option<f64>| v.map(|v| Some(round3(v)));
    Some(ItemIo {
        width: Some(sizing_out(w)),
        height: Some(sizing_out(h)),
        absolute: Some(n.item.absolute),
        min_w: some(n.item.min_w),
        max_w: some(n.item.max_w),
        min_h: some(n.item.min_h),
        max_h: some(n.item.max_h),
        cell: n.item.cell.map(|c| Some(cell_out(&c))),
    })
}

fn length(name: &str, v: f64) -> ToolResult<f64> {
    check_range(name, v, 0.0, MAX_LAYOUT_LENGTH)
}

/// Checks the lengths of `layout` and `item` before anything is changed.
pub(crate) fn check(layout: Option<&LayoutIo>, item: Option<&ItemIo>) -> ToolResult<()> {
    if let Some(l) = layout {
        for (name, v) in [("layout.gap", l.gap), ("layout.cross_gap", l.cross_gap)] {
            v.map(|v| length(name, v)).transpose()?;
        }
        match l.padding {
            Some(PaddingIo::All(v)) => _ = length("layout.padding", v)?,
            Some(PaddingIo::Sides(s)) => {
                for v in s {
                    length("layout.padding", v)?;
                }
            }
            None => {}
        }
        for (name, t) in [("layout.columns", &l.columns), ("layout.rows", &l.rows)] {
            t.as_deref().map(|t| tracks_in(name, t)).transpose()?;
        }
    }
    if let Some(i) = item {
        if let Some(Some(c)) = &i.cell {
            if !cell_in(c).is_valid() {
                return err(format!("item.cell = {c:?} is out of range"), format!("spans start at 1 and a cell ends within {MAX_GRID_TRACKS} columns and rows"));
            }
        }
        for (name, v) in [("item.min_w", i.min_w), ("item.max_w", i.max_w), ("item.min_h", i.min_h), ("item.max_h", i.max_h)] {
            v.flatten().map(|v| length(name, v)).transpose()?;
        }
    }
    Ok(())
}

/// `base` with the fields of `io` that are given (checked by `check`).
fn merge(mut l: AutoLayout, io: &LayoutIo) -> AutoLayout {
    if let Some(d) = io.direction {
        l.direction = match d {
            DirectionIo::Horizontal => LayoutDirection::Horizontal,
            DirectionIo::Vertical => LayoutDirection::Vertical,
            DirectionIo::Grid => LayoutDirection::Grid,
        };
    }
    l.strokes_in_layout = io.strokes_in_layout.unwrap_or(l.strokes_in_layout);
    if let Some(Ok(t)) = io.columns.as_deref().map(|t| tracks_in("layout.columns", t)) {
        l.columns = t;
    }
    if let Some(Ok(t)) = io.rows.as_deref().map(|t| tracks_in("layout.rows", t)) {
        l.rows = t;
    }
    l.wrap = io.wrap.unwrap_or(l.wrap);
    l.gap = io.gap.unwrap_or(l.gap);
    l.cross_gap = io.cross_gap.unwrap_or(l.cross_gap);
    match io.padding {
        Some(PaddingIo::All(v)) => l.padding = [v; 4],
        Some(PaddingIo::Sides(s)) => l.padding = s,
        None => {}
    }
    if let Some(a) = io.main_align {
        l.main_align = match a {
            MainAlignIo::Start => MainAlign::Start,
            MainAlignIo::Center => MainAlign::Center,
            MainAlignIo::End => MainAlign::End,
            MainAlignIo::SpaceBetween => MainAlign::SpaceBetween,
        };
    }
    if let Some(a) = io.cross_align {
        l.cross_align = match a {
            CrossAlignIo::Start => CrossAlign::Start,
            CrossAlignIo::Center => CrossAlign::Center,
            CrossAlignIo::End => CrossAlign::End,
            CrossAlignIo::Baseline => CrossAlign::Baseline,
        };
    }
    l
}

/// Applies `layout` (`Some(None)` removes it) and then `item` to node `id`, inside an open
/// edit (an error rolls the whole call back). Values were checked by `check`.
pub(crate) fn apply(ed: &mut Editor, id: NodeId, layout: Option<Option<&LayoutIo>>, item: Option<&ItemIo>) -> ToolResult<()> {
    let Some(n) = ed.doc().get(id) else { return err("the node is gone", "check the id") };
    if let Some(l) = layout {
        if n.kind != NodeKind::Frame {
            return err("layout applies to frames only", "remove layout, or wrap the layers in a frame first");
        }
        let new = l.map(|io| merge(n.layout.clone().unwrap_or_default(), io));
        ed.set_layout(id, new);
    }
    let Some(io) = item else { return Ok(()) };
    let n = ed.doc().get(id).expect("checked above");
    let Some((w, h)) = ed.layout_modes(id) else { return Ok(()) };
    let mut it = n.item;
    (it.size_h, it.size_v) = (io.width.map_or(w, sizing_in), io.height.map_or(h, sizing_in));
    let asked = [io.width, io.height];
    let can_hug = n.layout.is_some() || matches!(n.props, NodeProps::Text(_));
    if asked.contains(&Some(SizingIo::Hug)) && !can_hug {
        return err("hug applies to auto-layout frames and text only", "use fixed, or give the frame a layout first");
    }
    let inside = ed.in_auto_layout(id);
    if asked.contains(&Some(SizingIo::Fill)) && !inside {
        return err("fill needs an auto-layout parent", "put the node in a frame with layout, or use fixed");
    }
    if io.absolute == Some(true) && !inside {
        return err("absolute applies inside an auto-layout frame only", "remove absolute");
    }
    it.absolute = io.absolute.unwrap_or(it.absolute);
    it.min_w = io.min_w.unwrap_or(it.min_w);
    it.max_w = io.max_w.unwrap_or(it.max_w);
    it.min_h = io.min_h.unwrap_or(it.min_h);
    it.max_h = io.max_h.unwrap_or(it.max_h);
    if let Some(c) = io.cell {
        let grid = ed.doc().get(id).and_then(|n| n.parent).and_then(|p| ed.doc().get(p)).and_then(|p| p.layout.as_ref()).is_some_and(|l| l.direction == LayoutDirection::Grid);
        if c.is_some() && !grid {
            return err("cell applies inside a grid layout only", "give the parent layout direction grid, or remove cell");
        }
        it.cell = c.as_ref().map(cell_in);
    }
    if !it.is_valid() {
        return err("a min size is larger than its max", "give min_w <= max_w and min_h <= max_h");
    }
    ed.set_item(id, it);
    Ok(())
}
