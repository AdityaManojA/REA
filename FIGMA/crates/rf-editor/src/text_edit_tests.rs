use super::*;
use rf_model::{Document, MixedStyle};

/// A stand-in for measuring: 10 units per byte, one line.
fn fit(p: &TextProps, _: Size) -> Size {
    Size::new(p.content.len() as f64 * 10.0, 20.0)
}

const FIT: Fit<'static> = &fit;

fn editor_with(content: &str) -> (Editor, NodeId) {
    let mut doc = Document::new(1);
    let page = doc.first_page();
    let mut n = NewNode::new(NodeKind::Text, "t", Size::new(40.0, 20.0));
    n.props = NodeProps::Text(TextProps::new(content, 16.0));
    let id = doc.insert(page, 0, n).unwrap();
    (Editor::new(doc), id)
}

fn content(ed: &Editor, id: NodeId) -> String {
    match &ed.doc().get(id).unwrap().props {
        NodeProps::Text(p) => p.content.clone(),
        _ => unreachable!(),
    }
}

fn props(ed: &Editor, id: NodeId) -> TextProps {
    match &ed.doc().get(id).unwrap().props {
        NodeProps::Text(p) => p.clone(),
        _ => unreachable!(),
    }
}

fn type_str(ed: &mut Editor, s: &str) {
    for c in s.chars() {
        assert!(ed.text_insert(&c.to_string(), FIT));
    }
}

fn document_steps(ed: &mut Editor) -> usize {
    let mut n = 0;
    while ed.undo() {
        n += 1;
    }
    for _ in 0..n {
        ed.redo();
    }
    n
}

#[test]
fn begin_needs_a_text_node_and_clamps_the_selection() {
    let (mut ed, id) = editor_with("h\u{e9}llo");
    assert!(!ed.begin_canvas_text(ed.current_page(), TextSel::caret(0)));
    assert!(ed.begin_canvas_text(id, TextSel { anchor: 2, focus: 99, upstream: false }));
    assert_eq!(ed.canvas_text_node(), Some(id));
    assert_eq!(ed.text_editing(), Some(id));
    let sel = ed.text_selection().unwrap();
    assert_eq!((sel.anchor, sel.focus), (1, 6), "inside the \u{e9}: moved back; past the end: the end");
    assert_eq!(ed.selected_text().as_deref(), Some("\u{e9}llo"));
    assert!(ed.busy(), "the editor takes nothing else while editing");
}

#[test]
fn typing_replaces_the_selection_and_the_box_refits() {
    let (mut ed, id) = editor_with("Hello world");
    ed.begin_canvas_text(id, TextSel { anchor: 6, focus: 11, upstream: false });
    type_str(&mut ed, "there");
    assert_eq!(content(&ed, id), "Hello there");
    assert_eq!(ed.text_selection().unwrap(), TextSel::caret(11));
    assert_eq!(ed.doc().get(id).unwrap().size, Size::new(110.0, 20.0));
    assert!(!ed.text_insert("", FIT), "nothing to do");
    assert!(ed.text_delete(5..11, FIT));
    assert_eq!(content(&ed, id), "Hello");
    assert!(!ed.text_delete(2..2, FIT) && !ed.text_delete(3..99, FIT));
}

#[test]
fn in_session_undo_goes_word_by_word() {
    let (mut ed, id) = editor_with("Hi");
    ed.begin_canvas_text(id, TextSel::caret(2));
    type_str(&mut ed, " there you");
    assert_eq!(content(&ed, id), "Hi there you");
    assert!(ed.text_undo());
    assert_eq!(content(&ed, id), "Hi there");
    assert_eq!(ed.text_selection().unwrap(), TextSel::caret(8), "the caret comes back too");
    assert!(ed.text_undo());
    assert_eq!(content(&ed, id), "Hi");
    assert!(!ed.text_undo(), "the session's start");
    assert!(ed.text_redo() && ed.text_redo());
    assert_eq!(content(&ed, id), "Hi there you");
    assert!(!ed.text_redo());
    // Deleting several characters in a row is one step; a paste is its own step.
    ed.text_delete(11..12, FIT);
    ed.text_delete(10..11, FIT);
    assert!(ed.text_insert("XYZ", FIT));
    assert_eq!(content(&ed, id), "Hi there yXYZ");
    ed.text_undo();
    assert_eq!(content(&ed, id), "Hi there y");
    ed.text_undo();
    assert_eq!(content(&ed, id), "Hi there you");
    // A caret move ends merging: the next character starts a step.
    type_str(&mut ed, "!");
    ed.set_text_selection(TextSel::caret(0));
    type_str(&mut ed, "<");
    ed.text_undo();
    assert_eq!(content(&ed, id), "Hi there you!");
    // A new change drops the redo history.
    type_str(&mut ed, "?");
    assert!(!ed.text_redo());
}

#[test]
fn the_whole_session_is_one_document_step() {
    let (mut ed, id) = editor_with("Hi");
    let base = document_steps(&mut ed);
    ed.begin_canvas_text(id, TextSel::caret(2));
    type_str(&mut ed, " there");
    ed.text_select_all();
    assert!(ed.text_style(&StyleEdit::Weight(700), FIT));
    ed.text_undo();
    ed.text_redo();
    ed.commit_text_edit();
    assert_eq!(ed.canvas_text_node(), None);
    assert_eq!(document_steps(&mut ed), base + 1);
    assert!(ed.undo());
    assert_eq!(props(&ed, id), TextProps::new("Hi", 16.0));
    assert!(ed.redo());
    assert_eq!(content(&ed, id), "Hi there");
    assert_eq!(props(&ed, id).runs.len(), 1);
}

#[test]
fn cancel_restores_and_emptied_text_is_removed_on_commit() {
    let (mut ed, id) = editor_with("Hi");
    ed.begin_canvas_text(id, TextSel::caret(2));
    type_str(&mut ed, "!!");
    ed.cancel_text_edit();
    assert_eq!(content(&ed, id), "Hi");
    assert_eq!(ed.canvas_text_node(), None);
    ed.begin_canvas_text(id, TextSel::caret(2));
    assert!(ed.text_delete(0..2, FIT));
    ed.commit_text_edit();
    assert!(ed.doc().get(id).is_none(), "emptied text is deleted");
    assert!(ed.undo());
    assert_eq!(content(&ed, id), "Hi", "undo brings it back");
}

#[test]
fn new_text_is_one_step_with_its_typing_and_leaves_no_trace_when_empty() {
    let (mut ed, _) = editor_with("x");
    let base = document_steps(&mut ed);
    let at = Point::new(5.0, 5.0);
    let id = ed.add_canvas_text(at, TextProps::new("", 16.0), Size::new(0.0, 20.0)).unwrap();
    assert_eq!(ed.canvas_text_node(), Some(id));
    assert_eq!(ed.selection(), &[id]);
    ed.commit_text_edit();
    assert!(ed.doc().get(id).is_none());
    assert_eq!(document_steps(&mut ed), base, "no step at all");
    assert!(!ed.can_redo());
    let id = ed.add_canvas_text(at, TextProps::new("", 16.0), Size::new(0.0, 20.0)).unwrap();
    type_str(&mut ed, "Hello");
    ed.commit_text_edit();
    assert_eq!(document_steps(&mut ed), base + 1, "creation and typing: one step");
    assert!(ed.undo());
    assert!(ed.doc().get(id).is_none());
    assert!(ed.redo());
    assert_eq!(content(&ed, id), "Hello");
    // Busy editors make no text.
    ed.begin_canvas_text(id, TextSel::caret(0));
    assert!(ed.add_canvas_text(at, TextProps::new("", 16.0), Size::new(0.0, 20.0)).is_none());
}

#[test]
fn styles_apply_to_the_selection_or_to_what_is_typed_next() {
    let (mut ed, id) = editor_with("abcdef");
    ed.begin_canvas_text(id, TextSel { anchor: 1, focus: 3, upstream: false });
    assert!(ed.text_style(&StyleEdit::Italic(true), FIT));
    assert!(props(&ed, id).styles_in(1..3).0.italic);
    assert_eq!(props(&ed, id).styles_in(0..4).1, MixedStyle { italic: true, ..Default::default() });
    // At a caret: no change to the document, the next typed text is bold.
    ed.set_text_selection(TextSel::caret(6));
    let before = props(&ed, id);
    assert!(ed.text_style(&StyleEdit::Weight(700), FIT));
    assert_eq!(props(&ed, id), before);
    assert_eq!(ed.text_style_target().unwrap().1.unwrap().weight, Some(700));
    type_str(&mut ed, "XY");
    let p = props(&ed, id);
    assert_eq!(p.styles_in(6..8).0.weight, 700);
    assert_eq!(p.styles_in(0..1).0.weight, 400);
    // Moving the caret drops a pending typing style.
    ed.set_text_selection(TextSel::caret(0));
    ed.text_style(&StyleEdit::Underline(true), FIT);
    ed.set_text_selection(TextSel::caret(1));
    assert_eq!(ed.text_style_target().unwrap().1, None);
    assert!(!ed.text_style(&StyleEdit::FontSize(0.0), FIT), "invalid values are refused");
}

#[test]
fn composition_shows_in_place_and_commits_as_one_step() {
    let (mut ed, id) = editor_with("ab");
    ed.begin_canvas_text(id, TextSel::caret(1));
    assert!(ed.text_set_compose("k", None, FIT));
    assert!(ed.text_set_compose("\u{304b}", Some(0), FIT));
    assert_eq!(content(&ed, id), "a\u{304b}b");
    assert_eq!(ed.text_compose(), Some(1..4));
    assert_eq!(ed.text_selection().unwrap(), TextSel::caret(1));
    assert!(ed.text_insert("\u{6f22}", FIT), "commit replaces the composed text");
    assert_eq!(content(&ed, id), "a\u{6f22}b");
    assert_eq!(ed.text_compose(), None);
    assert!(ed.text_undo());
    assert_eq!(content(&ed, id), "ab");
    // An emptied composition goes away.
    ed.text_set_compose("x", None, FIT);
    assert!(ed.text_set_compose("", None, FIT));
    assert_eq!((content(&ed, id).as_str(), ed.text_compose()), ("ab", None));
}

#[test]
fn panel_changes_during_the_session_are_undoable_in_it() {
    let (mut ed, id) = editor_with("ab");
    ed.begin_canvas_text(id, TextSel::caret(2));
    for size in [20.0, 24.0, 30.0] {
        let p = TextProps { font_size: size, ..props(&ed, id) };
        assert!(ed.update_text_edit(p, Size::new(20.0, 30.0)));
    }
    assert!(ed.text_undo(), "a dragged value is one step");
    assert_eq!(props(&ed, id).font_size, 16.0);
    assert!(!ed.text_undo());
}

#[test]
fn too_long_text_is_refused() {
    let (mut ed, id) = editor_with(&"x".repeat(MAX_TEXT_CHARS - 1));
    ed.begin_canvas_text(id, TextSel::caret(0));
    assert!(ed.text_insert("y", FIT));
    assert!(!ed.text_insert("z", FIT));
    assert!(!ed.text_insert("zz", FIT));
}
