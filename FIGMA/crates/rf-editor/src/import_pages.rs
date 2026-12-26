//! Adding the pages of another document (an imported file) to this one: one undo step.

use kurbo::Vec2;
use rf_model::{Document, NodeId};

use crate::Editor;

impl Editor {
    /// Adds every page of `src`, with its layers and background, after the last page (named
    /// as in `src`), as one undo step labelled `label`, and shows the first one added.
    /// Inside an open `begin_group` it becomes part of that group instead. Returns the new
    /// pages: fewer when `MAX_PAGES` is reached, none when busy.
    pub fn add_pages_from(&mut self, src: &Document, label: &str) -> Vec<NodeId> {
        let own = self.group.is_none();
        if own && !self.begin_group(label) {
            return Vec::new();
        }
        let mut added = Vec::new();
        for p in src.pages() {
            let Some(from) = src.get(p) else { continue };
            let Some(page) = self.add_page(Some(&from.name)) else { break };
            if let Some(c) = from.fills.first().and_then(rf_model::Paint::solid_color) {
                self.set_page_background(page, c);
            }
            // `paste` takes the first page of its clipboard: a copy holding only this page.
            let mut clip = src.clone();
            for other in src.pages().into_iter().filter(|o| *o != p) {
                let _ = clip.remove(other);
            }
            self.paste(&clip, Vec2::ZERO);
            added.push(page);
        }
        if own && added.is_empty() {
            self.cancel_group();
        } else if own {
            self.end_group();
        }
        if let Some(first) = added.first() {
            self.set_current_page(*first);
            self.select_ids(&[], false);
        }
        added
    }
}

#[cfg(test)]
mod tests {
    use kurbo::{Affine, Size};
    use rf_model::{Color, NewNode, NodeKind, Paint};

    use crate::Editor;

    #[test]
    fn pages_of_another_document_are_added_as_one_step() {
        let mut src = rf_model::Document::new(7);
        let first = src.first_page();
        src.get_mut(first).unwrap().name = "Cover".into();
        let mut r = NewNode::new(NodeKind::RoundedRectangle, "Box", Size::new(10.0, 10.0));
        r.transform = Affine::translate((40.0, 50.0));
        src.insert(first, 0, r).unwrap();
        let root = src.root();
        let second = src.insert(root, 1, NewNode::new(NodeKind::Page, "Second", Size::ZERO)).unwrap();
        src.get_mut(second).unwrap().fills = vec![Paint::Solid(Color { r: 1.0, g: 0.0, b: 0.0, a: 1.0 })];
        src.insert(second, 0, NewNode::new(NodeKind::Ellipse, "Dot", Size::new(5.0, 5.0))).unwrap();

        let mut ed = Editor::new(rf_model::Document::new(1));
        let added = ed.add_pages_from(&src, "Import");
        assert_eq!(added.len(), 2);
        assert_eq!(ed.doc().pages().len(), 3);
        assert_eq!(ed.current_page(), added[0]);
        let names: Vec<String> = ed.pages().into_iter().map(|(_, n)| n).collect();
        assert_eq!(names[1..], ["Cover".to_string(), "Second".to_string()]);
        let kids = ed.doc().children(added[0]);
        assert_eq!(kids.len(), 1);
        assert_eq!(ed.doc().get(kids[0]).unwrap().transform, Affine::translate((40.0, 50.0)));
        assert!(ed.doc().get(added[1]).unwrap().fills[0].solid_color().is_some());
        assert!(ed.undo());
        assert_eq!(ed.doc().pages().len(), 1);
    }
}
