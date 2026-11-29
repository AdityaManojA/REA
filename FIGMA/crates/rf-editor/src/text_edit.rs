//! On-canvas text editing on top of a text-edit session (`begin_text_edit` ..
//! `commit_text_edit`, one document undo step): the caret and selection, the style typing
//! will use, input-method composition and an undo history of its own while the session is
//! open.
//!
//! Positions are byte offsets into the node's content, always on char boundaries. Layout
//! (caret movement, hit-testing, what Backspace removes) is the caller's: it passes ranges
//! and a `fit` function giving the box for new props (`rf_render::fit_text_box`).

use crate::{set_text_state, text_state, valid_text, Editor, Op, TextState};
use kurbo::{Affine, Point, Size};
use rf_model::{Color, NewNode, NodeId, NodeKind, NodeProps, Paint, RunStyle, StyleEdit, TextProps, MAX_TEXT_CHARS};
use std::ops::Range;

/// The box text props should have, given the current box.
pub type Fit<'a> = &'a dyn Fn(&TextProps, Size) -> Size;

/// Steps kept by the in-session undo history.
const MAX_STEPS: usize = 200;

/// Caret and selection: `anchor` stays put while Shift extends `focus`. `upstream`: the
/// caret belongs to the character before it (the end of a wrapped line).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct TextSel {
    pub anchor: usize,
    pub focus: usize,
    pub upstream: bool,
}

impl TextSel {
    pub fn caret(at: usize) -> Self {
        TextSel { anchor: at, focus: at, upstream: false }
    }

    pub fn range(&self) -> Range<usize> {
        self.anchor.min(self.focus)..self.anchor.max(self.focus)
    }

    pub fn is_collapsed(&self) -> bool {
        self.anchor == self.focus
    }
}

/// What made an in-session undo step; consecutive typing (within a word) and deleting merge.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum StepKind {
    Insert,
    Delete,
    /// A style change from a shortcut: always its own step.
    Style,
    /// A change through `update_text_edit` (the properties panel): consecutive ones merge,
    /// so a dragged value is one step.
    Panel,
}

#[derive(Debug, Clone)]
struct Snapshot {
    state: TextState,
    sel: TextSel,
}

#[derive(Debug, Clone, Default)]
pub(crate) struct CanvasText {
    sel: TextSel,
    /// Style for the next typed text at a collapsed caret (Ctrl+B with nothing selected).
    typing: Option<RunStyle>,
    /// Bytes holding the input method's uncommitted text.
    compose: Option<Range<usize>>,
    undo: Vec<Snapshot>,
    redo: Vec<Snapshot>,
    /// The kind of the latest step, while further changes of that kind may merge into it.
    open: Option<StepKind>,
    /// The node was made for this session (`add_canvas_text`): the length of the document
    /// undo history with its creation step on top.
    created: Option<usize>,
}

/// `i` clamped into `s` and moved back to a char boundary.
fn floor_boundary(s: &str, i: usize) -> usize {
    let mut i = i.min(s.len());
    while !s.is_char_boundary(i) {
        i -= 1;
    }
    i
}

impl Editor {
    /// Starts on-canvas editing of text node `node` with `sel` (clamped): opens a text-edit
    /// session if none is open on it. False when `node` is not text, or while busy with
    /// anything but a session on `node`.
    pub fn begin_canvas_text(&mut self, node: NodeId, sel: TextSel) -> bool {
        if self.text_editing() != Some(node) && !self.begin_text_edit(node) {
            return false;
        }
        let Some(edit) = self.text_edit.as_mut() else { return false };
        edit.canvas = Some(CanvasText::default());
        self.set_text_selection(sel)
    }

    /// Adds a text node like `add_text` (here the content may be empty) and starts editing
    /// it on the canvas with the caret at the end. Committing makes the creation and the
    /// typing one undo step; committing it empty leaves no trace at all. None for invalid
    /// props, size or origin, or while busy.
    pub fn add_canvas_text(&mut self, world_origin: Point, props: TextProps, size: Size) -> Option<NodeId> {
        if self.busy() || !valid_text(&props, size) || !(world_origin.x.is_finite() && world_origin.y.is_finite()) {
            return None;
        }
        let end = props.content.len();
        let mut new = NewNode::new(NodeKind::Text, self.next_default_name("Text"), size);
        new.transform = Affine::translate(world_origin.to_vec2());
        new.props = NodeProps::Text(props);
        new.fills.push(Paint::Solid(Color { r: 0.0, g: 0.0, b: 0.0, a: 1.0 }));
        let id = self.insert_new(world_origin, new)?;
        let steps = self.undo.len();
        if self.begin_canvas_text(id, TextSel::caret(end)) {
            if let Some(c) = self.canvas_mut() {
                c.created = Some(steps);
            }
        }
        Some(id)
    }

    /// `commit_text_edit` of a session on a node made for it whose creation is still the
    /// latest step: merges the typing into that step, or takes the node back out without a
    /// trace when its text is empty. False (nothing done) for any other session.
    pub(crate) fn commit_created_text(&mut self) -> bool {
        let Some(steps) = self.text_edit.as_ref().and_then(|e| e.canvas.as_ref()).and_then(|c| c.created) else { return false };
        if self.undo.len() != steps {
            return false;
        }
        let Some(edit) = self.text_edit.take() else { return false };
        let Some(new) = text_state(&self.doc, edit.node) else { return false };
        let Some(step) = self.undo.last_mut() else { return false };
        if new.0.content.is_empty() {
            let step = self.undo.pop().expect("checked above");
            set_text_state(&mut self.doc, edit.node, &edit.orig);
            for op in step.ops.iter().rev() {
                op.revert(&mut self.doc);
            }
            self.selection = self.live(&step.selection_before);
        } else if new != edit.orig {
            step.ops.push(Op::SetText { node: edit.node, old: edit.orig, new });
        }
        true
    }

    /// The node being edited on the canvas.
    pub fn canvas_text_node(&self) -> Option<NodeId> {
        self.text_edit.as_ref().filter(|e| e.canvas.is_some()).map(|e| e.node)
    }

    /// Caret and selection of on-canvas editing (clamped to the current content).
    pub fn text_selection(&self) -> Option<TextSel> {
        let (props, c) = self.canvas()?;
        let s = &props.content;
        Some(TextSel { anchor: floor_boundary(s, c.sel.anchor), focus: floor_boundary(s, c.sel.focus), upstream: c.sel.upstream })
    }

    /// The input method's uncommitted text, if any.
    pub fn text_compose(&self) -> Option<Range<usize>> {
        self.canvas()?.1.compose.clone()
    }

    /// The selected text (empty at a caret).
    pub fn selected_text(&self) -> Option<String> {
        let sel = self.text_selection()?;
        Some(self.canvas()?.0.content[sel.range()].to_owned())
    }

    /// The range whose style the panel shows: the selection, or at a caret an empty range
    /// there; with the typing style (if set) applied over the node's own values.
    pub fn text_style_target(&self) -> Option<(Range<usize>, Option<RunStyle>)> {
        let (_, c) = self.canvas()?;
        Some((self.text_selection()?.range(), c.typing.clone()))
    }

    /// Moves the caret or selection (clamped to char boundaries). Ends merging of undo steps
    /// and drops a pending typing style when the caret moves.
    pub fn set_text_selection(&mut self, sel: TextSel) -> bool {
        let Some(edit) = self.text_edit.as_ref() else { return false };
        let Some((NodeProps::Text(p), Some(_))) = self.doc.get(edit.node).map(|n| (&n.props, edit.canvas.as_ref())) else { return false };
        let s = &p.content;
        let sel = TextSel { anchor: floor_boundary(s, sel.anchor), focus: floor_boundary(s, sel.focus), upstream: sel.upstream };
        let Some(c) = self.text_edit.as_mut().and_then(|e| e.canvas.as_mut()) else { return false };
        if c.sel.range() != sel.range() {
            c.typing = None;
        }
        if c.sel != sel {
            c.open = None;
        }
        c.sel = sel;
        true
    }

    /// Selects the whole text.
    pub fn text_select_all(&mut self) -> bool {
        let Some((p, _)) = self.canvas() else { return false };
        let len = p.content.len();
        self.set_text_selection(TextSel { anchor: 0, focus: len, upstream: false })
    }

    /// Replaces the selection with `text` (typing, paste), in the typing style, or the style
    /// of the first selected character, or of the character before the caret. Typing merges
    /// into one undo step per word. False when nothing changed or the text would be too long.
    pub fn text_insert(&mut self, text: &str, fit: Fit<'_>) -> bool {
        let Some(sel) = self.text_selection() else { return false };
        let Some((p, c)) = self.canvas() else { return false };
        let range = c.compose.clone().unwrap_or_else(|| sel.range());
        if text.is_empty() && range.is_empty() {
            return false;
        }
        let style = c.typing.clone().unwrap_or_else(|| if range.is_empty() { p.caret_style(range.start) } else { p.style_at(range.start) });
        // A new step at each word start and for anything but one typed character.
        let single = text.chars().count() == 1;
        let word_start = text.starts_with(char::is_whitespace) && !p.content[..range.start].ends_with(char::is_whitespace);
        let merge = c.compose.is_none() && single && !word_start && range.is_empty();
        let composed = c.compose.is_some();
        let mut new = p.clone();
        new.replace_range(range.clone(), text, &style);
        if new.content.chars().count() > MAX_TEXT_CHARS {
            return false;
        }
        if !composed {
            self.record_step_if(StepKind::Insert, merge);
        }
        let at = range.start + text.len();
        let done = self.store_text(new, fit, TextSel::caret(at));
        if let Some(c) = self.canvas_mut() {
            c.compose = None;
            // Typed characters keep the step open for the rest of the word.
            c.open = (single && done && !composed).then_some(StepKind::Insert);
        }
        done
    }

    /// Deletes `range` (the selection, or what Backspace / Delete reach from the caret);
    /// consecutive deletions are one undo step. False when nothing changed.
    pub fn text_delete(&mut self, range: Range<usize>, fit: Fit<'_>) -> bool {
        let Some((p, _)) = self.canvas() else { return false };
        if range.is_empty() || !p.is_char_range(&range) {
            return false;
        }
        let mut new = p.clone();
        new.replace_range(range.clone(), "", &RunStyle::default());
        self.record_step_if(StepKind::Delete, true);
        let done = self.store_text(new, fit, TextSel::caret(range.start));
        if let Some(c) = self.canvas_mut() {
            c.open = Some(StepKind::Delete);
        }
        done
    }

    /// Applies `edit` to the selection (its own undo step). At a caret it sets the style the
    /// next typed text gets instead (no document change). True when something changed.
    pub fn text_style(&mut self, edit: &StyleEdit, fit: Fit<'_>) -> bool {
        let Some(sel) = self.text_selection() else { return false };
        let Some((p, c)) = self.canvas() else { return false };
        if sel.is_collapsed() {
            let mut typing = c.typing.clone().unwrap_or_else(|| p.caret_style(sel.focus));
            edit.apply_to(&mut typing, p);
            if !typing.is_valid() {
                return false;
            }
            let Some(c) = self.canvas_mut() else { return false };
            let changed = c.typing.as_ref() != Some(&typing);
            c.typing = Some(typing);
            return changed;
        }
        let mut new = p.clone();
        if !new.apply_style(sel.range(), edit) || !new.is_valid() {
            return false;
        }
        self.record_step_if(StepKind::Style, false);
        self.store_text(new, fit, sel)
    }

    /// Shows the input method's uncommitted `text` in place of the selection (or of the
    /// previous uncommitted text), with the caret at `caret` bytes into it (else its end).
    /// Empty `text` removes it. Not recorded for undo until committed (`text_insert`).
    pub fn text_set_compose(&mut self, text: &str, caret: Option<usize>, fit: Fit<'_>) -> bool {
        let Some(sel) = self.text_selection() else { return false };
        let Some((_, c)) = self.canvas() else { return false };
        let range = match &c.compose {
            Some(r) => r.clone(),
            None if text.is_empty() => return false,
            None => sel.range(),
        };
        if c.compose.is_none() {
            // Undo after the commit goes back to before the composition.
            self.record_step_if(StepKind::Insert, false);
        }
        let Some((p, c)) = self.canvas() else { return false };
        let style = c.typing.clone().unwrap_or_else(|| p.caret_style(range.start));
        let mut new = p.clone();
        if !new.replace_range(range.clone(), text, &style) || new.content.chars().count() > MAX_TEXT_CHARS {
            return false;
        }
        let at = range.start + caret.filter(|i| text.is_char_boundary(*i)).unwrap_or(text.len());
        let done = self.store_text(new, fit, TextSel::caret(at));
        if let Some(c) = self.canvas_mut() {
            c.compose = (!text.is_empty()).then(|| range.start..range.start + text.len());
            c.open = None;
        }
        done
    }

    /// Undoes the latest in-session step. False when there is none.
    pub fn text_undo(&mut self) -> bool {
        self.text_history(true)
    }

    pub fn text_redo(&mut self) -> bool {
        self.text_history(false)
    }

    fn text_history(&mut self, undo: bool) -> bool {
        let Some(edit) = self.text_edit.as_ref() else { return false };
        let node = edit.node;
        let Some(current) = text_state(&self.doc, node) else { return false };
        let Some(c) = self.canvas_mut() else { return false };
        let (from, to) = if undo { (&mut c.undo, &mut c.redo) } else { (&mut c.redo, &mut c.undo) };
        let Some(snap) = from.pop() else { return false };
        to.push(Snapshot { state: current, sel: c.sel });
        c.sel = snap.sel;
        c.open = None;
        c.compose = None;
        c.typing = None;
        set_text_state(&mut self.doc, node, &snap.state);
        true
    }

    /// The session's node props and canvas state.
    fn canvas(&self) -> Option<(&TextProps, &CanvasText)> {
        let edit = self.text_edit.as_ref()?;
        let c = edit.canvas.as_ref()?;
        match &self.doc.get(edit.node)?.props {
            NodeProps::Text(p) => Some((p, c)),
            _ => None,
        }
    }

    fn canvas_mut(&mut self) -> Option<&mut CanvasText> {
        self.text_edit.as_mut()?.canvas.as_mut()
    }

    /// Records the current text as an undo step of `kind`, unless `merge` and the latest
    /// step is still open with the same kind. Clears the redo history.
    fn record_step_if(&mut self, kind: StepKind, merge: bool) {
        let Some(edit) = self.text_edit.as_ref() else { return };
        let Some(state) = text_state(&self.doc, edit.node) else { return };
        let Some(c) = self.canvas_mut() else { return };
        if !(merge && c.open == Some(kind)) {
            c.undo.push(Snapshot { state, sel: c.sel });
            if c.undo.len() > MAX_STEPS {
                c.undo.remove(0);
            }
        }
        c.redo.clear();
        c.open = Some(kind);
    }

    /// A change from outside this module (`update_text_edit`) during on-canvas editing.
    pub(crate) fn record_text_step(&mut self, kind: StepKind) {
        if self.canvas_text_node().is_some() {
            self.record_step_if(kind, true);
        }
    }

    /// Writes `new` (its box refitted) and the selection. False when invalid.
    fn store_text(&mut self, new: TextProps, fit: Fit<'_>, sel: TextSel) -> bool {
        let Some(edit) = self.text_edit.as_ref() else { return false };
        let node = edit.node;
        let Some((_, size)) = text_state(&self.doc, node) else { return false };
        let size = fit(&new, size);
        if !valid_text(&new, size) {
            return false;
        }
        set_text_state(&mut self.doc, node, &(new, size));
        if let Some(c) = self.canvas_mut() {
            c.sel = sel;
        }
        true
    }
}

#[cfg(test)]
#[path = "text_edit_tests.rs"]
mod tests;
