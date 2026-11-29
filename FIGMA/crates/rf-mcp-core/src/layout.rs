//! Auto layout over MCP (wave 4, part 1): the `layout` and `item` fields of `create`,
//! `update` and `get_nodes` (no tools of its own). `layout` is a frame's auto layout;
//! `item` is how a node sizes itself inside an auto-layout frame (and an auto-layout frame's
//! own hug or fixed sides). Children are placed by the editor's layout pass in the same undo
//! step.

use rf_editor::Editor;
use rf_model::{AutoLayout, CrossAlign, LayoutDirection, MainAlign, NodeId, NodeKind, NodeProps, SizeMode, MAX_LAYOUT_LENGTH};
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

/// The primary axis: a row (left to right) or a column (top to bottom).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum DirectionIo {
    Horizontal,
    Vertical,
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

/// Placement across the primary axis.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum CrossAlignIo {
    Start,
    Center,
    End,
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
    /// Horizontal only: children flow onto further rows when a row is full.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub wrap: Option<bool>,
    /// Space between neighbouring children.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub gap: Option<f64>,
    /// Space between rows when wrapping.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub cross_gap: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub padding: Option<PaddingIo>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub main_align: Option<MainAlignIo>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub cross_align: Option<CrossAlignIo>,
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

/// A frame's auto layout for get_nodes (every field).
pub(crate) fn layout_out(l: &AutoLayout) -> LayoutIo {
    let p = l.padding.map(round3);
    LayoutIo {
        direction: Some(match l.direction {
            LayoutDirection::Horizontal => DirectionIo::Horizontal,
            LayoutDirection::Vertical => DirectionIo::Vertical,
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
        }),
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
    }
    if let Some(i) = item {
        for (name, v) in [("item.min_w", i.min_w), ("item.max_w", i.max_w), ("item.min_h", i.min_h), ("item.max_h", i.max_h)] {
            v.flatten().map(|v| length(name, v)).transpose()?;
        }
    }
    Ok(())
}

/// `base` with the fields of `io` that are given.
fn merge(mut l: AutoLayout, io: &LayoutIo) -> AutoLayout {
    if let Some(d) = io.direction {
        l.direction = match d {
            DirectionIo::Horizontal => LayoutDirection::Horizontal,
            DirectionIo::Vertical => LayoutDirection::Vertical,
        };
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
        let new = l.map(|io| merge(n.layout.unwrap_or_default(), io));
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
    if !it.is_valid() {
        return err("a min size is larger than its max", "give min_w <= max_w and min_h <= max_h");
    }
    ed.set_item(id, it);
    Ok(())
}
