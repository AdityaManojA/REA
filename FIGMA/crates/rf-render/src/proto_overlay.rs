//! Prototype connections on the canvas (wave 6): a curved arrow from each layer with an
//! interaction to its destination, the handle that starts a new connection, the connection
//! being dragged, and the outline of the frame it would land on. Part of the editor overlay;
//! inputs in world space, drawn in screen space at constant widths.

use kurbo::{Affine, BezPath, Circle, Point, Rect, Stroke, Vec2};
use rf_scene::Viewport;
use vello::peniko::{Color, Fill};
use vello::Scene;

use crate::overlay::SELECTION_BLUE;

/// Connections of layers that are not selected.
const FAINT: Color = Color::from_rgba8(24, 119, 242, 110);
const WHITE: Color = Color::from_rgba8(255, 255, 255, 255);
/// The new-connection handle's radius, screen pixels.
pub const CONNECT_HANDLE_PX: f64 = 5.0;
/// The handle sits this far right of the layer's edge (clear of the resize handle), screen
/// pixels.
pub const CONNECT_HANDLE_OFFSET_PX: f64 = 14.0;
/// The arrowhead's length, screen pixels.
const ARROW_PX: f64 = 8.0;

/// One connection: from a layer's box to its destination's box (world space).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Connection {
    pub from: Rect,
    pub to: Rect,
    /// A selected layer's connection: drawn on top, stronger.
    pub highlighted: bool,
}

/// What prototype editing draws over the canvas.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct ProtoMarks {
    pub connections: Vec<Connection>,
    /// The new-connection handle: drawn `CONNECT_HANDLE_OFFSET_PX` right of this point on the
    /// selected layer's right edge.
    pub handle: Option<Point>,
    /// A connection being dragged: from the layer's box to the pointer.
    pub dragging: Option<(Rect, Point)>,
    /// The frame the dragged connection would land on.
    pub target: Option<Rect>,
}

/// Where a connection from `from` to `to` starts and ends (world space): from the side of
/// `from` facing `to`, to the near side of `to`, at the start's height kept inside `to`.
pub fn connection_ends(from: Rect, to: Rect) -> (Point, Point) {
    let right = to.center().x >= from.center().x;
    let sx = if right { from.x1 } else { from.x0 };
    let start = Point::new(sx, from.center().y);
    let ex = if right { to.x0 } else { to.x1 };
    let inset = (to.height() / 2.0).min(12.0);
    let ey = start.y.clamp(to.y0 + inset, to.y1 - inset);
    (start, Point::new(ex, ey))
}

/// The new-connection handle of a layer with box `b` (world space).
pub fn connect_handle(b: Rect) -> Point {
    Point::new(b.x1, b.center().y)
}

/// A curve from `a` to `b` (screen space) leaving and arriving horizontally; the direction it
/// arrives in.
fn curve(a: Point, b: Point) -> (BezPath, Vec2) {
    let dir = if b.x >= a.x { 1.0 } else { -1.0 };
    let reach = ((b.x - a.x).abs() / 2.0).max(40.0);
    let (c1, c2) = (
        a + Vec2::new(reach * dir, 0.0),
        b - Vec2::new(reach * dir, 0.0),
    );
    let mut p = BezPath::new();
    p.move_to(a);
    p.curve_to(c1, c2, b);
    let arrive = b - c2;
    let len = arrive.hypot();
    (
        p,
        if len > 1e-9 {
            arrive / len
        } else {
            Vec2::new(dir, 0.0)
        },
    )
}

fn arrow(out: &mut Scene, tip: Point, dir: Vec2, color: Color) {
    let n = Vec2::new(-dir.y, dir.x) * (ARROW_PX * 0.45);
    let back = tip - dir * ARROW_PX;
    let mut p = BezPath::new();
    p.move_to(tip);
    p.line_to(back + n);
    p.line_to(back - n);
    p.close_path();
    out.fill(Fill::NonZero, Affine::IDENTITY, color, None, &p);
}

fn draw_one(out: &mut Scene, t: Affine, a: Point, b: Point, width: f64, color: Color) {
    let (a, b) = (t * a, t * b);
    let (path, dir) = curve(a, b);
    out.stroke(&Stroke::new(width), Affine::IDENTITY, color, None, &path);
    out.fill(
        Fill::NonZero,
        Affine::IDENTITY,
        color,
        None,
        &Circle::new(a, 2.5),
    );
    arrow(out, b, dir, color);
}

/// Appends the prototype marks to `out` (part of `build_overlay`).
pub(crate) fn draw(m: &ProtoMarks, view: &Viewport, out: &mut Scene) {
    let t = view.to_affine();
    // Others first, the selected layers' on top.
    for c in m.connections.iter().filter(|c| !c.highlighted) {
        let (a, b) = connection_ends(c.from, c.to);
        draw_one(out, t, a, b, 1.0, FAINT);
    }
    for c in m.connections.iter().filter(|c| c.highlighted) {
        let (a, b) = connection_ends(c.from, c.to);
        draw_one(out, t, a, b, 2.0, SELECTION_BLUE);
    }
    if let Some(r) = m.target {
        out.stroke(
            &Stroke::new(2.0),
            Affine::IDENTITY,
            SELECTION_BLUE,
            None,
            &t.transform_rect_bbox(r),
        );
    }
    if let Some((from, to)) = m.dragging {
        let (a, b) = match m.target {
            Some(r) => connection_ends(from, r),
            None => (connect_handle(from), to),
        };
        draw_one(out, t, a, b, 2.0, SELECTION_BLUE);
    }
    if let Some(h) = m.handle {
        let c = Circle::new(
            t * h + Vec2::new(CONNECT_HANDLE_OFFSET_PX, 0.0),
            CONNECT_HANDLE_PX,
        );
        out.fill(Fill::NonZero, Affine::IDENTITY, WHITE, None, &c);
        out.stroke(
            &Stroke::new(1.5),
            Affine::IDENTITY,
            SELECTION_BLUE,
            None,
            &c,
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn connections_leave_the_side_facing_the_destination() {
        let from = Rect::new(0.0, 0.0, 10.0, 10.0);
        let right = Rect::new(100.0, 0.0, 200.0, 300.0);
        assert_eq!(
            connection_ends(from, right),
            (Point::new(10.0, 5.0), Point::new(100.0, 12.0))
        );
        let left = Rect::new(-300.0, -50.0, -100.0, 50.0);
        assert_eq!(
            connection_ends(from, left),
            (Point::new(0.0, 5.0), Point::new(-100.0, 5.0))
        );
        assert_eq!(connect_handle(from), Point::new(10.0, 5.0));
        // Hundreds of connections draw without trouble.
        let marks = ProtoMarks {
            connections: (0..500)
                .map(|i| Connection {
                    from,
                    to: right + Vec2::new(i as f64, 0.0),
                    highlighted: i % 7 == 0,
                })
                .collect(),
            handle: Some(connect_handle(from)),
            dragging: Some((from, Point::new(50.0, 50.0))),
            target: Some(right),
        };
        let mut scene = Scene::new();
        draw(
            &marks,
            &Viewport {
                pan: Vec2::ZERO,
                zoom: 1.0,
            },
            &mut scene,
        );
    }
}
