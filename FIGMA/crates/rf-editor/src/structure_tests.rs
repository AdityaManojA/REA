//! Constraints, clip content, frame corner radii and moving layers between frames.

use super::*;
use rf_model::{Constraint, Constraints};

const C: [Constraint; 5] = Constraint::ALL;

fn grey() -> Paint {
    Paint::Solid(Color { r: 0.5, g: 0.5, b: 0.5, a: 1.0 })
}

fn add(doc: &mut Document, parent: NodeId, kind: NodeKind, r: Rect) -> NodeId {
    let mut n = NewNode::new(kind, "n", Size::new(r.width(), r.height()));
    n.transform = Affine::translate((r.x0, r.y0));
    n.fills.push(grey());
    let i = doc.children(parent).len();
    doc.insert(parent, i, n).unwrap()
}

fn constrain(doc: &mut Document, id: NodeId, h: Constraint, v: Constraint) {
    doc.get_mut(id).unwrap().constraints = Constraints { horizontal: h, vertical: v };
}

fn bounds(ed: &Editor, id: NodeId) -> Rect {
    world_bounds(ed.doc(), id).unwrap()
}

fn near(a: Rect, b: Rect) -> bool {
    [(a.x0, b.x0), (a.y0, b.y0), (a.x1, b.x1), (a.y1, b.y1)].iter().all(|(p, q)| (p - q).abs() < 1e-9)
}

/// Artboard F at (100,100), 200x100, with five children, child i using horizontal mode
/// C[i] and vertical mode C[i], each spanning local x 20..60, y 10..30.
fn five() -> (Editor, NodeId, Vec<NodeId>) {
    let mut d = Document::new(1);
    let page = d.first_page();
    let f = add(&mut d, page, NodeKind::Frame, Rect::new(100.0, 100.0, 300.0, 200.0));
    let kids = C
        .iter()
        .map(|c| {
            let id = add(&mut d, f, NodeKind::RoundedRectangle, Rect::new(20.0, 10.0, 60.0, 30.0));
            constrain(&mut d, id, *c, *c);
            id
        })
        .collect();
    (Editor::new(d), f, kids)
}

fn resize(ed: &mut Editor, f: NodeId, handle: Handle, delta: Vec2) {
    ed.select_ids(&[f], false);
    ed.begin_resize(handle);
    ed.update_drag(delta);
    ed.end_drag();
}

#[test]
fn every_constraint_follows_a_frame_resize() {
    let (mut ed, f, kids) = five();
    resize(&mut ed, f, Handle::BottomRight, Vec2::new(100.0, 50.0));
    assert_eq!(ed.doc().get(f).unwrap().size, Size::new(300.0, 150.0));
    // Frame-local x 20..60 in 200 -> 300; y 10..30 in 100 -> 150; then + (100,100).
    let want = [
        Rect::new(20.0, 10.0, 60.0, 30.0),   // left, top
        Rect::new(120.0, 60.0, 160.0, 80.0), // right, bottom
        Rect::new(20.0, 10.0, 160.0, 80.0),  // left+right, top+bottom
        Rect::new(70.0, 35.0, 110.0, 55.0),  // centre
        Rect::new(30.0, 15.0, 90.0, 45.0),   // scale
    ];
    for (i, (id, w)) in kids.iter().zip(want).enumerate() {
        assert!(near(bounds(&ed, *id), w + Vec2::new(100.0, 100.0)), "{:?}: {:?}", C[i], bounds(&ed, *id));
        assert_eq!(ed.doc().get(*id).unwrap().transform.as_coeffs()[0], 1.0, "{:?}: resized by size, not scaled", C[i]);
    }
    // One undo step restores the frame and every child.
    assert!(ed.undo());
    assert_eq!(ed.doc().get(f).unwrap().size, Size::new(200.0, 100.0));
    for id in &kids {
        assert!(near(bounds(&ed, *id), Rect::new(120.0, 110.0, 160.0, 130.0)));
    }
    assert!(!ed.can_undo(), "one step");
    assert!(ed.redo());
    assert!(near(bounds(&ed, kids[1]), Rect::new(220.0, 160.0, 260.0, 180.0)));
}

#[test]
fn the_left_and_top_handles_move_left_and_top_constrained_children_with_the_edge() {
    let (mut ed, f, kids) = five();
    resize(&mut ed, f, Handle::TopLeft, Vec2::new(-50.0, -20.0));
    // The frame is now (50,80) 250x120: left/top children keep their offset from it.
    assert!(near(bounds(&ed, kids[0]), Rect::new(70.0, 90.0, 110.0, 110.0)));
    // Right/bottom children stay where they were on screen.
    assert!(near(bounds(&ed, kids[1]), Rect::new(120.0, 110.0, 160.0, 130.0)));
}

#[test]
fn a_drag_is_computed_from_its_start_so_it_never_drifts() {
    let (mut ed, f, kids) = five();
    let start: Vec<Rect> = kids.iter().map(|id| bounds(&ed, *id)).collect();
    ed.select_ids(&[f], false);
    ed.begin_resize(Handle::Right);
    for i in 0..200 {
        ed.update_drag(Vec2::new(f64::from(i % 37) * 3.7 - 40.0, 0.0));
    }
    ed.update_drag(Vec2::new(100.0, 0.0));
    let after: Vec<Rect> = kids.iter().map(|id| bounds(&ed, *id)).collect();
    ed.update_drag(Vec2::ZERO);
    for (id, s) in kids.iter().zip(&start) {
        assert_eq!(bounds(&ed, *id), *s, "back to the start exactly");
    }
    ed.update_drag(Vec2::new(100.0, 0.0));
    ed.end_drag();
    let (mut one, f1, kids1) = five();
    resize(&mut one, f1, Handle::Right, Vec2::new(100.0, 0.0));
    for ((a, b), c) in kids.iter().zip(&kids1).zip(&after) {
        assert_eq!(bounds(&ed, *a), bounds(&one, *b), "same as a single step");
        assert_eq!(bounds(&ed, *a), *c);
    }
}

#[test]
fn cancel_puts_every_child_back() {
    let (mut ed, f, _) = five();
    let before = ed.doc().clone();
    ed.select_ids(&[f], false);
    ed.begin_resize(Handle::BottomRight);
    ed.update_drag(Vec2::new(80.0, 80.0));
    assert_ne!(*ed.doc(), before);
    ed.cancel_drag();
    assert_eq!(*ed.doc(), before);
    assert!(!ed.can_undo());
}

#[test]
fn constraints_reach_through_groups_and_into_nested_frames() {
    let mut d = Document::new(1);
    let page = d.first_page();
    let f = add(&mut d, page, NodeKind::Frame, Rect::new(0.0, 0.0, 200.0, 100.0));
    // A group (translated) whose child keeps to the right edge of F.
    let g = d.insert(f, 0, NewNode::new(NodeKind::Group, "g", Size::ZERO)).unwrap();
    d.get_mut(g).unwrap().transform = Affine::translate((10.0, 0.0));
    let gr = add(&mut d, g, NodeKind::RoundedRectangle, Rect::new(150.0, 0.0, 170.0, 20.0));
    constrain(&mut d, gr, Constraint::Max, Constraint::Min);
    // A nested frame stretching with F, holding a child keeping to its right and bottom.
    let n = add(&mut d, f, NodeKind::Frame, Rect::new(20.0, 40.0, 120.0, 90.0));
    constrain(&mut d, n, Constraint::Stretch, Constraint::Stretch);
    let nr = add(&mut d, n, NodeKind::RoundedRectangle, Rect::new(80.0, 30.0, 90.0, 40.0));
    constrain(&mut d, nr, Constraint::Max, Constraint::Max);
    // A centred line and a scaled ellipse.
    let mut line = NewNode::new(NodeKind::Line, "l", Size::new(40.0, 0.0));
    line.transform = Affine::translate((80.0, 95.0));
    let l = d.insert(f, 2, line).unwrap();
    constrain(&mut d, l, Constraint::Scale, Constraint::Min);
    let mut ed = Editor::new(d);
    resize(&mut ed, f, Handle::BottomRight, Vec2::new(100.0, 20.0));
    assert_eq!(ed.doc().get(g).unwrap().transform, Affine::translate((10.0, 0.0)), "the group keeps its own place");
    assert!(near(bounds(&ed, gr), Rect::new(260.0, 0.0, 280.0, 20.0)), "{:?}", bounds(&ed, gr));
    assert_eq!(ed.doc().get(n).unwrap().size, Size::new(200.0, 70.0));
    // nr: 10 from N's right, 10 from its bottom; N is now (20,40) 200x70.
    assert!(near(bounds(&ed, nr), Rect::new(200.0, 90.0, 210.0, 100.0)), "{:?}", bounds(&ed, nr));
    let ln = ed.doc().get(l).unwrap();
    assert!((ln.size.width - 60.0).abs() < 1e-9 && ln.size.height == 0.0, "{:?}", ln.size);
    assert!(near(bounds(&ed, l), Rect::new(120.0, 95.0, 180.0, 95.0)), "{:?}", bounds(&ed, l));
    assert!(ed.undo());
    assert!(near(bounds(&ed, nr), Rect::new(100.0, 70.0, 110.0, 80.0)));
    assert!(!ed.can_undo());
}

#[test]
fn a_text_box_resized_by_its_frame_becomes_fixed() {
    let mut d = Document::new(1);
    let page = d.first_page();
    let f = add(&mut d, page, NodeKind::Frame, Rect::new(0.0, 0.0, 200.0, 100.0));
    let mut t = NewNode::new(NodeKind::Text, "t", Size::new(50.0, 20.0));
    t.props = NodeProps::Text(TextProps::new("Hi", 16.0));
    let t = d.insert(f, 0, t).unwrap();
    constrain(&mut d, t, Constraint::Stretch, Constraint::Min);
    let mut ed = Editor::new(d);
    resize(&mut ed, f, Handle::Right, Vec2::new(30.0, 0.0));
    let n = ed.doc().get(t).unwrap();
    assert!((n.size.width - 80.0).abs() < 1e-9 && n.size.height == 20.0, "{:?}", n.size);
    assert!(matches!(&n.props, NodeProps::Text(p) if p.auto_resize == TextAutoResize::Fixed));
    assert!(ed.undo());
    assert!(matches!(&ed.doc().get(t).unwrap().props, NodeProps::Text(p) if p.auto_resize == TextAutoResize::WidthAndHeight));
}

#[test]
fn moving_or_resizing_other_things_leaves_children_alone() {
    let (mut ed, f, kids) = five();
    let before = bounds(&ed, kids[1]);
    ed.select_ids(&[f], false);
    ed.nudge(Vec2::new(5.0, 0.0));
    assert!(near(bounds(&ed, kids[1]), before + Vec2::new(5.0, 0.0)), "children move with their frame");
    // Resizing a child does not touch its siblings.
    let other = bounds(&ed, kids[2]);
    resize(&mut ed, kids[0], Handle::Right, Vec2::new(10.0, 0.0));
    assert_eq!(bounds(&ed, kids[2]), other);
}

#[test]
fn clip_and_constraints_are_one_undo_step_each() {
    let (mut ed, f, kids) = five();
    assert!(ed.doc().get(f).unwrap().clips_content, "new frames clip");
    assert!(ed.set_clips_content(f, false));
    assert!(!ed.set_clips_content(f, false), "unchanged");
    assert!(!ed.set_clips_content(kids[0], true), "only frames clip");
    let c = Constraints { horizontal: Constraint::Center, vertical: Constraint::Max };
    assert!(ed.set_constraints(kids[0], c));
    assert!(!ed.set_constraints(kids[0], c));
    assert!(!ed.set_constraints(ed.current_page(), c), "not a page");
    assert_eq!(ed.doc().get(kids[0]).unwrap().constraints, c);
    assert!(ed.undo());
    assert_eq!(ed.doc().get(kids[0]).unwrap().constraints, Constraints::default());
    assert!(ed.undo());
    assert!(ed.doc().get(f).unwrap().clips_content);
    assert!(!ed.can_undo());
    assert!(ed.redo() && ed.redo());
    assert!(!ed.doc().get(f).unwrap().clips_content);
    // Copies keep both.
    ed.select_ids(&[f], false);
    ed.duplicate_selection();
    let copy = ed.selection()[0];
    assert!(!ed.doc().get(copy).unwrap().clips_content);
    let first_kid = ed.doc().children(copy)[0];
    assert_eq!(ed.doc().get(first_kid).unwrap().constraints, c);
}

#[test]
fn frames_take_a_corner_radius() {
    let (mut ed, f, _) = five();
    ed.select_ids(&[f], false);
    ed.set_corner_radius(12.0);
    assert_eq!(ed.doc().get(f).unwrap().props, NodeProps::RoundedRect { radii: [12.0; 4] });
    ed.set_corner_radii([1.0, 2.0, 3.0, 500.0]);
    assert_eq!(ed.doc().get(f).unwrap().props, NodeProps::RoundedRect { radii: [1.0, 2.0, 3.0, 50.0] });
    assert!(ed.undo() && ed.undo());
    assert_eq!(ed.doc().get(f).unwrap().props, NodeProps::None);
}

/// Artboard A (0,0 200x200) holding nested frame N (100,100 80x80); a rect R on the page at
/// (300,0) 20x20; artboard B (400,0 100x100).
fn drops() -> (Editor, [NodeId; 4]) {
    let mut d = Document::new(1);
    let page = d.first_page();
    let a = add(&mut d, page, NodeKind::Frame, Rect::new(0.0, 0.0, 200.0, 200.0));
    let n = add(&mut d, a, NodeKind::Frame, Rect::new(100.0, 100.0, 180.0, 180.0));
    let r = add(&mut d, page, NodeKind::RoundedRectangle, Rect::new(300.0, 0.0, 320.0, 20.0));
    let b = add(&mut d, page, NodeKind::Frame, Rect::new(400.0, 0.0, 500.0, 100.0));
    (Editor::new(d), [a, n, r, b])
}

fn drag(ed: &mut Editor, id: NodeId, from: Point, to: Point) {
    ed.select_ids(&[id], false);
    ed.begin_move();
    ed.update_drag(to - from);
    ed.end_drag_at(to);
}

#[test]
fn dropping_a_layer_on_a_frame_puts_it_inside_keeping_its_place() {
    let (mut ed, [a, n, r, _]) = drops();
    let page = ed.current_page();
    drag(&mut ed, r, Point::new(310.0, 10.0), Point::new(50.0, 50.0));
    assert_eq!(ed.doc().get(r).unwrap().parent, Some(a));
    assert_eq!(*ed.doc().children(a).last().unwrap(), r, "on top");
    assert!(near(bounds(&ed, r), Rect::new(40.0, 40.0, 60.0, 60.0)));
    assert_eq!(ed.selection(), [r]);
    // Deeper: the front-most frame under the pointer, at any depth.
    drag(&mut ed, r, Point::new(50.0, 50.0), Point::new(150.0, 150.0));
    assert_eq!(ed.doc().get(r).unwrap().parent, Some(n));
    assert!(near(bounds(&ed, r), Rect::new(140.0, 140.0, 160.0, 160.0)));
    // Out onto empty canvas: back on the page.
    drag(&mut ed, r, Point::new(150.0, 150.0), Point::new(250.0, 350.0));
    assert_eq!(ed.doc().get(r).unwrap().parent, Some(page));
    assert!(near(bounds(&ed, r), Rect::new(240.0, 340.0, 260.0, 360.0)));
    // Each drop was one step with its move.
    assert!(ed.undo());
    assert_eq!(ed.doc().get(r).unwrap().parent, Some(n));
    assert!(near(bounds(&ed, r), Rect::new(140.0, 140.0, 160.0, 160.0)));
    assert!(ed.undo() && ed.undo());
    assert_eq!(ed.doc().get(r).unwrap().parent, Some(page));
    assert!(near(bounds(&ed, r), Rect::new(300.0, 0.0, 320.0, 20.0)));
    assert!(!ed.can_undo());
    assert!(ed.redo());
    assert_eq!(ed.doc().get(r).unwrap().parent, Some(a));
}

#[test]
fn drops_that_keep_the_parent() {
    let (mut ed, [_, _, r, b]) = drops();
    // An artboard dragged over another stays an artboard.
    drag(&mut ed, b, Point::new(450.0, 50.0), Point::new(50.0, 50.0));
    assert!(is_artboard(ed.doc(), b));
    // A layer in a group stays in it while dropped inside the group's frame.
    ed.select_ids(&[r], false);
    drag(&mut ed, r, Point::new(310.0, 10.0), Point::new(20.0, 20.0));
    ed.select_ids(&[r], false);
    assert!(ed.group_selection().is_ok());
    let g = ed.doc().get(r).unwrap().parent.unwrap();
    drag(&mut ed, r, Point::new(20.0, 20.0), Point::new(30.0, 30.0));
    assert_eq!(ed.doc().get(r).unwrap().parent, Some(g));
    // A plain end_drag (nudges, the properties panel) never reparents.
    ed.select_ids(&[r], false);
    ed.nudge(Vec2::new(500.0, 500.0));
    assert_eq!(ed.doc().get(r).unwrap().parent, Some(g));
}

#[test]
fn a_frame_is_never_dropped_into_itself() {
    let (mut ed, [a, n, ..]) = drops();
    // N dragged a little stays in A (the pointer is over N itself, which is skipped).
    drag(&mut ed, n, Point::new(140.0, 140.0), Point::new(145.0, 145.0));
    assert_eq!(ed.doc().get(n).unwrap().parent, Some(a));
    assert_eq!(ed.drop_parent_at(Point::new(145.0, 145.0), &[n]), a);
    assert_eq!(ed.drop_parent_at(Point::new(145.0, 145.0), &[a]), ed.current_page());
}

#[test]
fn move_node_refuses_cycles_and_is_one_step() {
    let (mut ed, [a, n, r, _]) = drops();
    let page = ed.current_page();
    assert!(!ed.move_node(a, n, 0), "into its own descendant");
    assert!(!ed.move_node(n, n, 0), "into itself");
    assert!(!ed.move_node(page, a, 0), "a page");
    assert!(!ed.move_node(r, ed.doc().root(), 0), "the root");
    assert!(!ed.move_node(r, a, 5), "index out of range");
    assert!(!ed.can_undo());
    assert!(ed.move_node(r, n, 0));
    assert_eq!(ed.doc().get(r).unwrap().parent, Some(n));
    assert!(near(bounds(&ed, r), Rect::new(300.0, 0.0, 320.0, 20.0)), "keeps its place on screen");
    assert!(ed.undo());
    assert_eq!(ed.doc().get(r).unwrap().parent, Some(page));
    assert!(!ed.can_undo());
}

#[test]
fn a_drop_ignores_the_clipped_away_part_of_a_frame() {
    let (ed, [a, ..]) = drops();
    let mut d = ed.doc().clone();
    // N2 hangs out of A's right edge: its part beyond x = 200 is not drawn.
    let n2 = add(&mut d, a, NodeKind::Frame, Rect::new(180.0, 0.0, 260.0, 50.0));
    let ed = Editor::new(d.clone());
    assert_eq!(ed.drop_parent_at(Point::new(190.0, 10.0), &[]), n2);
    assert_eq!(ed.drop_parent_at(Point::new(230.0, 10.0), &[]), ed.current_page());
    d.get_mut(a).unwrap().clips_content = false;
    assert_eq!(Editor::new(d).drop_parent_at(Point::new(230.0, 10.0), &[]), n2);
}

fn section_fixture() -> (Editor, NodeId, NodeId, NodeId) {
    let mut ed = Editor::new(Document::new(1));
    let inside = ed.add_frame(Rect::new(110.0, 110.0, 210.0, 190.0)).unwrap();
    let outside = ed.add_frame(Rect::new(600.0, 0.0, 700.0, 50.0)).unwrap();
    let s = ed.add_section(Rect::new(100.0, 100.0, 400.0, 300.0)).unwrap();
    (ed, s, inside, outside)
}

#[test]
fn a_section_takes_the_layers_inside_it_and_moves_them_with_it() {
    let (mut ed, s, inside, outside) = section_fixture();
    let page = ed.current_page();
    assert_eq!(ed.doc().get(s).unwrap().kind, NodeKind::Section);
    assert_eq!(ed.doc().get(s).unwrap().name, "Section 1");
    assert_eq!(ed.doc().children(page)[0], s, "behind everything");
    assert_eq!(ed.doc().get(inside).unwrap().parent, Some(s));
    assert_eq!(ed.doc().get(outside).unwrap().parent, Some(page));
    assert_eq!(bounds(&ed, inside), Rect::new(110.0, 110.0, 210.0, 190.0), "kept its place");
    assert!(rf_scene::is_artboard(ed.doc(), s) && rf_scene::is_artboard(ed.doc(), inside), "frames in a section are artboards");
    assert_eq!(ed.selection(), [s]);
    ed.undo();
    assert_eq!(ed.doc().get(inside).unwrap().parent, Some(page), "one undo step");
    assert!(ed.doc().get(s).is_none());
    ed.redo();
    // Moving the section moves its contents.
    ed.begin_move();
    ed.update_drag(Vec2::new(50.0, 20.0));
    ed.end_drag();
    assert_eq!(bounds(&ed, s), Rect::new(150.0, 120.0, 450.0, 320.0));
    assert_eq!(bounds(&ed, inside), Rect::new(160.0, 130.0, 260.0, 210.0));
    assert!(ed.add_section(Rect::new(0.0, 0.0, 0.5, 40.0)).is_none(), "too small");
}

#[test]
fn resizing_a_section_leaves_its_contents_in_place() {
    let (mut ed, s, inside, _) = section_fixture();
    ed.begin_resize(Handle::TopLeft);
    ed.update_drag(Vec2::new(-30.0, -10.0));
    ed.end_drag();
    assert!(near(bounds(&ed, s), Rect::new(70.0, 90.0, 400.0, 300.0)));
    assert!(near(bounds(&ed, inside), Rect::new(110.0, 110.0, 210.0, 190.0)), "contents stay where they were");
    ed.begin_resize(Handle::BottomRight);
    ed.update_drag(Vec2::new(100.0, 50.0));
    ed.end_drag();
    assert!(near(bounds(&ed, s), Rect::new(70.0, 90.0, 500.0, 350.0)));
    assert!(near(bounds(&ed, inside), Rect::new(110.0, 110.0, 210.0, 190.0)));
    assert!(ed.undo() && ed.undo());
    assert!(near(bounds(&ed, s), Rect::new(100.0, 100.0, 400.0, 300.0)) && near(bounds(&ed, inside), Rect::new(110.0, 110.0, 210.0, 190.0)));
}

#[test]
fn frames_drop_into_and_out_of_sections_but_sections_stay_on_the_page() {
    let (mut ed, s, inside, outside) = section_fixture();
    let page = ed.current_page();
    assert_eq!(ed.drop_parent_at(Point::new(120.0, 120.0), &[]), inside, "the front-most frame");
    assert_eq!(ed.drop_parent_at(Point::new(350.0, 250.0), &[]), s);
    assert_eq!(ed.drop_parent_at(Point::new(900.0, 900.0), &[]), page);
    // A frame dragged out of the section goes back to the page, and into it again.
    ed.select_ids(&[inside], false);
    ed.begin_move();
    ed.update_drag(Vec2::new(500.0, 0.0));
    ed.end_drag_at(Point::new(800.0, 900.0));
    assert_eq!(ed.doc().get(inside).unwrap().parent, Some(page));
    ed.select_ids(&[outside], false);
    ed.begin_move();
    ed.update_drag(Vec2::new(-400.0, 150.0));
    ed.end_drag_at(Point::new(300.0, 250.0));
    assert_eq!(ed.doc().get(outside).unwrap().parent, Some(s));
    // A section cannot go into a frame or another section; a rectangle drawn over it lands in it.
    assert!(!ed.move_node(s, inside, 0));
    let s2 = ed.add_section(Rect::new(800.0, 0.0, 900.0, 100.0)).unwrap();
    assert!(!ed.move_node(s2, s, 0));
    let r = ed.add_shape(ShapeKind::Rectangle, Rect::new(300.0, 120.0, 340.0, 160.0)).unwrap();
    assert_eq!(ed.doc().get(r).unwrap().parent, Some(s));
    // A frame drawn over the empty part of a section is an artboard in it.
    let f = ed.add_frame(Rect::new(250.0, 200.0, 380.0, 290.0)).unwrap();
    assert_eq!(ed.doc().get(f).unwrap().parent, Some(s));
    assert!(ed.doc().get(f).unwrap().fills.len() == 1, "an artboard has a fill");
}

#[test]
fn a_pasted_section_goes_on_the_page_even_over_another_section() {
    let (mut ed, s, _, _) = section_fixture();
    let clip = ed.copy_selection().expect("the section is selected");
    let pasted = ed.paste(&clip, Vec2::new(20.0, 20.0));
    assert_eq!(pasted.len(), 1);
    assert_eq!(ed.doc().get(pasted[0]).unwrap().parent, Some(ed.current_page()));
    assert_ne!(pasted[0], s);
    assert!(rf_io::document_to_string(ed.doc()).is_ok(), "still a valid document");
}
