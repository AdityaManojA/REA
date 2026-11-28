use super::*;
use kurbo::{Affine, Size};
use rf_model::{Document, NewNode, NodeId, NodeKind, Paint};
use rf_scene::world_bounds;

const NONE: Mods = Mods { shift: false, ctrl: false };
const SHIFT: Mods = Mods { shift: true, ctrl: false };
const CTRL: Mods = Mods { shift: false, ctrl: true };

/// Two filled 50x50 squares at (100,100) and (300,100); screen == world.
fn setup() -> (Input, NodeId, NodeId) {
    let mut doc = Document::new(1);
    let root = doc.root();
    let mut add = |x: f64, i: usize| {
        let mut n = NewNode::new(NodeKind::RoundedRectangle, "sq", Size::new(50.0, 50.0));
        n.transform = Affine::translate((x, 100.0));
        n.fills.push(Paint::Solid(Color { r: 1.0, g: 0.0, b: 0.0, a: 1.0 }));
        doc.insert(root, i, n).unwrap()
    };
    let (a, b) = (add(100.0, 0), add(300.0, 1));
    let view = Viewport { pan: Vec2::ZERO, zoom: 1.0 };
    (Input::new(Editor::new(doc), view), a, b)
}

fn drag(i: &mut Input, from: (f64, f64), to: (f64, f64), mods: Mods) {
    i.pointer_down(from.into(), Button::Left, mods);
    i.pointer_move(((from.0 + to.0) / 2.0, (from.1 + to.1) / 2.0).into());
    i.pointer_move(to.into());
    i.pointer_up(to.into(), Button::Left);
}

fn origin(i: &Input, id: NodeId) -> Point {
    world_bounds(i.editor.doc(), id).unwrap().origin()
}

#[test]
fn click_selects() {
    let (mut i, a, b) = setup();
    drag(&mut i, (120.0, 120.0), (120.0, 120.0), NONE);
    assert_eq!(i.editor.selection(), &[a]);
    drag(&mut i, (320.0, 120.0), (320.0, 120.0), SHIFT);
    assert_eq!(i.editor.selection(), &[a, b]);
    drag(&mut i, (10.0, 10.0), (10.0, 10.0), NONE);
    assert!(i.editor.selection().is_empty(), "click on empty canvas clears");
}

#[test]
fn drag_moves_with_one_undo_step() {
    let (mut i, a, _) = setup();
    drag(&mut i, (120.0, 120.0), (150.0, 140.0), NONE);
    assert_eq!(i.editor.selection(), &[a]);
    assert_eq!(origin(&i, a), Point::new(130.0, 120.0));
    assert!(i.title().contains("undo"));
    i.key(KeyIn::Char('z'), CTRL);
    assert_eq!(origin(&i, a), Point::new(100.0, 100.0));
    assert!(!i.editor.can_undo(), "the whole drag was one undo step");
    i.key(KeyIn::Char('z'), Mods { shift: true, ctrl: true });
    assert_eq!(origin(&i, a), Point::new(130.0, 120.0));
}

#[test]
fn drag_on_handle_resizes() {
    let (mut i, a, _) = setup();
    drag(&mut i, (120.0, 120.0), (120.0, 120.0), NONE);
    // Bottom-right handle at (150,150); grab 2 px off it.
    drag(&mut i, (152.0, 151.0), (172.0, 181.0), NONE);
    let b = world_bounds(i.editor.doc(), a).unwrap();
    assert!((b.x0 - 100.0).abs() < 1e-9 && (b.y0 - 100.0).abs() < 1e-9, "{b:?}");
    assert!((b.width() - 70.0).abs() < 1e-9 && (b.height() - 80.0).abs() < 1e-9, "{b:?}");
}

#[test]
fn marquee_selects() {
    let (mut i, a, b) = setup();
    drag(&mut i, (50.0, 50.0), (200.0, 200.0), NONE);
    assert_eq!(i.editor.selection(), &[a]);
    drag(&mut i, (250.0, 50.0), (400.0, 200.0), SHIFT);
    assert_eq!(i.editor.selection(), &[a, b]);
}

#[test]
fn marquee_and_draft_show_in_overlay() {
    let (mut i, _, _) = setup();
    i.pointer_down((10.0, 10.0).into(), Button::Left, NONE);
    i.pointer_move((40.0, 30.0).into());
    assert_eq!(i.overlay().marquee, Some(Rect::new(10.0, 10.0, 40.0, 30.0)));
    i.key(KeyIn::Escape, NONE);
    assert_eq!(i.overlay(), Overlay::default());
}

#[test]
fn escape_cancels_drag() {
    let (mut i, a, _) = setup();
    i.pointer_down((120.0, 120.0).into(), Button::Left, NONE);
    i.pointer_move((180.0, 160.0).into());
    assert!(i.editor.is_dragging());
    i.key(KeyIn::Escape, NONE);
    assert!(!i.editor.is_dragging());
    i.pointer_up((180.0, 160.0).into(), Button::Left);
    assert_eq!(origin(&i, a), Point::new(100.0, 100.0));
    assert!(!i.editor.can_undo());
}

#[test]
fn rectangle_tool_creates_one_node_and_returns_to_select() {
    let (mut i, _, _) = setup();
    let before = i.editor.doc().len();
    i.key(KeyIn::Char('r'), NONE);
    assert_eq!(i.tool, Tool::Rectangle);
    assert!(i.title().contains("Rectangle"));
    drag(&mut i, (500.0, 300.0), (420.0, 260.0), NONE);
    assert_eq!(i.editor.doc().len(), before + 1);
    assert_eq!(i.tool, Tool::Select);
    let id = i.editor.selection()[0];
    assert_eq!(world_bounds(i.editor.doc(), id).unwrap(), Rect::new(420.0, 260.0, 500.0, 300.0));
}

#[test]
fn delete_then_undo_restores() {
    let (mut i, a, _) = setup();
    let before = i.editor.doc().len();
    drag(&mut i, (120.0, 120.0), (120.0, 120.0), NONE);
    i.key(KeyIn::Delete, NONE);
    assert_eq!(i.editor.doc().len(), before - 1);
    i.key(KeyIn::Char('z'), CTRL);
    assert_eq!(i.editor.doc().len(), before);
    assert_eq!(origin(&i, a), Point::new(100.0, 100.0));
}

#[test]
fn space_drag_pans_instead_of_selecting() {
    let (mut i, a, _) = setup();
    i.space(true);
    drag(&mut i, (120.0, 120.0), (150.0, 130.0), NONE);
    i.space(false);
    assert!(i.editor.selection().is_empty());
    assert_eq!(i.view.pan, Vec2::new(30.0, 10.0));
    assert_eq!(origin(&i, a), Point::new(100.0, 100.0));
    // Middle drag pans too, whatever the tool.
    i.key(KeyIn::Char('r'), NONE);
    i.pointer_down((0.0, 0.0).into(), Button::Middle, NONE);
    i.pointer_move((5.0, 5.0).into());
    i.pointer_up((5.0, 5.0).into(), Button::Middle);
    assert_eq!(i.view.pan, Vec2::new(35.0, 15.0));
}

#[test]
fn sub_slop_drag_is_a_click() {
    let (mut i, a, _) = setup();
    drag(&mut i, (120.0, 120.0), (122.0, 122.0), NONE);
    assert_eq!(i.editor.selection(), &[a]);
    assert_eq!(origin(&i, a), Point::new(100.0, 100.0));
    assert!(!i.editor.can_undo());
}

#[test]
fn tolerance_scales_with_zoom() {
    let (mut i, a, _) = setup();
    i.view.zoom = 4.0;
    // Square spans screen 400..600. A filled shape needs the point inside; check
    // handle grab instead: bottom-right handle at screen (600,600), 5 px away grabs.
    drag(&mut i, (500.0, 500.0), (500.0, 500.0), NONE);
    assert_eq!(i.editor.selection(), &[a]);
    drag(&mut i, (605.0, 600.0), (645.0, 600.0), NONE);
    let b = world_bounds(i.editor.doc(), a).unwrap();
    assert!((b.width() - 60.0).abs() < 1e-9, "40 screen px = 10 world units: {b:?}");
}

#[test]
fn keys_nudge_fill_and_tools() {
    let (mut i, a, _) = setup();
    drag(&mut i, (120.0, 120.0), (120.0, 120.0), NONE);
    i.key(KeyIn::Right, NONE);
    i.key(KeyIn::Down, SHIFT);
    assert_eq!(origin(&i, a), Point::new(101.0, 110.0));
    i.key(KeyIn::Char('5'), NONE);
    let [r, g, b] = PALETTE[4];
    let want = Color { r: f32::from(r) / 255.0, g: f32::from(g) / 255.0, b: f32::from(b) / 255.0, a: 1.0 };
    assert_eq!(i.editor.doc().get(a).unwrap().fills, vec![Paint::Solid(want)]);
    for (c, t) in [('o', Tool::Ellipse), ('l', Tool::Line), ('v', Tool::Select)] {
        i.key(KeyIn::Char(c), NONE);
        assert_eq!(i.tool, t);
    }
    i.key(KeyIn::Char('r'), NONE);
    i.key(KeyIn::Escape, NONE);
    assert_eq!(i.tool, Tool::Select);
}

fn line_ends(i: &Input, id: NodeId) -> (Point, Point) {
    let t = rf_scene::world_transform(i.editor.doc(), id).unwrap();
    (t * Point::ORIGIN, t * Point::new(i.editor.doc().get(id).unwrap().size.width, 0.0))
}

fn near(a: Point, b: Point) -> bool {
    (a - b).hypot() < 1e-9
}

#[test]
fn line_tool_runs_from_press_to_release_any_direction() {
    for to in [(450.0, 260.0), (650.0, 260.0), (450.0, 400.0), (650.0, 400.0), (700.0, 300.0), (550.0, 500.0)] {
        let (mut i, _, _) = setup();
        i.key(KeyIn::Char('l'), NONE);
        let from = Point::new(550.0, 300.0);
        i.pointer_down(from, Button::Left, NONE);
        i.pointer_move(to.into());
        assert_eq!(i.overlay().draft, Some(Draft::Line(from, to.into())), "preview is the segment");
        i.pointer_up(to.into(), Button::Left);
        let id = i.editor.selection()[0];
        let (a, b) = line_ends(&i, id);
        assert!(near(a, from) && near(b, to.into()), "{to:?}: {a:?} -> {b:?}");
        assert_eq!(i.tool, Tool::Select);
    }
}

#[test]
fn shift_snaps_line_to_45_degrees() {
    let (mut i, _, _) = setup();
    i.key(KeyIn::Char('l'), NONE);
    let from = Point::new(500.0, 300.0);
    i.pointer_down(from, Button::Left, NONE);
    i.pointer_move((600.0, 290.0).into());
    i.set_mods(SHIFT); // pressed mid-drag
    let Some(Draft::Line(_, end)) = i.overlay().draft else { panic!("no line preview") };
    assert!((end.y - 300.0).abs() < 1e-9, "snapped to horizontal: {end:?}");
    i.pointer_move((560.0, 235.0).into());
    i.pointer_up((560.0, 235.0).into(), Button::Left);
    let (a, b) = line_ends(&i, i.editor.selection()[0]);
    assert!(near(a, from));
    let v = b - a;
    assert!((v.x + v.y).abs() < 1e-9 && v.x > 0.0, "45 degrees up-right: {v:?}");
}

#[test]
fn blur_forgets_held_modifiers_and_space() {
    let (mut i, a, _) = setup();
    i.set_mods(SHIFT);
    i.space(true);
    i.blur();
    drag(&mut i, (120.0, 120.0), (120.0, 120.0), NONE);
    assert_eq!(i.editor.selection(), &[a], "Space no longer pans");
    i.key(KeyIn::Char('l'), NONE);
    drag(&mut i, (500.0, 300.0), (600.0, 290.0), NONE);
    let (_, b) = line_ends(&i, i.editor.selection()[0]);
    assert!(near(b, Point::new(600.0, 290.0)), "Shift no longer snaps: {b:?}");
}

/// Artboard frame at (0,0) 800x600 containing the two squares of `setup`'s layout.
fn artboard() -> (Input, NodeId, NodeId) {
    let (i, a, _) = setup();
    let mut doc = i.editor.doc().clone();
    let root = doc.root();
    let mut f = NewNode::new(NodeKind::Frame, "Artboard", Size::new(800.0, 600.0));
    f.fills.push(Paint::Solid(Color { r: 1.0, g: 1.0, b: 1.0, a: 1.0 }));
    let f = doc.insert(root, 0, f).unwrap();
    doc.reparent(a, f, 0).unwrap();
    (Input::new(Editor::new(doc), i.view), f, a)
}

#[test]
fn drag_on_empty_artboard_is_a_marquee_not_a_move() {
    let (mut i, f, a) = artboard();
    drag(&mut i, (50.0, 50.0), (200.0, 200.0), NONE);
    assert_eq!(i.editor.selection(), &[a]);
    assert!(!i.editor.can_undo(), "nothing moved");
    assert_eq!(origin(&i, f), Point::ZERO);
    // Edge click selects the artboard; then dragging inside it moves it; a click inside deselects.
    drag(&mut i, (400.0, 1.0), (400.0, 1.0), NONE);
    assert_eq!(i.editor.selection(), &[f]);
    drag(&mut i, (400.0, 300.0), (420.0, 310.0), NONE);
    assert_eq!(origin(&i, f), Point::new(20.0, 10.0));
    drag(&mut i, (400.0, 300.0), (400.0, 300.0), NONE);
    assert!(i.editor.selection().is_empty());
    // A rectangle drawn on the artboard goes inside it.
    i.key(KeyIn::Char('r'), NONE);
    drag(&mut i, (500.0, 400.0), (560.0, 450.0), NONE);
    let r = i.editor.selection()[0];
    assert_eq!(i.editor.doc().get(r).unwrap().parent, Some(f));
    assert_eq!(world_bounds(i.editor.doc(), r).unwrap(), Rect::new(500.0, 400.0, 560.0, 450.0));
}

#[test]
fn escape_clears_selection_select_all_duplicate_and_title_zoom() {
    let (mut i, f, a) = artboard();
    let b = i.editor.doc().children(i.editor.doc().root())[1];
    i.key(KeyIn::Char('a'), CTRL);
    assert_eq!(i.editor.selection(), &[a, b], "children of artboards and loose nodes, not the artboard");
    assert!(!i.editor.selection().contains(&f));
    i.key(KeyIn::Escape, NONE);
    assert!(i.editor.selection().is_empty());
    drag(&mut i, (120.0, 120.0), (120.0, 120.0), NONE);
    i.key(KeyIn::Char('d'), CTRL);
    let copy = i.editor.selection()[0];
    assert_eq!(origin(&i, copy), Point::new(110.0, 110.0));
    i.key(KeyIn::Char('z'), CTRL);
    assert!(i.editor.doc().get(copy).is_none());
    assert!(i.title().contains("100%"), "{}", i.title());
    i.view.zoom = 2.5;
    assert!(i.title().contains("250%"), "{}", i.title());
}

#[test]
fn file_shortcuts_map_to_actions() {
    let both = Mods { shift: true, ctrl: true };
    let c = KeyIn::Char;
    assert_eq!(file_action(c('s'), CTRL), Some(FileAction::Save));
    assert_eq!(file_action(c('s'), both), Some(FileAction::SaveAs));
    assert_eq!(file_action(c('o'), CTRL), Some(FileAction::Open));
    assert_eq!(file_action(c('n'), CTRL), Some(FileAction::New));
    assert_eq!(file_action(c('e'), both), Some(FileAction::ExportPng));
    // Not mapped: no Ctrl, wrong Shift state, other keys.
    assert_eq!(file_action(c('s'), NONE), None);
    assert_eq!(file_action(c('s'), SHIFT), None);
    assert_eq!(file_action(c('o'), both), None);
    assert_eq!(file_action(c('n'), both), None);
    assert_eq!(file_action(c('e'), CTRL), None);
    assert_eq!(file_action(c('z'), CTRL), None);
    assert_eq!(file_action(KeyIn::Delete, CTRL), None);
}

#[test]
fn file_shortcuts_do_not_change_tool_or_document() {
    // The app handles these before `key`; if one reached `key` it must be inert, not 'o' = Ellipse.
    let (mut i, _, _) = setup();
    assert!(!i.key(KeyIn::Char('o'), CTRL));
    assert!(!i.key(KeyIn::Char('n'), CTRL));
    assert_eq!(i.tool, Tool::Select);
    assert!(!i.editor.is_dirty());
}

// ---- text ----

fn text_of(i: &Input, id: NodeId) -> (rf_model::TextProps, Size) {
    crate::text::text_props(&i.editor, id).unwrap()
}

#[test]
fn text_tool_click_makes_an_auto_width_box_and_opens_a_session() {
    let (mut i, _, _) = setup();
    i.key(KeyIn::Char('t'), NONE);
    assert_eq!(i.tool, Tool::Text);
    drag(&mut i, (500.0, 300.0), (500.0, 300.0), NONE);
    let [t] = i.editor.selection() else { panic!("one new node selected") };
    let t = *t;
    let (props, size) = text_of(&i, t);
    assert_eq!((props.content.as_str(), props.font_size), (crate::text::PLACEHOLDER, 24.0));
    assert!(crate::text::is_auto_width(&props, size));
    assert_eq!(world_bounds(i.editor.doc(), t).unwrap().origin(), Point::new(500.0, 300.0));
    assert_eq!(i.editor.text_editing(), Some(t));
    assert!(i.focus_text, "the panel's text field is asked to take the keyboard");
    assert_eq!(i.tool, Tool::Select);
}

#[test]
fn text_tool_drag_sets_the_wrap_width() {
    let (mut i, _, _) = setup();
    i.set_tool(Tool::Text);
    drag(&mut i, (620.0, 300.0), (500.0, 340.0), NONE);
    let t = i.editor.selection()[0];
    assert_eq!(text_of(&i, t).1.width, 120.0);
    assert_eq!(world_bounds(i.editor.doc(), t).unwrap().origin(), Point::new(500.0, 300.0));
}

#[test]
fn an_open_session_is_committed_before_a_canvas_click_selects_something_else() {
    let (mut i, a, _) = setup();
    i.set_tool(Tool::Text);
    drag(&mut i, (500.0, 300.0), (500.0, 300.0), NONE);
    let t = i.editor.selection()[0];
    let created = i.editor.can_undo();
    // Typing in the panel (what `Action::TextContent` does).
    assert!(crate::text::apply(&mut i.editor, t, rf_model::TextProps::new("Typed", 24.0)));
    drag(&mut i, (120.0, 120.0), (120.0, 120.0), NONE);
    assert_eq!(i.editor.selection(), &[a], "the click was not swallowed by the session");
    assert_eq!(i.editor.text_editing(), None);
    assert_eq!(text_of(&i, t).0.content, "Typed");
    // Undo: first the typing (one step), then the creation.
    assert!(created && i.editor.undo());
    assert_eq!(text_of(&i, t).0.content, crate::text::PLACEHOLDER);
    assert!(i.editor.undo());
    assert!(i.editor.doc().get(t).is_none());
}

#[test]
fn keys_and_tool_changes_commit_the_session_first() {
    let (mut i, _, _) = setup();
    i.set_tool(Tool::Text);
    drag(&mut i, (500.0, 300.0), (500.0, 300.0), NONE);
    let t = i.editor.selection()[0];
    crate::text::apply(&mut i.editor, t, rf_model::TextProps::new("x", 24.0));
    i.key(KeyIn::Char('z'), CTRL);
    assert_eq!(text_of(&i, t).0.content, crate::text::PLACEHOLDER, "Ctrl+Z undid the typing");
    assert!(i.editor.begin_text_edit(t));
    i.set_tool(Tool::Rectangle);
    assert_eq!(i.editor.text_editing(), None);
    // An emptied text node is deleted when its session is committed.
    assert!(i.editor.begin_text_edit(t));
    crate::text::apply(&mut i.editor, t, rf_model::TextProps::new("", 24.0));
    i.key(KeyIn::Escape, NONE);
    assert!(i.editor.doc().get(t).is_none());
}

#[test]
fn double_click_on_text_selects_it_and_asks_for_the_field() {
    let (mut i, a, _) = setup();
    i.set_tool(Tool::Text);
    drag(&mut i, (500.0, 300.0), (500.0, 300.0), NONE);
    let t = i.editor.selection()[0];
    i.focus_text = false;
    i.editor.clear_selection();
    // A double-click on a non-text node only selects it.
    drag(&mut i, (120.0, 120.0), (120.0, 120.0), NONE);
    drag(&mut i, (120.0, 120.0), (120.0, 120.0), NONE);
    assert_eq!(i.editor.selection(), &[a]);
    assert!(!i.focus_text);
    let inside = (505.0, 310.0);
    drag(&mut i, inside, inside, NONE);
    assert!(!i.focus_text, "a single click does not");
    drag(&mut i, inside, inside, NONE);
    assert_eq!(i.editor.selection(), &[t]);
    assert!(i.focus_text);
}

#[test]
fn status_shows_cursor_and_size_while_dragging() {
    let (mut i, _, _) = setup();
    assert_eq!(i.status(), None);
    i.set_tool(Tool::Rectangle);
    i.pointer_down((10.0, 20.0).into(), Button::Left, NONE);
    i.pointer_move((40.0, 60.0).into());
    assert_eq!(i.status().as_deref(), Some("X 40  Y 60   30 × 40"));
    i.pointer_up((40.0, 60.0).into(), Button::Left);
    assert_eq!(i.status(), None);
}
