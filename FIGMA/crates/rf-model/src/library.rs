//! Local libraries and saved scripts (wave 11), stored in the document's data.
//!
//! - A document published as a library carries a `Published` id. Another document links it
//!   by path (`LibraryLink`, relative to the linking document when possible) and copies its
//!   components, styles and variable collections in; each copy is recorded as a
//!   `LibraryImport` (library id, the asset's id there, its id here and a content hash of the
//!   version copied), so a changed library can be detected and pulled in again.
//! - Scripts are named lists of MCP tool calls (JSON text) the user can rerun.
//!
//! Everything here is empty by default and then not written, so older files load unchanged.

use serde::{Deserialize, Serialize};

use crate::NodeId;

/// Most linked libraries, imports and scripts per document; longest names and scripts.
pub const MAX_LIBRARY_LINKS: usize = 64;
pub const MAX_LIBRARY_IMPORTS: usize = 10_000;
pub const MAX_SCRIPTS: usize = 256;
pub const MAX_SCRIPT_NAME_CHARS: usize = 100;
pub const MAX_SCRIPT_BYTES: usize = 256 * 1024;

/// What kind of asset a library shares.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
pub enum AssetKind {
    /// A main component (with its layers).
    Component,
    /// A shared style.
    Style,
    /// A whole variable collection.
    Collection,
}

impl AssetKind {
    pub fn name(self) -> &'static str {
        match self {
            AssetKind::Component => "component",
            AssetKind::Style => "style",
            AssetKind::Collection => "variable collection",
        }
    }
}

/// This document is a library others can link.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Published {
    /// Stable id other documents know it by (made once, kept on renames and moves).
    pub id: String,
    /// Shown in other documents' library lists.
    pub name: String,
}

/// A library file this document uses.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct LibraryLink {
    /// The library's `Published::id`.
    pub id: String,
    pub name: String,
    /// Where the file is: relative to this document's folder when it could be, else absolute.
    pub path: String,
}

/// An asset copied in from a library.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct LibraryImport {
    /// The library's `Published::id`.
    pub library: String,
    pub kind: AssetKind,
    /// The asset's id in the library (node, style or collection id).
    pub source: NodeId,
    /// Its copy here.
    pub local: NodeId,
    /// Content hash of the library's version copied (see `asset_hash` in rf-editor).
    pub hash: String,
}

/// Libraries this document publishes, links and imported from.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct LibraryData {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub published: Option<Published>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub links: Vec<LibraryLink>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub imports: Vec<LibraryImport>,
}

impl LibraryData {
    pub fn is_empty(&self) -> bool {
        self.published.is_none() && self.links.is_empty() && self.imports.is_empty()
    }

    pub fn link(&self, id: &str) -> Option<&LibraryLink> {
        self.links.iter().find(|l| l.id == id)
    }

    /// The import of `source` (of library `library`), if it was copied in.
    pub fn import_of(&self, library: &str, source: NodeId) -> Option<&LibraryImport> {
        self.imports.iter().find(|i| i.library == library && i.source == source)
    }

    /// Ids and lengths in range, no repeated link id.
    pub fn is_valid(&self) -> bool {
        let ids_ok = |s: &str| !s.is_empty() && s.len() <= 64;
        let mut seen = std::collections::BTreeSet::new();
        self.links.len() <= MAX_LIBRARY_LINKS
            && self.imports.len() <= MAX_LIBRARY_IMPORTS
            && self.published.as_ref().is_none_or(|p| ids_ok(&p.id) && p.name.chars().count() <= MAX_SCRIPT_NAME_CHARS)
            && self.links.iter().all(|l| ids_ok(&l.id) && seen.insert(&l.id) && l.path.len() <= 4096 && l.name.chars().count() <= MAX_SCRIPT_NAME_CHARS)
            && self.imports.iter().all(|i| ids_ok(&i.library) && i.hash.len() <= 64)
    }
}

/// A saved, named batch of MCP tool calls: `source` is JSON, a list of
/// `{"tool": name, "params": {...}}` (or `"arguments"`) objects, run in order as one undo step.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Script {
    pub name: String,
    pub source: String,
}

impl Script {
    pub fn is_valid(&self) -> bool {
        let n = self.name.trim().chars().count();
        (1..=MAX_SCRIPT_NAME_CHARS).contains(&n) && self.source.len() <= MAX_SCRIPT_BYTES
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn empty_library_data_and_scripts_validity() {
        let d = LibraryData::default();
        assert!(d.is_empty() && d.is_valid());
        assert_eq!(serde_json::to_string(&d).unwrap(), "{}");
        let link = LibraryLink { id: "abc".into(), name: "UI".into(), path: "../ui.rf".into() };
        let d = LibraryData { links: vec![link.clone(), link], ..Default::default() };
        assert!(!d.is_valid(), "a repeated link id");
        assert!(Script { name: "Grid".into(), source: "[]".into() }.is_valid());
        assert!(!Script { name: "  ".into(), source: "[]".into() }.is_valid());
    }
}
