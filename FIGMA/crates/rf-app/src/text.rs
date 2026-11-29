//! Text-node helpers shared by the canvas (Text tool, resize, on-canvas editing) and the
//! properties panel: measuring with rf-render and keeping each box's size in step with its
//! text, and what the panel's text section shows.

use kurbo::{Point, Size};
use rf_editor::Editor;
use rf_model::{Color, MixedStyle, NodeId, NodeProps, Paint, TextAutoResize, TextProps};
use rf_render::{fit_text_box, measure_text};

/// Font size of a text node made with the Text tool.
pub const NEW_FONT_SIZE: f64 = 24.0;

pub fn text_props(ed: &Editor, id: NodeId) -> Option<(TextProps, Size)> {
    let n = ed.doc().get(id)?;
    match &n.props {
        NodeProps::Text(p) => Some((p.clone(), n.size)),
        _ => None,
    }
}

/// The box grows and shrinks with its content (auto-resize mode "width and height").
#[cfg(test)]
pub fn is_auto_width(props: &TextProps, _size: Size) -> bool {
    props.auto_resize == TextAutoResize::WidthAndHeight
}

/// Box for `new` text in a box of `old_size`, per `new`'s auto-resize mode: auto width fits
/// the unwrapped text, auto height keeps the width and fits the height, fixed keeps the box.
pub fn box_for(_old: &TextProps, old_size: Size, new: &TextProps) -> Size {
    fit_text_box(new, old_size)
}

/// The box `fit_text_box` gives: the `Fit` of on-canvas editing.
pub fn fit(props: &TextProps, current: Size) -> Size {
    fit_text_box(props, current)
}

/// Creates an empty text node at `at` (world) and starts editing it on the canvas: auto
/// width and height on a click, or auto height wrapped at `drag_width` when the press was
/// dragged. Selects it. Committing it empty leaves no trace (`Editor::add_canvas_text`).
pub fn create(ed: &mut Editor, at: Point, drag_width: Option<f64>) -> Option<NodeId> {
    let mut props = TextProps::new("", NEW_FONT_SIZE);
    if drag_width.is_some() {
        props.auto_resize = TextAutoResize::Height;
    }
    let size = measure_text(&props, drag_width.map_or(f64::INFINITY, |w| w.max(1.0)));
    ed.add_canvas_text(at, props, size)
}

/// A committed text node with `content` at `at` (tests).
#[cfg(test)]
pub fn create_with(ed: &mut Editor, at: Point, content: &str) -> NodeId {
    let id = create(ed, at, None).unwrap();
    assert!(ed.text_insert(content, &fit));
    ed.commit_text_edit();
    id
}

impl crate::App {
    /// A key press for the text edited on the canvas (when the UI does not have the
    /// keyboard). `None`: not the text's key; it goes on to the usual shortcuts.
    pub(crate) fn text_key_event(&mut self, event: &winit::event::KeyEvent) -> Option<bool> {
        if event.state != winit::event::ElementState::Pressed || self.input.editor.canvas_text_node().is_none() || self.ui_wants().keyboard {
            return None;
        }
        let mods = self.mods();
        let key = crate::input::TextKey::from_winit(&event.logical_key, event.text.as_deref(), mods)?;
        self.input.text_key(&key, mods, &mut self.clipboard)
    }

    /// An input-method event: composition and committed text for the text edited on the
    /// canvas. True when something changed.
    pub(crate) fn text_ime_event(&mut self, ime: &winit::event::Ime) -> bool {
        use crate::input::ImeIn;
        use winit::event::Ime;
        if self.ui_wants().keyboard {
            return false;
        }
        let ime = match ime {
            Ime::Preedit(t, caret) => ImeIn::Preedit(t.clone(), caret.map(|(_, end)| end)),
            Ime::Commit(t) => ImeIn::Commit(t.clone()),
            // The method was switched off mid-composition: drop the uncommitted text.
            Ime::Disabled => ImeIn::Preedit(String::new(), None),
            Ime::Enabled => return false,
        };
        self.input.text_ime(&ime).unwrap_or(false)
    }
}

/// What the panel's text section shows for one text node.
#[derive(Debug, Clone, PartialEq)]
pub struct TextView {
    /// The node's props with the character style of the selection (on-canvas editing; at a
    /// caret, what typing there gets) or else of the first character filled in.
    pub props: TextProps,
    /// Character properties that differ within the selection (or the whole text).
    pub mixed: MixedStyle,
    /// The colour shown: the selection's own fill colour, else the node's first solid fill.
    pub fill: Option<Color>,
    /// Edited on the canvas: style changes apply to the selection.
    pub editing: bool,
}

pub fn text_view(ed: &Editor, id: NodeId) -> Option<TextView> {
    let node = ed.doc().get(id)?;
    let NodeProps::Text(p) = &node.props else { return None };
    let editing = ed.canvas_text_node() == Some(id);
    let (range, typing) = ed.text_style_target().filter(|_| editing).unwrap_or((0..p.content.len(), None));
    let (mut style, mixed) = p.styles_in(range);
    if let Some(t) = typing {
        style = p.resolve(&t);
    }
    let own = node.fills.iter().find_map(|f| match f {
        Paint::Solid(c) => Some(*c),
        _ => None,
    });
    let props = TextProps {
        family: style.family,
        weight: style.weight,
        italic: style.italic,
        font_size: style.font_size,
        underline: style.underline,
        strikethrough: style.strikethrough,
        letter_spacing: style.letter_spacing,
        ..p.clone()
    };
    Some(TextView { props, mixed, fill: style.fill.or(own), editing })
}

/// Applies `new` to text node `id` with a re-measured box: inside the open session on `id`
/// if there is one, else as one undo step. False when nothing changed or `id` is not text.
pub fn apply(ed: &mut Editor, id: NodeId, new: TextProps) -> bool {
    let Some((old, size)) = text_props(ed, id) else { return false };
    if !new.is_valid() {
        return false;
    }
    let size = box_for(&old, size, &new);
    if ed.text_editing() == Some(id) {
        ed.update_text_edit(new, size)
    } else {
        ed.set_text(id, new, size)
    }
}

/// During a resize drag: re-measures every selected auto-height text node at its (new) wrap
/// width and fits its height (fixed boxes keep the dragged height). Call after each
/// `update_drag`.
pub fn fit_heights(ed: &mut Editor) {
    let fits: Vec<(NodeId, f64)> = ed
        .selection()
        .iter()
        .filter_map(|id| text_props(ed, *id).map(|t| (*id, t)))
        .filter(|(_, (p, _))| p.auto_resize != TextAutoResize::Fixed)
        .map(|(id, (p, s))| (id, measure_text(&p, s.width).height))
        .collect();
    for (id, h) in fits {
        ed.fit_text_height(id, h);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use kurbo::{Affine, Vec2};
    use rf_editor::Handle;
    use rf_model::{Document, NewNode, NodeKind, TextAlign};

    fn editor() -> Editor {
        let mut doc = Document::new(1);
        let root = doc.first_page();
        let mut f = NewNode::new(NodeKind::Frame, "A", Size::new(800.0, 600.0));
        f.transform = Affine::IDENTITY;
        doc.insert(root, 0, f).unwrap();
        Editor::new(doc)
    }

    #[test]
    fn created_text_is_empty_auto_width_and_edits_keep_fitting() {
        let mut ed = editor();
        let id = create(&mut ed, Point::new(10.0, 10.0), None).unwrap();
        assert_eq!((ed.text_editing(), ed.canvas_text_node()), (Some(id), Some(id)));
        assert_eq!(ed.selection(), &[id]);
        let (p, s) = text_props(&ed, id).unwrap();
        assert_eq!((p.content.as_str(), p.font_size), ("", NEW_FONT_SIZE));
        assert!(is_auto_width(&p, s) && s.height > 0.0, "{s:?}");
        // Typing: the auto-width box grows; a bigger font grows it again.
        assert!(ed.text_insert("Hello wide world", &fit));
        let w1 = text_props(&ed, id).unwrap().1.width;
        assert!(w1 > s.width);
        assert!(apply(&mut ed, id, TextProps::new("Hello wide world", 48.0)));
        let (p, s2) = text_props(&ed, id).unwrap();
        assert!(s2.width > w1 && s2.height > s.height && is_auto_width(&p, s2));
        ed.commit_text_edit();
        assert!(ed.undo());
        assert!(ed.doc().get(id).is_none(), "creation and typing were one step");
    }

    #[test]
    fn dragged_width_is_kept_as_wrap_width() {
        let mut ed = editor();
        let id = create(&mut ed, Point::new(10.0, 10.0), Some(60.0)).unwrap();
        ed.text_insert("Text", &fit);
        ed.commit_text_edit();
        assert_eq!(text_props(&ed, id).unwrap().1.width, 60.0);
        let one_line = text_props(&ed, id).unwrap().1.height;
        // Outside a session: one undo step, width kept, text wraps onto more lines.
        let mut p = TextProps { content: "a long line of text that wraps".into(), ..text_props(&ed, id).unwrap().0 };
        p.align = TextAlign::Center;
        assert!(apply(&mut ed, id, p.clone()));
        let s = text_props(&ed, id).unwrap().1;
        assert_eq!(s.width, 60.0);
        assert!(s.height > one_line * 1.5, "{s:?}");
        assert!(!apply(&mut ed, id, p), "unchanged");
    }

    #[test]
    fn input_method_events_reach_the_canvas_text_through_the_app() {
        use winit::event::Ime;
        let mut app = crate::App::new(rf_render::BackendChoice::Auto);
        let t = create_with(&mut app.input.editor, Point::new(10.0, 10.0), "ab");
        assert!(!app.text_ime_event(&Ime::Commit("x".into())), "not editing: ignored");
        assert!(app.input.begin_text_at(t, None));
        assert!(app.text_ime_event(&Ime::Preedit("ka".into(), Some((2, 2)))));
        assert_eq!(text_props(&app.input.editor, t).unwrap().0.content, "ka", "replaces the selection");
        assert!(app.text_ime_event(&Ime::Disabled), "switched off: the composition goes");
        assert_eq!(text_props(&app.input.editor, t).unwrap().0.content, "");
        app.text_ime_event(&Ime::Preedit("k".into(), None));
        assert!(app.text_ime_event(&Ime::Commit("\u{304b}".into())));
        assert!(!app.text_ime_event(&Ime::Enabled));
        app.input.end_text_edit();
        assert_eq!(text_props(&app.input.editor, t).unwrap().0.content, "\u{304b}");
    }

    #[test]
    fn view_shows_the_selection_style_or_mixed() {
        use rf_editor::TextSel;
        use rf_model::StyleEdit;
        let mut ed = editor();
        let id = create_with(&mut ed, Point::new(10.0, 10.0), "abcd");
        let v = text_view(&ed, id).unwrap();
        assert!(!v.editing && !v.mixed.any());
        assert_eq!(v.fill, Some(rf_model::Color { r: 0.0, g: 0.0, b: 0.0, a: 1.0 }));
        ed.begin_canvas_text(id, TextSel { anchor: 0, focus: 2, upstream: false });
        ed.text_style(&StyleEdit::Weight(700), &fit);
        let v = text_view(&ed, id).unwrap();
        assert!(v.editing && !v.mixed.weight);
        assert_eq!(v.props.weight, 700);
        ed.text_select_all();
        assert!(text_view(&ed, id).unwrap().mixed.weight);
        ed.set_text_selection(TextSel::caret(4));
        ed.text_style(&StyleEdit::Italic(true), &fit);
        let v = text_view(&ed, id).unwrap();
        assert!(v.props.italic && v.props.weight == 400, "the typing style at the caret");
        ed.commit_text_edit();
        let v = text_view(&ed, id).unwrap();
        assert!(!v.editing && v.mixed.weight && !v.props.italic);
    }

    #[test]
    fn side_handle_resize_refits_the_height() {
        let mut ed = editor();
        let id = create_with(&mut ed, Point::new(10.0, 10.0), "Text");
        apply(&mut ed, id, TextProps::new("several words in one line", NEW_FONT_SIZE));
        let before = text_props(&ed, id).unwrap().1;
        ed.begin_resize(Handle::Right);
        ed.update_drag(Vec2::new(-before.width / 2.0, 0.0));
        fit_heights(&mut ed);
        ed.end_drag();
        let after = text_props(&ed, id).unwrap().1;
        assert!(after.height > before.height * 1.5, "{before:?} -> {after:?}");
        assert!(ed.undo());
        assert_eq!(text_props(&ed, id).unwrap().1, before, "resize and refit are one step");
    }

    #[test]
    fn auto_resize_modes_on_content_change_and_handle_resize() {
        let mut ed = editor();
        let id = create_with(&mut ed, Point::new(10.0, 10.0), "Text");
        let mode = |ed: &Editor| text_props(ed, id).unwrap().0.auto_resize;
        assert_eq!(mode(&ed), TextAutoResize::WidthAndHeight);
        // Side handle: auto width becomes auto height at the dragged width; the height refits.
        ed.begin_resize(Handle::Right);
        ed.update_drag(Vec2::new(-20.0, 0.0));
        fit_heights(&mut ed);
        ed.end_drag();
        let s1 = text_props(&ed, id).unwrap().1;
        assert_eq!(mode(&ed), TextAutoResize::Height);
        // Longer content wraps at that width.
        let p = TextProps { content: "more words that wrap onto lines".into(), ..text_props(&ed, id).unwrap().0 };
        assert!(apply(&mut ed, id, p));
        let s2 = text_props(&ed, id).unwrap().1;
        assert!(s2.width == s1.width && s2.height > s1.height * 2.0, "{s1:?} -> {s2:?}");
        // Bottom handle: a fixed box keeps the dragged height; nothing refits it.
        ed.begin_resize(Handle::Bottom);
        ed.update_drag(Vec2::new(0.0, 100.0));
        fit_heights(&mut ed);
        ed.end_drag();
        let s3 = text_props(&ed, id).unwrap().1;
        assert_eq!((mode(&ed), s3), (TextAutoResize::Fixed, Size::new(s2.width, s2.height + 100.0)));
        let p = TextProps { content: "short".into(), ..text_props(&ed, id).unwrap().0 };
        assert!(apply(&mut ed, id, p));
        assert_eq!(text_props(&ed, id).unwrap().1, s3, "fixed: content does not move the box");
        // Back to auto width: fits the unwrapped text again.
        let p = TextProps { auto_resize: TextAutoResize::WidthAndHeight, ..text_props(&ed, id).unwrap().0 };
        assert!(apply(&mut ed, id, p.clone()));
        assert_eq!(text_props(&ed, id).unwrap().1, measure_text(&p, f64::INFINITY));
    }
}
