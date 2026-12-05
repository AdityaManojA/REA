//! Variable tools (wave 4, part 4): list_variables, set_variable, bind_variable, set_mode;
//! wave 8: aliases, scopes, style colours (bind_style_color) and design-token JSON
//! (export_variables_json, import_variables_json).
//!
//! Collections, modes and variables are named; every name is unique where it is looked up, so
//! tools take a name or an id ("1:23") and report both. Values are JSON: a colour is
//! "#RRGGBB" or "#RRGGBBAA", a number, a string or a boolean.

use std::collections::BTreeMap;

use rf_editor::VariableError;
use rf_model::{
    BindField, CollectionId, ModeId, NodeId, PaddingSide, StyleId, VarKind, VarScope, VarValue, Variable, VariableCollection, VariableId,
};
use rf_io::Tokens;
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::dispatch::{edit, schema, Mode, ToolOutput, ToolSpec, READ};
use crate::{check_name, err, NoParams, format_color, format_id, parse_color, parse_id, round3, Ctx, ToolError, ToolResult};

const LIST_VARIABLES: &str = "List the document's variable collections with their modes and variables (type and the value in \
every mode, colours as hex), the layers bound to variables (node, field, variable) and the frames that chose a mode. \
Variables hold values that bound properties follow: change a value or switch a frame's mode and every bound property updates.";
const SET_VARIABLE: &str = concat!(
    "Create or update a variable. collection: a collection's name or id (a name nobody has creates the collection). ",
    "modes: names to make sure exist, in order (new collections start with one mode, renamed to the first name). ",
    "name: the variable's name or id. type: color | number | string | boolean (needed to create; must match when it ",
    "exists). value: set in every mode; values: {mode name: value}, setting just those modes (others keep theirs, new ",
    "variables start at value, else the type's default: black, 0, \"\", false). Colours \"#RRGGBB\"; opacity variables are 0..1. ",
    "Bound properties update at once. One undo step; returns the ids."
);
const BIND_STYLE_COLOR: &str = "Bind the solid colour at index (default 0) of a paint style, or of a shadow of an effect style, to a colour \
variable, or unbind it (unbind: true; the colour stays). Layers using the style show the variable's value for their own \
mode, and follow when it changes. style: the style's id (list_styles). variable: name or id (collection: when the name \
is ambiguous). A hand edit of that colour in the style drops the binding. One undo step.";
const EXPORT_VARIABLES_JSON: &str = "Export a variable collection as JSON design tokens (W3C Design Tokens format): the modes are the \
top-level keys, each holding the same tree of tokens ({\"$type\",\"$value\"}); a / in a variable name nests groups, an alias is \
\"{group.name}\" (\"{Collection.group.name}\" for another collection), and $extensions.rf keeps the collection name, the \
modes' order (the first is the default) and scopes. Colours are #RRGGBB[AA]. Returns the file's text in json.";
const IMPORT_VARIABLES_JSON: &str = "Import JSON design tokens (what export_variables_json writes; also plain W3C token files whose \
top-level keys are modes) into the collection named collection (default: the name in the file; made when missing). \
Modes and variables are matched by name: values replace the old ones, new modes and variables are added, a type change is \
refused. Types: color, number, dimension, string, boolean. Bound properties update at once. One undo step; all or nothing.";
const BIND_VARIABLE: &str = concat!(
    "Bind a property of layers (ids) to a variable, or unbind it. field: fill | stroke (solid paints; index picks which, ",
    "default 0) | width | height | gap | padding_left | padding_top | padding_right | padding_bottom (frames; written when ",
    "the frame has auto layout) | corner_radius | opacity (0..1) | stroke_width | font_size | text (content) | visible. ",
    "variable: name or id of a variable of the matching type (collection: its collection's name or id when the name is ",
    "ambiguous); unbind: true removes the binding instead (the property keeps its value). Binding writes the variable's ",
    "value for the layer's mode into the property, and a bound property keeps following the variable. One undo step."
);
const SET_MODE: &str = "Choose which mode of a collection frames (ids) use; everything inside uses it unless it chose its own. \
mode: a mode's name or id; null or absent = inherit from the parent (the first mode at the top). Bound properties update at \
once. One undo step.";

pub(crate) fn tools(_mode: Mode) -> Vec<ToolSpec> {
    let t = |name, description, input_schema, annotations| ToolSpec { name, description, input_schema, annotations };
    vec![
        t("list_variables", LIST_VARIABLES, schema::<NoParams>(), READ),
        t("set_variable", SET_VARIABLE, schema::<SetVariableParams>(), edit(false, true)),
        t("bind_variable", BIND_VARIABLE, schema::<BindVariableParams>(), edit(false, true)),
        t("set_mode", SET_MODE, schema::<SetModeParams>(), edit(false, true)),
        t("bind_style_color", BIND_STYLE_COLOR, schema::<BindStyleColorParams>(), edit(false, true)),
        t("export_variables_json", EXPORT_VARIABLES_JSON, schema::<ExportVariablesParams>(), READ),
        t("import_variables_json", IMPORT_VARIABLES_JSON, schema::<ImportVariablesParams>(), edit(false, true)),
    ]
}

/// Runs tool `name` when it is one of `tools`; otherwise hands `args` back.
pub(crate) fn call(ctx: &mut Ctx<'_>, name: &str, args: Value) -> Result<ToolOutput, Value> {
    use crate::dispatch::parse;
    Ok(match name {
        "list_variables" => match parse::<NoParams>(name, args) {
            Ok(_) => ToolOutput::json(Ok(ctx.list_variables())),
            Err(e) => ToolOutput::error(&e),
        },
        "set_variable" => ToolOutput::json(parse::<SetVariableParams>(name, args).and_then(|p| ctx.set_variable(&p))),
        "bind_variable" => ToolOutput::json(parse::<BindVariableParams>(name, args).and_then(|p| ctx.bind_variable(&p))),
        "set_mode" => ToolOutput::json(parse::<SetModeParams>(name, args).and_then(|p| ctx.set_mode(&p))),
        "bind_style_color" => ToolOutput::json(parse::<BindStyleColorParams>(name, args).and_then(|p| ctx.bind_style_color(&p))),
        "export_variables_json" => ToolOutput::json(parse::<ExportVariablesParams>(name, args).and_then(|p| ctx.export_variables_json(&p))),
        "import_variables_json" => ToolOutput::json(parse::<ImportVariablesParams>(name, args).and_then(|p| ctx.import_variables_json(&p))),
        _ => return Err(args),
    })
}

// ---- parameters and results ----


#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize, Serialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub(crate) enum VarType {
    Color,
    Number,
    String,
    Boolean,
}

impl VarType {
    fn kind(self) -> VarKind {
        match self {
            VarType::Color => VarKind::Color,
            VarType::Number => VarKind::Number,
            VarType::String => VarKind::String,
            VarType::Boolean => VarKind::Boolean,
        }
    }

    fn of(kind: VarKind) -> Self {
        match kind {
            VarKind::Color => VarType::Color,
            VarKind::Number => VarType::Number,
            VarKind::String => VarType::String,
            VarKind::Boolean => VarType::Boolean,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub(crate) struct SetVariableParams {
    /// A collection's name or id; a name nobody has creates the collection.
    collection: String,
    /// Mode names that must exist, in order.
    modes: Option<Vec<String>>,
    /// The variable's name or id.
    name: String,
    /// Needed to create; must match an existing variable.
    #[serde(rename = "type")]
    kind: Option<VarType>,
    /// Set in every mode.
    value: Option<Value>,
    /// Mode name (or id) to value; only those modes change.
    values: Option<BTreeMap<String, Value>>,
    /// Mode name (or id) to the variable (name or id) its value follows, or null to give the mode its own value
    /// back. Same type; a chain may not lead back to this variable.
    aliases: Option<BTreeMap<String, Option<String>>>,
    /// The target variables' collection (name or id) when a name exists in several; default: this collection first.
    alias_collection: Option<String>,
    /// What the variable may be bound to: fill, stroke, size, spacing, corner_radius, opacity, stroke_width, text, visible,
    /// effect. [] = anything of its type.
    scopes: Option<Vec<String>>,
}

#[derive(Debug, Clone, PartialEq, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub(crate) struct BindStyleColorParams {
    /// The paint or effect style's id.
    style: String,
    /// Which paint or shadow (default 0).
    index: Option<usize>,
    /// The colour variable's name or id; needed unless unbind is true.
    variable: Option<String>,
    /// Its collection's name or id, when the name exists in several.
    collection: Option<String>,
    unbind: Option<bool>,
}

#[derive(Debug, Clone, PartialEq, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub(crate) struct ExportVariablesParams {
    /// The collection's name or id.
    collection: String,
}

#[derive(Debug, Clone, PartialEq, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub(crate) struct ImportVariablesParams {
    /// The token file's text.
    json: String,
    /// The collection to import into; default the name in the file.
    collection: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub(crate) enum FieldName {
    Fill,
    Stroke,
    Width,
    Height,
    Gap,
    PaddingLeft,
    PaddingTop,
    PaddingRight,
    PaddingBottom,
    CornerRadius,
    Opacity,
    StrokeWidth,
    FontSize,
    Text,
    Visible,
}

impl FieldName {
    fn field(self, index: usize) -> BindField {
        match self {
            FieldName::Fill => BindField::Fill(index),
            FieldName::Stroke => BindField::Stroke(index),
            FieldName::Width => BindField::Width,
            FieldName::Height => BindField::Height,
            FieldName::Gap => BindField::Gap,
            FieldName::PaddingLeft => BindField::Padding(PaddingSide::Left),
            FieldName::PaddingTop => BindField::Padding(PaddingSide::Top),
            FieldName::PaddingRight => BindField::Padding(PaddingSide::Right),
            FieldName::PaddingBottom => BindField::Padding(PaddingSide::Bottom),
            FieldName::CornerRadius => BindField::CornerRadius,
            FieldName::Opacity => BindField::Opacity,
            FieldName::StrokeWidth => BindField::StrokeWidth,
            FieldName::FontSize => BindField::FontSize,
            FieldName::Text => BindField::TextContent,
            FieldName::Visible => BindField::Visible,
        }
    }
}

fn field_name(f: BindField) -> String {
    match f {
        BindField::Fill(i) => format!("fill[{i}]"),
        BindField::Stroke(i) => format!("stroke[{i}]"),
        BindField::Width => "width".into(),
        BindField::Height => "height".into(),
        BindField::Gap => "gap".into(),
        BindField::Padding(PaddingSide::Left) => "padding_left".into(),
        BindField::Padding(PaddingSide::Top) => "padding_top".into(),
        BindField::Padding(PaddingSide::Right) => "padding_right".into(),
        BindField::Padding(PaddingSide::Bottom) => "padding_bottom".into(),
        BindField::CornerRadius => "corner_radius".into(),
        BindField::Opacity => "opacity".into(),
        BindField::StrokeWidth => "stroke_width".into(),
        BindField::FontSize => "font_size".into(),
        BindField::TextContent => "text".into(),
        BindField::Visible => "visible".into(),
    }
}

#[derive(Debug, Clone, PartialEq, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub(crate) struct BindVariableParams {
    /// Layers to change (1..=100).
    ids: Vec<String>,
    field: FieldName,
    /// Which fill or stroke (default 0); only for fill and stroke.
    index: Option<usize>,
    /// The variable's name or id; needed unless unbind is true.
    variable: Option<String>,
    /// Its collection's name or id, when the variable's name exists in several.
    collection: Option<String>,
    /// Remove the binding instead.
    unbind: Option<bool>,
}

#[derive(Debug, Clone, PartialEq, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub(crate) struct SetModeParams {
    /// Frames to change (1..=100).
    ids: Vec<String>,
    /// The collection's name or id.
    collection: String,
    /// A mode's name or id; null or absent inherits.
    mode: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, JsonSchema)]
pub(crate) struct ModeOut {
    id: String,
    name: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, JsonSchema)]
pub(crate) struct VariableOut {
    id: String,
    name: String,
    #[serde(rename = "type")]
    kind: VarType,
    /// Mode name to value (for an aliased mode: the value it resolves to).
    values: BTreeMap<String, Value>,
    /// Mode name to the variable it follows.
    #[serde(skip_serializing_if = "BTreeMap::is_empty")]
    aliases: BTreeMap<String, AliasOut>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    scopes: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, JsonSchema)]
pub(crate) struct AliasOut {
    variable: String,
    name: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, JsonSchema)]
pub(crate) struct StyleBindingOut {
    style: String,
    index: usize,
    variable: String,
    name: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, JsonSchema)]
pub(crate) struct StyleColorBound {
    style: String,
    index: usize,
    /// The variable id, absent when unbound.
    variable: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, JsonSchema)]
pub(crate) struct TokensOut {
    collection: String,
    /// The token file's text.
    json: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, JsonSchema)]
pub(crate) struct TokensImported {
    collection: String,
    variables: usize,
    modes: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, JsonSchema)]
pub(crate) struct CollectionOut {
    id: String,
    name: String,
    modes: Vec<ModeOut>,
    variables: Vec<VariableOut>,
}

#[derive(Debug, Clone, PartialEq, Serialize, JsonSchema)]
pub(crate) struct BindingOut {
    node: String,
    field: String,
    variable: String,
    /// The variable's name, for reading.
    name: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, JsonSchema)]
pub(crate) struct FrameModeOut {
    node: String,
    collection: String,
    mode: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, JsonSchema)]
pub(crate) struct VariablesOut {
    collections: Vec<CollectionOut>,
    bindings: Vec<BindingOut>,
    frame_modes: Vec<FrameModeOut>,
    /// Style colours bound to variables.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    style_bindings: Vec<StyleBindingOut>,
}

#[derive(Debug, Clone, PartialEq, Serialize, JsonSchema)]
pub(crate) struct VariableSet {
    collection: String,
    variable: String,
    created: bool,
    modes: Vec<ModeOut>,
}

#[derive(Debug, Clone, PartialEq, Serialize, JsonSchema)]
pub(crate) struct Changed {
    /// How many layers changed.
    changed: usize,
}

// ---- conversions ----

fn value_out(v: &VarValue) -> Value {
    match v {
        VarValue::Color(c) => Value::String(format_color(*c)),
        VarValue::Number(n) => serde_json::json!(round3(*n)),
        VarValue::String(s) => Value::String(s.clone()),
        VarValue::Boolean(b) => Value::Bool(*b),
    }
}

fn value_in(what: &str, kind: VarKind, v: &Value) -> ToolResult<VarValue> {
    let bad = |want: &str, hint: &str| err(format!("{what}: expected {want}, got {}", short(v)), hint.to_string());
    match kind {
        VarKind::Color => match v.as_str() {
            Some(s) => parse_color(s).map(VarValue::Color),
            None => bad("a colour string", "use \"#RRGGBB\" or \"#RRGGBBAA\""),
        },
        VarKind::Number => match v.as_f64().filter(|n| n.is_finite()) {
            Some(n) => Ok(VarValue::Number(n)),
            None => bad("a finite number", "pass a JSON number"),
        },
        VarKind::String => match v.as_str() {
            Some(s) => Ok(VarValue::String(s.to_string())),
            None => bad("a string", "pass a JSON string"),
        },
        VarKind::Boolean => match v.as_bool() {
            Some(b) => Ok(VarValue::Boolean(b)),
            None => bad("true or false", "pass a JSON boolean"),
        },
    }
}

fn short(v: &Value) -> String {
    let s = v.to_string();
    if s.chars().count() > 30 { format!("{}…", s.chars().take(30).collect::<String>()) } else { s }
}

fn verr(e: VariableError) -> ToolError {
    let hint = match &e {
        VariableError::Busy => "wait a moment and retry the call",
        VariableError::NoCollection | VariableError::NoVariable | VariableError::NoMode => "list_variables shows what exists",
        VariableError::NoNode => "ids come from get_tree; pages and the root cannot be bound",
        VariableError::BadName => "use 1..=200 characters without control characters",
        VariableError::DuplicateName => "pick another name or update the existing one",
        VariableError::LastMode => "a collection keeps at least one mode",
        VariableError::Limit(_) => "remove some in the app first",
        VariableError::TypeMismatch { .. } => "the variable's type must match the property (colour for fills and strokes, number for sizes, string for text, boolean for visible)",
        VariableError::InvalidValue => "use finite numbers and colours with channels in 0..=1",
        VariableError::NotBindable(_) => "choose a property the layer has (get_nodes shows its fills, strokes and kind)",
        VariableError::OutOfScope(_) => "change the variable's scopes with set_variable (scopes) or pick another variable",
        VariableError::AliasCycle => "alias a variable that does not (indirectly) follow this one",
        VariableError::UnknownAlias(_) => "name a variable of the file's collection (group/name) or Collection/group/name",
        VariableError::NotBindableColor => "list_styles shows the style's paints; only solid paints and shadows have a colour",
    };
    ToolError::new(e.to_string(), hint)
}

fn mode_out(c: &VariableCollection) -> Vec<ModeOut> {
    c.modes.iter().map(|m| ModeOut { id: format_id(m.id.0), name: m.name.clone() }).collect()
}

fn variable_out(data: &rf_model::DocData, c: &VariableCollection, v: &Variable) -> VariableOut {
    let values = c.modes.iter().filter_map(|m| Some((m.name.clone(), value_out(v.values.get(&m.id)?)))).collect();
    let aliases = c
        .modes
        .iter()
        .filter_map(|m| {
            let t = v.aliases.get(&m.id)?;
            let name = data.variable(*t).map(|(tc, tv)| format!("{}/{}", tc.name, tv.name)).unwrap_or_default();
            Some((m.name.clone(), AliasOut { variable: format_id(t.0), name }))
        })
        .collect();
    let scopes = v.scopes.iter().map(|s| s.name().to_string()).collect();
    VariableOut { id: format_id(v.id.0), name: v.name.clone(), kind: VarType::of(v.kind), values, aliases, scopes }
}

impl Ctx<'_> {
    pub(crate) fn list_variables(&self) -> VariablesOut {
        let doc = self.doc();
        let data = doc.data();
        let collections = data
            .variables
            .iter()
            .map(|c| CollectionOut {
                id: format_id(c.id.0),
                name: c.name.clone(),
                modes: mode_out(c),
                variables: c.variables.iter().map(|v| variable_out(data, c, v)).collect(),
            })
            .collect();
        let (mut bindings, mut frame_modes) = (Vec::new(), Vec::new());
        let mut stack = vec![doc.root()];
        while let Some(id) = stack.pop() {
            stack.extend(doc.children(id).iter().rev());
            let Some(n) = doc.get(id) else { continue };
            for (f, v) in &n.bindings {
                let name = data.variable(*v).map(|(_, v)| v.name.clone()).unwrap_or_default();
                bindings.push(BindingOut { node: format_id(id), field: field_name(*f), variable: format_id(v.0), name });
            }
            for (c, m) in &n.var_modes {
                let Some(col) = data.collection(*c) else { continue };
                let mode = col.modes.iter().find(|x| x.id == *m).map(|x| x.name.clone()).unwrap_or_default();
                frame_modes.push(FrameModeOut { node: format_id(id), collection: col.name.clone(), mode });
            }
        }
        let style_bindings = data
            .styles
            .values()
            .flat_map(|st| {
                st.bindings.iter().map(|(i, v)| {
                    let name = data.variable(*v).map(|(_, v)| v.name.clone()).unwrap_or_default();
                    StyleBindingOut { style: format_id(st.id.0), index: *i, variable: format_id(v.0), name }
                })
            })
            .collect();
        VariablesOut { collections, bindings, frame_modes, style_bindings }
    }

    fn collection_ref(&self, r: &str) -> ToolResult<CollectionId> {
        let data = self.doc().data();
        data.variables
            .iter()
            .find(|c| c.name == r)
            .map(|c| c.id)
            .or_else(|| parse_id(r).ok().map(CollectionId).filter(|id| data.collection(*id).is_some()))
            .ok_or_else(|| ToolError::new(format!("no variable collection {r:?}"), "list_variables shows the collections' names and ids"))
    }

    fn mode_ref(&self, c: CollectionId, r: &str) -> ToolResult<ModeId> {
        let col = self.doc().data().collection(c).ok_or_else(|| ToolError::new("no such collection", "list_variables"))?;
        col.modes
            .iter()
            .find(|m| m.name == r)
            .map(|m| m.id)
            .or_else(|| parse_id(r).ok().map(ModeId).filter(|id| col.has_mode(*id)))
            .ok_or_else(|| {
                let names: Vec<&str> = col.modes.iter().map(|m| m.name.as_str()).collect();
                ToolError::new(format!("collection {:?} has no mode {r:?}", col.name), format!("its modes are {names:?}"))
            })
    }

    /// The variable named or numbered `r`, in `collection` when given, else anywhere
    /// (refused when the name exists in several collections).
    fn variable_ref(&self, collection: Option<&str>, r: &str) -> ToolResult<VariableId> {
        let data = self.doc().data();
        let only = collection.map(|c| self.collection_ref(c)).transpose()?;
        let mut hits: Vec<VariableId> = data
            .variables
            .iter()
            .filter(|c| only.is_none_or(|o| o == c.id))
            .flat_map(|c| c.variables.iter().filter(|v| v.name == r).map(|v| v.id))
            .collect();
        if hits.is_empty() {
            let by_id = parse_id(r).ok().map(VariableId).filter(|id| data.variable(*id).is_some_and(|(c, _)| only.is_none_or(|o| o == c.id)));
            hits.extend(by_id);
        }
        match hits.as_slice() {
            [one] => Ok(*one),
            [] => err(format!("no variable {r:?}"), "list_variables shows the variables' names and ids"),
            _ => err(format!("several collections have a variable named {r:?}"), "pass collection to pick one"),
        }
    }

    pub(crate) fn set_variable(&mut self, p: &SetVariableParams) -> ToolResult<VariableSet> {
        if p.value.is_some() && p.values.is_some() {
            return err("value and values are both given", "use value for every mode or values for chosen modes");
        }
        let names: Vec<String> = p.modes.iter().flatten().map(|m| check_name(m)).collect::<ToolResult<_>>()?;
        let (cname, vname) = (check_name(&p.collection)?, check_name(&p.name)?);
        self.edit("Set variable", |s| {
            let existing = s.collection_ref(&cname).ok();
            if existing.is_none() && parse_id(&cname).is_ok() {
                return err(format!("no variable collection {cname:?}"), "list_variables shows the collections' ids; a new collection needs a name");
            }
            let new_collection = existing.is_none();
            let c = match existing {
                Some(c) => c,
                None => {
                    let (c, first) = s.ed.create_collection(&cname).map_err(verr)?;
                    if let Some(n) = names.first() {
                        s.ed.rename_mode(c, first, n).map_err(verr)?;
                    }
                    c
                }
            };
            for n in names.iter().skip(usize::from(new_collection)) {
                let have = s.doc().data().collection(c).is_some_and(|col| col.modes.iter().any(|m| m.name == *n));
                if !have {
                    s.ed.add_mode(c, n).map_err(verr)?;
                }
            }
            let found = s.variable_ref(Some(&cname), &vname).ok().filter(|_| !new_collection);
            let (v, created) = match found {
                Some(v) => {
                    let have = s.doc().data().variable(v).map(|(_, v)| v.kind).ok_or_else(|| ToolError::new("no such variable", "list_variables"))?;
                    if let Some(k) = p.kind.map(VarType::kind).filter(|k| *k != have) {
                        return err(format!("{vname:?} is a {have:?} variable, not {k:?}"), "omit type or use the variable's type");
                    }
                    (v, false)
                }
                None => {
                    let kind = p.kind.ok_or_else(|| ToolError::new(format!("no variable {vname:?} in {cname:?}"), "pass type to create it"))?.kind();
                    let init = p.value.as_ref().map(|v| value_in("value", kind, v)).transpose()?;
                    (s.ed.create_variable(c, &vname, kind, init).map_err(verr)?, true)
                }
            };
            let kind = s.doc().data().variable(v).map(|(_, v)| v.kind).ok_or_else(|| ToolError::new("no such variable", "list_variables"))?;
            let modes: Vec<ModeId> = s.doc().data().collection(c).map(|col| col.modes.iter().map(|m| m.id).collect()).unwrap_or_default();
            let mut sets: Vec<(ModeId, VarValue)> = Vec::new();
            if let Some(val) = p.value.as_ref().filter(|_| !created) {
                let value = value_in("value", kind, val)?;
                sets.extend(modes.iter().map(|m| (*m, value.clone())));
            }
            for (name, val) in p.values.iter().flatten() {
                sets.push((s.mode_ref(c, name)?, value_in(&format!("values[{name:?}]"), kind, val)?));
            }
            for (m, value) in sets {
                s.ed.set_variable_value(v, m, value).map_err(verr)?;
            }
            for (mode, target) in p.aliases.iter().flatten() {
                let m = s.mode_ref(c, mode)?;
                let t = match target {
                    None => None,
                    Some(t) => Some(match &p.alias_collection {
                        Some(ac) => s.variable_ref(Some(ac), t)?,
                        None => s.variable_ref(Some(&cname), t).or_else(|_| s.variable_ref(None, t))?,
                    }),
                };
                s.ed.set_variable_alias(v, m, t).map_err(verr)?;
            }
            if let Some(names) = &p.scopes {
                let scopes: Vec<VarScope> = names
                    .iter()
                    .map(|n| VarScope::from_name(n).ok_or_else(|| ToolError::new(format!("unknown scope {n:?}"), format!("scopes are {:?}", VarScope::ALL.map(VarScope::name)))))
                    .collect::<ToolResult<_>>()?;
                s.ed.set_variable_scopes(v, &scopes).map_err(verr)?;
            }
            let col = s.doc().data().collection(c).ok_or_else(|| ToolError::new("no such collection", "list_variables"))?;
            Ok(VariableSet { collection: format_id(c.0), variable: format_id(v.0), created, modes: mode_out(col) })
        })
    }

    fn node_ids(&self, ids: &[String]) -> ToolResult<Vec<NodeId>> {
        if ids.is_empty() || ids.len() > 100 {
            return err(format!("ids has {} entries", ids.len()), "pass 1..=100 ids");
        }
        ids.iter().map(|s| parse_id(s)).collect()
    }

    pub(crate) fn bind_variable(&mut self, p: &BindVariableParams) -> ToolResult<Changed> {
        let ids = self.node_ids(&p.ids)?;
        if p.index.is_some() && !matches!(p.field, FieldName::Fill | FieldName::Stroke) {
            return err("index only applies to fill and stroke", "remove index");
        }
        let field = p.field.field(p.index.unwrap_or(0));
        if p.unbind.unwrap_or(false) {
            if p.variable.is_some() {
                return err("unbind and variable are both given", "use one of them");
            }
            return self.edit("Unbind variable", |s| s.ed.unbind(&ids, field).map(|changed| Changed { changed }).map_err(verr));
        }
        let Some(name) = &p.variable else { return err("variable is missing", "name the variable to bind, or pass unbind: true") };
        let v = self.variable_ref(p.collection.as_deref(), name)?;
        self.edit("Bind variable", |s| s.ed.bind(&ids, field, v).map(|changed| Changed { changed }).map_err(verr))
    }

    pub(crate) fn set_mode(&mut self, p: &SetModeParams) -> ToolResult<Changed> {
        let ids = self.node_ids(&p.ids)?;
        let c = self.collection_ref(&p.collection)?;
        let mode = p.mode.as_deref().map(|m| self.mode_ref(c, m)).transpose()?;
        self.edit("Set mode", |s| s.ed.set_frame_mode(&ids, c, mode).map(|changed| Changed { changed }).map_err(verr))
    }

    pub(crate) fn bind_style_color(&mut self, p: &BindStyleColorParams) -> ToolResult<StyleColorBound> {
        let style = StyleId(parse_id(&p.style).map_err(|_| ToolError::new(format!("malformed style id {:?}", crate::truncate(&p.style, 40)), "style ids look like \"1:23\"; list_styles gives them"))?);
        let index = p.index.unwrap_or(0);
        let variable = if p.unbind.unwrap_or(false) {
            if p.variable.is_some() {
                return err("unbind and variable are both given", "use one of them");
            }
            None
        } else {
            let Some(name) = &p.variable else { return err("variable is missing", "name the variable to bind, or pass unbind: true") };
            Some(self.variable_ref(p.collection.as_deref(), name)?)
        };
        self.edit("Bind style colour", |s| {
            s.ed.bind_style_color(style, index, variable).map_err(verr)?;
            Ok(StyleColorBound { style: format_id(style.0), index, variable: variable.map(|v| format_id(v.0)) })
        })
    }

    pub(crate) fn export_variables_json(&self, p: &ExportVariablesParams) -> ToolResult<TokensOut> {
        let c = self.collection_ref(&p.collection)?;
        let data = self.doc().data();
        let col = data.collection(c).ok_or_else(|| ToolError::new("no such collection", "list_variables"))?;
        let json = rf_io::export_tokens(col, data).map_err(|e| ToolError::new(e.to_string(), "rename the variables or groups so every name is a token path"))?;
        Ok(TokensOut { collection: col.name.clone(), json })
    }

    pub(crate) fn import_variables_json(&mut self, p: &ImportVariablesParams) -> ToolResult<TokensImported> {
        let Tokens { collection: name, modes, variables: vars } = rf_io::parse_tokens(&p.json).map_err(|e| ToolError::new(e.to_string(), "pass the text of a JSON token file: modes as top-level keys, tokens with $type and $value"))?;
        let Some(name) = p.collection.clone().or(name) else {
            return err("the file names no collection", "pass collection");
        };
        let name = check_name(&name)?;
        self.edit("Import variables", |s| {
            let c = s.ed.import_variables(&name, &modes, &vars).map_err(verr)?;
            Ok(TokensImported { collection: format_id(c.0), variables: vars.len(), modes })
        })
    }
}
