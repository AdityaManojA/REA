//! The Auto layout section of Properties, driven with simulated input; edits are applied the
//! way the app does (`Props::session` around `LayoutEdit::apply`).

use super::*;
use rf_model::{AutoLayout, CrossAlign, Document, GridCell, LayoutDirection, MainAlign, NewNode, SizeMode, Track};

use super::super::layout_panel::LayoutEdit;

/// A 300×100 frame with two rectangles (40×20, 30×30).
fn doc() -> (Editor, NodeId, NodeId, NodeId) {
    let mut d = Document::new(1);
    let page = d.first_page();
    let f = d.insert(page, 0, NewNode::new(NodeKind::Frame, "Row", kurbo::Size::new(300.0, 100.0))).unwrap();
    let mut add = |x: f64, w: f64, h: f64| {
        let mut n = NewNode::new(NodeKind::RoundedRectangle, "r", kurbo::Size::new(w, h));
        n.transform = kurbo::Affine::translate((x, 10.0));
        let i = d.children(f).len();
        d.insert(f, i, n).unwrap()
    };
    let a = add(10.0, 40.0, 20.0);
    let b = add(100.0, 30.0, 30.0);
    (Editor::new(d), f, a, b)
}

/// Applies the layout actions as the app does; returns the undo steps added.
fn apply(ed: &mut Editor, acts: &[Action]) -> usize {
    // Counting the history by undo/redo resets the selection: keep it.
    let sel = ed.selection().to_vec();
    let before = undo_depth(ed);
    ed.select_ids(&sel, false);
    let mut props = crate::props::Props::default();
    for a in acts {
        if let Action::LayoutEdit(e) = a {
            let e = e.clone();
            props.session(ed, e.dragging(), |ed| _ = e.apply(ed));
        }
    }
    props.end(ed);
    let sel = ed.selection().to_vec();
    let after = undo_depth(ed);
    ed.select_ids(&sel, false);
    after - before
}

/// Clicks `key`'s widget and applies what it sends.
fn click_apply(ed: &mut Editor, ctx: &egui::Context, key: &str) -> usize {
    let acts = tall_click(ed, ctx, key);
    apply(ed, &acts)
}

fn layout_of(ed: &Editor, id: NodeId) -> AutoLayout {
    ed.doc().get(id).unwrap().layout.clone().expect("auto layout")
}

#[test]
fn plus_adds_auto_layout_and_minus_removes_it() {
    let (mut ed, f, a, _) = doc();
    ed.select_ids(&[f], false);
    let ctx = ctx();
    let acts = tall_click(&ed, &ctx, "layout add");
    assert_eq!(acts, [Action::LayoutEdit(LayoutEdit::Add)]);
    assert_eq!(apply(&mut ed, &acts), 1);
    assert_eq!(layout_of(&ed, f).direction, LayoutDirection::Horizontal);
    assert!(rect_of(&ctx, "layout remove").is_none(), "drawn before the change");
    let ctx = self::ctx();
    let acts = tall_click(&ed, &ctx, "layout remove");
    assert_eq!(apply(&mut ed, &acts), 1);
    assert!(ed.doc().get(f).unwrap().layout.is_none());
    // Two layers: wrapped in a new frame.
    ed.undo();
    ed.undo();
    let b = ed.doc().children(f)[1];
    ed.select_ids(&[a, b], false);
    let ctx = self::ctx();
    let acts = tall_click(&ed, &ctx, "layout add");
    assert_eq!(apply(&mut ed, &acts), 1);
    let wrapper = ed.selection()[0];
    assert_ne!(wrapper, f);
    assert_eq!(ed.doc().get(wrapper).unwrap().children, vec![a, b]);
}

#[test]
fn direction_wrap_alignment_and_space_between_controls() {
    let (mut ed, f, a, b) = doc();
    ed.set_layout(f, Some(AutoLayout { gap: 10.0, ..Default::default() }));
    ed.select_ids(&[f], false);
    let ctx = ctx();
    assert_eq!(click_apply(&mut ed, &ctx, "layout column"), 1);
    assert_eq!(layout_of(&ed, f).direction, LayoutDirection::Vertical);
    assert!(rect_of(&ctx, "layout wrap").is_some(), "drawn for the row before the change");
    let ctx = self::ctx();
    tall_frame(&ctx, &model(&ed), vec![]);
    assert!(rect_of(&ctx, "layout wrap").is_some(), "a column wraps too");
    assert!(rect_of(&ctx, "layout baseline").is_none(), "baseline is for rows");
    // Column: rows of the grid are the main axis. Bottom-right = main end, cross end.
    assert_eq!(click_apply(&mut ed, &ctx, "layout align end end"), 1);
    let l = layout_of(&ed, f);
    assert_eq!((l.main_align, l.cross_align), (MainAlign::End, CrossAlign::End));
    // Middle row, left column: main centre, cross start.
    let ctx = self::ctx();
    assert_eq!(click_apply(&mut ed, &ctx, "layout align center start"), 1);
    let l = layout_of(&ed, f);
    assert_eq!((l.main_align, l.cross_align), (MainAlign::Center, CrossAlign::Start));
    let ctx = self::ctx();
    assert_eq!(click_apply(&mut ed, &ctx, "layout space between"), 1);
    assert_eq!(layout_of(&ed, f).main_align, MainAlign::SpaceBetween);
    // With space between a cell changes only the cross alignment.
    let ctx = self::ctx();
    click_apply(&mut ed, &ctx, "layout align start end");
    let l = layout_of(&ed, f);
    assert_eq!((l.main_align, l.cross_align), (MainAlign::SpaceBetween, CrossAlign::End));
    // Row again, then wrap.
    let ctx = self::ctx();
    click_apply(&mut ed, &ctx, "layout row");
    let ctx = self::ctx();
    assert_eq!(click_apply(&mut ed, &ctx, "layout wrap"), 1);
    assert!(layout_of(&ed, f).wrap);
    let ctx = self::ctx();
    tall_frame(&ctx, &model(&ed), vec![]);
    assert!(rect_of(&ctx, "layout cross gap").is_some(), "rows gap shown when wrapping");
    // The children followed every change (laid out in the same steps): cross end = bottom.
    assert_eq!(ed.doc().get(a).unwrap().transform.translation().y, 100.0 - 20.0);
    let _ = b;
}

#[test]
fn a_gap_drag_is_one_undo_step_and_moves_the_children_live() {
    let (mut ed, f, _, b) = doc();
    ed.set_layout(f, Some(AutoLayout::default()));
    ed.select_ids(&[f], false);
    let ctx = ctx();
    let acts = tall_drag(&ed, &ctx, "layout gap", 40.0);
    let drags = acts.iter().filter(|a| matches!(a, Action::LayoutEdit(e) if e.dragging())).count();
    assert!(drags >= 2, "{acts:?}");
    assert_eq!(apply(&mut ed, &acts), 1);
    let gap = layout_of(&ed, f).gap;
    assert!(gap > 0.0);
    assert_eq!(ed.doc().get(b).unwrap().transform.translation().x, 40.0 + gap);
    ed.undo();
    assert_eq!(layout_of(&ed, f).gap, 0.0);
}

#[test]
fn padding_is_one_value_or_four_sides() {
    let (mut ed, f, a, _) = doc();
    ed.set_layout(f, Some(AutoLayout { padding: [4.0; 4], ..Default::default() }));
    ed.select_ids(&[f], false);
    let ctx = ctx();
    let acts = tall_drag(&ed, &ctx, "layout padding", 20.0);
    assert_eq!(apply(&mut ed, &acts), 1);
    let p = layout_of(&ed, f).padding;
    assert!(p.iter().all(|v| *v == p[0]) && p[0] > 4.0, "{p:?}");
    assert_eq!(ed.doc().get(a).unwrap().transform.translation(), kurbo::Vec2::new(p[0], p[0]));
    // Each side.
    tall_click(&ed, &ctx, "layout padding sides");
    tall_frame(&ctx, &model(&ed), vec![]);
    assert!(rect_of(&ctx, "layout padding top").is_some());
    let acts = tall_drag(&ed, &ctx, "layout padding top", 20.0);
    assert_eq!(apply(&mut ed, &acts), 1);
    let q = layout_of(&ed, f).padding;
    assert!(q[1] > p[1] && (q[0], q[2], q[3]) == (p[0], p[2], p[3]), "{q:?}");
}

#[test]
fn sizing_menus_min_max_and_absolute_for_a_child() {
    let (mut ed, f, a, b) = doc();
    ed.set_layout(f, Some(AutoLayout { gap: 10.0, ..Default::default() }));
    ed.select_ids(&[a], false);
    let ctx = ctx();
    tall_frame(&ctx, &model(&ed), vec![]);
    assert!(rect_of(&ctx, "layout gap").is_none(), "a child has no frame controls");
    tall_click(&ed, &ctx, "layout w mode");
    let acts = tall_click(&ed, &ctx, "layout w mode Fill");
    assert_eq!(apply(&mut ed, &acts), 1);
    assert_eq!(ed.layout_modes(a), Some((SizeMode::Fill, SizeMode::Fixed)));
    assert_eq!(ed.doc().get(a).unwrap().size.width, 300.0 - 30.0 - 10.0);
    // A rectangle cannot hug.
    let ctx = self::ctx();
    tall_click(&ed, &ctx, "layout h mode");
    assert!(tall_click(&ed, &ctx, "layout h mode Hug").is_empty());
    // Max width: checked at the current width, then dragged down.
    let ctx = self::ctx();
    assert!(rect_of(&ctx, "layout max w").is_none());
    tall_click(&ed, &ctx, "layout limits");
    assert_eq!(click_apply(&mut ed, &ctx, "layout max w"), 1);
    assert_eq!(ed.doc().get(a).unwrap().item.max_w, Some(260.0));
    let ctx = self::ctx();
    let acts = tall_drag(&ed, &ctx, "layout max w value", -60.0);
    assert_eq!(apply(&mut ed, &acts), 1);
    let max = ed.doc().get(a).unwrap().item.max_w.unwrap();
    assert!(max < 260.0);
    assert_eq!(ed.doc().get(a).unwrap().size.width, max, "the fill is capped");
    // Absolute: b leaves the flow and stays where it is.
    ed.select_ids(&[b], false);
    let at = ed.doc().get(b).unwrap().transform;
    let ctx = self::ctx();
    assert_eq!(click_apply(&mut ed, &ctx, "layout absolute"), 1);
    assert!(ed.doc().get(b).unwrap().item.absolute);
    assert_eq!(ed.doc().get(b).unwrap().transform, at);
    // The frame itself: hug width.
    ed.select_ids(&[f], false);
    let ctx = self::ctx();
    tall_click(&ed, &ctx, "layout w mode");
    assert_eq!(click_apply(&mut ed, &ctx, "layout w mode Hug"), 1);
    assert_eq!(ed.layout_modes(f), Some((SizeMode::Hug, SizeMode::Fixed)));
}

#[test]
fn quick_actions_list_add_and_remove_auto_layout() {
    let cmds = crate::palette::commands();
    let add = cmds.iter().find(|c| c.id == "layout.add").expect("listed");
    assert_eq!((add.keys, &add.action), ("Shift+A", &Action::LayoutEdit(LayoutEdit::Add)));
    assert!(cmds.iter().any(|c| c.action == Action::LayoutEdit(LayoutEdit::Remove)));
}


// ---- wave 8 ----

#[test]
fn baseline_and_strokes_checkboxes() {
    let (mut ed, f, _, _) = doc();
    ed.set_layout(f, Some(AutoLayout::default()));
    ed.select_ids(&[f], false);
    let ctx = ctx();
    assert_eq!(click_apply(&mut ed, &ctx, "layout baseline"), 1);
    assert_eq!(layout_of(&ed, f).cross_align, CrossAlign::Baseline);
    let ctx = self::ctx();
    assert_eq!(click_apply(&mut ed, &ctx, "layout strokes"), 1);
    assert!(layout_of(&ed, f).strokes_in_layout);
    // A cell of the alignment grid turns baseline off.
    let ctx = self::ctx();
    assert_eq!(click_apply(&mut ed, &ctx, "layout align center start"), 1);
    assert_eq!(layout_of(&ed, f).cross_align, CrossAlign::Center);
}

#[test]
fn grid_direction_tracks_typed_and_a_childs_cell() {
    let (mut ed, f, a, b) = doc();
    ed.set_layout(f, Some(AutoLayout::default()));
    ed.select_ids(&[f], false);
    let ctx = ctx();
    assert_eq!(click_apply(&mut ed, &ctx, "layout grid"), 1);
    let l = layout_of(&ed, f);
    assert_eq!((l.direction, l.columns.clone()), (LayoutDirection::Grid, vec![Track::Hug; 2]), "a new grid has two hugging columns");
    // Columns typed: applied when the field lets go.
    let ctx = self::ctx();
    tall_frame(&ctx, &model(&ed), vec![]);
    assert!(rect_of(&ctx, "layout wrap").is_none() && rect_of(&ctx, "layout space between").is_none(), "grids neither wrap nor space out");
    tall_click(&ed, &ctx, "layout columns");
    let m = model(&ed);
    let key = |key, modifiers| Event::Key { key, physical_key: None, pressed: true, repeat: false, modifiers };
    tall_frame(&ctx, &m, vec![key(egui::Key::A, egui::Modifiers::COMMAND)]);
    tall_frame(&ctx, &m, vec![Event::Text("100 1fr".into())]);
    let acts = tall_frame(&ctx, &m, vec![key(egui::Key::Enter, Default::default())]);
    assert_eq!(apply(&mut ed, &acts), 1);
    assert_eq!(layout_of(&ed, f).columns, vec![Track::Fixed(100.0), Track::Fr(1.0)]);
    // 300 wide: a in the 100 column, b in the rest.
    assert_eq!(ed.doc().get(b).unwrap().transform.translation().x, 100.0);
    // b's cell: pinned where it sits, then moved to the next row.
    ed.select_ids(&[b], false);
    let ctx = self::ctx();
    tall_frame(&ctx, &model(&ed), vec![]);
    assert!(rect_of(&ctx, "layout cell row").is_none(), "placed automatically");
    assert_eq!(click_apply(&mut ed, &ctx, "layout cell auto"), 1);
    assert_eq!(ed.doc().get(b).unwrap().item.cell, Some(GridCell::at(1, 0)));
    let ctx = self::ctx();
    let acts = tall_drag(&ed, &ctx, "layout cell row", 30.0);
    assert_eq!(apply(&mut ed, &acts), 1);
    let cell = ed.doc().get(b).unwrap().item.cell.unwrap();
    assert!(cell.row >= 1 && cell.column == 1, "{cell:?}");
    assert!(ed.doc().get(b).unwrap().transform.translation().y >= ed.doc().get(a).unwrap().size.height);
    assert_eq!(super::super::layout_panel::parse_tracks("hug, 2fr 10"), Some(vec![Track::Hug, Track::Fr(2.0), Track::Fixed(10.0)]));
    assert_eq!(super::super::layout_panel::parse_tracks("1fr wide"), None);
}
