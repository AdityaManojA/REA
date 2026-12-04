//! Component tools (wave 4, part 3): create_component, create_instance, detach, and the
//! `component` and `overrides` fields of `get_nodes`. Wave 8: component properties
//! (edit_component_property, bind_component_property, set_instance_properties,
//! set_component_info), push_to_main and restore_main.
//!
//! A main component is a frame whose instances mirror it: their layers are real nodes (their
//! own ids) that take every value from the main's layer they copy, except what was changed on
//! the instance (an override). Editing the main updates every instance, on every page, in the
//! same undo step. Layers inside an instance cannot be added, removed or reordered.

use std::collections::BTreeMap;

use rf_editor::ComponentError;
use rf_model::{exposed_instances, ComponentLink, Document, Node, NodeId, OverrideField, PropDef, PropValue};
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

const EDIT_PROPERTY: &str = "Define the properties instances of main component `main` set. action add: property `name` of \
    `type` boolean (shows or hides the layers bound to it), text (content of bound text layers) or instance_swap (the main a \
    bound nested instance shows), with `default` (true/false, a string, a main's id), `description`, `preferred` (instance \
    swap: main ids offered first); `layer` (in the main) is bound at once and gives the default. action edit: change \
    `new_name`, `default`, `description` or `preferred` of `name` (renames follow to bindings and values). action remove: \
    delete it with its bindings and values. Variant properties come from \"Prop=Value\" names in a component set. get_nodes \
    shows `component.properties`. One undo step.";
const BIND_PROPERTY: &str = "Bind layer `layer` (inside a main component, not inside an instance; a nested instance itself is \
    fine) to property `name` of the main holding it, or unbind it with bind=false. Boolean binds any layer's visibility, text a \
    text layer's content, instance_swap a nested instance's main. One binding per type. One undo step.";
const SET_VALUES: &str = "Set component property values on instance `id` (an instance, or an instance nested in one: \
    get_nodes lists `component.exposed_instances` of an instance). `values` maps property names to a value (true/false, a \
    string, a main component's id) or null (back to the default). A variant property of an outer instance takes one of its \
    `options` and swaps the instance to that variant. One undo step.";
const SET_INFO: &str = "Set a main component's `description`, or whether an instance nested in a main is `exposed` (its \
    properties then show with those of the main's instances). One undo step.";
const PUSH: &str = "Push the overrides of instance `id` into its main component: every instance then shows them and the \
    instance's overrides are cleared. One undo step.";
const RESTORE: &str = "Recreate the deleted main component of instance `id` (get_nodes shows component.main_missing) from \
    the instance, beside it on its page, with the ids it had: every instance of it follows it again. One undo step; returns \
    the main.";

/// A property type.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum PropType {
    Boolean,
    Text,
    InstanceSwap,
    /// From the names of a component set; read only.
    Variant,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum PropAction {
    #[default]
    Add,
    Edit,
    Remove,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct EditPropertyParams {
    pub main: String,
    pub action: PropAction,
    pub name: String,
    /// add: the type (not variant).
    #[serde(rename = "type")]
    pub kind: Option<PropType>,
    /// add / edit: true/false, a string, or a main component's id.
    pub default: Option<Value>,
    pub description: Option<String>,
    /// Instance swap: main component ids offered first.
    pub preferred: Option<Vec<String>>,
    /// add: a layer of the main to bind.
    pub layer: Option<String>,
    /// edit: a new name.
    pub new_name: Option<String>,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct BindPropertyParams {
    pub layer: String,
    pub name: String,
    /// false unbinds. Default true.
    pub bind: Option<bool>,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct SetValuesParams {
    pub id: String,
    /// Property name -> value, or null for the default.
    pub values: BTreeMap<String, Value>,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct SetInfoParams {
    pub id: String,
    /// Main components.
    pub description: Option<String>,
    /// Instances nested in a main.
    pub exposed: Option<bool>,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct IdParams {
    pub id: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, JsonSchema)]
pub struct Done {
    pub ok: bool,
}

/// One component property of a main or an instance.
#[derive(Debug, Clone, PartialEq, Serialize, JsonSchema)]
pub struct PropertyOut {
    pub name: String,
    #[serde(rename = "type")]
    pub kind: PropType,
    /// On a main its default; on an instance its current value.
    pub value: Value,
    /// Instances: the main's default.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub default: Option<Value>,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub description: String,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub preferred: Vec<String>,
    /// Variants: the values of the set.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub options: Vec<String>,
}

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
    /// Instances whose main component was deleted (restore_main brings it back).
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub main_missing: bool,
    /// Main components.
    #[serde(skip_serializing_if = "String::is_empty")]
    pub description: String,
    /// Mains: their properties with defaults; instances: the values they show.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub properties: Vec<PropertyOut>,
    /// Outer instances: the nested instances whose properties are set with theirs.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub exposed_instances: Vec<String>,
    /// Instances nested in a main: exposed to the main's instances.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub exposed: bool,
}

/// A property value as JSON.
fn value_out(v: &PropValue) -> Value {
    match v {
        PropValue::Bool(b) => Value::Bool(*b),
        PropValue::Text(t) => Value::String(t.clone()),
        PropValue::Swap(m) => Value::String(format_id(*m)),
    }
}

fn kind_of(v: &PropValue) -> PropType {
    match v {
        PropValue::Bool(_) => PropType::Boolean,
        PropValue::Text(_) => PropType::Text,
        PropValue::Swap(_) => PropType::InstanceSwap,
    }
}

/// The properties of main `main` as instance node `inst` (or the main itself) shows them.
fn properties_out(doc: &Document, main: NodeId, inst: Option<NodeId>) -> Vec<PropertyOut> {
    let Some(m) = doc.get(main) else { return Vec::new() };
    let mut out: Vec<PropertyOut> = m
        .comp
        .defs
        .iter()
        .map(|d| {
            let cur = inst.and_then(|i| rf_model::prop_value(doc, i, &d.name)).unwrap_or_else(|| d.value.clone());
            PropertyOut {
                name: d.name.clone(),
                kind: kind_of(&d.value),
                value: value_out(&cur),
                default: inst.map(|_| value_out(&d.value)),
                description: d.description.clone(),
                preferred: d.preferred.iter().map(|p| format_id(*p)).collect(),
                options: Vec::new(),
            }
        })
        .collect();
    if inst.is_none_or(|i| doc.get(i).is_some_and(|n| n.origin.is_none())) {
        for (name, value, options) in rf_editor::variant_properties(doc, main) {
            let base = PropertyOut { name, kind: PropType::Variant, value: Value::String(value), default: None, description: String::new(), preferred: Vec::new(), options };
            out.push(base);
        }
    }
    out
}

/// `None` for a node outside the component system.
pub(crate) fn component_out(doc: &Document, n: &Node) -> Option<ComponentOut> {
    let origin = n.origin.map(format_id);
    let base = |role, main, origin| ComponentOut {
        role,
        main,
        origin,
        main_missing: false,
        description: String::new(),
        properties: Vec::new(),
        exposed_instances: Vec::new(),
        exposed: false,
    };
    match n.link {
        Some(ComponentLink::Main) => Some(ComponentOut {
            description: n.comp.description.clone(),
            properties: properties_out(doc, n.id, None),
            ..base(ComponentRole::Main, None, None)
        }),
        Some(ComponentLink::Instance { main }) => Some(ComponentOut {
            main_missing: doc.get(main).is_none(),
            properties: properties_out(doc, main, Some(n.id)),
            exposed_instances: if n.origin.is_none() { exposed_instances(doc, n.id).into_iter().map(format_id).collect() } else { Vec::new() },
            exposed: n.comp.exposed,
            ..base(ComponentRole::Instance, Some(format_id(main)), origin)
        }),
        None => origin.map(|o| base(ComponentRole::InstanceLayer, None, Some(o))),
    }
}

/// `get_nodes`' `bound_to` field: the properties a main's layer follows.
pub(crate) fn bound_out(n: &Node) -> Vec<String> {
    n.comp.binds.clone()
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
        t("edit_component_property", EDIT_PROPERTY, schema::<EditPropertyParams>(), edit(true, false)),
        t("bind_component_property", BIND_PROPERTY, schema::<BindPropertyParams>(), edit(false, true)),
        t("set_instance_properties", SET_VALUES, schema::<SetValuesParams>(), edit(false, true)),
        t("set_component_info", SET_INFO, schema::<SetInfoParams>(), edit(false, true)),
        t("push_to_main", PUSH, schema::<IdParams>(), edit(false, false)),
        t("restore_main", RESTORE, schema::<IdParams>(), edit(false, false)),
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
        "edit_component_property" => run(name, args, |p: EditPropertyParams| ctx.edit_component_property(&p)),
        "bind_component_property" => run(name, args, |p: BindPropertyParams| ctx.bind_component_property(&p)),
        "set_instance_properties" => run(name, args, |p: SetValuesParams| ctx.set_instance_properties(&p)),
        "set_component_info" => run(name, args, |p: SetInfoParams| ctx.set_component_info(&p)),
        "push_to_main" => run(name, args, |p: IdParams| ctx.push_to_main(&p)),
        "restore_main" => run(name, args, |p: IdParams| ctx.restore_main(&p)),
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
        ComponentError::MainMissing => "restore_main brings the main component back",
        ComponentError::MainExists => "get_nodes shows component.main of the instance",
        ComponentError::BadProperty => "get_nodes shows component.properties (names, types) of the main or instance",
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

impl Ctx<'_> {
    /// `v` as a value of `like`'s type.
    fn prop_value(&self, like: PropType, v: &Value) -> ToolResult<PropValue> {
        let bad = || ToolError::new(format!("{v} is not a {like:?} value"), "boolean: true/false; text: a string; instance_swap: a main component id");
        Ok(match (like, v) {
            (PropType::Boolean, Value::Bool(b)) => PropValue::Bool(*b),
            (PropType::Text | PropType::Variant, Value::String(t)) => PropValue::Text(t.clone()),
            (PropType::InstanceSwap, Value::String(s)) => PropValue::Swap(self.node(s, false)?),
            _ => return Err(bad()),
        })
    }

    fn mains(&self, ids: &Option<Vec<String>>) -> ToolResult<Vec<NodeId>> {
        ids.iter().flatten().map(|s| self.node(s, false)).collect()
    }

    pub fn edit_component_property(&mut self, p: &EditPropertyParams) -> ToolResult<Done> {
        let main = self.node(&p.main, false)?;
        let old = self.doc().get(main).and_then(|m| m.comp.def(&p.name)).cloned();
        match p.action {
            PropAction::Add => {
                let kind = p.kind.filter(|k| *k != PropType::Variant).ok_or_else(|| ToolError::new("add needs a type", "boolean, text or instance_swap"))?;
                let layer = p.layer.as_deref().map(|l| self.node(l, false)).transpose()?;
                let value = match &p.default {
                    Some(v) => self.prop_value(kind, v)?,
                    None if layer.is_some() || kind != PropType::InstanceSwap => match kind {
                        PropType::Boolean => PropValue::Bool(true),
                        PropType::InstanceSwap => PropValue::Swap(main),
                        _ => PropValue::Text(String::new()),
                    },
                    None => return Err(ToolError::new("an instance_swap property needs a default", "pass a main component id, or a layer")),
                };
                let mut def = PropDef::new(p.name.clone(), value);
                def.description = p.description.clone().unwrap_or_default();
                def.preferred = self.mains(&p.preferred)?;
                self.edit("Add component property", |s| s.ed.add_property(main, def, layer).map_err(component_err))?;
            }
            PropAction::Edit => {
                let mut def = old.ok_or_else(|| component_err(ComponentError::BadProperty))?;
                if let Some(v) = &p.default {
                    def.value = self.prop_value(kind_of(&def.value), v)?;
                }
                if let Some(n) = &p.new_name {
                    def.name.clone_from(n);
                }
                if let Some(d) = &p.description {
                    def.description.clone_from(d);
                }
                if p.preferred.is_some() {
                    def.preferred = self.mains(&p.preferred)?;
                }
                self.edit("Edit component property", |s| s.ed.edit_property(main, &p.name, def).map_err(component_err))?;
            }
            PropAction::Remove => self.edit("Remove component property", |s| s.ed.remove_property(main, &p.name).map_err(component_err))?,
        }
        Ok(Done { ok: true })
    }

    pub fn bind_component_property(&mut self, p: &BindPropertyParams) -> ToolResult<Done> {
        let layer = self.node(&p.layer, false)?;
        self.edit("Bind component property", |s| s.ed.bind_property(layer, &p.name, p.bind.unwrap_or(true)).map_err(component_err))?;
        Ok(Done { ok: true })
    }

    pub fn set_instance_properties(&mut self, p: &SetValuesParams) -> ToolResult<Done> {
        let id = self.node(&p.id, false)?;
        let doc = self.doc();
        let main = doc.get(id).and_then(|n| n.link).and_then(ComponentLink::main).ok_or_else(|| component_err(ComponentError::NotInstance))?;
        let props = properties_out(doc, main, Some(id));
        let mut values = Vec::new();
        for (name, v) in &p.values {
            let kind = props.iter().find(|q| q.name == *name).map(|q| q.kind).ok_or_else(|| component_err(ComponentError::BadProperty))?;
            values.push((name.clone(), if v.is_null() { None } else { Some(self.prop_value(kind, v)?) }));
        }
        self.edit("Set instance properties", |s| {
            values.into_iter().try_for_each(|(name, v)| s.ed.set_property_value(id, &name, v).map_err(component_err))
        })?;
        Ok(Done { ok: true })
    }

    pub fn set_component_info(&mut self, p: &SetInfoParams) -> ToolResult<Done> {
        let id = self.node(&p.id, false)?;
        self.edit("Set component info", |s| {
            if let Some(d) = &p.description {
                s.ed.set_component_description(id, d).map_err(component_err)?;
            }
            if let Some(on) = p.exposed {
                s.ed.set_exposed(id, on).map_err(component_err)?;
            }
            Ok(())
        })?;
        Ok(Done { ok: true })
    }

    pub fn push_to_main(&mut self, p: &IdParams) -> ToolResult<Done> {
        let id = self.node(&p.id, false)?;
        self.edit("Push changes to main", |s| s.ed.push_to_main(id).map_err(component_err))?;
        Ok(Done { ok: true })
    }

    pub fn restore_main(&mut self, p: &IdParams) -> ToolResult<ComponentCreated> {
        let id = self.node(&p.id, false)?;
        let main = self.edit("Restore main component", |s| s.ed.restore_main(id).map_err(component_err))?;
        Ok(self.created(main))
    }
}
