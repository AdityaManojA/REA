use super::*;
use kurbo::{Affine, Size};
use rf_model::{Color, Document, NewNode, NodeId, NodeKind, Paint};
use rf_scene::world_bounds;

const NONE: Mods = Mods { shift: false, ctrl: false, alt: false };
const SHIFT: Mods = Mods { shift: true, ctrl: false, alt: false };
const CTRL: Mods = Mods { shift: false, ctrl: true, alt: false };

/// Two filled 50x50 squares at (100,100) and (300,100); screen == world.
fn setup() -> (Input, NodeId, NodeId) {
    let mut doc = Document::new(1);
    let root = doc.first_page();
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
    i.opts.snap_objects = false; // b's centre line is 5 px away; snapping has its own tests
    drag(&mut i, (120.0, 120.0), (150.0, 140.0), NONE);
    assert_eq!(i.editor.selection(), &[a]);
    assert_eq!(origin(&i, a), Point::new(130.0, 120.0));
    assert!(i.title().contains("undo"));
    i.key(KeyIn::Char('z'), CTRL);
    assert_eq!(origin(&i, a), Point::new(100.0, 100.0));
    assert!(!i.editor.can_undo(), "the whole drag was one undo step");
    i.key(KeyIn::Char('z'), Mods { shift: true, ctrl: true, alt: false });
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
    // Digits set layer opacity: 5 = 50%, 0 = 100%; one undo step each.
    let fills = i.editor.doc().get(a).unwrap().fills.clone();
    i.key(KeyIn::Char('5'), NONE);
    assert_eq!(i.editor.doc().get(a).unwrap().opacity, 0.5);
    assert_eq!(i.editor.doc().get(a).unwrap().fills, fills, "digits no longer change the fill");
    i.key(KeyIn::Char('0'), NONE);
    assert_eq!(i.editor.doc().get(a).unwrap().opacity, 1.0);
    assert!(i.editor.undo());
    assert_eq!(i.editor.doc().get(a).unwrap().opacity, 0.5);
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
    let root = doc.first_page();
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
    let b = i.editor.doc().children(i.editor.doc().first_page())[1];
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
    let both = Mods { shift: true, ctrl: true, alt: false };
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
    assert_eq!((props.content.as_str(), props.font_size), ("", 24.0));
    assert!(crate::text::is_auto_width(&props, size));
    assert_eq!(world_bounds(i.editor.doc(), t).unwrap().origin(), Point::new(500.0, 300.0));
    assert_eq!(i.editor.canvas_text_node(), Some(t), "typing goes to the canvas");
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
    // Undo: the creation with its typing, one step.
    assert!(created && i.editor.undo());
    assert!(i.editor.doc().get(t).is_none());
}

#[test]
fn keys_and_tool_changes_commit_the_session_first() {
    let (mut i, _, _) = setup();
    let t = crate::text::create_with(&mut i.editor, Point::new(500.0, 300.0), "Text");
    assert!(i.editor.begin_text_edit(t));
    crate::text::apply(&mut i.editor, t, rf_model::TextProps::new("x", 24.0));
    i.key(KeyIn::Char('z'), CTRL);
    assert_eq!(text_of(&i, t).0.content, "Text", "Ctrl+Z undid the typing");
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
fn double_click_on_text_edits_it_on_the_canvas() {
    let (mut i, a, _) = setup();
    let t = crate::text::create_with(&mut i.editor, Point::new(500.0, 300.0), "Text");
    i.editor.clear_selection();
    // A double-click on a non-text node only selects it.
    drag(&mut i, (120.0, 120.0), (120.0, 120.0), NONE);
    drag(&mut i, (120.0, 120.0), (120.0, 120.0), NONE);
    assert_eq!(i.editor.selection(), &[a]);
    assert_eq!(i.editor.canvas_text_node(), None);
    let inside = (505.0, 310.0);
    drag(&mut i, inside, inside, NONE);
    assert_eq!(i.editor.canvas_text_node(), None, "a single click does not");
    drag(&mut i, inside, inside, NONE);
    assert_eq!(i.editor.selection(), &[t]);
    assert_eq!(i.editor.canvas_text_node(), Some(t));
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

// ---- daily-use basics: depth, Alt-drag, keys ----

const ALT: Mods = Mods { shift: false, ctrl: false, alt: true };

/// `setup`'s squares a and b grouped as G, plus a loose square c at (100,300). Nothing
/// selected; no undo history.
fn grouped() -> (Input, NodeId, NodeId, NodeId, NodeId) {
    let (mut i, a, b) = setup();
    i.editor.select_ids(&[a, b], false);
    let g = i.editor.group_selection().unwrap();
    let mut doc = i.editor.doc().clone();
    let root = doc.first_page();
    let mut n = NewNode::new(NodeKind::RoundedRectangle, "c", Size::new(50.0, 50.0));
    n.transform = Affine::translate((100.0, 300.0));
    n.fills.push(Paint::Solid(Color { r: 0.0, g: 0.0, b: 1.0, a: 1.0 }));
    let c = doc.insert(root, 1, n).unwrap();
    (Input::new(Editor::new(doc), i.view), g, a, b, c)
}

fn click_at(i: &mut Input, at: (f64, f64), mods: Mods) {
    drag(i, at, at, mods);
}

#[test]
fn click_selects_the_group_double_click_enters_ctrl_click_goes_deep() {
    let (mut i, g, a, b, c) = grouped();
    click_at(&mut i, (120.0, 120.0), NONE);
    assert_eq!(i.editor.selection(), &[g], "a group is selected as a whole");
    assert_eq!(i.scope(), None);
    click_at(&mut i, (120.0, 120.0), NONE); // second click of a double-click
    assert_eq!(i.editor.selection(), &[a], "double-click steps in");
    assert_eq!(i.scope(), Some(g));
    assert_eq!(i.scope_bounds(), Some(Rect::new(100.0, 100.0, 350.0, 150.0)), "outline of the entered group");
    i.last_click = None;
    click_at(&mut i, (320.0, 120.0), NONE);
    assert_eq!(i.editor.selection(), &[b], "inside the entered group: its children");
    click_at(&mut i, (120.0, 320.0), NONE);
    assert_eq!(i.editor.selection(), &[c], "outside it: back to the top level");
    assert_eq!(i.scope(), None);
    click_at(&mut i, (320.0, 120.0), CTRL);
    assert_eq!(i.editor.selection(), &[b], "Ctrl+click: the deepest layer");
    // Esc steps out to the group, then deselects.
    i.key(KeyIn::Escape, NONE);
    assert_eq!(i.editor.selection(), &[g]);
    i.key(KeyIn::Escape, NONE);
    assert!(i.editor.selection().is_empty());
    assert!(!i.editor.can_undo(), "selection only");
}

#[test]
fn enter_steps_in_and_shift_enter_steps_out() {
    let (mut i, g, a, b, _) = grouped();
    click_at(&mut i, (120.0, 120.0), NONE);
    i.pointer_move((10.0, 10.0).into()); // cursor over nothing: Enter takes all children
    i.key(KeyIn::Enter, NONE);
    assert_eq!(i.editor.selection(), &[a, b]);
    i.key(KeyIn::Enter, Mods { shift: true, ..NONE });
    assert_eq!(i.editor.selection(), &[g]);
    i.pointer_move((320.0, 120.0).into());
    i.key(KeyIn::Enter, NONE);
    assert_eq!(i.editor.selection(), &[b], "the child under the cursor");
    // On a text node Enter edits it on the canvas.
    let t = crate::text::create_with(&mut i.editor, Point::new(500.0, 500.0), "Text");
    i.editor.select_ids(&[t], false);
    i.key(KeyIn::Enter, NONE);
    assert_eq!(i.editor.canvas_text_node(), Some(t));
}

#[test]
fn marquee_takes_the_entered_level_and_ctrl_marquee_any_depth() {
    let (mut i, g, a, b, _) = grouped();
    drag(&mut i, (50.0, 50.0), (200.0, 200.0), NONE);
    assert_eq!(i.editor.selection(), &[g], "top level: the group as a whole");
    drag(&mut i, (50.0, 50.0), (200.0, 200.0), CTRL);
    assert_eq!(i.editor.selection(), &[a], "Ctrl: the touched layer itself");
    // a is selected, so G is entered: the marquee picks G's children only.
    drag(&mut i, (250.0, 50.0), (400.0, 400.0), NONE);
    assert_eq!(i.editor.selection(), &[b], "c is outside the entered group");
}

#[test]
fn tab_cycles_siblings_in_layers_list_order() {
    let (mut i, g, a, b, c) = grouped();
    click_at(&mut i, (120.0, 320.0), NONE); // c: front-most root child
    i.key(KeyIn::Tab, NONE);
    assert_eq!(i.editor.selection(), &[g], "down the list");
    i.key(KeyIn::Tab, NONE);
    assert_eq!(i.editor.selection(), &[c], "wraps around");
    i.key(KeyIn::Tab, SHIFT);
    assert_eq!(i.editor.selection(), &[g]);
    i.editor.select_ids(&[a], false);
    i.key(KeyIn::Tab, NONE);
    assert_eq!(i.editor.selection(), &[b], "siblings inside a group");
}

#[test]
fn alt_drag_duplicates_and_is_one_undo_step() {
    let (mut i, a, _) = setup();
    i.opts.snap_objects = false; // b's centre line is 5 px away; snapping has its own tests
    let before = i.editor.doc().len();
    drag(&mut i, (120.0, 120.0), (150.0, 140.0), ALT);
    assert_eq!(i.editor.doc().len(), before + 1);
    assert_eq!(origin(&i, a), Point::new(100.0, 100.0), "the original stays");
    let copy = i.editor.selection()[0];
    assert_ne!(copy, a);
    assert_eq!(origin(&i, copy), Point::new(130.0, 120.0));
    i.key(KeyIn::Char('z'), CTRL);
    assert_eq!(i.editor.doc().len(), before);
    assert!(!i.editor.can_undo(), "copy and move were one step");
    // Esc mid-drag drops the copy.
    i.pointer_down((120.0, 120.0).into(), Button::Left, ALT);
    i.pointer_move((180.0, 160.0).into());
    assert_eq!(i.editor.doc().len(), before + 1);
    i.key(KeyIn::Escape, NONE);
    i.pointer_up((180.0, 160.0).into(), Button::Left);
    assert_eq!(i.editor.doc().len(), before);
    assert!(!i.editor.can_undo());
    // A plain Alt-click only selects.
    click_at(&mut i, (320.0, 120.0), ALT);
    assert_eq!(i.editor.doc().len(), before);
}

#[test]
fn shift_resize_keeps_the_ratio_alt_from_the_centre() {
    let (mut i, a, _) = setup();
    click_at(&mut i, (120.0, 120.0), NONE);
    drag(&mut i, (151.0, 151.0), (171.0, 201.0), SHIFT);
    assert_eq!(world_bounds(i.editor.doc(), a).unwrap(), Rect::new(100.0, 100.0, 200.0, 200.0));
    // Alt pressed mid-drag re-applies the resize about the centre.
    i.pointer_down((201.0, 150.0).into(), Button::Left, NONE);
    i.pointer_move((211.0, 150.0).into());
    i.set_mods(ALT);
    i.pointer_up((211.0, 150.0).into(), Button::Left);
    assert_eq!(world_bounds(i.editor.doc(), a).unwrap(), Rect::new(90.0, 100.0, 210.0, 200.0));
}

#[test]
fn arrange_keys_align_flip_restack_and_group() {
    let (mut i, a, b) = setup();
    let n = |i: &Input| i.editor.doc().children(i.editor.doc().first_page()).to_vec();
    // b is 20 lower, then align tops.
    i.editor.select_ids(&[b], false);
    i.key(KeyIn::Down, Mods { shift: true, ..NONE });
    i.key(KeyIn::Down, Mods { shift: true, ..NONE });
    i.editor.select_ids(&[a, b], false);
    i.key(KeyIn::Char('w'), ALT);
    assert_eq!(origin(&i, b).y, 100.0);
    i.key(KeyIn::Char('d'), ALT);
    assert_eq!(origin(&i, a).x, 300.0, "right edges");
    // Flip, restack, group, ungroup: one undo step each.
    let mut steps = 0;
    let undo_count = |i: &mut Input| {
        let mut k = 0;
        while i.editor.undo() {
            k += 1;
        }
        for _ in 0..k {
            i.editor.redo();
        }
        k
    };
    let base = undo_count(&mut i);
    i.editor.select_ids(&[a], false);
    i.key(KeyIn::Char('h'), SHIFT);
    steps += 1;
    i.key(KeyIn::Char('['), NONE); // already at the back: nothing
    i.key(KeyIn::Char(']'), NONE);
    steps += 1;
    assert_eq!(n(&i), vec![b, a]);
    i.key(KeyIn::Char('['), CTRL);
    steps += 1;
    assert_eq!(n(&i), vec![a, b]);
    i.editor.select_ids(&[a, b], false);
    i.key(KeyIn::Char('g'), CTRL);
    steps += 1;
    let g = i.editor.selection()[0];
    assert_eq!(i.editor.doc().children(g), &[a, b]);
    i.key(KeyIn::Char('g'), Mods { shift: true, ..CTRL });
    steps += 1;
    assert_eq!(n(&i), vec![a, b]);
    assert_eq!(undo_count(&mut i), base + steps);
    assert_eq!(i.tool, Tool::Select, "Shift+H, Shift+V are not tool keys");
}

#[test]
fn group_across_parents_is_refused_with_a_notice() {
    let (mut i, _, a) = artboard();
    let b = i.editor.doc().children(i.editor.doc().first_page())[1];
    i.editor.select_ids(&[a, b], false);
    let doc = i.editor.doc().clone();
    i.key(KeyIn::Char('g'), CTRL);
    assert_eq!(i.editor.doc(), &doc);
    assert_eq!(i.status().as_deref(), Some("Can only group layers that share a parent"));
    click_at(&mut i, (10.0, 10.0), NONE);
    assert_eq!(i.status(), None, "the next input clears it");
}

#[test]
fn command_keys_map_without_collisions() {
    let m = |ctrl, shift, alt| Mods { shift, ctrl, alt };
    let c = KeyIn::Char;
    assert_eq!(app_command(c('c'), CTRL), Some(AppCommand::Copy));
    assert_eq!(app_command(c('x'), CTRL), Some(AppCommand::Cut));
    assert_eq!(app_command(c('v'), CTRL), Some(AppCommand::Paste));
    assert_eq!(app_command(c('v'), m(true, true, false)), Some(AppCommand::PasteInPlace));
    use crate::ui::Action;
    let zoom = |k, mods| crate::commands::app_key(k, mods);
    assert_eq!(zoom(c('0'), CTRL), Some(Action::Zoom100));
    assert_eq!(zoom(c('1'), CTRL), Some(Action::Fit));
    assert_eq!(zoom(c('='), CTRL), Some(Action::ZoomIn));
    assert_eq!(zoom(c('+'), m(true, true, false)), Some(Action::ZoomIn));
    assert_eq!(zoom(c('-'), CTRL), Some(Action::ZoomOut));
    assert_eq!(app_command(c('v'), NONE), None);
    assert_eq!(app_command(c('1'), NONE), None, "digits set layer opacity");
    assert_eq!(edit_command(c('a'), ALT), Some(EditCmd::Align(rf_editor::AlignMode::Left)));
    assert_eq!(edit_command(c('h'), m(false, true, true)), Some(EditCmd::Distribute(rf_editor::Axis::Horizontal)));
    // Old keys keep their meaning.
    for (k, mods) in [(c('a'), CTRL), (c('v'), NONE), (c('h'), NONE), (c('s'), CTRL), (c('z'), CTRL), (c('d'), NONE)] {
        assert_eq!(edit_command(k, mods), None, "{k:?} {mods:?}");
    }
    // Every key maps to at most one of: file action, app command, edit command.
    let keys = "acdghsvwxz01=-[]".chars().map(c);
    for k in keys {
        for bits in 0..8 {
            let mods = m(bits & 1 != 0, bits & 2 != 0, bits & 4 != 0);
            let n = [file_action(k, mods).is_some(), app_command(k, mods).is_some(), edit_command(k, mods).is_some()];
            assert!(n.iter().filter(|x| **x).count() <= 1, "{k:?} {mods:?}");
        }
    }
}

/// Frame, polygon and star tools; Shift and Alt while drawing shapes.
mod shape_tools;
mod snapping;
/// Nested frames on the canvas: selection depth, dropping layers into frames, clipping.
mod structure;
/// Auto layout on the canvas: Shift+A, drag to reorder, Ctrl-drop.
mod layout;

#[test]
fn dragging_from_outside_a_corner_rotates_about_the_centre_in_one_step() {
    let (mut i, a, _) = setup();
    i.editor.select_ids(&[a], false);
    // The square is 100..150; its centre (125,125). From outside the bottom-right corner to
    // outside the bottom-left one is a quarter turn clockwise.
    drag(&mut i, (160.0, 160.0), (90.0, 160.0), NONE);
    let turn = |i: &Input| {
        let c = i.editor.doc().get(a).unwrap().transform.as_coeffs();
        c[1].atan2(c[0]).to_degrees()
    };
    assert!((turn(&i) - 90.0).abs() < 1e-6, "{}", turn(&i));
    let b = world_bounds(i.editor.doc(), a).unwrap();
    assert!((b.center() - Point::new(125.0, 125.0)).hypot() < 1e-6, "{b:?}");
    i.key(KeyIn::Char('z'), CTRL);
    assert!(turn(&i).abs() < 1e-9 && !i.editor.can_undo());
    // Shift snaps to 15 degree steps.
    drag(&mut i, (160.0, 160.0), (150.0, 172.0), SHIFT);
    assert!((turn(&i) - 15.0).abs() < 1e-6, "{}", turn(&i));
}

#[test]
fn the_origin_handle_moves_the_centre_of_rotation_until_the_selection_changes() {
    let (mut i, a, b) = setup();
    i.editor.select_ids(&[a], false);
    assert_eq!(i.origin_handle(), None);
    i.key(KeyIn::Char('o'), SHIFT);
    assert_eq!(i.origin_handle(), Some(Point::new(125.0, 125.0)));
    // Drag it to the top-left corner, then turn half way round that corner.
    drag(&mut i, (125.0, 125.0), (100.0, 100.0), NONE);
    assert_eq!(i.origin_handle(), Some(Point::new(100.0, 100.0)));
    assert!(!i.editor.can_undo(), "moving the origin is not an edit");
    drag(&mut i, (160.0, 160.0), (40.0, 40.0), NONE);
    let r = world_bounds(i.editor.doc(), a).unwrap();
    assert!((r.x1 - 100.0).abs() < 1e-6 && (r.y1 - 100.0).abs() < 1e-6, "{r:?}");
    let kept = i.origin_handle().unwrap();
    assert!((kept - Point::new(100.0, 100.0)).hypot() < 1e-6, "{kept:?}");
    i.editor.select_ids(&[b], false);
    assert_eq!(i.origin_handle(), None);
}

#[test]
fn every_layer_under_the_pointer_is_listed_front_first() {
    let (mut i, a, b) = setup();
    assert_eq!(i.layers_at((120.0, 120.0).into()), [a]);
    // b moved over a: both, b (drawn later) first.
    i.editor.select_ids(&[b], false);
    i.editor.nudge(Vec2::new(-190.0, 0.0));
    assert_eq!(i.layers_at((120.0, 120.0).into()), [b, a]);
    assert!(i.layers_at((10.0, 10.0).into()).is_empty());
}
