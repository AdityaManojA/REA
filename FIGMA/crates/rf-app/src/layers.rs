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
    /// Used as a mask (clips the layers above it).
    pub mask: bool,
    /// A main component or an instance (its own icon).
    pub link: Option<rf_model::ComponentLink>,
}

/// Every node of page `page` (the page itself excluded), depth-first, top-most (front)
/// first at every level.
pub fn rows(doc: &Document, page: NodeId) -> Vec<Row> {
    order(doc, page).into_iter().filter_map(|(id, depth)| row(doc, id, depth)).collect()
}

/// The id and depth of each of [`rows`], without building them (the list builds only the
/// rows in view).
pub fn order(doc: &Document, page: NodeId) -> Vec<(NodeId, usize)> {
    let mut out = Vec::new();
    let mut stack: Vec<(NodeId, usize)> = doc.children(page).iter().map(|id| (*id, 0)).collect();
    while let Some((id, depth)) = stack.pop() {
        let Some(n) = doc.get(id) else { continue };
        out.push((id, depth));
        stack.extend(n.children.iter().map(|c| (*c, depth + 1)));
    }
    out
}

/// The row of node `id` at `depth`.
pub fn row(doc: &Document, id: NodeId, depth: usize) -> Option<Row> {
    let n = doc.get(id)?;
    Some(Row { id, depth, kind: n.kind, name: n.name.clone(), visible: n.visible, locked: n.locked, mask: n.is_mask, link: n.link })
}

/// Where a dragged row is released on another row: the line above it (in front of it), the
/// row itself (into a frame or group, on top) or the line below it (behind it).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Zone {
    Above,
    Into,
    Below,
}

/// The zone at `frac` (0 = top, 1 = bottom) of a row of `kind`: frames and groups take the
/// middle half as "into", other rows split in two.
pub fn zone(kind: NodeKind, frac: f32) -> Zone {
    let container = matches!(kind, NodeKind::Frame | NodeKind::Group | NodeKind::Section);
    match frac {
        f if container && f < 0.25 => Zone::Above,
        f if container && f <= 0.75 => Zone::Into,
        f if f < 0.5 => Zone::Above,
        _ => Zone::Below,
    }
}

/// The new parent and index (as `Editor::move_node` counts it) of `dragged` dropped at
/// `zone` of `target`. Below a row whose children are listed under it is into it, on top.
/// `None` when the drop is refused (onto itself, into itself or one of its descendants) or
/// changes nothing.
pub fn drop_place(doc: &Document, dragged: NodeId, target: &Row, zone: Zone) -> Option<(NodeId, usize)> {
    let t = doc.get(target.id)?;
    let current = doc.get(dragged)?.parent?;
    let into = zone == Zone::Into || zone == Zone::Below && !t.children.is_empty();
    let (parent, index) = if into {
        (target.id, t.children.iter().filter(|c| **c != dragged).count())
    } else {
        let parent = t.parent?;
        let kids: Vec<NodeId> = doc.children(parent).iter().copied().filter(|c| *c != dragged).collect();
        let pos = kids.iter().position(|c| *c == target.id)?;
        (parent, if zone == Zone::Above { pos + 1 } else { pos })
    };
    // Refused: the new parent is the dragged node or inside it.
    let mut cur = Some(parent);
    while let Some(c) = cur {
        if c == dragged {
            return None;
        }
        cur = doc.get(c).and_then(|n| n.parent);
    }
    let same = parent == current && doc.children(parent).iter().position(|c| *c == dragged) == Some(index);
    (!same).then_some((parent, index))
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
        NodeKind::Section => "Section",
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
    fn drop_zones_and_places() {
        let (mut doc, [a, r, e, b]) = doc();
        let page = doc.first_page();
        assert_eq!([zone(NodeKind::Frame, 0.1), zone(NodeKind::Group, 0.5), zone(NodeKind::Frame, 0.9)], [Zone::Above, Zone::Into, Zone::Below]);
        assert_eq!([zone(NodeKind::Text, 0.3), zone(NodeKind::Ellipse, 0.6)], [Zone::Above, Zone::Below]);
        let row = |doc: &Document, id: NodeId| rows(doc, page).into_iter().find(|r| r.id == id).unwrap();
        // Rows: B, A, e, r. Children are back to front: A = [r, e].
        assert_eq!(drop_place(&doc, r, &row(&doc, e), Zone::Above), Some((a, 1)), "r in front of e");
        assert_eq!(drop_place(&doc, r, &row(&doc, e), Zone::Below), None, "already behind e");
        assert_eq!(drop_place(&doc, e, &row(&doc, r), Zone::Below), Some((a, 0)), "e behind r");
        assert_eq!(drop_place(&doc, r, &row(&doc, b), Zone::Into), Some((b, 0)), "into B");
        assert_eq!(drop_place(&doc, r, &row(&doc, b), Zone::Above), Some((page, 2)), "onto the page, in front of B");
        assert_eq!(drop_place(&doc, b, &row(&doc, a), Zone::Below), Some((a, 2)), "below a listed container: into it, on top");
        assert_eq!(drop_place(&doc, b, &row(&doc, r), Zone::Above), Some((a, 1)), "B nested in A, in front of r");
        // Refused: onto itself, into itself or its own descendants.
        assert_eq!(drop_place(&doc, a, &row(&doc, a), Zone::Into), None);
        assert_eq!(drop_place(&doc, a, &row(&doc, e), Zone::Above), None);
        assert_eq!(drop_place(&doc, a, &row(&doc, r), Zone::Below), None);
        // Every place it gives is one `move_node` takes as one undo step.
        let g = doc.insert(b, 0, NewNode::new(NodeKind::Group, "g", Size::ZERO)).unwrap();
        let (parent, index) = drop_place(&doc, e, &row(&doc, g), Zone::Into).unwrap();
        assert_eq!((parent, index), (g, 0));
        let mut ed = rf_editor::Editor::new(doc);
        assert!(ed.move_node(e, parent, index));
        assert_eq!(ed.doc().get(e).unwrap().parent, Some(g));
        assert!(ed.undo() && !ed.can_undo());
        assert_eq!(ed.doc().children(a), [r, e]);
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
