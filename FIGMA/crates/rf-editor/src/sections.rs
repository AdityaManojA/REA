//! Sections (wave 8): labelled areas on a page that hold frames and other layers.

use kurbo::{Affine, Rect, Size};
use rf_model::{Color, Document, NewNode, NodeId, NodeKind, Paint};
use rf_scene::node_bounds;

use crate::{invertible, set_geometry, Editor, Op, MIN_SIZE};

/// After a resize of `section` from `old` (its transform when the drag began) to its current
/// transform and size: its direct children stay where they are on the page. (A resize
/// changes the transform when the top or left edge moves.)
pub(crate) fn hold_contents(doc: &mut Document, section: NodeId, old: Affine) {
    let Some(new) = doc.get(section).map(|n| n.transform).filter(|t| invertible(*t)) else { return };
    let back = new.inverse() * old;
    for c in doc.children(section).to_vec() {
        if let Some(n) = doc.get(c) {
            let geometry = (back * n.transform, n.size);
            set_geometry(doc, c, geometry);
        }
    }
}

impl Editor {
    /// Adds a section covering `world_rect` on the current page, behind everything, named
    /// "Section N", with a light grey fill; the top-level layers wholly inside it move into
    /// it. One undo step; selects it. None when either side is under 1 unit, for non-finite
    /// values, or while busy.
    pub fn add_section(&mut self, world_rect: Rect) -> Option<NodeId> {
        let r = world_rect.abs();
        if self.busy() || ![r.x0, r.y0, r.x1, r.y1].iter().all(|v| v.is_finite()) || r.width() < MIN_SIZE || r.height() < MIN_SIZE {
            return None;
        }
        let page = self.page;
        let inside: Vec<NodeId> = self
            .doc
            .children(page)
            .iter()
            .copied()
            .filter(|id| self.doc.get(*id).is_some_and(|n| n.kind != NodeKind::Section) && node_bounds(&self.doc, *id).is_some_and(|b| r.contains_rect(b)))
            .collect();
        let mut new = NewNode::new(NodeKind::Section, self.next_default_name("Section"), Size::new(r.width(), r.height()));
        new.transform = Affine::translate((r.x0, r.y0));
        new.fills.push(Paint::Solid(Color { r: 0.96, g: 0.96, b: 0.96, a: 1.0 }));
        let id = self.doc.insert(page, 0, new).ok()?;
        let mut ops = vec![Op::Insert { nodes: vec![self.doc.get(id)?.clone()], index: 0 }];
        for c in inside {
            let end = self.doc.children(id).len();
            ops.extend(self.reparent_ops(c, id, end).unwrap_or_default());
        }
        let before = std::mem::replace(&mut self.selection, vec![id]);
        self.commit(ops, before, vec![id]);
        Some(id)
    }
}
