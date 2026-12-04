//! Component properties and main-component commands (wave 8): define, bind and set
//! properties, expose nested instances, push an instance's overrides to its main, restore a
//! deleted main. Each command is one undo step; settle stage 1 applies the values
//! (`settle/instances.rs`). Variant properties come from the names of a component set.

use std::collections::{BTreeMap, BTreeSet};

use kurbo::Affine;
use rf_model::{
    enclosing_mains, in_instance, is_instance, prop_value, source_of, would_cycle, ComponentLink, ComponentProps, Document, Node, NodeId, NodeProps,
    OverrideField, PropDef, PropValue, MAX_PROPS,
};
use rf_scene::{world_bounds, world_transform};

use crate::components::{page_of, same_shape};
use crate::settle::instances::{same, take, ALL};
use crate::{invertible, subtree, variant_set, ComponentError, Editor, Op};

/// The properties of a variant named "Prop=Value, Prop2=Value2"; `None` for other names.
pub fn variant_props(name: &str) -> Option<Vec<(String, String)>> {
    name.split(',')
        .map(|part| {
            let (k, v) = part.split_once('=')?;
            let (k, v) = (k.trim(), v.trim());
            (!k.is_empty() && !v.is_empty()).then(|| (k.to_string(), v.to_string()))
        })
        .collect()
}

/// The variants of the set main component `main` belongs to, with their properties; empty
/// unless it is one of two or more.
pub fn variant_options(doc: &Document, main: NodeId) -> Vec<(NodeId, Vec<(String, String)>)> {
    variant_set(doc, main).into_iter().filter_map(|v| Some((v, variant_props(&doc.get(v)?.name)?))).collect()
}

/// The variant of `set` to show when property `key` of `current` becomes `value`: the one
/// agreeing with `current` on the most other properties.
pub fn variant_for(set: &[(NodeId, Vec<(String, String)>)], current: &[(String, String)], key: &str, value: &str) -> Option<NodeId> {
    set.iter()
        .filter(|(_, p)| p.iter().any(|(k, v)| k == key && v == value))
        .max_by_key(|(_, p)| current.iter().filter(|kv| kv.0 != key && p.contains(kv)).count())
        .map(|(id, _)| *id)
}

/// The variant properties of main `main`: name, `main`'s value, every value in the set.
pub fn variant_properties(doc: &Document, main: NodeId) -> Vec<(String, String, Vec<String>)> {
    let set = variant_options(doc, main);
    let Some((_, current)) = set.iter().find(|(id, _)| *id == main) else { return Vec::new() };
    current
        .iter()
        .map(|(key, value)| {
            let mut values: Vec<String> = Vec::new();
            for v in set.iter().filter_map(|(_, p)| p.iter().find(|(k, _)| k == key).map(|(_, v)| v)) {
                if !values.contains(v) {
                    values.push(v.clone());
                }
            }
            (key.clone(), value.clone(), values)
        })
        .collect()
}

/// The main component whose properties layer `id` can be bound to: the nearest one holding
/// it (itself excluded), when `id` is not a layer inside an instance (a nested instance
/// itself is fine).
pub fn binding_main(doc: &Document, id: NodeId) -> Option<NodeId> {
    let parent = doc.get(id)?.parent?;
    if in_instance(doc, parent) {
        return None;
    }
    enclosing_mains(doc, parent).next()
}

/// True when layer `n` can show a property of `value`'s type: any layer a boolean, a text
/// layer a text, a nested instance an instance swap.
fn bindable(n: &Node, value: &PropValue) -> bool {
    match value {
        PropValue::Bool(_) => true,
        PropValue::Text(_) => matches!(n.props, NodeProps::Text(_)),
        PropValue::Swap(_) => is_instance(n),
    }
}

/// The value layer `n` shows now for a property of `value`'s type.
fn current_value(n: &Node, value: &PropValue) -> PropValue {
    match (value, &n.props, n.link) {
        (PropValue::Text(_), NodeProps::Text(t), _) => PropValue::Text(t.content.clone()),
        (PropValue::Swap(_), _, Some(ComponentLink::Instance { main })) => PropValue::Swap(main),
        _ => PropValue::Bool(n.visible),
    }
}

/// Every node of main `main`'s subtree bound to property `name`.
fn bound_layers(doc: &Document, main: NodeId, name: &str) -> Vec<NodeId> {
    subtree(doc, main).into_iter().filter(|n| n.id != main && n.comp.binds.iter().any(|b| b == name)).map(|n| n.id).collect()
}

/// Every instance node (outer or nested) of main component `main`, all pages.
fn instance_nodes(doc: &Document, main: NodeId) -> Vec<NodeId> {
    subtree(doc, doc.root()).into_iter().filter(|n| n.link == Some(ComponentLink::Instance { main })).map(|n| n.id).collect()
}

impl Editor {
    /// Writes each `(node, data)` (one undo step with `more`, applied already); nothing
    /// when unchanged.
    fn commit_comp(&mut self, changes: Vec<(NodeId, ComponentProps)>, mut more: Vec<Op>) {
        for (id, comp) in changes {
            let Some(old) = self.doc.get(id).cloned().filter(|n| n.comp != comp) else { continue };
            let mut new = old.clone();
            new.comp = comp;
            crate::set_node(&mut self.doc, &new);
            more.push(Op::SetNode { old: Box::new(old), new: Box::new(new) });
        }
        let sel = self.selection.clone();
        self.commit(more, sel.clone(), sel);
    }

    /// The data of main component `main`.
    fn main_comp(&self, main: NodeId) -> Result<ComponentProps, ComponentError> {
        if self.busy() {
            return Err(ComponentError::Busy);
        }
        self.doc.get(main).filter(|n| n.link == Some(ComponentLink::Main)).map(|n| n.comp.clone()).ok_or(ComponentError::NotMain)
    }

    /// Sets main component `main`'s description. One undo step.
    pub fn set_component_description(&mut self, main: NodeId, text: &str) -> Result<(), ComponentError> {
        let mut comp = self.main_comp(main)?;
        comp.description = text.to_string();
        if !comp.is_valid() {
            return Err(ComponentError::BadProperty);
        }
        self.commit_comp(vec![(main, comp)], Vec::new());
        Ok(())
    }

    /// Adds property `def` to main component `main`; with `layer` (inside `main`), binds it
    /// too and takes the default from what the layer shows now. One undo step.
    pub fn add_property(&mut self, main: NodeId, mut def: PropDef, layer: Option<NodeId>) -> Result<(), ComponentError> {
        let mut comp = self.main_comp(main)?;
        def.name = def.name.trim().to_string();
        if comp.def(&def.name).is_some() || comp.defs.len() >= MAX_PROPS {
            return Err(ComponentError::BadProperty);
        }
        let mut changes = Vec::new();
        if let Some(l) = layer {
            let n = self.doc.get(l).filter(|n| binding_main(&self.doc, l) == Some(main) && bindable(n, &def.value)).ok_or(ComponentError::BadProperty)?;
            def.value = current_value(n, &def.value);
            let mut lc = n.comp.clone();
            lc.binds.retain(|b| comp.def(b).is_none_or(|d| !d.value.same_kind(&def.value)));
            lc.binds.push(def.name.clone());
            changes.push((l, lc));
        }
        if let PropValue::Swap(to) = def.value {
            self.check_swap(to, layer)?;
        }
        comp.defs.push(def);
        if !comp.is_valid() {
            return Err(ComponentError::BadProperty);
        }
        changes.insert(0, (main, comp));
        self.commit_comp(changes, Vec::new());
        Ok(())
    }

    /// Replaces property `name` of main component `main` with `def`. A new name follows to
    /// the bound layers and the instances' values; a new type drops both; a new default is
    /// shown by the main's bound layers. One undo step.
    pub fn edit_property(&mut self, main: NodeId, name: &str, mut def: PropDef) -> Result<(), ComponentError> {
        let mut comp = self.main_comp(main)?;
        def.name = def.name.trim().to_string();
        let i = comp.defs.iter().position(|d| d.name == name).ok_or(ComponentError::BadProperty)?;
        if def.name != name && comp.def(&def.name).is_some() {
            return Err(ComponentError::BadProperty);
        }
        let old = std::mem::replace(&mut comp.defs[i], def.clone());
        if !comp.is_valid() {
            return Err(ComponentError::BadProperty);
        }
        let kept = old.value.same_kind(&def.value);
        if let PropValue::Swap(to) = def.value {
            self.check_swap(to, bound_layers(&self.doc, main, name).into_iter().filter(|_| kept))?;
        }
        let mut changes = vec![(main, comp)];
        let mut ops = Vec::new();
        for l in bound_layers(&self.doc, main, name) {
            let Some(n) = self.doc.get(l).cloned() else { continue };
            let mut lc = n.comp.clone();
            lc.binds.retain(|b| b != name);
            if kept {
                lc.binds.push(def.name.clone());
            }
            changes.push((l, lc));
            if kept && old.value != def.value {
                ops.extend(self.show_value(&n, &def.value)?);
            }
        }
        for inst in instance_nodes(&self.doc, main) {
            let Some(mut ic) = self.doc.get(inst).map(|n| n.comp.clone()) else { continue };
            if let Some(v) = ic.values.remove(name).filter(|_| kept) {
                ic.values.insert(def.name.clone(), v);
            }
            changes.push((inst, ic));
        }
        self.commit_comp(changes, ops);
        Ok(())
    }

    /// An instance swap to `to` placed in each of `places`: `to` must be a main component
    /// that would not contain itself there.
    fn check_swap(&self, to: NodeId, places: impl IntoIterator<Item = NodeId>) -> Result<(), ComponentError> {
        if self.doc.get(to).is_none_or(|t| t.link != Some(ComponentLink::Main)) {
            return Err(ComponentError::NotMain);
        }
        if places.into_iter().any(|p| would_cycle(&self.doc, to, p)) {
            return Err(ComponentError::Cycle);
        }
        Ok(())
    }

    /// Makes main layer `n` show `value` (its visibility, text, or the main it shows); the
    /// ops are applied.
    fn show_value(&mut self, n: &Node, value: &PropValue) -> Result<Vec<Op>, ComponentError> {
        let mut new = n.clone();
        match value {
            PropValue::Bool(b) => new.visible = *b,
            PropValue::Text(t) => {
                if let NodeProps::Text(p) = &mut new.props {
                    p.content.clone_from(t);
                }
            }
            PropValue::Swap(m) => return self.swap_ops(n.id, *m),
        }
        crate::set_node(&mut self.doc, &new);
        Ok(vec![Op::SetNode { old: Box::new(n.clone()), new: Box::new(new) }])
    }

    /// Removes property `name` of main component `main`, with its bindings and the
    /// instances' values. One undo step.
    pub fn remove_property(&mut self, main: NodeId, name: &str) -> Result<(), ComponentError> {
        let mut comp = self.main_comp(main)?;
        let before = comp.defs.len();
        comp.defs.retain(|d| d.name != name);
        if comp.defs.len() == before {
            return Err(ComponentError::BadProperty);
        }
        let mut changes = vec![(main, comp)];
        for l in bound_layers(&self.doc, main, name) {
            if let Some(mut lc) = self.doc.get(l).map(|n| n.comp.clone()) {
                lc.binds.retain(|b| b != name);
                changes.push((l, lc));
            }
        }
        for inst in instance_nodes(&self.doc, main) {
            if let Some(mut ic) = self.doc.get(inst).map(|n| n.comp.clone()) {
                ic.values.remove(name);
                changes.push((inst, ic));
            }
        }
        self.commit_comp(changes, Vec::new());
        Ok(())
    }

    /// Binds layer `layer` to property `name` of the main holding it (replacing a binding of
    /// the same type), or unbinds it. One undo step.
    pub fn bind_property(&mut self, layer: NodeId, name: &str, on: bool) -> Result<(), ComponentError> {
        if self.busy() {
            return Err(ComponentError::Busy);
        }
        let main = binding_main(&self.doc, layer).ok_or(ComponentError::BadProperty)?;
        let defs = self.doc.get(main).map(|m| m.comp.clone()).unwrap_or_default();
        let n = self.doc.get(layer).ok_or(ComponentError::BadProperty)?;
        let def = defs.def(name).filter(|d| bindable(n, &d.value)).ok_or(ComponentError::BadProperty)?;
        let mut lc = n.comp.clone();
        lc.binds.retain(|b| b != name && defs.def(b).is_none_or(|d| !on || !d.value.same_kind(&def.value)));
        if on {
            lc.binds.push(name.to_string());
        }
        self.commit_comp(vec![(layer, lc)], Vec::new());
        Ok(())
    }

    /// Sets (or with `None` resets to the default) property `name` on instance node `inst`
    /// (an instance or one nested inside an instance). A variant property of an outer
    /// instance takes a text value and swaps to that variant. One undo step.
    pub fn set_property_value(&mut self, inst: NodeId, name: &str, value: Option<PropValue>) -> Result<(), ComponentError> {
        if self.busy() {
            return Err(ComponentError::Busy);
        }
        let n = self.doc.get(inst).filter(|n| is_instance(n)).ok_or(ComponentError::NotInstance)?;
        let main = n.link.and_then(ComponentLink::main).ok_or(ComponentError::NotInstance)?;
        let m = self.doc.get(main).ok_or(ComponentError::MainMissing)?;
        let Some(def) = m.comp.def(name) else {
            // A variant property.
            let (Some(PropValue::Text(v)), None) = (&value, n.origin) else { return Err(ComponentError::BadProperty) };
            let set = variant_options(&self.doc, main);
            let current = set.iter().find(|(id, _)| *id == main).map(|(_, p)| p.clone()).ok_or(ComponentError::BadProperty)?;
            let target = variant_for(&set, &current, name, v).ok_or(ComponentError::BadProperty)?;
            return self.swap(inst, target);
        };
        let mut ic = n.comp.clone();
        match value {
            None => _ = ic.values.remove(name),
            Some(v) => {
                if !v.same_kind(&def.value) {
                    return Err(ComponentError::BadProperty);
                }
                if let PropValue::Swap(to) = v {
                    self.check_swap(to, [inst])?;
                }
                ic.values.insert(name.to_string(), v);
            }
        }
        if !ic.is_valid() {
            return Err(ComponentError::BadProperty);
        }
        self.commit_comp(vec![(inst, ic)], Vec::new());
        Ok(())
    }

    /// Exposes (or not) instance `id` nested in a main component: its properties show with
    /// those of the main's instances. One undo step.
    pub fn set_exposed(&mut self, id: NodeId, on: bool) -> Result<(), ComponentError> {
        if self.busy() {
            return Err(ComponentError::Busy);
        }
        let n = self.doc.get(id).filter(|n| is_instance(n) && n.origin.is_none()).ok_or(ComponentError::NotInstance)?;
        if enclosing_mains(&self.doc, id).next().is_none() {
            return Err(ComponentError::NotMain);
        }
        let mut c = n.comp.clone();
        c.exposed = on;
        self.commit_comp(vec![(id, c)], Vec::new());
        Ok(())
    }

    /// The value of every property of instance node `inst` (its own or the default), in the
    /// main's order.
    pub fn property_values(&self, inst: NodeId) -> Vec<(PropDef, PropValue)> {
        let doc = &self.doc;
        let Some(main) = doc.get(inst).and_then(|n| n.link).and_then(ComponentLink::main).and_then(|m| doc.get(m)) else { return Vec::new() };
        main.comp.defs.iter().filter_map(|d| Some((d.clone(), prop_value(doc, inst, &d.name)?))).collect()
    }

    /// Writes the overrides of outer instance `inst` into its main component (and clears
    /// them), so every instance shows them. One undo step; none without overrides.
    pub fn push_to_main(&mut self, inst: NodeId) -> Result<(), ComponentError> {
        if self.busy() {
            return Err(ComponentError::Busy);
        }
        let main = self.doc.get(inst).filter(|n| is_instance(n) && n.origin.is_none()).and_then(|n| n.link).and_then(ComponentLink::main);
        let main = main.ok_or(ComponentError::NotInstance)?;
        if self.doc.get(main).is_none() {
            return Err(ComponentError::MainMissing);
        }
        let mut ops = Vec::new();
        for n in subtree(&self.doc, inst).into_iter().filter(|n| !n.overrides.is_empty()) {
            if let Some(src) = source_of(&self.doc, n.id).and_then(|s| self.doc.get(s)).cloned() {
                let mut new = src.clone();
                // The root's visibility is its own, not the main's.
                for f in n.overrides.iter().filter(|f| !(n.id == inst && **f == OverrideField::Visible)) {
                    take(&mut new, &n, *f);
                }
                if new != src {
                    crate::set_node(&mut self.doc, &new);
                    ops.push(Op::SetNode { old: Box::new(src), new: Box::new(new) });
                }
            }
            let mut cleared = n.clone();
            cleared.overrides.clear();
            crate::set_node(&mut self.doc, &cleared);
            ops.push(Op::SetNode { old: Box::new(n), new: Box::new(cleared) });
        }
        let sel = self.selection.clone();
        self.commit(ops, sel.clone(), sel);
        Ok(())
    }

    /// Recreates the deleted main component of outer instance `inst` from it, beside it on
    /// its page, with the ids the main had: every instance of it follows it again. One undo
    /// step; returns the main.
    pub fn restore_main(&mut self, inst: NodeId) -> Result<NodeId, ComponentError> {
        if self.busy() {
            return Err(ComponentError::Busy);
        }
        let doc = &self.doc;
        let main = doc.get(inst).filter(|n| is_instance(n) && n.origin.is_none()).and_then(|n| n.link).and_then(ComponentLink::main);
        let main = main.ok_or(ComponentError::NotInstance)?;
        if doc.get(main).is_some() {
            return Err(ComponentError::MainExists);
        }
        let nodes = subtree(doc, inst);
        // Old id -> the id it mirrored (which the restored main gets back).
        let mut ids = BTreeMap::from([(inst, main)]);
        for n in &nodes[1..] {
            ids.insert(n.id, n.origin.ok_or(ComponentError::NotInstance)?);
        }
        let unique: BTreeSet<NodeId> = ids.values().copied().collect();
        if unique.len() != ids.len() || unique.iter().any(|id| doc.get(*id).is_some()) {
            return Err(ComponentError::MainExists);
        }
        // Nested instances become instances in the main: their layers mirror the matching
        // layers of their own mains.
        let (mut tops, mut map) = (BTreeSet::new(), BTreeMap::new());
        for n in nodes.iter().skip(1).filter(|n| is_instance(n)) {
            if let Some(m) = n.link.and_then(ComponentLink::main).filter(|_| !map.contains_key(&n.id)) {
                tops.insert(n.id);
                same_shape(doc, n.id, m, &mut map);
            }
        }
        let page = page_of(doc, inst).ok_or(ComponentError::NotInstance)?;
        let pw = world_transform(doc, page).filter(|a| invertible(*a)).ok_or(ComponentError::NotInstance)?;
        let wt = world_transform(doc, inst).ok_or(ComponentError::NotInstance)?;
        let width = world_bounds(doc, inst).map_or(0.0, |b| b.width());
        let mut restored = Vec::new();
        for n in &nodes {
            let mut r = n.clone();
            r.id = ids[&n.id];
            r.children = n.children.iter().map(|c| ids[c]).collect();
            r.overrides.clear();
            r.comp = ComponentProps { values: if tops.contains(&n.id) { n.comp.values.clone() } else { Default::default() }, ..Default::default() };
            if n.id == inst {
                (r.parent, r.link, r.origin) = (Some(page), Some(ComponentLink::Main), None);
                r.transform = pw.inverse() * Affine::translate((width + 40.0, 0.0)) * wt;
            } else {
                r.parent = n.parent.map(|p| ids[&p]);
                r.origin = if tops.contains(&n.id) { None } else { map.get(&n.id).copied() };
                let src = if tops.contains(&n.id) { n.link.and_then(ComponentLink::main) } else { r.origin };
                if let Some(s) = src.and_then(|s| doc.get(s)) {
                    r.overrides = ALL.into_iter().filter(|f| (*f != OverrideField::Size || tops.contains(&n.id)) && !same(&r, s, *f)).collect();
                }
            }
            restored.push(r);
        }
        let index = self.doc.children(page).len();
        self.doc.restore(restored, index).map_err(|_| ComponentError::MainExists)?;
        let mut ops = vec![Op::Insert { nodes: subtree(&self.doc, main), index }];
        // The instance now matches its main.
        for n in nodes.into_iter().filter(|n| !n.overrides.is_empty()) {
            let mut new = n.clone();
            new.overrides.clear();
            crate::set_node(&mut self.doc, &new);
            ops.push(Op::SetNode { old: Box::new(n), new: Box::new(new) });
        }
        let before = std::mem::replace(&mut self.selection, vec![main]);
        self.commit(ops, before, vec![main]);
        Ok(main)
    }
}
