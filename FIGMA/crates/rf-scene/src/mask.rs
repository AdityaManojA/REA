//! Masks: a layer used as a mask is not drawn; its outline clips the siblings above it (the
//! later children of the same parent). Several masks in one parent clip together.

use kurbo::{Point, Shape};
use rf_model::{local_path, Document, NodeId};

use crate::{invertible, world_transform};

/// The visible masks that clip `id`: those below it among its siblings, and those below each
/// of its ancestors among theirs. Pages and the root are never masks.
pub fn masks_of(doc: &Document, id: NodeId) -> Vec<NodeId> {
    let mut out = Vec::new();
    let mut cur = id;
    while let Some(parent) = doc.get(cur).and_then(|n| n.parent).filter(|p| *p != doc.root()) {
        for sib in doc.children(parent).iter().take_while(|c| **c != cur) {
            if doc.get(*sib).is_some_and(|n| n.is_mask && n.visible) {
                out.push(*sib);
            }
        }
        cur = parent;
    }
    out
}

/// True when `world_point` lies outside the outline of a mask that clips `id` (or of one
/// whose transform cannot be inverted): that part of `id` is not drawn.
pub fn masked_out(doc: &Document, id: NodeId, world_point: Point) -> bool {
    masks_of(doc, id).into_iter().any(|m| {
        let (Some(n), Some(w)) = (doc.get(m), world_transform(doc, m)) else { return true };
        !invertible(w) || !local_path(n).contains(w.inverse() * world_point)
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::hit_test;
    use kurbo::{Affine, Size};
    use rf_model::{Color, NewNode, NodeKind, Paint};

    fn rect(x: f64, y: f64, w: f64, h: f64) -> NewNode {
        let mut n = NewNode::new(NodeKind::RoundedRectangle, "r", Size::new(w, h));
        n.transform = Affine::translate((x, y));
        n.fills.push(Paint::Solid(Color { r: 0.0, g: 0.0, b: 0.0, a: 1.0 }));
        n
    }

    #[test]
    fn masked_away_parts_are_not_hit() {
        let mut d = Document::new(1);
        let page = d.first_page();
        let g = d.insert(page, 0, NewNode::new(NodeKind::Group, "g", Size::new(100.0, 100.0))).unwrap();
        let below = d.insert(g, 0, rect(50.0, 0.0, 10.0, 10.0)).unwrap();
        let m = d.insert(g, 1, rect(0.0, 0.0, 40.0, 100.0)).unwrap();
        let inner = d.insert(g, 2, NewNode::new(NodeKind::Group, "inner", Size::new(100.0, 100.0))).unwrap();
        let top = d.insert(inner, 0, rect(0.0, 0.0, 100.0, 20.0)).unwrap();
        let outside = d.insert(page, 1, rect(80.0, 80.0, 10.0, 10.0)).unwrap();
        assert!(masks_of(&d, top).is_empty(), "not a mask yet");
        d.get_mut(m).unwrap().is_mask = true;
        assert_eq!(masks_of(&d, top), vec![m], "through the inner group");
        assert!(masks_of(&d, below).is_empty() && masks_of(&d, outside).is_empty() && masks_of(&d, m).is_empty());
        assert_eq!(hit_test(&d, Point::new(10.0, 10.0), 0.0), Some(top), "inside the mask");
        assert_eq!(hit_test(&d, Point::new(70.0, 10.0), 0.0), None, "masked away");
        assert_eq!(hit_test(&d, Point::new(55.0, 5.0), 0.0), Some(below), "below the mask");
        assert_eq!(hit_test(&d, Point::new(85.0, 85.0), 0.0), Some(outside));
        assert_eq!(hit_test(&d, Point::new(10.0, 50.0), 0.0), Some(m), "the mask's own area selects it");
        assert!(masked_out(&d, top, Point::new(70.0, 10.0)) && !masked_out(&d, top, Point::new(10.0, 10.0)));
        // A hidden mask masks nothing.
        d.get_mut(m).unwrap().visible = false;
        assert_eq!(hit_test(&d, Point::new(70.0, 10.0), 0.0), Some(top));
    }
}
