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
//! Out of scope for the first version: variants and component properties, pushing overrides
//! to the main, structure edits inside an instance, inner geometry overrides, libraries.

use std::collections::BTreeSet;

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
