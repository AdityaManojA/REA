//! Local libraries (wave 11): the assets a library document shares, copying one in with a
//! link back, detecting which copies changed in the library and pulling the new versions
//! in. The library itself is a plain `Document` the caller loaded (rf-io); links and
//! imports are recorded in `DocData::library`.
//!
//! - Components are copied with their layers (and the styles, variables and images they
//!   use, as a paste brings them) onto the current page, right of its content. A nested
//!   instance of another library component points at that component's copy when it was
//!   imported, else it is detached.
//! - Styles are copied with fresh ids (variable bindings of a style are not carried).
//! - Variable collections are copied whole. Updating one matches modes and variables by
//!   name, so bindings to them keep working.
//! - Updating a component replaces its layers (its own id stays, so instances follow);
//!   overrides on instance layers that were replaced are lost.

use std::fmt;

use kurbo::{Affine, Rect, Vec2};
use rf_model::{
    AssetKind, CollectionId, ComponentLink, DocData, Document, LibraryData, LibraryImport, Mode, ModeId, NodeId, Style, StyleId,
    VariableCollection, VariableId, MAX_LIBRARY_IMPORTS, MAX_STYLES,
};
use rf_scene::{node_bounds, world_transform};

use crate::arrange::{clone_into, copy_images, image_refs, retarget, IdMap};
use crate::{subtree, Editor, Op};

/// An asset a library shares.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LibraryAsset {
    pub kind: AssetKind,
    /// Its id in the library.
    pub id: NodeId,
    pub name: String,
    /// Content hash of its current version.
    pub hash: String,
}

/// An imported asset whose library version differs from the copy's.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AssetChange {
    pub library: String,
    pub kind: AssetKind,
    pub source: NodeId,
    pub local: NodeId,
    /// The name in the library (the copy's when the library no longer has it).
    pub name: String,
    /// The library no longer has it (an update leaves the copy alone).
    pub removed: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum LibraryError {
    Busy,
    /// The library document is not published.
    NotALibrary,
    /// The library has no such asset.
    UnknownAsset,
    /// The document holds as many styles, variables or imports as it may.
    Full,
    /// The edit was refused (see `Editor::take_refusal`), or images could not be copied.
    Refused,
}

impl fmt::Display for LibraryError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            LibraryError::Busy => "another edit is in progress",
            LibraryError::NotALibrary => "that file is not published as a library",
            LibraryError::UnknownAsset => "the library has no such asset",
            LibraryError::Full => "the document is full (styles, variables, images or imports)",
            LibraryError::Refused => "the change could not be made",
        })
    }
}

impl std::error::Error for LibraryError {}

/// The library id of `lib`, when it is published.
pub fn library_id(lib: &Document) -> Option<&str> {
    lib.data().library.published.as_ref().map(|p| p.id.as_str())
}

/// Hash of `serde_json::to_value(..)` of an asset: through `Value`, object keys are sorted,
/// so the text (and hash) is canonical.
fn hash_of(v: serde_json::Result<serde_json::Value>) -> String {
    let text = v.map(|v| v.to_string()).unwrap_or_default();
    rf_model::ImageId::of(text.as_bytes()).0
}

/// Every main component of `lib`, in document order.
fn mains(lib: &Document) -> Vec<NodeId> {
    crate::refs::all_nodes(lib).filter(|n| n.link == Some(ComponentLink::Main)).map(|n| n.id).collect()
}

/// `main`'s layers as a clipboard document (its root at the origin, untransformed), with
/// the styles, variables and images they use.
fn component_clip(lib: &Document, main: NodeId) -> Option<Document> {
    let mut clip = Document::new(0);
    let root = clip.first_page();
    let mut map = IdMap::new();
    clone_into(&mut clip, lib, main, root, 0, Affine::IDENTITY, &mut map)?;
    retarget(&mut clip, &map);
    *clip.data_mut() = crate::refs::used_data(lib, &clip);
    let used = image_refs(&clip);
    copy_images(&mut clip, lib, used).then_some(clip)
}

/// Content hash of `lib`'s asset `id` of `kind`; `None` when it has no such asset.
pub fn asset_hash(lib: &Document, kind: AssetKind, id: NodeId) -> Option<String> {
    match kind {
        AssetKind::Component => {
            lib.get(id).filter(|n| n.link == Some(ComponentLink::Main))?;
            Some(hash_of(serde_json::to_value(component_clip(lib, id)?)))
        }
        AssetKind::Style => lib.data().style(StyleId(id)).map(|s| hash_of(serde_json::to_value(s))),
        AssetKind::Collection => lib.data().collection(CollectionId(id)).map(|c| hash_of(serde_json::to_value(c))),
    }
}

/// The components, styles and variable collections `lib` shares (all of them), components
/// first, then styles and collections, each in the library's order.
pub fn library_assets(lib: &Document) -> Vec<LibraryAsset> {
    let mut out = Vec::new();
    for id in mains(lib) {
        if let (Some(n), Some(hash)) = (lib.get(id), asset_hash(lib, AssetKind::Component, id)) {
            out.push(LibraryAsset { kind: AssetKind::Component, id, name: n.name.clone(), hash });
        }
    }
    for s in lib.data().styles.values() {
        out.push(LibraryAsset { kind: AssetKind::Style, id: s.id.0, name: s.name.clone(), hash: hash_of(serde_json::to_value(s)) });
    }
    for c in &lib.data().variables {
        out.push(LibraryAsset { kind: AssetKind::Collection, id: c.id.0, name: c.name.clone(), hash: hash_of(serde_json::to_value(c)) });
    }
    out
}

/// Whether the copy `local` of `kind` still exists in `doc`.
fn local_exists(doc: &Document, kind: AssetKind, local: NodeId) -> bool {
    match kind {
        AssetKind::Component => doc.get(local).is_some_and(|n| n.link == Some(ComponentLink::Main)),
        AssetKind::Style => doc.data().style(StyleId(local)).is_some(),
        AssetKind::Collection => doc.data().collection(CollectionId(local)).is_some(),
    }
}

/// Points nested instances in `clip` at the copies of their library components in `doc`
/// (imports of `lib_id`); detaches the ones whose component was not copied in.
fn link_nested(clip: &mut Document, doc: &Document, lib_id: &str) {
    let ids: Vec<NodeId> = crate::refs::all_nodes(clip).map(|n| n.id).collect();
    for id in ids {
        let Some(ComponentLink::Instance { main }) = clip.get(id).and_then(|n| n.link) else { continue };
        if clip.get(main).is_some() {
            continue;
        }
        let local = doc.data().library.import_of(lib_id, main).map(|i| i.local).filter(|l| local_exists(doc, AssetKind::Component, *l));
        if let Some(n) = clip.get_mut(id) {
            match local {
                Some(l) => n.link = Some(ComponentLink::Instance { main: l }),
                None => n.link = None,
            }
        }
    }
}

/// The modes and variables of `theirs` mapped onto `ours` (by name), as the collection
/// `ours` becomes on update: ids of same-named modes and variables kept, new ones fresh;
/// modes only `ours` had are dropped; variables only `ours` had are kept (with the default
/// mode's value in modes they lack).
fn merge_collection(doc: &mut Document, ours: &VariableCollection, theirs: &VariableCollection) -> VariableCollection {
    let mut modes = std::collections::BTreeMap::<ModeId, ModeId>::new();
    let new_modes: Vec<Mode> = theirs
        .modes
        .iter()
        .map(|m| {
            let id = ours.modes.iter().find(|o| o.name == m.name).map_or_else(|| ModeId(doc.alloc_id()), |o| o.id);
            modes.insert(m.id, id);
            Mode { id, name: m.name.clone() }
        })
        .collect();
    let mut vars = std::collections::BTreeMap::<VariableId, VariableId>::new();
    for v in &theirs.variables {
        let id = ours.variables.iter().find(|o| o.name == v.name && o.kind == v.kind).map_or_else(|| VariableId(doc.alloc_id()), |o| o.id);
        vars.insert(v.id, id);
    }
    let mut variables: Vec<rf_model::Variable> = theirs
        .variables
        .iter()
        .map(|v| {
            let mut nv = v.clone();
            nv.id = vars[&v.id];
            nv.values = v.values.iter().filter_map(|(m, val)| Some((*modes.get(m)?, val.clone()))).collect();
            nv.aliases = v.aliases.iter().filter_map(|(m, t)| Some((*modes.get(m)?, *vars.get(t)?))).collect();
            nv
        })
        .collect();
    for o in &ours.variables {
        if variables.iter().any(|v| v.id == o.id || v.name == o.name) {
            continue;
        }
        let mut kept = o.clone();
        let fallback = ours.modes.first().and_then(|m| o.values.get(&m.id)).cloned();
        kept.values = new_modes.iter().filter_map(|m| Some((m.id, o.values.get(&m.id).cloned().or_else(|| fallback.clone())?))).collect();
        kept.aliases.retain(|m, t| new_modes.iter().any(|x| x.id == *m) && (vars.values().any(|v| v == t) || ours.variable(*t).is_some()));
        variables.push(kept);
    }
    VariableCollection { id: ours.id, name: theirs.name.clone(), modes: new_modes, variables }
}

impl Editor {
    /// The document's library links, imports and published state.
    pub fn library(&self) -> &LibraryData {
        &self.doc.data().library
    }

    /// Replaces the library links, imports and published state as one undo step. False
    /// while busy, when nothing changed or `new` is not valid.
    pub fn set_library(&mut self, new: LibraryData) -> bool {
        if self.busy() || !new.is_valid() || new == self.doc.data().library {
            return false;
        }
        self.end_paint_edit();
        let mut data = self.doc.data().clone();
        data.library = new;
        let op = self.replace_data(data);
        let sel = self.selection.clone();
        self.commit(vec![op], sel.clone(), sel);
        true
    }

    /// The document's saved scripts.
    pub fn scripts(&self) -> &[rf_model::Script] {
        &self.doc.data().scripts
    }

    /// Replaces the saved scripts as one undo step. False while busy, when nothing changed
    /// or a script is not valid (or there are too many).
    pub fn set_scripts(&mut self, scripts: Vec<rf_model::Script>) -> bool {
        if self.busy() || scripts.len() > rf_model::MAX_SCRIPTS || !scripts.iter().all(rf_model::Script::is_valid) || scripts == self.doc.data().scripts {
            return false;
        }
        self.end_paint_edit();
        let mut data = self.doc.data().clone();
        data.scripts = scripts;
        let op = self.replace_data(data);
        let sel = self.selection.clone();
        self.commit(vec![op], sel.clone(), sel);
        true
    }

    /// Replaces the document data with `new`: applies and returns the op.
    fn replace_data(&mut self, new: DocData) -> Op {
        let old = std::mem::replace(self.doc.data_mut(), new.clone());
        Op::SetDocData { old: Box::new(old), new: Box::new(new) }
    }

    /// Copies asset `source` of `kind` from `lib` (published as `library_id(lib)`) into the
    /// document with a link back, as one undo step; returns the copy's id (a component's
    /// node id, a style id or a collection id). An asset already copied in (and still here)
    /// is not copied again: its copy's id is returned.
    pub fn import_library_asset(&mut self, lib: &Document, kind: AssetKind, source: NodeId) -> Result<NodeId, LibraryError> {
        if self.busy() {
            return Err(LibraryError::Busy);
        }
        let lib_id = library_id(lib).ok_or(LibraryError::NotALibrary)?.to_string();
        let hash = asset_hash(lib, kind, source).ok_or(LibraryError::UnknownAsset)?;
        if let Some(i) = self.library().import_of(&lib_id, source).filter(|i| i.kind == kind && local_exists(&self.doc, kind, i.local)) {
            return Ok(i.local);
        }
        if self.library().imports.len() >= MAX_LIBRARY_IMPORTS {
            return Err(LibraryError::Full);
        }
        self.end_paint_edit();
        let mut ops = Vec::new();
        let mut after = self.selection.clone();
        let local = match kind {
            AssetKind::Component => {
                let mut clip = component_clip(lib, source).ok_or(LibraryError::UnknownAsset)?;
                link_nested(&mut clip, &self.doc, &lib_id);
                if !copy_images(&mut self.doc, &clip, image_refs(&clip)) {
                    return Err(LibraryError::Full);
                }
                let page = self.page;
                let content = self.doc.children(page).iter().filter_map(|id| node_bounds(&self.doc, *id)).reduce(|a, b| a.union(b));
                let top = clip.children(clip.first_page())[0];
                let b = node_bounds(&clip, top).unwrap_or(Rect::ZERO);
                let at = content.map_or(Vec2::ZERO, |c| Vec2::new(c.x1 + 100.0, c.y0));
                let pw = world_transform(&self.doc, page).filter(|a| crate::invertible(*a)).unwrap_or(Affine::IDENTITY);
                let index = self.doc.children(page).len();
                let mut map = IdMap::new();
                let local = pw.inverse() * Affine::translate(at - b.origin().to_vec2());
                let id = clone_into(&mut self.doc, &clip, top, page, index, local, &mut map).ok_or(LibraryError::Refused)?;
                retarget(&mut self.doc, &map);
                ops.extend(crate::refs::resolve_paste(&mut self.doc, &clip, &map));
                ops.push(Op::Insert { nodes: subtree(&self.doc, id), index });
                after = vec![id];
                id
            }
            AssetKind::Style => {
                let theirs = lib.data().style(StyleId(source)).ok_or(LibraryError::UnknownAsset)?;
                if self.doc.data().styles.len() >= MAX_STYLES {
                    return Err(LibraryError::Full);
                }
                let id = StyleId(self.doc.alloc_id());
                let mut data = self.doc.data().clone();
                data.styles.insert(id, Style { id, bindings: Default::default(), ..theirs.clone() });
                ops.push(self.replace_data(data));
                id.0
            }
            AssetKind::Collection => {
                let c = CollectionId(source);
                lib.data().collection(c).ok_or(LibraryError::UnknownAsset)?;
                let mut data = self.doc.data().clone();
                let mut remap = crate::refs::Remap::default();
                crate::refs::map_collection(&mut self.doc, lib, &mut data, &mut remap, c);
                let id = *remap.collections.get(&c).ok_or(LibraryError::Full)?;
                if data != *self.doc.data() {
                    ops.push(self.replace_data(data));
                }
                id.0
            }
        };
        let mut data = self.doc.data().clone();
        data.library.imports.retain(|i| !(i.library == lib_id && i.source == source));
        data.library.imports.push(LibraryImport { library: lib_id, kind, source, local, hash });
        ops.push(self.replace_data(data));
        let before = self.selection.clone();
        if kind == AssetKind::Component {
            self.selection = after.clone();
        }
        let n = self.undo.len();
        self.commit(ops, before, after);
        if self.undo.len() == n {
            return Err(LibraryError::Refused);
        }
        Ok(local)
    }

    /// The copies from `lib` whose library version changed (or that the library dropped).
    pub fn library_changes(&self, lib: &Document) -> Vec<AssetChange> {
        let Some(lib_id) = library_id(lib) else { return Vec::new() };
        let mut out = Vec::new();
        for i in self.library().imports.iter().filter(|i| i.library == lib_id && local_exists(&self.doc, i.kind, i.local)) {
            let now = asset_hash(lib, i.kind, i.source);
            if now.as_deref() == Some(i.hash.as_str()) {
                continue;
            }
            let name = match i.kind {
                AssetKind::Component => lib.get(i.source).map(|n| n.name.clone()),
                AssetKind::Style => lib.data().style(StyleId(i.source)).map(|s| s.name.clone()),
                AssetKind::Collection => lib.data().collection(CollectionId(i.source)).map(|c| c.name.clone()),
            };
            let local_name = || match i.kind {
                AssetKind::Component => self.doc.get(i.local).map(|n| n.name.clone()),
                AssetKind::Style => self.doc.data().style(StyleId(i.local)).map(|s| s.name.clone()),
                AssetKind::Collection => self.doc.data().collection(CollectionId(i.local)).map(|c| c.name.clone()),
            };
            out.push(AssetChange {
                library: lib_id.to_string(),
                kind: i.kind,
                source: i.source,
                local: i.local,
                removed: now.is_none(),
                name: name.or_else(local_name).unwrap_or_default(),
            });
        }
        out
    }

    /// Pulls the changed assets of every library in `libs` into their copies, as ONE undo
    /// step. Returns what was updated (copies whose asset the library dropped are left as
    /// they are and not listed). Nothing changes when nothing differs.
    pub fn update_from_libraries(&mut self, libs: &[&Document]) -> Result<Vec<AssetChange>, LibraryError> {
        if self.busy() {
            return Err(LibraryError::Busy);
        }
        let changes: Vec<(usize, AssetChange)> = libs.iter().enumerate().flat_map(|(k, l)| self.library_changes(l).into_iter().filter(|c| !c.removed).map(move |c| (k, c))).collect();
        if changes.is_empty() {
            return Ok(Vec::new());
        }
        self.end_paint_edit();
        let mut ops = Vec::new();
        for (k, c) in &changes {
            let lib = libs[*k];
            match c.kind {
                AssetKind::Component => self.replace_component(lib, &c.library, c.source, c.local, &mut ops)?,
                AssetKind::Style => {
                    let Some(theirs) = lib.data().style(StyleId(c.source)) else { continue };
                    let mut data = self.doc.data().clone();
                    data.styles.insert(StyleId(c.local), Style { id: StyleId(c.local), bindings: Default::default(), ..theirs.clone() });
                    ops.push(self.replace_data(data));
                }
                AssetKind::Collection => {
                    let (Some(theirs), Some(ours)) = (lib.data().collection(CollectionId(c.source)).cloned(), self.doc.data().collection(CollectionId(c.local)).cloned()) else { continue };
                    let merged = merge_collection(&mut self.doc, &ours, &theirs);
                    let mut data = self.doc.data().clone();
                    if let Some(slot) = data.variables.iter_mut().find(|x| x.id == ours.id) {
                        *slot = merged;
                    }
                    ops.push(self.replace_data(data));
                }
            }
        }
        let mut data = self.doc.data().clone();
        for (k, c) in &changes {
            let hash = asset_hash(libs[*k], c.kind, c.source).unwrap_or_default();
            if let Some(i) = data.library.imports.iter_mut().find(|i| i.library == c.library && i.source == c.source) {
                i.hash = hash;
            }
        }
        ops.push(self.replace_data(data));
        let sel = self.live(&self.selection.clone());
        let n = self.undo.len();
        self.commit(ops, sel.clone(), sel);
        if self.undo.len() == n {
            return Err(LibraryError::Refused);
        }
        Ok(changes.into_iter().map(|(_, c)| c).collect())
    }

    /// Replaces the layers and properties of main component `local` with those of `lib`'s
    /// `source` (keeping `local`'s id, parent, position and the nodes outside it), pushing the
    /// ops (already applied) onto `ops`.
    fn replace_component(&mut self, lib: &Document, lib_id: &str, source: NodeId, local: NodeId, ops: &mut Vec<Op>) -> Result<(), LibraryError> {
        let mut clip = component_clip(lib, source).ok_or(LibraryError::UnknownAsset)?;
        link_nested(&mut clip, &self.doc, lib_id);
        if !copy_images(&mut self.doc, &clip, image_refs(&clip)) {
            return Err(LibraryError::Full);
        }
        let Some(page) = self.doc.get(local).and_then(|n| n.parent) else { return Err(LibraryError::Refused) };
        // 1. The old layers go.
        for child in self.doc.children(local).to_vec().into_iter().rev() {
            let index = self.doc.children(local).iter().position(|c| *c == child).unwrap_or(0);
            if let Ok(nodes) = self.doc.remove(child) {
                ops.push(Op::Remove { nodes, index });
            }
        }
        // 2. The library's version comes in as a temporary copy (references resolved as a
        //    paste resolves them), whose layers then move into `local`.
        let top = clip.children(clip.first_page())[0];
        let mut map = IdMap::new();
        let index = self.doc.children(page).len();
        let tmp = clone_into(&mut self.doc, &clip, top, page, index, Affine::IDENTITY, &mut map).ok_or(LibraryError::Refused)?;
        retarget(&mut self.doc, &map);
        ops.extend(crate::refs::resolve_paste(&mut self.doc, &clip, &map));
        let kids = self.doc.children(tmp).to_vec();
        for (i, k) in kids.iter().enumerate() {
            self.doc.reparent(*k, local, i).map_err(|_| LibraryError::Refused)?;
        }
        let fresh = self.doc.get(tmp).cloned().ok_or(LibraryError::Refused)?;
        let _ = self.doc.remove(tmp);
        // 3. Its own properties, keeping where it is.
        let old = self.doc.get(local).cloned().ok_or(LibraryError::Refused)?;
        let mut new = fresh;
        (new.id, new.parent, new.children, new.transform) = (old.id, old.parent, old.children.clone(), old.transform);
        if let Some(n) = self.doc.get_mut(local) {
            *n = new.clone();
        }
        ops.push(Op::SetNode { old: Box::new(old), new: Box::new(new) });
        // 4. The new layers, as inserts.
        for (i, k) in kids.iter().enumerate() {
            ops.push(Op::Insert { nodes: subtree(&self.doc, *k), index: i });
        }
        Ok(())
    }
}

#[cfg(test)]
#[path = "library_tests.rs"]
mod tests;
