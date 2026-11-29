//! The selection's effects (shadows, blurs) as the properties panel shows them, and the
//! edits the panel makes to them. Edits run through `Props::set_paint` (as
//! `PaintEdit::Effects`), so a drag on a value or in the colour picker is one undo step.

use rf_editor::Editor;
use rf_model::{Color, Effect, EffectKind, MAX_EFFECTS, MAX_EFFECT_BLUR, MAX_EFFECT_OFFSET, MAX_EFFECT_SPREAD};

use crate::props::{common, Value};

/// One effect row, its values across the selection (`None` where the kind has no such value).
#[derive(Debug, Clone, PartialEq)]
pub struct Row {
    pub kind: Value<EffectKind>,
    pub visible: Value<bool>,
    pub color: Value<Color>,
    pub x: Value<f64>,
    pub y: Value<f64>,
    /// A shadow's blur or a blur's radius.
    pub blur: Value<f64>,
    pub spread: Value<f64>,
    pub show_behind: Value<bool>,
}

/// The effect lists across the selection.
#[derive(Debug, Clone, PartialEq)]
pub enum Effects {
    /// The selected nodes have different numbers of effects: "+" replaces them all with one.
    Mixed,
    /// In list order (drawn first to last).
    Items(Vec<Row>),
}

impl Effects {
    pub fn len(&self) -> usize {
        match self {
            Effects::Mixed => 0,
            Effects::Items(v) => v.len(),
        }
    }
}

/// A change to one effect, applied to that effect of every selected node.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum ItemEdit {
    Visible(bool),
    Color(Color),
    /// Offset, clamped to ±`MAX_EFFECT_OFFSET`.
    X(f64),
    Y(f64),
    /// Clamped to 0..=`MAX_EFFECT_BLUR`.
    Blur(f64),
    /// Clamped to ±`MAX_EFFECT_SPREAD`.
    Spread(f64),
    ShowBehind(bool),
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum EffectEdit {
    /// At the end of each node's list (up to `MAX_EFFECTS`); a `Mixed` list is replaced by it.
    Add(EffectKind),
    Remove(usize),
    Item(usize, ItemEdit),
}

/// `None` when nothing is selected.
pub fn summarize(ed: &Editor) -> Option<Effects> {
    let doc = ed.doc();
    let lists: Vec<&[Effect]> = ed
        .selection()
        .iter()
        .filter(|id| !rf_scene::is_page_or_root(doc, **id))
        .filter_map(|id| doc.get(*id))
        .map(|n| n.effects.as_slice())
        .collect();
    let n = lists.first()?.len();
    if lists.iter().any(|l| l.len() != n) {
        return Some(Effects::Mixed);
    }
    let rows = (0..n)
        .map(|i| {
            let all = || lists.iter().map(move |l| l[i]);
            let shadows = || all().filter_map(|e| e.shadow());
            Row {
                kind: common(all().map(|e| e.kind())),
                visible: common(all().map(|e| e.visible())),
                color: common(shadows().map(|s| s.0)),
                x: common(shadows().map(|s| s.1.x)),
                y: common(shadows().map(|s| s.1.y)),
                blur: common(all().map(|e| e.blur())),
                spread: common(shadows().map(|s| s.2)),
                show_behind: common(all().filter_map(|e| match e {
                    Effect::DropShadow { show_behind, .. } => Some(show_behind),
                    _ => None,
                })),
            }
        })
        .collect();
    Some(Effects::Items(rows))
}

fn clamp(v: f64, max: f64) -> Option<f64> {
    v.is_finite().then(|| v.clamp(-max, max))
}

/// `e` with `edit` applied (unchanged when it does not apply or its value is not finite).
fn edit_effect(e: Effect, edit: ItemEdit) -> Effect {
    if let ItemEdit::Visible(v) = edit {
        return e.with_visible(v);
    }
    let mut e = e;
    match (&mut e, edit) {
        (Effect::DropShadow { color, .. } | Effect::InnerShadow { color, .. }, ItemEdit::Color(c)) => *color = c,
        (Effect::DropShadow { offset, .. } | Effect::InnerShadow { offset, .. }, ItemEdit::X(v)) => {
            offset.x = clamp(v, MAX_EFFECT_OFFSET).unwrap_or(offset.x);
        }
        (Effect::DropShadow { offset, .. } | Effect::InnerShadow { offset, .. }, ItemEdit::Y(v)) => {
            offset.y = clamp(v, MAX_EFFECT_OFFSET).unwrap_or(offset.y);
        }
        (Effect::DropShadow { blur, .. } | Effect::InnerShadow { blur, .. }, ItemEdit::Blur(v))
        | (Effect::LayerBlur { radius: blur, .. } | Effect::BackgroundBlur { radius: blur, .. }, ItemEdit::Blur(v)) => {
            if v.is_finite() {
                *blur = v.clamp(0.0, MAX_EFFECT_BLUR);
            }
        }
        (Effect::DropShadow { spread, .. } | Effect::InnerShadow { spread, .. }, ItemEdit::Spread(v)) => {
            *spread = clamp(v, MAX_EFFECT_SPREAD).unwrap_or(*spread);
        }
        (Effect::DropShadow { show_behind, .. }, ItemEdit::ShowBehind(v)) => *show_behind = v,
        _ => {}
    }
    e
}

/// Applies `edit` to every selected node (one editor command).
pub fn apply(ed: &mut Editor, edit: EffectEdit) {
    match edit {
        EffectEdit::Add(kind) if summarize(ed) == Some(Effects::Mixed) => ed.set_effects(vec![Effect::new(kind)]),
        EffectEdit::Add(kind) => ed.edit_effects(|l| {
            let mut l = l.to_vec();
            if l.len() < MAX_EFFECTS {
                l.push(Effect::new(kind));
            }
            l
        }),
        EffectEdit::Remove(i) => ed.edit_effects(|l| l.iter().enumerate().filter(|(j, _)| *j != i).map(|(_, e)| *e).collect()),
        EffectEdit::Item(i, e) => ed.edit_effects(|l| l.iter().enumerate().map(|(j, x)| if j == i { edit_effect(*x, e) } else { *x }).collect()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::props::{PaintEdit, Props};
    use kurbo::Size;
    use rf_model::{Document, NewNode, NodeId, NodeKind};

    fn setup() -> (Editor, NodeId, NodeId) {
        let mut doc = Document::new(1);
        let page = doc.first_page();
        let a = doc.insert(page, 0, NewNode::new(NodeKind::Ellipse, "a", Size::new(10.0, 10.0))).unwrap();
        let b = doc.insert(page, 1, NewNode::new(NodeKind::RoundedRectangle, "b", Size::new(10.0, 10.0))).unwrap();
        let mut ed = Editor::new(doc);
        ed.select_ids(&[a, b], false);
        (ed, a, b)
    }

    fn run(ed: &mut Editor, p: &mut Props, e: EffectEdit, dragging: bool) {
        p.set_paint(ed, PaintEdit::Effects(e), dragging);
    }

    fn depth(ed: &mut Editor) -> usize {
        let sel = ed.selection().to_vec();
        let mut n = 0;
        while ed.undo() {
            n += 1;
        }
        for _ in 0..n {
            ed.redo();
        }
        ed.select_ids(&sel, false);
        n
    }

    #[test]
    fn add_edit_remove_across_a_selection() {
        let (mut ed, a, b) = setup();
        let mut p = Props::default();
        run(&mut ed, &mut p, EffectEdit::Add(EffectKind::DropShadow), false);
        assert_eq!(depth(&mut ed), 1);
        let Some(Effects::Items(rows)) = summarize(&ed) else { panic!() };
        assert_eq!((rows[0].kind, rows[0].x, rows[0].y), (Value::Same(EffectKind::DropShadow), Value::Same(0.0), Value::Same(4.0)));
        // One node gets another blur: the lists differ in length.
        ed.select_ids(&[a], false);
        run(&mut ed, &mut p, EffectEdit::Add(EffectKind::LayerBlur), false);
        ed.select_ids(&[a, b], false);
        assert_eq!(summarize(&ed), Some(Effects::Mixed));
        run(&mut ed, &mut p, EffectEdit::Add(EffectKind::InnerShadow), false);
        assert_eq!(ed.doc().get(a).unwrap().effects, [Effect::new(EffectKind::InnerShadow)], "+ on Mixed replaces");
        // A value edit on one node shows as Mixed for that value only.
        ed.select_ids(&[b], false);
        run(&mut ed, &mut p, EffectEdit::Item(0, ItemEdit::Spread(3.0)), false);
        ed.select_ids(&[a, b], false);
        let Some(Effects::Items(rows)) = summarize(&ed) else { panic!() };
        assert_eq!((rows[0].spread, rows[0].blur, rows[0].show_behind), (Value::Mixed, Value::Same(4.0), Value::None));
        run(&mut ed, &mut p, EffectEdit::Remove(0), false);
        assert!(ed.doc().get(a).unwrap().effects.is_empty() && ed.doc().get(b).unwrap().effects.is_empty());
    }

    #[test]
    fn a_drag_is_one_step_and_values_are_clamped() {
        let (mut ed, a, _) = setup();
        let mut p = Props::default();
        run(&mut ed, &mut p, EffectEdit::Add(EffectKind::DropShadow), false);
        let before = depth(&mut ed);
        for v in [10.0, 100.0, 400.0] {
            run(&mut ed, &mut p, EffectEdit::Item(0, ItemEdit::Blur(v)), true);
        }
        run(&mut ed, &mut p, EffectEdit::Item(0, ItemEdit::Blur(500.0)), false);
        assert_eq!(depth(&mut ed), before + 1);
        assert_eq!(ed.doc().get(a).unwrap().effects[0].blur(), MAX_EFFECT_BLUR);
        for (edit, check) in [
            (ItemEdit::X(-1e9), (|e: &Effect| e.shadow().unwrap().1.x == -MAX_EFFECT_OFFSET) as fn(&Effect) -> bool),
            (ItemEdit::Spread(f64::NAN), |e: &Effect| e.shadow().unwrap().2 == 0.0),
            (ItemEdit::ShowBehind(true), |e: &Effect| matches!(e, Effect::DropShadow { show_behind: true, .. })),
            (ItemEdit::Visible(false), |e: &Effect| !e.visible()),
        ] {
            run(&mut ed, &mut p, EffectEdit::Item(0, edit), false);
            assert!(check(&ed.doc().get(a).unwrap().effects[0]), "{edit:?}");
        }
        // Blur kinds ignore shadow-only values.
        ed.set_effects(vec![Effect::new(EffectKind::LayerBlur)]);
        run(&mut ed, &mut p, EffectEdit::Item(0, ItemEdit::X(5.0)), false);
        assert_eq!(ed.doc().get(a).unwrap().effects, [Effect::new(EffectKind::LayerBlur)]);
    }

    #[test]
    fn add_stops_at_the_cap() {
        let (mut ed, a, _) = setup();
        ed.select_ids(&[a], false);
        for _ in 0..MAX_EFFECTS + 2 {
            apply(&mut ed, EffectEdit::Add(EffectKind::LayerBlur));
        }
        assert_eq!(ed.doc().get(a).unwrap().effects.len(), MAX_EFFECTS);
    }
}
