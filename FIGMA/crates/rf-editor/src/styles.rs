//! Shared styles (wave 4, part 2): the editor commands and the helpers the settle stage
//! (`settle/styles.rs`) shares with them.
//!
//! A style is applied by writing its value into the node's own fields and remembering the link
//! in `Node::style_refs`; an edit of the style (`update_style`) is one `Op::SetDocData` and the
//! settle stage then writes the new value into every node that uses it, on every page, in the
//! same undo step. `create_style` also links the node it was made from.

use std::fmt;

use rf_model::{
    DocData, Document, Node, NodeId, NodeProps, Stroke, Style, StyleEdit, StyleId, StyleKind, StyleRefs, StyleValue,
    TextProps, TextStyleValue, MAX_STYLES, MAX_STYLE_NAME_CHARS,
};
use rf_scene::is_page_or_root;

use crate::{Editor, Op, TextMeasure};

/// Which property of a node a style is linked to. Fill and stroke both take paint styles.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum StyleSlot {
    Fill,
    Stroke,
    Text,
    Effect,
    /// A frame's layout grids.
    Grid,
}

impl StyleSlot {
    pub const ALL: [StyleSlot; 5] = [StyleSlot::Fill, StyleSlot::Stroke, StyleSlot::Text, StyleSlot::Effect, StyleSlot::Grid];

    /// The kind of style this slot takes.
    pub fn kind(self) -> StyleKind {
        match self {
            StyleSlot::Fill | StyleSlot::Stroke => StyleKind::Paint,
            StyleSlot::Text => StyleKind::Text,
            StyleSlot::Effect => StyleKind::Effect,
            StyleSlot::Grid => StyleKind::Grid,
        }
    }

    /// Lower case name ("fill", "stroke", "text", "effect", "grid").
    pub fn name(self) -> &'static str {
        match self {
            StyleSlot::Fill => "fill",
            StyleSlot::Stroke => "stroke",
            StyleSlot::Text => "text",
            StyleSlot::Effect => "effect",
            StyleSlot::Grid => "grid",
        }
    }

    /// The reference this slot holds on `refs`.
    pub fn get(self, refs: &StyleRefs) -> Option<StyleId> {
        match self {
            StyleSlot::Fill => refs.fill,
            StyleSlot::Stroke => refs.stroke,
            StyleSlot::Text => refs.text,
            StyleSlot::Effect => refs.effect,
            StyleSlot::Grid => refs.grid,
        }
    }

    pub fn set(self, refs: &mut StyleRefs, id: Option<StyleId>) {
        match self {
            StyleSlot::Fill => refs.fill = id,
            StyleSlot::Stroke => refs.stroke = id,
            StyleSlot::Text => refs.text = id,
            StyleSlot::Effect => refs.effect = id,
            StyleSlot::Grid => refs.grid = id,
        }
    }

    /// Whether `n` has this property: every node but pages and the root has fills, strokes
    /// and effects; only text nodes have a text style and only frames layout grids.
    fn applies_to(self, n: &Node) -> bool {
        match self {
            StyleSlot::Text => matches!(n.props, NodeProps::Text(_)),
            StyleSlot::Grid => n.kind == rf_model::NodeKind::Frame,
            _ => true,
        }
    }
}

/// Why a style command did nothing.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum StyleError {
    /// A drag or a text edit is in progress.
    Busy,
    UnknownStyle,
    /// The style is not of the kind the slot or the edit needs.
    WrongKind { expected: StyleKind, found: StyleKind },
    /// The name is empty or longer than `MAX_STYLE_NAME_CHARS`.
    BadName,
    /// The document has `MAX_STYLES` styles.
    TooMany,
    /// There is nothing to make a style of (no fills, strokes or effects; an empty list) or the
    /// value is out of range.
    NothingToStyle(StyleSlot),
    /// None of the nodes has that property (a text style needs text nodes, a layout grid style
    /// frames).
    NotApplicable(StyleSlot),
}

impl fmt::Display for StyleError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            StyleError::Busy => write!(f, "the editor is busy"),
            StyleError::UnknownStyle => write!(f, "no such style"),
            StyleError::WrongKind { expected, found } => write!(f, "that style is of kind {}, but kind {} is needed", kind_name(*found), kind_name(*expected)),
            StyleError::BadName => write!(f, "a style name has 1..={MAX_STYLE_NAME_CHARS} characters"),
            StyleError::TooMany => write!(f, "the document has the most styles allowed ({MAX_STYLES})"),
            StyleError::NothingToStyle(s) => write!(f, "there are no valid {} values to make a style of (a paint, effect or grid style needs at least one)", s.name()),
            StyleError::NotApplicable(s) => write!(f, "none of the nodes has a {} (a text style needs text nodes, a grid style frames)", s.name()),
        }
    }
}

fn kind_name(k: StyleKind) -> &'static str {
    match k {
        StyleKind::Paint => "paint",
        StyleKind::Text => "text",
        StyleKind::Effect => "effect",
        StyleKind::Grid => "layout grid",
    }
}

impl std::error::Error for StyleError {}

/// `name` trimmed, when it has 1..=`MAX_STYLE_NAME_CHARS` characters.
pub fn check_style_name(name: &str) -> Result<String, StyleError> {
    let name = name.trim();
    match name.chars().count() {
        1..=MAX_STYLE_NAME_CHARS => Ok(name.to_string()),
        _ => Err(StyleError::BadName),
    }
}

/// The style value of `slot` that `n` currently has: the fills, the paints of the strokes, the
/// text's own character and paragraph settings, the effects. `None` when the node has none to
/// make a style of.
pub fn value_of(n: &Node, slot: StyleSlot) -> Option<StyleValue> {
    let value = match slot {
        StyleSlot::Fill => StyleValue::Paint(n.fills.clone()),
        StyleSlot::Stroke => StyleValue::Paint(n.strokes.iter().map(|s| s.paint.clone()).collect()),
        StyleSlot::Text => match &n.props {
            NodeProps::Text(p) => StyleValue::Text(TextStyleValue::from_text(p)),
            _ => return None,
        },
        StyleSlot::Effect => StyleValue::Effect(n.effects.clone()),
        StyleSlot::Grid => StyleValue::Grid(n.layout_grids.clone()),
    };
    let empty = match &value {
        StyleValue::Paint(p) => p.is_empty(),
        StyleValue::Effect(e) => e.is_empty(),
        StyleValue::Grid(g) => g.is_empty(),
        StyleValue::Text(_) => false,
    };
    (!empty && value.is_valid()).then_some(value)
}

/// True when `n`'s own values for `slot` are what `value` would write. A text style only
/// compares the properties it sets, on the node (not on its style runs).
pub(crate) fn matches(n: &Node, slot: StyleSlot, value: &StyleValue) -> bool {
    match (slot, value) {
        (StyleSlot::Fill, StyleValue::Paint(p)) => n.fills == *p,
        (StyleSlot::Stroke, StyleValue::Paint(p)) => n.strokes.len() == p.len() && n.strokes.iter().zip(p).all(|(s, p)| s.paint == *p),
        (StyleSlot::Effect, StyleValue::Effect(e)) => n.effects == *e,
        (StyleSlot::Grid, StyleValue::Grid(g)) => n.layout_grids == *g,
        (StyleSlot::Text, StyleValue::Text(t)) => match &n.props {
            NodeProps::Text(p) => text_matches(p, t),
            _ => true,
        },
        // A style of the wrong kind never describes the node.
        _ => false,
    }
}

fn text_matches(p: &TextProps, t: &TextStyleValue) -> bool {
    let c = &t.chars;
    c.family.as_ref().is_none_or(|v| *v == p.family)
        && c.weight.is_none_or(|v| v == p.weight)
        && c.italic.is_none_or(|v| v == p.italic)
        && c.font_size.is_none_or(|v| v == p.font_size)
        && c.underline.is_none_or(|v| v == p.underline)
        && c.strikethrough.is_none_or(|v| v == p.strikethrough)
        && c.letter_spacing.is_none_or(|v| v == p.letter_spacing)
        && t.line_height.is_none_or(|v| v == p.line_height)
        && t.paragraph_spacing.is_none_or(|v| v == p.paragraph_spacing)
        && t.case.is_none_or(|v| v == p.case)
}

/// Writes `value` into `n`'s own fields for `slot` (nothing when they do not fit: a text style
/// on a shape, a style of the wrong kind). A stroke style gives the strokes these paints and
/// keeps the width and options of the stroke that was at that position (or the first one).
pub(crate) fn write(n: &mut Node, slot: StyleSlot, value: &StyleValue, measure: Option<&TextMeasure>) {
    match (slot, value) {
        (StyleSlot::Fill, StyleValue::Paint(p)) => n.fills = p.clone(),
        (StyleSlot::Stroke, StyleValue::Paint(p)) => {
            let old = std::mem::take(&mut n.strokes);
            n.strokes = p
                .iter()
                .enumerate()
                .map(|(i, paint)| {
                    let base = old.get(i).or(old.first()).cloned().unwrap_or_default();
                    Stroke { paint: paint.clone(), ..base }
                })
                .collect();
        }
        (StyleSlot::Effect, StyleValue::Effect(e)) => n.effects = e.clone(),
        (StyleSlot::Grid, StyleValue::Grid(g)) => n.layout_grids = g.clone(),
        (StyleSlot::Text, StyleValue::Text(t)) => {
            if let NodeProps::Text(p) = &mut n.props {
                write_text(p, t);
                refit(n, measure);
            }
        }
        _ => {}
    }
}

/// Sets what `t` sets on the node's own text values and drops the runs' overrides of those
/// properties (`TextProps::apply_style_to_all`).
fn write_text(p: &mut TextProps, t: &TextStyleValue) {
    let c = &t.chars;
    let edits = [
        c.family.clone().map(StyleEdit::Family),
        c.weight.map(StyleEdit::Weight),
        c.italic.map(StyleEdit::Italic),
        c.font_size.map(StyleEdit::FontSize),
        c.underline.map(StyleEdit::Underline),
        c.strikethrough.map(StyleEdit::Strikethrough),
        c.letter_spacing.map(StyleEdit::LetterSpacing),
    ];
    for edit in edits.into_iter().flatten() {
        p.apply_style_to_all(&edit);
    }
    if let Some(v) = t.line_height {
        p.line_height = v;
    }
    if let Some(v) = t.paragraph_spacing {
        p.paragraph_spacing = v;
    }
    if let Some(v) = t.case {
        p.case = v;
    }
}

/// Re-measures a text whose box follows its content (auto width, auto height); a fixed box and
/// a document without a measurer keep their size.
fn refit(n: &mut Node, measure: Option<&TextMeasure>) {
    let (Some(m), NodeProps::Text(p)) = (measure, &n.props) else { return };
    n.size = match p.auto_resize {
        rf_model::TextAutoResize::WidthAndHeight => m(p, None),
        rf_model::TextAutoResize::Height => m(p, Some(n.size.width)),
        rf_model::TextAutoResize::Fixed => n.size,
    };
}

/// A style value must be valid; a paint, effect or grid style needs at least one entry.
fn check_value(value: &StyleValue) -> Result<(), StyleError> {
    let empty = matches!(value, StyleValue::Paint(p) if p.is_empty())
        || matches!(value, StyleValue::Effect(e) if e.is_empty())
        || matches!(value, StyleValue::Grid(g) if g.is_empty());
    if empty || !value.is_valid() {
        let slot = match value.kind() {
            StyleKind::Paint => StyleSlot::Fill,
            StyleKind::Text => StyleSlot::Text,
            StyleKind::Effect => StyleSlot::Effect,
            StyleKind::Grid => StyleSlot::Grid,
        };
        return Err(StyleError::NothingToStyle(slot));
    }
    Ok(())
}

/// Every node of the document, pages included, depth first in document order.
pub(crate) fn all_ids(doc: &Document) -> Vec<NodeId> {
    let mut out = Vec::with_capacity(doc.len());
    let mut stack = vec![doc.root()];
    while let Some(id) = stack.pop() {
        out.push(id);
        stack.extend(doc.children(id).iter().rev());
    }
    out
}

impl Editor {
    /// Sets each node of `news` in the document; returns the ops (a node that did not change makes none).
    fn set_nodes(&mut self, news: Vec<Node>) -> Vec<Op> {
        let mut ops = Vec::new();
        for new in news {
            if let Some(old) = self.doc.get(new.id).filter(|o| **o != new).cloned() {
                crate::set_node(&mut self.doc, &new);
                ops.push(Op::SetNode { old: Box::new(old), new: Box::new(new) });
            }
        }
        ops
    }

    fn commit_styles(&mut self, ops: Vec<Op>) {
        let sel = self.selection.clone();
        self.commit(ops, sel.clone(), sel);
    }

    /// Replaces the document's styles with `new`: applies and returns the op.
    fn replace_styles(&mut self, new: DocData) -> Op {
        let old = std::mem::replace(self.doc.data_mut(), new.clone());
        Op::SetDocData { old: Box::new(old), new: Box::new(new) }
    }

    /// Makes a style named `name` from `node`'s current values for `slot` (its fills, the paints
    /// of its strokes, its text settings or its effects) and links the node to it. One undo
    /// step; returns the new style's id.
    pub fn create_style(&mut self, node: NodeId, slot: StyleSlot, name: &str) -> Result<StyleId, StyleError> {
        if self.busy() {
            return Err(StyleError::Busy);
        }
        let name = check_style_name(name)?;
        if self.doc.data().styles.len() >= MAX_STYLES {
            return Err(StyleError::TooMany);
        }
        let n = self.doc.get(node).filter(|n| !is_page_or_root(&self.doc, n.id) && slot.applies_to(n)).ok_or(StyleError::NotApplicable(slot))?;
        let value = value_of(n, slot).ok_or(StyleError::NothingToStyle(slot))?;
        let mut linked = n.clone();
        let id = StyleId(self.doc.alloc_id());
        slot.set(&mut linked.style_refs, Some(id));
        let mut data = self.doc.data().clone();
        data.styles.insert(id, Style { id, name, value, bindings: Default::default() });
        let mut ops = vec![self.replace_styles(data)];
        ops.extend(self.set_nodes(vec![linked]));
        self.commit_styles(ops);
        Ok(id)
    }

    /// Adds a style named `name` with `value`, linked to no node. One undo step.
    pub fn add_style(&mut self, name: &str, value: StyleValue) -> Result<StyleId, StyleError> {
        if self.busy() {
            return Err(StyleError::Busy);
        }
        let name = check_style_name(name)?;
        if self.doc.data().styles.len() >= MAX_STYLES {
            return Err(StyleError::TooMany);
        }
        check_value(&value)?;
        let id = StyleId(self.doc.alloc_id());
        let mut data = self.doc.data().clone();
        data.styles.insert(id, Style { id, name, value, bindings: Default::default() });
        let op = self.replace_styles(data);
        self.commit_styles(vec![op]);
        Ok(id)
    }

    /// Links `nodes` to style `style` for `slot`, writing its value into them (nodes without
    /// that property are skipped). One undo step; returns how many nodes changed.
    pub fn apply_style(&mut self, nodes: &[NodeId], slot: StyleSlot, style: StyleId) -> Result<usize, StyleError> {
        if self.busy() {
            return Err(StyleError::Busy);
        }
        let s = self.doc.data().style(style).ok_or(StyleError::UnknownStyle)?;
        if s.value.kind() != slot.kind() {
            return Err(StyleError::WrongKind { expected: slot.kind(), found: s.value.kind() });
        }
        let value = s.value.clone();
        let mut eligible = 0;
        let mut news = Vec::new();
        for id in nodes {
            let Some(n) = self.doc.get(*id).filter(|n| !is_page_or_root(&self.doc, n.id) && slot.applies_to(n)) else { continue };
            if news.iter().any(|m: &Node| m.id == n.id) {
                continue;
            }
            eligible += 1;
            let mut new = n.clone();
            slot.set(&mut new.style_refs, Some(style));
            write(&mut new, slot, &value, self.text_measure.as_ref());
            news.push(new);
        }
        if eligible == 0 {
            return Err(StyleError::NotApplicable(slot));
        }
        let ops = self.set_nodes(news);
        let changed = ops.len();
        self.commit_styles(ops);
        Ok(changed)
    }

    /// Unlinks `slot` of `nodes` from its style; the values stay. One undo step; returns how
    /// many nodes were linked.
    pub fn detach_style(&mut self, nodes: &[NodeId], slot: StyleSlot) -> usize {
        if self.busy() {
            return 0;
        }
        let mut ops = Vec::new();
        for id in nodes {
            let Some(n) = self.doc.get_mut(*id) else { continue };
            let old = n.style_refs;
            if slot.get(&old).is_none() {
                continue;
            }
            slot.set(&mut n.style_refs, None);
            ops.push(Op::SetStyleRefs { node: *id, old, new: n.style_refs });
        }
        let changed = ops.len();
        self.commit_styles(ops);
        changed
    }

    /// Redefines style `id` as `value` (the same kind). Every node using it, on every page, is
    /// rewritten in the same undo step.
    pub fn update_style(&mut self, id: StyleId, value: StyleValue) -> Result<(), StyleError> {
        if self.busy() {
            return Err(StyleError::Busy);
        }
        let s = self.doc.data().style(id).ok_or(StyleError::UnknownStyle)?;
        if s.value.kind() != value.kind() {
            return Err(StyleError::WrongKind { expected: s.value.kind(), found: value.kind() });
        }
        check_value(&value)?;
        if s.value == value {
            return Ok(());
        }
        let mut data = self.doc.data().clone();
        if let Some(s) = data.styles.get_mut(&id) {
            // A colour edited by hand is no longer the variable's.
            let old = std::mem::replace(&mut s.value, value);
            let new = &s.value;
            s.bindings.retain(|i, _| old.color_at(*i) == new.color_at(*i));
        }
        let op = self.replace_styles(data);
        self.commit_styles(vec![op]);
        Ok(())
    }

    /// Renames style `id`. One undo step.
    pub fn rename_style(&mut self, id: StyleId, name: &str) -> Result<(), StyleError> {
        if self.busy() {
            return Err(StyleError::Busy);
        }
        let name = check_style_name(name)?;
        let s = self.doc.data().style(id).ok_or(StyleError::UnknownStyle)?;
        if s.name == name {
            return Ok(());
        }
        let mut data = self.doc.data().clone();
        if let Some(s) = data.styles.get_mut(&id) {
            s.name = name;
        }
        let op = self.replace_styles(data);
        self.commit_styles(vec![op]);
        Ok(())
    }

    /// Deletes style `id`; the nodes using it keep their values and lose the reference. One
    /// undo step.
    pub fn delete_style(&mut self, id: StyleId) -> Result<(), StyleError> {
        if self.busy() {
            return Err(StyleError::Busy);
        }
        self.doc.data().style(id).ok_or(StyleError::UnknownStyle)?;
        let mut data = self.doc.data().clone();
        data.styles.remove(&id);
        let mut ops = vec![self.replace_styles(data)];
        for nid in all_ids(&self.doc) {
            let Some(n) = self.doc.get_mut(nid) else { continue };
            let old = n.style_refs;
            n.style_refs.retain_map(|s| (s != id).then_some(s));
            if n.style_refs != old {
                ops.push(Op::SetStyleRefs { node: nid, old, new: n.style_refs });
            }
        }
        self.commit_styles(ops);
        Ok(())
    }

    /// The node's style (id and style) linked to `slot`, if it exists.
    pub fn style_of(&self, node: NodeId, slot: StyleSlot) -> Option<&Style> {
        let id = slot.get(&self.doc.get(node)?.style_refs)?;
        self.doc.data().style(id)
    }
}
