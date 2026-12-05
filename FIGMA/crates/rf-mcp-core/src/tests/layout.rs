//! Wave 4, part 1: `layout` and `item` on create, update and get_nodes.

use super::*;

fn x_of(s: &mut Session, id: &str) -> (f64, f64, f64, f64) {
    let n = info(s, id);
    (n.x, n.y, n.w, n.h)
}

/// An auto-layout row (gap 10, padding 5, hugging) at (100, 100) on the artboard, with two
/// rectangles created into it.
fn row(s: &mut Session) -> (String, String, String) {
    let ab = artboard(s);
    let f = create(
        s,
        json!({"kind": "frame", "parent": ab, "x": 100, "y": 100, "w": 300, "h": 200,
               "layout": {"gap": 10, "padding": 5}, "item": {"width": "hug", "height": "hug"}}),
    )
    .unwrap()
    .id;
    let a = create(s, json!({"kind": "rect", "parent": f, "x": 400, "y": 400, "w": 50, "h": 20})).unwrap().id;
    let b = create(s, json!({"kind": "rect", "parent": f, "x": 0, "y": 0, "w": 30, "h": 40})).unwrap().id;
    (f, a, b)
}

#[test]
fn created_frames_lay_out_their_children_and_get_nodes_reports_it() {
    let mut s = session();
    let (f, a, b) = row(&mut s);
    assert_eq!(x_of(&mut s, &f), (100.0, 100.0, 50.0 + 10.0 + 30.0 + 10.0, 40.0 + 10.0));
    assert_eq!(x_of(&mut s, &a), (105.0, 105.0, 50.0, 20.0));
    assert_eq!(x_of(&mut s, &b), (165.0, 105.0, 30.0, 40.0));
    let n = info(&mut s, &f);
    let l = n.layout.expect("layout shown");
    assert_eq!((l.direction, l.gap, l.padding), (Some(DirectionIo::Horizontal), Some(10.0), Some(PaddingIo::All(5.0))));
    let it = n.item.expect("item shown");
    assert_eq!((it.width, it.height), (Some(SizingIo::Hug), Some(SizingIo::Hug)));
    let it = info(&mut s, &a).item.expect("a child of a layout");
    assert_eq!((it.width, it.absolute), (Some(SizingIo::Fixed), Some(false)));
    // Plain nodes show neither.
    let ab = artboard(&mut s);
    let n = info(&mut s, &ab);
    assert!(n.layout.is_none() && n.item.is_none());
    let json = serde_json::to_value(&n).unwrap();
    assert!(json.get("layout").is_none() && json.get("item").is_none());
}

#[test]
fn update_changes_layout_fields_and_sizing_in_one_undo_step_each() {
    let mut s = session();
    let (f, a, b) = row(&mut s);
    update(&mut s, json!({"id": f, "layout": {"direction": "vertical", "cross_align": "end"}})).unwrap();
    let l = info(&mut s, &f).layout.clone().unwrap();
    assert_eq!((l.direction, l.gap, l.cross_align), (Some(DirectionIo::Vertical), Some(10.0), Some(CrossAlignIo::End)), "others kept");
    assert_eq!(x_of(&mut s, &f).2, 50.0 + 10.0);
    assert_eq!(x_of(&mut s, &b), (100.0 + 5.0 + 20.0, 135.0, 30.0, 40.0));
    // Fixed width frame, a fills it; limits.
    update(&mut s, json!({"id": f, "w": 200})).unwrap();
    assert_eq!(info(&mut s, &f).item.unwrap().width, Some(SizingIo::Fixed), "resizing fixes a hugging side");
    update(&mut s, json!({"id": a, "item": {"width": "fill", "max_w": 150}})).unwrap();
    // A column aligned to the end: filling the width (its cross side), capped, at the right.
    assert_eq!(x_of(&mut s, &a), (100.0 + 5.0 + 190.0 - 150.0, 105.0, 150.0, 20.0));
    update(&mut s, json!({"id": a, "item": {"max_w": null}})).unwrap();
    assert_eq!(x_of(&mut s, &a).2, 190.0);
    assert_eq!(info(&mut s, &a).item.unwrap().max_w, None);
    // Undo: one step per call.
    undo(&mut s, 1);
    assert_eq!(x_of(&mut s, &a).2, 150.0);
    // Absolute: leaves the flow; b moves up.
    update(&mut s, json!({"id": a, "item": {"absolute": true}})).unwrap();
    assert_eq!(x_of(&mut s, &b).1, 105.0);
    // Removing the layout keeps every position.
    let before = (x_of(&mut s, &a), x_of(&mut s, &b));
    update(&mut s, json!({"id": f, "layout": null})).unwrap();
    assert!(info(&mut s, &f).layout.is_none());
    assert_eq!((x_of(&mut s, &a), x_of(&mut s, &b)), before);
    // Text hugs, measured by the session.
    let ab = artboard(&mut s);
    let col = create(&mut s, json!({"kind": "frame", "parent": ab, "x": 0, "y": 400, "w": 100, "h": 100, "layout": {"direction": "vertical"}})).unwrap().id;
    let t = create(&mut s, json!({"kind": "text", "parent": col, "x": 0, "y": 400, "text": {"content": "Hello"}})).unwrap().id;
    let natural = x_of(&mut s, &t);
    update(&mut s, json!({"id": t, "item": {"width": "fill"}})).unwrap();
    let filled = x_of(&mut s, &t);
    assert_eq!(filled.2, 100.0);
    assert_eq!(filled.3, natural.3, "one line at 100 wide");
    assert_eq!(info(&mut s, &t).text.unwrap().auto_resize, AutoResize::Height);
}

#[test]
fn bad_layout_values_are_rejected_and_change_nothing() {
    let mut s = session();
    let (f, a, _) = row(&mut s);
    let before = snapshot(&s);
    let r = update(&mut s, json!({"id": a, "layout": {"gap": 4}}));
    rejected(&s, &before, r, "frames only");
    let r = update(&mut s, json!({"id": a, "item": {"width": "hug"}}));
    rejected(&s, &before, r, "hug applies");
    let r = update(&mut s, json!({"id": f, "layout": {"gap": -1}}));
    rejected(&s, &before, r, "layout.gap");
    let r = update(&mut s, json!({"id": f, "layout": {"padding": [1, 2, 3, 1e9]}}));
    rejected(&s, &before, r, "layout.padding");
    let r = update(&mut s, json!({"id": a, "item": {"min_w": 20, "max_w": 10}}));
    rejected(&s, &before, r, "min_w <= max_w");
    let ab = artboard(&mut s);
    let r = update(&mut s, json!({"id": ab, "item": {"width": "fill"}}));
    rejected(&s, &before, r, "auto-layout parent");
    let r = update(&mut s, json!({"id": ab, "item": {"absolute": true}}));
    rejected(&s, &before, r, "absolute");
    assert!(serde_json::from_value::<UpdateParams>(json!({"id": f, "layout": {"gapp": 1}})).is_err(), "unknown fields refused");
    // A create with a bad layout leaves no node behind.
    let n = s.doc().len();
    assert!(create(&mut s, json!({"kind": "rect", "x": 0, "y": 0, "w": 5, "h": 5, "layout": {}})).is_err());
    assert_eq!(s.doc().len(), n);
}

#[test]
fn layout_works_inside_batch_and_undoes_with_it() {
    let mut s = session();
    let (f, a, b) = row(&mut s);
    let before = snapshot(&s);
    batch(
        &mut s,
        json!({"label": "Align end", "ops": [
            {"tool": "update", "params": {"id": f, "layout": {"main_align": "end"}, "item": {"width": "fixed"}}},
            {"tool": "update", "params": {"id": f, "w": 400}},
        ]}),
    )
    .unwrap();
    assert_eq!(x_of(&mut s, &b).0 + x_of(&mut s, &b).2, 100.0 + 400.0 - 5.0);
    assert_eq!(x_of(&mut s, &a).0, 100.0 + 400.0 - 5.0 - 30.0 - 10.0 - 50.0);
    undo(&mut s, 1);
    assert_eq!(snapshot(&s), before);
}

// ---- wave 8 ----

#[test]
fn grids_tracks_and_cells_over_mcp() {
    let mut s = session();
    let (f, a, b) = row(&mut s);
    update(&mut s, json!({"id": f, "layout": {"direction": "grid", "columns": [60, "hug"], "rows": ["1fr"], "cross_gap": 4}})).unwrap();
    // Two columns: a (50 wide) in a 60 column, b next to it.
    assert_eq!(x_of(&mut s, &a), (105.0, 105.0, 50.0, 20.0));
    assert_eq!(x_of(&mut s, &b), (105.0 + 60.0 + 10.0, 105.0, 30.0, 40.0));
    let l = info(&mut s, &f).layout.expect("layout");
    assert_eq!(l.direction, Some(DirectionIo::Grid));
    assert_eq!(l.columns, Some(vec![TrackIo::Fixed(60.0), TrackIo::Text("hug".into())]));
    assert_eq!(l.rows, Some(vec![TrackIo::Text("1fr".into())]));
    // b under a, spanning both columns.
    update(&mut s, json!({"id": b, "item": {"cell": {"column": 0, "row": 1, "column_span": 2}}})).unwrap();
    assert_eq!(x_of(&mut s, &b), (105.0, 105.0 + 20.0 + 4.0, 30.0, 40.0));
    let it = info(&mut s, &b).item.expect("item");
    assert_eq!(it.cell, Some(Some(CellIo { column: 0, row: 1, column_span: Some(2), row_span: None })));
    update(&mut s, json!({"id": b, "item": {"cell": null}})).unwrap();
    assert_eq!(info(&mut s, &b).item.unwrap().cell, None);
    // Bad tracks and cells change nothing.
    let before = snapshot(&s);
    let r = update(&mut s, json!({"id": f, "layout": {"columns": ["wide"]}}));
    rejected(&s, &before, r, "not a track");
    let r = update(&mut s, json!({"id": f, "layout": {"columns": ["0fr"]}}));
    rejected(&s, &before, r, "out of range");
    let r = update(&mut s, json!({"id": b, "item": {"cell": {"column": 0, "row": 0, "row_span": 0}}}));
    rejected(&s, &before, r, "item.cell");
    update(&mut s, json!({"id": f, "layout": {"direction": "horizontal"}})).unwrap();
    let r = update(&mut s, json!({"id": b, "item": {"cell": {"column": 0, "row": 0}}}));
    assert!(r.is_err(), "cells only in a grid");
}

#[test]
fn vertical_wrap_baseline_and_strokes_in_layout_over_mcp() {
    let mut s = session();
    let (f, a, b) = row(&mut s);
    update(&mut s, json!({"id": f, "layout": {"cross_align": "baseline", "strokes_in_layout": true}})).unwrap();
    let l = info(&mut s, &f).layout.unwrap();
    assert_eq!((l.cross_align, l.strokes_in_layout), (Some(CrossAlignIo::Baseline), Some(true)));
    // Rectangles sit on the baseline with their bottoms.
    assert_eq!(x_of(&mut s, &a).1 + 20.0, x_of(&mut s, &b).1 + 40.0);
    update(&mut s, json!({"id": f, "layout": {"direction": "vertical", "wrap": true, "cross_gap": 8, "cross_align": "start"}, "item": {"width": "hug", "height": "fixed"}})).unwrap();
    update(&mut s, json!({"id": f, "h": 50})).unwrap();
    // 40 inner height: a (20) then b (40) in a second column.
    assert_eq!(x_of(&mut s, &a), (105.0, 105.0, 50.0, 20.0));
    assert_eq!(x_of(&mut s, &b), (105.0 + 50.0 + 8.0, 105.0, 30.0, 40.0));
    assert_eq!(info(&mut s, &f).layout.unwrap().wrap, Some(true));
}
