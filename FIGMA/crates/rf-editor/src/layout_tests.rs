//! Auto layout (wave 4, part 1): the layout pass, its commands, drags and undo.

use super::*;
use rf_model::{AutoLayout, Constraint, Constraints, CrossAlign, GridCell, LayoutDirection, LayoutItem, MainAlign, SizeMode, Stroke, StrokeAlign, Track};

fn add(doc: &mut Document, parent: NodeId, kind: NodeKind, x: f64, y: f64, w: f64, h: f64) -> NodeId {
    let mut n = NewNode::new(kind, "n", Size::new(w, h));
    n.transform = Affine::translate((x, y));
    let i = doc.children(parent).len();
    doc.insert(parent, i, n).unwrap()
}

/// A 300×100 frame at (100, 100) with three rectangles (50×20, 30×40, 40×10) scattered in it.
fn scene() -> (Editor, NodeId, [NodeId; 3]) {
    let mut d = Document::new(1);
    let page = d.first_page();
    let f = add(&mut d, page, NodeKind::Frame, 100.0, 100.0, 300.0, 100.0);
    let a = add(&mut d, f, NodeKind::RoundedRectangle, 7.0, 3.0, 50.0, 20.0);
    let b = add(&mut d, f, NodeKind::RoundedRectangle, 90.0, 50.0, 30.0, 40.0);
    let c = add(&mut d, f, NodeKind::RoundedRectangle, 200.0, 20.0, 40.0, 10.0);
    (Editor::new(d), f, [a, b, c])
}

/// Bounding box of `id` in its parent.
fn bx(e: &Editor, id: NodeId) -> Rect {
    settle::layout::child_box(e.doc(), id)
}

fn close(a: Rect, b: Rect) -> bool {
    [a.x0 - b.x0, a.y0 - b.y0, a.x1 - b.x1, a.y1 - b.y1].iter().all(|d| d.abs() < 1e-6)
}

#[track_caller]
fn at(e: &Editor, id: NodeId, x: f64, y: f64, w: f64, h: f64) {
    let r = bx(e, id);
    assert!(close(r, Rect::new(x, y, x + w, y + h)), "got {r:?}, want ({x}, {y}, {w}×{h})");
}

fn size(e: &Editor, id: NodeId) -> Size {
    e.doc().get(id).unwrap().size
}

fn layout(gap: f64, pad: f64) -> AutoLayout {
    AutoLayout { gap, padding: [pad; 4], ..Default::default() }
}

fn item(e: &Editor, id: NodeId) -> LayoutItem {
    e.doc().get(id).unwrap().item
}

/// A fake measurer: 10 units per character unwrapped, 20 per line; wrapped at `w`, as many
/// lines as needed.
fn fake_measure() -> TextMeasure {
    Arc::new(|p: &TextProps, wrap: Option<f64>| {
        let natural = 10.0 * p.content.chars().count() as f64;
        match wrap {
            None => Size::new(natural, 20.0),
            Some(w) => Size::new(w, 20.0 * (natural / w.max(1.0)).ceil().max(1.0)),
        }
    })
}

fn text(doc: &mut Document, parent: NodeId, s: &str, mode: TextAutoResize) -> NodeId {
    let mut p = TextProps::new(s, 16.0);
    p.auto_resize = mode;
    let mut n = NewNode::new(NodeKind::Text, "t", Size::new(5.0, 5.0));
    n.props = NodeProps::Text(p);
    let i = doc.children(parent).len();
    doc.insert(parent, i, n).unwrap()
}

// ---- the pass ----

#[test]
fn horizontal_start_places_in_child_order_with_gap_and_padding() {
    let (mut e, f, [a, b, c]) = scene();
    assert!(e.set_layout(f, Some(layout(10.0, 5.0))));
    at(&e, a, 5.0, 5.0, 50.0, 20.0);
    at(&e, b, 65.0, 5.0, 30.0, 40.0);
    at(&e, c, 105.0, 5.0, 40.0, 10.0);
    assert_eq!(size(&e, f), Size::new(300.0, 100.0), "a fixed frame keeps its size");
}

#[test]
fn every_main_and_cross_alignment() {
    // Content: 50 + 30 + 40 + 2×10 = 140 wide, inner 290×90.
    for (main, x) in [(MainAlign::Start, 5.0), (MainAlign::Center, 5.0 + 75.0), (MainAlign::End, 5.0 + 150.0)] {
        for (cross, ya, yb) in [(CrossAlign::Start, 5.0, 5.0), (CrossAlign::Center, 5.0 + 35.0, 5.0 + 25.0), (CrossAlign::End, 75.0, 55.0)] {
            let (mut e, f, [a, b, _]) = scene();
            e.set_layout(f, Some(AutoLayout { main_align: main, cross_align: cross, ..layout(10.0, 5.0) }));
            at(&e, a, x, ya, 50.0, 20.0);
            at(&e, b, x + 60.0, yb, 30.0, 40.0);
        }
    }
    // Space between: the free space shared out, the gap unused.
    let (mut e, f, [a, b, c]) = scene();
    e.set_layout(f, Some(AutoLayout { main_align: MainAlign::SpaceBetween, ..layout(10.0, 5.0) }));
    at(&e, a, 5.0, 5.0, 50.0, 20.0);
    at(&e, b, 5.0 + 50.0 + 85.0, 5.0, 30.0, 40.0);
    at(&e, c, 255.0, 5.0, 40.0, 10.0);
    // Vertical: a column; cross = horizontal.
    let (mut e, f, [a, b, c]) = scene();
    let l = AutoLayout { direction: LayoutDirection::Vertical, cross_align: CrossAlign::End, main_align: MainAlign::End, ..layout(2.0, 4.0) };
    e.set_layout(f, Some(l));
    // Content 20 + 40 + 10 + 4 = 74, inner height 92: starts at 4 + 18.
    at(&e, a, 296.0 - 50.0, 22.0, 50.0, 20.0);
    at(&e, b, 296.0 - 30.0, 44.0, 30.0, 40.0);
    at(&e, c, 296.0 - 40.0, 86.0, 40.0, 10.0);
}

#[test]
fn hug_frames_fit_their_content_in_both_directions_and_respect_min_max() {
    let (mut e, f, [a, b, c]) = scene();
    e.set_layout(f, Some(layout(10.0, 5.0)));
    e.set_item(f, LayoutItem { size_h: SizeMode::Hug, size_v: SizeMode::Hug, ..Default::default() });
    assert_eq!(size(&e, f), Size::new(140.0 + 10.0, 40.0 + 10.0));
    e.set_layout(f, Some(AutoLayout { direction: LayoutDirection::Vertical, ..layout(10.0, 5.0) }));
    assert_eq!(size(&e, f), Size::new(50.0 + 10.0, 70.0 + 20.0 + 10.0));
    at(&e, c, 5.0, 85.0, 40.0, 10.0);
    // Limits on the hugging frame.
    e.set_item(f, LayoutItem { size_h: SizeMode::Hug, size_v: SizeMode::Hug, min_w: Some(100.0), max_h: Some(60.0), ..Default::default() });
    assert_eq!(size(&e, f), Size::new(100.0, 60.0));
    // Hiding a child shrinks the hug; the hidden one is not placed.
    let before = bx(&e, b);
    e.set_item(f, LayoutItem { size_h: SizeMode::Hug, size_v: SizeMode::Hug, ..Default::default() });
    assert!(e.set_visible(b, false));
    assert_eq!(size(&e, f), Size::new(60.0, 20.0 + 10.0 + 10.0 + 10.0));
    assert_eq!(bx(&e, b), before, "hidden: left where it was");
    at(&e, c, 5.0, 35.0, 40.0, 10.0);
    let _ = a;
}

#[test]
fn fill_shares_free_space_and_clamps_with_min_max_both_ways() {
    let (mut e, f, [a, b, c]) = scene();
    e.set_layout(f, Some(layout(10.0, 5.0)));
    // Inner 290 − 50 (a fixed) − 20 gaps = 220 for b and c.
    e.set_items(&[(b, LayoutItem { size_h: SizeMode::Fill, size_v: SizeMode::Fill, ..Default::default() }), (c, LayoutItem { size_h: SizeMode::Fill, ..Default::default() })]);
    at(&e, a, 5.0, 5.0, 50.0, 20.0);
    at(&e, b, 65.0, 5.0, 110.0, 90.0);
    at(&e, c, 185.0, 5.0, 110.0, 10.0);
    // b capped at 60: c takes the rest.
    e.set_item(b, LayoutItem { size_h: SizeMode::Fill, size_v: SizeMode::Fill, max_w: Some(60.0), max_h: Some(50.0), ..Default::default() });
    at(&e, b, 65.0, 5.0, 60.0, 50.0);
    at(&e, c, 135.0, 5.0, 160.0, 10.0);
    // c at least 200: b gets what is left (20).
    e.set_item(c, LayoutItem { size_h: SizeMode::Fill, min_w: Some(200.0), ..Default::default() });
    at(&e, b, 65.0, 5.0, 20.0, 50.0);
    at(&e, c, 95.0, 5.0, 200.0, 10.0);
    // Vertical: fill heights, cross fill = inner width.
    let (mut e, f, [a, b, _]) = scene();
    e.set_layout(f, Some(AutoLayout { direction: LayoutDirection::Vertical, ..layout(0.0, 0.0) }));
    e.set_item(a, LayoutItem { size_h: SizeMode::Fill, size_v: SizeMode::Fill, min_h: Some(45.0), ..Default::default() });
    at(&e, a, 0.0, 0.0, 300.0, 50.0);
    at(&e, b, 0.0, 50.0, 30.0, 40.0);
    // Fill without an auto-layout parent is fixed.
    let before = size(&e, f);
    e.set_item(f, LayoutItem { size_h: SizeMode::Fill, ..Default::default() });
    assert_eq!(size(&e, f), before);
}

#[test]
fn fill_cross_in_a_hugging_frame_stretches_to_the_tallest_sibling() {
    let (mut e, f, [a, b, _]) = scene();
    e.set_layout(f, Some(layout(0.0, 0.0)));
    e.set_item(f, LayoutItem { size_h: SizeMode::Hug, size_v: SizeMode::Hug, ..Default::default() });
    e.set_item(a, LayoutItem { size_v: SizeMode::Fill, ..Default::default() });
    assert_eq!(bx(&e, a).height(), 40.0);
    assert_eq!(bx(&e, b).height(), 40.0);
    assert_eq!(size(&e, f).height, 40.0);
}

#[test]
fn wrap_breaks_rows_greedily_and_hugs_their_height() {
    let (mut e, f, [a, b, c]) = scene();
    e.set_layout(f, Some(AutoLayout { wrap: true, cross_gap: 6.0, ..layout(10.0, 0.0) }));
    e.set_item(f, LayoutItem { size_v: SizeMode::Hug, ..Default::default() });
    e.select_ids(&[f], false);
    // 90 wide inner: a (50) + b (30) + gap = 90 fit; c goes to the next row.
    let r = bx(&e, f);
    e.begin_resize(Handle::Right);
    e.update_drag(Vec2::new(90.0 - r.width(), 0.0));
    e.end_drag();
    assert_eq!(item(&e, f).size_h, SizeMode::Fixed);
    at(&e, a, 0.0, 0.0, 50.0, 20.0);
    at(&e, b, 60.0, 0.0, 30.0, 40.0);
    at(&e, c, 0.0, 46.0, 40.0, 10.0);
    assert_eq!(size(&e, f), Size::new(90.0, 56.0));
    // Fill on the main axis acts as hug under wrap; fill across = the row's height.
    e.set_item(a, LayoutItem { size_h: SizeMode::Fill, size_v: SizeMode::Fill, ..Default::default() });
    at(&e, a, 0.0, 0.0, 50.0, 40.0);
    // A column that hugs its height has no height to wrap in.
    e.set_layout(f, Some(AutoLayout { wrap: true, direction: LayoutDirection::Vertical, ..layout(0.0, 0.0) }));
    at(&e, c, 0.0, 80.0, 40.0, 10.0);
}

#[test]
fn nested_layouts_hug_inside_out_and_fill_outside_in() {
    let mut d = Document::new(1);
    let page = d.first_page();
    let outer = add(&mut d, page, NodeKind::Frame, 0.0, 0.0, 400.0, 100.0);
    let inner = add(&mut d, outer, NodeKind::Frame, 0.0, 0.0, 10.0, 10.0);
    let x = add(&mut d, inner, NodeKind::RoundedRectangle, 0.0, 0.0, 20.0, 30.0);
    let y = add(&mut d, inner, NodeKind::RoundedRectangle, 0.0, 0.0, 20.0, 30.0);
    let side = add(&mut d, outer, NodeKind::RoundedRectangle, 0.0, 0.0, 50.0, 50.0);
    for (id, l, it) in [
        (inner, layout(5.0, 0.0), LayoutItem { size_h: SizeMode::Hug, size_v: SizeMode::Hug, ..Default::default() }),
        (outer, layout(10.0, 10.0), LayoutItem { size_v: SizeMode::Hug, ..Default::default() }),
    ] {
        let n = d.get_mut(id).unwrap();
        (n.layout, n.item) = (Some(l), it);
    }
    let mut e = Editor::new(d);
    // Growing a leaf ripples up: inner hugs, outer hugs its height.
    let g = (e.doc().get(x).unwrap().transform, Size::new(20.0, 70.0));
    let old = (e.doc().get(x).unwrap().transform, Size::new(20.0, 30.0));
    set_geometry(&mut e.doc, x, g);
    e.commit(vec![Op::SetGeometry { node: x, old, new: g }], Vec::new(), Vec::new());
    at(&e, inner, 10.0, 10.0, 45.0, 70.0);
    at(&e, y, 25.0, 0.0, 20.0, 30.0);
    at(&e, side, 65.0, 10.0, 50.0, 50.0);
    assert_eq!(size(&e, outer), Size::new(400.0, 90.0));
    // Inner fills the outer's free width; its children stay at its start.
    e.set_item(inner, LayoutItem { size_h: SizeMode::Fill, size_v: SizeMode::Hug, ..Default::default() });
    at(&e, inner, 10.0, 10.0, 400.0 - 20.0 - 10.0 - 50.0, 70.0);
    at(&e, side, 340.0, 10.0, 50.0, 50.0);
    // One undo step back.
    assert!(e.undo());
    at(&e, inner, 10.0, 10.0, 45.0, 70.0);
}

#[test]
fn absolute_children_are_not_placed_and_follow_constraints() {
    let (mut e, f, [a, b, c]) = scene();
    {
        let n = e.doc.get_mut(b).unwrap();
        n.item.absolute = true;
        n.constraints = Constraints { horizontal: Constraint::Max, vertical: Constraint::Min };
    }
    e.set_layout(f, Some(layout(10.0, 0.0)));
    at(&e, a, 0.0, 0.0, 50.0, 20.0);
    at(&e, b, 90.0, 50.0, 30.0, 40.0);
    at(&e, c, 60.0, 0.0, 40.0, 10.0);
    // Hugging shrinks the frame (100 + 0 padding wide): b keeps its distance to the right.
    e.set_item(f, LayoutItem { size_h: SizeMode::Hug, ..Default::default() });
    assert_eq!(size(&e, f).width, 100.0);
    at(&e, b, 90.0 - 200.0, 50.0, 30.0, 40.0);
}

#[test]
fn rotated_children_are_placed_by_their_bounding_box_and_keep_their_size() {
    let (mut e, f, [a, b, _]) = scene();
    let rot = Affine::translate((40.0, 40.0)) * Affine::rotate(std::f64::consts::FRAC_PI_4);
    e.doc.get_mut(a).unwrap().transform = rot;
    let w = bx(&e, a).width();
    e.set_item(a, LayoutItem { size_h: SizeMode::Fill, ..Default::default() });
    e.set_layout(f, Some(layout(10.0, 0.0)));
    assert_eq!(size(&e, a), Size::new(50.0, 20.0), "not resized, even asked to fill");
    let r = bx(&e, a);
    assert!((r.x0).abs() < 1e-6 && (r.y0).abs() < 1e-6 && (r.width() - w).abs() < 1e-6, "{r:?}");
    assert!((bx(&e, b).x0 - (w + 10.0)).abs() < 1e-6);
    assert_eq!(e.layout_modes(a), Some((SizeMode::Fixed, SizeMode::Fixed)));
}

#[test]
fn text_hugs_by_its_auto_resize_mode_with_the_measurer() {
    let mut d = Document::new(1);
    let page = d.first_page();
    let f = add(&mut d, page, NodeKind::Frame, 0.0, 0.0, 300.0, 200.0);
    let t = text(&mut d, f, "Hello", TextAutoResize::WidthAndHeight);
    let mut e = Editor::new(d);
    e.set_text_measure(fake_measure());
    e.set_layout(f, Some(AutoLayout { direction: LayoutDirection::Vertical, ..layout(0.0, 10.0) }));
    at(&e, t, 10.0, 10.0, 50.0, 20.0);
    assert_eq!(e.layout_modes(t), Some((SizeMode::Hug, SizeMode::Hug)));
    // Fill width (280): the text wraps there and its height follows (auto height).
    e.set_item(t, LayoutItem { size_h: SizeMode::Fill, size_v: SizeMode::Hug, ..Default::default() });
    let TextAutoResize::Height = text_props(&e, t).auto_resize else { panic!("auto height expected") };
    at(&e, t, 10.0, 10.0, 280.0, 20.0);
    // A longer text: two lines at 280.
    let mut p = text_props(&e, t);
    p.content = "x".repeat(40);
    assert!(e.set_text(t, p, size(&e, t)));
    at(&e, t, 10.0, 10.0, 280.0, 40.0);
    // Hug width again: auto width, one line.
    assert!(e.set_item(t, LayoutItem { size_h: SizeMode::Hug, size_v: SizeMode::Hug, ..Default::default() }));
    assert_eq!(text_props(&e, t).auto_resize, TextAutoResize::WidthAndHeight);
    assert_eq!(item(&e, t).size_h, SizeMode::Fixed, "a text's hug is its auto-resize mode");
    at(&e, t, 10.0, 10.0, 400.0, 20.0);
    // Without a measurer the box is kept as it is.
    let mut e2 = Editor::new(e.doc().clone());
    e2.set_layout(f, Some(layout(0.0, 0.0)));
    assert_eq!(bx(&e2, t).size(), Size::new(400.0, 20.0));
}

fn text_props(e: &Editor, id: NodeId) -> TextProps {
    match &e.doc().get(id).unwrap().props {
        NodeProps::Text(p) => p.clone(),
        _ => panic!("not text"),
    }
}

// ---- undo, determinism, load ----

#[test]
fn a_layout_edit_is_one_undo_step_and_redo_replays_identical_geometry() {
    let (mut e, f, _) = scene();
    let before = e.doc().clone();
    e.set_layout(f, Some(layout(10.0, 5.0)));
    e.set_item(f, LayoutItem { size_h: SizeMode::Hug, ..Default::default() });
    let after = e.doc().clone();
    assert_eq!(e.undo.len(), 2);
    assert!(e.undo() && e.undo());
    assert_eq!(*e.doc(), before);
    assert!(e.redo() && e.redo());
    assert_eq!(*e.doc(), after, "bit for bit");
    // Removing auto layout keeps every position.
    assert!(e.remove_layout_selection() || e.set_layout(f, None));
    let kids: Vec<Rect> = e.doc().children(f).iter().map(|c| bx(&e, *c)).collect();
    assert!(e.doc().get(f).unwrap().layout.is_none());
    assert_eq!(kids, after.children(f).iter().map(|c| settle::layout::child_box(&after, *c)).collect::<Vec<_>>());
}

#[test]
fn layout_is_deterministic_and_idempotent() {
    let run = || {
        let (mut e, f, [a, _, c]) = scene();
        e.set_layout(f, Some(AutoLayout { main_align: MainAlign::SpaceBetween, cross_align: CrossAlign::Center, ..layout(3.3, 1.7) }));
        e.set_items(&[(a, LayoutItem { size_h: SizeMode::Fill, ..Default::default() }), (c, LayoutItem { size_v: SizeMode::Fill, ..Default::default() })]);
        e
    };
    let (mut e1, e2) = (run(), run());
    assert_eq!(e1.doc(), e2.doc());
    // Laying out again changes nothing.
    let f = e1.doc().children(e1.doc().first_page())[0];
    let ops = e1.settled(vec![Op::SetLayout { node: f, old: (None, LayoutItem::default()), new: (None, LayoutItem::default()) }]);
    assert_eq!(ops.len(), 1, "only the op itself; no layout change");
}

#[test]
fn nothing_is_laid_out_on_load_or_for_documents_without_auto_layout() {
    // A frame with auto layout whose children are not where layout would put them.
    let (e, f, [a, ..]) = scene();
    let mut d = e.doc().clone();
    d.get_mut(f).unwrap().layout = Some(layout(10.0, 5.0));
    let e = Editor::new(d);
    assert_eq!(bx(&e, a), Rect::new(7.0, 3.0, 57.0, 23.0), "not moved by opening");
    // Edits in documents without auto layout get no layout ops.
    let (mut e, _, [a, ..]) = scene();
    e.select_ids(&[a], false);
    e.nudge(Vec2::new(1.0, 0.0));
    assert_eq!(e.undo.last().unwrap().ops.len(), 1);
}

// ---- commands ----

#[test]
fn shift_a_wraps_the_selection_in_a_hugging_layout_frame_ordered_by_position() {
    let mut d = Document::new(1);
    let page = d.first_page();
    let board = add(&mut d, page, NodeKind::Frame, 0.0, 0.0, 500.0, 500.0);
    // Listed right to left.
    let r = add(&mut d, board, NodeKind::RoundedRectangle, 200.0, 50.0, 40.0, 20.0);
    let l = add(&mut d, board, NodeKind::RoundedRectangle, 100.0, 60.0, 50.0, 30.0);
    let mut e = Editor::new(d);
    e.select_ids(&[r, l], false);
    let before = e.doc().clone();
    let frame = e.add_layout_selection().expect("wrapped");
    assert_eq!(e.selection(), &[frame]);
    let n = e.doc().get(frame).unwrap();
    assert_eq!(n.children, vec![l, r], "left one first");
    assert_eq!(n.layout.clone().unwrap().direction, LayoutDirection::Horizontal);
    assert_eq!(n.layout.clone().unwrap().gap, 50.0);
    assert_eq!((n.item.size_h, n.item.size_v), (SizeMode::Hug, SizeMode::Hug));
    assert_eq!(bx(&e, frame), Rect::new(100.0, 50.0, 240.0, 80.0));
    at(&e, l, 0.0, 0.0, 50.0, 30.0);
    at(&e, r, 100.0, 0.0, 40.0, 20.0);
    assert_eq!(e.undo.len(), 1);
    assert!(e.undo());
    assert_eq!(e.doc().children(board), before.children(board));
    assert!(e.doc().get(frame).is_none());
    at(&e, r, 200.0, 50.0, 40.0, 20.0);
    // Different parents: refused, nothing changes.
    let (mut e, _, [a, ..]) = scene();
    let page = e.doc().first_page();
    let other = add(&mut e.doc, page, NodeKind::RoundedRectangle, 0.0, 0.0, 5.0, 5.0);
    e.select_ids(&[a, other], false);
    assert_eq!(e.add_layout_selection(), None);
    assert!(e.undo.is_empty());
}

#[test]
fn shift_a_on_a_frame_fits_a_layout_to_its_children() {
    let mut d = Document::new(1);
    let page = d.first_page();
    let f = add(&mut d, page, NodeKind::Frame, 0.0, 0.0, 200.0, 300.0);
    // A column, listed bottom first, 10 apart, 20 from the left and top.
    let low = add(&mut d, f, NodeKind::RoundedRectangle, 20.0, 80.0, 40.0, 50.0);
    let high = add(&mut d, f, NodeKind::RoundedRectangle, 20.0, 20.0, 40.0, 50.0);
    let mut e = Editor::new(d);
    e.select_ids(&[f], false);
    assert_eq!(e.add_layout_selection(), Some(f));
    let n = e.doc().get(f).unwrap();
    let l = n.layout.clone().unwrap();
    assert_eq!((l.direction, l.gap, l.padding), (LayoutDirection::Vertical, 10.0, [20.0, 20.0, 140.0, 170.0]));
    assert_eq!(n.children, vec![high, low]);
    assert_eq!(n.size, Size::new(200.0, 300.0), "hugging the same box");
    at(&e, high, 20.0, 20.0, 40.0, 50.0);
    at(&e, low, 20.0, 80.0, 40.0, 50.0);
    assert!(e.remove_layout_selection());
    assert!(e.doc().get(f).unwrap().layout.is_none());
    at(&e, low, 20.0, 80.0, 40.0, 50.0);
}

#[test]
fn layout_commands_refuse_bad_input() {
    let (mut e, f, [a, ..]) = scene();
    assert!(!e.set_layout(a, Some(AutoLayout::default())), "not a frame");
    assert!(!e.set_layout(f, Some(AutoLayout { gap: f64::NAN, ..Default::default() })));
    assert!(!e.set_item(a, LayoutItem { min_w: Some(9.0), max_w: Some(1.0), ..Default::default() }));
    assert!(!e.set_layout(f, None), "unchanged");
    let page = e.doc().first_page();
    assert!(!e.set_item(page, LayoutItem::default()));
    assert!(e.undo.is_empty());
}

#[test]
fn a_property_session_folds_a_gap_drag_into_one_step() {
    let (mut e, f, [_, b, _]) = scene();
    e.set_layout(f, Some(layout(0.0, 0.0)));
    let steps = e.undo.len();
    e.begin_paint_edit();
    for g in [1.0, 5.0, 12.0] {
        e.set_layout(f, Some(layout(g, 0.0)));
    }
    e.end_paint_edit();
    assert_eq!(e.undo.len(), steps + 1);
    at(&e, b, 62.0, 0.0, 30.0, 40.0);
    e.undo();
    at(&e, b, 50.0, 0.0, 30.0, 40.0);
}

// ---- drags ----

#[test]
fn resizing_a_hugging_frame_fixes_that_side_and_previews_fill_children_live() {
    let (mut e, f, [a, b, c]) = scene();
    e.set_layout(f, Some(layout(10.0, 0.0)));
    e.set_items(&[(f, LayoutItem { size_h: SizeMode::Hug, ..Default::default() }), (b, LayoutItem { size_h: SizeMode::Fill, ..Default::default() })]);
    assert_eq!(size(&e, f).width, 140.0, "fill acts as its own size in a hugging frame");
    let before = e.doc().clone();
    e.select_ids(&[f], false);
    e.begin_resize(Handle::Right);
    e.update_drag(Vec2::new(60.0, 0.0));
    assert_eq!(item(&e, f).size_h, SizeMode::Fixed);
    assert_eq!(size(&e, f).width, 200.0);
    at(&e, b, 60.0, 0.0, 90.0, 40.0);
    at(&e, c, 160.0, 0.0, 40.0, 10.0);
    // Back and forth: always from the drag's start.
    e.update_drag(Vec2::new(20.0, 0.0));
    at(&e, b, 60.0, 0.0, 50.0, 40.0);
    e.cancel_drag();
    assert_eq!(*e.doc(), before);
    e.begin_resize(Handle::Right);
    e.update_drag(Vec2::new(60.0, 0.0));
    e.end_drag();
    let after = e.doc().clone();
    assert!(e.undo());
    assert_eq!(*e.doc(), before);
    assert!(e.redo());
    assert_eq!(*e.doc(), after);
    let _ = a;
}

#[test]
fn resizing_a_filling_child_makes_it_fixed_and_moves_its_siblings() {
    let (mut e, f, [a, b, c]) = scene();
    e.set_layout(f, Some(layout(10.0, 0.0)));
    e.set_item(a, LayoutItem { size_h: SizeMode::Fill, ..Default::default() });
    at(&e, a, 0.0, 0.0, 210.0, 20.0);
    e.select_ids(&[a], false);
    e.begin_resize(Handle::Right);
    e.update_drag(Vec2::new(-110.0, 0.0));
    e.end_drag();
    assert_eq!(item(&e, a).size_h, SizeMode::Fixed);
    at(&e, a, 0.0, 0.0, 100.0, 20.0);
    at(&e, b, 110.0, 0.0, 30.0, 40.0);
    at(&e, c, 150.0, 0.0, 40.0, 10.0);
    assert!(e.undo());
    assert_eq!(item(&e, a).size_h, SizeMode::Fill);
    at(&e, a, 0.0, 0.0, 210.0, 20.0);
}

/// World centre of `id`.
fn centre(e: &Editor, id: NodeId) -> Point {
    rf_scene::world_bounds(e.doc(), id).unwrap().center()
}

#[test]
fn dragging_a_child_reorders_it_with_an_insertion_hint() {
    let (mut e, f, [a, b, c]) = scene();
    e.set_layout(f, Some(layout(10.0, 0.0)));
    // Frame children at x 0..50, 60..90, 100..140 (world +100).
    e.select_ids(&[a], false);
    e.begin_move();
    let from = centre(&e, a);
    let to = Point::new(100.0 + 95.0, 110.0);
    e.update_drag(to - from);
    let hint = e.layout_drop_hint(to).expect("a hint over the frame");
    assert!((hint.x0 - 195.0).abs() < 1e-6 && hint.width() < 1e-6 && hint.y0 == 100.0 && hint.y1 == 200.0, "{hint:?}");
    e.end_drag_at(to);
    assert_eq!(e.doc().children(f), &[b, a, c]);
    at(&e, b, 0.0, 0.0, 30.0, 40.0);
    at(&e, a, 40.0, 0.0, 50.0, 20.0);
    assert_eq!(e.undo.len(), 2, "one step for the drag");
    assert!(e.undo());
    assert_eq!(e.doc().children(f), &[a, b, c]);
    at(&e, a, 0.0, 0.0, 50.0, 20.0);
    // No hint outside a move or for an absolute layer.
    assert_eq!(e.layout_drop_hint(to), None);
}

#[test]
fn dragging_into_and_across_auto_layout_frames() {
    let (mut e, f, [a, b, c]) = scene();
    let page = e.doc().first_page();
    let g = add(&mut e.doc, page, NodeKind::Frame, 100.0, 300.0, 300.0, 100.0);
    let loose = add(&mut e.doc, page, NodeKind::RoundedRectangle, 600.0, 0.0, 20.0, 20.0);
    e.set_layout(f, Some(layout(10.0, 0.0)));
    e.set_layout(g, Some(AutoLayout { direction: LayoutDirection::Vertical, ..layout(0.0, 0.0) }));
    // b from f into the empty g.
    e.select_ids(&[b], false);
    e.begin_move();
    let to = Point::new(150.0, 350.0);
    e.update_drag(to - centre(&e, b));
    e.end_drag_at(to);
    assert_eq!(e.doc().children(g), &[b]);
    assert_eq!(e.doc().children(f), &[a, c]);
    at(&e, b, 0.0, 0.0, 30.0, 40.0);
    at(&e, c, 60.0, 0.0, 40.0, 10.0);
    // A loose layer from the page into f, between a and c.
    e.select_ids(&[loose], false);
    e.begin_move();
    let to = Point::new(155.0, 110.0);
    e.update_drag(to - centre(&e, loose));
    e.end_drag_at(to);
    assert_eq!(e.doc().children(f), &[a, loose, c]);
    at(&e, loose, 60.0, 0.0, 20.0, 20.0);
    // Out of the layout onto the canvas: it stays where it was dropped.
    e.select_ids(&[loose], false);
    e.begin_move();
    let to = Point::new(700.0, 700.0);
    e.update_drag(to - centre(&e, loose));
    e.end_drag_at(to);
    assert_eq!(e.doc().get(loose).unwrap().parent, Some(page));
    assert_eq!(rf_scene::world_bounds(e.doc(), loose).unwrap().center(), to);
    at(&e, c, 60.0, 0.0, 40.0, 10.0);
}

#[test]
fn ctrl_dropping_inside_a_layout_makes_the_layer_absolute_there() {
    let (mut e, f, [a, b, _]) = scene();
    e.set_layout(f, Some(layout(10.0, 0.0)));
    e.select_ids(&[a], false);
    e.begin_move();
    e.update_drag(Vec2::new(30.0, 50.0));
    e.end_drag_free_at(Point::new(155.0, 165.0));
    assert!(item(&e, a).absolute);
    at(&e, a, 30.0, 50.0, 50.0, 20.0);
    at(&e, b, 0.0, 0.0, 30.0, 40.0);
    assert!(e.undo());
    assert!(!item(&e, a).absolute);
    at(&e, a, 0.0, 0.0, 50.0, 20.0);
}

// ---- wave 8: wrapping columns, baseline, strokes in layout, grids ----

/// `scene` with the frame 300×60.
fn short_scene() -> (Editor, NodeId, [NodeId; 3]) {
    let (mut e, f, kids) = scene();
    e.doc.get_mut(f).unwrap().size = Size::new(300.0, 60.0);
    (e, f, kids)
}

#[test]
fn a_vertical_layout_wraps_into_columns() {
    let (mut e, f, [a, b, c]) = short_scene();
    e.set_layout(f, Some(AutoLayout { direction: LayoutDirection::Vertical, wrap: true, cross_gap: 6.0, ..layout(10.0, 0.0) }));
    // 60 high: a (20) + gap + b (40) = 70 does not fit; b and c (40 + 10 + 10) go next.
    at(&e, a, 0.0, 0.0, 50.0, 20.0);
    at(&e, b, 56.0, 0.0, 30.0, 40.0);
    at(&e, c, 56.0, 50.0, 40.0, 10.0);
    // Hugging the width: both columns and the gap between them.
    e.set_item(f, LayoutItem { size_h: SizeMode::Hug, ..Default::default() });
    assert_eq!(size(&e, f), Size::new(96.0, 60.0));
    // Space between in each column; cross end puts the columns at the right.
    e.set_item(f, LayoutItem::default());
    e.doc.get_mut(f).unwrap().size = Size::new(300.0, 60.0);
    e.set_layout(f, Some(AutoLayout { direction: LayoutDirection::Vertical, wrap: true, cross_gap: 6.0, main_align: MainAlign::SpaceBetween, cross_align: CrossAlign::End, ..layout(10.0, 0.0) }));
    at(&e, a, 300.0 - 96.0, 0.0, 50.0, 20.0);
    at(&e, c, 300.0 - 40.0, 50.0, 40.0, 10.0);
}

#[test]
fn dropping_into_a_wrapping_column_uses_the_column_under_the_pointer() {
    let (mut e, f, [a, b, c]) = short_scene();
    e.set_layout(f, Some(AutoLayout { direction: LayoutDirection::Vertical, wrap: true, cross_gap: 6.0, ..layout(10.0, 0.0) }));
    // Columns: a at x 0..50; b (y 0..40) and c (y 50..60) at x 56..96. Drop a between b and c.
    e.select_ids(&[a], false);
    e.begin_move();
    let to = Point::new(100.0 + 70.0, 100.0 + 45.0);
    e.update_drag(to - centre(&e, a));
    let hint = e.layout_drop_hint(to).expect("a hint");
    assert!(hint.height() < 1e-6 && (hint.y0 - 145.0).abs() < 1e-6 && hint.x0 >= 156.0 - 1e-6, "{hint:?}");
    e.end_drag_at(to);
    assert_eq!(e.doc().children(f), &[b, a, c]);
}

#[test]
fn baseline_alignment_lines_up_first_text_baselines() {
    let mut d = Document::new(1);
    let page = d.first_page();
    let f = add(&mut d, page, NodeKind::Frame, 0.0, 0.0, 300.0, 100.0);
    let small = text(&mut d, f, "ab", TextAutoResize::WidthAndHeight);
    let big = text(&mut d, f, "cd", TextAutoResize::WidthAndHeight);
    if let NodeProps::Text(p) = &mut d.get_mut(big).unwrap().props {
        p.font_size = 32.0;
    }
    let r = add(&mut d, f, NodeKind::RoundedRectangle, 0.0, 0.0, 10.0, 10.0);
    let mut e = Editor::new(d);
    e.set_text_measure(fake_measure());
    e.set_layout(f, Some(AutoLayout { cross_align: CrossAlign::Baseline, ..layout(0.0, 0.0) }));
    e.set_item(f, LayoutItem { size_v: SizeMode::Hug, ..Default::default() });
    // Baselines 0.8 em below the em box centred in a 1.2 em line: 14.4 (16 px) and 28.8
    // (32 px) below the tops; the rectangle sits on the baseline with its bottom.
    at(&e, big, 20.0, 0.0, 20.0, 20.0);
    at(&e, small, 0.0, 14.4, 20.0, 20.0);
    at(&e, r, 40.0, 18.8, 10.0, 10.0);
    assert!((size(&e, f).height - 34.4).abs() < 1e-9, "the most above plus the most below the baseline");
    // A nested row's baseline is its first child's.
    let row = add(&mut e.doc, f, NodeKind::Frame, 0.0, 0.0, 10.0, 10.0);
    text(&mut e.doc, row, "x", TextAutoResize::WidthAndHeight);
    e.set_layout(row, Some(layout(0.0, 4.0)));
    e.set_item(row, LayoutItem { size_h: SizeMode::Hug, size_v: SizeMode::Hug, ..Default::default() });
    // Its baseline: 4 (padding) + 14.4.
    let rb = bx(&e, row);
    assert!((rb.y0 + 18.4 - 28.8).abs() < 1e-9, "{rb:?}");
}

#[test]
fn strokes_in_layout_give_children_room_for_their_outer_strokes() {
    let (mut e, f, [a, b, c]) = scene();
    let thick = |align| Stroke { align, ..Stroke::new(rf_model::Paint::Solid(rf_model::Color { r: 0.0, g: 0.0, b: 0.0, a: 1.0 }), 4.0) };
    e.doc.get_mut(a).unwrap().strokes = vec![thick(StrokeAlign::Outside)];
    e.doc.get_mut(b).unwrap().strokes = vec![thick(StrokeAlign::Center)];
    e.doc.get_mut(c).unwrap().strokes = vec![thick(StrokeAlign::Inside)];
    e.set_layout(f, Some(layout(10.0, 0.0)));
    at(&e, b, 60.0, 0.0, 30.0, 40.0);
    e.set_layout(f, Some(AutoLayout { strokes_in_layout: true, ..layout(10.0, 0.0) }));
    // a: 4 outside each side; b: 2; c: none.
    at(&e, a, 4.0, 4.0, 50.0, 20.0);
    at(&e, b, 4.0 + 50.0 + 4.0 + 10.0 + 2.0, 2.0, 30.0, 40.0);
    at(&e, c, 58.0 + 10.0 + 34.0 + 10.0, 0.0, 40.0, 10.0);
    // A hugging frame takes the strokes in too; a filling child keeps its stroke inside the share.
    e.set_item(f, LayoutItem { size_v: SizeMode::Hug, ..Default::default() });
    assert_eq!(size(&e, f).height, 44.0);
    e.set_item(a, LayoutItem { size_v: SizeMode::Fill, ..Default::default() });
    at(&e, a, 4.0, 4.0, 50.0, 36.0);
}

#[test]
fn a_grid_sizes_fixed_hug_and_fr_tracks_and_fills_free_cells_row_by_row() {
    let (mut e, f, [a, b, c]) = scene();
    let grid = AutoLayout {
        direction: LayoutDirection::Grid,
        columns: vec![Track::Fixed(60.0), Track::Hug, Track::Fr(1.0), Track::Fr(2.0)],
        ..layout(10.0, 5.0)
    };
    // Four columns, one row: a | b | c | empty. 300 wide: fr share of 290 - 60 - 30 - 30 = 170.
    e.set_layout(f, Some(grid.clone()));
    at(&e, a, 5.0, 5.0, 50.0, 20.0);
    at(&e, b, 75.0, 5.0, 30.0, 40.0);
    at(&e, c, 115.0, 5.0, 40.0, 10.0);
    // Two columns: c goes to the second row, below a; the row is as tall as c.
    e.set_layout(f, Some(AutoLayout { columns: vec![Track::Hug, Track::Hug], cross_gap: 6.0, ..grid.clone() }));
    at(&e, c, 5.0, 5.0 + 40.0 + 6.0, 40.0, 10.0);
    // Hugging: the tracks and gaps plus padding.
    e.set_item(f, LayoutItem { size_h: SizeMode::Hug, size_v: SizeMode::Hug, ..Default::default() });
    assert_eq!(size(&e, f), Size::new(5.0 + 50.0 + 10.0 + 30.0 + 5.0, 5.0 + 40.0 + 6.0 + 10.0 + 5.0));
    // Fixed rows, centred in the cell, fill stretching over a span.
    e.set_item(f, LayoutItem::default());
    e.doc.get_mut(f).unwrap().size = Size::new(300.0, 100.0);
    let centred = AutoLayout { rows: vec![Track::Fixed(50.0), Track::Fr(1.0)], cross_gap: 10.0, main_align: MainAlign::Center, cross_align: CrossAlign::Center, ..grid.clone() };
    e.set_layout(f, Some(AutoLayout { columns: vec![Track::Fixed(100.0), Track::Fixed(100.0)], ..centred }));
    at(&e, a, 5.0 + 25.0, 5.0 + 15.0, 50.0, 20.0);
    at(&e, c, 5.0 + 30.0, 5.0 + 50.0 + 10.0 + (30.0 - 10.0) / 2.0, 40.0, 10.0);
    e.set_item(c, LayoutItem { size_h: SizeMode::Fill, cell: Some(GridCell { column: 0, row: 1, column_span: 2, row_span: 1 }), ..Default::default() });
    at(&e, c, 5.0, 75.0, 210.0, 10.0);
    assert_eq!(e.grid_cell(c), Some(GridCell { column: 0, row: 1, column_span: 2, row_span: 1 }));
    assert_eq!(e.grid_cell(b), Some(GridCell::at(1, 0)));
}

#[test]
fn grid_cells_skip_taken_cells_and_widen_for_placed_children() {
    use settle::layout::grid_cells;
    let placed = Some(GridCell { column: 0, row: 0, column_span: 2, row_span: 1 });
    let (cells, cols) = grid_cells(&[None, placed, None, None], 2);
    assert_eq!(cols, 2);
    assert_eq!(cells, vec![[0, 1, 1, 1], [0, 0, 2, 1], [1, 1, 1, 1], [0, 2, 1, 1]]);
    let (_, cols) = grid_cells(&[Some(GridCell::at(4, 0))], 0);
    assert_eq!(cols, 5, "a cell past the columns adds hugging ones");
    // A grid frame's own layout survives undo, and its children move back.
    let (mut e, f, [a, ..]) = scene();
    e.set_layout(f, Some(AutoLayout { direction: LayoutDirection::Grid, columns: vec![Track::Hug], ..layout(0.0, 0.0) }));
    at(&e, a, 0.0, 0.0, 50.0, 20.0);
    assert!(e.undo());
    assert!(e.doc().get(f).unwrap().layout.is_none());
    at(&e, a, 7.0, 3.0, 50.0, 20.0);
}

#[test]
fn a_hugging_grid_track_of_filling_children_fits_them_and_spans_do_not_size_tracks() {
    let (mut e, f, [a, b, c]) = scene();
    e.set_layout(f, Some(AutoLayout { direction: LayoutDirection::Grid, columns: vec![Track::Hug, Track::Hug], ..layout(0.0, 0.0) }));
    // a and c fill the first column: with no other child there, it fits them (a was
    // stretched to c's 40 when c did not fill yet).
    e.set_item(a, LayoutItem { size_h: SizeMode::Fill, ..Default::default() });
    e.set_item(c, LayoutItem { size_h: SizeMode::Fill, ..Default::default() });
    at(&e, a, 0.0, 0.0, 40.0, 20.0);
    at(&e, c, 0.0, 40.0, 40.0, 10.0);
    // b spans both columns of row 1 and is wider than them: the columns keep their sizes
    // (c moves to the free cell beside a and fits its column alone).
    e.doc.get_mut(b).unwrap().size = Size::new(200.0, 40.0);
    e.set_item(b, LayoutItem { cell: Some(GridCell { column: 0, row: 1, column_span: 2, row_span: 1 }), ..Default::default() });
    e.set_item(a, LayoutItem::default());
    at(&e, b, 0.0, 20.0, 200.0, 40.0);
    at(&e, c, 40.0, 0.0, 40.0, 10.0);
}
