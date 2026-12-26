//! On-canvas text editing: pointer, keyboard and input-method events while a text node is
//! edited on the canvas (`Editor::canvas_text_node`), the caret's blink and the overlay.
//!
//! Layout questions (where a click lands, where an arrow key goes, what Backspace removes)
//! are answered by rf-render on the node's laid-out text in its own space, so they hold at
//! any zoom, rotation and nesting. While editing, every key without Ctrl is the text's:
//! tool letters, Space, Delete and the arrows never reach the canvas shortcuts. Ctrl keys the
//! text does not use (save, open, palette, ...) fall through and commit the edit first.

use super::{Button, Gesture, Input, Mods, Tool};
use crate::clip::Clipboard;
use crate::text::fit;
use kurbo::{Point, Rect};
use rf_editor::TextSel;
use rf_model::{NodeId, StyleEdit};
use rf_render::{with_node_layout, CaretMove, TextEditMarks};
use std::ops::Range;
use crate::time::{Duration, Instant};
use winit::keyboard::{Key, NamedKey};

/// Half a blink period of the caret.
pub const BLINK: Duration = Duration::from_millis(530);
/// Presses this close in time and space (screen pixels) count as double and triple clicks.
const MULTI_CLICK: Duration = Duration::from_millis(500);
const MULTI_CLICK_PX: f64 = 4.0;
/// Extra grab margin around the edited text's box, screen pixels.
const BOX_MARGIN_PX: f64 = 4.0;

/// What a pointer drag selects by.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Unit {
    Char,
    Word,
    Paragraph,
}

/// App-side state of on-canvas editing (the editor holds the caret, selection and history).
#[derive(Debug, Default)]
pub struct CanvasText {
    /// When the caret last moved or the text changed: the blink restarts there (shown).
    since: Option<Instant>,
    /// A press inside the text is selecting by dragging: what it first selected, and by what.
    drag: Option<(Range<usize>, Unit)>,
    /// The last press inside the text: where (screen), when, and how many in a row.
    clicks: Option<(Point, Instant, u8)>,
    /// The x consecutive Up / Down keep (layout space).
    column: Option<f64>,
}

impl CanvasText {
    fn touch(&mut self) {
        self.since = Some(Instant::now());
    }
}

/// A key while editing text.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TextKey {
    /// Text the key produced (layout, Shift, dead keys and AltGr applied).
    Text(String),
    Backspace,
    Delete,
    Left,
    Right,
    Up,
    Down,
    Home,
    End,
    Enter,
    Escape,
    Tab,
    /// A letter (lower-cased) or other key pressed with Ctrl.
    Ctrl(char),
}

impl TextKey {
    /// From a winit key press: its logical key and the text it produced. `None` for keys the
    /// text has no use for (function keys, a bare modifier, keys an input method took).
    pub fn from_winit(key: &Key, text: Option<&str>, mods: Mods) -> Option<TextKey> {
        Some(match key {
            Key::Named(NamedKey::Backspace) => TextKey::Backspace,
            Key::Named(NamedKey::Delete) => TextKey::Delete,
            Key::Named(NamedKey::ArrowLeft) => TextKey::Left,
            Key::Named(NamedKey::ArrowRight) => TextKey::Right,
            Key::Named(NamedKey::ArrowUp) => TextKey::Up,
            Key::Named(NamedKey::ArrowDown) => TextKey::Down,
            Key::Named(NamedKey::Home) => TextKey::Home,
            Key::Named(NamedKey::End) => TextKey::End,
            Key::Named(NamedKey::Enter) => TextKey::Enter,
            Key::Named(NamedKey::Escape) => TextKey::Escape,
            Key::Named(NamedKey::Tab) => TextKey::Tab,
            // Windows reports keys an input method processed as "Process": the text arrives
            // through the input method's events.
            Key::Named(NamedKey::Process) => return None,
            // Ctrl without Alt (Ctrl+Alt is AltGr on Windows, which types characters).
            Key::Character(s) if mods.ctrl && !mods.alt => TextKey::Ctrl(s.chars().next()?.to_ascii_lowercase()),
            Key::Named(NamedKey::Space) if mods.ctrl && !mods.alt => return None,
            _ => {
                let t: String = text?.chars().filter(|c| !c.is_control()).collect();
                if t.is_empty() {
                    return None;
                }
                TextKey::Text(t)
            }
        })
    }
}

/// An input-method event (winit's `Ime`, without the window-system types).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ImeIn {
    /// Uncommitted text with the caret (byte offset into it), if given.
    Preedit(String, Option<usize>),
    Commit(String),
}

/// The paragraph (text between line breaks) around byte `i` of `s`.
fn paragraph_at(s: &str, i: usize) -> Range<usize> {
    let start = s[..i].rfind('\n').map_or(0, |n| n + 1);
    let end = s[i..].find('\n').map_or(s.len(), |n| i + n);
    start..end
}

/// Clipboard text as typed text: CRLF and CR become line breaks, other control characters
/// (but tabs) go.
fn clean_paste(s: &str) -> String {
    s.replace("\r\n", "\n").replace('\r', "\n").chars().filter(|c| *c == '\n' || *c == '\t' || !c.is_control()).collect()
}

impl Input {
    /// Starts editing text node `id` on the canvas: the caret where `world` falls in its
    /// text, or with `world` `None` the whole text selected. Selects the node. False when it
    /// is not an editable text node.
    pub fn begin_text_at(&mut self, id: NodeId, world: Option<Point>) -> bool {
        self.end_text_edit();
        let doc = self.editor.doc();
        if doc.get(id).is_none_or(|n| n.locked) {
            return false;
        }
        let sel = with_node_layout(doc, id, |layout, p, to_world| match world {
            Some(w) => {
                let (c, upstream) = layout.hit(to_world.inverse() * w);
                TextSel { anchor: c, focus: c, upstream }
            }
            None => TextSel { anchor: 0, focus: p.content.len(), upstream: false },
        });
        let Some(sel) = sel else { return false };
        self.editor.select_ids(&[id], false);
        let ok = self.editor.begin_canvas_text(id, sel);
        self.text.touch();
        ok
    }

    /// The caret marks to draw now (blinking), while editing on the canvas.
    pub fn text_marks(&self, now: Instant) -> Option<TextEditMarks> {
        let node = self.editor.canvas_text_node()?;
        let sel = self.editor.text_selection()?;
        let since = self.text.since.unwrap_or(now);
        let phase = now.saturating_duration_since(since).as_millis() / BLINK.as_millis();
        Some(TextEditMarks {
            node,
            selection: sel.range(),
            caret: (sel.focus, sel.upstream),
            caret_visible: phase.is_multiple_of(2),
            compose: self.editor.text_compose(),
            misspelt: crate::text::text_props(&self.editor, node).map(|(p, _)| crate::spell::misspelt(&p.content)).unwrap_or_default(),
        })
    }

    /// When the caret's blink next changes, while editing on the canvas.
    pub fn next_blink(&self, now: Instant) -> Option<Instant> {
        self.editor.canvas_text_node()?;
        let since = self.text.since.unwrap_or(now);
        let n = now.saturating_duration_since(since).as_millis() / BLINK.as_millis() + 1;
        since.checked_add(BLINK * n as u32)
    }

    /// The caret in window logical pixels (screen-aligned bounds), for the input method's
    /// candidate window.
    pub fn text_caret_rect(&self) -> Option<Rect> {
        let node = self.editor.canvas_text_node()?;
        let sel = self.editor.text_selection()?;
        with_node_layout(self.editor.doc(), node, |layout, _, to_world| {
            let r = layout.caret_rect(sel.focus, sel.upstream);
            (self.view.to_affine() * to_world).transform_rect_bbox(r)
        })
    }

    /// A press while editing on the canvas: inside the text it places the caret (Shift:
    /// extends the selection; double: a word; triple: a paragraph) and starts a selecting
    /// drag. Middle button or Space pans without ending the edit. `None` elsewhere: the
    /// caller commits the edit and handles the press as usual.
    pub(super) fn text_pointer_down(&mut self, screen: Point, button: Button, mods: Mods) -> Option<bool> {
        let id = self.editor.canvas_text_node()?;
        if button == Button::Middle || self.space {
            self.gesture = Gesture::Pan(button);
            return Some(false);
        }
        let world = self.world(screen);
        let margin = self.px_to_world(BOX_MARGIN_PX);
        let doc = self.editor.doc();
        let inside = rf_scene::world_transform(doc, id)
            .zip(doc.get(id))
            .is_some_and(|(t, n)| Rect::from_origin_size(Point::ZERO, n.size).inflate(margin, margin).contains(t.inverse() * world));
        if !inside {
            return None;
        }
        let now = Instant::now();
        let count = match self.text.clicks {
            Some((p, t, n)) if now.duration_since(t) <= MULTI_CLICK && (p - screen).hypot() <= MULTI_CLICK_PX => n % 3 + 1,
            _ => 1,
        };
        self.text.clicks = Some((screen, now, count));
        let unit = [Unit::Char, Unit::Word, Unit::Paragraph][usize::from(count - 1)];
        let (hit, word, para) = with_node_layout(doc, id, |layout, p, to_world| {
            let lp = to_world.inverse() * world;
            let hit = layout.hit(lp);
            (hit, layout.word_at(lp), paragraph_at(&p.content, hit.0))
        })?;
        let old = self.editor.text_selection()?;
        let (sel, first) = match unit {
            Unit::Char if mods.shift => (TextSel { anchor: old.anchor, focus: hit.0, upstream: hit.1 }, old.anchor..old.anchor),
            Unit::Char => (TextSel { anchor: hit.0, focus: hit.0, upstream: hit.1 }, hit.0..hit.0),
            Unit::Word => (TextSel { anchor: word.start, focus: word.end, upstream: true }, word),
            Unit::Paragraph => (TextSel { anchor: para.start, focus: para.end, upstream: true }, para),
        };
        self.editor.set_text_selection(sel);
        self.text.drag = Some((first, unit));
        self.text.column = None;
        self.text.touch();
        Some(true)
    }

    /// A pointer move during a selecting drag: the selection runs from what the press
    /// selected to the pointer (by whole words or paragraphs after a double or triple click).
    pub(super) fn text_pointer_move(&mut self, screen: Point) -> Option<bool> {
        let (first, unit) = self.text.drag.clone()?;
        let id = self.editor.canvas_text_node()?;
        let world = self.world(screen);
        let (hit, word, para) = with_node_layout(self.editor.doc(), id, |layout, p, to_world| {
            let lp = to_world.inverse() * world;
            let hit = layout.hit(lp);
            (hit, layout.word_at(lp), paragraph_at(&p.content, hit.0))
        })?;
        let unit_range = match unit {
            Unit::Char => hit.0..hit.0,
            Unit::Word => word,
            Unit::Paragraph => para,
        };
        let sel = if unit_range.start < first.start {
            TextSel { anchor: first.end, focus: unit_range.start, upstream: false }
        } else {
            TextSel { anchor: first.start, focus: unit_range.end.max(first.end), upstream: unit != Unit::Char || hit.1 }
        };
        self.editor.set_text_selection(sel);
        self.text.touch();
        Some(true)
    }

    /// The release of a selecting drag.
    pub(super) fn text_pointer_up(&mut self, button: Button) -> Option<bool> {
        if button != Button::Left {
            return None;
        }
        self.text.drag.take().map(|_| true)
    }

    /// A key while editing on the canvas. `None` when not editing, or for a Ctrl key the
    /// text does not use (the caller then handles it as usual, which commits the edit).
    pub fn text_key(&mut self, key: &TextKey, mods: Mods, cb: &mut Clipboard) -> Option<bool> {
        let id = self.editor.canvas_text_node()?;
        let sel = self.editor.text_selection()?;
        let ed = &mut self.editor;
        let keep_column = matches!(key, TextKey::Up | TextKey::Down);
        // Every key here redraws (the caret restarts its blink), changed or not.
        let _changed = match key {
            TextKey::Escape => {
                self.end_text_edit();
                self.tool = Tool::Select;
                return Some(true);
            }
            TextKey::Text(t) => ed.text_insert(t, &fit),
            TextKey::Enter => ed.text_insert("\n", &fit),
            TextKey::Tab => false,
            TextKey::Backspace | TextKey::Delete if !sel.is_collapsed() => ed.text_delete(sel.range(), &fit),
            TextKey::Backspace | TextKey::Delete => {
                let back = *key == TextKey::Backspace;
                let to = with_node_layout(ed.doc(), id, |layout, p, _| match (back, mods.ctrl) {
                    (_, true) => layout.word_boundary(sel.focus, back),
                    (true, false) => layout.delete_before(&p.content, sel.focus),
                    (false, false) => layout.delete_after(&p.content, sel.focus),
                })?;
                ed.text_delete(to.min(sel.focus)..to.max(sel.focus), &fit)
            }
            TextKey::Left | TextKey::Right if !sel.is_collapsed() && !mods.shift => {
                let r = sel.range();
                ed.set_text_selection(TextSel::caret(if *key == TextKey::Left { r.start } else { r.end }))
            }
            TextKey::Left | TextKey::Right | TextKey::Up | TextKey::Down | TextKey::Home | TextKey::End => {
                let m = match (key, mods.ctrl) {
                    (TextKey::Left, false) => CaretMove::Left,
                    (TextKey::Left, true) => CaretMove::WordLeft,
                    (TextKey::Right, false) => CaretMove::Right,
                    (TextKey::Right, true) => CaretMove::WordRight,
                    (TextKey::Up, _) => CaretMove::Up,
                    (TextKey::Down, _) => CaretMove::Down,
                    (TextKey::Home, false) => CaretMove::LineStart,
                    _ => CaretMove::LineEnd,
                };
                let column = self.text.column;
                let (to, upstream, x) = match (key, mods.ctrl) {
                    (TextKey::Home, true) => (0, false, 0.0),
                    (TextKey::End, true) => (with_node_layout(ed.doc(), id, |_, p, _| p.content.len())?, false, 0.0),
                    _ => with_node_layout(ed.doc(), id, |layout, _, _| layout.move_caret(sel.focus, sel.upstream, m, column))?,
                };
                self.text.column = keep_column.then_some(x);
                let anchor = if mods.shift { sel.anchor } else { to };
                ed.set_text_selection(TextSel { anchor, focus: to, upstream })
            }
            TextKey::Ctrl('a') => ed.text_select_all(),
            TextKey::Ctrl(c @ ('c' | 'x')) => {
                let text = ed.selected_text().unwrap_or_default();
                if text.is_empty() {
                    return Some(false);
                }
                cb.set(text);
                *c == 'x' && ed.text_delete(sel.range(), &fit)
            }
            TextKey::Ctrl('v') => {
                let Some(text) = cb.get() else { return Some(false) };
                // Copied layers are not text: nothing to paste into it.
                if matches!(rf_io::clipboard_from_str(&text), Ok(Some(_)) | Err(_)) {
                    return Some(false);
                }
                ed.text_insert(&clean_paste(&text), &fit)
            }
            TextKey::Ctrl('z') if mods.shift => ed.text_redo(),
            TextKey::Ctrl('z') => ed.text_undo(),
            TextKey::Ctrl('y') => ed.text_redo(),
            TextKey::Ctrl(c @ ('b' | 'i' | 'u')) => {
                let edit = crate::text::text_view(ed, id).map(|v| match c {
                    'b' => StyleEdit::Weight(if v.props.weight >= 600 && !v.mixed.weight { 400 } else { 700 }),
                    'i' => StyleEdit::Italic(!v.props.italic || v.mixed.italic),
                    _ => StyleEdit::Underline(!v.props.underline || v.mixed.underline),
                })?;
                ed.text_style(&edit, &fit)
            }
            TextKey::Ctrl(_) => return None,
        };
        if !keep_column {
            self.text.column = None;
        }
        self.text.touch();
        Some(true)
    }

    /// An input-method event while editing on the canvas; `None` when not editing.
    pub fn text_ime(&mut self, ime: &ImeIn) -> Option<bool> {
        self.editor.canvas_text_node()?;
        let done = match ime {
            ImeIn::Preedit(t, caret) => self.editor.text_set_compose(t, *caret, &fit),
            ImeIn::Commit(t) if t.is_empty() => self.editor.text_set_compose("", None, &fit),
            ImeIn::Commit(t) => self.editor.text_insert(t, &fit),
        };
        self.text.touch();
        Some(done)
    }
}

#[cfg(test)]
#[path = "text_input_tests.rs"]
mod tests;
