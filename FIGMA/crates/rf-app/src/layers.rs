//! Layers list: the node tree as rows. Rows select with `Editor::select_ids`, so hidden,
//! locked and covered nodes can be selected too.

use rf_model::{Document, NodeId, NodeKind};

#[derive(Debug, Clone, PartialEq)]
pub struct Row {
    pub id: NodeId,
    /// 0 for the children of the page (artboards).
    pub depth: usize,
    pub kind: NodeKind,
    pub name: String,
    pub visible: bool,
    pub locked: bool,
}

/// Every node of page `page` (the page itself excluded), depth-first, top-most (front)
/// first at every level.
pub fn rows(doc: &Document, page: NodeId) -> Vec<Row> {
    let mut out = Vec::new();
    let mut stack: Vec<(NodeId, usize)> = doc.children(page).iter().map(|id| (*id, 0)).collect();
    while let Some((id, depth)) = stack.pop() {
        let Some(n) = doc.get(id) else { continue };
        out.push(Row { id, depth, kind: n.kind, name: n.name.clone(), visible: n.visible, locked: n.locked });
        stack.extend(n.children.iter().map(|c| (*c, depth + 1)));
    }
    out
}

/// Short label for a kind (the layers list draws an icon instead).
#[cfg(test)]
pub fn kind_label(kind: NodeKind) -> &'static str {
    match kind {
        NodeKind::Frame => "Frame",
        NodeKind::Image => "Image",
        NodeKind::Text => "Text",
        NodeKind::Group => "Group",
        NodeKind::RoundedRectangle => "Rect",
        NodeKind::Instance => "Instance",
        NodeKind::Symbol => "Component",
        NodeKind::Vector => "Vector",
        NodeKind::Star => "Star",
        NodeKind::Line => "Line",
        NodeKind::Ellipse => "Ellipse",
        NodeKind::RegularPolygon => "Polygon",
        NodeKind::Page => "Page",
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use kurbo::{Affine, Size};
    use rf_model::{Color, NewNode, Paint, Stroke};

    fn fill() -> Paint {
        Paint::Solid(Color { r: 0.0, g: 0.0, b: 0.0, a: 1.0 })
    }

    /// Artboard "A" (with rect "r" then ellipse "e" in front), then artboard "B" in front.
    fn doc() -> (Document, [NodeId; 4]) {
        let mut doc = Document::new(1);
        let root = doc.first_page();
        let mut a = NewNode::new(NodeKind::Frame, "A", Size::new(200.0, 200.0));
        a.fills = vec![fill()];
        let a = doc.insert(root, 0, a).unwrap();
        let mut r = NewNode::new(NodeKind::RoundedRectangle, "r", Size::new(100.0, 100.0));
        r.transform = Affine::translate((10.0, 10.0));
        r.fills = vec![fill()];
        let r = doc.insert(a, 0, r).unwrap();
        let mut e = NewNode::new(NodeKind::Ellipse, "e", Size::new(50.0, 50.0));
        e.transform = Affine::translate((20.0, 20.0));
        e.fills = vec![fill()];
        let e = doc.insert(a, 1, e).unwrap();
        let mut b = NewNode::new(NodeKind::Frame, "B", Size::new(100.0, 100.0));
        b.transform = Affine::translate((300.0, 0.0));
        b.strokes = vec![Stroke { paint: fill(), width: 1.0, ..Default::default() }];
        let b = doc.insert(root, 1, b).unwrap();
        (doc, [a, r, e, b])
    }

    #[test]
    fn rows_are_top_most_first_with_depth() {
        let (doc, [a, r, e, b]) = doc();
        let got: Vec<(NodeId, usize, &str)> =
            rows(&doc, doc.first_page()).iter().map(|row| (row.id, row.depth, kind_label(row.kind))).collect();
        assert_eq!(got, vec![(b, 0, "Frame"), (a, 0, "Frame"), (e, 1, "Ellipse"), (r, 1, "Rect")]);
        assert_eq!(rows(&doc, doc.first_page())[1].name, "A");
    }

    #[test]
    fn selecting_rows_matches_canvas_selection() {
        let (doc, [a, r, e, b]) = doc();
        let mut ed = rf_editor::Editor::new(doc);
        ed.select_ids(&[r], false);
        assert_eq!(ed.selection(), [r]);
        ed.select_ids(&[e], true);
        assert_eq!(ed.selection(), [r, e]);
        // Shift on a selected row removes it.
        ed.select_ids(&[r], true);
        assert_eq!(ed.selection(), [e]);
        ed.select_ids(&[a], false);
        assert_eq!(ed.selection(), [a]);
        ed.select_ids(&[b], false);
        assert_eq!(ed.selection(), [b]);
    }

    #[test]
    fn hidden_locked_or_covered_nodes_can_be_picked_from_a_row() {
        let (mut doc, [_, r, e, _]) = doc();
        doc.get_mut(e).unwrap().transform = Affine::translate((0.0, 0.0));
        doc.get_mut(e).unwrap().size = Size::new(300.0, 300.0);
        doc.get_mut(r).unwrap().locked = true;
        let mut ed = rf_editor::Editor::new(doc);
        ed.select_ids(&[r], false);
        assert_eq!(ed.selection(), [r], "covered and locked");
        let (mut doc, [_, r, ..]) = self::doc();
        doc.get_mut(r).unwrap().visible = false;
        let mut ed = rf_editor::Editor::new(doc);
        ed.select_ids(&[r], false);
        assert_eq!(ed.selection(), [r], "hidden");
        assert!(!rows(ed.doc(), ed.current_page()).iter().find(|row| row.id == r).unwrap().visible);
    }
}
