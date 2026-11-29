//! The pen tool's path in progress (world space): click adds a corner point, click-drag a
//! smooth point with symmetric handles, a click on the first point closes the path, a click
//! on the last point (the second click of a double-click) finishes it open.

use kurbo::{BezPath, Point};

use crate::vector_edit::{Anchor, SubPath, VectorPath};

/// What a press did.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PenPress {
    /// Added a point (drag it to pull out handles).
    Added,
    /// On the first point: the release closes the path (drag first to shape the closing curve).
    Closing,
    /// On the last point: the path is finished open (`finish`).
    Finish,
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct Pen {
    anchors: Vec<Anchor>,
    /// The anchor whose handles the current press drags.
    dragging: Option<usize>,
    closing: bool,
}

impl Pen {
    /// A path is being drawn.
    pub fn is_active(&self) -> bool {
        !self.anchors.is_empty()
    }

    pub fn anchors(&self) -> &[Anchor] {
        &self.anchors
    }

    /// A press at `p`; `tol` is the grab distance of the first and last points.
    pub fn press(&mut self, p: Point, tol: f64) -> PenPress {
        let near = |a: &Anchor| (a.p - p).hypot() <= tol;
        match (self.anchors.first(), self.anchors.last()) {
            (Some(first), _) if self.anchors.len() >= 2 && near(first) => {
                self.closing = true;
                self.dragging = Some(0);
                PenPress::Closing
            }
            (_, Some(last)) if near(last) => PenPress::Finish,
            _ => {
                self.anchors.push(Anchor::corner(p));
                self.dragging = Some(self.anchors.len() - 1);
                PenPress::Added
            }
        }
    }

    /// The pointer moved to `p` with the button down: the pressed point becomes smooth with
    /// its out handle at `p` and its in handle opposite.
    pub fn drag(&mut self, p: Point) {
        let Some(a) = self.dragging.and_then(|i| self.anchors.get_mut(i)) else { return };
        if (p - a.p).hypot() <= 1e-9 {
            return;
        }
        (a.h_out, a.h_in, a.smooth) = (Some(p), Some(a.p + (a.p - p)), true);
    }

    /// The button went up: the closed path when this press closed it.
    pub fn release(&mut self) -> Option<BezPath> {
        self.dragging = None;
        if std::mem::take(&mut self.closing) {
            return self.take(true);
        }
        None
    }

    /// Enter, Escape or a double-click: the open path drawn so far (none for fewer than two
    /// points); the pen starts over.
    pub fn finish(&mut self) -> Option<BezPath> {
        self.take(false)
    }

    fn take(&mut self, closed: bool) -> Option<BezPath> {
        let anchors = std::mem::take(self).anchors;
        (anchors.len() >= 2).then(|| VectorPath { subpaths: vec![SubPath { anchors, closed }] }.to_bez())
    }

    /// Forgets a press in progress (the window lost focus): no handles pulled, no close.
    pub fn cancel_press(&mut self) {
        self.dragging = None;
        self.closing = false;
    }

    /// Backspace or undo while drawing: removes the last point. False when there was none.
    pub fn pop(&mut self) -> bool {
        self.dragging = None;
        self.closing = false;
        self.anchors.pop().is_some()
    }

    /// The path so far and, unless a press is in progress, the next segment to `cursor`
    /// (curved by the last point's out handle).
    pub fn preview(&self, cursor: Point) -> BezPath {
        let mut anchors = self.anchors.clone();
        if self.dragging.is_none() && !anchors.is_empty() {
            anchors.push(Anchor::corner(cursor));
        }
        let closed = self.closing;
        VectorPath { subpaths: vec![SubPath { anchors, closed }] }.to_bez()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use kurbo::PathEl;

    const TOL: f64 = 4.0;

    fn click(pen: &mut Pen, x: f64, y: f64) -> PenPress {
        let r = pen.press(Point::new(x, y), TOL);
        assert_eq!(pen.release(), None);
        r
    }

    #[test]
    fn clicks_add_corners_and_enter_finishes_an_open_path() {
        let mut pen = Pen::default();
        assert!(!pen.is_active());
        assert_eq!(click(&mut pen, 0.0, 0.0), PenPress::Added);
        assert!(pen.is_active());
        click(&mut pen, 100.0, 0.0);
        click(&mut pen, 100.0, 50.0);
        let preview = pen.preview(Point::new(0.0, 80.0));
        assert_eq!(preview.elements().last(), Some(&PathEl::LineTo(Point::new(0.0, 80.0))), "live next segment");
        let path = pen.finish().unwrap();
        assert_eq!(
            path.elements(),
            &[PathEl::MoveTo(Point::ZERO), PathEl::LineTo(Point::new(100.0, 0.0)), PathEl::LineTo(Point::new(100.0, 50.0))]
        );
        assert!(!pen.is_active(), "starts over");
        // One point is not a path.
        click(&mut pen, 5.0, 5.0);
        assert_eq!(pen.finish(), None);
    }

    #[test]
    fn a_drag_makes_a_smooth_point_with_symmetric_handles() {
        let mut pen = Pen::default();
        click(&mut pen, 0.0, 0.0);
        pen.press(Point::new(100.0, 0.0), TOL);
        pen.drag(Point::new(130.0, 20.0));
        let a = pen.anchors()[1];
        assert!(a.smooth);
        assert_eq!((a.h_out, a.h_in), (Some(Point::new(130.0, 20.0)), Some(Point::new(70.0, -20.0))));
        assert_eq!(pen.release(), None);
        let path = pen.finish().unwrap();
        assert_eq!(path.elements()[1], PathEl::CurveTo(Point::ZERO, Point::new(70.0, -20.0), Point::new(100.0, 0.0)));
    }

    #[test]
    fn clicking_the_first_point_closes_and_the_last_finishes() {
        let mut pen = Pen::default();
        click(&mut pen, 0.0, 0.0);
        assert_eq!(pen.press(Point::new(1.0, 1.0), TOL), PenPress::Finish, "the last point (a single one is also the first)");
        click(&mut pen, 100.0, 0.0);
        click(&mut pen, 100.0, 100.0);
        assert_eq!(pen.press(Point::new(2.0, -1.0), TOL), PenPress::Closing);
        pen.drag(Point::new(0.0, -30.0));
        let closed = pen.release().unwrap();
        assert_eq!(closed.elements().last(), Some(&PathEl::ClosePath));
        assert!(matches!(closed.elements()[3], PathEl::CurveTo(..)), "the drag curved the closing segment: {closed:?}");
        assert!(!pen.is_active());
        // Double-click on the last point: the second press finishes.
        click(&mut pen, 0.0, 0.0);
        click(&mut pen, 50.0, 0.0);
        assert_eq!(pen.press(Point::new(50.0, 1.0), TOL), PenPress::Finish);
        assert_eq!(pen.finish().unwrap().elements().len(), 2);
    }

    #[test]
    fn backspace_removes_the_last_point() {
        let mut pen = Pen::default();
        click(&mut pen, 0.0, 0.0);
        click(&mut pen, 10.0, 0.0);
        click(&mut pen, 10.0, 10.0);
        assert!(pen.pop());
        assert_eq!(pen.anchors().len(), 2);
        assert!(pen.pop() && pen.pop());
        assert!(!pen.is_active() && !pen.pop());
    }
}
