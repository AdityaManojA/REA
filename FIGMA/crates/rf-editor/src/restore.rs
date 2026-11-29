//! Restoring a whole earlier version of the document as one undo step.

use crate::arrange::{clone_into, copy_images, image_refs};
use crate::{Editor, Op};
use kurbo::Affine;
use rf_model::Document;

impl Editor {
    /// Replaces the document's pages (with their layers and ruler guides) with those of
    /// `snap`, an earlier version of it, as ONE undo step; images the layers use are copied
    /// in. Everything gets fresh ids; the page at the current page's position (else the
    /// first) becomes current; the selection is cleared. Undo shows the page that was current
    /// before. False (nothing changed) while busy or when an image of `snap` cannot be added.
    /// A snapshot saved before pages existed loads as one page (see `rf_model::Document`).
    pub fn restore_snapshot(&mut self, snap: &Document) -> bool {
        if self.busy() {
            return false;
        }
        self.end_paint_edit();
        let root = self.doc.root();
        if !copy_images(&mut self.doc, snap, image_refs(snap)) {
            return false;
        }
        let at = self.doc.pages().iter().position(|p| *p == self.page).unwrap_or(0);
        let mut ops = Vec::new();
        let mut pages = Vec::new();
        // New pages first, so the document always has one.
        for (i, top) in snap.pages().iter().enumerate() {
            let Some(id) = clone_into(&mut self.doc, snap, *top, root, i, Affine::IDENTITY) else { continue };
            // Record the subtree as inserted (root first, as `Document::remove` lists it).
            if let Ok(nodes) = self.doc.remove(id) {
                let r = self.doc.restore(nodes.clone(), i);
                debug_assert!(r.is_ok());
                ops.push(Op::Insert { nodes, index: i });
                pages.push(id);
            }
        }
        let Some(&first) = pages.first() else {
            for op in ops.iter().rev() {
                op.revert(&mut self.doc);
            }
            return false;
        };
        let n = pages.len();
        let old_pages = self.doc.children(root)[n..].to_vec();
        for id in old_pages {
            if let Ok(nodes) = self.doc.remove(id) {
                ops.push(Op::Remove { nodes, index: n });
            }
        }
        let before = std::mem::take(&mut self.selection);
        let (old_page, new_page) = (self.page, pages.get(at).copied().unwrap_or(first));
        self.page = new_page;
        self.commit_pages(ops, before, Vec::new(), old_page, new_page);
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
        let root = d.first_page();
        for (i, n) in names.iter().enumerate() {
            let mut node = NewNode::new(NodeKind::RoundedRectangle, *n, Size::new(10.0, 10.0));
            node.transform = kurbo::Affine::translate((i as f64 * 20.0, 0.0));
            d.insert(root, i, node).unwrap();
        }
        d
    }

    fn names(e: &Editor) -> Vec<String> {
        let d = e.doc();
        d.children(d.first_page()).iter().map(|id| d.get(*id).unwrap().name.clone()).collect()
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
