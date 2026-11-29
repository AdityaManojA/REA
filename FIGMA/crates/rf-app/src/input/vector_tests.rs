//! Simulated input: the pen tool, vector edit mode and the shape commands' keys.

use super::*;
use crate::input::{Input, KeyIn, Mods};
use kurbo::{Affine, BezPath, Rect, Size};
use rf_editor::Editor;
use rf_model::{Color, Document, NewNode, NodeProps, Paint};
use rf_scene::{world_bounds, Viewport};

const NONE: Mods = Mods { shift: false, ctrl: false, alt: false };
const CTRL: Mods = Mods { shift: false, ctrl: true, alt: false };
const ALT: Mods = Mods { shift: false, ctrl: false, alt: true };

fn empty() -> Input {
    Input::new(Editor::new(Document::new(1)), Viewport { pan: Vec2::ZERO, zoom: 1.0 })
}

/// A triangle vector (100,100)-(200,100)-(150,200), filled, and a square at (400,100).
fn with_triangle() -> (Input, NodeId, NodeId) {
    let mut doc = Document::new(1);
    let page = doc.first_page();
    let mut p = BezPath::new();
    p.move_to((0.0, 0.0));
    p.line_to((100.0, 0.0));
    p.line_to((50.0, 100.0));
    p.close_path();
    let mut v = NewNode::new(NodeKind::Vector, "tri", Size::new(100.0, 100.0));
    v.props = NodeProps::Vector { path: p };
    v.transform = Affine::translate((100.0, 100.0));
    v.fills.push(Paint::Solid(Color { r: 1.0, g: 0.0, b: 0.0, a: 1.0 }));
    let v = doc.insert(page, 0, v).unwrap();
    let mut s = NewNode::new(NodeKind::RoundedRectangle, "sq", Size::new(50.0, 50.0));
    s.transform = Affine::translate((400.0, 100.0));
    s.fills.push(Paint::Solid(Color { r: 0.0, g: 0.0, b: 1.0, a: 1.0 }));
    let s = doc.insert(page, 1, s).unwrap();
    (Input::new(Editor::new(doc), Viewport { pan: Vec2::ZERO, zoom: 1.0 }), v, s)
}

fn click(i: &mut Input, x: f64, y: f64, mods: Mods) {
    i.pointer_down(Point::new(x, y), Button::Left, mods);
    i.pointer_up(Point::new(x, y), Button::Left);
}

fn drag(i: &mut Input, from: (f64, f64), to: (f64, f64), mods: Mods) {
    i.pointer_down(from.into(), Button::Left, mods);
    i.pointer_move(((from.0 + to.0) / 2.0, (from.1 + to.1) / 2.0).into());
    i.pointer_move(to.into());
    i.pointer_up(to.into(), Button::Left);
}

fn points(i: &Input, id: NodeId) -> Vec<Point> {
    let t = rf_scene::world_transform(i.editor.doc(), id).unwrap();
    let (v, _) = i.editor.vector_path(id).unwrap();
    v.refs().map(|r| t * v.anchor(r).unwrap().p).collect()
}

fn near(a: Point, b: Point) -> bool {
    (a - b).hypot() < 1e-6
}

#[test]
fn pen_clicks_drags_closes_and_is_one_undo_step() {
    let mut i = empty();
    assert!(i.key(KeyIn::Char('p'), NONE));
    assert_eq!(i.tool, Tool::Pen);
    click(&mut i, 10.0, 10.0, NONE);
    drag(&mut i, (110.0, 10.0), (140.0, 40.0), NONE);
    click(&mut i, 110.0, 110.0, NONE);
    assert!(i.pen_active());
    // The overlay previews the next segment to the cursor.
    i.pointer_move(Point::new(60.0, 150.0));
    let marks = i.overlay().vector.unwrap();
    assert_eq!(marks.anchors.len(), 3);
    assert_eq!(marks.handles.len(), 2, "the smooth point's two handles");
    assert_eq!(marks.path.elements().last(), Some(&kurbo::PathEl::LineTo(Point::new(60.0, 150.0))));
    assert_eq!(i.editor.doc().children(i.editor.current_page()).len(), 0, "nothing in the document while drawing");
    // Click on the first point: closed, filled, selected, back to Select.
    click(&mut i, 11.0, 9.0, NONE);
    assert!(!i.pen_active());
    assert_eq!(i.tool, Tool::Select);
    let &[id] = i.editor.selection() else { panic!("one new node") };
    let n = i.editor.doc().get(id).unwrap();
    assert_eq!((n.kind, n.fills.len(), n.strokes.len()), (NodeKind::Vector, 1, 0));
    let (v, _) = i.editor.vector_path(id).unwrap();
    assert!(v.subpaths[0].closed && v.len() == 3);
    let a = v.subpaths[0].anchors[1];
    assert!(a.smooth, "the dragged point");
    let t = rf_scene::world_transform(i.editor.doc(), id).unwrap();
    assert!(near(t * a.h_out.unwrap(), Point::new(140.0, 40.0)) && near(t * a.h_in.unwrap(), Point::new(80.0, -20.0)));
    // One undo step removes the whole path.
    i.key(KeyIn::Char('z'), CTRL);
    assert!(i.editor.doc().get(id).is_none());
    assert!(!i.editor.can_undo());
}

#[test]
fn pen_backspace_undo_enter_escape_and_double_click() {
    let mut i = empty();
    i.set_tool(Tool::Pen);
    for (x, y) in [(0.0, 0.0), (50.0, 0.0), (50.0, 50.0), (0.0, 50.0)] {
        click(&mut i, x, y, NONE);
    }
    i.key(KeyIn::Delete, NONE);
    i.key(KeyIn::Char('z'), CTRL);
    assert!(!i.editor.can_undo(), "undo while drawing removes a point, not a document step");
    assert_eq!(i.overlay().vector.unwrap().anchors.len(), 2);
    i.key(KeyIn::Enter, NONE);
    let &[open] = i.editor.selection() else { panic!() };
    assert_eq!(points(&i, open), vec![Point::new(0.0, 0.0), Point::new(50.0, 0.0)]);
    let n = i.editor.doc().get(open).unwrap();
    assert_eq!((n.fills.len(), n.strokes.len()), (0, 1), "open: stroked");
    // Escape finishes too; a single point makes nothing.
    i.set_tool(Tool::Pen);
    click(&mut i, 200.0, 200.0, NONE);
    i.key(KeyIn::Escape, NONE);
    assert_eq!(i.editor.selection(), &[open]);
    assert!(!i.pen_active());
    // A double-click on the last point finishes the open path.
    i.set_tool(Tool::Pen);
    click(&mut i, 300.0, 0.0, NONE);
    click(&mut i, 350.0, 0.0, NONE);
    click(&mut i, 350.0, 0.0, NONE);
    let &[dbl] = i.editor.selection() else { panic!() };
    assert!(dbl != open && points(&i, dbl).len() == 2);
    // Switching tools commits the path in progress.
    i.set_tool(Tool::Pen);
    click(&mut i, 0.0, 300.0, NONE);
    click(&mut i, 50.0, 300.0, NONE);
    i.set_tool(Tool::Rectangle);
    assert!(!i.pen_active());
    assert_eq!(i.editor.doc().children(i.editor.current_page()).len(), 3);
}

#[test]
fn double_click_edits_points_and_each_drag_is_one_step() {
    let (mut i, v, _) = with_triangle();
    click(&mut i, 150.0, 120.0, NONE);
    click(&mut i, 150.0, 120.0, NONE);
    assert_eq!(i.vector_editing(), Some(v));
    let o = i.overlay();
    assert!(o.selection.is_none(), "points instead of the selection box");
    assert_eq!(o.vector.unwrap().anchors.len(), 3);
    // Drag the bottom point down: the others stay where they are on screen.
    drag(&mut i, (150.0, 200.0), (170.0, 260.0), NONE);
    let p = points(&i, v);
    assert!(near(p[0], Point::new(100.0, 100.0)) && near(p[1], Point::new(200.0, 100.0)) && near(p[2], Point::new(170.0, 260.0)), "{p:?}");
    assert_eq!(world_bounds(i.editor.doc(), v), Some(Rect::new(100.0, 100.0, 200.0, 260.0)), "tight bounds");
    assert_eq!(i.editor.doc().get(v).unwrap().size, Size::new(100.0, 160.0));
    assert_eq!(i.vector_editing(), Some(v), "still editing");
    i.key(KeyIn::Char('z'), CTRL);
    assert!(near(points(&i, v)[2], Point::new(150.0, 200.0)), "the drag was one step");
    // Click on a segment inserts a point there (one step), selected.
    click(&mut i, 150.0, 100.0, NONE);
    assert_eq!(points(&i, v).len(), 4);
    assert!(near(points(&i, v)[1], Point::new(150.0, 100.0)));
    // Delete removes the selected point; the path stays closed.
    i.key(KeyIn::Delete, NONE);
    assert_eq!(points(&i, v).len(), 3);
    // Double-click a point: smooth, with handles; drag a handle with Alt: only it moves.
    click(&mut i, 200.0, 100.0, NONE);
    click(&mut i, 200.0, 100.0, NONE);
    let (path, _) = i.editor.vector_path(v).unwrap();
    let a = path.subpaths[0].anchors[1];
    assert!(a.smooth);
    let t = rf_scene::world_transform(i.editor.doc(), v).unwrap();
    let (h_in, h_out) = (t * a.h_in.unwrap(), t * a.h_out.unwrap());
    i.set_mods(ALT);
    drag(&mut i, (h_out.x, h_out.y), (h_out.x + 10.0, h_out.y), ALT);
    i.set_mods(NONE);
    let (path, _) = i.editor.vector_path(v).unwrap();
    let t = rf_scene::world_transform(i.editor.doc(), v).unwrap();
    let a = path.subpaths[0].anchors[1];
    assert!(!a.smooth && near(t * a.h_in.unwrap(), h_in) && near(t * a.h_out.unwrap(), h_out + Vec2::new(10.0, 0.0)));
    // Escape leaves edit mode; the node stays selected.
    i.key(KeyIn::Escape, NONE);
    assert_eq!(i.vector_editing(), None);
    assert_eq!(i.editor.selection(), &[v]);
}

#[test]
fn enter_edits_clicking_away_leaves_and_too_few_points_delete_the_node() {
    let (mut i, v, s) = with_triangle();
    click(&mut i, 150.0, 120.0, NONE);
    i.key(KeyIn::Enter, NONE);
    assert_eq!(i.vector_editing(), Some(v));
    // A click away leaves edit mode and selects what it hits.
    click(&mut i, 420.0, 120.0, NONE);
    assert_eq!(i.vector_editing(), None);
    assert_eq!(i.editor.selection(), &[s]);
    // Enter on a non-vector does not enter edit mode.
    i.key(KeyIn::Enter, NONE);
    assert_eq!(i.vector_editing(), None);
    // Deleting down to one point removes the node.
    click(&mut i, 150.0, 120.0, NONE);
    i.key(KeyIn::Enter, NONE);
    click(&mut i, 100.0, 100.0, NONE);
    i.key(KeyIn::Delete, NONE);
    assert_eq!(points(&i, v).len(), 2, "two points left");
    click(&mut i, 200.0, 100.0, NONE);
    i.key(KeyIn::Delete, NONE);
    assert!(i.editor.doc().get(v).is_none(), "one point is no path");
    assert_eq!(i.vector_editing(), None);
}

#[test]
fn shape_command_keys_and_refusals() {
    let (mut i, v, s) = with_triangle();
    click(&mut i, 150.0, 120.0, NONE);
    let ctrl_alt = Mods { shift: false, ctrl: true, alt: true };
    i.key(KeyIn::Char('u'), ctrl_alt);
    assert!(i.notice.as_deref().is_some_and(|n| n.contains("two")), "{:?}", i.notice);
    click(&mut i, 420.0, 120.0, Mods { shift: true, ..NONE });
    assert_eq!(i.editor.selection().len(), 2);
    i.key(KeyIn::Char('u'), ctrl_alt);
    assert_eq!(i.notice, None);
    let &[u] = i.editor.selection() else { panic!() };
    assert!(i.editor.doc().get(v).is_none() && i.editor.doc().get(s).is_none());
    assert_eq!(i.editor.doc().get(u).unwrap().name, "Union");
    i.key(KeyIn::Char('m'), ctrl_alt);
    assert!(i.editor.doc().get(u).unwrap().is_mask);
    i.key(KeyIn::Char('e'), CTRL);
    assert_eq!(i.editor.selection().len(), 1, "flattened");
}
