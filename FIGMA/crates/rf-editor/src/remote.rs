//! Changes made by other people (collaboration over a local network, `rf-collab`): written
//! straight into the document, outside the undo history.
//!
//! Undo stays per person: each person undoes only their own steps. A step that refers to
//! something another person has changed since (a node's own fields, a node removed, a node
//! whose children changed inside a subtree the step inserted or removed, a parent that lost
//! children under the step's insert or remove, the document's styles and variables) can no
//! longer be undone or redone safely, so it is dropped together with every step that would
//! run after it (undo runs newest first, redo oldest first). The selection keeps only nodes
//! that still exist on the current page, and a removed current page gives way to the first.

use std::collections::HashSet;

use rf_model::{Document, NodeId};

use crate::{Editor, Op, Step};

/// What a change made elsewhere did to the document.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Touched {
    /// Nodes created or whose own fields changed (anything but their children list); a
    /// moved node is here too (its parent changed).
    pub nodes: HashSet<NodeId>,
    /// Every node removed.
    pub removed: HashSet<NodeId>,
    /// Nodes whose children list changed.
    pub parents: HashSet<NodeId>,
    /// Of `parents`, those that lost a child (removed or moved out).
    pub lost: HashSet<NodeId>,
    /// The document's styles, variables, library data or scripts changed.
    pub data: bool,
}

impl Touched {
    pub fn is_empty(&self) -> bool {
        self.nodes.is_empty() && self.removed.is_empty() && self.parents.is_empty() && !self.data
    }

    /// Adds everything `other` touched.
    pub fn merge(&mut self, other: Touched) {
        self.nodes.extend(other.nodes);
        self.removed.extend(other.removed);
        self.parents.extend(other.parents);
        self.lost.extend(other.lost);
        self.data |= other.data;
    }
}

/// True when undoing or redoing `op` could clash with what `t` changed.
fn op_refers(op: &Op, t: &Touched) -> bool {
    let changed = |id: &NodeId| t.nodes.contains(id) || t.removed.contains(id);
    match op {
        Op::Insert { nodes, .. } | Op::Remove { nodes, .. } => {
            nodes.iter().any(|n| changed(&n.id) || t.parents.contains(&n.id))
                || nodes.first().and_then(|n| n.parent).is_some_and(|p| t.removed.contains(&p) || t.lost.contains(&p))
        }
        Op::SetGuides { page, .. } => changed(page),
        Op::SetDocData { .. } => t.data,
        op => op.node().is_some_and(|n| changed(&n)),
    }
}

fn step_refers(step: &Step, t: &Touched) -> bool {
    step.ops.iter().any(|op| op_refers(op, t))
}

impl Editor {
    /// Applies a change made by someone else: `apply` edits the document directly and says
    /// what it touched. Not an undo step; history that refers to what changed is dropped
    /// (see the module) and the document no longer counts as saved. Call it while no drag is
    /// in progress, and never with a change that removes the node being text-edited. An
    /// `Err` from `apply` is passed on as it is (`apply` must then leave the document as it
    /// was).
    pub fn apply_remote<E>(&mut self, apply: impl FnOnce(&mut Document) -> Result<Touched, E>) -> Result<Touched, E> {
        debug_assert!(self.drag.is_none(), "remote changes wait for the drag to end");
        let touched = apply(&mut self.doc)?;
        if touched.is_empty() {
            return Ok(touched);
        }
        self.forget_history(&touched);
        self.saved = None;
        if self.text_edit.as_ref().is_some_and(|e| self.doc.get(e.node).is_none()) {
            debug_assert!(false, "a remote change removed the node being text-edited");
            self.text_edit = None;
        }
        self.show_page(self.page);
        self.selection = self.live(&self.selection);
        Ok(touched)
    }

    /// Drops the undo and redo steps that refer to what `t` changed, with every step that
    /// would run after them.
    fn forget_history(&mut self, t: &Touched) {
        let cut = self.undo.iter().rposition(|s| step_refers(s, t)).map_or(0, |i| i + 1);
        if cut > 0 {
            self.undo.drain(..cut);
            // A property session's step and an open group's start move down with the rest.
            self.paint_edit = self.paint_edit.map(|i| i.and_then(|i| i.checked_sub(cut)));
            if let Some(g) = &mut self.group {
                g.start = g.start.saturating_sub(cut);
            }
        }
        let cut = self.redo.iter().rposition(|s| step_refers(s, t)).map_or(0, |i| i + 1);
        self.redo.drain(..cut);
    }
}

#[cfg(test)]
#[path = "remote_tests.rs"]
mod tests;
