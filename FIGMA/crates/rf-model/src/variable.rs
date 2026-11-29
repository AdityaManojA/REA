//! Variables with modes (wave 4, part 4): document-level collections of named values with
//! one value per mode, bound to node properties.
//!
//! Write-through: variable resolution (settle stage 3) writes each bound value into the
//! node's real field. Precedence per field: a manual value is replaced by a style's, which is
//! replaced by a bound variable's (binding a fill clears the node's fill style). The mode
//! used for a node is its own `var_modes` entry for the collection, else the nearest
//! ancestor's, else the collection's first mode. Deleting a variable keeps the last resolved
//! values and drops the bindings. Aliases (a variable whose value is another variable) are
//! deferred.

use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};

use crate::paint::valid_color;
use crate::{Color, NodeId, MAX_TEXT_CHARS};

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
