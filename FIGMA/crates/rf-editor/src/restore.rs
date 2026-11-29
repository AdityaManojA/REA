//! Restoring a whole earlier version of the document as one undo step.

use crate::arrange::{clone_into, copy_images, image_refs};
use crate::{Editor, Op};
use rf_model::Document;

impl Editor {
    /// Replaces the document's layers (and ruler guides) with those of `snap`, an earlier
    /// version of it, as ONE undo step; images the layers use are copied in. The layers get
    /// fresh ids; the selection is cleared. False (nothing changed) while busy or when an
    /// image of `snap` cannot be added.
    pub fn restore_snapshot(&mut self, snap: &Document) -> bool {
        if self.busy() {
            return false;
        }
        self.end_paint_edit();
        let root = self.doc.root();
        if !copy_images(&mut self.doc, snap, image_refs(snap)) {
            return false;
        }
        let mut ops = Vec::new();
        for id in self.doc.children(root).to_vec() {
            if let Ok(nodes) = self.doc.remove(id) {
                ops.push(Op::Remove { nodes, index: 0 });
            }
        }
        for (i, top) in snap.children(snap.root()).iter().enumerate() {
            let Some(t) = snap.get(*top).map(|n| n.transform) else { continue };
            let Some(id) = clone_into(&mut self.doc, snap, *top, root, i, t) else { continue };
            // Record the subtree as inserted (root first, as `Document::remove` lists it).
            if let Ok(nodes) = self.doc.remove(id) {
                let r = self.doc.restore(nodes.clone(), i);
                debug_assert!(r.is_ok());
                ops.push(Op::Insert { nodes, index: i });
            }
        }
        if self.doc.guides() != snap.guides() {
            let old = self.doc.guides().to_vec();
            self.doc.set_guides(snap.guides().to_vec());
            ops.push(Op::SetGuides { old, new: self.doc.guides().to_vec() });
        }
        let before = std::mem::take(&mut self.selection);
        self.commit(ops, before, Vec::new());
        true
    }
}

#[cfg(test)]
mod tests {
    use crate::Editor;
    use kurbo::Size;
    use rf_model::{Document, NewNode, NodeKind};

    fn doc(names: &[&str]) -> Document {
        let mut d = Document::new(1);
        let root = d.root();
        for (i, n) in names.iter().enumerate() {
            let mut node = NewNode::new(NodeKind::RoundedRectangle, *n, Size::new(10.0, 10.0));
            node.transform = kurbo::Affine::translate((i as f64 * 20.0, 0.0));
            d.insert(root, i, node).unwrap();
        }
        d
    }

    fn names(e: &Editor) -> Vec<String> {
        let d = e.doc();
        d.children(d.root()).iter().map(|id| d.get(*id).unwrap().name.clone()).collect()
    }

    #[test]
    fn restore_is_one_undoable_step() {
        let mut e = Editor::new(doc(&["a", "b", "c"]));
        assert!(!e.is_dirty());
        assert!(e.restore_snapshot(&doc(&["x", "y"])));
        assert_eq!(names(&e), ["x", "y"]);
        assert!(e.is_dirty() && e.selection().is_empty());
        assert!(e.undo());
        assert_eq!(names(&e), ["a", "b", "c"]);
        assert!(!e.is_dirty(), "back to the saved state");
        assert!(!e.can_undo());
        assert!(e.redo());
        assert_eq!(names(&e), ["x", "y"]);
        // Restoring a snapshot that shares ids with the current document still works.
        let snap = e.doc().clone();
        assert!(e.restore_snapshot(&snap));
        assert_eq!(names(&e), ["x", "y"]);
    }
}
