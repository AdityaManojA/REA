//! Settle stage 2: shared styles (wave 4, part 2).
//!
//! 1. A node an edit touched whose own values no longer match the style a reference points to
//!    was edited by hand: that reference is dropped (`Op::SetStyleRefs`). Matching is state
//!    based, so the style commands (which write the style's value) never detach, and an edit of
//!    some of a text's runs, which leaves the node's own values alone, does not detach the text
//!    style. New nodes (`Insert`, paste) are not checked.
//! 2. A style an edit changed (`Op::SetDocData`) is written into every node that uses it, on
//!    every page (`Op::SetNode`); a text whose box follows its content is re-measured.

use std::collections::BTreeSet;

use rf_model::{Document, NodeId, StyleId};

use crate::styles::{all_ids, matches, write};
use crate::variables::style_value_for;
use crate::{set_node, Op, StyleSlot, TextMeasure};

pub(super) fn apply(doc: &mut Document, measure: Option<&TextMeasure>, ops: &[Op]) -> Vec<Op> {
    let mut out = detach_edited(doc, ops);
    out.extend(write_through(doc, measure, ops));
    out
}

/// The node an op changed, when it is an op that can change a styled property.
fn touched(op: &Op) -> Option<NodeId> {
    match op {
        Op::SetPaint { node, .. } | Op::SetText { node, .. } | Op::SetProps { node, .. } | Op::SetEffects { node, .. } | Op::SetGrid { node, .. } => Some(*node),
        Op::SetNode { new, .. } => Some(new.id),
        _ => None,
    }
}

fn detach_edited(doc: &mut Document, ops: &[Op]) -> Vec<Op> {
    let mut ids: Vec<NodeId> = Vec::new();
    for id in ops.iter().filter_map(touched) {
        if !ids.contains(&id) {
            ids.push(id);
        }
    }
    let mut out = Vec::new();
    for id in ids {
        let Some(n) = doc.get(id).filter(|n| !n.style_refs.is_empty()) else { continue };
        let old = n.style_refs;
        let mut new = old;
        for slot in StyleSlot::ALL {
            let edited = slot.get(&old).and_then(|s| doc.data().style(s)).is_some_and(|s| !matches(n, slot, &style_value_for(doc, id, s)));
            if edited {
                slot.set(&mut new, None);
            }
        }
        if new != old {
            if let Some(n) = doc.get_mut(id) {
                n.style_refs = new;
            }
            out.push(Op::SetStyleRefs { node: id, old, new });
        }
    }
    out
}

fn write_through(doc: &mut Document, measure: Option<&TextMeasure>, ops: &[Op]) -> Vec<Op> {
    let mut changed: BTreeSet<StyleId> = BTreeSet::new();
    for op in ops {
        if let Op::SetDocData { old, new } = op {
            changed.extend(new.styles.iter().filter(|(id, s)| old.styles.get(id).is_none_or(|o| o.value != s.value)).map(|(id, _)| *id));
        }
    }
    if changed.is_empty() {
        return Vec::new();
    }
    let mut out = Vec::new();
    for id in all_ids(doc) {
        let Some(old) = doc.get(id).filter(|n| n.style_refs.iter().any(|(s, _)| changed.contains(&s))) else { continue };
        let mut new = old.clone();
        for slot in StyleSlot::ALL {
            // A node that already has the value (the style was just made from it) keeps its runs.
            let style = slot.get(&old.style_refs).filter(|s| changed.contains(s)).and_then(|s| doc.data().style(s));
            if let Some(s) = style.filter(|s| !matches(old, slot, &s.value)) {
                write(&mut new, slot, &s.value, measure);
            }
        }
        if new != *old {
            let old = Box::new(old.clone());
            set_node(doc, &new);
            out.push(Op::SetNode { old, new: Box::new(new) });
        }
    }
    out
}
