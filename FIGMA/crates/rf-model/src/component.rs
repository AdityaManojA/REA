//! Components and instances (wave 4, part 3). No new node kind: a main component is a
//! `Frame` whose `Node::link` is `Main`; an instance is a `Frame` whose link is
//! `Instance { main }`.
//!
//! An instance's descendants are real nodes with their own ids; each records in
//! `Node::origin` the node of the main component it mirrors. Write-through: instance sync
//! (settle stage 1) copies every field the instance node has not overridden from its origin,
//! adds and removes descendants to match the main's structure (matched by origin, keeping the
//! main's order) and syncs nested instances first. `Node::overrides` lists what the user
//! changed on an instance node (detected in settle); `reset_overrides` clears it.
//!
//! Component properties (wave 8, `ComponentProps`): a main defines properties (boolean,
//! text, instance swap); layers of the main bind to them (a boolean shows or hides the layer,
//! a text sets a text layer's content, an instance swap picks the main a nested instance
//! shows); an instance node sets values, which settle applies to the layers bound in its
//! main. Variant properties are not stored: they come from the names of a component set.
//!
//! Out of scope: structure edits inside an instance, inner geometry overrides, libraries.

use std::collections::{BTreeMap, BTreeSet};

use serde::{Deserialize, Serialize};

use crate::{Document, Node, NodeId};

/// What a frame is in the component system.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum ComponentLink {
    /// A main component: its instances mirror it.
    Main,
    /// An instance of main component `main` (a frame whose link is `Main`, never one of the
    /// instance's own ancestors).
    Instance { main: NodeId },
}

impl ComponentLink {
    /// The main component of an instance.
    pub fn main(self) -> Option<NodeId> {
        match self {
            ComponentLink::Main => None,
            ComponentLink::Instance { main } => Some(main),
        }
    }
}

/// A property group of an instance node changed by the user; sync leaves it alone.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
pub enum OverrideField {
    /// Text content and text style (`TextProps`).
    Text,
    Fills,
    Strokes,
    Effects,
    Opacity,
    Blend,
    Visible,
    CornerRadius,
    /// Auto layout and layout-item settings.
    Layout,
    /// Variable bindings and modes.
    Bindings,
    /// Size: on the instance root only.
    Size,
}

/// Overrides are kept sorted with no duplicates.
pub fn valid_overrides(o: &[OverrideField]) -> bool {
    o.windows(2).all(|w| w[0] < w[1])
}

/// `id` and its ancestors, nearest first.
fn self_and_ancestors(doc: &Document, id: NodeId) -> impl Iterator<Item = &Node> {
    std::iter::successors(doc.get(id), move |n| n.parent.and_then(|p| doc.get(p)))
}

/// Most properties a main component defines.
pub const MAX_PROPS: usize = 64;
/// Longest property name, in chars.
pub const MAX_PROP_NAME_CHARS: usize = 100;
/// Longest description or text value, in chars.
pub const MAX_PROP_TEXT_CHARS: usize = 10_000;

/// A component property's value; its variant is the property's type.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum PropValue {
    /// Shows or hides the layers bound to it.
    Bool(bool),
    /// The content of the text layers bound to it.
    Text(String),
    /// The main component the nested instances bound to it show.
    Swap(NodeId),
}

impl PropValue {
    /// True when both values are of the same property type.
    pub fn same_kind(&self, other: &PropValue) -> bool {
        std::mem::discriminant(self) == std::mem::discriminant(other)
    }
}

/// A property a main component defines.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PropDef {
    /// Unique within the main.
    pub name: String,
    /// The default (what the main's bound layers show); its variant is the type.
    pub value: PropValue,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub description: String,
    /// Instance swap: main components offered first.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub preferred: Vec<NodeId>,
}

impl PropDef {
    pub fn new(name: impl Into<String>, value: PropValue) -> Self {
        PropDef { name: name.into(), value, description: String::new(), preferred: Vec::new() }
    }
}

/// A node's component-property data (wave 8). Absent from files when empty.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct ComponentProps {
    /// Main components: what the component is for.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub description: String,
    /// Main components: the properties their instances set.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub defs: Vec<PropDef>,
    /// Layers of a main: the names of the properties (of the nearest enclosing main) they
    /// follow, at most one per type; the type says what is bound.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub binds: Vec<String>,
    /// Instance nodes: the values set, by property name of the instance's main.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub values: BTreeMap<String, PropValue>,
    /// Instances nested in a main: their properties show with the outer instance's.
    #[serde(default, skip_serializing_if = "crate::structure::is_false")]
    pub exposed: bool,
}

impl ComponentProps {
    pub fn is_empty(&self) -> bool {
        *self == ComponentProps::default()
    }

    /// The property named `name`.
    pub fn def(&self, name: &str) -> Option<&PropDef> {
        self.defs.iter().find(|d| d.name == name)
    }

    /// Limits: at most `MAX_PROPS` definitions with unique names of 1..=`MAX_PROP_NAME_CHARS`
    /// chars, texts within `MAX_PROP_TEXT_CHARS`, no repeated binding.
    pub fn is_valid(&self) -> bool {
        let name_ok = |n: &str| (1..=MAX_PROP_NAME_CHARS).contains(&n.chars().count());
        let text_ok = |t: &str| t.chars().count() <= MAX_PROP_TEXT_CHARS;
        let value_ok = |v: &PropValue| !matches!(v, PropValue::Text(t) if !text_ok(t));
        let names: BTreeSet<&str> = self.defs.iter().map(|d| d.name.as_str()).collect();
        let binds: BTreeSet<&String> = self.binds.iter().collect();
        self.defs.len() <= MAX_PROPS
            && names.len() == self.defs.len()
            && binds.len() == self.binds.len()
            && text_ok(&self.description)
            && self.defs.iter().all(|d| name_ok(&d.name) && text_ok(&d.description) && value_ok(&d.value) && d.preferred.len() <= MAX_PROPS)
            && self.values.len() <= MAX_PROPS
            && self.values.iter().all(|(k, v)| name_ok(k) && value_ok(v))
            && self.binds.len() <= MAX_PROPS
    }
}

/// The node `id` ultimately mirrors: its origin's origin and so on (itself when it has none).
pub fn root_source(doc: &Document, id: NodeId) -> NodeId {
    std::iter::successors(Some(id), |c| doc.get(*c).and_then(|n| n.origin)).last().unwrap_or(id)
}

/// The instance whose properties the bindings of instance node `id` follow: its nearest
/// instance ancestor (not itself).
pub fn owning_instance(doc: &Document, id: NodeId) -> Option<NodeId> {
    self_and_ancestors(doc, id).skip(1).find(|n| is_instance(n)).map(|n| n.id)
}

/// The value of property `name` on instance node `inst`: its own value, else the default of
/// its main's definition. `None` when the main (or the property) is missing.
pub fn prop_value(doc: &Document, inst: NodeId, name: &str) -> Option<PropValue> {
    let n = doc.get(inst)?;
    let def = doc.get(n.link?.main()?)?.comp.def(name)?;
    Some(n.comp.values.get(name).filter(|v| v.same_kind(&def.value)).unwrap_or(&def.value).clone())
}

/// The values instance node `id` takes from the properties its source's layer is bound to
/// and that its owning instance sets (nothing for properties left at their default: those
/// come from the source like any other field).
pub fn bound_values(doc: &Document, id: NodeId) -> Vec<PropValue> {
    let Some(owner) = owning_instance(doc, id).and_then(|o| doc.get(o)) else { return Vec::new() };
    if owner.comp.values.is_empty() {
        return Vec::new();
    }
    let Some(defs) = owner.link.and_then(ComponentLink::main).and_then(|m| doc.get(m)).map(|m| &m.comp) else { return Vec::new() };
    let Some(base) = doc.get(root_source(doc, id)) else { return Vec::new() };
    base.comp
        .binds
        .iter()
        .filter_map(|name| Some((defs.def(name)?, owner.comp.values.get(name)?)))
        .filter(|(d, v)| d.value.same_kind(v))
        .map(|(_, v)| v.clone())
        .collect()
}

/// The instances nested in outer instance `inst` whose layer in the main was exposed: their
/// properties are set along with `inst`'s.
pub fn exposed_instances(doc: &Document, inst: NodeId) -> Vec<NodeId> {
    let mut out = Vec::new();
    let mut stack: Vec<NodeId> = doc.children(inst).iter().rev().copied().collect();
    while let Some(id) = stack.pop() {
        let Some(n) = doc.get(id) else { continue };
        if is_instance(n) && doc.get(root_source(doc, id)).is_some_and(|b| b.comp.exposed) {
            out.push(id);
        }
        stack.extend(n.children.iter().rev());
    }
    out
}

/// True for an instance root (outer or nested).
pub fn is_instance(n: &Node) -> bool {
    matches!(n.link, Some(ComponentLink::Instance { .. }))
}

/// True when `id` is an instance or inside one: its fields mirror a main component and its
/// children cannot be added, removed or reordered by hand.
pub fn in_instance(doc: &Document, id: NodeId) -> bool {
    self_and_ancestors(doc, id).any(is_instance)
}

/// The outer instance `id` belongs to: the nearest instance (itself or an ancestor) that
/// is not itself a copy inside another instance. Sync rebuilds instances from there.
pub fn outer_instance(doc: &Document, id: NodeId) -> Option<NodeId> {
    self_and_ancestors(doc, id).find(|n| is_instance(n) && n.origin.is_none()).map(|n| n.id)
}

/// The node `id` mirrors: an outer instance's main component, else its origin.
pub fn source_of(doc: &Document, id: NodeId) -> Option<NodeId> {
    let n = doc.get(id)?;
    match (n.origin, n.link) {
        (Some(o), _) => Some(o),
        (None, Some(ComponentLink::Instance { main })) => Some(main),
        _ => None,
    }
}

/// The main components `id` is in (itself included), nearest first.
pub fn enclosing_mains(doc: &Document, id: NodeId) -> impl Iterator<Item = NodeId> + '_ {
    self_and_ancestors(doc, id).filter(|n| n.link == Some(ComponentLink::Main)).map(|n| n.id)
}

/// The main components whose instances `id`'s subtree holds (`id` itself included).
pub fn used_mains(doc: &Document, id: NodeId) -> BTreeSet<NodeId> {
    let mut out = BTreeSet::new();
    let mut stack = vec![id];
    while let Some(cur) = stack.pop() {
        let Some(n) = doc.get(cur) else { continue };
        if let Some(ComponentLink::Instance { main }) = n.link {
            out.insert(main);
        }
        stack.extend(n.children.iter().copied());
    }
    out
}

/// True when main component `from` is `target` or holds (through instances, at any
/// depth) an instance of `target`.
pub fn main_reaches(doc: &Document, from: NodeId, target: NodeId) -> bool {
    let (mut seen, mut stack) = (BTreeSet::new(), vec![from]);
    while let Some(m) = stack.pop() {
        if m == target {
            return true;
        }
        if seen.insert(m) {
            stack.extend(used_mains(doc, m));
        }
    }
    false
}

/// True when an instance of `main` placed under `parent` would make a component contain
/// itself (directly or through nested instances).
pub fn would_cycle(doc: &Document, main: NodeId, parent: NodeId) -> bool {
    enclosing_mains(doc, parent).any(|e| main_reaches(doc, main, e))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn links_overrides_and_round_trip() {
        let main = NodeId { session: 1, seq: 4 };
        for l in [ComponentLink::Main, ComponentLink::Instance { main }] {
            let back: ComponentLink = serde_json::from_str(&serde_json::to_string(&l).unwrap()).unwrap();
            assert_eq!(back, l);
        }
        assert_eq!(ComponentLink::Instance { main }.main(), Some(main));
        assert_eq!(ComponentLink::Main.main(), None);
        assert!(valid_overrides(&[]) && valid_overrides(&[OverrideField::Text, OverrideField::Size]));
        assert!(!valid_overrides(&[OverrideField::Size, OverrideField::Text]));
        assert!(!valid_overrides(&[OverrideField::Fills, OverrideField::Fills]));
    }
}
