//! Inspect measurements (wave 5): a layer's box relative to the frame around it, distances
//! between two boxes, and an auto-layout frame's padding and gaps. Pure functions; drawing
//! the lines is the app's (see `snap::measure` for the redline segments).

use kurbo::Rect;
use rf_model::{Document, LayoutDirection, NodeId, NodeKind};

use crate::{is_page_or_root, node_bounds, world_transform};

/// The nearest frame holding `id` (groups are not frames); `None` at the top level of a page.
pub fn parent_frame(doc: &Document, id: NodeId) -> Option<NodeId> {
    let mut cur = doc.get(id)?.parent?;
    loop {
        if is_page_or_root(doc, cur) {
            return None;
        }
        let n = doc.get(cur)?;
        if n.kind == NodeKind::Frame {
            return Some(cur);
        }
        cur = n.parent?;
    }
}

/// `id`'s box as on the canvas, in the coordinates of its parent frame (origin at the frame's
/// top-left corner, in the frame's own unrotated axes); on the top level of a page, in world
/// coordinates. A rotated layer gives its bounding box.
pub fn relative_bounds(doc: &Document, id: NodeId) -> Option<Rect> {
    let world = node_bounds(doc, id)?;
    let Some(frame) = parent_frame(doc, id) else {
        return Some(world);
    };
    let to_frame = world_transform(doc, frame)?.inverse();
    let n = doc.get(id)?;
    if n.kind == NodeKind::Group {
        return Some(to_frame.transform_rect_bbox(world));
    }
    let local = Rect::from_origin_size((0.0, 0.0), n.size);
    Some((to_frame * world_transform(doc, id)?).transform_rect_bbox(local))
}

/// Distances from box `a` to box `b` per side of `a`. When one box contains the other:
/// the insets between their matching edges (`inside`). Otherwise the gap on each side where
/// the boxes are apart (`None` where they overlap on that axis).
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct Distances {
    pub left: Option<f64>,
    pub top: Option<f64>,
    pub right: Option<f64>,
    pub bottom: Option<f64>,
    pub inside: bool,
}

pub fn distances(a: Rect, b: Rect) -> Distances {
    let contains = |o: Rect, i: Rect| o.x0 <= i.x0 && o.y0 <= i.y0 && i.x1 <= o.x1 && i.y1 <= o.y1;
    let (outer, inner) = if contains(b, a) {
        (b, a)
    } else if contains(a, b) {
        (a, b)
    } else {
        let gap = |apart: bool, d: f64| apart.then_some(d);
        return Distances {
            left: gap(b.x1 <= a.x0, a.x0 - b.x1),
            top: gap(b.y1 <= a.y0, a.y0 - b.y1),
            right: gap(a.x1 <= b.x0, b.x0 - a.x1),
            bottom: gap(a.y1 <= b.y0, b.y0 - a.y1),
            inside: false,
        };
    };
    Distances {
        left: Some(inner.x0 - outer.x0),
        top: Some(inner.y0 - outer.y0),
        right: Some(outer.x1 - inner.x1),
        bottom: Some(outer.y1 - inner.y1),
        inside: true,
    }
}

/// An auto-layout frame's spacing: its settings and where they show, as world rectangles
/// (bounding boxes when the frame is rotated).
#[derive(Debug, Clone, PartialEq, Default)]
pub struct LayoutSpacing {
    /// Left, top, right, bottom.
    pub padding: [f64; 4],
    pub gap: f64,
    /// Wrapping layouts: the gap between rows (columns when vertical); grids: between rows.
    pub cross_gap: Option<f64>,
    /// The padding bands inside the frame's edges (only sides with padding).
    pub padding_rects: Vec<Rect>,
    /// The space between neighbouring children as placed (in flow, visible), one per gap,
    /// with its length along the layout's direction.
    pub gaps: Vec<(Rect, f64)>,
}

/// The spacing of frame `id`; `None` when it has no auto layout.
pub fn layout_spacing(doc: &Document, id: NodeId) -> Option<LayoutSpacing> {
    let n = doc.get(id)?;
    let l = n.layout.as_ref()?;
    let to_world = world_transform(doc, id)?;
    let to_frame = to_world.inverse();
    let (w, h) = (n.size.width, n.size.height);
    let [pl, pt, pr, pb] = l.padding;
    let bands = [
        Rect::new(0.0, 0.0, pl, h),
        Rect::new(0.0, 0.0, w, pt),
        Rect::new(w - pr, 0.0, w, h),
        Rect::new(0.0, h - pb, w, h),
    ];
    let world = |r: Rect| to_world.transform_rect_bbox(r);
    let padding_rects = bands
        .into_iter()
        .zip(l.padding)
        .filter(|(_, p)| *p > 0.0)
        .map(|(r, _)| world(r))
        .collect();
    let boxes: Vec<Rect> = n
        .children
        .iter()
        .filter(|c| doc.get(**c).is_some_and(|c| c.visible && !c.item.absolute))
        .filter_map(|c| Some(to_frame.transform_rect_bbox(node_bounds(doc, *c)?)))
        .collect();
    let mut gaps = Vec::new();
    for pair in boxes.windows(2) {
        let (a, b) = (pair[0], pair[1]);
        let (r, len) = match l.direction {
            LayoutDirection::Horizontal if b.x0 > a.x1 => (
                Rect::new(a.x1, a.y0.min(b.y0), b.x0, a.y1.max(b.y1)),
                b.x0 - a.x1,
            ),
            LayoutDirection::Vertical if b.y0 > a.y1 => (
                Rect::new(a.x0.min(b.x0), a.y1, a.x1.max(b.x1), b.y0),
                b.y0 - a.y1,
            ),
            // Touching, overlapping or the next wrapped row: no gap to show.
            _ => continue,
        };
        gaps.push((world(r), len));
    }
    let cross_gap = (l.wraps() || l.direction == LayoutDirection::Grid).then_some(l.cross_gap);
    Some(LayoutSpacing {
        padding: l.padding,
        gap: l.gap,
        cross_gap,
        padding_rects,
        gaps,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use kurbo::{Affine, Size};
    use rf_model::{AutoLayout, NewNode};

    fn rect(x: f64, y: f64, w: f64, h: f64) -> Rect {
        Rect::new(x, y, x + w, y + h)
    }

    #[test]
    fn distances_apart_and_inside() {
        let d = distances(rect(0.0, 0.0, 10.0, 10.0), rect(30.0, 50.0, 10.0, 10.0));
        assert_eq!(
            (d.left, d.top, d.right, d.bottom, d.inside),
            (None, None, Some(20.0), Some(40.0), false)
        );
        let d = distances(rect(0.0, 0.0, 10.0, 10.0), rect(5.0, -30.0, 10.0, 10.0));
        assert_eq!(
            (d.left, d.top, d.right, d.bottom),
            (None, Some(20.0), None, None),
            "overlapping horizontally"
        );
        let d = distances(rect(10.0, 20.0, 10.0, 10.0), rect(0.0, 0.0, 100.0, 50.0));
        assert_eq!(
            (d.left, d.top, d.right, d.bottom, d.inside),
            (Some(10.0), Some(20.0), Some(80.0), Some(20.0), true)
        );
        assert_eq!(
            distances(rect(0.0, 0.0, 100.0, 50.0), rect(10.0, 20.0, 10.0, 10.0)),
            d,
            "either way round"
        );
    }

    fn frame_with_kids() -> (Document, NodeId, Vec<NodeId>) {
        let mut doc = Document::new(1);
        let page = doc.first_page();
        let mut f = NewNode::new(NodeKind::Frame, "Row", Size::new(200.0, 60.0));
        f.transform = Affine::translate((100.0, 100.0));
        let f = doc.insert(page, 0, f).unwrap();
        let mut kids = Vec::new();
        for (i, x) in [10.0, 50.0, 110.0].into_iter().enumerate() {
            let mut c = NewNode::new(NodeKind::RoundedRectangle, "Item", Size::new(30.0, 40.0));
            c.transform = Affine::translate((x, 10.0));
            kids.push(doc.insert(f, i, c).unwrap());
        }
        (doc, f, kids)
    }

    #[test]
    fn positions_are_relative_to_the_frame_around_groups_too() {
        let (mut doc, f, kids) = frame_with_kids();
        assert_eq!(
            relative_bounds(&doc, kids[1]),
            Some(rect(50.0, 10.0, 30.0, 40.0))
        );
        assert_eq!(
            relative_bounds(&doc, f),
            Some(rect(100.0, 100.0, 200.0, 60.0)),
            "top level: world"
        );
        let g = doc
            .insert(f, 3, NewNode::new(NodeKind::Group, "Group", Size::ZERO))
            .unwrap();
        doc.reparent(kids[2], g, 0).unwrap();
        assert_eq!(
            parent_frame(&doc, kids[2]),
            Some(f),
            "groups are not frames"
        );
        assert_eq!(
            relative_bounds(&doc, kids[2]),
            Some(rect(110.0, 10.0, 30.0, 40.0))
        );
        assert_eq!(
            relative_bounds(&doc, g),
            Some(rect(110.0, 10.0, 30.0, 40.0))
        );
    }

    #[test]
    fn auto_layout_padding_and_gaps() {
        let (mut doc, f, kids) = frame_with_kids();
        assert_eq!(layout_spacing(&doc, f), None, "no auto layout");
        doc.get_mut(f).unwrap().layout = Some(AutoLayout {
            gap: 10.0,
            padding: [10.0, 10.0, 0.0, 10.0],
            ..Default::default()
        });
        doc.get_mut(kids[2]).unwrap().visible = false;
        let s = layout_spacing(&doc, f).unwrap();
        assert_eq!(
            (s.gap, s.padding, s.cross_gap),
            (10.0, [10.0, 10.0, 0.0, 10.0], None)
        );
        assert_eq!(s.padding_rects.len(), 3, "no band for zero padding");
        assert!(s.padding_rects.contains(&rect(100.0, 100.0, 10.0, 60.0)));
        assert_eq!(
            s.gaps,
            vec![(rect(140.0, 110.0, 10.0, 40.0), 10.0)],
            "between the visible children as placed"
        );
    }
}
