//! Components and instances (wave 4, part 3): the commands, and the check that refuses an
//! edit changing the structure inside an instance or making a component contain itself.
//! Keeping instances in step with their mains is settle stage 1 (`settle/instances.rs`).

use std::collections::BTreeMap;
use std::fmt;

use kurbo::{Affine, Point, Vec2};
use rf_model::{in_instance, is_instance, outer_instance, would_cycle, ComponentLink, Document, NewNode, Node, NodeId, NodeKind};
use rf_scene::{node_bounds, world_transform};

use crate::settle::instances;
use crate::{invertible, subtree, Editor, Op};

/// Why a component command did nothing.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ComponentError {
    /// A drag or text edit is in progress.
    Busy,
    NothingSelected,
    /// The layers to wrap have different parents.
    DifferentParents,
    /// Not a main component.
    NotMain,
    /// Not an instance (or, for detach and swap, an instance nested inside another one).
    NotInstance,
    /// Layers inside an instance cannot be added, removed, reordered or made components.
    InsideInstance,
    /// The result would be a component containing an instance of itself.
    Cycle,
    /// The instance's main component was deleted (restore it first).
    MainMissing,
    /// Restore: the instance's main component still exists.
    MainExists,
    /// No such component property, a value of the wrong type, or a layer that cannot be
    /// bound to it.
    BadProperty,
}

impl fmt::Display for ComponentError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            ComponentError::Busy => "Finish the current drag or text edit first",
            ComponentError::NothingSelected => "Select something first",
            ComponentError::DifferentParents => "Select layers with the same parent",
            ComponentError::NotMain => "That is not a main component",
            ComponentError::NotInstance => "Select an instance (not one nested inside another instance)",
            ComponentError::InsideInstance => {
                "Layers inside an instance cannot be added, removed or reordered: edit the main component or detach the instance"
            }
            ComponentError::Cycle => "A component cannot contain an instance of itself",
            ComponentError::MainMissing => "The main component was deleted: restore it first",
            ComponentError::MainExists => "The main component still exists",
            ComponentError::BadProperty => "No such property, a value of the wrong type, or a layer that cannot use it",
        })
    }
}

impl std::error::Error for ComponentError {}

/// Refuses an edit (`ops`, already applied) that adds, removes or moves layers inside an
/// instance, or puts an instance where its main component would contain itself.
pub(crate) fn check_edit(doc: &Document, ops: &[Op]) -> Result<(), ComponentError> {
    for op in ops {
        let (nodes, inserted) = match op {
            Op::Insert { nodes, .. } => (nodes, true),
            Op::Remove { nodes, .. } => (nodes, false),
            _ => continue,
        };
        let Some(parent) = nodes[0].parent.filter(|p| doc.get(*p).is_some()) else { continue };
        if in_instance(doc, parent) {
            return Err(ComponentError::InsideInstance);
        }
        if inserted {
            for n in nodes.iter().filter(|n| n.origin.is_none()) {
                if let (Some(ComponentLink::Instance { main }), Some(p)) = (n.link, n.parent) {
                    if would_cycle(doc, main, p) {
                        return Err(ComponentError::Cycle);
                    }
                }
            }
        }
    }
    Ok(())
}

/// The page holding `id`.
pub(crate) fn page_of(doc: &Document, id: NodeId) -> Option<NodeId> {
    std::iter::successors(Some(id), |c| doc.get(*c).and_then(|n| n.parent)).find(|c| doc.is_page(*c))
}

/// An outer instance: an instance not nested inside another one.
fn is_outer(n: &Node) -> bool {
    is_instance(n) && n.origin.is_none()
}

/// True when the subtrees of `a` and `b` have the same shape: kinds and child counts.
pub(crate) fn same_shape(doc: &Document, a: NodeId, b: NodeId, map: &mut BTreeMap<NodeId, NodeId>) -> bool {
    let (Some(x), Some(y)) = (doc.get(a), doc.get(b)) else { return false };
    if x.kind != y.kind || x.children.len() != y.children.len() {
        return false;
    }
    map.insert(a, b);
    x.children.iter().zip(&y.children).all(|(c, d)| same_shape(doc, *c, *d, map))
}

impl Editor {
    /// Why the last edit was refused, once.
    pub fn take_refusal(&mut self) -> Option<String> {
        self.refusal.take()
    }

    /// Every main component of the document (all pages), in document order.
    pub fn main_components(&self) -> Vec<NodeId> {
        let doc = &self.doc;
        let mut out = Vec::new();
        let mut stack = vec![doc.root()];
        while let Some(id) = stack.pop() {
            let Some(n) = doc.get(id) else { continue };
            if n.link == Some(ComponentLink::Main) {
                out.push(id);
            }
            stack.extend(n.children.iter().rev());
        }
        out
    }

    /// The main component of the nearest instance holding `id` (itself included).
    pub fn instance_main(&self, id: NodeId) -> Option<NodeId> {
        std::iter::successors(self.doc.get(id), |n| n.parent.and_then(|p| self.doc.get(p))).find_map(|n| n.link.and_then(ComponentLink::main))
    }

    /// Makes the selection a main component: one selected frame (not a component or
    /// instance yet) becomes one; otherwise the selected layers (same parent) are wrapped in
    /// a new frame "Component N" first. One undo step; the component is selected.
    pub fn create_component(&mut self) -> Result<NodeId, ComponentError> {
        if self.busy() {
            return Err(ComponentError::Busy);
        }
        let mut ids = self.top_level_selection();
        let Some(first) = ids.first().copied() else { return Err(ComponentError::NothingSelected) };
        if ids.iter().any(|id| in_instance(&self.doc, *id)) {
            return Err(ComponentError::InsideInstance);
        }
        let before = self.selection.clone();
        if let [one] = ids[..] {
            if let Some(n) = self.doc.get(one).filter(|n| n.kind == NodeKind::Frame && n.link.is_none()) {
                let mut new = n.clone();
                new.link = Some(ComponentLink::Main);
                let old = n.clone();
                crate::set_node(&mut self.doc, &new);
                self.selection = vec![one];
                self.commit(vec![Op::SetNode { old: Box::new(old), new: Box::new(new) }], before, vec![one]);
                return Ok(one);
            }
        }
        let parent = self.doc.get(first).and_then(|n| n.parent).ok_or(ComponentError::NothingSelected)?;
        if ids.iter().any(|id| self.doc.get(*id).and_then(|n| n.parent) != Some(parent)) {
            return Err(ComponentError::DifferentParents);
        }
        let pw = world_transform(&self.doc, parent).filter(|a| invertible(*a)).ok_or(ComponentError::NothingSelected)?;
        let pos = |id: &NodeId| self.doc.children(parent).iter().position(|c| c == id).unwrap_or(0);
        ids.sort_by_key(pos);
        let top = ids.iter().map(pos).max().unwrap_or(0);
        let local = ids
            .iter()
            .filter_map(|id| node_bounds(&self.doc, *id))
            .map(|b| pw.inverse().transform_rect_bbox(b))
            .reduce(|a, b| a.union(b))
            .unwrap_or_default();
        let mut new = NewNode::new(NodeKind::Frame, self.next_default_name("Component"), local.size());
        new.transform = Affine::translate(local.origin().to_vec2());
        let frame = self.doc.insert(parent, top + 1, new).map_err(|_| ComponentError::NothingSelected)?;
        if let Some(f) = self.doc.get_mut(frame) {
            (f.link, f.clips_content) = (Some(ComponentLink::Main), false);
        }
        let mut ops = vec![Op::Insert { nodes: subtree(&self.doc, frame), index: top + 1 }];
        let shift = Affine::translate(-local.origin().to_vec2());
        for (k, id) in ids.iter().enumerate() {
            let t = self.doc.get(*id).map_or(Affine::IDENTITY, |n| n.transform);
            ops.extend(self.relocate(*id, frame, k, shift * t));
        }
        self.selection = vec![frame];
        self.commit(ops, before, vec![frame]);
        Ok(frame)
    }

    /// Places an instance of main component `main` centred on `at` (world), on top of the
    /// current page's artboard under it (else the page). One undo step; it is selected.
    pub fn create_instance(&mut self, main: NodeId, at: Point) -> Result<NodeId, ComponentError> {
        if self.busy() {
            return Err(ComponentError::Busy);
        }
        let Some(m) = self.doc.get(main).filter(|m| m.link == Some(ComponentLink::Main)) else { return Err(ComponentError::NotMain) };
        if !(at.x.is_finite() && at.y.is_finite()) {
            return Err(ComponentError::NothingSelected);
        }
        let (name, size) = (m.name.clone(), m.size);
        let parent = self.drop_target(at);
        if would_cycle(&self.doc, main, parent) {
            return Err(ComponentError::Cycle);
        }
        let pw = world_transform(&self.doc, parent).filter(|a| invertible(*a)).ok_or(ComponentError::NotMain)?;
        let mut new = NewNode::new(NodeKind::Frame, name, size);
        new.transform = pw.inverse() * Affine::translate(at.to_vec2() - Vec2::new(size.width, size.height) / 2.0);
        let index = self.doc.children(parent).len();
        let id = self.doc.insert(parent, index, new).map_err(|_| ComponentError::NotMain)?;
        if let Some(n) = self.doc.get_mut(id) {
            n.link = Some(ComponentLink::Instance { main });
        }
        // Settle fills it in from the main (stage 1) in the same step.
        let before = std::mem::replace(&mut self.selection, vec![id]);
        self.commit(vec![Op::Insert { nodes: subtree(&self.doc, id), index }], before, vec![id]);
        Ok(id)
    }

    /// Turns each of the outer instances `ids` into a plain frame keeping how it looks.
    /// One undo step; returns the detached ones.
    pub fn detach(&mut self, ids: &[NodeId]) -> Result<Vec<NodeId>, ComponentError> {
        if self.busy() {
            return Err(ComponentError::Busy);
        }
        let ids: Vec<NodeId> = ids.iter().copied().filter(|id| self.doc.get(*id).is_some_and(is_outer)).collect();
        if ids.is_empty() {
            return Err(ComponentError::NotInstance);
        }
        let mut ops = Vec::new();
        for id in &ids {
            ops.extend(instances::detach(&mut self.doc, *id));
        }
        let sel = self.selection.clone();
        self.commit(ops, sel.clone(), sel);
        Ok(ids)
    }

    /// Makes outer instance `inst` an instance of main component `main`. Overrides are kept
    /// when both mains have the same structure (kinds and child counts), else dropped. One
    /// undo step; nothing happens for the main it already has.
    pub fn swap(&mut self, inst: NodeId, main: NodeId) -> Result<(), ComponentError> {
        if self.busy() {
            return Err(ComponentError::Busy);
        }
        let ops = self.swap_ops(inst, main)?;
        if ops.is_empty() {
            return Ok(());
        }
        // Settle rebuilds the instance from its new main in the same step.
        let sel = self.selection.clone();
        self.commit(ops, sel.clone(), sel);
        Ok(())
    }

    /// `swap` without the commit: the ops are applied.
    pub(crate) fn swap_ops(&mut self, inst: NodeId, main: NodeId) -> Result<Vec<Op>, ComponentError> {
        let Some(old_main) = self.doc.get(inst).filter(|n| is_outer(n)).and_then(|n| n.link).and_then(ComponentLink::main) else {
            return Err(ComponentError::NotInstance);
        };
        if self.doc.get(main).is_none_or(|m| m.link != Some(ComponentLink::Main)) {
            return Err(ComponentError::NotMain);
        }
        if main == old_main {
            return Ok(Vec::new());
        }
        if self.doc.get(inst).and_then(|n| n.parent).is_some_and(|p| would_cycle(&self.doc, main, p)) {
            return Err(ComponentError::Cycle);
        }
        let mut map = BTreeMap::new();
        let keep = same_shape(&self.doc, old_main, main, &mut map);
        let mut ops = Vec::new();
        for old in subtree(&self.doc, inst) {
            let mut new = old.clone();
            if old.id == inst {
                new.link = Some(ComponentLink::Instance { main });
            } else {
                new.origin = if keep { old.origin.map(|o| map.get(&o).copied().unwrap_or(o)) } else { None };
            }
            if !keep {
                new.overrides.clear();
            }
            if new != old {
                crate::set_node(&mut self.doc, &new);
                ops.push(Op::SetNode { old: Box::new(old), new: Box::new(new) });
            }
        }
        Ok(ops)
    }

    /// Clears the overrides of `id`: on an outer instance, of every node in it; on a node
    /// inside an instance, its own. The values come back from the main. One undo step
    /// (none when there was nothing to clear).
    pub fn reset_overrides(&mut self, id: NodeId) -> Result<(), ComponentError> {
        if self.busy() {
            return Err(ComponentError::Busy);
        }
        let Some(outer) = outer_instance(&self.doc, id) else { return Err(ComponentError::NotInstance) };
        let nodes = if id == outer { subtree(&self.doc, id) } else { self.doc.get(id).cloned().into_iter().collect() };
        let mut ops = Vec::new();
        for old in nodes.into_iter().filter(|n| !n.overrides.is_empty()) {
            let mut new = old.clone();
            new.overrides.clear();
            crate::set_node(&mut self.doc, &new);
            ops.push(Op::SetNode { old: Box::new(old), new: Box::new(new) });
        }
        if ops.is_empty() {
            return Ok(());
        }
        // Settle brings the main's values back in the same step.
        let sel = self.selection.clone();
        self.commit(ops, sel.clone(), sel);
        Ok(())
    }

    /// Shows the main component of the instance holding `id` (its page) and selects it.
    pub fn go_to_main(&mut self, id: NodeId) -> Result<NodeId, ComponentError> {
        if self.busy() {
            return Err(ComponentError::Busy);
        }
        let main = self.instance_main(id).ok_or(ComponentError::NotInstance)?;
        if self.doc.get(main).is_none() {
            return Err(ComponentError::MainMissing);
        }
        let page = page_of(&self.doc, main).ok_or(ComponentError::NotMain)?;
        self.set_current_page(page);
        self.select_ids(&[main], false);
        Ok(main)
    }
}

#[cfg(test)]
#[path = "components_tests.rs"]
mod tests;
