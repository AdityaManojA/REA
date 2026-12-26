//! Settle stage 3: variable resolve (wave 4, part 4).
//!
//! Writes each bound variable's value, for the node's mode, into the bound field (a binding
//! wins over a style or a manual edit for its field). Which nodes: those the step's ops
//! touched, every node with a binding when the variable collections changed, the whole
//! subtree of a node whose modes changed, and pasted, duplicated or reparented subtrees
//! (their `Insert`). A node already holding the resolved values adds nothing. Text whose box
//! follows its content is re-measured with the installed measurer, keeping bound sizes.

use std::collections::BTreeSet;

use rf_model::{
    BindField, Color, Document, Node, NodeId, NodeProps, PaddingSide, Paint, TextAutoResize, VarValue, MAX_FONT_SIZE, MAX_LAYOUT_LENGTH,
    MAX_STROKE_LENGTH, MAX_TEXT_CHARS, MIN_FONT_SIZE,
};

use crate::styles::{matches, write as write_style};
use crate::variables::{node_ids, resolve_for, style_value_for};
use crate::{structure, Op, StyleSlot, TextMeasure};

/// Sizes written from a variable are limited to this many units.
const MAX_SIZE: f64 = 1_000_000.0;

pub(super) fn resolve(doc: &mut Document, measure: Option<&TextMeasure>, ops: &[Op]) -> Vec<Op> {
    if doc.data().variables.is_empty() && ops.iter().all(|op| !matches!(op, Op::SetDocData { .. })) {
        return Vec::new();
    }
    let todo = touched(doc, ops);
    let mut out = Vec::new();
    for id in todo {
        let Some(new) = resolved(doc, id, measure) else { continue };
        let old = doc.get(id).expect("resolved a live node").clone();
        let op = Op::SetNode { old: Box::new(old), new: Box::new(new) };
        op.apply(doc);
        out.push(op);
    }
    out
}

/// The nodes to re-resolve, in id order.
fn touched(doc: &Document, ops: &[Op]) -> BTreeSet<NodeId> {
    let mut todo = BTreeSet::new();
    let (mut vars, mut styles) = (false, false);
    for op in ops {
        if let Some(node) = op.node() {
            todo.insert(node);
        }
        match op {
            Op::SetNode { old, new } => {
                if old.var_modes != new.var_modes {
                    let mut stack = vec![new.id];
                    while let Some(id) = stack.pop() {
                        todo.insert(id);
                        stack.extend(doc.children(id));
                    }
                }
            }
            Op::Insert { nodes, .. } => todo.extend(nodes.iter().map(|n| n.id)),
            Op::SetDocData { old, new } => {
                vars |= old.variables != new.variables;
                styles |= old.styles != new.styles;
            }
            _ => {}
        }
    }
    if vars || styles {
        // Bound values change only with the variables, and with styles whose values are bound;
        // a node a style was written into is in `ops` already.
        let bound_style = |n: &Node| n.style_refs.iter().any(|(s, _)| doc.data().style(s).is_some_and(|s| !s.bindings.is_empty()));
        let redo = |n: &Node| (vars && !n.bindings.is_empty()) || bound_style(n);
        todo.extend(node_ids(doc).into_iter().filter(|id| doc.get(*id).is_some_and(redo)));
    }
    todo
}

/// The node with its bound values written in (those of its styles' bound colours first), `None`
/// when it has nothing bound or already holds the values.
fn resolved(doc: &Document, id: NodeId, measure: Option<&TextMeasure>) -> Option<Node> {
    let node = doc.get(id).filter(|n| !n.bindings.is_empty() || !n.style_refs.is_empty())?;
    let mut new = node.clone();
    for slot in [StyleSlot::Fill, StyleSlot::Stroke, StyleSlot::Effect] {
        let Some(style) = slot.get(&node.style_refs).and_then(|s| doc.data().style(s)).filter(|s| !s.bindings.is_empty()) else { continue };
        let value = style_value_for(doc, id, style);
        if !matches(&new, slot, &value) {
            write_style(&mut new, slot, &value, None);
        }
    }
    for (field, var) in &node.bindings {
        let Some(value) = resolve_for(doc, id, *var) else { continue };
        write(&mut new, *field, value);
    }
    if new == *node {
        return None;
    }
    if new.props != node.props || new.size != node.size {
        fit_text(&mut new, measure);
    }
    Some(new)
}

fn write(n: &mut Node, field: BindField, value: &VarValue) {
    let num = |v: &VarValue| match v {
        VarValue::Number(x) if x.is_finite() => Some(*x),
        _ => None,
    };
    match (field, value) {
        (BindField::Fill(i), VarValue::Color(c)) => n.fills.get_mut(i).into_iter().for_each(|p| set_solid(p, *c)),
        (BindField::Stroke(i), VarValue::Color(c)) => n.strokes.get_mut(i).into_iter().for_each(|s| set_solid(&mut s.paint, *c)),
        (BindField::TextContent, VarValue::String(s)) => {
            if let NodeProps::Text(p) = &mut n.props {
                if s.chars().count() <= MAX_TEXT_CHARS && p.content != *s {
                    p.set_content(s.clone());
                }
            }
        }
        (BindField::Visible, VarValue::Boolean(b)) => n.visible = *b,
        (BindField::Width, v) => n.size.width = num(v).map_or(n.size.width, |x| x.clamp(0.0, MAX_SIZE)),
        (BindField::Height, v) => n.size.height = num(v).map_or(n.size.height, |x| x.clamp(0.0, MAX_SIZE)),
        (BindField::Opacity, v) => n.opacity = num(v).map_or(n.opacity, |x| x.clamp(0.0, 1.0) as f32),
        (BindField::StrokeWidth, v) => {
            if let Some(x) = num(v) {
                n.strokes.iter_mut().for_each(|s| s.width = x.clamp(0.0, MAX_STROKE_LENGTH));
            }
        }
        (BindField::FontSize, v) => {
            if let (NodeProps::Text(p), Some(x)) = (&mut n.props, num(v)) {
                p.font_size = x.clamp(MIN_FONT_SIZE, MAX_FONT_SIZE);
            }
        }
        (BindField::CornerRadius, v) => {
            if let (true, Some(x)) = (structure::has_corners(n), num(v)) {
                let max = (n.size.width.min(n.size.height) / 2.0).max(0.0);
                n.props = NodeProps::RoundedRect { radii: [x.clamp(0.0, max); 4] };
            }
        }
        (BindField::Gap, v) => {
            if let (Some(l), Some(x)) = (&mut n.layout, num(v)) {
                l.gap = x.clamp(0.0, MAX_LAYOUT_LENGTH);
            }
        }
        (BindField::Padding(side), v) => {
            if let (Some(l), Some(x)) = (&mut n.layout, num(v)) {
                let i = match side {
                    PaddingSide::Left => 0,
                    PaddingSide::Top => 1,
                    PaddingSide::Right => 2,
                    PaddingSide::Bottom => 3,
                };
                l.padding[i] = x.clamp(0.0, MAX_LAYOUT_LENGTH);
            }
        }
        // A value of the wrong type for the field (the editor refuses these): left alone.
        _ => {}
    }
}

/// Replaces the colour of a solid paint (keeping a `Styled` wrapper); other paints stay.
fn set_solid(p: &mut Paint, c: Color) {
    match p {
        Paint::Solid(x) => *x = c,
        Paint::Styled { paint, .. } => set_solid(paint, c),
        _ => {}
    }
}

/// Re-measures a text node whose box follows its content, keeping bound width and height.
fn fit_text(n: &mut Node, measure: Option<&TextMeasure>) {
    let (Some(measure), NodeProps::Text(p)) = (measure, &n.props) else { return };
    let (w_bound, h_bound) = (n.bindings.contains_key(&BindField::Width), n.bindings.contains_key(&BindField::Height));
    match p.auto_resize {
        TextAutoResize::WidthAndHeight => {
            let s = measure(p, None);
            if !w_bound {
                n.size.width = s.width;
            }
            if !h_bound {
                n.size.height = s.height;
            }
        }
        TextAutoResize::Height if !h_bound => n.size.height = measure(p, Some(n.size.width)).height,
        _ => {}
    }
}
