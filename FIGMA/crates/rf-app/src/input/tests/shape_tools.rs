use super::*;
use rf_model::NodeProps;

const ALT: Mods = Mods { shift: false, ctrl: false, alt: true };
const SHIFT_ALT: Mods = Mods { shift: true, ctrl: false, alt: true };

/// An empty canvas, screen == world.
fn empty() -> Input {
    Input::new(Editor::new(Document::new(1)), Viewport { pan: Vec2::ZERO, zoom: 1.0 })
}

fn only_new(i: &Input) -> NodeId {
    let &[id] = i.editor.selection() else { panic!("one new node selected: {:?}", i.editor.selection()) };
    id
}

fn wb(i: &Input, id: NodeId) -> Rect {
    world_bounds(i.editor.doc(), id).unwrap()
}

#[test]
fn tool_keys_select_the_new_tools() {
    let mut i = empty();
    i.key(KeyIn::Char('f'), NONE);
    assert_eq!(i.tool, Tool::Frame);
    i.key(KeyIn::Char('v'), NONE);
    assert_eq!(i.tool, Tool::Select);
    // Polygon and star have no key; the toolbar sets them.
    for t in [Tool::Polygon, Tool::Star, Tool::Frame] {
        i.set_tool(t);
        assert_eq!(i.tool, t);
    }
    assert!(i.title().contains("Frame"));
}

#[test]
fn frame_tool_makes_an_artboard_then_a_nested_frame_and_returns_to_select() {
    let mut i = empty();
    i.set_tool(Tool::Frame);
    drag(&mut i, (100.0, 100.0), (500.0, 400.0), NONE);
    assert_eq!(i.tool, Tool::Select);
    let board = only_new(&i);
    assert!(rf_scene::is_artboard(i.editor.doc(), board));
    assert_eq!(wb(&i, board), Rect::new(100.0, 100.0, 500.0, 400.0));
    i.key(KeyIn::Char('f'), NONE);
    drag(&mut i, (150.0, 150.0), (250.0, 220.0), NONE);
    let inner = only_new(&i);
    let n = i.editor.doc().get(inner).unwrap();
    assert_eq!((n.parent, n.name.as_str()), (Some(board), "Frame 2"));
    // A click without a drag makes nothing.
    i.key(KeyIn::Char('f'), NONE);
    let len = i.editor.doc().len();
    drag(&mut i, (600.0, 600.0), (600.0, 600.0), NONE);
    assert_eq!(i.editor.doc().len(), len);
    // Each frame was one undo step.
    i.key(KeyIn::Char('z'), CTRL);
    assert!(i.editor.doc().get(inner).is_none() && i.editor.doc().get(board).is_some());
}

#[test]
fn polygon_and_star_tools_draw_into_the_artboard() {
    let (mut i, board, _) = artboard();
    i.opts.snap_objects = false; // the star would snap to the polygon drawn first
    for (tool, kind, name) in [(Tool::Polygon, NodeKind::RegularPolygon, "Polygon 1"), (Tool::Star, NodeKind::Star, "Star 1")] {
        i.set_tool(tool);
        drag(&mut i, (400.0, 300.0), (460.0, 350.0), NONE);
        assert_eq!(i.tool, Tool::Select);
        let id = only_new(&i);
        let n = i.editor.doc().get(id).unwrap();
        assert_eq!((n.kind, n.name.as_str(), n.parent), (kind, name, Some(board)));
        assert_eq!(n.size, Size::new(60.0, 50.0));
    }
    let id = only_new(&i);
    assert_eq!(i.editor.doc().get(id).unwrap().props, NodeProps::Star { points: 5, inner_ratio: 0.5 });
}

#[test]
fn shift_draws_equal_sides_and_alt_draws_from_the_centre() {
    let mut i = empty();
    // Shift: the longer side wins, in the drag's direction.
    for (tool, kind) in [(Tool::Rectangle, NodeKind::RoundedRectangle), (Tool::Ellipse, NodeKind::Ellipse), (Tool::Polygon, NodeKind::RegularPolygon), (Tool::Star, NodeKind::Star), (Tool::Frame, NodeKind::Frame)] {
        i.set_tool(tool);
        drag(&mut i, (300.0, 300.0), (360.0, 270.0), SHIFT);
        let id = only_new(&i);
        let n = i.editor.doc().get(id).unwrap();
        assert_eq!(n.kind, kind);
        assert_eq!(n.size, Size::new(60.0, 60.0), "{tool:?}");
        assert_eq!(n.transform, Affine::translate((300.0, 240.0)), "{tool:?}: grows up from the press");
    }
    // Alt: the press is the centre.
    i.set_tool(Tool::Rectangle);
    drag(&mut i, (200.0, 200.0), (230.0, 220.0), ALT);
    assert_eq!(wb(&i, only_new(&i)), Rect::new(170.0, 180.0, 230.0, 220.0));
    // Both: a square about the press.
    i.set_tool(Tool::Ellipse);
    drag(&mut i, (500.0, 500.0), (490.0, 530.0), SHIFT_ALT);
    let e = only_new(&i);
    assert_eq!(i.editor.doc().get(e).unwrap().size, Size::new(60.0, 60.0));
    assert_eq!(i.editor.doc().get(e).unwrap().transform, Affine::translate((470.0, 470.0)));
    // No modifier: the box from press to release, as before.
    i.set_tool(Tool::Rectangle);
    drag(&mut i, (10.0, 10.0), (70.0, 30.0), NONE);
    assert_eq!(wb(&i, only_new(&i)), Rect::new(10.0, 10.0, 70.0, 30.0));
}

#[test]
fn the_draft_shows_the_constrained_box_and_follows_modifier_changes() {
    let mut i = empty();
    i.set_tool(Tool::Star);
    i.pointer_down(Point::new(100.0, 100.0), Button::Left, NONE);
    i.pointer_move(Point::new(140.0, 120.0));
    assert_eq!(i.overlay().draft, Some(Draft::Rectangle(Rect::new(100.0, 100.0, 140.0, 120.0))));
    i.set_mods(SHIFT);
    assert_eq!(i.overlay().draft, Some(Draft::Rectangle(Rect::new(100.0, 100.0, 140.0, 140.0))));
    i.set_mods(SHIFT_ALT);
    assert_eq!(i.overlay().draft, Some(Draft::Rectangle(Rect::new(60.0, 60.0, 140.0, 140.0))));
    i.pointer_up(Point::new(140.0, 120.0), Button::Left);
    let star = i.editor.doc().get(only_new(&i)).unwrap();
    assert_eq!((star.size, star.transform), (Size::new(80.0, 80.0), Affine::translate((60.0, 60.0))), "what the draft showed");
    // Ellipse drafts stay ellipses.
    i.opts.snap_objects = false; // the star's box is near
    i.set_mods(NONE);
    i.set_tool(Tool::Ellipse);
    i.pointer_down(Point::new(100.0, 100.0), Button::Left, SHIFT);
    i.pointer_move(Point::new(130.0, 110.0));
    assert_eq!(i.overlay().draft, Some(Draft::Ellipse(Rect::new(100.0, 100.0, 130.0, 130.0))));
    i.cancel();
}

#[test]
fn section_tool_draws_a_section_on_the_page_takes_the_layers_inside_and_names_it_on_the_canvas() {
    let mut i = empty();
    i.set_tool(Tool::Rectangle);
    drag(&mut i, (120.0, 120.0), (180.0, 160.0), NONE);
    let r = only_new(&i);
    i.set_tool(Tool::Section);
    assert!(i.title().contains("Section"));
    drag(&mut i, (100.0, 100.0), (400.0, 300.0), NONE);
    assert_eq!(i.tool, Tool::Select);
    let s = only_new(&i);
    let doc = i.editor.doc();
    assert_eq!((doc.get(s).unwrap().kind, doc.get(s).unwrap().name.as_str()), (NodeKind::Section, "Section 1"));
    assert_eq!(wb(&i, s), Rect::new(100.0, 100.0, 400.0, 300.0));
    assert_eq!(doc.get(r).unwrap().parent, Some(s), "the rectangle inside it moved in");
    // Its name is drawn above its top-left corner.
    let (_, labels) = i.overlay_and_labels();
    let l = labels.iter().find(|l| l.kind == LabelKind::Section).expect("a section label");
    assert_eq!((l.text.as_str(), l.at), ("Section 1", Point::new(100.0, 100.0)));
    // The interior is canvas: a press inside starts a marquee, not a move of the section.
    i.pointer_down(Point::new(350.0, 280.0), Button::Left, NONE);
    i.pointer_up(Point::new(350.0, 280.0), Button::Left);
    assert!(i.editor.selection().is_empty());
}
