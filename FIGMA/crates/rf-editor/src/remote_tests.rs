use super::*;
use kurbo::Rect;
use rf_model::Color;

use crate::ShapeKind;

fn editor() -> Editor {
    Editor::new(Document::new(1))
}

fn rect(ed: &mut Editor, x: f64) -> NodeId {
    ed.add_shape(ShapeKind::Rectangle, Rect::new(x, 0.0, x + 10.0, 10.0)).unwrap()
}

/// Renames `id` as someone else would.
fn rename_remote(ed: &mut Editor, id: NodeId, name: &str) -> Touched {
    ed.apply_remote(|doc| {
        doc.get_mut(id).unwrap().name = name.into();
        Ok::<_, ()>(Touched { nodes: HashSet::from([id]), ..Touched::default() })
    })
    .unwrap()
}

fn red() -> Color {
    Color { r: 1.0, g: 0.0, b: 0.0, a: 1.0 }
}

#[test]
fn a_change_elsewhere_keeps_the_undo_of_other_nodes() {
    // b is in the file I opened, so none of my steps made it.
    let mut setup = editor();
    let b = rect(&mut setup, 20.0);
    let mut ed = Editor::new(setup.doc().clone());
    let a = rect(&mut ed, 0.0);
    ed.select_ids(&[a], false);
    ed.set_fill(red());
    let steps = ed.undo_len();
    rename_remote(&mut ed, b, "Theirs");
    assert_eq!(ed.undo_len(), steps, "nothing of mine refers to b's name");
    assert!(ed.is_dirty(), "the document differs from its file");
    assert!(ed.undo());
    assert_ne!(ed.doc().get(a).unwrap().fills, vec![rf_model::Paint::Solid(red())]);
    assert_eq!(ed.doc().get(b).unwrap().name, "Theirs", "my undo leaves their change alone");
}

#[test]
fn a_change_to_my_node_drops_my_steps_on_it_and_older_ones() {
    let mut ed = editor();
    let a = rect(&mut ed, 0.0); // step 1
    let b = rect(&mut ed, 20.0); // step 2
    ed.select_ids(&[a], false);
    ed.set_fill(red()); // step 3: refers to a
    ed.select_ids(&[b], false);
    ed.set_fill(red()); // step 4: b only
    assert_eq!(ed.undo_len(), 4);
    rename_remote(&mut ed, a, "Theirs");
    assert_eq!(ed.undo_len(), 1, "steps 1-3 go, step 4 stays");
    assert!(ed.undo());
    assert!(!ed.undo(), "nothing older is left");
    assert_eq!(ed.doc().get(a).unwrap().name, "Theirs");
    assert!(ed.doc().get(a).is_some() && ed.doc().get(b).is_some());
}

#[test]
fn redo_steps_that_refer_to_the_change_go_with_those_redone_after_them() {
    let mut ed = editor();
    let a = rect(&mut ed, 0.0);
    let b = rect(&mut ed, 20.0);
    ed.select_ids(&[a], false);
    ed.set_fill(red()); // refers to a
    ed.select_ids(&[b], false);
    ed.set_fill(red()); // b only
    assert!(ed.undo() && ed.undo());
    // Redo order: a's fill first, then b's. A change to b drops only b's.
    rename_remote(&mut ed, b, "Theirs");
    assert!(ed.redo(), "a's fill is still redoable");
    assert!(!ed.redo(), "b's fill went");
    let mut ed2 = editor();
    let a = rect(&mut ed2, 0.0);
    let b = rect(&mut ed2, 20.0);
    ed2.select_ids(&[a], false);
    ed2.set_fill(red());
    ed2.select_ids(&[b], false);
    ed2.set_fill(red());
    assert!(ed2.undo() && ed2.undo());
    rename_remote(&mut ed2, a, "Theirs");
    assert!(!ed2.redo(), "b's fill is redone after a's, which went");
}

#[test]
fn inserts_survive_siblings_added_but_not_siblings_removed() {
    let mut ed = editor();
    let page = ed.current_page();
    let mine = rect(&mut ed, 0.0);
    // Someone adds a layer to the same page: the page grew, my insert can still be undone.
    let theirs = ed
        .apply_remote(|doc| {
            let id = doc.insert(page, 0, rf_model::NewNode::new(rf_model::NodeKind::Ellipse, "Theirs", kurbo::Size::new(5.0, 5.0))).unwrap();
            Ok::<_, ()>(Touched { nodes: HashSet::from([id]), parents: HashSet::from([page]), ..Touched::default() })
        })
        .unwrap()
        .nodes
        .into_iter()
        .next()
        .unwrap();
    assert_eq!(ed.undo_len(), 1);
    // Someone removes it again: the page lost a child, so my insert's index may be stale.
    ed.apply_remote(|doc| {
        doc.remove(theirs).unwrap();
        Ok::<_, ()>(Touched { removed: HashSet::from([theirs]), parents: HashSet::from([page]), lost: HashSet::from([page]), ..Touched::default() })
    })
    .unwrap();
    assert_eq!(ed.undo_len(), 0);
    assert!(ed.doc().get(mine).is_some());
}

#[test]
fn removed_nodes_leave_the_selection_and_a_removed_page_gives_way() {
    let mut ed = editor();
    let p1 = ed.current_page();
    let a = rect(&mut ed, 0.0);
    let b = rect(&mut ed, 20.0);
    let p2 = ed.add_page(Some("Two")).unwrap();
    assert_eq!(ed.current_page(), p2);
    let c = rect(&mut ed, 0.0);
    ed.select_ids(&[c], false);
    ed.apply_remote(|doc| {
        let removed: HashSet<NodeId> = doc.remove(p2).unwrap().into_iter().map(|n| n.id).collect();
        let root = doc.root();
        Ok::<_, ()>(Touched { removed, parents: HashSet::from([root]), lost: HashSet::from([root]), ..Touched::default() })
    })
    .unwrap();
    assert_eq!(ed.current_page(), p1);
    assert!(ed.selection().is_empty());
    ed.select_ids(&[a, b], false);
    ed.apply_remote(|doc| {
        doc.remove(a).unwrap();
        Ok::<_, ()>(Touched { removed: HashSet::from([a]), parents: HashSet::from([p1]), lost: HashSet::from([p1]), ..Touched::default() })
    })
    .unwrap();
    assert_eq!(ed.selection(), &[b]);
}

#[test]
fn a_property_session_continues_in_a_new_step_when_its_step_went() {
    let mut ed = editor();
    let a = rect(&mut ed, 0.0);
    ed.select_ids(&[a], false);
    ed.begin_paint_edit();
    ed.set_fill(red());
    rename_remote(&mut ed, a, "Theirs");
    assert_eq!(ed.undo_len(), 0);
    ed.set_fill(Color { r: 0.0, g: 1.0, b: 0.0, a: 1.0 });
    ed.end_paint_edit();
    assert_eq!(ed.undo_len(), 1, "the rest of the session is one new step");
    assert!(ed.undo());
    assert_eq!(ed.doc().get(a).unwrap().fills, vec![rf_model::Paint::Solid(red())], "undo goes back to where the remote change left it");
}

#[test]
fn style_and_variable_changes_drop_document_data_steps() {
    let mut ed = editor();
    let a = rect(&mut ed, 0.0);
    ed.select_ids(&[a], false);
    let style = ed.create_style(a, crate::StyleSlot::Fill, "Brand").unwrap();
    assert!(ed.doc().data().style(style).is_some());
    let steps = ed.undo_len();
    assert!(steps >= 2);
    ed.apply_remote(|doc| {
        doc.data_mut().scripts.clear();
        Ok::<_, ()>(Touched { data: true, ..Touched::default() })
    })
    .unwrap();
    assert!(ed.undo_len() < steps, "the style step went");
    let e: Result<Touched, &str> = ed.apply_remote(|_| Err("invalid"));
    assert_eq!(e, Err("invalid"));
}
