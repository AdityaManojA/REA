//! Editing the effects (shadows, blurs) of the selected nodes.

use rf_model::{valid_effects, Document, Effect, NodeId};
use rf_scene::is_page_or_root;

use crate::{Editor, Op};

pub(crate) fn set(doc: &mut Document, id: NodeId, effects: &[Effect]) {
    if let Some(n) = doc.get_mut(id) {
        n.effects = effects.to_vec();
    } else {
        debug_assert!(false, "history refers to a missing node");
    }
}

impl Editor {
    /// Sets each selected node's effects to `f(its effects)`, so a multi-selection can change
    /// one effect or value and keep the rest per node. A result that is not valid (more than
    /// `MAX_EFFECTS`, a value out of range) leaves that node unchanged. Folds into an open
    /// property-edit session (`begin_paint_edit`) like the paint commands: a drag is one step.
    pub fn edit_effects(&mut self, f: impl Fn(&[Effect]) -> Vec<Effect>) {
        if self.busy() {
            return;
        }
        let mut ops = Vec::new();
        for id in self.selection.clone() {
            if is_page_or_root(&self.doc, id) {
                continue;
            }
            let Some(n) = self.doc.get(id) else { continue };
            let new = f(&n.effects);
            if new != n.effects && valid_effects(&new) {
                let old = std::mem::replace(&mut self.doc.get_mut(id).expect("read above").effects, new.clone());
                ops.push(Op::SetEffects { node: id, old, new });
            }
        }
        self.commit_property(ops);
    }

    /// Replaces every selected node's effects (an empty list removes them).
    pub fn set_effects(&mut self, effects: Vec<Effect>) {
        self.edit_effects(|_| effects.clone());
    }
}

#[cfg(test)]
mod tests {
    use kurbo::{Rect, Vec2};
    use rf_model::{Document, EffectKind, MAX_EFFECTS};

    use super::*;
    use crate::ShapeKind;

    fn editor_with_rect() -> (Editor, NodeId) {
        let mut ed = Editor::new(Document::new(1));
        let id = ed.add_shape(ShapeKind::Rectangle, Rect::new(0.0, 0.0, 50.0, 50.0)).unwrap();
        ed.select_ids(&[id], false);
        (ed, id)
    }

    fn effects(ed: &Editor, id: NodeId) -> Vec<Effect> {
        ed.doc().get(id).unwrap().effects.clone()
    }

    #[test]
    fn add_edit_and_undo_are_single_steps() {
        let (mut ed, id) = editor_with_rect();
        ed.edit_effects(|e| [e, &[Effect::new(EffectKind::DropShadow)]].concat());
        assert_eq!(effects(&ed, id), [Effect::new(EffectKind::DropShadow)]);
        assert!(ed.undo());
        assert!(effects(&ed, id).is_empty());
        assert!(ed.redo());
        assert_eq!(effects(&ed, id).len(), 1);
    }

    #[test]
    fn a_drag_session_is_one_undo_step() {
        let (mut ed, id) = editor_with_rect();
        ed.set_effects(vec![Effect::new(EffectKind::DropShadow)]);
        ed.begin_paint_edit();
        for blur in [5.0, 9.0, 12.0] {
            ed.edit_effects(|e| {
                e.iter()
                    .map(|e| match *e {
                        Effect::DropShadow { color, offset, spread, visible, show_behind, .. } => {
                            Effect::DropShadow { color, offset, blur, spread, visible, show_behind }
                        }
                        other => other,
                    })
                    .collect()
            });
        }
        ed.end_paint_edit();
        assert_eq!(effects(&ed, id)[0].blur(), 12.0);
        assert!(ed.undo());
        assert_eq!(effects(&ed, id)[0].blur(), 4.0, "the whole drag undone at once");
        assert!(ed.undo());
        assert!(effects(&ed, id).is_empty());
    }

    #[test]
    fn invalid_results_are_refused() {
        let (mut ed, id) = editor_with_rect();
        ed.set_effects(vec![Effect::new(EffectKind::LayerBlur); MAX_EFFECTS + 1]);
        assert!(effects(&ed, id).is_empty());
        let bad = Effect::DropShadow {
            color: rf_model::Color { r: 0.0, g: 0.0, b: 0.0, a: 1.0 },
            offset: Vec2::new(0.0, f64::NAN),
            blur: 1.0,
            spread: 0.0,
            visible: true,
            show_behind: false,
        };
        ed.set_effects(vec![bad]);
        assert!(effects(&ed, id).is_empty());
        ed.set_effects(vec![Effect::LayerBlur { radius: 300.0, visible: true }]);
        assert!(effects(&ed, id).is_empty());
        assert!(!ed.can_undo() || ed.undo_label().is_none() && effects(&ed, id).is_empty());
    }

    #[test]
    fn effects_survive_duplicate() {
        let (mut ed, id) = editor_with_rect();
        ed.set_effects(vec![Effect::new(EffectKind::InnerShadow)]);
        ed.duplicate_selection();
        let copy = ed.selection()[0];
        assert_ne!(copy, id);
        assert_eq!(effects(&ed, copy), [Effect::new(EffectKind::InnerShadow)]);
    }
}
