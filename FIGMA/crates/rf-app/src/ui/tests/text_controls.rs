use super::*;
use rf_model::{LineHeight, NodeProps, TextAutoResize, TextCase, TextVerticalAlign};

/// Presses `key`'s widget, drags it `dx` pixels right in two moves and releases; returns
/// every action of those frames.
fn drag_widget(ctx: &egui::Context, m: &Model, key: &str, dx: f32) -> Vec<Action> {
    let size = egui::vec2(W, H);
    frame(ctx, m, size, vec![]);
    let at = rect_of(ctx, key).unwrap_or_else(|| panic!("no widget {key}")).center();
    let press = |pressed, pos| Event::PointerButton { pos, button: PointerButton::Primary, pressed, modifiers: Default::default() };
    let mid = at + egui::vec2(dx / 2.0, 0.0);
    let end = at + egui::vec2(dx, 0.0);
    let mut acts = Vec::new();
    for events in [vec![Event::PointerMoved(at), press(true, at)], vec![Event::PointerMoved(mid)], vec![Event::PointerMoved(end)], vec![press(false, end)], vec![]] {
        acts.extend(frame(ctx, m, size, events).0.actions);
    }
    acts
}

fn text_of(ed: &Editor, t: NodeId) -> (TextProps, kurbo::Size) {
    crate::text::text_props(ed, t).unwrap()
}

/// The `TextStyle` edits among `acts`.
fn styles(acts: &[Action]) -> Vec<TextEdit> {
    acts.iter()
        .filter_map(|a| match a {
            Action::TextStyle { edit, .. } => Some(edit.clone()),
            _ => None,
        })
        .collect()
}

#[test]
fn text_layout_buttons_change_the_node_one_undo_step_each() {
    let (mut ed, t) = with_text();
    let ctx = ctx();
    let base = undo_depth(&mut ed);
    let fs = text_of(&ed, t).0.font_size as f32;
    let cases: Vec<(&str, TextEdit)> = vec![
        ("align justify", TextEdit::Align(TextAlign::Justify)),
        ("line px", TextEdit::LineHeight(LineHeight::Px((fs * 1.2).round()))),
        ("line %", TextEdit::LineHeight(LineHeight::Percent(((fs * 1.2).round() / fs * 100.0).round()))),
        ("line auto", TextEdit::LineHeight(LineHeight::Auto)),
        ("case upper", TextEdit::Case(TextCase::Upper)),
        ("case title", TextEdit::Case(TextCase::Title)),
        ("underline", TextEdit::Underline(true)),
        ("strikethrough", TextEdit::Strikethrough(true)),
        ("valign bottom", TextEdit::VerticalAlign(TextVerticalAlign::Bottom)),
        ("resize fixed", TextEdit::AutoResize(TextAutoResize::Fixed)),
        ("resize height", TextEdit::AutoResize(TextAutoResize::Height)),
        ("resize width", TextEdit::AutoResize(TextAutoResize::WidthAndHeight)),
        ("underline", TextEdit::Underline(false)),
    ];
    for (n, (key, want)) in cases.into_iter().enumerate() {
        let acts = click_widget(&ctx, &model(&ed), key);
        assert_eq!(acts, [Action::TextStyle { id: t, edit: want.clone(), dragging: false }], "{key}");
        let before = text_of(&ed, t);
        assert_eq!(apply_styles(&mut ed, &acts), 1);
        let after = text_of(&ed, t);
        assert_ne!(before.0, after.0, "{key} changed the node");
        assert_eq!(undo_depth(&mut ed), base + n + 1, "{key} is one step");
    }
    let p = text_of(&ed, t).0;
    assert_eq!((p.align, p.line_height, p.case, p.underline, p.strikethrough), (TextAlign::Justify, LineHeight::Auto, TextCase::Title, false, true));
    assert_eq!((p.vertical_align, p.auto_resize), (TextVerticalAlign::Bottom, TextAutoResize::WidthAndHeight));
    // Clicking the current choice again does nothing.
    assert!(click_widget(&ctx, &model(&ed), "align justify").is_empty());
}

#[test]
fn spacing_and_line_height_drags_are_one_step_and_refit_the_box() {
    let (mut ed, t) = with_text();
    let ctx = ctx();
    let base = undo_depth(&mut ed);
    let (_, s0) = text_of(&ed, t);
    // Letter spacing: dragging right widens the auto-width box; the whole drag is one step.
    let acts = drag_widget(&ctx, &model(&ed), "letter", 40.0);
    let edits = styles(&acts);
    assert!(edits.len() >= 2 && edits.iter().all(|e| matches!(e, TextEdit::LetterSpacing(v) if *v > 0.0)), "{acts:?}");
    apply_styles(&mut ed, &acts);
    let (p1, s1) = text_of(&ed, t);
    assert!(p1.letter_spacing > 0.0 && s1.width > s0.width, "{s0:?} -> {s1:?}");
    assert_eq!(undo_depth(&mut ed), base + 1);
    // Line height from Auto: the first drag switches to px; taller lines, taller box.
    let acts = drag_widget(&ctx, &model(&ed), "line value", 60.0);
    assert!(styles(&acts).iter().all(|e| matches!(e, TextEdit::LineHeight(LineHeight::Px(_)))), "{acts:?}");
    apply_styles(&mut ed, &acts);
    let (p2, s2) = text_of(&ed, t);
    assert!(matches!(p2.line_height, LineHeight::Px(v) if v > 30.0) && s2.height > s1.height, "{:?} {s2:?}", p2.line_height);
    assert_eq!(undo_depth(&mut ed), base + 2);
    // Paragraph spacing: only with two paragraphs does it change the height.
    let acts = drag_widget(&ctx, &model(&ed), "paragraph", 40.0);
    apply_styles(&mut ed, &acts);
    let (p3, s3) = text_of(&ed, t);
    assert!(p3.paragraph_spacing > 0.0 && s3 == s2, "one paragraph: {s2:?} -> {s3:?}");
    assert_eq!(undo_depth(&mut ed), base + 3);
    ed.undo();
    ed.undo();
    ed.undo();
    assert_eq!(text_of(&ed, t).1, s0);
}

fn with_shapes() -> (Editor, NodeId, NodeId) {
    let mut ed = Editor::new(rf_render::demo_document());
    let r = ed.add_shape(rf_editor::ShapeKind::Rectangle, kurbo::Rect::new(-600.0, -600.0, -500.0, -540.0)).unwrap();
    let s = ed.add_shape(rf_editor::ShapeKind::Star, kurbo::Rect::new(-400.0, -600.0, -300.0, -500.0)).unwrap();
    (ed, r, s)
}

/// Applies the `Paint` actions of `acts` the way the app does.
fn apply_paints(ed: &mut Editor, acts: &[Action]) {
    let mut props = crate::props::Props::default();
    for a in acts {
        if let Action::Paint { edit, dragging } = a {
            props.set_paint(ed, *edit, *dragging);
        }
    }
    props.end(ed);
}

#[test]
fn independent_corners_toggle_reveals_four_fields_and_mixed_shows() {
    let (mut ed, r, _) = with_shapes();
    let ctx = ctx();
    let base = undo_depth(&mut ed); // (undo/redo restores the last step's selection)
    ed.select_ids(&[r], false);
    frame(&ctx, &model(&ed), egui::vec2(W, H), vec![]);
    assert!(rect_of(&ctx, "corner 0").is_none(), "hidden until toggled");
    assert!(click_widget(&ctx, &model(&ed), "corners").is_empty(), "the toggle is view state only");
    frame(&ctx, &model(&ed), egui::vec2(W, H), vec![]);
    let acts = drag_widget(&ctx, &model(&ed), "corner 1", 30.0);
    assert!(acts.iter().any(|a| matches!(a, Action::Paint { edit: PaintEdit::Radii(r), .. } if r[1] > 0.0 && r[0] == 0.0)), "{acts:?}");
    apply_paints(&mut ed, &acts);
    let NodeProps::RoundedRect { radii } = ed.doc().get(r).unwrap().props else { panic!() };
    assert!(radii[1] > 0.0 && radii[0] == 0.0 && radii[2] == 0.0 && radii[3] == 0.0, "{radii:?}");
    assert_eq!(undo_depth(&mut ed), base + 1, "the drag is one step");
    let s = summarize(&ed).unwrap();
    assert_eq!((s.radius, s.radii), (Value::Mixed, Value::Same(radii)), "the uniform field reads Mixed");
}

#[test]
fn arc_fields_edit_the_ellipse() {
    let (mut ed, r, _) = with_shapes();
    let el = ed.add_shape(rf_editor::ShapeKind::Ellipse, kurbo::Rect::new(300.0, 300.0, 340.0, 340.0)).unwrap();
    let ctx = ctx();
    ed.select_ids(&[r], false);
    frame(&ctx, &model(&ed), egui::vec2(W, H), vec![]);
    assert!(rect_of(&ctx, "arc sweep").is_none(), "rectangles have no arc");
    ed.select_ids(&[el], false);
    let base = undo_depth(&mut ed);
    for (field, dx) in [("arc start", 30.0), ("arc sweep", -40.0), ("arc ratio", 40.0)] {
        let acts = drag_widget(&ctx, &model(&ed), field, dx);
        apply_paints(&mut ed, &acts);
    }
    let NodeProps::EllipseArc { start, sweep, inner_ratio } = ed.doc().get(el).unwrap().props else { panic!("{:?}", ed.doc().get(el).unwrap().props) };
    assert!(start > 0.0 && sweep < 360.0 && inner_ratio > 0.0, "{start} {sweep} {inner_ratio}");
    assert_eq!(undo_depth(&mut ed), base + 3, "one step per drag");
}

#[test]
fn star_count_and_ratio_fields_edit_the_star() {
    let (mut ed, r, star) = with_shapes();
    let ctx = ctx();
    ed.select_ids(&[r], false);
    frame(&ctx, &model(&ed), egui::vec2(W, H), vec![]);
    assert!(rect_of(&ctx, "count").is_none(), "rectangles have no count");
    let base = undo_depth(&mut ed);
    ed.select_ids(&[star], false);
    let acts = drag_widget(&ctx, &model(&ed), "count", 40.0);
    apply_paints(&mut ed, &acts);
    let acts = drag_widget(&ctx, &model(&ed), "ratio", -20.0);
    apply_paints(&mut ed, &acts);
    let NodeProps::Star { points, inner_ratio } = ed.doc().get(star).unwrap().props else { panic!() };
    assert!(points > 5 && inner_ratio < 0.5, "{points} {inner_ratio}");
    assert_eq!(undo_depth(&mut ed), base + 2, "one step per drag");
}

#[test]
fn the_colour_row_shows_for_own_colours_and_while_editing_on_the_canvas() {
    use rf_editor::TextSel;
    let (mut ed, t) = with_text();
    let ctx = ctx();
    frame(&ctx, &model(&ed), egui::vec2(W, H), vec![]);
    assert!(rect_of(&ctx, "text colour reset").is_none(), "one colour: no row");
    let red = rf_model::Color { r: 1.0, g: 0.0, b: 0.0, a: 1.0 };
    ed.begin_canvas_text(t, TextSel { anchor: 0, focus: 2, upstream: false });
    frame(&ctx, &model(&ed), egui::vec2(W, H), vec![]);
    assert!(rect_of(&ctx, "text colour").is_some(), "editing: a colour for the selection");
    ed.text_style(&rf_model::StyleEdit::Fill(Some(red)), &crate::text::fit);
    ed.commit_text_edit();
    // Not editing, part of the text red: Mixed, and a reset back to the layer's fill.
    let acts = click_widget(&ctx, &model(&ed), "text colour reset");
    assert_eq!(acts, [Action::TextStyle { id: t, edit: TextEdit::Fill(None), dragging: false }]);
    assert_eq!(apply_styles(&mut ed, &acts), 1);
    assert!(text_of(&ed, t).0.runs.is_empty());
}
