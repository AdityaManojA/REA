use super::*;
use crate::appearance::ItemEdit;

#[test]
fn stroke_option_controls_edit_the_stroke() {
    let (mut ed, id) = with_rect();
    let ctx = ctx();
    let acts = tall_click(&ed, &ctx, "stroke add");
    assert_eq!(apply_paint(&mut ed, &acts), 1);
    // Align.
    let acts = tall_click(&ed, &ctx, "stroke 0 align Outside");
    assert_eq!(acts, [Action::Paint { edit: PaintEdit::Appearance(AppearanceEdit::Item(ListKind::Stroke, 0, ItemEdit::Align(rf_model::StrokeAlign::Outside))), dragging: false }]);
    assert_eq!(apply_paint(&mut ed, &acts), 1);
    // Join: Miter shows the miter limit field.
    tall_click(&ed, &ctx, "stroke 0 join");
    let acts = tall_click(&ed, &ctx, "stroke 0 join Miter");
    assert_eq!(apply_paint(&mut ed, &acts), 1);
    tall_frame(&ctx, &model(&ed), vec![]);
    assert!(rect_of(&ctx, "stroke 0 miter").is_some());
    // Dashed toggle, then a drag on the gap field is one step.
    let acts = tall_click(&ed, &ctx, "stroke 0 dashed");
    assert_eq!(apply_paint(&mut ed, &acts), 1);
    assert_eq!(ed.doc().get(id).unwrap().strokes[0].dashes, [4.0, 4.0]);
    let acts = tall_drag(&ed, &ctx, "stroke 0 gap", 30.0);
    assert_eq!(apply_paint(&mut ed, &acts), 1);
    assert!(ed.doc().get(id).unwrap().strokes[0].dashes[1] > 4.0);
    // Per side for a square-cornered rectangle only; arrowheads only for open paths.
    ed.set_corner_radius(4.0);
    tall_frame(&ctx, &model(&ed), vec![]);
    assert!(rect_of(&ctx, "stroke 0 per side").is_none(), "rounded corners");
    ed.set_corner_radius(0.0);
    let acts = tall_click(&ed, &ctx, "stroke 0 per side");
    assert_eq!(apply_paint(&mut ed, &acts), 1);
    assert!(ed.doc().get(id).unwrap().strokes[0].sides.is_some());
    assert!(rect_of(&ctx, "stroke 0 start").is_none());
    let s = &ed.doc().get(id).unwrap().strokes[0];
    assert_eq!((s.align, s.join), (rf_model::StrokeAlign::Outside, rf_model::StrokeJoin::Miter));
}

#[test]
fn dash_pattern_text_applies_when_the_field_lets_go() {
    let (mut ed, id) = with_rect();
    let ctx = ctx();
    for key in ["stroke add", "stroke 0 dashed"] {
        let acts = tall_click(&ed, &ctx, key);
        apply_paint(&mut ed, &acts);
    }
    tall_click(&ed, &ctx, "stroke 0 pattern");
    let m = model(&ed);
    let keys = |key| [Event::Key { key, physical_key: None, pressed: true, repeat: false, modifiers: Default::default() }];
    tall_frame(&ctx, &m, vec![Event::Key { key: egui::Key::A, physical_key: None, pressed: true, repeat: false, modifiers: egui::Modifiers::COMMAND }]);
    tall_frame(&ctx, &m, vec![Event::Text("8, 4, 2, 4".into())]);
    let acts = tall_frame(&ctx, &m, keys(egui::Key::Enter).to_vec());
    assert_eq!(apply_paint(&mut ed, &acts), 1);
    assert_eq!(ed.doc().get(id).unwrap().strokes[0].dashes, [8.0, 4.0, 2.0, 4.0]);
}
