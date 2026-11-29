use crate::{Editor, ShapeKind};
use kurbo::{Point, Rect, Size, Vec2};
use rf_model::{Color, Document, Guide, GuideAxis, NewNode, NodeId, NodeKind, TextProps};
use rf_scene::page_of;

fn names(e: &Editor) -> Vec<String> {
    e.pages().into_iter().map(|(_, n)| n).collect()
}

/// Page 1 with an artboard (0,0 200x200) holding a rectangle; current page: Page 1.
fn editor() -> (Editor, NodeId, NodeId) {
    let mut d = Document::new(1);
    let mut a = NewNode::new(NodeKind::Frame, "A", Size::new(200.0, 200.0));
    a.fills.push(rf_model::Paint::Solid(Color { r: 1.0, g: 1.0, b: 1.0, a: 1.0 }));
    let a = d.insert(d.first_page(), 0, a).unwrap();
    let mut r = NewNode::new(NodeKind::RoundedRectangle, "r", Size::new(20.0, 20.0));
    r.fills.push(rf_model::Paint::Solid(Color { r: 0.0, g: 0.0, b: 0.0, a: 1.0 }));
    let r = d.insert(a, 0, r).unwrap();
    (Editor::new(d), a, r)
}

#[test]
fn add_and_switch_pages() {
    let (mut e, _, r) = editor();
    let p1 = e.current_page();
    assert_eq!(names(&e), ["Page 1"]);
    e.select_ids(&[r], false);
    let p2 = e.add_page(None).unwrap();
    assert_eq!(names(&e), ["Page 1", "Page 2"]);
    assert_eq!(e.current_page(), p2, "a new page becomes current");
    assert!(e.selection().is_empty());
    let p3 = e.add_page(Some("  Icons ")).unwrap();
    assert_eq!(names(&e), ["Page 1", "Page 2", "Icons"]);
    assert!(!e.set_current_page(r), "not a page");
    assert!(e.set_current_page(p1));
    assert_eq!(e.current_page(), p1);
    // Undo shows the page the step was made on; redo the one after it.
    assert!(e.undo());
    assert_eq!((names(&e).len(), e.current_page()), (2, p2));
    assert!(e.undo());
    assert_eq!((names(&e).len(), e.current_page()), (1, p1));
    assert!(e.redo() && e.redo());
    assert_eq!(e.current_page(), p3);
    assert_eq!(names(&e), ["Page 1", "Page 2", "Icons"]);
}

#[test]
fn set_current_page_cancels_sessions_and_clears_the_selection() {
    let (mut e, _, r) = editor();
    let p2 = e.add_page(None).unwrap();
    assert!(e.set_current_page(e.doc().first_page()));
    e.select_ids(&[r], false);
    let before = e.doc().get(r).unwrap().transform;
    e.begin_move();
    e.update_drag(Vec2::new(30.0, 0.0));
    assert!(e.is_dragging());
    assert!(e.set_current_page(p2));
    assert!(!e.is_dragging() && e.selection().is_empty());
    assert_eq!(e.doc().get(r).unwrap().transform, before, "drag cancelled");
    let undo_len = e.can_undo();
    assert!(e.set_current_page(p2), "already current");
    assert_eq!(e.can_undo(), undo_len, "switching is not a step");
}

#[test]
fn delete_page_refuses_the_last_and_shows_a_neighbour() {
    let (mut e, _, r) = editor();
    let p1 = e.current_page();
    assert!(!e.delete_page(p1), "the last page");
    assert!(!e.delete_page(r), "not a page");
    let p2 = e.add_page(None).unwrap();
    let p3 = e.add_page(None).unwrap();
    assert!(e.set_current_page(p2));
    assert!(e.delete_page(p2));
    assert_eq!(e.current_page(), p3, "the next page");
    assert!(e.delete_page(p3));
    assert_eq!(e.current_page(), p1, "no next page: the previous one");
    assert!(!e.delete_page(p1));
    assert!(e.undo());
    assert_eq!(e.current_page(), p3, "undo brings the page back and shows it");
    assert!(e.undo());
    assert_eq!((e.current_page(), names(&e).len()), (p2, 3));
    // Deleting another page keeps the current one; its layers go with it.
    assert!(e.set_current_page(p1));
    let x = e.add_page(None).unwrap();
    let s = e.add_shape(ShapeKind::Rectangle, Rect::new(0.0, 0.0, 10.0, 10.0)).unwrap();
    assert!(e.set_current_page(p1));
    assert!(e.delete_page(x));
    assert_eq!(e.current_page(), p1);
    assert!(e.doc().get(s).is_none() && e.doc().get(r).is_some());
    assert!(e.undo());
    assert_eq!(page_of(e.doc(), s), Some(x));
}

#[test]
fn duplicate_rename_move_and_background_are_undoable() {
    let (mut e, a, r) = editor();
    let p1 = e.current_page();
    assert!(e.add_guide(Guide { axis: GuideAxis::X, position: 5.0 }));
    let copy = e.duplicate_page(p1).unwrap();
    assert_eq!(names(&e), ["Page 1", "Page 1 copy"]);
    assert_eq!(e.current_page(), copy);
    assert_eq!(e.guides(), &[Guide { axis: GuideAxis::X, position: 5.0 }], "guides are copied");
    let kids = e.doc().children(copy).to_vec();
    assert_eq!(kids.len(), 1);
    assert!(kids[0] != a && e.doc().get(kids[0]).unwrap().name == "A", "fresh ids, same names");
    assert_eq!(e.doc().children(kids[0]).len(), 1);
    assert!(e.duplicate_page(r).is_none());
    // Rename (the existing command works on pages).
    assert!(e.rename(copy, "Draft".into()));
    assert_eq!(names(&e), ["Page 1", "Draft"]);
    // Move.
    assert!(e.move_page(copy, 0));
    assert_eq!(names(&e), ["Draft", "Page 1"]);
    assert!(!e.move_page(copy, 0), "unchanged");
    assert!(!e.move_page(copy, 2), "out of range");
    assert!(!e.move_page(r, 0), "not a page");
    // Background.
    let white = Color { r: 1.0, g: 1.0, b: 1.0, a: 1.0 };
    assert!(e.set_page_background(p1, white));
    assert_eq!(e.doc().get(p1).unwrap().page_background(), white);
    assert!(!e.set_page_background(p1, white), "unchanged");
    assert!(!e.set_page_background(p1, Color { r: 2.0, ..white }), "invalid");
    assert!(!e.set_page_background(r, white), "not a page");
    // Each was one step.
    assert!(e.undo());
    assert_eq!(e.doc().get(p1).unwrap().page_background(), rf_model::DEFAULT_PAGE_BACKGROUND);
    assert!(e.undo());
    assert_eq!(names(&e), ["Page 1", "Draft"]);
    assert!(e.undo());
    assert_eq!(names(&e), ["Page 1", "Page 1 copy"]);
    assert!(e.undo());
    assert_eq!(names(&e), ["Page 1"]);
    assert_eq!(e.current_page(), p1);
    for _ in 0..4 {
        assert!(e.redo());
    }
    assert_eq!(names(&e), ["Draft", "Page 1"]);
    assert_eq!(e.doc().get(p1).unwrap().page_background(), white);
}

#[test]
fn layers_go_to_the_current_page_and_selection_stays_on_it() {
    let (mut e, a, r) = editor();
    let p1 = e.current_page();
    let p2 = e.add_page(None).unwrap();
    // add_shape, add_line, add_text, add_frame: on page 2, even where page 1 has an artboard.
    let s = e.add_shape(ShapeKind::Ellipse, Rect::new(10.0, 10.0, 40.0, 40.0)).unwrap();
    let l = e.add_line(Point::new(0.0, 0.0), Point::new(50.0, 5.0)).unwrap();
    let t = e.add_text(Point::new(5.0, 5.0), TextProps::new("hi", 12.0), Size::new(20.0, 14.0)).unwrap();
    let f = e.add_frame(Rect::new(0.0, 0.0, 100.0, 100.0)).unwrap();
    for id in [s, l, t, f] {
        assert_eq!(e.doc().get(id).unwrap().parent, Some(p2), "{id:?}");
    }
    assert!(rf_scene::is_artboard(e.doc(), f), "a frame on a page is an artboard");
    let inside = e.add_shape(ShapeKind::Rectangle, Rect::new(20.0, 20.0, 30.0, 30.0)).unwrap();
    assert_eq!(e.doc().get(inside).unwrap().parent, Some(f), "into page 2's artboard");
    // Paste lands on the current page.
    e.select_ids(&[s], false);
    let clip = e.copy_selection().unwrap();
    assert!(e.set_current_page(p1));
    let pasted = e.paste(&clip, Vec2::new(300.0, 300.0));
    assert_eq!(pasted.len(), 1);
    assert_eq!(page_of(e.doc(), pasted[0]), Some(p1));
    let pasted = e.paste(&clip, Vec2::ZERO);
    assert_eq!(e.doc().get(pasted[0]).unwrap().parent, Some(a), "into page 1's artboard under it");
    // Select all, clicks and marquee see the current page only.
    e.select_all();
    assert!(e.selection().contains(&r) && !e.selection().contains(&s));
    e.click(Point::new(25.0, 25.0), 1.0, false);
    assert_eq!(page_of(e.doc(), e.selection()[0]), Some(p1));
    e.select_in_rect(Rect::new(-10.0, -10.0, 500.0, 500.0), false);
    assert!(e.selection().iter().all(|id| page_of(e.doc(), *id) == Some(p1)));
    // Layers of another page cannot be selected (switch first).
    e.select_ids(&[s, p2, p1], false);
    assert!(e.selection().is_empty());
    assert!(e.set_current_page(p2));
    e.select_ids(&[s], false);
    assert_eq!(e.selection(), [s]);
}

#[test]
fn guides_are_per_page() {
    let (mut e, ..) = editor();
    let p1 = e.current_page();
    assert!(e.add_guide(Guide { axis: GuideAxis::Y, position: 1.0 }));
    let p2 = e.add_page(None).unwrap();
    assert!(e.guides().is_empty());
    assert!(e.add_guide(Guide { axis: GuideAxis::X, position: 2.0 }));
    assert_eq!(e.doc().page_guides(p1).len(), 1);
    assert_eq!(e.doc().page_guides(p2), &[Guide { axis: GuideAxis::X, position: 2.0 }]);
    assert!(e.set_current_page(p1));
    assert!(e.undo(), "undo of page 2's guide shows page 2");
    assert_eq!(e.current_page(), p2);
    assert!(e.guides().is_empty());
}

#[test]
fn undo_of_an_edit_on_another_page_shows_that_page() {
    let (mut e, _, r) = editor();
    let p1 = e.current_page();
    e.select_ids(&[r], false);
    e.nudge(Vec2::new(5.0, 0.0));
    let p2 = e.add_page(None).unwrap();
    assert!(e.undo(), "the add");
    assert_eq!(e.current_page(), p1);
    assert!(e.redo());
    assert_eq!(e.current_page(), p2);
    assert!(e.set_current_page(p2));
    assert!(e.undo() && e.undo(), "the add, then the nudge");
    assert_eq!(e.current_page(), p1);
    assert_eq!(e.selection(), [r], "the selection comes back with its page");
}

#[test]
fn move_node_between_pages_leaves_the_selection() {
    let (mut e, a, r) = editor();
    let p2 = e.add_page(None).unwrap();
    assert!(e.set_current_page(e.doc().first_page()));
    e.select_ids(&[r], false);
    assert!(!e.move_node(r, e.doc().root(), 0), "only pages go under the root");
    assert!(!e.move_node(p2, a, 0), "pages are moved with move_page");
    assert!(e.move_node(r, p2, 0));
    assert!(e.selection().is_empty());
    assert_eq!(page_of(e.doc(), r), Some(p2));
    assert!(e.undo());
    assert_eq!(e.selection(), [r]);
}

#[test]
fn pages_are_never_hidden_locked_exported_or_selected() {
    let (mut e, ..) = editor();
    let p = e.current_page();
    assert!(!e.set_visible(p, false) && !e.set_locked(p, true));
    assert!(!e.set_export_settings(p, vec![rf_model::ExportSetting::new(rf_model::ExportFormat::Png, 1.0)]));
    e.select_ids(&[p], false);
    assert!(e.selection().is_empty());
    e.select_all();
    assert!(!e.selection().contains(&p));
}

#[test]
fn a_snapshot_from_before_pages_restores_as_one_page() {
    let (mut e, ..) = editor();
    e.add_page(Some("Extra")).unwrap();
    let old = r#"{"root":{"session":4,"seq":0},"nodes":[
        {"id":{"session":4,"seq":0},"kind":"Group","name":"root","parent":null,"children":[{"session":4,"seq":1}],
         "transform":[1.0,0.0,0.0,1.0,0.0,0.0],"size":{"width":0.0,"height":0.0},"props":"None","fills":[],"strokes":[],"visible":true,"locked":true},
        {"id":{"session":4,"seq":1},"kind":"Ellipse","name":"old","parent":{"session":4,"seq":0},"children":[],
         "transform":[1.0,0.0,0.0,1.0,0.0,0.0],"size":{"width":5.0,"height":5.0},"props":"Ellipse","fills":[],"strokes":[],"visible":true,"locked":false}],
        "next_seq":2,"session":4,"guides":[{"axis":"X","position":7.0}]}"#;
    let snap = rf_io::document_from_str(&format!(r#"{{"format":"rf","version":1,"document":{old}}}"#)).unwrap();
    let before = e.current_page();
    assert!(e.restore_snapshot(&snap));
    assert_eq!(names(&e), ["Page 1"]);
    let page = e.current_page();
    let kids: Vec<String> = e.doc().children(page).iter().map(|id| e.doc().get(*id).unwrap().name.clone()).collect();
    assert_eq!(kids, ["old"]);
    assert_eq!(e.guides(), &[Guide { axis: GuideAxis::X, position: 7.0 }]);
    assert!(e.undo());
    assert_eq!(names(&e), ["Page 1", "Extra"]);
    assert_eq!(e.current_page(), before);
}

#[test]
fn an_old_clipboard_payload_pastes_into_the_current_page() {
    let (mut e, ..) = editor();
    let p2 = e.add_page(None).unwrap();
    let old = r#"{"format":"rf-clipboard","version":1,"nodes":[
        {"id":{"session":0,"seq":3},"kind":"Ellipse","name":"Ellipse 4","parent":null,"children":[],
         "transform":[1.0,0.0,0.0,1.0,500.0,500.0],"size":{"width":5.0,"height":5.0},"props":"Ellipse",
         "fills":[],"strokes":[],"visible":true,"locked":false}]}"#;
    let clip = rf_io::clipboard_from_str(old).unwrap().unwrap();
    let pasted = e.paste(&clip, Vec2::ZERO);
    assert_eq!(pasted.len(), 1);
    assert_eq!(e.doc().get(pasted[0]).unwrap().parent, Some(p2));
    assert_eq!(e.selection(), pasted.as_slice());
}

#[test]
fn a_background_colour_drag_is_one_step() {
    let (mut e, ..) = editor();
    let p = e.current_page();
    e.begin_paint_edit();
    for v in [0.1, 0.2, 0.3] {
        assert!(e.set_page_background(p, Color { r: v, g: v, b: v, a: 1.0 }));
    }
    e.end_paint_edit();
    assert!(e.undo());
    assert_eq!(e.doc().get(p).unwrap().page_background(), rf_model::DEFAULT_PAGE_BACKGROUND);
    assert!(!e.can_undo());
}
