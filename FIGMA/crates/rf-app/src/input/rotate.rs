//! Rotating the selection on the canvas: a drag starting just outside one of its corners
//! turns it about the rotation origin, the centre of its box unless the origin handle
//! (Shift+O) has been moved. The origin belongs to the selection and resets with it.

use kurbo::{Point, Rect, Vec2};
use rf_model::NodeId;
use rf_scene::{is_artboard, is_container, world_transform};

use super::Input;

/// Outside a corner handle, up to this far from the corner (screen pixels), a drag rotates.
const ZONE_PX: f64 = 20.0;
/// Grab distance around the origin handle, screen pixels.
const ORIGIN_GRAB_PX: f64 = 7.0;
/// Shift snaps the angle to multiples of this, degrees.
const STEP: f64 = 15.0;

/// The origin handle of one selection: its offset from the centre of the selection's box.
#[derive(Debug, Clone, PartialEq)]
pub(super) struct Origin {
    of: Vec<NodeId>,
    offset: Vec2,
}

impl Input {
    /// The origin handle of the current selection, when it is shown.
    fn origin(&self) -> Option<&Origin> {
        self.origin.as_ref().filter(|o| o.of == self.editor.selection())
    }

    /// Where the origin handle is drawn (world), when it is shown.
    pub fn origin_handle(&self) -> Option<Point> {
        let o = self.origin()?;
        Some(self.editor.selection_bounds()?.center() + o.offset)
    }

    /// Where a rotate drag turns about.
    pub(super) fn rotation_centre(&self, bounds: Rect) -> Point {
        bounds.center() + self.origin().map_or(Vec2::ZERO, |o| o.offset)
    }

    /// Shows the origin handle for the selection, or hides it (which resets the origin).
    pub fn toggle_origin(&mut self) {
        if self.origin().is_some() {
            self.origin = None;
        } else if !self.editor.selection().is_empty() {
            self.origin = Some(Origin { of: self.editor.selection().to_vec(), offset: Vec2::ZERO });
            self.notice = Some("Drag the rotation origin, then rotate from outside a corner".into());
        }
    }

    /// Puts the origin handle at `world`.
    pub(super) fn set_origin(&mut self, world: Point) {
        let Some(centre) = self.editor.selection_bounds().map(|b| b.center()) else { return };
        if let Some(o) = &mut self.origin {
            o.offset = world - centre;
        }
    }

    pub(super) fn over_origin(&self, world: Point) -> bool {
        self.origin_handle().is_some_and(|p| (p - world).hypot() <= self.px_to_world(ORIGIN_GRAB_PX))
    }

    /// The selection's box, when a drag from `world` would rotate it: outside the box, near a
    /// corner and not on another layer (a frame around the selection does not count).
    pub(super) fn rotate_zone(&self, world: Point) -> Option<Rect> {
        let b = self.editor.selection_bounds()?;
        let corners = [(b.x0, b.y0), (b.x1, b.y0), (b.x1, b.y1), (b.x0, b.y1)];
        let near = self.px_to_world(ZONE_PX);
        if b.contains(world) || !corners.iter().any(|c| (Point::from(*c) - world).hypot() <= near) {
            return None;
        }
        let doc = self.editor.doc();
        let free = self.target(world, false).is_none_or(|id| {
            (is_artboard(doc, id) || is_container(doc, id)) && self.editor.selection().iter().all(|s| {
                std::iter::successors(doc.get(*s).and_then(|n| n.parent), |p| doc.get(*p).and_then(|n| n.parent)).any(|p| p == id)
            })
        });
        free.then_some(b)
    }

    /// The angle (degrees) a rotate drag from `start` to `now` about `centre` turns by; Shift
    /// snaps the resulting rotation of the first selected layer to 15° steps.
    fn rotate_angle(&self, centre: Point, start: Point, now: Point, initial: f64) -> f64 {
        let turn = ((now - centre).atan2() - (start - centre).atan2()).to_degrees();
        let turn = (turn + 180.0).rem_euclid(360.0) - 180.0;
        if self.mods.shift {
            ((initial + turn) / STEP).round() * STEP - initial
        } else {
            turn
        }
    }

    /// The first selected layer's world rotation, degrees.
    pub(super) fn selection_angle(&self) -> f64 {
        let first = self.editor.selection().first();
        first.and_then(|id| world_transform(self.editor.doc(), *id)).map_or(0.0, |t| {
            let c = t.as_coeffs();
            c[1].atan2(c[0]).to_degrees()
        })
    }

    pub(super) fn rotate_drag(&mut self, centre: Point, initial: f64, start: Point, now: Point) {
        let degrees = self.rotate_angle(centre, start, now, initial);
        self.editor.rotate_drag(degrees);
        self.notice = Some(format!("Rotate {degrees:.0}°"));
    }

    /// The rotate drag ended: the origin stays where it was although the box changed.
    pub(super) fn end_rotate(&mut self, centre: Point) {
        self.editor.end_drag();
        self.set_origin(centre);
        self.notice = None;
    }
}
