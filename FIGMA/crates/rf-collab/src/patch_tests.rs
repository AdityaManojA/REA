use super::*;
use crate::client::same_document;
use kurbo::Rect;
use rf_editor::{Editor, ShapeKind, ZOrder};
use rf_model::{Color, Paint};

fn editor(doc: &Document) -> Editor {
    Editor::new(doc.clone())
}

fn start() -> Document {
    let mut ed = Editor::new(Document::new(1));
    for i in 0..4 {
        ed.add_shape(ShapeKind::Rectangle, Rect::new(f64::from(i) * 20.0, 0.0, f64::from(i) * 20.0 + 10.0, 10.0)).unwrap();
    }
    ed.doc().clone()
}

/// The page's layers, bottom first.
fn layers(doc: &Document) -> Vec<NodeId> {
    doc.children(doc.first_page()).to_vec()
}

fn red() -> Paint {
    Paint::Solid(Color { r: 1.0, g: 0.0, b: 0.0, a: 1.0 })
}

/// The host's side: merges `c` into `doc` and checks it as the host does.
fn host_apply(doc: &mut Document, c: &Change) -> Applied {
    let a = apply_change(doc, c).unwrap();
    rf_io::validate_document(doc).unwrap();
    a
}

#[test]
fn a_diff_applied_by_the_host_gives_the_same_document() {
    let base = start();
    let mut ed = editor(&base);
    let ids = layers(&base);
    // Fields, structure (group, z-order), removal, a new page, a style.
    ed.select_ids(&[ids[0]], false);
    ed.set_fill(Color { r: 1.0, g: 0.0, b: 0.0, a: 1.0 });
    ed.rename(ids[1], "Renamed".into());
    ed.select_ids(&[ids[1], ids[2]], false);
    ed.group_selection().unwrap();
    ed.select_ids(&[ids[0]], false);
    ed.reorder(ZOrder::Front);
    ed.select_ids(&[ids[3]], false);
    ed.delete_selection();
    ed.select_ids(&[ids[0]], false);
    ed.create_style(ids[0], rf_editor::StyleSlot::Fill, "Brand").unwrap();
    ed.add_page(Some("Two")).unwrap();
    ed.add_shape(ShapeKind::Ellipse, Rect::new(0.0, 0.0, 5.0, 5.0)).unwrap();
    let c = diff(&base, ed.doc(), &HashSet::new());
    assert!(!c.created.is_empty() && !c.updated.is_empty() && !c.moves.is_empty() && !c.removed.is_empty() && !c.data.is_empty());
    // Through JSON, as on the wire.
    let c: Change = serde_json::from_slice(&serde_json::to_vec(&c).unwrap()).unwrap();
    let mut host = base.clone();
    host_apply(&mut host, &c);
    assert!(same_document(&host, ed.doc()));
    assert!(diff(&host, ed.doc(), &HashSet::new()).is_empty(), "nothing left to send");
}

#[test]
fn only_changed_fields_travel_and_both_people_keep_theirs() {
    let base = start();
    let x = layers(&base)[0];
    let (mut a, mut b) = (editor(&base), editor(&base));
    a.rename(x, "Ann's name".into());
    b.select_ids(&[x], false);
    b.set_fill(Color { r: 1.0, g: 0.0, b: 0.0, a: 1.0 });
    let (ca, cb) = (diff(&base, a.doc(), &HashSet::new()), diff(&base, b.doc(), &HashSet::new()));
    assert_eq!(ca.updated.len(), 1);
    assert_eq!(ca.updated[0].set.keys().collect::<Vec<_>>(), vec!["name"]);
    let mut host = base.clone();
    host_apply(&mut host, &ca);
    host_apply(&mut host, &cb);
    let n = host.get(x).unwrap();
    assert_eq!((n.name.as_str(), &n.fills), ("Ann's name", &vec![red()]));
}

#[test]
fn layers_added_at_once_to_one_page_both_stay_in_order() {
    let base = start();
    let (mut a, mut b) = (editor(&base), editor(&base));
    let na = a.add_shape(ShapeKind::Star, Rect::new(0.0, 50.0, 10.0, 60.0)).unwrap();
    // B's document with another id session (the host hands one to each person).
    let mut v = serde_json::to_value(b.doc()).unwrap();
    v["session"] = 7.into();
    b.replace_document(serde_json::from_value(v).unwrap());
    let nb = b.add_shape(ShapeKind::Ellipse, Rect::new(0.0, 80.0, 10.0, 90.0)).unwrap();
    assert_ne!(na, nb);
    let mut host = base.clone();
    host_apply(&mut host, &diff(&base, a.doc(), &HashSet::new()));
    host_apply(&mut host, &diff(&base, b.doc(), &HashSet::new()));
    let l = layers(&host);
    assert_eq!(&l[..4], &layers(&base)[..]);
    assert_eq!(&l[4..], &[na, nb]);
}

#[test]
fn a_removal_wins_over_edits_inside_what_it_removes() {
    let base = start();
    let ids = layers(&base);
    let mut a = editor(&base);
    a.select_ids(&[ids[0], ids[1]], false);
    let g = a.group_selection().unwrap();
    let grouped = a.doc().clone();
    let mut host = base.clone();
    host_apply(&mut host, &diff(&base, &grouped, &HashSet::new()));
    // B renames a layer inside the group while A deletes the group.
    let (mut a, mut b) = (editor(&grouped), editor(&grouped));
    a.select_ids(&[g], false);
    a.delete_selection();
    b.rename(ids[0], "Inside".into());
    let ca = diff(&grouped, a.doc(), &HashSet::new());
    let cb = diff(&grouped, b.doc(), &HashSet::new());
    let mut h1 = host.clone();
    host_apply(&mut h1, &ca);
    let applied = host_apply(&mut h1, &cb);
    assert!(h1.get(ids[0]).is_none() && h1.get(g).is_none());
    assert!(applied.fields.is_empty(), "the rename of a removed layer changes nothing");
    let mut h2 = host.clone();
    host_apply(&mut h2, &cb);
    let applied = host_apply(&mut h2, &ca);
    assert!(h2.get(ids[0]).is_none());
    assert!(applied.touched.removed.contains(&ids[0]) && applied.touched.removed.contains(&g));
}

#[test]
fn moves_keep_the_longest_run_in_order() {
    let id = |n: u32| NodeId { session: 1, seq: n };
    let p = id(0);
    let ids = |v: &[u32]| v.iter().map(|n| id(*n)).collect::<Vec<_>>();
    assert!(moves_for(p, &ids(&[1, 2, 3]), &ids(&[1, 2, 3])).is_empty());
    // One layer brought to the front: one move, on top.
    assert_eq!(moves_for(p, &ids(&[1, 2, 3, 4]), &ids(&[2, 3, 4, 1])), vec![Move { node: id(1), parent: p, before: None }]);
    // Inserted in the middle.
    assert_eq!(moves_for(p, &ids(&[1, 3]), &ids(&[1, 2, 3])), vec![Move { node: id(2), parent: p, before: Some(id(3)) }]);
    // Reversed: all but one move, top first.
    let m = moves_for(p, &ids(&[1, 2, 3]), &ids(&[3, 2, 1]));
    assert_eq!(m.len(), 2);
    let mut list = ids(&[1, 2, 3]);
    for m in m {
        list.retain(|x| *x != m.node);
        let at = slot(&list, m.before);
        list.insert(at, m.node);
    }
    assert_eq!(list, ids(&[3, 2, 1]));
    assert_eq!(moves_for(p, &[], &ids(&[5]))[0].before, None);
    assert_eq!(longest_increasing(&[3, 1, 2, 5, 4]).len(), 3);
}

#[test]
fn patches_keep_what_is_still_waiting_for_the_host() {
    let base = start();
    let ids = layers(&base);
    // Mine, sent and not acknowledged: rename, a new layer on top, the bottom layer removed.
    let mut mine = editor(&base);
    mine.rename(ids[1], "Mine".into());
    let new = mine.add_shape(ShapeKind::Ellipse, Rect::new(0.0, 30.0, 5.0, 35.0)).unwrap();
    mine.select_ids(&[ids[0]], false);
    mine.delete_selection();
    let c = diff(&base, mine.doc(), &HashSet::new());
    // Theirs, merged first by the host: renames the same layer and another, adds a layer.
    let mut theirs = editor(&base);
    theirs.rename(ids[1], "Theirs".into());
    theirs.rename(ids[2], "Also theirs".into());
    let mut v = serde_json::to_value(theirs.doc()).unwrap();
    v["session"] = 9.into();
    theirs.replace_document(serde_json::from_value(v).unwrap());
    let other = theirs.add_shape(ShapeKind::Star, Rect::new(0.0, 60.0, 5.0, 65.0)).unwrap();
    let mut host = base.clone();
    let a = host_apply(&mut host, &diff(&base, theirs.doc(), &HashSet::new()));
    let patch = a.patch(&host);
    let pending = PendingView::of([&c]);
    let mut doc = mine.doc().clone();
    let t = apply_patch(&mut doc, &patch, &pending).unwrap();
    rf_io::validate_document(&doc).unwrap();
    assert_eq!(doc.get(ids[1]).unwrap().name, "Mine", "my rename waits for the host");
    assert_eq!(doc.get(ids[2]).unwrap().name, "Also theirs");
    assert!(doc.get(ids[0]).is_none(), "my removal stays");
    assert_eq!(&layers(&doc)[layers(&doc).len() - 2..], &[other, new], "both new layers; mine on top, where the host will put it");
    assert!(t.nodes.contains(&other) && t.nodes.contains(&ids[2]) && !t.nodes.contains(&ids[1]));
    // Then the host merges mine and everyone converges.
    let a = host_apply(&mut host, &c);
    let mut doc2 = doc.clone();
    apply_patch(&mut doc2, &a.patch(&host), &PendingView::default()).unwrap();
    assert!(same_document(&doc2, &host));
}

#[test]
fn ids_in_a_document_give_the_highest_session() {
    let doc = start();
    let v: Value = serde_json::from_str(&rf_io::document_to_string(&doc).unwrap()).unwrap();
    assert_eq!(max_session(&v), 1);
    let v = serde_json::json!({"a": [{"session": 4, "seq": 1}], "session": 2});
    assert_eq!(max_session(&v), 4);
}

#[test]
fn bad_images_and_duplicate_creations_are_refused() {
    let base = start();
    let mut ed = editor(&base);
    let n = ed.add_shape(ShapeKind::Rectangle, Rect::new(0.0, 0.0, 5.0, 5.0)).unwrap();
    let mut c = diff(&base, ed.doc(), &HashSet::new());
    let dup = c.created[0].clone();
    c.created.push(dup);
    assert!(apply_change(&mut base.clone(), &c).is_err());
    let mut c = diff(&base, ed.doc(), &HashSet::new());
    // Created again (an undo of a removal): its fields are set.
    let mut again = base.clone();
    apply_change(&mut again, &c).unwrap();
    c.created[0].name = "Again".into();
    apply_change(&mut again, &c).unwrap();
    assert_eq!(again.get(n).unwrap().name, "Again");
    rf_io::validate_document(&again).unwrap();
    let png = rf_io::encode_png(1, 1, &[0, 0, 0, 255]).unwrap();
    let blob = rf_model::ImageBlob { format: rf_model::ImageFormat::Png, width: 1, height: 1, bytes: png.into() };
    c.images.insert(ImageId("0".repeat(32)), blob);
    assert!(apply_change(&mut base.clone(), &c).unwrap_err().contains("does not match"));
}
