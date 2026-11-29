//! Component tools (wave 4, part 3): create_component, create_instance, detach, and the
//! `component` and `overrides` fields of `get_nodes`.
//!
//! A main component is a frame whose instances mirror it: their layers are real nodes (their
//! own ids) that take every value from the main's layer they copy, except what was changed on
//! the instance (an override). Editing the main updates every instance, on every page, in the
//! same undo step. Layers inside an instance cannot be added, removed or reordered.

use rf_editor::ComponentError;
use rf_model::{ComponentLink, Node, NodeId, OverrideField};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::dispatch::{edit, schema, Mode, ToolOutput, ToolSpec};
use crate::{check_count, format_id, Ctx, ToolError, ToolResult, MAX_IDS};

const CREATE_COMPONENT: &str = "Make a main component: one frame (not yet a component or instance) becomes one; otherwise the \
    layers (same parent) are wrapped in a new frame \"Component N\" that becomes one. Instances of it (create_instance) then follow \
    every edit made to it. One undo step; returns the component's id.";
const CREATE_INSTANCE: &str = "Place an instance of main component `main` centred on x, y (world; default: just right of the main) on \
    the current page (inside the artboard there, if any). Its layers are copies with their own ids; get_nodes shows each layer's \
    `component.origin` (the main's layer it mirrors) and `overrides`. Change an instance's layers with update (fills, strokes, effects, \
    opacity, blend, visible, corner radius, text, auto layout, variable bindings; size on the instance itself): those become overrides \
    and stay when the main changes. Layers cannot be added to, removed from or reordered inside an instance. One undo step.";
const DETACH: &str = "Turn instances (ids of instances, not of layers inside one) into plain frames that keep how they look and no \
    longer follow their main components; instances nested inside become instances of their own mains. One undo step.";

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct CreateComponentParams {
    /// One frame to make a component, or the layers (same parent) to wrap in a new one.
    pub ids: Vec<String>,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct CreateInstanceParams {
    /// The main component's id.
    pub main: String,
    /// Centre of the instance in world coordinates (both or neither).
    pub x: Option<f64>,
    pub y: Option<f64>,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct DetachParams {
    /// Instances to detach.
    pub ids: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, JsonSchema)]
pub struct ComponentCreated {
    pub id: String,
    /// Back to front.
    pub children: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, JsonSchema)]
pub struct Detached {
    pub ids: Vec<String>,
}

/// What a node is in the component system.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum ComponentRole {
    /// A main component.
    Main,
    /// An instance (`main` says of what).
    Instance,
    /// A layer inside an instance (`origin`: the layer of the main it mirrors).
    InstanceLayer,
}

/// `get_nodes`' `component` field.
#[derive(Debug, Clone, PartialEq, Serialize, JsonSchema)]
pub struct ComponentOut {
    pub role: ComponentRole,
    /// Instances: the main component.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub main: Option<String>,
    /// Layers inside an instance (and instances nested in one): the node they mirror.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub origin: Option<String>,
}

/// `None` for a node outside the component system.
pub(crate) fn component_out(n: &Node) -> Option<ComponentOut> {
    let origin = n.origin.map(format_id);
    match n.link {
        Some(ComponentLink::Main) => Some(ComponentOut { role: ComponentRole::Main, main: None, origin: None }),
        Some(ComponentLink::Instance { main }) => Some(ComponentOut { role: ComponentRole::Instance, main: Some(format_id(main)), origin }),
        None => origin.map(|o| ComponentOut { role: ComponentRole::InstanceLayer, main: None, origin: Some(o) }),
    }
}

/// `get_nodes`' `overrides` field: what was changed on an instance node, by name.
pub(crate) fn overrides_out(n: &Node) -> Vec<String> {
    n.overrides
        .iter()
        .map(|f| {
            match f {
                OverrideField::Text => "text",
                OverrideField::Fills => "fills",
                OverrideField::Strokes => "strokes",
                OverrideField::Effects => "effects",
                OverrideField::Opacity => "opacity",
                OverrideField::Blend => "blend_mode",
                OverrideField::Visible => "visible",
                OverrideField::CornerRadius => "corner_radius",
                OverrideField::Layout => "layout",
                OverrideField::Bindings => "bindings",
                OverrideField::Size => "size",
            }
            .to_string()
        })
        .collect()
}

/// This module's tools.
pub(crate) fn tools(_mode: Mode) -> Vec<ToolSpec> {
    let t = |name, description, input_schema, annotations| ToolSpec { name, description, input_schema, annotations };
    vec![
        t("create_component", CREATE_COMPONENT, schema::<CreateComponentParams>(), edit(false, false)),
        t("create_instance", CREATE_INSTANCE, schema::<CreateInstanceParams>(), edit(false, false)),
        t("detach", DETACH, schema::<DetachParams>(), edit(false, true)),
    ]
}

/// Runs tool `name` when it is one of `tools`; otherwise hands `args` back.
pub(crate) fn call(ctx: &mut Ctx<'_>, name: &str, args: Value) -> Result<ToolOutput, Value> {
    fn run<P: serde::de::DeserializeOwned, R: Serialize>(name: &str, args: Value, f: impl FnOnce(P) -> ToolResult<R>) -> ToolOutput {
        match crate::dispatch::parse::<P>(name, args) {
            Ok(p) => ToolOutput::json(f(p)),
            Err(e) => ToolOutput::error(&e),
        }
    }
    Ok(match name {
        "create_component" => run(name, args, |p: CreateComponentParams| ctx.create_component(&p)),
        "create_instance" => run(name, args, |p: CreateInstanceParams| ctx.create_instance(&p)),
        "detach" => run(name, args, |p: DetachParams| ctx.detach(&p)),
        _ => return Err(args),
    })
}

fn component_err(e: ComponentError) -> ToolError {
    let hint = match e {
        ComponentError::Busy => "retry the call",
        ComponentError::NothingSelected => "pass the ids of the layers",
        ComponentError::DifferentParents => "pass layers with the same parent, or one frame",
        ComponentError::NotMain => "get_nodes shows component.role = main for main components",
        ComponentError::NotInstance => "pass instances (component.role = instance without an origin)",
        ComponentError::InsideInstance => "edit the main component (component.origin leads to it) or detach the instance first",
        ComponentError::Cycle => "place the instance outside that component",
    };
    ToolError::new(e.to_string(), hint)
}

impl Ctx<'_> {
    fn ids(&self, ids: &[String]) -> ToolResult<Vec<NodeId>> {
        check_count("ids", ids.len(), MAX_IDS)?;
        ids.iter().map(|s| self.node(s, false)).collect()
    }

    fn created(&self, id: NodeId) -> ComponentCreated {
        ComponentCreated { id: format_id(id), children: self.doc().children(id).iter().map(|c| format_id(*c)).collect() }
    }

    pub fn create_component(&mut self, p: &CreateComponentParams) -> ToolResult<ComponentCreated> {
        let ids = self.ids(&p.ids)?;
        if ids.is_empty() {
            return Err(component_err(ComponentError::NothingSelected));
        }
        let id = self.edit("Create component", |s| {
            s.select(&ids);
            s.ed.create_component().map_err(component_err)
        })?;
        Ok(self.created(id))
    }

    pub fn create_instance(&mut self, p: &CreateInstanceParams) -> ToolResult<ComponentCreated> {
        let main = self.node(&p.main, false)?;
        let at = match (p.x, p.y) {
            (Some(x), Some(y)) if x.is_finite() && y.is_finite() => kurbo::Point::new(x, y),
            (None, None) => {
                let b = rf_scene::world_bounds(self.doc(), main).unwrap_or_default();
                kurbo::Point::new(b.x1 + 40.0 + b.width() / 2.0, b.center().y)
            }
            _ => return Err(ToolError::new("x and y go together and must be finite", "pass both, or neither")),
        };
        let id = self.edit("Create instance", |s| s.ed.create_instance(main, at).map_err(component_err))?;
        Ok(self.created(id))
    }

    pub fn detach(&mut self, p: &DetachParams) -> ToolResult<Detached> {
        let ids = self.ids(&p.ids)?;
        let done = self.edit("Detach instance", |s| s.ed.detach(&ids).map_err(component_err))?;
        Ok(Detached { ids: done.into_iter().map(format_id).collect() })
    }
}
