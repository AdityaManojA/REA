//! The canvas area between the UI panels: viewport maths and which events reach it.
//!
//! Positions are window logical pixels throughout (= egui points), the same space as
//! `Input`, so the viewport's pan already includes the canvas's offset in the window.

use kurbo::{Point, Rect, Vec2};
use rf_model::Document;
use rf_scene::{draw_order_in, world_bounds, Viewport};

use crate::input::{file_action, KeyIn, Mods};

/// Gap kept around the document by "Fit", logical pixels.
pub const FIT_MARGIN_PX: f64 = 40.0;
/// Zoom step of the − / + buttons.
pub const ZOOM_STEP: f64 = 1.25;
/// Where a new or opened document's origin goes, from the canvas's top-left corner.
const ORIGIN_OFFSET: Vec2 = Vec2::new(40.0, 40.0);

/// The view for a freshly loaded document in `canvas`.
pub fn initial_view(canvas: Rect) -> Viewport {
    Viewport { pan: canvas.origin().to_vec2() + ORIGIN_OFFSET, zoom: 1.0 }
}

/// Keeps the document still relative to the canvas's top-left corner when panels move it
/// (as a window resize keeps it still relative to the window's corner).
pub fn reanchor(view: Viewport, old: Rect, new: Rect) -> Viewport {
    Viewport { pan: view.pan + (new.origin() - old.origin()), zoom: view.zoom }
}

/// Multiplies the zoom by `factor` about the canvas centre.
pub fn zoom_by(view: &mut Viewport, canvas: Rect, factor: f64) {
    view.zoom_about(canvas.center(), factor);
}

/// Sets the zoom to `zoom` about the canvas centre (clamped as `zoom_about` clamps).
pub fn zoom_to(view: &mut Viewport, canvas: Rect, zoom: f64) {
    if view.zoom > 0.0 && zoom.is_finite() && zoom > 0.0 {
        view.zoom_about(canvas.center(), zoom / view.zoom);
    }
}

/// Union of the world bounds of every visible node of page `page`, if there is one.
pub fn document_bounds(doc: &Document, page: rf_model::NodeId) -> Option<Rect> {
    draw_order_in(doc, page).into_iter().filter_map(|id| world_bounds(doc, id)).reduce(|a, b| a.union(b))
}

/// A view showing all of `bounds` centred in `canvas`, `FIT_MARGIN_PX` from its edges where
/// the canvas allows. `None` for a degenerate canvas or non-finite bounds.
pub fn fit(bounds: Rect, canvas: Rect) -> Option<Viewport> {
    if canvas.width() <= 0.0 || canvas.height() <= 0.0 {
        return None;
    }
    let avail = |len: f64| (len - 2.0 * FIT_MARGIN_PX).max(len * 0.5);
    // A zero-size side (a horizontal line) does not limit the zoom.
    let scale = |avail: f64, len: f64| if len > 1e-9 { avail / len } else { f64::INFINITY };
    let zoom = scale(avail(canvas.width()), bounds.width()).min(scale(avail(canvas.height()), bounds.height()));
    let zoom = if zoom.is_finite() { zoom } else { 1.0 };
    let mut view = Viewport { pan: Vec2::ZERO, zoom: 1.0 };
    view.zoom_about(Point::ZERO, zoom); // applies the same clamping as wheel zoom
    let c = bounds.center();
    view.pan = canvas.center().to_vec2() - c.to_vec2() * view.zoom;
    (view.pan.x.is_finite() && view.pan.y.is_finite()).then_some(view)
}

/// What the UI layer wanted at the time of an event (from its previous frame).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct UiWants {
    /// The pointer is over a panel or popup, or a UI widget is being dragged.
    pub pointer: bool,
    /// A UI widget (a text field) has keyboard focus.
    pub keyboard: bool,
}

/// Events whose routing depends on the UI. Pointer moves and releases always reach the
/// canvas (a drag that started there must finish there; idle moves only track the cursor).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Routed {
    PointerDown,
    Wheel,
    /// Space bar press (pans while held).
    Space,
    Key(KeyIn, Mods),
}

/// True when `event` should go to the canvas (tools, shortcuts) rather than only to the UI.
/// With a focused field, only file commands (Ctrl+S/O/N, Ctrl+Shift+S/E) still reach the
/// app; everything else, Ctrl+A/C/V/X/Z, Tab, Enter and Alt keys included, belongs to the field.
pub fn canvas_gets(event: Routed, wants: UiWants) -> bool {
    match event {
        Routed::PointerDown | Routed::Wheel => !wants.pointer,
        Routed::Space => !wants.keyboard,
        Routed::Key(key, mods) => !wants.keyboard || file_action(key, mods).is_some(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use kurbo::Size;
    use rf_model::{NewNode, NodeKind};

    fn near(a: Point, b: Point) -> bool {
        (a - b).hypot() < 1e-9
    }

    #[test]
    fn canvas_centre_maps_to_the_same_world_point_once_panels_appear() {
        let window = Rect::new(0.0, 0.0, 1200.0, 800.0);
        let view = Viewport { pan: Vec2::new(40.0, 40.0), zoom: 2.0 };
        // Panels: 44 px toolbar on the left, 36 px bar on top, 260 px panel on the right.
        let canvas = Rect::new(44.0, 36.0, 940.0, 800.0);
        let moved = reanchor(view, window, canvas);
        // Canvas-local point (100, 50) shows the same world point before and after.
        let local = Vec2::new(100.0, 50.0);
        assert!(near(view.screen_to_world(window.origin() + local), moved.screen_to_world(canvas.origin() + local)));
        // Seen from the canvas, the canvas centre is the same world point as before.
        let centre_local = canvas.center() - canvas.origin();
        assert!(near(
            view.screen_to_world(window.origin() + centre_local),
            moved.screen_to_world(canvas.center())
        ));
        assert_eq!(moved.zoom, 2.0);
        // Back again restores the original view exactly.
        assert_eq!(reanchor(moved, canvas, window), view);
        // The initial view puts the world origin 40 px inside the canvas corner.
        assert!(near(initial_view(canvas).screen_to_world(Point::new(84.0, 76.0)), Point::ZERO));
    }

    #[test]
    fn zoom_about_canvas_centre_keeps_it_fixed() {
        let canvas = Rect::new(44.0, 36.0, 940.0, 800.0);
        let mut view = initial_view(canvas);
        let before = view.screen_to_world(canvas.center());
        zoom_by(&mut view, canvas, ZOOM_STEP);
        assert!((view.zoom - 1.25).abs() < 1e-12);
        assert!(near(view.screen_to_world(canvas.center()), before));
        zoom_to(&mut view, canvas, 1.0);
        assert!((view.zoom - 1.0).abs() < 1e-12);
        assert!(near(view.screen_to_world(canvas.center()), before));
    }

    #[test]
    fn fit_centres_the_bounds_with_a_margin() {
        let canvas = Rect::new(44.0, 36.0, 944.0, 636.0); // 900 x 600
        let bounds = Rect::new(100.0, 100.0, 500.0, 300.0); // 400 x 200
        let v = fit(bounds, canvas).unwrap();
        // Width limits: (900 - 80) / 400 = 2.05 (height would allow 2.6).
        assert!((v.zoom - 2.05).abs() < 1e-12);
        let s = v.to_affine().transform_rect_bbox(bounds);
        assert!((s.center() - canvas.center()).hypot() < 1e-9);
        assert!((s.x0 - (canvas.x0 + FIT_MARGIN_PX)).abs() < 1e-9);
        assert!(s.y0 > canvas.y0 + FIT_MARGIN_PX);
        // A horizontal line (zero height) is limited by its width only.
        let line = Rect::new(0.0, 10.0, 100.0, 10.0);
        assert!((fit(line, canvas).unwrap().zoom - 8.2).abs() < 1e-12);
        // A single point keeps zoom 1; a tiny shape is clamped to the maximum zoom.
        assert_eq!(fit(Rect::new(5.0, 5.0, 5.0, 5.0), canvas).unwrap().zoom, 1.0);
        assert_eq!(fit(Rect::new(0.0, 0.0, 0.001, 0.001), canvas).unwrap().zoom, 256.0);
        assert!(fit(bounds, Rect::new(0.0, 0.0, 0.0, 10.0)).is_none());
    }

    #[test]
    fn document_bounds_cover_visible_nodes_only() {
        let mut doc = Document::new(1);
        let root = doc.first_page();
        let mut a = NewNode::new(NodeKind::RoundedRectangle, "a", Size::new(10.0, 10.0));
        a.transform = kurbo::Affine::translate((5.0, 5.0));
        doc.insert(root, 0, a).unwrap();
        let mut b = NewNode::new(NodeKind::Ellipse, "b", Size::new(10.0, 10.0));
        b.transform = kurbo::Affine::translate((500.0, 500.0));
        let b = doc.insert(root, 1, b).unwrap();
        assert_eq!(document_bounds(&doc, root), Some(Rect::new(5.0, 5.0, 510.0, 510.0)));
        doc.get_mut(b).unwrap().visible = false;
        assert_eq!(document_bounds(&doc, root), Some(Rect::new(5.0, 5.0, 15.0, 15.0)));
        assert_eq!(document_bounds(&Document::new(1), root), None);
    }

    #[test]
    fn routing_keeps_field_typing_and_panel_clicks_away_from_the_canvas() {
        let none = UiWants::default();
        let field = UiWants { pointer: false, keyboard: true };
        let panel = UiWants { pointer: true, keyboard: false };
        let plain = Mods::default();
        let ctrl = Mods { ctrl: true, shift: false, alt: false };
        let ctrl_shift = Mods { ctrl: true, shift: true, alt: false };
        let key = |c| Routed::Key(KeyIn::Char(c), plain);

        // Nothing focused, pointer on the canvas: everything reaches the canvas.
        for e in [Routed::PointerDown, Routed::Wheel, Routed::Space, key('r'), Routed::Key(KeyIn::Delete, plain)] {
            assert!(canvas_gets(e, none), "{e:?}");
        }
        // Typing in a field: tool keys, Delete, arrows, Space and editing shortcuts stay there.
        for e in [
            key('r'),
            key('1'),
            Routed::Space,
            Routed::Key(KeyIn::Delete, plain),
            Routed::Key(KeyIn::Left, plain),
            Routed::Key(KeyIn::Escape, plain),
            Routed::Key(KeyIn::Char('a'), ctrl),
            Routed::Key(KeyIn::Char('c'), ctrl),
            Routed::Key(KeyIn::Char('v'), ctrl),
            Routed::Key(KeyIn::Char('x'), ctrl),
            Routed::Key(KeyIn::Char('z'), ctrl),
            Routed::Key(KeyIn::Char('z'), ctrl_shift),
            Routed::Key(KeyIn::Char('y'), ctrl),
            Routed::Key(KeyIn::Char('d'), ctrl),
            key('t'),
            key('v'),
            Routed::Key(KeyIn::Up, Mods { ctrl: false, shift: true, alt: false }),
        ] {
            assert!(!canvas_gets(e, field), "{e:?}");
        }
        // ... but file commands still work.
        for (c, m) in [('s', ctrl), ('s', ctrl_shift), ('o', ctrl), ('n', ctrl), ('e', ctrl_shift)] {
            assert!(canvas_gets(Routed::Key(KeyIn::Char(c), m), field));
        }
        // Pointer over a panel: presses and wheel go to the UI; keys still reach the canvas.
        assert!(!canvas_gets(Routed::PointerDown, panel));
        assert!(!canvas_gets(Routed::Wheel, panel));
        assert!(canvas_gets(key('r'), panel));
        assert!(canvas_gets(Routed::Key(KeyIn::Char('z'), ctrl), panel));
    }

    #[test]
    fn new_shortcuts_reach_the_canvas_unless_a_field_has_focus() {
        use crate::input::{app_command, edit_command};
        let field = UiWants { pointer: false, keyboard: true };
        let panel = UiWants { pointer: true, keyboard: false };
        let m = |ctrl, shift, alt| Mods { ctrl, shift, alt };
        let c = KeyIn::Char;
        let keys = [
            (c('c'), m(true, false, false)),
            (c('x'), m(true, false, false)),
            (c('v'), m(true, false, false)),
            (c('v'), m(true, true, false)),
            (c('0'), m(true, false, false)),
            (c('1'), m(true, false, false)),
            (c('='), m(true, false, false)),
            (c('-'), m(true, false, false)),
            (c('g'), m(true, false, false)),
            (c('g'), m(true, true, false)),
            (c(']'), m(true, false, false)),
            (c('['), m(true, false, false)),
            (c(']'), m(false, false, false)),
            (c('['), m(false, false, false)),
            (c('h'), m(false, true, false)),
            (c('v'), m(false, true, false)),
            (c('a'), m(false, false, true)),
            (c('d'), m(false, false, true)),
            (c('w'), m(false, false, true)),
            (c('s'), m(false, false, true)),
            (c('h'), m(false, false, true)),
            (c('v'), m(false, false, true)),
            (c('h'), m(false, true, true)),
            (c('v'), m(false, true, true)),
            (KeyIn::Tab, m(false, false, false)),
            (KeyIn::Tab, m(false, true, false)),
            (KeyIn::Enter, m(false, false, false)),
            (KeyIn::Enter, m(false, true, false)),
        ];
        for (k, mods) in keys {
            let e = Routed::Key(k, mods);
            assert!(canvas_gets(e, UiWants::default()) && canvas_gets(e, panel), "{e:?}");
            assert!(!canvas_gets(e, field), "a focused field keeps {e:?}");
            let handled = app_command(k, mods).is_some() || edit_command(k, mods).is_some() || matches!(k, KeyIn::Tab | KeyIn::Enter);
            assert!(handled, "{e:?} does nothing");
        }
    }
}
