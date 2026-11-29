use super::*;
use crate::effects::{EffectEdit, ItemEdit};
use rf_model::{Effect, EffectKind};

fn effects(ed: &Editor, id: NodeId) -> Vec<Effect> {
    ed.doc().get(id).unwrap().effects.clone()
}

#[test]
fn effects_section_adds_edits_and_removes() {
    let (mut ed, id) = with_rect();
    let ctx = ctx();
    // + opens the menu of the four kinds.
    tall_click(&ed, &ctx, "effect add");
    for k in EffectKind::ALL {
        assert!(rect_of(&ctx, &format!("effect add {}", k.name())).is_some(), "{k:?} in the menu");
    }
    let acts = tall_click(&ed, &ctx, "effect add Drop shadow");
    assert_eq!(acts, [Action::Paint { edit: PaintEdit::Effects(EffectEdit::Add(EffectKind::DropShadow)), dragging: false }]);
    assert_eq!(apply_paint(&mut ed, &acts), 1);
    assert_eq!(effects(&ed, id), [Effect::new(EffectKind::DropShadow)]);
    // A drag on the blur is one undo step.
    let acts = tall_drag(&ed, &ctx, "effect 0 blur", 40.0);
    assert!(acts.len() > 2, "{acts:?}");
    assert_eq!(apply_paint(&mut ed, &acts), 1);
    assert!(effects(&ed, id)[0].blur() > 4.0);
    for key in ["effect 0 x", "effect 0 y", "effect 0 spread"] {
        let acts = tall_drag(&ed, &ctx, key, 20.0);
        assert_eq!(apply_paint(&mut ed, &acts), 1, "{key}");
    }
    let (_, offset, spread) = effects(&ed, id)[0].shadow().unwrap();
    assert!(offset.x > 0.0 && offset.y > 4.0 && spread > 0.0, "{offset:?} {spread}");
    // Show behind, then hide.
    let acts = tall_click(&ed, &ctx, "effect 0 show behind");
    assert_eq!(acts, [Action::Paint { edit: PaintEdit::Effects(EffectEdit::Item(0, ItemEdit::ShowBehind(true))), dragging: false }]);
    apply_paint(&mut ed, &acts);
    let acts = tall_click(&ed, &ctx, "effect 0 eye");
    apply_paint(&mut ed, &acts);
    assert!(matches!(effects(&ed, id)[0], Effect::DropShadow { show_behind: true, visible: false, .. }));
    // A background blur says it is not drawn yet; blurs have no shadow fields.
    tall_click(&ed, &ctx, "effect add");
    let acts = tall_click(&ed, &ctx, "effect add Background blur");
    apply_paint(&mut ed, &acts);
    tall_frame(&ctx, &model(&ed), vec![]);
    assert!(rect_of(&ctx, "effect 1 not drawn").is_some());
    assert!(rect_of(&ctx, "effect 1 x").is_none() && rect_of(&ctx, "effect 1 blur").is_some());
    // Remove.
    let acts = tall_click(&ed, &ctx, "effect 0 remove");
    assert_eq!(apply_paint(&mut ed, &acts), 1);
    assert_eq!(effects(&ed, id).iter().map(Effect::kind).collect::<Vec<_>>(), [EffectKind::BackgroundBlur]);
}
