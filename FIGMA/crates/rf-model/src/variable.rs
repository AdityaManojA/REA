//! Variables with modes (wave 4, part 4): document-level collections of named values with
//! one value per mode, bound to node properties.
//!
//! Write-through: variable resolution (settle stage 3) writes each bound value into the
//! node's real field. Precedence per field: a manual value is replaced by a style's, which is
//! replaced by a bound variable's (binding a fill clears the node's fill style). The mode
//! used for a node is its own `var_modes` entry for the collection, else the nearest
//! ancestor's, else the collection's first mode. Deleting a variable keeps the last resolved
//! values and drops the bindings.
//!
//! Aliases: a variable's value in a mode can point at another variable of the same type
//! (`Variable::aliases`); `values` then holds the last resolved value, for readers that do not
//! follow aliases. Chains resolve per layer (each variable in the layer's mode of its own
//! collection); cycles are refused. Scopes (`Variable::scopes`) limit the properties a
//! variable can be bound to; none = all. A `/` in a variable name groups it in the UI.
//! A paint or effect style's solid colours can be bound too (`Style::bindings`).

use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};

use crate::paint::valid_color;
use crate::{Color, DocData, NodeId, MAX_TEXT_CHARS};

/// A document holds at most this many collections.
pub const MAX_COLLECTIONS: usize = 100;
/// A collection has 1..=this many modes.
pub const MAX_MODES: usize = 40;
/// A document holds at most this many variables (all collections together).
pub const MAX_VARIABLES: usize = 5000;
/// Collection, mode and variable names are 1..=this many chars.
pub const MAX_VARIABLE_NAME_CHARS: usize = 200;

/// Id of a variable collection; from the document's id counter (`Document::alloc_id`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(transparent)]
pub struct CollectionId(pub NodeId);

/// Id of a mode of a collection; from the document's id counter.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(transparent)]
pub struct ModeId(pub NodeId);

/// Id of a variable; from the document's id counter.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(transparent)]
pub struct VariableId(pub NodeId);

/// The type of a variable's values.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum VarKind {
    Color,
    Number,
    String,
    Boolean,
}

/// One value of a variable.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub enum VarValue {
    Color(Color),
    Number(f64),
    String(String),
    Boolean(bool),
}

impl VarValue {
    pub fn kind(&self) -> VarKind {
        match self {
            VarValue::Color(_) => VarKind::Color,
            VarValue::Number(_) => VarKind::Number,
            VarValue::String(_) => VarKind::String,
            VarValue::Boolean(_) => VarKind::Boolean,
        }
    }

    /// Colour channels in 0..=1, numbers finite, strings at most `MAX_TEXT_CHARS` chars.
    /// (Each bound field clamps a number to its own range when resolving.)
    pub fn is_valid(&self) -> bool {
        match self {
            VarValue::Color(c) => valid_color(c),
            VarValue::Number(n) => n.is_finite(),
            VarValue::String(s) => s.chars().count() <= MAX_TEXT_CHARS,
            VarValue::Boolean(_) => true,
        }
    }
}

/// A named mode ("Light", "Dark").
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Mode {
    pub id: ModeId,
    pub name: String,
}

/// A variable: one value per mode of its collection, all of `kind`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Variable {
    pub id: VariableId,
    pub name: String,
    pub kind: VarKind,
    #[serde(with = "crate::pairs")]
    pub values: BTreeMap<ModeId, VarValue>,
    /// Modes whose value is another variable's (of the same kind); written as pairs.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty", with = "crate::pairs")]
    pub aliases: BTreeMap<ModeId, VariableId>,
    /// What the variable may be bound to; empty = anything of its kind.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub scopes: Vec<VarScope>,
}

impl Variable {
    /// True when the variable may be bound to `field`.
    pub fn allows(&self, field: BindField) -> bool {
        self.scopes.is_empty() || self.scopes.contains(&field.scope())
    }

    /// True when the variable may be used for the colours of paint (`Fill`) or effect
    /// (`Effect`) styles.
    pub fn allows_scope(&self, scope: VarScope) -> bool {
        self.scopes.is_empty() || self.scopes.contains(&scope)
    }
}

/// A group of properties a variable may be bound to.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
pub enum VarScope {
    /// Fill colours (also the colours of paint styles).
    Fill,
    Stroke,
    /// Width and height.
    Size,
    /// Auto layout gap and padding.
    Spacing,
    CornerRadius,
    Opacity,
    StrokeWidth,
    /// Font size and text content.
    Text,
    Visible,
    /// Colours of effect styles.
    Effect,
}

impl VarScope {
    pub const ALL: [VarScope; 10] = [
        VarScope::Fill,
        VarScope::Stroke,
        VarScope::Size,
        VarScope::Spacing,
        VarScope::CornerRadius,
        VarScope::Opacity,
        VarScope::StrokeWidth,
        VarScope::Text,
        VarScope::Visible,
        VarScope::Effect,
    ];

    pub fn name(self) -> &'static str {
        match self {
            VarScope::Fill => "fill",
            VarScope::Stroke => "stroke",
            VarScope::Size => "size",
            VarScope::Spacing => "spacing",
            VarScope::CornerRadius => "corner_radius",
            VarScope::Opacity => "opacity",
            VarScope::StrokeWidth => "stroke_width",
            VarScope::Text => "text",
            VarScope::Visible => "visible",
            VarScope::Effect => "effect",
        }
    }

    pub fn from_name(s: &str) -> Option<VarScope> {
        VarScope::ALL.into_iter().find(|v| v.name() == s)
    }
}

/// The group part of a variable's name ("Brand/Primary/500" is "Brand/Primary"), `""` when
/// ungrouped, and the leaf.
pub fn split_group(name: &str) -> (&str, &str) {
    name.rsplit_once('/').unwrap_or(("", name))
}

/// A value of an imported variable (see `Editor::import_variables`): a value, or the name of
/// another variable (`"group/name"`, or `"Collection/group/name"` for another collection).
#[derive(Debug, Clone, PartialEq)]
pub enum ImportValue {
    Value(VarValue),
    Alias(String),
}

/// A variable to import: one value per mode of the import, in the modes' order.
#[derive(Debug, Clone, PartialEq)]
pub struct ImportVariable {
    pub name: String,
    pub kind: VarKind,
    pub values: Vec<ImportValue>,
    pub scopes: Vec<VarScope>,
}

impl DocData {
    /// The value of `var` seen through aliases; `mode` picks the mode used in each
    /// collection the chain passes through. `None` for a missing variable or mode, or a
    /// chain that does not end (a cycle: files and commands never make one).
    pub fn resolve_var(&self, var: VariableId, mode: &dyn Fn(&VariableCollection) -> Option<ModeId>) -> Option<&VarValue> {
        let mut cur = var;
        for _ in 0..=crate::MAX_VARIABLES {
            let (c, v) = self.variable(cur)?;
            let m = mode(c)?;
            match v.aliases.get(&m) {
                Some(next) => cur = *next,
                None => return v.values.get(&m),
            }
        }
        None
    }

    /// True when `from` is `target` or an alias chain from `from` (in any mode) reaches it.
    pub fn alias_reaches(&self, from: VariableId, target: VariableId) -> bool {
        let mut seen = BTreeSet::new();
        let mut stack = vec![from];
        while let Some(id) = stack.pop() {
            if id == target {
                return true;
            }
            if seen.insert(id) {
                stack.extend(self.variable(id).into_iter().flat_map(|(_, v)| v.aliases.values().copied()));
            }
        }
        false
    }

    /// Rewrites what is derived from variables: the stored value of every aliased mode (what
    /// the chain gives, in the same mode where the target's collection has it, else its first)
    /// and the colours of bound style values (in the variable's first mode).
    pub fn refresh_derived(&mut self) {
        let mut set = Vec::new();
        for c in &self.variables {
            for v in &c.variables {
                for m in v.aliases.keys() {
                    let pick = |t: &VariableCollection| Some(if t.has_mode(*m) { *m } else { t.modes.first()?.id });
                    if let Some(val) = self.resolve_var(v.id, &pick).filter(|val| val.kind() == v.kind) {
                        set.push((v.id, *m, val.clone()));
                    }
                }
            }
        }
        for (id, m, val) in set {
            if let Some(v) = self.variables.iter_mut().flat_map(|c| c.variables.iter_mut()).find(|v| v.id == id) {
                v.values.insert(m, val);
            }
        }
        let colors: Vec<(crate::StyleId, Vec<Color>)> = self
            .styles
            .values()
            .map(|s| {
                let first = |c: &VariableCollection| c.modes.first().map(|m| m.id);
                let cols = s.bindings.values().map(|v| self.resolve_var(*v, &first).and_then(|x| if let VarValue::Color(c) = x { Some(*c) } else { None }));
                (s.id, cols.map(|c| c.unwrap_or(Color { r: 0.0, g: 0.0, b: 0.0, a: 1.0 })).collect())
            })
            .collect();
        for (id, cols) in colors {
            if let Some(s) = self.styles.get_mut(&id) {
                let keys: Vec<usize> = s.bindings.keys().copied().collect();
                for (k, c) in keys.into_iter().zip(cols) {
                    s.value.set_bound_color(k, c);
                }
            }
        }
    }
}

/// A collection of variables sharing a set of modes.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct VariableCollection {
    pub id: CollectionId,
    pub name: String,
    /// The first mode is the default.
    pub modes: Vec<Mode>,
    pub variables: Vec<Variable>,
}

fn name_ok(s: &str) -> bool {
    (1..=MAX_VARIABLE_NAME_CHARS).contains(&s.chars().count())
}

impl VariableCollection {
    pub fn variable(&self, id: VariableId) -> Option<&Variable> {
        self.variables.iter().find(|v| v.id == id)
    }

    pub fn has_mode(&self, id: ModeId) -> bool {
        self.modes.iter().any(|m| m.id == id)
    }

    /// Valid names, 1..=`MAX_MODES` modes with distinct ids, distinct variable ids and names,
    /// and every variable with exactly one valid value of its kind per mode.
    pub fn is_valid(&self) -> bool {
        let modes: BTreeSet<ModeId> = self.modes.iter().map(|m| m.id).collect();
        let ids: BTreeSet<VariableId> = self.variables.iter().map(|v| v.id).collect();
        let names: BTreeSet<&str> = self.variables.iter().map(|v| v.name.as_str()).collect();
        name_ok(&self.name)
            && (1..=MAX_MODES).contains(&self.modes.len())
            && modes.len() == self.modes.len()
            && self.modes.iter().all(|m| name_ok(&m.name))
            && ids.len() == self.variables.len()
            && names.len() == self.variables.len()
            && self.variables.iter().all(|v| {
                name_ok(&v.name)
                    && v.values.len() == modes.len()
                    && v.aliases.keys().all(|m| modes.contains(m))
                    && v.values.iter().all(|(m, val)| modes.contains(m) && val.kind() == v.kind && val.is_valid())
            })
    }
}

/// A side of an auto-layout frame's padding.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
pub enum PaddingSide {
    Left,
    Top,
    Right,
    Bottom,
}

/// A node property a variable can be bound to.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
pub enum BindField {
    /// The colour of solid fill `i` (bottom to top).
    Fill(usize),
    /// The colour of the solid paint of stroke `i`.
    Stroke(usize),
    Width,
    Height,
    /// Auto layout gap.
    Gap,
    Padding(PaddingSide),
    /// All four corner radii.
    CornerRadius,
    Opacity,
    /// Width of every stroke.
    StrokeWidth,
    FontSize,
    TextContent,
    Visible,
}

impl BindField {
    /// The scope a variable needs to be bound to the field.
    pub fn scope(self) -> VarScope {
        match self {
            BindField::Fill(_) => VarScope::Fill,
            BindField::Stroke(_) => VarScope::Stroke,
            BindField::Width | BindField::Height => VarScope::Size,
            BindField::Gap | BindField::Padding(_) => VarScope::Spacing,
            BindField::CornerRadius => VarScope::CornerRadius,
            BindField::Opacity => VarScope::Opacity,
            BindField::StrokeWidth => VarScope::StrokeWidth,
            BindField::FontSize | BindField::TextContent => VarScope::Text,
            BindField::Visible => VarScope::Visible,
        }
    }

    /// The kind of variable the field takes.
    pub fn kind(self) -> VarKind {
        match self {
            BindField::Fill(_) | BindField::Stroke(_) => VarKind::Color,
            BindField::TextContent => VarKind::String,
            BindField::Visible => VarKind::Boolean,
            BindField::Width
            | BindField::Height
            | BindField::Gap
            | BindField::Padding(_)
            | BindField::CornerRadius
            | BindField::Opacity
            | BindField::StrokeWidth
            | BindField::FontSize => VarKind::Number,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn id(seq: u32) -> NodeId {
        NodeId { session: 1, seq }
    }

    fn colors() -> VariableCollection {
        let (light, dark) = (ModeId(id(2)), ModeId(id(3)));
        let white = Color { r: 1.0, g: 1.0, b: 1.0, a: 1.0 };
        let black = Color { r: 0.0, g: 0.0, b: 0.0, a: 1.0 };
        VariableCollection {
            id: CollectionId(id(1)),
            name: "Colours".into(),
            modes: vec![Mode { id: light, name: "Light".into() }, Mode { id: dark, name: "Dark".into() }],
            variables: vec![Variable {
                id: VariableId(id(4)),
                name: "bg".into(),
                kind: VarKind::Color,
                values: [(light, VarValue::Color(white)), (dark, VarValue::Color(black))].into(),
                aliases: Default::default(),
                scopes: Vec::new(),
            }],
        }
    }

    #[test]
    fn collection_validity() {
        let c = colors();
        assert!(c.is_valid());
        assert!(c.variable(VariableId(id(4))).is_some() && c.has_mode(ModeId(id(3))));
        let mut bad = c.clone();
        bad.variables[0].values.remove(&ModeId(id(3)));
        assert!(!bad.is_valid(), "a value per mode");
        let mut bad = c.clone();
        bad.variables[0].kind = VarKind::Number;
        assert!(!bad.is_valid(), "values of the variable's kind");
        let mut bad = c.clone();
        bad.variables.push(bad.variables[0].clone());
        assert!(!bad.is_valid(), "duplicate variable");
        let mut bad = c.clone();
        bad.modes.clear();
        bad.variables.clear();
        assert!(!bad.is_valid(), "at least one mode");
        let mut bad = c;
        bad.name.clear();
        assert!(!bad.is_valid());
        assert!(!VarValue::Number(f64::NAN).is_valid());
    }

    #[test]
    fn values_are_written_as_pairs_and_round_trip() {
        let c = colors();
        let json = serde_json::to_string(&c).unwrap();
        assert!(json.contains(r#""values":[[{"session":1,"seq":2},{"Color""#), "{json}");
        let back: VariableCollection = serde_json::from_str(&json).unwrap();
        assert_eq!(back, c);
        let dup = json.replace(r#"[{"session":1,"seq":3},"#, r#"[{"session":1,"seq":2},"#);
        assert!(serde_json::from_str::<VariableCollection>(&dup).is_err(), "duplicate mode key");
    }

    #[test]
    fn bind_field_kinds() {
        assert_eq!(BindField::Fill(0).kind(), VarKind::Color);
        assert_eq!(BindField::Padding(PaddingSide::Top).kind(), VarKind::Number);
        assert_eq!(BindField::TextContent.kind(), VarKind::String);
        assert_eq!(BindField::Visible.kind(), VarKind::Boolean);
    }
}
