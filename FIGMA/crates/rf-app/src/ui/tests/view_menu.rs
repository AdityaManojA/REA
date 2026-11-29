//! The View menu and the rulers and labels painted over the canvas.

use super::*;
use crate::input::{Label, LabelKind, ViewToggle};

#[test]
fn view_menu_items_send_their_toggles_and_zooms() {
    let ed = Editor::new(demo_document());
    let ctx = ctx();
    let m = model(&ed);
    for (item, want) in [
        ("Rulers", Action::View(ViewToggle::Rulers)),
        ("Guides", Action::View(ViewToggle::Guides)),
        ("Layout grids", Action::View(ViewToggle::LayoutGrids)),
        ("Snap to objects", Action::View(ViewToggle::SnapObjects)),
        ("Snap to pixel grid", Action::View(ViewToggle::SnapPixels)),
        ("Zoom in", Action::ZoomIn),
        ("Zoom out", Action::ZoomOut),
        ("Zoom to 100%", Action::Zoom100),
        ("Zoom to fit", Action::Fit),
    ] {
        click_widget(&ctx, &m, "view");
        assert_eq!(click_widget(&ctx, &m, &format!("view {item}")), vec![want], "{item}");
    }
}

/// Number of shapes painted in one frame.
fn shapes(ctx: &egui::Context, m: &Model) -> usize {
    frame(ctx, m, egui::vec2(W, H), vec![]);
    let (_, mut full) = frame_full(ctx, m, egui::vec2(W, H), vec![]);
    full.textures_delta.clear();
    full.shapes.len()
}

#[test]
fn rulers_and_labels_are_painted_over_the_canvas() {
    let ed = Editor::new(demo_document());
    let ctx = ctx();
    let mut m = model(&ed);
    let with = shapes(&ctx, &m);
    m.marks.opts.rulers = false;
    let without = shapes(&ctx, &m);
    assert!(with > without + 20, "ticks and numbers: {with} vs {without}");
    m.marks.labels.push(Label { at: kurbo::Point::new(100.0, 100.0), text: "42".into(), kind: LabelKind::Measure });
    assert_eq!(shapes(&ctx, &m), without + 2, "a label is a pill and its text");
}

#[test]
fn a_selected_frame_gets_a_layout_grid_checkbox() {
    let mut ed = Editor::new(demo_document());
    let doc = ed.doc();
    let board = rf_scene::draw_order(doc).into_iter().find(|id| doc.get(*id).unwrap().kind == NodeKind::Frame).unwrap();
    let ctx = ctx();
    frame(&ctx, &model(&ed), egui::vec2(W, H), vec![]);
    assert!(rect_of(&ctx, "grid on").is_none(), "nothing selected: no row");
    ed.select_ids(&[board], false);
    // A frame's properties are taller than the default properties region: move the divider
    // down so the grid row is in view.
    ctx.data_mut(|d| d.insert_temp(egui::Id::unique("rf-side-split"), 2000.0_f32));
    let m = model(&ed);
    assert_eq!(click_widget(&ctx, &m, "grid on"), vec![Action::SetGrid { id: board, grid: Some(rf_model::LayoutGrid::default()) }]);
    ed.set_layout_grid(board, Some(rf_model::LayoutGrid::default()));
    let m = model(&ed);
    assert_eq!(click_widget(&ctx, &m, "grid on"), vec![Action::SetGrid { id: board, grid: None }]);
    assert!(rect_of(&ctx, "grid cell").is_some(), "the cell size shows while a grid is on");
}
