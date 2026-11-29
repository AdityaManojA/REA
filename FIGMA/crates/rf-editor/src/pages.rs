//! Pages: the current page (editor state, like the selection) and the page commands, each
//! one undo step. Undo and redo show the page a step was made on again.

use crate::{subtree, Editor, Op};
use kurbo::{Affine, Size};
use rf_model::{Color, NewNode, NodeId, NodeKind, Paint, MAX_PAGES};

impl Editor {
    /// The pages, in order, with their names.
    pub fn pages(&self) -> Vec<(NodeId, String)> {
        self.doc.pages().into_iter().filter_map(|id| Some((id, self.doc.get(id)?.name.clone()))).collect()
    }

    /// The page shown and edited: new layers, paste, select all, hit-testing and the
    /// default parent of every `add_*` use it.
    pub fn current_page(&self) -> NodeId {
        self.page
    }

    /// Shows page `id`: clears the selection and cancels a drag or text-edit session in
    /// progress. Not an undo step. False when `id` is not a page; true (nothing changes) when
    /// it is already the current page.
    pub fn set_current_page(&mut self, id: NodeId) -> bool {
        if !self.doc.is_page(id) {
            return false;
        }
        if id != self.page {
            self.leave_sessions();
            self.page = id;
            self.selection.clear();
        }
        true
    }

    /// Cancels a drag or text-edit session and closes a property-edit session.
    fn leave_sessions(&mut self) {
        self.cancel_drag();
        self.cancel_text_edit();
        self.end_paint_edit();
    }

    /// After undo or redo: shows `want` when it is a page, else keeps the current page while
    /// it exists, else the first page.
    pub(crate) fn show_page(&mut self, want: NodeId) {
        if self.doc.is_page(want) {
            self.page = want;
        } else if !self.doc.is_page(self.page) {
            self.page = self.doc.first_page();
        }
    }

    /// Adds an empty page after the last one, named `name` (trimmed) or "Page N", and makes
    /// it current. One undo step. None at `MAX_PAGES` pages.
    pub fn add_page(&mut self, name: Option<&str>) -> Option<NodeId> {
        if self.doc.pages().len() >= MAX_PAGES {
            return None;
        }
        self.leave_sessions();
        let name = name.map(str::trim).filter(|n| !n.is_empty()).map_or_else(|| self.next_default_name("Page"), str::to_owned);
        let root = self.doc.root();
        let index = self.doc.children(root).len();
        let id = self.doc.insert(root, index, NewNode::new(NodeKind::Page, name, Size::ZERO)).ok()?;
        let ops = vec![Op::Insert { nodes: subtree(&self.doc, id), index }];
        self.switch_with(ops, id);
        Some(id)
    }

    /// Copies page `id` with its layers and guides (fresh ids) just after it, named
    /// "<name> copy", and makes the copy current. One undo step. None when `id` is not a page
    /// or there are already `MAX_PAGES` pages.
    pub fn duplicate_page(&mut self, id: NodeId) -> Option<NodeId> {
        if !self.doc.is_page(id) || self.doc.pages().len() >= MAX_PAGES {
            return None;
        }
        self.leave_sessions();
        let root = self.doc.root();
        let index = self.doc.children(root).iter().position(|c| *c == id)? + 1;
        let mut map = crate::arrange::IdMap::new();
        let copy = self.copy_subtree(id, root, index, Affine::IDENTITY, &mut map)?;
        crate::arrange::retarget(&mut self.doc, &map);
        if let Some(n) = self.doc.get_mut(copy) {
            n.name = format!("{} copy", n.name);
        }
        let ops = vec![Op::Insert { nodes: subtree(&self.doc, copy), index }];
        self.switch_with(ops, copy);
        Some(copy)
    }

    /// Deletes page `id` with everything on it. When it is the current page, the next page
    /// (else the previous one) becomes current. One undo step; undo brings the page back
    /// and shows it. False for the last page or anything that is not a page.
    pub fn delete_page(&mut self, id: NodeId) -> bool {
        let pages = self.doc.pages();
        let Some(pos) = pages.iter().position(|p| *p == id) else { return false };
        if pages.len() < 2 {
            return false;
        }
        self.leave_sessions();
        let next = if id == self.page { pages.get(pos + 1).or(pages.get(pos.wrapping_sub(1))).copied().unwrap_or(self.page) } else { self.page };
        let root = self.doc.root();
        let Some(index) = self.doc.children(root).iter().position(|c| *c == id) else { return false };
        let Ok(nodes) = self.doc.remove(id) else { return false };
        self.switch_with(vec![Op::Remove { nodes, index }], next);
        true
    }

    /// Moves page `id` to position `index` among the pages (counted after it is taken out).
    /// One undo step. False when `id` is not a page, `index` is out of range or unchanged.
    pub fn move_page(&mut self, id: NodeId, index: usize) -> bool {
        let pages = self.doc.pages();
        let Some(old) = pages.iter().position(|p| *p == id) else { return false };
        if index >= pages.len() || index == old {
            return false;
        }
        self.leave_sessions();
        let Ok(nodes) = self.doc.remove(id) else { return false };
        if self.doc.restore(nodes.clone(), index).is_err() {
            crate::restore(&mut self.doc, &nodes, old);
            return false;
        }
        let ops = vec![Op::Remove { nodes: nodes.clone(), index: old }, Op::Insert { nodes, index }];
        let sel = self.selection.clone();
        self.commit(ops, sel.clone(), sel);
        true
    }

    /// Sets page `id`'s background colour (its only fill). One undo step, or part of an open
    /// property-edit session (`begin_paint_edit`: a colour-picker drag is one step). False
    /// when busy, `id` is not a page, the colour is invalid (channels finite, in 0..=1) or
    /// unchanged.
    pub fn set_page_background(&mut self, id: NodeId, color: Color) -> bool {
        let Some(n) = self.doc.get(id).filter(|n| n.kind == NodeKind::Page) else { return false };
        let fills = vec![Paint::Solid(color)];
        if self.busy() || !fills[0].is_valid() || n.fills == fills {
            return false;
        }
        let old = (n.fills.clone(), n.strokes.clone());
        let new = (fills, n.strokes.clone());
        crate::set_paint(&mut self.doc, id, &new);
        self.commit_property(vec![Op::SetPaint { node: id, old, new }]);
        true
    }

    /// Commits `ops` (already applied) as one step that shows `page` afterwards, clearing
    /// the selection when the page changes.
    fn switch_with(&mut self, ops: Vec<Op>, page: NodeId) {
        let (before_page, before) = (self.page, self.selection.clone());
        if page != self.page {
            self.page = page;
            self.selection.clear();
        }
        let after = self.selection.clone();
        self.commit_pages(ops, before, after, before_page, page);
    }
}

#[cfg(test)]
#[path = "page_tests.rs"]
mod tests;
