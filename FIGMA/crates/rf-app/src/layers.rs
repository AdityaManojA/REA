//! Layers list: the node tree as rows, and selecting a node from its row.

use kurbo::{ParamCurve, Point, Shape};
use rf_editor::Editor;
use rf_model::{local_path, Document, NodeId, NodeKind};
use rf_scene::{hit_test, world_transform};

/// World-unit tolerance for the point used to select a row's node.
const PICK_TOL: f64 = 0.25;
/// Samples per axis of the bounding box when looking for a point on a filled node.
const GRID: usize = 9;

#[derive(Debug, Clone, PartialEq)]
pub struct Row {
    pub id: NodeId,
    /// 0 for children of the document root (artboards).
    pub depth: usize,
    pub kind: NodeKind,
    pub name: String,
    pub visible: bool,
    pub locked: bool,
}

/// Every node except the root, depth-first, top-most (front) first at every level.
pub fn rows(doc: &Document) -> Vec<Row> {
    let mut out = Vec::new();
    let mut stack: Vec<(NodeId, usize)> = doc.children(doc.root()).iter().map(|id| (*id, 0)).collect();
    while let Some((id, depth)) = stack.pop() {
        let Some(n) = doc.get(id) else { continue };
        out.push(Row { id, depth, kind: n.kind, name: n.name.clone(), visible: n.visible, locked: n.locked });
        stack.extend(n.children.iter().map(|c| (*c, depth + 1)));
    }
    out
}

/// Short label for a kind.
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
    }
}

/// A world point where hit-testing finds `id` itself (not a node in front of it), if any.
fn pick_point(doc: &Document, id: NodeId) -> Option<Point> {
    let node = doc.get(id)?;
    let path = world_transform(doc, id)? * local_path(node);
    let mut candidates: Vec<Point> = Vec::new();
    for seg in path.segments() {
        candidates.extend([0.5, 0.25, 0.75, 0.0, 0.1, 0.9].map(|t| seg.eval(t)));
    }
    let b = path.bounding_box();
    for i in 1..GRID {
        for j in 1..GRID {
            let (fx, fy) = (i as f64 / GRID as f64, j as f64 / GRID as f64);
            candidates.push(Point::new(b.x0 + b.width() * fx, b.y0 + b.height() * fy));
        }
    }
    candidates.into_iter().find(|p| hit_test(doc, *p, PICK_TOL) == Some(id))
}

/// Selects `id` (with `additive`, toggles it in the selection) the way a canvas click
/// would. rf-editor has no select-by-id call, so this clicks at a point where `id` is the
/// front-most hit. Returns false, changing nothing, when there is no such point: the node is
/// hidden, locked, or entirely covered by nodes in front of it.
pub fn select_node(ed: &mut Editor, id: NodeId, additive: bool) -> bool {
    match pick_point(ed.doc(), id) {
        Some(p) => {
            ed.click(p, PICK_TOL, additive);
            true
        }
        None => false,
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
        let root = doc.root();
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
        b.strokes = vec![Stroke { paint: fill(), width: 1.0 }];
        let b = doc.insert(root, 1, b).unwrap();
        (doc, [a, r, e, b])
    }

    #[test]
    fn rows_are_top_most_first_with_depth() {
        let (doc, [a, r, e, b]) = doc();
        let got: Vec<(NodeId, usize, &str)> =
            rows(&doc).iter().map(|row| (row.id, row.depth, kind_label(row.kind))).collect();
        assert_eq!(got, vec![(b, 0, "Frame"), (a, 0, "Frame"), (e, 1, "Ellipse"), (r, 1, "Rect")]);
        assert_eq!(rows(&doc)[1].name, "A");
    }

    #[test]
    fn selecting_rows_matches_canvas_selection() {
        let (doc, [a, r, e, b]) = doc();
        let mut ed = Editor::new(doc);
        // The rect is mostly covered by the ellipse: a point outside the ellipse is found.
        assert!(select_node(&mut ed, r, false));
        assert_eq!(ed.selection(), [r]);
        assert!(select_node(&mut ed, e, true));
        assert_eq!(ed.selection(), [r, e]);
        // Shift on a selected row removes it.
        assert!(select_node(&mut ed, r, true));
        assert_eq!(ed.selection(), [e]);
        // Artboards are picked on their outline.
        assert!(select_node(&mut ed, a, false));
        assert_eq!(ed.selection(), [a]);
        assert!(select_node(&mut ed, b, false));
        assert_eq!(ed.selection(), [b]);
    }

    #[test]
    fn hidden_or_covered_nodes_cannot_be_picked() {
        let (mut doc, [_, r, e, _]) = doc();
        doc.get_mut(e).unwrap().transform = Affine::translate((0.0, 0.0));
        doc.get_mut(e).unwrap().size = Size::new(300.0, 300.0);
        doc.get_mut(e).unwrap().kind = NodeKind::RoundedRectangle;
        doc.get_mut(e).unwrap().props = rf_model::NodeProps::RoundedRect { radii: [0.0; 4] };
        let mut ed = Editor::new(doc);
        assert!(!select_node(&mut ed, r, false));
        assert!(ed.selection().is_empty());
        let (mut doc, [_, r, ..]) = self::doc();
        doc.get_mut(r).unwrap().visible = false;
        let mut ed = Editor::new(doc);
        assert!(!select_node(&mut ed, r, false));
    }
}
