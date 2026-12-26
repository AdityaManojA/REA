//! Snapping, the pixel grid, rulers and guides, Alt measurements and view toggles.

use super::*;
use rf_model::{Guide, GuideAxis};

const SHIFT_R: Mods = Mods { shift: true, ctrl: false, alt: false };

fn bounds(i: &Input, id: NodeId) -> Rect {
    world_bounds(i.editor.doc(), id).unwrap()
}

/// Presses at `from`, moves to `to` (in two steps) and returns the previewed bounds of
/// `id` and the overlay, before the release at `to`.
fn drag_preview(i: &mut Input, from: (f64, f64), to: (f64, f64), id: NodeId) -> (Rect, Overlay) {
    i.pointer_down(from.into(), Button::Left, NONE);
    i.pointer_move(((from.0 + to.0) / 2.0, (from.1 + to.1) / 2.0).into());
    i.pointer_move(to.into());
    let shown = (bounds(i, id), i.overlay());
    i.pointer_up(to.into(), Button::Left);
    shown
}

#[test]
fn a_move_near_a_siblings_edge_ends_exactly_aligned() {
    let (mut i, a, b) = setup();
    // a (100..150) dragged right by 148.4 and down by 3.3: its right edge 298.4 is 1.6 from
    // b's left edge 300, its top 103.3 is 3.3 from b's top 100.
    let (shown, o) = drag_preview(&mut i, (120.0, 120.0), (268.4, 123.3), a);
    assert_eq!(bounds(&i, a), Rect::new(250.0, 100.0, 300.0, 150.0));
    assert_eq!(shown, bounds(&i, a), "the release commits exactly what was shown");
    // Smart guides: the vertical line at x 300 and the horizontal ones at 100, 125, 150.
    assert!(o.snap_lines.iter().any(|l| l.p0.x == 300.0 && l.p1.x == 300.0), "{:?}", o.snap_lines);
    assert!(o.snap_lines.iter().any(|l| l.p0.y == 100.0 && l.p0.x == 250.0 && l.p1.x == 350.0), "{:?}", o.snap_lines);
    assert_eq!(bounds(&i, b).x0, 300.0);
    // One undo step back to the start.
    i.key(KeyIn::Char('z'), CTRL);
    assert_eq!(origin(&i, a), Point::new(100.0, 100.0));
    assert!(i.overlay().snap_lines.is_empty(), "no guides once the drag is over");
}

#[test]
fn ctrl_turns_snapping_and_the_pixel_grid_off() {
    let (mut i, a, _) = setup();
    i.pointer_down(Point::new(120.0, 120.0), Button::Left, NONE);
    i.pointer_move(Point::new(200.0, 120.0));
    i.set_mods(CTRL);
    i.pointer_move(Point::new(268.4, 123.3));
    assert!(i.overlay().snap_lines.is_empty());
    i.pointer_up(Point::new(268.4, 123.3), Button::Left);
    let o = origin(&i, a);
    assert!((o.x - 248.4).abs() < 1e-9 && (o.y - 103.3).abs() < 1e-9, "{o:?}");
    // Releasing Ctrl mid-drag turns it back on at once.
    i.set_mods(NONE);
    i.pointer_down(Point::new(260.0, 120.0), Button::Left, NONE);
    i.pointer_move(Point::new(266.0, 120.0));
    i.set_mods(CTRL);
    i.set_mods(NONE);
    i.pointer_up(Point::new(266.0, 120.0), Button::Left);
    assert_eq!(origin(&i, a), Point::new(250.0, 100.0), "snapped again");
}

#[test]
fn positions_and_sizes_land_on_whole_units() {
    let (mut i, a, _) = setup();
    i.view = Viewport { pan: Vec2::ZERO, zoom: 3.0 };
    // World (40..56.67): a moves by about 17.3, 6.7 world units and lands on whole units.
    drag(&mut i, (360.0, 360.0), (412.0, 380.0), NONE);
    assert_eq!(origin(&i, a), Point::new(117.0, 107.0));
    // A resize's dragged edge too (bottom-right handle at world (167, 157) = screen (501, 471)).
    drag(&mut i, (501.0, 471.0), (512.0, 476.0), NONE);
    assert_eq!(bounds(&i, a), Rect::new(117.0, 107.0, 171.0, 159.0));
    // Turned off: fractions stay. Nudges are untouched either way.
    i.toggle(ViewToggle::SnapPixels);
    drag(&mut i, (360.0, 330.0), (364.0, 330.0), NONE);
    let o = origin(&i, a);
    assert!((o.x - 117.0 - 4.0 / 3.0).abs() < 1e-9, "{o:?}");
    i.key(KeyIn::Right, NONE);
    assert!((origin(&i, a).x - o.x - 1.0).abs() < 1e-9);
}

#[test]
fn resizing_snaps_only_the_dragged_edge_and_keeps_the_aspect_lock() {
    let (mut i, a, _) = setup();
    drag(&mut i, (120.0, 120.0), (120.0, 120.0), NONE); // select a
    // Bottom-right handle (150,150) to x 297 (3 from b's left edge 300), y 180.
    let (shown, o) = drag_preview(&mut i, (150.0, 150.0), (297.0, 180.0), a);
    assert_eq!(bounds(&i, a), Rect::new(100.0, 100.0, 300.0, 180.0));
    assert_eq!(shown, bounds(&i, a));
    assert!(o.snap_lines.iter().all(|l| l.p0.x == 300.0), "only the dragged right edge: {:?}", o.snap_lines);
    i.key(KeyIn::Char('z'), CTRL);
    // Shift: x pulls further, so x snaps and y follows at the same scale (4x).
    i.pointer_down(Point::new(150.0, 150.0), Button::Left, NONE);
    i.set_mods(SHIFT);
    i.pointer_move(Point::new(220.0, 155.0));
    i.pointer_move(Point::new(297.0, 160.0));
    i.pointer_up(Point::new(297.0, 160.0), Button::Left);
    assert_eq!(bounds(&i, a), Rect::new(100.0, 100.0, 300.0, 300.0));
}

#[test]
fn creation_snaps_the_dragged_corner() {
    let (mut i, _, b) = setup();
    i.set_tool(Tool::Rectangle);
    i.pointer_down(Point::new(400.0, 200.0), Button::Left, NONE);
    i.pointer_move(Point::new(380.0, 170.0));
    i.pointer_move(Point::new(347.6, 152.2));
    let o = i.overlay();
    // The corner (347.6, 152.2) goes to b's right edge and bottom (350, 150).
    assert_eq!(o.draft, Some(Draft::Rectangle(Rect::new(350.0, 150.0, 400.0, 200.0))));
    assert_eq!(o.snap_lines.len(), 2, "{:?}", o.snap_lines);
    i.pointer_up(Point::new(347.6, 152.2), Button::Left);
    let id = i.editor.selection()[0];
    assert_ne!(id, b);
    assert_eq!(bounds(&i, id), Rect::new(350.0, 150.0, 400.0, 200.0), "what the draft showed");
    // A line end snaps too; with Shift the angle wins.
    i.set_tool(Tool::Line);
    drag(&mut i, (500.0, 500.0), (351.0, 498.3), NONE);
    let l = i.editor.selection()[0];
    let r = bounds(&i, l);
    assert_eq!((r.x0, r.x1), (350.0, 500.0));
}

#[test]
fn equal_spacing_snaps_a_third_node_in_a_row() {
    let (mut i, a, b) = setup();
    // c below the row; dragged up into it, 3 short of b's right edge + the a-b gap (150).
    let c = {
        let mut doc = i.editor.doc().clone();
        let mut n = NewNode::new(NodeKind::RoundedRectangle, "c", Size::new(50.0, 50.0));
        n.transform = Affine::translate((497.0, 300.0));
        n.fills.push(Paint::Solid(Color { r: 0.0, g: 0.0, b: 1.0, a: 1.0 }));
        let c = doc.insert(doc.first_page(), 2, n).unwrap();
        i.editor.replace_document(doc);
        c
    };
    let (_, o) = drag_preview(&mut i, (520.0, 320.0), (520.0, 120.0), c);
    assert_eq!(origin(&i, c), Point::new(500.0, 100.0));
    assert_eq!(o.gaps.len(), 2, "{o:?}");
    let (_, labels) = {
        // Re-run the preview to read its labels.
        i.key(KeyIn::Char('z'), CTRL);
        i.pointer_down(Point::new(520.0, 320.0), Button::Left, NONE);
        i.pointer_move(Point::new(520.0, 200.0));
        i.pointer_move(Point::new(520.0, 120.0));
        let r = i.overlay_and_labels();
        i.cancel();
        r
    };
    assert!(labels.iter().filter(|l| l.kind == LabelKind::Gap).all(|l| l.text == "150"), "{labels:?}");
    assert_eq!(labels.len(), 2);
    let _ = (a, b);
}

#[test]
fn guides_from_the_rulers_snap_move_and_go_back() {
    let (mut i, a, _) = setup();
    i.canvas = Rect::new(0.0, 0.0, 800.0, 600.0);
    // Out of the left ruler: a vertical guide at x 205 (dropped at 205.4: whole units).
    i.pointer_down(Point::new(10.0, 300.0), Button::Left, NONE);
    i.pointer_move(Point::new(100.0, 300.0));
    i.pointer_move(Point::new(205.4, 300.0));
    let (o, labels) = i.overlay_and_labels();
    assert!(o.guides.iter().any(|g| g.active && g.position == 205.0), "{:?}", o.guides);
    assert_eq!(labels[0].text, "205");
    i.pointer_up(Point::new(205.4, 300.0), Button::Left);
    assert_eq!(i.editor.doc().guides(), &[Guide { axis: GuideAxis::X, position: 205.0 }]);
    assert!(i.editor.selection().is_empty(), "a guide drag selects nothing");
    // Moving a near it snaps its left edge to it.
    drag(&mut i, (120.0, 120.0), (223.0, 120.0), NONE);
    assert_eq!(origin(&i, a), Point::new(205.0, 100.0));
    // Out of the top ruler: a horizontal guide; then dragged to y 260.
    drag(&mut i, (400.0, 8.0), (400.0, 250.0), NONE);
    assert_eq!(i.editor.doc().guides()[1], Guide { axis: GuideAxis::Y, position: 250.0 });
    drag(&mut i, (600.0, 251.0), (600.0, 260.0), NONE);
    assert_eq!(i.editor.doc().guides()[1].position, 260.0);
    // Undo: each guide change was one step.
    i.key(KeyIn::Char('z'), CTRL);
    assert_eq!(i.editor.doc().guides()[1].position, 250.0);
    i.key(KeyIn::Char('y'), CTRL);
    // Dragged back onto its ruler: removed.
    drag(&mut i, (600.0, 260.0), (600.0, 4.0), NONE);
    assert_eq!(i.editor.doc().guides().len(), 1);
    // Dropped back onto the ruler it came from: nothing is created.
    drag(&mut i, (400.0, 8.0), (400.0, 60.0), NONE);
    i.pointer_down(Point::new(400.0, 8.0), Button::Left, NONE);
    i.pointer_move(Point::new(400.0, 100.0));
    i.pointer_up(Point::new(400.0, 10.0), Button::Left);
    assert_eq!(i.editor.doc().guides().len(), 2);
    // Click a guide to select it; Delete removes it.
    drag(&mut i, (700.0, 60.0), (700.0, 60.0), NONE);
    assert_eq!(i.selected_guide(), Some(1));
    assert!(i.overlay().guides.iter().any(|g| g.active));
    i.key(KeyIn::Delete, NONE);
    assert_eq!(i.editor.doc().guides(), &[Guide { axis: GuideAxis::X, position: 205.0 }]);
    // Rulers off: the same press is an ordinary canvas press (a marquee).
    i.key(KeyIn::Char('r'), SHIFT_R);
    assert!(!i.opts.rulers);
    drag(&mut i, (400.0, 8.0), (400.0, 250.0), NONE);
    assert_eq!(i.editor.doc().guides().len(), 1);
}

#[test]
fn view_toggles_from_keys() {
    let (mut i, _, _) = setup();
    assert_eq!(i.opts, ViewOpts::default());
    let o = i.opts;
    assert!(o.rulers && o.guides && o.grids && o.snap_objects && o.snap_pixels, "all on by default");
    i.key(KeyIn::Char('r'), SHIFT_R);
    i.key(KeyIn::Char(';'), CTRL);
    i.key(KeyIn::Char('\''), CTRL);
    assert!(!i.opts.rulers && !i.opts.guides && !i.opts.grids);
    assert_eq!(i.tool, Tool::Select, "Shift+R is not the rectangle tool");
    i.toggle(ViewToggle::SnapObjects);
    assert!(!i.opts.snap_objects);
    // Hidden guides are neither drawn nor snapped to.
    i.editor.add_guide(Guide { axis: GuideAxis::X, position: 205.0 });
    assert!(i.overlay().guides.is_empty());
    i.toggle(ViewToggle::Guides);
    assert_eq!(i.overlay().guides.len(), 1);
}

#[test]
fn alt_hover_measures_to_another_node() {
    let (mut i, a, _) = setup();
    drag(&mut i, (120.0, 120.0), (120.0, 120.0), NONE);
    assert_eq!(i.editor.selection(), &[a]);
    assert!(i.overlay().measures.is_empty());
    i.set_mods(ALT);
    assert!(i.pointer_move(Point::new(320.0, 120.0)), "hovering with Alt redraws");
    let (o, labels) = i.overlay_and_labels();
    assert_eq!(o.measures, vec![kurbo::Line::new((150.0, 125.0), (300.0, 125.0))]);
    assert_eq!(labels, vec![Label { at: Point::new(225.0, 125.0), text: "150".into(), kind: LabelKind::Measure }]);
    // Over empty canvas at the top level: nothing to measure to.
    i.pointer_move(Point::new(600.0, 600.0));
    assert!(i.overlay().measures.is_empty());
    i.set_mods(NONE);
    i.pointer_move(Point::new(320.0, 120.0));
    assert!(i.overlay().measures.is_empty(), "only while Alt is held");
}

#[test]
fn ruler_origin_follows_the_artboard_of_the_selection() {
    let mut doc = Document::new(1);
    let root = doc.first_page();
    let mut f = NewNode::new(NodeKind::Frame, "A", Size::new(400.0, 300.0));
    f.transform = Affine::translate((1000.0, 500.0));
    let f = doc.insert(root, 0, f).unwrap();
    let mut r = NewNode::new(NodeKind::RoundedRectangle, "r", Size::new(10.0, 10.0));
    r.transform = Affine::translate((10.0, 10.0));
    let r = doc.insert(f, 0, r).unwrap();
    let loose = doc.insert(root, 1, NewNode::new(NodeKind::RoundedRectangle, "l", Size::new(10.0, 10.0))).unwrap();
    let mut i = Input::new(Editor::new(doc), Viewport { pan: Vec2::ZERO, zoom: 1.0 });
    assert_eq!(i.ruler_origin(), Point::ZERO);
    i.editor.select_ids(&[r], false);
    assert_eq!(i.ruler_origin(), Point::new(1000.0, 500.0));
    i.editor.select_ids(&[f], false);
    assert_eq!(i.ruler_origin(), Point::new(1000.0, 500.0));
    i.editor.select_ids(&[r, loose], false);
    assert_eq!(i.ruler_origin(), Point::ZERO, "not all in one artboard");
}

#[test]
fn a_frames_layout_grid_is_drawn_and_snapped_to() {
    let mut doc = Document::new(1);
    let f = doc.insert(doc.first_page(), 0, NewNode::new(NodeKind::Frame, "A", Size::new(400.0, 300.0))).unwrap();
    doc.get_mut(f).unwrap().layout_grids = vec![rf_model::LayoutGrid { cell: 10.0, ..Default::default() }];
    let mut i = Input::new(Editor::new(doc), Viewport { pan: Vec2::ZERO, zoom: 1.0 });
    assert_eq!(i.overlay().grids.len(), 1);
    assert_eq!(i.overlay().grids[0].frame, Rect::new(0.0, 0.0, 400.0, 300.0));
    // Drawing inside it: the corner snaps to the grid (object snap wins over whole units).
    i.set_tool(Tool::Rectangle);
    drag(&mut i, (101.0, 101.0), (143.4, 156.5), NONE);
    assert_eq!(bounds(&i, i.editor.selection()[0]), Rect::new(100.0, 100.0, 140.0, 160.0));
    // Grids hidden: not drawn, not snapped to (whole units only).
    i.key(KeyIn::Char('\''), CTRL);
    assert!(i.overlay().grids.is_empty());
    i.set_tool(Tool::Rectangle);
    drag(&mut i, (211.0, 211.0), (243.4, 256.5), NONE);
    assert_eq!(bounds(&i, i.editor.selection()[0]), Rect::new(211.0, 211.0, 243.0, 257.0));
}

#[test]
fn column_and_row_grids_are_drawn_as_bands_and_snapped_to() {
    use rf_model::{GridKind, LayoutGrid};
    let mut doc = Document::new(1);
    let f = doc.insert(doc.first_page(), 0, NewNode::new(NodeKind::Frame, "A", Size::new(400.0, 300.0))).unwrap();
    // Four stretched columns with 20 gutters and 10 margins: 80 wide, at 10, 110, 210, 310.
    let cols = LayoutGrid { count: Some(4), margin: 10.0, ..LayoutGrid::tracks_of(GridKind::Columns) };
    let rows = LayoutGrid { count: Some(2), gutter: 0.0, ..LayoutGrid::tracks_of(GridKind::Rows) };
    doc.get_mut(f).unwrap().layout_grids = vec![cols, rows];
    let mut i = Input::new(Editor::new(doc), Viewport { pan: Vec2::ZERO, zoom: 1.0 });
    let grids = i.overlay().grids;
    assert_eq!(grids.len(), 2);
    assert_eq!(grids[0].shape, rf_render::GridShape::Columns(vec![(10.0, 90.0), (110.0, 190.0), (210.0, 290.0), (310.0, 390.0)]));
    assert_eq!(grids[1].shape, rf_render::GridShape::Rows(vec![(0.0, 150.0), (150.0, 300.0)]));
    // A rectangle drawn near the edges of a column and a row snaps to them.
    i.set_tool(Tool::Rectangle);
    drag(&mut i, (112.0, 148.0), (187.5, 200.0), NONE);
    assert_eq!(bounds(&i, i.editor.selection()[0]), Rect::new(110.0, 150.0, 190.0, 200.0));
    // With grids hidden nothing snaps to them.
    i.key(KeyIn::Char('\''), CTRL);
    assert!(i.overlay().grids.is_empty());
}
