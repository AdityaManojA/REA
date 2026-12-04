//! Developer handoff edits (wave 5): a node's annotations, dev links and ready mark, each
//! change one undo step through the generic whole-node op.

use rf_model::{can_mark_ready, fingerprint, Handoff, NodeId};

use crate::{is_page_or_root, Editor, Op};

impl Editor {
    /// Replaces `id`'s handoff data (one undo step). False (no step) when unchanged, invalid
    /// (see `Handoff::is_valid`), a ready mark on a node that cannot take one, `id` is
    /// unknown, the root or a page, or while busy.
    pub fn set_handoff(&mut self, id: NodeId, handoff: Handoff) -> bool {
        if self.busy() || is_page_or_root(&self.doc, id) || !handoff.is_valid() {
            return false;
        }
        let Some(old) = self.doc.get(id).cloned() else {
            return false;
        };
        if old.handoff == handoff
            || (handoff.ready.is_some()
                && old.handoff.ready != handoff.ready
                && !can_mark_ready(&self.doc, id))
        {
            return false;
        }
        let mut new = old.clone();
        new.handoff = handoff;
        let op = Op::SetNode {
            old: Box::new(old),
            new: Box::new(new),
        };
        op.apply(&mut self.doc);
        let sel = self.selection.clone();
        self.commit(vec![op], sel.clone(), sel);
        true
    }

    /// Marks top-level frame `id` ready for handoff as it is now (again, when it changed
    /// since), or clears the mark. One undo step; false when nothing changes or `id` is not
    /// a frame directly on a page.
    pub fn set_ready(&mut self, id: NodeId, ready: bool) -> bool {
        if !can_mark_ready(&self.doc, id) {
            return false;
        }
        let Some(mut h) = self.doc.get(id).map(|n| n.handoff.clone()) else {
            return false;
        };
        h.ready = if ready {
            fingerprint(&self.doc, id)
        } else {
            None
        };
        self.set_handoff(id, h)
    }
}

#[cfg(test)]
mod tests {
    use crate::Editor;
    use kurbo::Size;
    use rf_model::{
        handoff_status, Annotation, DevLink, Document, HandoffStatus, NewNode, NodeKind,
    };

    #[test]
    fn handoff_edits_are_undoable_steps() {
        let mut doc = Document::new(1);
        let page = doc.first_page();
        let f = doc
            .insert(
                page,
                0,
                NewNode::new(NodeKind::Frame, "Screen", Size::new(100.0, 80.0)),
            )
            .unwrap();
        let r = doc
            .insert(
                f,
                0,
                NewNode::new(NodeKind::RoundedRectangle, "Card", Size::new(10.0, 10.0)),
            )
            .unwrap();
        let mut e = Editor::new(doc);
        let mut h = e.doc().get(r).unwrap().handoff.clone();
        h.annotations.push(Annotation {
            text: "16 px from the edge".into(),
            properties: vec!["position".into()],
        });
        h.links.push(DevLink {
            title: "Ticket".into(),
            url: "https://example.com/t/1".into(),
        });
        assert!(e.set_handoff(r, h.clone()));
        assert!(!e.set_handoff(r, h.clone()), "unchanged: no step");
        let mut bad = h.clone();
        bad.links[0].url = "file:///etc/passwd".into();
        assert!(!e.set_handoff(r, bad), "invalid");
        let mut ready = h.clone();
        ready.ready = Some(1);
        assert!(
            !e.set_handoff(r, ready),
            "only top-level frames are marked ready"
        );
        assert!(!e.set_ready(r, true));
        assert!(e.set_ready(f, true));
        assert_eq!(handoff_status(e.doc(), f), Some(HandoffStatus::Ready));
        e.select_ids(&[r], false);
        e.set_opacity(0.5);
        assert_eq!(handoff_status(e.doc(), f), Some(HandoffStatus::Changed));
        assert!(e.set_ready(f, true), "marked again");
        assert_eq!(handoff_status(e.doc(), f), Some(HandoffStatus::Ready));
        e.undo();
        e.undo();
        e.undo();
        assert_eq!(handoff_status(e.doc(), f), Some(HandoffStatus::NotReady));
        assert_eq!(e.doc().get(r).unwrap().handoff, h);
        e.undo();
        assert!(e.doc().get(r).unwrap().handoff.is_empty());
    }
}
