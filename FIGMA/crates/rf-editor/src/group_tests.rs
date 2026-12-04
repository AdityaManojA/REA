//! Tests for labelled command groups and `move_node`.

use super::*;

fn rect(ed: &mut Editor, x: f64) -> NodeId {
    ed.add_shape(ShapeKind::Rectangle, Rect::new(x, 0.0, x + 10.0, 10.0)).unwrap()
}

/// Same nodes (ids are never reused, so the id counter may differ).
fn same_nodes(a: &Document, b: &Document) -> bool {
    let mut stack = vec![a.first_page()];
    while let Some(id) = stack.pop() {
        let Some(n) = a.get(id) else { return false };
        if b.get(id) != Some(n) {
            return false;
        }
        stack.extend(n.children.iter().copied());
    }
    a.first_page() == b.first_page() && a.len() == b.len()
}

fn frame(doc: &mut Document, x: f64, y: f64) -> NodeId {
    let mut n = NewNode::new(NodeKind::Frame, "F", Size::new(100.0, 100.0));
    n.transform = Affine::translate((x, y));
    let root = doc.first_page();
    let i = doc.children(root).len();
    doc.insert(root, i, n).unwrap()
}

#[test]
fn merge_last_steps_makes_one_labelled_step() {
    let mut ed = Editor::new(Document::new(1));
    let keep = rect(&mut ed, 0.0);
    let a = rect(&mut ed, 20.0);
    let b = rect(&mut ed, 40.0);
    assert!(!ed.merge_last_steps(4, "too many") && !ed.merge_last_steps(0, "none"));
    assert!(ed.merge_last_steps(2, "Assistant: two"));
    assert_eq!((ed.undo_len(), ed.undo_label()), (2, Some("Assistant: two")));
    assert!(ed.undo());
    assert!(ed.doc().get(a).is_none() && ed.doc().get(b).is_none() && ed.doc().get(keep).is_some());
    assert!(ed.redo());
    assert!(ed.doc().get(a).is_some() && ed.doc().get(b).is_some());
}

#[test]
fn group_merges_steps_into_one_labelled_step() {
    let mut ed = Editor::new(Document::new(1));
    assert!(ed.begin_group("Make two"));
    assert!(!ed.begin_group("nested"), "groups do not nest");
    let a = rect(&mut ed, 0.0);
    let b = rect(&mut ed, 20.0);
    assert!(ed.end_group());
    assert_eq!(ed.undo_label(), Some("Make two"));
    assert!(ed.undo());
    assert!(ed.doc().get(a).is_none() && ed.doc().get(b).is_none());
    assert!(!ed.can_undo());
    assert_eq!(ed.redo_label(), Some("Make two"));
    assert!(ed.redo());
    assert!(ed.doc().get(a).is_some() && ed.doc().get(b).is_some());
    assert_eq!(ed.selection(), &[b]);
}

#[test]
fn empty_group_keeps_redo_history_and_makes_no_step() {
    let mut ed = Editor::new(Document::new(1));
    rect(&mut ed, 0.0);
    ed.undo();
    assert!(ed.begin_group("nothing"));
    assert!(!ed.end_group());
    assert!(ed.can_redo() && !ed.can_undo());
    assert!(!ed.end_group(), "no group open");
}

#[test]
fn cancel_group_restores_document_history_and_saved_state() {
    let mut ed = Editor::new(Document::new(1));
    let a = rect(&mut ed, 0.0);
    let keep = rect(&mut ed, 50.0);
    ed.undo();
    ed.mark_saved();
    let before = ed.doc().clone();
    ed.select_ids(&[a], false);
    assert!(ed.begin_group("fail"));
    rect(&mut ed, 20.0);
    ed.select_ids(&[a], false);
    ed.set_fill(Color { r: 1.0, g: 0.0, b: 0.0, a: 1.0 });
    ed.delete_selection();
    assert!(ed.cancel_group());
    assert!(same_nodes(ed.doc(), &before));
    assert_eq!(ed.selection(), &[a]);
    assert!(!ed.is_dirty());
    assert!(ed.can_redo(), "redo history survives a cancelled group");
    assert!(ed.redo());
    assert!(ed.doc().get(keep).is_some());
    assert!(!ed.cancel_group(), "no group open");
}

#[test]
fn end_group_keeps_saved_state_reachable() {
    let mut ed = Editor::new(Document::new(1));
    assert!(ed.begin_group("g"));
    rect(&mut ed, 0.0);
    ed.end_group();
    assert!(ed.is_dirty());
    ed.mark_saved();
    ed.undo();
    assert!(ed.is_dirty());
    ed.redo();
    assert!(!ed.is_dirty());
}

#[test]
fn move_node_reorders_and_reparents_keeping_world_position() {
    let mut doc = Document::new(1);
    let f = frame(&mut doc, 100.0, 100.0);
    let mut ed = Editor::new(doc);
    let root = ed.doc().first_page();
    let a = rect(&mut ed, 0.0);
    let b = rect(&mut ed, 20.0);
    assert_eq!(ed.doc().children(root), &[f, a, b]);
    // z-order: send b to the back
    assert!(ed.move_node(b, root, 0));
    assert_eq!(ed.doc().children(root), &[b, f, a]);
    // reparent a into the frame, world bounds unchanged
    let wb = world_bounds(ed.doc(), a).unwrap();
    assert!(ed.move_node(a, f, 0));
    assert_eq!(ed.doc().children(f), &[a]);
    assert_eq!(ed.doc().get(a).unwrap().parent, Some(f));
    let nb = world_bounds(ed.doc(), a).unwrap();
    assert!((nb.x0 - wb.x0).abs() < 1e-9 && (nb.y1 - wb.y1).abs() < 1e-9);
    assert!(ed.undo());
    assert_eq!(ed.doc().children(root), &[b, f, a]);
    assert_eq!(ed.doc().get(a).unwrap().parent, Some(root));
    assert!(ed.undo());
    assert_eq!(ed.doc().children(root), &[f, a, b]);
    assert!(ed.redo() && ed.redo());
    assert_eq!(ed.doc().children(f), &[a]);
}

#[test]
fn move_node_rejections_change_nothing() {
    let mut doc = Document::new(1);
    let f = frame(&mut doc, 0.0, 0.0);
    let mut ed = Editor::new(doc);
    let root = ed.doc().first_page();
    let a = rect(&mut ed, 0.0);
    let before = ed.doc().clone();
    let ghost = NodeId { session: 9, seq: 9 };
    assert!(!ed.move_node(root, f, 0), "root");
    assert!(!ed.move_node(ghost, f, 0), "unknown id");
    assert!(!ed.move_node(f, ghost, 0), "unknown parent");
    assert!(!ed.move_node(f, a, 0), "cycle");
    assert!(!ed.move_node(f, f, 0), "into itself");
    assert!(!ed.move_node(a, f, 2), "index out of range");
    assert_eq!(ed.doc(), &before);
    let at = ed.doc().children(f).iter().position(|c| *c == a).unwrap();
    assert!(!ed.move_node(a, f, at), "unchanged");
}
