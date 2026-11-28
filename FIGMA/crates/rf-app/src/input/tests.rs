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
