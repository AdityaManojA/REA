//! Simulated input for on-canvas text editing: presses, drags and keys through `Input`, at
//! zoom, rotation and nesting, with the clipboard behind its test seam.

use super::*;
use crate::input::KeyIn;
use crate::clip::SystemClipboard;
use kurbo::{Affine, Size, Vec2};
use rf_model::{Color, Document, NewNode, NodeKind, NodeProps, Paint, TextProps};
use rf_scene::Viewport;
use std::cell::RefCell;
use std::rc::Rc;

const NONE: Mods = Mods { shift: false, ctrl: false, alt: false };
const SHIFT: Mods = Mods { shift: true, ctrl: false, alt: false };
const CTRL: Mods = Mods { shift: false, ctrl: true, alt: false };

/// A square at (300,100) and the text "Hello world" (20 px) at (100,100); screen == world.
fn setup() -> (Input, NodeId, NodeId) {
    let mut doc = Document::new(1);
    let page = doc.first_page();
    let mut sq = NewNode::new(NodeKind::RoundedRectangle, "sq", Size::new(50.0, 50.0));
    sq.transform = Affine::translate((300.0, 100.0));
    sq.fills.push(Paint::Solid(Color { r: 1.0, g: 0.0, b: 0.0, a: 1.0 }));
    let sq = doc.insert(page, 0, sq).unwrap();
    let t = text_node(&mut doc, page, "Hello world", Affine::translate((100.0, 100.0)));
    (Input::new(rf_editor::Editor::new(doc), Viewport { pan: Vec2::ZERO, zoom: 1.0 }), t, sq)
}

fn text_node(doc: &mut Document, parent: NodeId, s: &str, transform: Affine) -> NodeId {
    let props = TextProps::new(s, 20.0);
    let mut n = NewNode::new(NodeKind::Text, "t", rf_render::measure_text(&props, f64::INFINITY));
    n.transform = transform;
    n.props = NodeProps::Text(props);
    n.fills.push(Paint::Solid(Color { r: 0.0, g: 0.0, b: 0.0, a: 1.0 }));
    doc.insert(parent, 0, n).unwrap()
}

fn content(i: &Input, id: NodeId) -> String {
    crate::text::text_props(&i.editor, id).unwrap().0.content
}

fn sel(i: &Input) -> Range<usize> {
    i.editor.text_selection().unwrap().range()
}

/// Screen point of the caret at `c` (mid-height) in text node `id`.
fn caret_point(i: &Input, id: NodeId, c: usize) -> Point {
    with_node_layout(i.editor.doc(), id, |l, _, to_world| {
        let r = l.caret_rect(c, false);
        i.view.to_affine() * to_world * Point::new(r.x0, (r.y0 + r.y1) / 2.0)
    })
    .unwrap()
}

fn click(i: &mut Input, at: Point, mods: Mods) {
    i.pointer_down(at, Button::Left, mods);
    i.pointer_up(at, Button::Left);
}

fn key(i: &mut Input, k: TextKey, mods: Mods, cb: &mut Clipboard) -> Option<bool> {
    i.text_key(&k, mods, cb)
}

fn typ(i: &mut Input, s: &str, cb: &mut Clipboard) {
    for c in s.chars() {
        assert_eq!(key(i, TextKey::Text(c.to_string()), NONE, cb), Some(true));
    }
}

fn steps(ed: &mut rf_editor::Editor) -> usize {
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
fn text_tool_click_types_on_the_canvas_and_shortcuts_stay_quiet() {
    let (mut i, _, sq) = setup();
    let mut cb = Clipboard::new();
    i.editor.select_ids(&[sq], false);
    i.key(KeyIn::Char('t'), NONE);
    click(&mut i, Point::new(500.0, 300.0), NONE);
    let t = i.editor.canvas_text_node().expect("editing the new text");
    assert_eq!(i.editor.selection(), &[t]);
    assert_eq!(content(&i, t), "");
    assert_eq!(i.tool, Tool::Select);
    // Tool letters, digits, Space and Delete are text now, not shortcuts.
    typ(&mut i, "vtr0 ", &mut cb);
    assert_eq!(key(&mut i, TextKey::Backspace, NONE, &mut cb), Some(true));
    assert_eq!(content(&i, t), "vtr0");
    assert_eq!((i.tool, i.editor.selection()), (Tool::Select, &[t][..]));
    assert!(i.editor.doc().get(sq).is_some_and(|n| n.opacity == 1.0), "0 did not set opacity");
    assert_eq!(key(&mut i, TextKey::Left, NONE, &mut cb), Some(true));
    assert_eq!(rf_scene::world_bounds(i.editor.doc(), t).unwrap().origin(), Point::new(500.0, 300.0), "arrows move the caret, not the layer");
    // Ctrl keys the text does not use fall through (and then commit as usual).
    assert_eq!(key(&mut i, TextKey::Ctrl('s'), CTRL, &mut cb), None);
    assert_eq!(key(&mut i, TextKey::Escape, NONE, &mut cb), Some(true));
    assert_eq!(i.editor.canvas_text_node(), None);
    assert_eq!(i.editor.selection(), &[t], "Escape keeps the text selected");
    assert_eq!(content(&i, t), "vtr0");
    assert!(i.editor.undo());
    assert!(i.editor.doc().get(t).is_none(), "creating and typing were one step");
    assert_eq!(key(&mut i, TextKey::Text("x".into()), NONE, &mut cb), None, "not editing: not the text's key");
}

#[test]
fn a_new_text_left_empty_leaves_no_trace() {
    let (mut i, _, _) = setup();
    let mut cb = Clipboard::new();
    let before = steps(&mut i.editor);
    i.set_tool(Tool::Text);
    click(&mut i, Point::new(500.0, 300.0), NONE);
    let t = i.editor.canvas_text_node().unwrap();
    typ(&mut i, "a", &mut cb);
    key(&mut i, TextKey::Backspace, NONE, &mut cb);
    key(&mut i, TextKey::Escape, NONE, &mut cb);
    assert!(i.editor.doc().get(t).is_none());
    assert_eq!(steps(&mut i.editor), before);
    // A click elsewhere commits the same way.
    i.set_tool(Tool::Text);
    click(&mut i, Point::new(500.0, 300.0), NONE);
    let t = i.editor.canvas_text_node().unwrap();
    click(&mut i, Point::new(320.0, 120.0), NONE);
    assert!(i.editor.doc().get(t).is_none());
    assert_eq!(i.editor.selection().len(), 1, "the click selected the square");
}

#[test]
fn double_click_edits_with_the_caret_at_the_click_and_enter_selects_all() {
    let (mut i, t, sq) = setup();
    let after_hello = caret_point(&i, t, 5);
    click(&mut i, after_hello, NONE);
    click(&mut i, after_hello, NONE);
    assert_eq!(i.editor.canvas_text_node(), Some(t));
    assert_eq!(sel(&i), 5..5);
    // A click on the square commits and selects it.
    click(&mut i, Point::new(320.0, 120.0), NONE);
    assert_eq!((i.editor.canvas_text_node(), i.editor.selection()), (None, &[sq][..]));
    i.editor.select_ids(&[t], false);
    i.key(KeyIn::Enter, NONE);
    assert_eq!(i.editor.canvas_text_node(), Some(t));
    assert_eq!(sel(&i), 0..11);
}

#[test]
fn clicks_and_drags_place_and_select_at_any_zoom_rotation_and_nesting() {
    let mut doc = Document::new(1);
    let page = doc.first_page();
    let mut frame = NewNode::new(NodeKind::Frame, "f", Size::new(400.0, 400.0));
    frame.transform = Affine::translate((200.0, 50.0)) * Affine::rotate(0.4) * Affine::scale(1.5);
    let frame = doc.insert(page, 0, frame).unwrap();
    let t = text_node(&mut doc, frame, "abcdef ghij", Affine::translate((40.0, 30.0)) * Affine::rotate(1.1));
    let view = Viewport { pan: Vec2::new(-70.0, 25.0), zoom: 1.7 };
    let mut i = Input::new(rf_editor::Editor::new(doc), view);
    assert!(i.begin_text_at(t, None));
    // A press on a caret position puts the caret there; a drag selects to the pointer.
    for c in [0, 3, 6, 11] {
        let at = caret_point(&i, t, c);
        click(&mut i, at, NONE);
        assert_eq!(sel(&i), c..c, "click at {c}");
    }
    i.pointer_down(caret_point(&i, t, 1), Button::Left, NONE);
    i.pointer_move(caret_point(&i, t, 2));
    i.pointer_move(caret_point(&i, t, 4));
    i.pointer_up(caret_point(&i, t, 4), Button::Left);
    assert_eq!(sel(&i), 1..4);
    assert_eq!(i.editor.text_selection().unwrap().focus, 4);
    // Shift+click extends from the anchor.
    std::thread::sleep(MULTI_CLICK + Duration::from_millis(20));
    let at = caret_point(&i, t, 9);
    click(&mut i, at, SHIFT);
    assert_eq!(sel(&i), 1..9);
    assert_eq!(i.editor.canvas_text_node(), Some(t), "all of that inside the text");
    // The caret's screen rect (for the input method) sits at the caret.
    let r = i.text_caret_rect().unwrap();
    assert!(r.contains(caret_point(&i, t, 9)) || r.inflate(1.0, 1.0).contains(caret_point(&i, t, 9)), "{r:?}");
}

#[test]
fn double_click_selects_a_word_and_triple_click_a_paragraph() {
    let mut doc = Document::new(1);
    let page = doc.first_page();
    let t = text_node(&mut doc, page, "one two\nthree four", Affine::translate((100.0, 100.0)));
    let mut i = Input::new(rf_editor::Editor::new(doc), Viewport { pan: Vec2::ZERO, zoom: 1.0 });
    i.begin_text_at(t, None);
    let in_two = caret_point(&i, t, 5);
    click(&mut i, in_two, NONE);
    assert_eq!(sel(&i), 5..5);
    click(&mut i, in_two, NONE);
    assert_eq!(sel(&i), 4..7, "the word");
    click(&mut i, in_two, NONE);
    assert_eq!(sel(&i), 0..7, "the paragraph");
    // A double-click drag extends by words.
    std::thread::sleep(MULTI_CLICK + Duration::from_millis(20));
    let in_three = caret_point(&i, t, 10);
    click(&mut i, in_three, NONE);
    i.pointer_down(in_three, Button::Left, NONE);
    i.pointer_move(caret_point(&i, t, 16));
    i.pointer_up(caret_point(&i, t, 16), Button::Left);
    assert_eq!(sel(&i), 8..18);
}

#[test]
fn keyboard_moves_selects_and_deletes() {
    let (mut i, t, _) = setup();
    let mut cb = Clipboard::new();
    i.begin_text_at(t, Some(caret_point(&i, t, 5)));
    let mut k = |i: &mut Input, k: TextKey, m: Mods| assert_eq!(key(i, k, m, &mut cb), Some(true));
    k(&mut i, TextKey::Right, NONE);
    assert_eq!(sel(&i), 6..6);
    k(&mut i, TextKey::Right, SHIFT);
    k(&mut i, TextKey::Right, SHIFT);
    assert_eq!(sel(&i), 6..8);
    k(&mut i, TextKey::Left, NONE);
    assert_eq!(sel(&i), 6..6, "Left collapses a selection to its start");
    k(&mut i, TextKey::End, SHIFT);
    assert_eq!(sel(&i), 6..11);
    k(&mut i, TextKey::Home, NONE);
    assert_eq!(sel(&i), 0..0);
    k(&mut i, TextKey::Right, CTRL);
    assert_eq!(sel(&i), 5..5);
    k(&mut i, TextKey::End, CTRL);
    assert_eq!(sel(&i), 11..11);
    k(&mut i, TextKey::Home, Mods { shift: true, ctrl: true, alt: false });
    assert_eq!(sel(&i), 0..11);
    k(&mut i, TextKey::Ctrl('a'), CTRL);
    assert_eq!(sel(&i), 0..11);
    k(&mut i, TextKey::End, NONE);
    k(&mut i, TextKey::Backspace, CTRL);
    assert_eq!(content(&i, t), "Hello ");
    k(&mut i, TextKey::Enter, NONE);
    k(&mut i, TextKey::Text("x".into()), NONE);
    assert_eq!(content(&i, t), "Hello \nx");
    k(&mut i, TextKey::Up, NONE);
    assert_eq!(sel(&i), 1..1, "up a line at the same x");
    k(&mut i, TextKey::Down, NONE);
    assert_eq!(sel(&i), 8..8);
    k(&mut i, TextKey::Home, CTRL);
    k(&mut i, TextKey::Delete, NONE);
    k(&mut i, TextKey::Delete, CTRL);
    assert_eq!(content(&i, t), "x", "Ctrl+Delete: to the next word's start");
    k(&mut i, TextKey::Tab, NONE);
    assert_eq!(content(&i, t), "x", "Tab types nothing");
}

#[test]
fn in_session_undo_then_one_document_step() {
    let (mut i, t, _) = setup();
    let mut cb = Clipboard::new();
    let base = steps(&mut i.editor);
    i.begin_text_at(t, Some(caret_point(&i, t, 11)));
    typ(&mut i, " and more", &mut cb);
    assert_eq!(key(&mut i, TextKey::Ctrl('z'), CTRL, &mut cb), Some(true));
    assert_eq!(content(&i, t), "Hello world and");
    key(&mut i, TextKey::Ctrl('y'), CTRL, &mut cb);
    assert_eq!(content(&i, t), "Hello world and more");
    key(&mut i, TextKey::Ctrl('z'), CTRL, &mut cb);
    key(&mut i, TextKey::Ctrl('z'), Mods { shift: true, ctrl: true, alt: false }, &mut cb);
    assert_eq!(content(&i, t), "Hello world and more", "Ctrl+Shift+Z redoes");
    key(&mut i, TextKey::Escape, NONE, &mut cb);
    assert_eq!(steps(&mut i.editor), base + 1);
    assert!(i.editor.undo());
    assert_eq!(content(&i, t), "Hello world");
}

/// The system clipboard for tests: shared text.
struct Shared(Rc<RefCell<Option<String>>>);

impl SystemClipboard for Shared {
    fn get_text(&mut self) -> Option<String> {
        self.0.borrow().clone()
    }
    fn set_text(&mut self, text: &str) -> bool {
        *self.0.borrow_mut() = Some(text.to_owned());
        true
    }
}

#[test]
fn cut_copy_and_paste_plain_text() {
    let (mut i, t, sq) = setup();
    let os = Rc::new(RefCell::new(None));
    let mut cb = Clipboard::with_system(Box::new(Shared(os.clone())));
    i.begin_text_at(t, Some(caret_point(&i, t, 0)));
    assert_eq!(key(&mut i, TextKey::Ctrl('c'), CTRL, &mut cb), Some(false), "nothing selected: nothing copied");
    assert_eq!(*os.borrow(), None);
    key(&mut i, TextKey::End, SHIFT, &mut cb);
    key(&mut i, TextKey::Left, Mods { shift: true, ctrl: true, alt: false }, &mut cb);
    assert_eq!(sel(&i), 0..6);
    key(&mut i, TextKey::Ctrl('x'), CTRL, &mut cb);
    assert_eq!((os.borrow().as_deref(), content(&i, t).as_str()), (Some("Hello "), "world"));
    key(&mut i, TextKey::End, NONE, &mut cb);
    key(&mut i, TextKey::Ctrl('v'), CTRL, &mut cb);
    assert_eq!(content(&i, t), "worldHello ");
    // Text from other programs: CRLF becomes a line break, control characters go.
    *os.borrow_mut() = Some("a\r\nb\u{7}c".into());
    key(&mut i, TextKey::Ctrl('v'), CTRL, &mut cb);
    assert_eq!(content(&i, t), "worldHello a\nbc");
    // Copied layers are not pasted into the text.
    i.end_text_edit();
    i.editor.select_ids(&[sq], false);
    assert!(crate::clip::copy(&mut i, &mut cb, false));
    i.begin_text_at(t, None);
    assert_eq!(key(&mut i, TextKey::Ctrl('v'), CTRL, &mut cb), Some(false));
    assert_eq!(content(&i, t), "worldHello a\nbc");
}

#[test]
fn ctrl_b_i_u_style_the_selection() {
    let (mut i, t, _) = setup();
    let mut cb = Clipboard::new();
    i.begin_text_at(t, Some(caret_point(&i, t, 0)));
    key(&mut i, TextKey::Right, Mods { shift: true, ctrl: true, alt: false }, &mut cb);
    for c in ['b', 'i', 'u'] {
        key(&mut i, TextKey::Ctrl(c), CTRL, &mut cb);
    }
    let p = crate::text::text_props(&i.editor, t).unwrap().0;
    let (s, mixed) = p.styles_in(0..5);
    assert!(s.weight == 700 && s.italic && s.underline && !mixed.any());
    assert_eq!(p.styles_in(6..11).0.weight, 400);
    key(&mut i, TextKey::Ctrl('b'), CTRL, &mut cb);
    assert_eq!(crate::text::text_props(&i.editor, t).unwrap().0.styles_in(0..5).0.weight, 400, "toggles back");
    // Over a mixed selection Ctrl+B makes it all bold.
    key(&mut i, TextKey::Ctrl('z'), CTRL, &mut cb);
    key(&mut i, TextKey::Ctrl('a'), CTRL, &mut cb);
    key(&mut i, TextKey::Ctrl('b'), CTRL, &mut cb);
    let p = crate::text::text_props(&i.editor, t).unwrap().0;
    assert!(!p.styles_in(0..11).1.weight && p.styles_in(0..11).0.weight == 700);
}

#[test]
fn input_method_composes_in_place() {
    let (mut i, t, _) = setup();
    i.begin_text_at(t, Some(caret_point(&i, t, 5)));
    assert_eq!(i.text_ime(&ImeIn::Preedit("ni".into(), Some(2))), Some(true));
    assert_eq!(content(&i, t), "Helloni world");
    assert_eq!(i.text_marks(Instant::now()).unwrap().compose, Some(5..7));
    i.text_ime(&ImeIn::Preedit("\u{4f60}".into(), None));
    i.text_ime(&ImeIn::Commit("\u{4f60}".into()));
    assert_eq!(content(&i, t), "Hello\u{4f60} world");
    assert_eq!(i.text_marks(Instant::now()).unwrap().compose, None);
    i.end_text_edit();
    assert_eq!(i.text_ime(&ImeIn::Commit("x".into())), None, "not editing");
}

#[test]
fn caret_blinks_and_pans_keep_the_edit() {
    let (mut i, t, _) = setup();
    i.begin_text_at(t, None);
    let now = Instant::now();
    let m = i.text_marks(now).unwrap();
    assert!(m.caret_visible && m.selection == (0..11) && m.node == t);
    assert!(!i.text_marks(now + BLINK + Duration::from_millis(10)).unwrap().caret_visible);
    assert!(i.text_marks(now + BLINK * 2 + Duration::from_millis(10)).unwrap().caret_visible);
    let next = i.next_blink(now).unwrap();
    assert!(next > now && next <= now + BLINK + Duration::from_millis(5));
    // Middle-button and Space panning leave the edit open.
    let pan = i.view.pan;
    i.pointer_down(Point::new(600.0, 600.0), Button::Middle, NONE);
    i.pointer_move(Point::new(620.0, 600.0));
    i.pointer_up(Point::new(620.0, 600.0), Button::Middle);
    assert_eq!(i.view.pan, pan + Vec2::new(20.0, 0.0));
    assert_eq!(i.editor.canvas_text_node(), Some(t));
    i.end_text_edit();
    assert!(i.text_marks(now).is_none() && i.next_blink(now).is_none());
}

#[test]
fn winit_keys_map_to_text_keys() {
    use winit::keyboard::SmolStr;
    let ch = |s: &str| Key::Character(SmolStr::new(s));
    assert_eq!(TextKey::from_winit(&ch("a"), Some("a"), NONE), Some(TextKey::Text("a".into())));
    assert_eq!(TextKey::from_winit(&ch("A"), Some("\u{1}"), CTRL), Some(TextKey::Ctrl('a')));
    let altgr = Mods { shift: false, ctrl: true, alt: true };
    assert_eq!(TextKey::from_winit(&ch("@"), Some("@"), altgr), Some(TextKey::Text("@".into())), "AltGr types");
    assert_eq!(TextKey::from_winit(&Key::Dead(Some('\u{301}')), None, NONE), None, "a dead key waits for the next");
    assert_eq!(TextKey::from_winit(&ch("\u{e9}"), Some("\u{e9}"), NONE), Some(TextKey::Text("\u{e9}".into())));
    assert_eq!(TextKey::from_winit(&Key::Named(NamedKey::Space), Some(" "), NONE), Some(TextKey::Text(" ".into())));
    assert_eq!(TextKey::from_winit(&Key::Named(NamedKey::Space), Some(" "), CTRL), None);
    assert_eq!(TextKey::from_winit(&Key::Named(NamedKey::Backspace), Some("\u{8}"), NONE), Some(TextKey::Backspace));
    assert_eq!(TextKey::from_winit(&Key::Named(NamedKey::Process), Some("a"), NONE), None);
    assert_eq!(TextKey::from_winit(&Key::Named(NamedKey::F5), None, NONE), None);
    assert_eq!(TextKey::from_winit(&Key::Named(NamedKey::Home), None, SHIFT), Some(TextKey::Home));
}

#[test]
fn paragraph_and_paste_helpers() {
    assert_eq!(paragraph_at("ab\ncd\nef", 4), 3..5);
    assert_eq!(paragraph_at("ab\ncd", 0), 0..2);
    assert_eq!(paragraph_at("ab\n", 3), 3..3);
    assert_eq!(clean_paste("a\rb\r\nc\td\u{0}"), "a\nb\nc\td");
}
