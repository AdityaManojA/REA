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

use serde::{Deserialize, Serialize};

use crate::NodeId;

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
