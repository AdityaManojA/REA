//! Prototyping tools (wave 6): the `prototype` field of `get_nodes` and `update` (a layer's
//! interactions, a frame's overflow, a child's scroll behaviour), the `flows` tool (a page's
//! starting points) and `presenter_settings`.
//!
//! Interactions are JSON in the file format's shape with ids written as "1:23": each is
//! `{"trigger": {...}, "actions": [...]}`, a trigger `{"type": "click"}` (also drag, hover,
//! press; mouse_enter / mouse_leave / mouse_down / mouse_up / after_delay with delay_ms; key
//! with key), an action `{"type": "navigate", "to": "1:5", "transition": {...}}` and so on.

use std::sync::Arc;

use rf_editor::{Editor, ProtoError};
use rf_model::{Document, Interaction, NodeId, Overflow, PresentSettings, ScrollBehavior};
use schemars::JsonSchema;
use serde::{Deserialize, Deserializer, Serialize};
use serde_json::{Map, Value};

use crate::dispatch::{edit, schema, Mode, ToolOutput, ToolSpec};
use crate::{err, format_color, format_id, parse_color, parse_id, Ctx, ToolError, ToolResult};

const FLOWS: &str = "A page's flows: named starting points of its prototype, each a top-level frame. action: list (default) | \
add (start: a top-level frame's id; name optional, default \"Flow N\"; description optional) | remove (index) | rename (index, \
name) | describe (index, description; \"\" clears) | set_start (index, start). page: a page id (default the current page). Flows \
whose frame is deleted are removed with it. Edits are one undo step; returns the page's flows.";
const PRESENTER_SETTINGS: &str = "How the presenter shows a page's prototype (page: id, default the current page). device: \
\"Phone\" | \"Tablet\" | \"Desktop\" or null for none; background: \"#RRGGBB\" behind the screen, or null for the default; \
hotspot_hints: outline the layers that have interactions after a click that does nothing (default true). Only the fields given \
change; reset: true goes back to the defaults. One undo step; returns the settings.";

/// The expression checker the editor uses for prototype edits (see `rf_editor::ExprCheck`).
pub(crate) fn expr_check() -> rf_editor::ExprCheck {
    Arc::new(rf_proto::kind_of)
}

pub(crate) fn tools(_mode: Mode) -> Vec<ToolSpec> {
    let t = |name, description, input_schema, annotations| ToolSpec {
        name,
        description,
        input_schema,
        annotations,
    };
    vec![
        t("flows", FLOWS, schema::<FlowsParams>(), edit(true, false)),
        t(
            "presenter_settings",
            PRESENTER_SETTINGS,
            schema::<PresenterParams>(),
            edit(false, true),
        ),
    ]
}

/// Runs tool `name` when it is one of `tools`; otherwise hands `args` back.
pub(crate) fn call(ctx: &mut Ctx<'_>, name: &str, args: Value) -> Result<ToolOutput, Value> {
    use crate::dispatch::parse;
    Ok(match name {
        "flows" => ToolOutput::json(parse::<FlowsParams>(name, args).and_then(|p| ctx.flows(&p))),
        "presenter_settings" => ToolOutput::json(
            parse::<PresenterParams>(name, args).and_then(|p| ctx.presenter_settings(&p)),
        ),
        _ => return Err(args),
    })
}

// ---- get_nodes and update ----

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum OverflowIo {
    None,
    Horizontal,
    Vertical,
    Both,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum ScrollIo {
    Scrolls,
    Fixed,
    Sticky,
}

fn overflow_of(o: OverflowIo) -> Overflow {
    match o {
        OverflowIo::None => Overflow::None,
        OverflowIo::Horizontal => Overflow::Horizontal,
        OverflowIo::Vertical => Overflow::Vertical,
        OverflowIo::Both => Overflow::Both,
    }
}

fn scroll_of(s: ScrollIo) -> ScrollBehavior {
    match s {
        ScrollIo::Scrolls => ScrollBehavior::Scrolls,
        ScrollIo::Fixed => ScrollBehavior::Fixed,
        ScrollIo::Sticky => ScrollBehavior::Sticky,
    }
}

/// `get_nodes`' `prototype` field (absent when the node has none).
#[derive(Debug, Clone, PartialEq, Serialize, JsonSchema)]
pub struct ProtoOut {
    /// In order; ids as "1:23".
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub interactions: Vec<Value>,
    /// Destinations that no longer exist (skipped when played).
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub missing: Vec<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub overflow: Option<OverflowIo>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub scroll: Option<ScrollIo>,
}

/// `update`'s `prototype` field: each part given replaces the node's.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ProtoIn {
    /// The whole list (at most 32, each with at most 32 actions); [] removes them. Each
    /// {"trigger": {"type": "click" | "drag" | "hover" | "press" | "mouse_enter" | "mouse_leave" | "mouse_down" | "mouse_up"
    /// | "after_delay" (with "delay_ms") | "key" (with "key", e.g. "Shift+K", "Enter", "ArrowRight")}, "actions": [...]};
    /// actions: {"type": "navigate", "to", "transition", "preserve_scroll"} | {"type": "back"} | {"type": "scroll_to", "to",
    /// "transition", "offset": [x, y]} | {"type": "open_link", "url"} | {"type": "open_overlay", "to", "transition",
    /// "overlay": {"position": {"type": "center" | "top_left" | ... | "manual", "offset"}, "close_on_outside",
    /// "background"}} | {"type": "swap_overlay", "to", "transition"} | {"type": "close_overlay"} | {"type": "change_to",
    /// "to", "transition"} | {"type": "set_variable", "variable", "value": expression} | {"type": "set_variable_mode",
    /// "collection", "mode"} | {"type": "conditional", "branches": [{"condition": expression, "actions": [...]}, ...,
    /// {"actions": [...]} (else, last)]}. transition: {"kind": "instant" | "dissolve" | "smart_animate" | "move_in" |
    /// "move_out" | "push" | "slide_in" | "slide_out", "direction": "left" | "right" | "up" | "down", "duration_ms",
    /// "easing": {"type": "linear" | "ease_in" | "ease_out" | ... | "bezier" (with "points") | "spring" (with "mass",
    /// "stiffness", "damping")}}. Ids ("to", "variable", "collection", "mode") as "1:23".
    pub interactions: Option<Vec<Value>>,
    /// Frames: which ways overflowing content scrolls.
    pub overflow: Option<OverflowIo>,
    /// Children of frames: how they move when the frame scrolls.
    pub scroll: Option<ScrollIo>,
}

/// Fields holding ids in prototype JSON.
const ID_FIELDS: [&str; 5] = ["to", "variable", "collection", "mode", "start"];

/// The file format's ids (`{"session": 1, "seq": 23}`) written as "1:23", everywhere in `v`.
fn ids_out(v: &mut Value) {
    match v {
        Value::Object(o) => {
            if let Some(id) = as_id(o) {
                *v = Value::String(format_id(id));
                return;
            }
            o.values_mut().for_each(ids_out);
        }
        Value::Array(a) => a.iter_mut().for_each(ids_out),
        _ => {}
    }
}

fn as_id(o: &Map<String, Value>) -> Option<NodeId> {
    if o.len() != 2 {
        return None;
    }
    let n = |k: &str| o.get(k)?.as_u64().and_then(|v| u32::try_from(v).ok());
    Some(NodeId {
        session: n("session")?,
        seq: n("seq")?,
    })
}

/// Ids written as "1:23" in the id fields of `v` turned into the file format's.
fn ids_in(v: &mut Value) -> ToolResult<()> {
    match v {
        Value::Object(o) => {
            for (k, x) in o.iter_mut() {
                match x {
                    Value::String(s) if ID_FIELDS.contains(&k.as_str()) => {
                        let id = parse_id(s)?;
                        *x = serde_json::json!({"session": id.session, "seq": id.seq});
                    }
                    _ => ids_in(x)?,
                }
            }
        }
        Value::Array(a) => {
            for x in a {
                ids_in(x)?;
            }
        }
        _ => {}
    }
    Ok(())
}

pub(crate) fn proto_out(doc: &Document, n: &rf_model::Node) -> Option<ProtoOut> {
    let p = &n.proto;
    let in_frame = n
        .parent
        .and_then(|id| doc.get(id))
        .is_some_and(|p| p.kind == rf_model::NodeKind::Frame);
    let scroll = match p.scroll {
        ScrollBehavior::Scrolls => None,
        ScrollBehavior::Fixed => Some(ScrollIo::Fixed),
        ScrollBehavior::Sticky => Some(ScrollIo::Sticky),
    };
    let overflow = match p.overflow {
        Overflow::None => None,
        Overflow::Horizontal => Some(OverflowIo::Horizontal),
        Overflow::Vertical => Some(OverflowIo::Vertical),
        Overflow::Both => Some(OverflowIo::Both),
    };
    if p.interactions.is_empty() && overflow.is_none() && scroll.is_none() {
        return None;
    }
    let mut missing = Vec::new();
    for i in &p.interactions {
        for d in rf_editor::destinations(i) {
            if doc.get(d).is_none() && !missing.contains(&format_id(d)) {
                missing.push(format_id(d));
            }
        }
    }
    let interactions = p
        .interactions
        .iter()
        .map(|i| {
            let mut v = serde_json::to_value(i).unwrap_or(Value::Null);
            ids_out(&mut v);
            v
        })
        .collect();
    Some(ProtoOut {
        interactions,
        missing,
        overflow,
        scroll: scroll.filter(|_| in_frame),
    })
}

/// Explains a refused prototype edit.
fn proto_err(e: ProtoError) -> ToolError {
    let hint = match e {
        ProtoError::NotTopLevelFrame => "navigate, overlays and flows go to a frame directly on the same page; get_tree lists them",
        ProtoError::NotVariant => "change_to goes to another main component of the variant set (\"Prop=Value\" names) holding the layer",
        ProtoError::NotScrollable => "give a frame around the destination an overflow first (update prototype.overflow)",
        ProtoError::NotAFrame => "overflow is set on frames",
        ProtoError::NotInFrame => "scroll applies to layers directly inside a frame",
        ProtoError::UnknownVariable | ProtoError::UnknownMode => "list_variables gives the ids",
        ProtoError::Expression(_) => {
            "expressions use numbers, \"text\", true/false, + - * /, comparisons, and/or/not and variables by name; conditions must be true/false"
        }
        ProtoError::Invalid => {
            "at most 32 interactions of 32 actions; durations up to 10000 ms; keys like \"Shift+K\"; links http(s); else (no condition) last"
        }
        _ => "check the ids and indexes",
    };
    ToolError::new(e.to_string(), hint)
}

/// Applies `p` to node `id` inside an open edit (an error rolls the call back).
pub(crate) fn apply(ed: &mut Editor, id: NodeId, p: &ProtoIn) -> ToolResult<()> {
    if let Some(list) = &p.interactions {
        let mut out = Vec::with_capacity(list.len());
        for (k, v) in list.iter().enumerate() {
            let mut v = v.clone();
            ids_in(&mut v)?;
            let i: Interaction = serde_json::from_value(v).map_err(|e| {
                ToolError::new(
                    format!("interaction {k}: {e}"),
                    "see the prototype field of update for the shape of an interaction",
                )
            })?;
            out.push(i);
        }
        ed.set_interactions(id, out).map_err(proto_err)?;
    }
    if let Some(o) = p.overflow {
        ed.set_overflow(&[id], overflow_of(o)).map_err(proto_err)?;
    }
    if let Some(s) = p.scroll {
        ed.set_scroll_behavior(&[id], scroll_of(s))
            .map_err(proto_err)?;
    }
    Ok(())
}

// ---- flows and presenter settings ----

/// Absent: `None`; null: `Some(None)`.
fn nullable<'de, D: Deserializer<'de>, T: Deserialize<'de>>(
    d: D,
) -> Result<Option<Option<T>>, D::Error> {
    Option::<T>::deserialize(d).map(Some)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub(crate) enum FlowAction {
    #[default]
    List,
    Add,
    Remove,
    Rename,
    Describe,
    SetStart,
}

#[derive(Debug, Clone, Default, PartialEq, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub(crate) struct FlowsParams {
    #[serde(default)]
    action: FlowAction,
    /// A page id; default the current page.
    page: Option<String>,
    /// The flow (0-based) for remove, rename, describe, set_start.
    index: Option<usize>,
    name: Option<String>,
    description: Option<String>,
    /// A top-level frame's id.
    start: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, JsonSchema)]
pub struct FlowOut {
    pub name: String,
    pub start: String,
    pub start_name: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub description: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, JsonSchema)]
pub struct FlowsOut {
    pub page: String,
    pub flows: Vec<FlowOut>,
}

#[derive(Debug, Clone, Default, PartialEq, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub(crate) struct PresenterParams {
    page: Option<String>,
    /// "Phone", "Tablet", "Desktop"; null: none.
    #[serde(default, deserialize_with = "nullable")]
    #[schemars(with = "Option<String>")]
    device: Option<Option<String>>,
    /// "#RRGGBB"; null: the presenter's default.
    #[serde(default, deserialize_with = "nullable")]
    #[schemars(with = "Option<String>")]
    background: Option<Option<String>>,
    hotspot_hints: Option<bool>,
    /// Back to the defaults (the other fields are then not allowed).
    #[serde(default)]
    reset: bool,
}

#[derive(Debug, Clone, PartialEq, Serialize, JsonSchema)]
pub struct PresenterOut {
    pub page: String,
    pub device: Option<String>,
    pub background: Option<String>,
    pub hotspot_hints: bool,
}

/// The presenter's device frames, as the settings name them.
pub const DEVICES: [&str; 3] = ["Phone", "Tablet", "Desktop"];

impl Ctx<'_> {
    fn page_arg(&self, page: Option<&str>) -> ToolResult<NodeId> {
        let Some(s) = page else {
            return Ok(self.ed.current_page());
        };
        let id = parse_id(s)?;
        if !self.doc().is_page(id) {
            return err(
                format!("{s} is not a page"),
                "list_pages gives the page ids",
            );
        }
        Ok(id)
    }

    fn flows_out(&self, page: NodeId) -> FlowsOut {
        let flows = self
            .ed
            .flows(page)
            .iter()
            .map(|f| FlowOut {
                name: f.name.clone(),
                start: format_id(f.start),
                start_name: self
                    .doc()
                    .get(f.start)
                    .map(|n| n.name.clone())
                    .unwrap_or_default(),
                description: f.description.clone(),
            })
            .collect();
        FlowsOut {
            page: format_id(page),
            flows,
        }
    }

    pub(crate) fn flows(&mut self, p: &FlowsParams) -> ToolResult<FlowsOut> {
        let page = self.page_arg(p.page.as_deref())?;
        let need = |v: Option<usize>| {
            v.ok_or_else(|| {
                ToolError::new(
                    "index is needed",
                    "list the flows first: they are numbered from 0",
                )
            })
        };
        let start = p.start.as_deref().map(parse_id).transpose()?;
        let label = match p.action {
            FlowAction::List => return Ok(self.flows_out(page)),
            FlowAction::Add => "Add flow",
            FlowAction::Remove => "Remove flow",
            FlowAction::Rename => "Rename flow",
            FlowAction::Describe => "Describe flow",
            FlowAction::SetStart => "Set flow start",
        };
        self.edit(label, |s| {
            let ed = &mut *s.ed;
            match p.action {
                FlowAction::List => Ok(()),
                FlowAction::Add => {
                    let start = start.ok_or_else(|| {
                        ToolError::new("start is needed", "pass a top-level frame's id")
                    })?;
                    let at = ed
                        .add_flow(page, start, p.name.clone())
                        .map_err(proto_err)?;
                    if let Some(d) = p.description.clone().filter(|d| !d.is_empty()) {
                        ed.describe_flow(page, at, d).map_err(proto_err)?;
                    }
                    Ok(())
                }
                FlowAction::Remove => ed
                    .remove_flow(page, need(p.index)?)
                    .map(drop)
                    .map_err(proto_err),
                FlowAction::Rename => {
                    let name = p
                        .name
                        .clone()
                        .ok_or_else(|| ToolError::new("name is needed", "pass the new name"))?;
                    ed.rename_flow(page, need(p.index)?, name)
                        .map(drop)
                        .map_err(proto_err)
                }
                FlowAction::Describe => {
                    let d = p.description.clone().ok_or_else(|| {
                        ToolError::new("description is needed", "pass \"\" to clear it")
                    })?;
                    ed.describe_flow(page, need(p.index)?, d)
                        .map(drop)
                        .map_err(proto_err)
                }
                FlowAction::SetStart => {
                    let start = start.ok_or_else(|| {
                        ToolError::new("start is needed", "pass a top-level frame's id")
                    })?;
                    ed.set_flow_start(page, need(p.index)?, start)
                        .map(drop)
                        .map_err(proto_err)
                }
            }
        })?;
        Ok(self.flows_out(page))
    }

    pub(crate) fn presenter_settings(&mut self, p: &PresenterParams) -> ToolResult<PresenterOut> {
        let page = self.page_arg(p.page.as_deref())?;
        let any = p.device.is_some() || p.background.is_some() || p.hotspot_hints.is_some();
        if p.reset && any {
            return err(
                "reset goes back to the defaults",
                "pass reset alone, or the fields to change",
            );
        }
        let current = self.doc().get(page).and_then(|n| n.proto.settings.clone());
        let mut s = current.clone().unwrap_or(PresentSettings {
            device: None,
            background: None,
            hotspot_hints: true,
        });
        if let Some(d) = &p.device {
            if let Some(name) = d.as_deref().filter(|n| !DEVICES.contains(n)) {
                return err(
                    format!("unknown device {:?}", crate::truncate(name, 40)),
                    "device is \"Phone\", \"Tablet\", \"Desktop\" or null",
                );
            }
            s.device = d.clone();
        }
        if let Some(b) = &p.background {
            s.background = b.as_deref().map(parse_color).transpose()?;
        }
        if let Some(h) = p.hotspot_hints {
            s.hotspot_hints = h;
        }
        let new = if p.reset { None } else { Some(s) };
        if (p.reset || any) && new != current {
            self.edit("Presenter settings", |c| {
                c.ed.set_present_settings(page, new.clone())
                    .map(drop)
                    .map_err(proto_err)
            })?;
        }
        let s = self
            .doc()
            .get(page)
            .and_then(|n| n.proto.settings.clone())
            .unwrap_or(PresentSettings {
                device: None,
                background: None,
                hotspot_hints: true,
            });
        Ok(PresenterOut {
            page: format_id(page),
            device: s.device,
            background: s.background.map(format_color),
            hotspot_hints: s.hotspot_hints,
        })
    }
}
