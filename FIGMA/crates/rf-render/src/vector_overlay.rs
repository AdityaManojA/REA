//! Overlay marks of the pen tool and of vector edit mode: the path, its anchors and the
//! handles shown. Drawn in screen space at a constant size.

use kurbo::{Affine, BezPath, Circle, Line, Point, Rect, Stroke};
use rf_scene::Viewport;
use vello::peniko::{Color, Fill};
use vello::Scene;

use crate::overlay::SELECTION_BLUE;

const WHITE: Color = Color::from_rgba8(255, 255, 255, 255);
/// Anchor square side, screen pixels.
const ANCHOR_PX: f64 = 7.0;
/// Handle dot radius, screen pixels.
const HANDLE_DOT_PX: f64 = 3.0;

/// The pen's path in progress or the path being edited, in world space.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct VectorMarks {
    pub path: BezPath,
    /// Anchor positions; `true` = selected.
    pub anchors: Vec<(Point, bool)>,
    /// Handles shown: (its anchor, the handle).
    pub handles: Vec<(Point, Point)>,
}

pub(crate) fn draw(m: &VectorMarks, view: &Viewport, out: &mut Scene) {
    let t = view.to_affine();
    let line = Stroke::new(1.0);
    let id = Affine::IDENTITY;
    out.stroke(&line, id, SELECTION_BLUE, None, &(t * m.path.clone()));
    for &(a, h) in &m.handles {
        let (a, h) = (t * a, t * h);
        out.stroke(&line, id, SELECTION_BLUE, None, &Line::new(a, h));
        let dot = Circle::new(h, HANDLE_DOT_PX);
        out.fill(Fill::NonZero, id, WHITE, None, &dot);
        out.stroke(&line, id, SELECTION_BLUE, None, &dot);
    }
    let half = ANCHOR_PX / 2.0;
    for &(p, selected) in &m.anchors {
        let p = t * p;
        let r = Rect::new(p.x - half, p.y - half, p.x + half, p.y + half);
        out.fill(Fill::NonZero, id, if selected { SELECTION_BLUE } else { WHITE }, None, &r);
        out.stroke(&line, id, SELECTION_BLUE, None, &r);
    }
}
