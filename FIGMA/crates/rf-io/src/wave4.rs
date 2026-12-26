//! Load-time checks of wave-4 data (auto layout, styles, components, variables), one
//! function per part. Called by `validate` for files and clipboard data; nodes are the
//! reachable tree (already checked for structure).

use std::collections::BTreeSet;

use rf_model::{valid_overrides, ComponentLink, Document, Node, NodeKind, VariableId};

use crate::{bad, IoError};

/// Where the document comes from: a clipboard payload may refer to nodes outside it (an
/// instance copied without its main component); the editor resolves or drops those refs on
/// paste. Files may not.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum Refs {
    Closed,
    ExternalNodes,
}

pub(crate) fn validate_wave4(doc: &Document, nodes: &[&Node], refs: Refs) -> Result<(), IoError> {
    validate_layout(nodes)?;
    validate_styles(doc, nodes)?;
    validate_components(doc, nodes, refs)?;
    validate_variables(doc, nodes)
}

// ---- part 1: auto layout ----

/// Auto layout only on frames, with gap, padding and grid tracks in range; layout-item limits
/// in range with min <= max, and grid cells in range. (Hug or Fill where they do not apply,
/// and a cell outside a grid, are ignored, not errors.)
fn validate_layout(nodes: &[&Node]) -> Result<(), IoError> {
    for n in nodes {
        let id = n.id;
        if let Some(l) = &n.layout {
            if n.kind != NodeKind::Frame {
                return Err(bad(format!("node {id:?}: only frames have auto layout")));
            }
            if !l.is_valid() {
                return Err(bad(format!("node {id:?}: auto layout gap, padding and fixed grid tracks must be in 0..={}, fr tracks above 0, at most {} tracks", rf_model::MAX_LAYOUT_LENGTH, rf_model::MAX_GRID_TRACKS)));
            }
        }
        if !n.item.is_valid() {
            return Err(bad(format!("node {id:?}: layout min/max sizes must be in 0..={} with min <= max, grid cells within {} tracks", rf_model::MAX_LAYOUT_LENGTH, rf_model::MAX_GRID_TRACKS)));
        }
    }
    Ok(())
}

// ---- part 2: styles ----

/// At most `MAX_STYLES` valid styles stored under their own ids; every node style reference
/// names an existing style of the right kind (a text style only on text nodes).
fn validate_styles(doc: &Document, nodes: &[&Node]) -> Result<(), IoError> {
    let styles = &doc.data().styles;
    if styles.len() > rf_model::MAX_STYLES {
        return Err(bad(format!("{} styles; at most {} are allowed", styles.len(), rf_model::MAX_STYLES)));
    }
    for (key, s) in styles {
        if *key != s.id {
            return Err(bad(format!("style {:?} stored under id {:?}", s.id, key)));
        }
        if !s.is_valid() {
            return Err(bad(format!(
                "style {:?}: needs a name of 1..={} chars and a valid value",
                s.id,
                rf_model::MAX_STYLE_NAME_CHARS
            )));
        }
    }
    for n in nodes {
        if n.style_refs.text.is_some() && !matches!(n.props, rf_model::NodeProps::Text(_)) {
            return Err(bad(format!("node {:?}: only text nodes have a text style", n.id)));
        }
        for (sid, kind) in n.style_refs.iter() {
            match doc.data().style(sid) {
                None => return Err(bad(format!("node {:?}: refers to missing style {sid:?}", n.id))),
                Some(s) if s.value.kind() != kind => {
                    return Err(bad(format!("node {:?}: style {sid:?} is a {:?} style, not {kind:?}", n.id, s.value.kind())));
                }
                Some(_) => {}
            }
        }
    }
    Ok(())
}

// ---- part 3: components ----

/// Links only on frames; an instance's main, when it exists (an instance keeps the id of a
/// deleted main so the main can be restored), is a main component and is not one of the
/// instance's ancestors; origins exist (except under an instance whose main is missing);
/// overrides sorted without duplicates. With `Refs::ExternalNodes` an origin outside the
/// document is allowed.
fn validate_components(doc: &Document, nodes: &[&Node], refs: Refs) -> Result<(), IoError> {
    let external = refs == Refs::ExternalNodes;
    for n in nodes {
        let id = n.id;
        if let Some(link) = n.link {
            if n.kind != NodeKind::Frame {
                return Err(bad(format!("node {id:?}: only frames are components or instances")));
            }
            if let ComponentLink::Instance { main } = link {
                match doc.get(main) {
                    None => {}
                    Some(m) if m.link != Some(ComponentLink::Main) => {
                        return Err(bad(format!("instance {id:?}: {main:?} is not a main component")));
                    }
                    Some(_) => {}
                }
                let mut cur = Some(id);
                while let Some(c) = cur {
                    if c == main {
                        return Err(bad(format!("instance {id:?} sits inside its own main component")));
                    }
                    cur = doc.get(c).and_then(|n| n.parent);
                }
            }
        }
        if let Some(o) = n.origin {
            if !external && doc.get(o).is_none() && !main_missing(doc, n) {
                return Err(bad(format!("node {id:?}: origin {o:?} is missing")));
            }
            if !external {
                check_origin(doc, n, o)?;
            }
        }
        if !valid_overrides(&n.overrides) {
            return Err(bad(format!("node {id:?}: overrides must be sorted without duplicates")));
        }
        if !external && !n.overrides.is_empty() && n.origin.is_none() && !rf_model::is_instance(n) {
            return Err(bad(format!("node {id:?}: only nodes of an instance have overrides")));
        }
        if let (Some(ComponentLink::Instance { main }), None, Some(p)) = (n.link, n.origin, n.parent) {
            if doc.get(main).is_some() && rf_model::would_cycle(doc, main, p) {
                return Err(bad(format!("instance {id:?}: its main component {main:?} would contain itself")));
            }
        }
    }
    Ok(())
}

/// True when the outer instance holding `n` has lost its main component.
fn main_missing(doc: &Document, n: &Node) -> bool {
    let outer = n.parent.and_then(|p| rf_model::outer_instance(doc, p));
    outer.and_then(|i| doc.get(i)).and_then(|i| i.link).and_then(ComponentLink::main).is_some_and(|m| doc.get(m).is_none())
}

/// A node with an origin sits inside an instance, and the origin is a node inside that
/// instance's main component. (A clipboard may hold a layer copied out of an instance;
/// paste drops its origin.)
fn check_origin(doc: &Document, n: &Node, o: rf_model::NodeId) -> Result<(), IoError> {
    let id = n.id;
    let outer = n.parent.and_then(|p| rf_model::outer_instance(doc, p));
    let Some(main) = outer.and_then(|i| doc.get(i)).and_then(|i| i.link).and_then(ComponentLink::main) else {
        return Err(bad(format!("node {id:?}: has an origin but is not inside an instance")));
    };
    let Some(on) = doc.get(o) else { return Ok(()) };
    let inside = std::iter::successors(on.parent, |c| doc.get(*c).and_then(|n| n.parent)).any(|c| c == main);
    if !inside {
        return Err(bad(format!("node {id:?}: origin {o:?} is not inside main component {main:?}")));
    }
    Ok(())
}

// ---- part 4: variables ----

/// At most `MAX_COLLECTIONS` valid collections and `MAX_VARIABLES` variables, ids unique
/// across the document; bindings name existing variables of the field's kind; modes name
/// existing collections and one of their modes.
fn validate_variables(doc: &Document, nodes: &[&Node]) -> Result<(), IoError> {
    let cols = &doc.data().variables;
    if cols.len() > rf_model::MAX_COLLECTIONS {
        return Err(bad(format!("{} variable collections; at most {} are allowed", cols.len(), rf_model::MAX_COLLECTIONS)));
    }
    let total: usize = cols.iter().map(|c| c.variables.len()).sum();
    if total > rf_model::MAX_VARIABLES {
        return Err(bad(format!("{total} variables; at most {} are allowed", rf_model::MAX_VARIABLES)));
    }
    let mut ids = BTreeSet::new();
    for c in cols {
        if !c.is_valid() {
            return Err(bad(format!(
                "variable collection {:?}: needs names of 1..={} chars, 1..={} modes, unique variable names and one \
                 valid value of the variable's type per mode",
                c.id,
                rf_model::MAX_VARIABLE_NAME_CHARS,
                rf_model::MAX_MODES
            )));
        }
        let own = std::iter::once(c.id.0).chain(c.modes.iter().map(|m| m.id.0)).chain(c.variables.iter().map(|v| v.id.0));
        for id in own {
            if !ids.insert(id) {
                return Err(bad(format!("variable id {id:?} used twice")));
            }
        }
    }
    let var = |v: VariableId| doc.data().variable(v).map(|(_, v)| v.kind);
    for v in cols.iter().flat_map(|c| &c.variables) {
        for t in v.aliases.values() {
            if var(*t) != Some(v.kind) {
                return Err(bad(format!("variable {:?}: alias to {t:?}, which is missing or of another type", v.id)));
            }
            if doc.data().alias_reaches(*t, v.id) {
                return Err(bad(format!("variable {:?}: aliases lead back to it", v.id)));
            }
        }
    }
    for s in doc.data().styles.values() {
        if s.bindings.values().any(|v| var(*v) != Some(rf_model::VarKind::Color)) {
            return Err(bad(format!("style {:?}: a colour is bound to a missing or non-colour variable", s.id)));
        }
    }
    for n in nodes {
        for (field, v) in &n.bindings {
            match var(*v) {
                None => return Err(bad(format!("node {:?}: {field:?} is bound to missing variable {v:?}", n.id))),
                Some(k) if k != field.kind() => {
                    return Err(bad(format!("node {:?}: {field:?} takes a {:?} variable, {v:?} is {k:?}", n.id, field.kind())));
                }
                Some(_) => {}
            }
        }
        for (c, m) in &n.var_modes {
            if !doc.data().collection(*c).is_some_and(|c| c.has_mode(*m)) {
                return Err(bad(format!("node {:?}: mode {m:?} of collection {c:?} does not exist", n.id)));
            }
        }
    }
    Ok(())
}
