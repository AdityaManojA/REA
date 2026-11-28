//! Editor overlay: selection outline and handles, marquee, in-progress shape.
//!
//! Inputs are in world space; everything is drawn in screen space so line widths and
//! handle sizes stay constant at any zoom.

use kurbo::{Affine, Ellipse, Line, Point, Rect, Stroke};
use rf_scene::Viewport;
use vello::peniko::{Color, Fill};
use vello::Scene;

pub const SELECTION_BLUE: Color = Color::from_rgba8(24, 119, 242, 255);
const MARQUEE_FILL: Color = Color::from_rgba8(24, 119, 242, 40);
const WHITE: Color = Color::from_rgba8(255, 255, 255, 255);
/// Handle side length, screen pixels.
pub const HANDLE_PX: f64 = 8.0;

/// A shape being drawn with a shape tool, in world space.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Draft {
    Rectangle(Rect),
    Ellipse(Rect),
    Line(Point, Point),
}

/// What to draw on top of the document. All geometry is in world space.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct Overlay {
    pub selection: Option<Rect>,
    pub marquee: Option<Rect>,
    pub draft: Option<Draft>,
}

/// Corners and edge midpoints of `r`, clockwise from the top-left.
fn handle_points(r: Rect) -> [Point; 8] {
    let (cx, cy) = ((r.x0 + r.x1) / 2.0, (r.y0 + r.y1) / 2.0);
    [
        Point::new(r.x0, r.y0),
        Point::new(cx, r.y0),
        Point::new(r.x1, r.y0),
        Point::new(r.x1, cy),
        Point::new(r.x1, r.y1),
        Point::new(cx, r.y1),
        Point::new(r.x0, r.y1),
        Point::new(r.x0, cy),
    ]
}

/// World rect to screen rect, snapped to pixel centres so 1 px lines stay crisp.
fn to_screen(view: &Viewport, r: Rect) -> Rect {
    let r = view.to_affine().transform_rect_bbox(r);
    let snap = |v: f64| v.round() + 0.5;
    Rect::new(snap(r.x0), snap(r.y0), snap(r.x1), snap(r.y1))
}

/// Appends the overlay to `out`; call after `build_scene`.
pub fn build_overlay(overlay: &Overlay, view: &Viewport, out: &mut Scene) {
    let line = Stroke::new(1.0);
    let id = Affine::IDENTITY;
    if let Some(m) = overlay.marquee {
        let r = to_screen(view, m);
        out.fill(Fill::NonZero, id, MARQUEE_FILL, None, &r);
        out.stroke(&line, id, SELECTION_BLUE, None, &r);
    }
    if let Some(d) = overlay.draft {
        match d {
            Draft::Rectangle(r) => out.stroke(&line, id, SELECTION_BLUE, None, &to_screen(view, r)),
            Draft::Ellipse(r) => {
                let r = to_screen(view, r);
                out.stroke(&line, id, SELECTION_BLUE, None, &Ellipse::from_rect(r));
            }
            Draft::Line(a, b) => {
                let t = view.to_affine();
                out.stroke(&line, id, SELECTION_BLUE, None, &Line::new(t * a, t * b));
            }
        }
    }
    if let Some(s) = overlay.selection {
        let r = to_screen(view, s);
        out.stroke(&line, id, SELECTION_BLUE, None, &r);
        let half = HANDLE_PX / 2.0;
        for p in handle_points(r) {
            let h = Rect::new(p.x - half, p.y - half, p.x + half, p.y + half);
            out.fill(Fill::NonZero, id, WHITE, None, &h);
            out.stroke(&line, id, SELECTION_BLUE, None, &h);
        }
    }
}
