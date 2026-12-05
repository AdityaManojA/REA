//! Variable commands (wave 4, part 4): collections, modes, variables and their values,
//! bindings of node properties, and a frame's mode per collection.
//!
//! Every command is one undo step: the new document data (`Op::SetDocData`) plus the node
//! changes it needs (`Op::SetNode`: bindings or modes that name something deleted), then the
//! settle pass (stage 3, `settle/variables.rs`) writes the resulting values into the bound
//! fields in the same step. A refused command changes nothing.

use std::fmt;

use rf_model::{
    BindField, CollectionId, Color, DocData, Document, ImportValue, ImportVariable, Mode, ModeId, Node, NodeId, NodeKind, NodeProps,
    Paint, StyleId, StyleValue, VarKind, VarScope, VarValue, Variable, VariableCollection, VariableId, MAX_COLLECTIONS, MAX_MODES, MAX_VARIABLES, MAX_VARIABLE_NAME_CHARS,
};
use rf_scene::is_page_or_root;

use crate::{structure, Editor, Op};

/// Why a variable command was refused.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum VariableError {
    /// A drag or text edit is in progress.
    Busy,
    NoCollection,
    NoMode,
    NoVariable,
    NoNode,
    /// Names are 1..=`MAX_VARIABLE_NAME_CHARS` characters without control characters.
    BadName,
    /// Another collection, mode (of the collection) or variable (of the collection) has it.
    DuplicateName,
    /// A collection keeps at least one mode.
    LastMode,
    /// A limit (collections, modes or variables) is reached.
    Limit(&'static str),
    /// The value or variable is not of the type the variable or field takes.
    TypeMismatch { expected: VarKind, got: VarKind },
    /// A number that is not finite, a colour channel outside 0..=1, text that is too long.
    InvalidValue,
    /// The node cannot have this property bound (why).
    NotBindable(&'static str),
    /// The variable's scopes leave out this property.
    OutOfScope(VarScope),
    /// The alias would lead back to the variable itself.
    AliasCycle,
    /// An imported alias names no variable.
    UnknownAlias(String),
    /// The style has no solid colour at that index.
    NotBindableColor,
}

impl fmt::Display for VariableError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            VariableError::Busy => write!(f, "a drag or text edit is in progress"),
            VariableError::NoCollection => write!(f, "no such variable collection"),
            VariableError::NoMode => write!(f, "no such mode"),
            VariableError::NoVariable => write!(f, "no such variable"),
            VariableError::NoNode => write!(f, "no such layer (pages and the root cannot be bound)"),
            VariableError::BadName => write!(f, "names are 1..={MAX_VARIABLE_NAME_CHARS} characters without control characters"),
            VariableError::DuplicateName => write!(f, "that name is already used here"),
            VariableError::LastMode => write!(f, "a collection needs at least one mode"),
            VariableError::Limit(what) => write!(f, "{what}"),
            VariableError::TypeMismatch { expected, got } => write!(f, "expected a {expected:?} value, got {got:?}"),
            VariableError::InvalidValue => write!(f, "that value is not valid for a variable"),
            VariableError::NotBindable(why) => write!(f, "{why}"),
            VariableError::OutOfScope(s) => write!(f, "the variable's scopes do not include {}", s.name()),
            VariableError::AliasCycle => write!(f, "that alias would lead back to the variable itself"),
            VariableError::UnknownAlias(n) => write!(f, "no variable named {n:?} to alias"),
            VariableError::NotBindableColor => write!(f, "the style has no solid colour there"),
        }
    }
}

impl std::error::Error for VariableError {}

type Result<T> = std::result::Result<T, VariableError>;

/// The value a new variable of `kind` starts with.
pub fn default_value(kind: VarKind) -> VarValue {
    match kind {
        VarKind::Color => VarValue::Color(Color { r: 0.0, g: 0.0, b: 0.0, a: 1.0 }),
        VarKind::Number => VarValue::Number(0.0),
        VarKind::String => VarValue::String(String::new()),
        VarKind::Boolean => VarValue::Boolean(false),
    }
}

/// The mode `node` uses for `collection`: its own entry, else the nearest ancestor's, else the
/// collection's first mode. Entries naming a mode the collection lacks are skipped.
pub fn mode_of(doc: &Document, node: NodeId, collection: &VariableCollection) -> Option<ModeId> {
    let mut cur = Some(node);
    while let Some(n) = cur.and_then(|id| doc.get(id)) {
        if let Some(m) = n.var_modes.get(&collection.id).filter(|m| collection.has_mode(**m)) {
            return Some(*m);
        }
        cur = n.parent;
    }
    collection.modes.first().map(|m| m.id)
}

/// The value of `var` for layer `node`: its chain of aliases followed, each variable in the
/// layer's mode of its own collection.
pub(crate) fn resolve_for(doc: &Document, node: NodeId, var: VariableId) -> Option<&VarValue> {
    doc.data().resolve_var(var, &|c| mode_of(doc, node, c))
}

/// The value of `style` as layer `node` shows it: bound colours taken in the layer's mode.
pub(crate) fn style_value_for(doc: &Document, node: NodeId, style: &rf_model::Style) -> StyleValue {
    let mut v = style.value.clone();
    for (i, var) in &style.bindings {
        if let Some(VarValue::Color(c)) = resolve_for(doc, node, *var) {
            v.set_bound_color(*i, *c);
        }
    }
    v
}

/// Drops aliases and style colour bindings that point at `vars` (their values stay).
fn drop_links(data: &mut DocData, vars: &[VariableId]) {
    for v in data.variables.iter_mut().flat_map(|c| c.variables.iter_mut()) {
        v.aliases.retain(|_, t| !vars.contains(t));
    }
    for s in data.styles.values_mut() {
        s.bindings.retain(|_, v| !vars.contains(v));
    }
}

fn checked_name(name: &str) -> Result<String> {
    let t = name.trim();
    if t.is_empty() || t.chars().count() > MAX_VARIABLE_NAME_CHARS || t.chars().any(char::is_control) {
        return Err(VariableError::BadName);
    }
    Ok(t.to_string())
}

/// Every node id of the document in tree order (all pages).
pub(crate) fn node_ids(doc: &Document) -> Vec<NodeId> {
    let mut out = Vec::new();
    let mut stack = vec![doc.root()];
    while let Some(id) = stack.pop() {
        out.push(id);
        stack.extend(doc.children(id).iter().rev());
    }
    out
}

fn is_solid(p: &Paint) -> bool {
    match p {
        Paint::Solid(_) => true,
        Paint::Styled { paint, .. } => matches!(**paint, Paint::Solid(_)),
        _ => false,
    }
}

/// `Ok` when `node` can have `field` bound.
fn bindable(n: &Node, field: BindField) -> Result<()> {
    let no = |why| Err(VariableError::NotBindable(why));
    match field {
        BindField::Fill(i) if !n.fills.get(i).is_some_and(is_solid) => no("that fill is not a solid colour"),
        BindField::Stroke(i) if !n.strokes.get(i).is_some_and(|s| is_solid(&s.paint)) => no("that stroke is not a solid colour"),
        BindField::CornerRadius if !structure::has_corners(n) => no("only rectangles and frames have corner radii"),
        BindField::StrokeWidth if n.strokes.is_empty() => no("the layer has no stroke"),
        BindField::FontSize | BindField::TextContent if !matches!(n.props, NodeProps::Text(_)) => no("only text has this property"),
        BindField::Gap | BindField::Padding(_) if n.kind != NodeKind::Frame => no("only frames have auto layout"),
        _ => Ok(()),
    }
}

impl Editor {
    // ---- queries ----

    /// The mode `node` uses for `collection` (see [`mode_of`]).
    pub fn node_mode(&self, node: NodeId, collection: CollectionId) -> Option<ModeId> {
        mode_of(&self.doc, node, self.doc.data().collection(collection)?)
    }

    /// True when `field` of layer `id` can be bound (the layer has it: see `bind`).
    pub fn can_bind(&self, id: NodeId, field: BindField) -> bool {
        self.doc.get(id).is_some_and(|n| !is_page_or_root(&self.doc, id) && bindable(n, field).is_ok())
    }

    // ---- the one-step helper ----

    /// Runs `f` on a copy of the document data and, for every node holding bindings or modes,
    /// `fix`; records the changes as one step and settles. Nothing is recorded (and no error)
    /// when nothing changed.
    fn commit_variables<T>(&mut self, f: impl FnOnce(&mut DocData, &Document) -> Result<T>, fix: impl Fn(&mut Node)) -> Result<T> {
        if self.busy() {
            return Err(VariableError::Busy);
        }
        let old = self.doc.data().clone();
        let mut new = old.clone();
        let out = f(&mut new, &self.doc)?;
        new.refresh_derived();
        let mut ops = Vec::new();
        if new != old {
            let op = Op::SetDocData { old: Box::new(old), new: Box::new(new) };
            op.apply(&mut self.doc);
            ops.push(op);
        }
        for id in node_ids(&self.doc) {
            let Some(n) = self.doc.get(id).filter(|n| !n.bindings.is_empty() || !n.var_modes.is_empty()) else { continue };
            let mut changed = n.clone();
            fix(&mut changed);
            if changed != *n {
                let op = Op::SetNode { old: Box::new(n.clone()), new: Box::new(changed) };
                op.apply(&mut self.doc);
                ops.push(op);
            }
        }
        let sel = self.selection.clone();
        self.commit(ops, sel.clone(), sel);
        Ok(out)
    }

    // ---- collections and modes ----

    /// A new collection with one mode named "Mode 1" and no variables.
    pub fn create_collection(&mut self, name: &str) -> Result<(CollectionId, ModeId)> {
        let name = checked_name(name)?;
        let ids = (CollectionId(self.doc.alloc_id()), ModeId(self.doc.alloc_id()));
        self.commit_variables(
            |data, _| {
                if data.variables.len() >= MAX_COLLECTIONS {
                    return Err(VariableError::Limit("the document has the most variable collections allowed"));
                }
                if data.variables.iter().any(|c| c.name == name) {
                    return Err(VariableError::DuplicateName);
                }
                data.variables.push(VariableCollection { id: ids.0, name, modes: vec![Mode { id: ids.1, name: "Mode 1".into() }], variables: Vec::new() });
                Ok(())
            },
            |_| {},
        )?;
        Ok(ids)
    }

    pub fn rename_collection(&mut self, id: CollectionId, name: &str) -> Result<()> {
        let name = checked_name(name)?;
        self.commit_variables(
            |data, _| {
                if data.variables.iter().any(|c| c.id != id && c.name == name) {
                    return Err(VariableError::DuplicateName);
                }
                data.variables.iter_mut().find(|c| c.id == id).ok_or(VariableError::NoCollection)?.name = name;
                Ok(())
            },
            |_| {},
        )
    }

    /// Deletes a collection with its variables: nodes bound to them keep their current values.
    pub fn delete_collection(&mut self, id: CollectionId) -> Result<()> {
        let vars: Vec<VariableId> = self.doc.data().collection(id).ok_or(VariableError::NoCollection)?.variables.iter().map(|v| v.id).collect();
        self.commit_variables(
            |data, _| {
                data.variables.retain(|c| c.id != id);
                drop_links(data, &vars);
                Ok(())
            },
            |n| {
                n.bindings.retain(|_, v| !vars.contains(v));
                n.var_modes.remove(&id);
            },
        )
    }

    /// Adds a mode; every variable's value in it starts as its value in the first mode.
    pub fn add_mode(&mut self, collection: CollectionId, name: &str) -> Result<ModeId> {
        let name = checked_name(name)?;
        let mode = ModeId(self.doc.alloc_id());
        self.commit_variables(
            |data, _| {
                let c = data.variables.iter_mut().find(|c| c.id == collection).ok_or(VariableError::NoCollection)?;
                if c.modes.len() >= MAX_MODES {
                    return Err(VariableError::Limit("the collection has the most modes allowed"));
                }
                if c.modes.iter().any(|m| m.name == name) {
                    return Err(VariableError::DuplicateName);
                }
                let first = c.modes[0].id;
                for v in &mut c.variables {
                    let value = v.values.get(&first).cloned().unwrap_or_else(|| default_value(v.kind));
                    v.values.insert(mode, value);
                    if let Some(t) = v.aliases.get(&first).copied() {
                        v.aliases.insert(mode, t);
                    }
                }
                c.modes.push(Mode { id: mode, name });
                Ok(())
            },
            |_| {},
        )?;
        Ok(mode)
    }

    pub fn rename_mode(&mut self, collection: CollectionId, mode: ModeId, name: &str) -> Result<()> {
        let name = checked_name(name)?;
        self.commit_variables(
            |data, _| {
                let c = data.variables.iter_mut().find(|c| c.id == collection).ok_or(VariableError::NoCollection)?;
                if c.modes.iter().any(|m| m.id != mode && m.name == name) {
                    return Err(VariableError::DuplicateName);
                }
                c.modes.iter_mut().find(|m| m.id == mode).ok_or(VariableError::NoMode)?.name = name;
                Ok(())
            },
            |_| {},
        )
    }

    /// Removes a mode and every value in it; frames that selected it fall back to the
    /// inherited or first mode. The last mode cannot be deleted.
    pub fn delete_mode(&mut self, collection: CollectionId, mode: ModeId) -> Result<()> {
        self.commit_variables(
            |data, _| {
                let c = data.variables.iter_mut().find(|c| c.id == collection).ok_or(VariableError::NoCollection)?;
                if !c.has_mode(mode) {
                    return Err(VariableError::NoMode);
                }
                if c.modes.len() == 1 {
                    return Err(VariableError::LastMode);
                }
                c.modes.retain(|m| m.id != mode);
                for v in &mut c.variables {
                    v.values.remove(&mode);
                    v.aliases.remove(&mode);
                }
                Ok(())
            },
            |n| n.var_modes.retain(|c, m| !(*c == collection && *m == mode)),
        )
    }

    // ---- variables ----

    /// A new variable of `kind`, `value` (or the type's default) in every mode.
    pub fn create_variable(&mut self, collection: CollectionId, name: &str, kind: VarKind, value: Option<VarValue>) -> Result<VariableId> {
        let name = checked_name(name)?;
        let value = value.unwrap_or_else(|| default_value(kind));
        if value.kind() != kind {
            return Err(VariableError::TypeMismatch { expected: kind, got: value.kind() });
        }
        if !value.is_valid() {
            return Err(VariableError::InvalidValue);
        }
        let id = VariableId(self.doc.alloc_id());
        self.commit_variables(
            |data, _| {
                let total: usize = data.variables.iter().map(|c| c.variables.len()).sum();
                let c = data.variables.iter_mut().find(|c| c.id == collection).ok_or(VariableError::NoCollection)?;
                if total >= MAX_VARIABLES {
                    return Err(VariableError::Limit("the document has the most variables allowed"));
                }
                if c.variables.iter().any(|v| v.name == name) {
                    return Err(VariableError::DuplicateName);
                }
                let values = c.modes.iter().map(|m| (m.id, value.clone())).collect();
                c.variables.push(Variable { id, name, kind, values, aliases: Default::default(), scopes: Vec::new() });
                Ok(())
            },
            |_| {},
        )?;
        Ok(id)
    }

    pub fn rename_variable(&mut self, variable: VariableId, name: &str) -> Result<()> {
        let name = checked_name(name)?;
        self.commit_variables(
            |data, _| {
                let c = data.variables.iter_mut().find(|c| c.variable(variable).is_some()).ok_or(VariableError::NoVariable)?;
                if c.variables.iter().any(|v| v.id != variable && v.name == name) {
                    return Err(VariableError::DuplicateName);
                }
                c.variables.iter_mut().find(|v| v.id == variable).ok_or(VariableError::NoVariable)?.name = name;
                Ok(())
            },
            |_| {},
        )
    }

    /// Sets the variable's value in one mode; the value must be of the variable's type.
    /// Bound properties follow in the same step.
    pub fn set_variable_value(&mut self, variable: VariableId, mode: ModeId, value: VarValue) -> Result<()> {
        if !value.is_valid() {
            return Err(VariableError::InvalidValue);
        }
        self.commit_variables(
            |data, _| {
                let c = data.variables.iter_mut().find(|c| c.variable(variable).is_some()).ok_or(VariableError::NoVariable)?;
                if !c.has_mode(mode) {
                    return Err(VariableError::NoMode);
                }
                let v = c.variables.iter_mut().find(|v| v.id == variable).ok_or(VariableError::NoVariable)?;
                if v.kind != value.kind() {
                    return Err(VariableError::TypeMismatch { expected: v.kind, got: value.kind() });
                }
                v.values.insert(mode, value);
                v.aliases.remove(&mode);
                Ok(())
            },
            |_| {},
        )
    }

    /// Deletes a variable. Nodes bound to it keep the value last written into them; only the
    /// binding goes.
    pub fn delete_variable(&mut self, variable: VariableId) -> Result<()> {
        self.commit_variables(
            |data, _| {
                let c = data.variables.iter_mut().find(|c| c.variable(variable).is_some()).ok_or(VariableError::NoVariable)?;
                c.variables.retain(|v| v.id != variable);
                drop_links(data, &[variable]);
                Ok(())
            },
            |n| n.bindings.retain(|_, v| *v != variable),
        )
    }

    /// Makes the variable's value in `mode` follow `target` (a variable of the same type, in
    /// any collection; `None` gives it back its own value, the one last resolved). Refused
    /// when the chain would come back to the variable. Bound properties follow in the step.
    pub fn set_variable_alias(&mut self, variable: VariableId, mode: ModeId, target: Option<VariableId>) -> Result<()> {
        self.commit_variables(
            |data, _| {
                if let Some(t) = target {
                    let (_, tv) = data.variable(t).ok_or(VariableError::NoVariable)?;
                    let (_, v) = data.variable(variable).ok_or(VariableError::NoVariable)?;
                    if tv.kind != v.kind {
                        return Err(VariableError::TypeMismatch { expected: v.kind, got: tv.kind });
                    }
                    if data.alias_reaches(t, variable) {
                        return Err(VariableError::AliasCycle);
                    }
                }
                let c = data.variables.iter_mut().find(|c| c.variable(variable).is_some()).ok_or(VariableError::NoVariable)?;
                if !c.has_mode(mode) {
                    return Err(VariableError::NoMode);
                }
                let v = c.variables.iter_mut().find(|v| v.id == variable).ok_or(VariableError::NoVariable)?;
                match target {
                    Some(t) => _ = v.aliases.insert(mode, t),
                    None => _ = v.aliases.remove(&mode),
                }
                Ok(())
            },
            |_| {},
        )
    }

    /// Limits what the variable can be bound to (empty: anything of its type). Existing
    /// bindings stay.
    pub fn set_variable_scopes(&mut self, variable: VariableId, scopes: &[VarScope]) -> Result<()> {
        let mut scopes = scopes.to_vec();
        scopes.sort();
        scopes.dedup();
        self.commit_variables(
            |data, _| {
                let c = data.variables.iter_mut().find(|c| c.variable(variable).is_some()).ok_or(VariableError::NoVariable)?;
                c.variables.iter_mut().find(|v| v.id == variable).ok_or(VariableError::NoVariable)?.scopes = scopes;
                Ok(())
            },
            |_| {},
        )
    }

    /// Binds the solid colour at `index` of a paint style, or of a shadow of an effect style,
    /// to a colour variable (`None` unbinds; the colour stays). Layers using the style show
    /// the colour for their own mode.
    pub fn bind_style_color(&mut self, style: StyleId, index: usize, variable: Option<VariableId>) -> Result<()> {
        self.commit_variables(
            |data, _| {
                if let Some(var) = variable {
                    let (_, v) = data.variable(var).ok_or(VariableError::NoVariable)?;
                    if v.kind != VarKind::Color {
                        return Err(VariableError::TypeMismatch { expected: VarKind::Color, got: v.kind });
                    }
                    let scope = match data.styles.get(&style).map(|s| &s.value) {
                        Some(StyleValue::Effect(_)) => VarScope::Effect,
                        _ => VarScope::Fill,
                    };
                    if !v.allows_scope(scope) {
                        return Err(VariableError::OutOfScope(scope));
                    }
                }
                let s = data.styles.get_mut(&style).ok_or(VariableError::NoVariable)?;
                match variable {
                    Some(var) if s.value.color_at(index).is_some() => _ = s.bindings.insert(index, var),
                    Some(_) => return Err(VariableError::NotBindableColor),
                    None => _ = s.bindings.remove(&index),
                }
                Ok(())
            },
            |_| {},
        )
    }

    /// Imports `variables` (one value per entry of `modes`) into the collection named
    /// `collection`, making it when missing. Modes are matched by name and added when new;
    /// variables are matched by name (a value replaces the old one in every mode, the type
    /// must agree) and created when new. Aliases name a variable by its name, or
    /// `Collection/name`. One undo step; nothing changes when anything is refused. Returns
    /// the collection.
    pub fn import_variables(&mut self, collection: &str, modes: &[String], variables: &[ImportVariable]) -> Result<CollectionId> {
        let name = checked_name(collection)?;
        let mode_names: Vec<String> = modes.iter().map(|m| checked_name(m)).collect::<Result<_>>()?;
        if mode_names.is_empty() || variables.iter().any(|v| v.values.len() != mode_names.len()) {
            return Err(VariableError::InvalidValue);
        }
        let ids: Vec<NodeId> = (0..1 + mode_names.len() + variables.len()).map(|_| self.doc.alloc_id()).collect();
        let out = self.commit_variables(
            |data, _| {
                let ci = match data.variables.iter().position(|c| c.name == name) {
                    Some(i) => i,
                    None => {
                        if data.variables.len() >= MAX_COLLECTIONS {
                            return Err(VariableError::Limit("the document has the most variable collections allowed"));
                        }
                        data.variables.push(VariableCollection { id: CollectionId(ids[0]), name: name.clone(), modes: Vec::new(), variables: Vec::new() });
                        data.variables.len() - 1
                    }
                };
                let mut next = ids[1..].iter();
                let c = &mut data.variables[ci];
                // The mode of each import column, adding the new ones.
                let mut cols = Vec::new();
                for n in &mode_names {
                    let id = match c.modes.iter().find(|m| &m.name == n) {
                        Some(m) => m.id,
                        None if c.modes.len() >= MAX_MODES => return Err(VariableError::Limit("the collection has the most modes allowed")),
                        None => {
                            let id = ModeId(*next.next().expect("an id per mode"));
                            let first = c.modes.first().map(|m| m.id);
                            for v in &mut c.variables {
                                let value = first.and_then(|f| v.values.get(&f).cloned()).unwrap_or_else(|| default_value(v.kind));
                                v.values.insert(id, value);
                            }
                            c.modes.push(Mode { id, name: n.clone() });
                            id
                        }
                    };
                    cols.push(id);
                }
                let total: usize = data.variables.iter().map(|c| c.variables.len()).sum();
                let c = &mut data.variables[ci];
                let new_vars = variables.iter().filter(|iv| !c.variables.iter().any(|v| v.name == iv.name)).count();
                if total + new_vars > MAX_VARIABLES {
                    return Err(VariableError::Limit("the document has the most variables allowed"));
                }
                // Variables first (aliases need every target), then their values.
                let mut ids_of = Vec::new();
                for iv in variables {
                    let name = checked_name(&iv.name)?;
                    let id = match c.variables.iter().find(|v| v.name == name) {
                        Some(v) if v.kind != iv.kind => return Err(VariableError::TypeMismatch { expected: v.kind, got: iv.kind }),
                        Some(v) => v.id,
                        None => {
                            let id = VariableId(*next.next().expect("an id per variable"));
                            let values = c.modes.iter().map(|m| (m.id, default_value(iv.kind))).collect();
                            c.variables.push(Variable { id, name, kind: iv.kind, values, aliases: Default::default(), scopes: Vec::new() });
                            id
                        }
                    };
                    ids_of.push(id);
                }
                let find = |data: &DocData, n: &str| -> Option<VariableId> {
                    let own = data.variables[ci].variables.iter().find(|v| v.name == n);
                    let other = || {
                        let (cn, vn) = n.split_once('/')?;
                        data.variables.iter().find(|c| c.name == cn)?.variables.iter().find(|v| v.name == vn)
                    };
                    own.or_else(other).map(|v| v.id)
                };
                for (iv, id) in variables.iter().zip(&ids_of) {
                    for (val, mode) in iv.values.iter().zip(&cols) {
                        let upd = match val {
                            ImportValue::Value(v) if v.kind() == iv.kind && v.is_valid() => (Some(v.clone()), None),
                            ImportValue::Value(v) if v.kind() == iv.kind => return Err(VariableError::InvalidValue),
                            ImportValue::Value(v) => return Err(VariableError::TypeMismatch { expected: iv.kind, got: v.kind() }),
                            ImportValue::Alias(n) => {
                                let t = find(data, n).ok_or_else(|| VariableError::UnknownAlias(n.clone()))?;
                                let tk = data.variable(t).map(|(_, v)| v.kind);
                                if tk != Some(iv.kind) {
                                    return Err(VariableError::TypeMismatch { expected: iv.kind, got: tk.unwrap_or(iv.kind) });
                                }
                                if data.alias_reaches(t, *id) {
                                    return Err(VariableError::AliasCycle);
                                }
                                (None, Some(t))
                            }
                        };
                        let v = data.variables[ci].variables.iter_mut().find(|v| v.id == *id).expect("just made");
                        match upd {
                            (Some(val), _) => {
                                v.values.insert(*mode, val);
                                v.aliases.remove(mode);
                            }
                            (_, Some(t)) => _ = v.aliases.insert(*mode, t),
                            _ => {}
                        }
                    }
                    if !iv.scopes.is_empty() {
                        let mut sc = iv.scopes.clone();
                        sc.sort();
                        sc.dedup();
                        data.variables[ci].variables.iter_mut().find(|v| v.id == *id).expect("just made").scopes = sc;
                    }
                }
                Ok(data.variables[ci].id)
            },
            |_| {},
        )?;
        Ok(out)
    }

    // ---- bindings and modes of layers ----

    /// Binds `field` of each of `ids` to `variable` (replacing a binding of that field). The
    /// bound value is written in at once. Binding a fill or stroke colour clears the layer's
    /// fill or stroke style. All or nothing: one layer that cannot take the binding refuses
    /// the command. Returns how many layers changed.
    pub fn bind(&mut self, ids: &[NodeId], field: BindField, variable: VariableId) -> Result<usize> {
        if self.busy() {
            return Err(VariableError::Busy);
        }
        let (_, v) = self.doc.data().variable(variable).ok_or(VariableError::NoVariable)?;
        if v.kind != field.kind() {
            return Err(VariableError::TypeMismatch { expected: field.kind(), got: v.kind });
        }
        if !v.allows(field) {
            return Err(VariableError::OutOfScope(field.scope()));
        }
        let mut ops = Vec::new();
        for id in ids {
            let n = self.doc.get(*id).filter(|_| !is_page_or_root(&self.doc, *id)).ok_or(VariableError::NoNode)?;
            bindable(n, field)?;
            let mut new = n.clone();
            new.bindings.insert(field, variable);
            match field {
                BindField::Fill(_) => new.style_refs.fill = None,
                BindField::Stroke(_) => new.style_refs.stroke = None,
                _ => {}
            }
            if new != *n {
                ops.push(Op::SetNode { old: Box::new(n.clone()), new: Box::new(new) });
            }
        }
        Ok(self.commit_node_ops(ops))
    }

    /// Removes the binding of `field` from each of `ids`; the property keeps its value.
    /// Returns how many layers changed.
    pub fn unbind(&mut self, ids: &[NodeId], field: BindField) -> Result<usize> {
        if self.busy() {
            return Err(VariableError::Busy);
        }
        let mut ops = Vec::new();
        for id in ids {
            let n = self.doc.get(*id).ok_or(VariableError::NoNode)?;
            if n.bindings.contains_key(&field) {
                let mut new = n.clone();
                new.bindings.remove(&field);
                ops.push(Op::SetNode { old: Box::new(n.clone()), new: Box::new(new) });
            }
        }
        Ok(self.commit_node_ops(ops))
    }

    /// Makes `mode` (`None`: inherit) the mode of `collection` for each of the frames `ids` and
    /// everything inside them that does not choose its own. Returns how many frames changed.
    pub fn set_frame_mode(&mut self, ids: &[NodeId], collection: CollectionId, mode: Option<ModeId>) -> Result<usize> {
        if self.busy() {
            return Err(VariableError::Busy);
        }
        let c = self.doc.data().collection(collection).ok_or(VariableError::NoCollection)?;
        if mode.is_some_and(|m| !c.has_mode(m)) {
            return Err(VariableError::NoMode);
        }
        let mut ops = Vec::new();
        for id in ids {
            let n = self.doc.get(*id).filter(|n| n.kind == NodeKind::Frame).ok_or(VariableError::NoNode)?;
            let mut new = n.clone();
            match mode {
                Some(m) => _ = new.var_modes.insert(collection, m),
                None => _ = new.var_modes.remove(&collection),
            }
            if new != *n {
                ops.push(Op::SetNode { old: Box::new(n.clone()), new: Box::new(new) });
            }
        }
        Ok(self.commit_node_ops(ops))
    }

    /// Applies and records node changes as one step; the number of nodes changed.
    fn commit_node_ops(&mut self, ops: Vec<Op>) -> usize {
        for op in &ops {
            op.apply(&mut self.doc);
        }
        let n = ops.len();
        let sel = self.selection.clone();
        self.commit(ops, sel.clone(), sel);
        n
    }
}

#[cfg(test)]
#[path = "variables_tests.rs"]
mod tests;
