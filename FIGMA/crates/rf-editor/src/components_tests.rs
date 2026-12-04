//! Components and instances: commands, sync (settle stage 1), overrides, refusals, undo.

use std::collections::BTreeMap;

use kurbo::{Rect, Size};
use rf_model::{
    AutoLayout, BindField, Color, CollectionId, PropDef, PropValue, Constraint, Constraints, LayoutItem, NodeProps, OverrideField, Paint, SizeMode, StyleId, TextProps,
    VariableId,
};

use super::*;
use crate::{Handle, ShapeKind};

fn solid(r: f32) -> Paint {
    Paint::Solid(Color { r, g: 0.0, b: 0.0, a: 1.0 })
}

/// Every node reachable from the root, by id: the document as undo must restore it.
fn tree(doc: &Document) -> BTreeMap<NodeId, Node> {
    let mut out = BTreeMap::new();
    let mut stack = vec![doc.root()];
    while let Some(id) = stack.pop() {
        let n = doc.get(id).unwrap();
        stack.extend(n.children.iter().copied());
        out.insert(id, n.clone());
    }
    out
}

/// A main component "Card" (100×50 artboard at the origin) holding rectangle `r` and text
/// `t`; returns (editor, main, r, t).
fn card() -> (Editor, NodeId, NodeId, NodeId) {
    let mut e = Editor::new(Document::new(1));
    let f = e.add_frame(Rect::new(0.0, 0.0, 100.0, 50.0)).unwrap();
    let r = e.add_shape(ShapeKind::Rectangle, Rect::new(10.0, 10.0, 30.0, 30.0)).unwrap();
    let t = e.add_text(Point::new(40.0, 10.0), TextProps::new("Hi", 12.0), Size::new(20.0, 12.0)).unwrap();
    assert_eq!(e.doc().get(r).unwrap().parent, Some(f));
    e.select_ids(&[f], false);
    assert_eq!(e.create_component(), Ok(f));
    e.doc.get_mut(f).unwrap().name = "Card".into();
    (e, f, r, t)
}

/// The instance node mirroring main node `src` inside instance `inst`.
fn mirror(e: &Editor, inst: NodeId, src: NodeId) -> NodeId {
    subtree(e.doc(), inst).into_iter().find(|n| n.origin == Some(src)).map(|n| n.id).unwrap()
}

fn set_fill(e: &mut Editor, id: NodeId, p: Paint) {
    e.select_ids(&[id], false);
    e.set_fills(vec![p]);
}

#[test]
fn create_instance_copies_the_main_with_origins() {
    let (mut e, m, r, t) = card();
    let i = e.create_instance(m, Point::new(300.0, 100.0)).unwrap();
    let n = e.doc().get(i).unwrap();
    assert_eq!(n.link, Some(ComponentLink::Instance { main: m }));
    assert_eq!(n.name, "Card");
    assert_eq!(n.size, Size::new(100.0, 50.0));
    assert_eq!(n.transform, Affine::translate((250.0, 75.0)));
    assert_eq!(n.children.len(), 2);
    let (ri, ti) = (mirror(&e, i, r), mirror(&e, i, t));
    assert_ne!(ri, r);
    assert_eq!(e.doc().get(ri).unwrap().transform, e.doc().get(r).unwrap().transform);
    assert_eq!(e.doc().get(ti).unwrap().props, e.doc().get(t).unwrap().props);
    assert!(e.doc().get(ri).unwrap().overrides.is_empty());
    assert_eq!(e.selection(), &[i]);
    // One step: undo removes the whole instance.
    e.undo();
    assert!(e.doc().get(i).is_none() && e.doc().get(ri).is_none());
    // Not a main.
    assert_eq!(e.create_instance(r, Point::ORIGIN), Err(ComponentError::NotMain));
}

#[test]
fn a_main_edit_reaches_every_instance_on_every_page_in_one_step() {
    let (mut e, m, r, _) = card();
    let a = e.create_instance(m, Point::new(300.0, 100.0)).unwrap();
    let p2 = e.add_page(None).unwrap();
    let b = e.create_instance(m, Point::new(0.0, 0.0)).unwrap();
    assert_eq!(e.doc().get(b).unwrap().parent, Some(p2));
    let first = e.doc().first_page();
    e.set_current_page(first);
    let before = tree(e.doc());
    let steps = e.undo.len();
    set_fill(&mut e, r, solid(0.5));
    assert_eq!(e.undo.len(), steps + 1, "one undo step");
    for i in [a, b] {
        assert_eq!(e.doc().get(mirror(&e, i, r)).unwrap().fills, vec![solid(0.5)]);
    }
    let after = tree(e.doc());
    e.undo();
    assert_eq!(tree(e.doc()), before, "undo restores exactly");
    e.redo();
    assert_eq!(tree(e.doc()), after, "redo too");
}

#[test]
fn overrides_survive_sync_and_reset_brings_the_main_back() {
    let (mut e, m, r, t) = card();
    let i = e.create_instance(m, Point::new(300.0, 100.0)).unwrap();
    let ri = mirror(&e, i, r);
    set_fill(&mut e, ri, solid(0.25));
    assert_eq!(e.doc().get(ri).unwrap().overrides, vec![OverrideField::Fills]);
    // Main changes fill and opacity: the overridden fill stays, opacity follows.
    set_fill(&mut e, r, solid(0.75));
    e.select_ids(&[r], false);
    e.set_opacity(0.5);
    let n = e.doc().get(ri).unwrap();
    assert_eq!((n.fills.clone(), n.opacity), (vec![solid(0.25)], 0.5));
    // Text override.
    let ti = mirror(&e, i, t);
    let mut p = TextProps::new("Bye", 12.0);
    p.auto_resize = rf_model::TextAutoResize::WidthAndHeight;
    assert!(e.set_text(ti, p.clone(), Size::new(25.0, 12.0)));
    assert_eq!(e.doc().get(ti).unwrap().overrides, vec![OverrideField::Text]);
    assert!(e.set_text(t, TextProps::new("Main", 12.0), Size::new(30.0, 12.0)));
    assert!(matches!(&e.doc().get(ti).unwrap().props, NodeProps::Text(q) if q.content == "Bye"));
    assert_eq!(e.doc().get(ti).unwrap().size, Size::new(25.0, 12.0), "an overridden text keeps its box");
    // Reset one node, then the whole instance.
    assert_eq!(e.reset_overrides(ri), Ok(()));
    assert_eq!(e.doc().get(ri).unwrap().fills, vec![solid(0.75)]);
    assert!(e.doc().get(ri).unwrap().overrides.is_empty());
    assert_eq!(e.doc().get(ti).unwrap().overrides, vec![OverrideField::Text]);
    assert_eq!(e.reset_overrides(i), Ok(()));
    assert!(matches!(&e.doc().get(ti).unwrap().props, NodeProps::Text(q) if q.content == "Main"));
    assert_eq!(e.doc().get(ti).unwrap().size, Size::new(30.0, 12.0));
    // Setting a value equal to the main's is not an override.
    let steps = e.undo.len();
    set_fill(&mut e, ri, solid(0.75));
    assert_eq!(e.undo.len(), steps);
    assert_eq!(e.reset_overrides(r), Err(ComponentError::NotInstance));
}

#[test]
fn inner_geometry_follows_the_main_and_the_instance_size_by_constraints() {
    let (mut e, m, r, _) = card();
    assert!(e.set_constraints(r, Constraints { horizontal: Constraint::Max, vertical: Constraint::Min }));
    let i = e.create_instance(m, Point::new(300.0, 100.0)).unwrap();
    let ri = mirror(&e, i, r);
    // Resize the instance: Size override, the rectangle keeps its right margin.
    e.select_ids(&[i], false);
    e.begin_resize(Handle::Right);
    e.update_drag(Vec2::new(50.0, 0.0));
    e.end_drag();
    let n = e.doc().get(i).unwrap();
    assert_eq!((n.size, n.overrides.clone()), (Size::new(150.0, 50.0), vec![OverrideField::Size]));
    assert_eq!(e.doc().get(ri).unwrap().transform, Affine::translate((60.0, 10.0)));
    // Moving an inner layer by hand does not stick: geometry is not an override.
    e.select_ids(&[ri], false);
    e.nudge(Vec2::new(5.0, 0.0));
    assert_eq!(e.doc().get(ri).unwrap().transform, Affine::translate((60.0, 10.0)));
    // The main's rectangle moves: the instance's follows, right-anchored.
    e.select_ids(&[r], false);
    e.nudge(Vec2::new(-5.0, 0.0));
    assert_eq!(e.doc().get(ri).unwrap().transform, Affine::translate((55.0, 10.0)));
}

#[test]
fn structure_changes_under_a_main_add_remove_and_reorder_instance_children() {
    let (mut e, m, r, t) = card();
    let i = e.create_instance(m, Point::new(300.0, 100.0)).unwrap();
    let ti = mirror(&e, i, t);
    // Add.
    let c = e.add_shape(ShapeKind::Ellipse, Rect::new(60.0, 30.0, 70.0, 40.0)).unwrap();
    assert_eq!(e.doc().get(c).unwrap().parent, Some(m));
    let ci = mirror(&e, i, c);
    assert_eq!(e.doc().get(i).unwrap().children.len(), 3);
    // Reorder: the ellipse to the back.
    e.select_ids(&[c], false);
    assert!(e.reorder(crate::ZOrder::Back));
    assert_eq!(e.doc().get(i).unwrap().children, vec![ci, mirror(&e, i, r), ti]);
    // Remove.
    e.select_ids(&[r], false);
    e.delete_selection();
    assert_eq!(e.doc().get(i).unwrap().children, vec![ci, ti]);
    assert_eq!(ti, mirror(&e, i, t), "kept nodes keep their ids");
    // A group inside the main shows up as a group with its children.
    e.select_ids(&[c, t], false);
    let g = e.group_selection().unwrap();
    let gi = mirror(&e, i, g);
    assert_eq!(e.doc().get(gi).unwrap().children.len(), 2);
    assert!(e.doc().get(gi).unwrap().children.iter().all(|x| e.doc().get(*x).unwrap().origin.is_some()));
}

#[test]
fn nested_instances_sync_in_dependency_order() {
    // Button (main) inside Card (main); an instance of Card on the page.
    let (mut e, card_main, _, _) = card();
    let b = e.add_frame(Rect::new(0.0, 200.0, 40.0, 220.0)).unwrap();
    let label = e.add_shape(ShapeKind::Rectangle, Rect::new(5.0, 205.0, 15.0, 215.0)).unwrap();
    e.select_ids(&[b], false);
    e.create_component().unwrap();
    // Put a Button instance into the Card main (at the card's centre).
    let ib = e.create_instance(b, Point::new(50.0, 25.0)).unwrap();
    assert_eq!(e.doc().get(ib).unwrap().parent, Some(card_main));
    let ic = e.create_instance(card_main, Point::new(300.0, 100.0)).unwrap();
    let mirror_b = mirror(&e, ic, ib);
    assert_eq!(e.doc().get(mirror_b).unwrap().link, Some(ComponentLink::Instance { main: b }));
    let deep = mirror(&e, ic, mirror(&e, ib, label));
    // Editing Button reaches the Button inside the Card instance (through the Card main).
    set_fill(&mut e, label, solid(0.5));
    assert_eq!(e.doc().get(deep).unwrap().fills, vec![solid(0.5)]);
    // An override on the nested instance inside the Card main shows in Card's instances.
    let lb = mirror(&e, ib, label);
    set_fill(&mut e, lb, solid(0.125));
    assert_eq!(e.doc().get(lb).unwrap().overrides, vec![OverrideField::Fills]);
    assert_eq!(e.doc().get(deep).unwrap().fills, vec![solid(0.125)]);
    assert!(e.doc().get(deep).unwrap().overrides.is_empty());
    // And an override on the deep node itself sticks across a Button edit.
    set_fill(&mut e, deep, solid(1.0));
    set_fill(&mut e, label, solid(0.0));
    assert_eq!(e.doc().get(deep).unwrap().fills, vec![solid(1.0)]);
    // "Go to main" from the deep node selects Button.
    assert_eq!(e.go_to_main(deep), Ok(b));
    assert_eq!(e.selection(), &[b]);
    // Detach / swap only on outer instances.
    assert_eq!(e.detach(&[mirror_b]), Err(ComponentError::NotInstance));
}

#[test]
fn detach_keeps_the_look_and_frees_nested_instances() {
    let (mut e, card_main, r, _) = card();
    let b = e.add_frame(Rect::new(0.0, 200.0, 40.0, 220.0)).unwrap();
    let label = e.add_shape(ShapeKind::Rectangle, Rect::new(5.0, 205.0, 15.0, 215.0)).unwrap();
    e.select_ids(&[b], false);
    e.create_component().unwrap();
    let ib = e.create_instance(b, Point::new(50.0, 25.0)).unwrap();
    let ic = e.create_instance(card_main, Point::new(300.0, 100.0)).unwrap();
    let ri = mirror(&e, ic, r);
    set_fill(&mut e, ri, solid(0.25));
    let nested = mirror(&e, ic, ib);
    let deep = mirror(&e, ic, mirror(&e, ib, label));
    let look = tree(e.doc());
    e.select_ids(&[ic], false);
    assert_eq!(e.detach(&[ic]), Ok(vec![ic]));
    let n = e.doc().get(ic).unwrap();
    assert_eq!(n.link, None);
    let ri_now = e.doc().get(ri).unwrap();
    assert_eq!((ri_now.origin, ri_now.overrides.clone(), ri_now.fills.clone()), (None, vec![], vec![solid(0.25)]));
    // The nested Button instance is now an instance of Button itself.
    let nb = e.doc().get(nested).unwrap();
    assert_eq!((nb.link, nb.origin), (Some(ComponentLink::Instance { main: b }), None));
    assert_eq!(e.doc().get(deep).unwrap().origin, Some(label));
    for (id, old) in &look {
        let now = e.doc().get(*id).unwrap();
        assert_eq!((now.fills.clone(), now.transform, now.size), (old.fills.clone(), old.transform, old.size), "looks the same");
    }
    // Card edits no longer reach it; Button edits still reach the freed nested one.
    set_fill(&mut e, r, solid(0.9));
    assert_eq!(e.doc().get(ri).unwrap().fills, vec![solid(0.25)]);
    set_fill(&mut e, label, solid(0.6));
    assert_eq!(e.doc().get(deep).unwrap().fills, vec![solid(0.6)]);
    assert_eq!(e.detach(&[r]), Err(ComponentError::NotInstance));
}

#[test]
fn swap_keeps_overrides_only_for_the_same_structure() {
    let (mut e, m, r, t) = card();
    // A second main with the same shape (frame: rect, text) and a third with another.
    e.select_ids(&[m], false);
    e.duplicate_selection();
    let m2 = e.selection()[0];
    assert_eq!(e.doc().get(m2).unwrap().link, Some(ComponentLink::Main), "a duplicated main is a new main");
    let m3 = e.add_frame(Rect::new(0.0, 300.0, 60.0, 360.0)).unwrap();
    e.add_shape(ShapeKind::Ellipse, Rect::new(5.0, 305.0, 15.0, 315.0)).unwrap();
    e.select_ids(&[m3], false);
    e.create_component().unwrap();
    let i = e.create_instance(m, Point::new(300.0, 100.0)).unwrap();
    let ri = mirror(&e, i, r);
    set_fill(&mut e, ri, solid(0.25));
    assert_eq!(e.swap(i, m2), Ok(()));
    let r2 = e.doc().get(m2).unwrap().children[0];
    assert_eq!(e.doc().get(ri).unwrap().origin, Some(r2), "same node, now mirroring the new main");
    assert_eq!(e.doc().get(ri).unwrap().fills, vec![solid(0.25)]);
    let t2 = e.doc().get(m2).unwrap().children[1];
    assert_eq!(e.doc().get(mirror(&e, i, t2)).unwrap().kind, e.doc().get(t).unwrap().kind);
    // Different structure: overrides dropped, children rebuilt.
    assert_eq!(e.swap(i, m3), Ok(()));
    let kids = &e.doc().get(i).unwrap().children;
    assert_eq!(kids.len(), 1);
    assert!(subtree(e.doc(), i).iter().all(|n| n.overrides.is_empty()));
    assert_eq!(e.doc().get(i).unwrap().size, Size::new(60.0, 60.0));
    assert_eq!(e.swap(i, r), Err(ComponentError::NotMain));
    // Undo goes back to m2 exactly.
    e.undo();
    assert_eq!(e.doc().get(i).unwrap().link, Some(ComponentLink::Instance { main: m2 }));
    assert_eq!(e.doc().get(ri).unwrap().fills, vec![solid(0.25)]);
}

#[test]
fn deleting_a_main_keeps_its_instances_and_restore_brings_it_back() {
    let (mut e, m, r, t) = card();
    let i = e.create_instance(m, Point::new(300.0, 100.0)).unwrap();
    let ri = mirror(&e, i, r);
    set_fill(&mut e, ri, solid(0.25));
    let before = tree(e.doc());
    let steps = e.undo.len();
    e.select_ids(&[m], false);
    e.delete_selection();
    assert_eq!(e.undo.len(), steps + 1);
    // The instance keeps its link and origins (and stops syncing).
    assert_eq!(e.doc().get(i).unwrap().link, Some(ComponentLink::Instance { main: m }));
    assert_eq!(e.doc().get(ri).unwrap().origin, Some(r));
    assert!(rf_io_valid(e.doc()));
    assert_eq!(e.go_to_main(ri), Err(ComponentError::MainMissing));
    assert_eq!(e.push_to_main(i), Err(ComponentError::MainMissing));
    e.undo();
    assert_eq!(tree(e.doc()), before);
    assert_eq!(e.restore_main(i), Err(ComponentError::MainExists));
    e.redo();
    // Restore: the main comes back with its ids, beside the instance, looking like it.
    let steps = e.undo.len();
    assert_eq!(e.restore_main(i), Ok(m));
    assert_eq!(e.undo.len(), steps + 1);
    let main = e.doc().get(m).unwrap();
    assert_eq!((main.link, main.parent, main.children.clone()), (Some(ComponentLink::Main), Some(e.current_page()), vec![r, t]));
    assert_eq!(rf_scene::world_bounds(e.doc(), m).unwrap().x0, rf_scene::world_bounds(e.doc(), i).unwrap().x1 + 40.0);
    assert_eq!(e.doc().get(r).unwrap().fills, vec![solid(0.25)]);
    assert!(e.doc().get(ri).unwrap().overrides.is_empty());
    assert_eq!(e.selection(), &[m]);
    // Instances follow it again.
    set_fill(&mut e, r, solid(0.5));
    assert_eq!(e.doc().get(ri).unwrap().fills, vec![solid(0.5)]);
    assert!(rf_io_valid(e.doc()));
    e.undo();
    e.undo();
    assert!(e.doc().get(m).is_none());
    assert_eq!(e.doc().get(ri).unwrap().fills, vec![solid(0.25)]);
    assert_eq!(e.restore_main(r), Err(ComponentError::NotInstance));
}

#[test]
fn restoring_a_main_with_a_nested_instance_relinks_the_nested_layers() {
    let (mut e, card_main, _, _) = card();
    let b = e.add_frame(Rect::new(0.0, 200.0, 40.0, 220.0)).unwrap();
    let label = e.add_shape(ShapeKind::Rectangle, Rect::new(5.0, 205.0, 15.0, 215.0)).unwrap();
    e.select_ids(&[b], false);
    e.create_component().unwrap();
    let ib = e.create_instance(b, Point::new(50.0, 25.0)).unwrap();
    let lb = mirror(&e, ib, label);
    let ic = e.create_instance(card_main, Point::new(300.0, 100.0)).unwrap();
    let deep = mirror(&e, ic, lb);
    set_fill(&mut e, deep, solid(0.25));
    e.select_ids(&[card_main], false);
    e.delete_selection();
    assert!(e.doc().get(ib).is_none());
    assert_eq!(e.restore_main(ic), Ok(card_main));
    // The nested Button instance is back, mirroring Button, with the instance's look as
    // an override.
    let n = e.doc().get(ib).unwrap();
    assert_eq!((n.link, n.origin), (Some(ComponentLink::Instance { main: b }), None));
    let l = e.doc().get(lb).unwrap();
    assert_eq!((l.origin, l.overrides.clone(), l.fills.clone()), (Some(label), vec![OverrideField::Fills], vec![solid(0.25)]));
    assert_eq!(mirror(&e, ic, lb), deep, "the instance keeps its layers");
    assert!(rf_io_valid(e.doc()));
    // Button edits still reach the nested layers (not the overridden fill).
    e.select_ids(&[label], false);
    e.set_opacity(0.5);
    assert_eq!(e.doc().get(deep).unwrap().opacity, 0.5);
}

/// No dangling links (what a file needs); an instance may keep the id of a deleted main.
fn rf_io_valid(doc: &Document) -> bool {
    let missing = |id: NodeId| rf_model::outer_instance(doc, id).and_then(|i| doc.get(i)?.link?.main()).is_some_and(|m| doc.get(m).is_none());
    tree(doc).values().all(|n| {
        n.origin.is_none_or(|o| doc.get(o).is_some() || missing(n.id))
            && n.link.and_then(ComponentLink::main).is_none_or(|m| doc.get(m).is_none_or(|m| m.link == Some(ComponentLink::Main)))
    })
}

#[test]
fn cycles_are_refused() {
    let (mut e, m, _, _) = card();
    let i = e.create_instance(m, Point::new(300.0, 100.0)).unwrap();
    // An instance moved into its own main.
    let before = tree(e.doc());
    let steps = e.undo.len();
    e.move_node(i, m, 0);
    assert_eq!(e.undo.len(), steps);
    assert_eq!(tree(e.doc()), before);
    assert_eq!(e.take_refusal().as_deref(), Some(ComponentError::Cycle.to_string().as_str()));
    assert_eq!(e.take_refusal(), None);
    // Through nesting: Card holds a Button instance; a Card instance into Button.
    let b = e.add_frame(Rect::new(0.0, 200.0, 40.0, 220.0)).unwrap();
    e.select_ids(&[b], false);
    e.create_component().unwrap();
    e.create_instance(b, Point::new(50.0, 25.0)).unwrap();
    assert_eq!(e.create_instance(m, Point::new(20.0, 210.0)), Err(ComponentError::Cycle));
    // Swapping that Button instance's main to Card would make Card contain itself.
    let ib = e.selection()[0];
    assert_eq!(e.swap(ib, m), Err(ComponentError::Cycle));
}

#[test]
fn structure_edits_inside_an_instance_are_refused() {
    let (mut e, m, r, t) = card();
    let i = e.create_instance(m, Point::new(300.0, 100.0)).unwrap();
    let (ri, ti) = (mirror(&e, i, r), mirror(&e, i, t));
    let before = tree(e.doc());
    let steps = e.undo.len();
    let refused = |e: &mut Editor| {
        assert_eq!(e.undo.len(), steps);
        assert_eq!(tree(e.doc()), before);
        assert_eq!(e.take_refusal().as_deref(), Some(ComponentError::InsideInstance.to_string().as_str()));
    };
    e.select_ids(&[ri], false);
    e.delete_selection();
    refused(&mut e);
    assert_eq!(e.selection(), &[ri], "selection restored");
    e.select_ids(&[ri], false);
    e.duplicate_selection();
    refused(&mut e);
    e.select_ids(&[ri, ti], false);
    assert!(e.group_selection().is_ok());
    refused(&mut e);
    e.select_ids(&[ri], false);
    assert!(e.reorder(crate::ZOrder::Front));
    refused(&mut e);
    let page = e.current_page();
    e.move_node(ri, page, 0);
    refused(&mut e);
    e.move_node(m, i, 0);
    refused(&mut e);
    e.select_ids(&[ri], false);
    assert_eq!(e.create_component(), Err(ComponentError::InsideInstance));
    // Drawing over an instance puts the shape on the page, not into the instance.
    let s = e.add_shape(ShapeKind::Rectangle, Rect::new(260.0, 80.0, 270.0, 90.0)).unwrap();
    assert_eq!(e.doc().get(s).unwrap().parent, Some(page));
    let f = e.add_frame(Rect::new(260.0, 80.0, 270.0, 90.0)).unwrap();
    assert_eq!(e.doc().get(f).unwrap().parent, Some(page));
}

#[test]
fn duplicate_and_paste_remap_links() {
    let (mut e, m, r, _) = card();
    let i = e.create_instance(m, Point::new(300.0, 100.0)).unwrap();
    let ri = mirror(&e, i, r);
    set_fill(&mut e, ri, solid(0.25));
    // Instance alone: links the same main, overrides kept, origins kept.
    e.select_ids(&[i], false);
    e.duplicate_selection();
    let d = e.selection()[0];
    assert_eq!(e.doc().get(d).unwrap().link, Some(ComponentLink::Instance { main: m }));
    let rd = mirror(&e, d, r);
    assert_ne!(rd, ri);
    assert_eq!((e.doc().get(rd).unwrap().fills.clone(), e.doc().get(rd).unwrap().overrides.clone()), (vec![solid(0.25)], vec![OverrideField::Fills]));
    set_fill(&mut e, r, solid(0.5));
    assert_eq!(e.doc().get(mirror(&e, d, r)).unwrap().fills, vec![solid(0.25)]);
    // Main and instance together: the copy links the copied main.
    e.select_ids(&[m, i], false);
    e.duplicate_selection();
    let (m2, i2) = (e.selection()[0], e.selection()[1]);
    assert_eq!(e.doc().get(i2).unwrap().link, Some(ComponentLink::Instance { main: m2 }));
    let r2 = e.doc().get(m2).unwrap().children[0];
    assert_eq!(e.doc().get(e.doc().get(i2).unwrap().children[0]).unwrap().origin, Some(r2));
    // Copy / paste an instance: links the main in this document.
    e.select_ids(&[i], false);
    let clip = e.copy_selection().unwrap();
    let pasted = e.paste(&clip, Vec2::new(0.0, 300.0));
    let p = pasted[0];
    assert_eq!(e.doc().get(p).unwrap().link, Some(ComponentLink::Instance { main: m }));
    set_fill(&mut e, r, solid(0.75));
    assert_eq!(e.doc().get(mirror(&e, p, r)).unwrap().fills, vec![solid(0.25)], "override pasted along");
    // Pasted into another document without its main: a plain frame.
    let mut other = Editor::new(Document::new(2));
    let q = other.paste(&clip, Vec2::ZERO)[0];
    assert!(tree(other.doc()).values().all(|n| n.link.is_none() && n.origin.is_none() && n.overrides.is_empty()));
    assert_eq!(other.doc().get(q).unwrap().children.len(), 2);
}

#[test]
fn copied_fields_include_style_refs_bindings_and_layout() {
    let (mut e, m, r, _) = card();
    let i = e.create_instance(m, Point::new(300.0, 100.0)).unwrap();
    let ri = mirror(&e, i, r);
    // Written straight into the main (as the style, variable and layout commands would),
    // then any edit under the main syncs.
    let style = StyleId(NodeId { session: 1, seq: 900 });
    let var = VariableId(NodeId { session: 1, seq: 901 });
    let col = CollectionId(NodeId { session: 1, seq: 902 });
    {
        let n = e.doc.get_mut(r).unwrap();
        n.style_refs.fill = Some(style);
        n.bindings.insert(BindField::Opacity, var);
        n.item = LayoutItem { size_h: SizeMode::Fill, ..Default::default() };
        let mf = e.doc.get_mut(m).unwrap();
        mf.layout = Some(AutoLayout { gap: 4.0, ..Default::default() });
        mf.var_modes.insert(col, rf_model::ModeId(NodeId { session: 1, seq: 903 }));
    }
    set_fill(&mut e, r, solid(0.5));
    let n = e.doc().get(ri).unwrap();
    assert_eq!(n.style_refs.fill, Some(style));
    assert_eq!(n.bindings.get(&BindField::Opacity), Some(&var));
    assert_eq!(n.item.size_h, SizeMode::Fill);
    let root = e.doc().get(i).unwrap();
    assert_eq!(root.layout.as_ref().map(|l| l.gap), Some(4.0));
    assert_eq!(root.var_modes.len(), 1);
    // A layout set on the instance is an override and survives the main's next change.
    let mut new = root.clone();
    new.layout = Some(AutoLayout { gap: 9.0, ..Default::default() });
    let old = root.clone();
    crate::set_node(&mut e.doc, &new);
    let sel = e.selection.clone();
    e.commit(vec![Op::SetNode { old: Box::new(old), new: Box::new(new) }], sel.clone(), sel);
    assert_eq!(e.doc().get(i).unwrap().overrides, vec![OverrideField::Layout]);
    set_fill(&mut e, r, solid(0.6));
    assert_eq!(e.doc().get(i).unwrap().layout.as_ref().map(|l| l.gap), Some(9.0));
}

#[test]
fn a_property_drag_on_an_instance_undoes_and_redoes_exactly() {
    let (mut e, m, r, _) = card();
    let i = e.create_instance(m, Point::new(300.0, 100.0)).unwrap();
    let ri = mirror(&e, i, r);
    let before = tree(e.doc());
    e.select_ids(&[ri], false);
    e.begin_paint_edit();
    for k in 1..=5 {
        e.set_opacity(1.0 - 0.1 * k as f32);
    }
    e.end_paint_edit();
    let after = tree(e.doc());
    assert_eq!(after[&ri].overrides, vec![OverrideField::Opacity]);
    e.undo();
    assert_eq!(tree(e.doc()), before);
    e.redo();
    assert_eq!(tree(e.doc()), after);
    // The same on the main: every frame reaches the instance; one step.
    let before = tree(e.doc());
    e.select_ids(&[r], false);
    e.begin_paint_edit();
    for k in 1..=5 {
        e.set_fills(vec![solid(0.1 * k as f32)]);
    }
    e.end_paint_edit();
    let after = tree(e.doc());
    assert_eq!(after[&ri].fills, vec![solid(0.5)]);
    e.undo();
    assert_eq!(tree(e.doc()), before);
    e.redo();
    assert_eq!(tree(e.doc()), after);
}

#[test]
fn create_component_wraps_a_selection() {
    let mut e = Editor::new(Document::new(1));
    let a = e.add_shape(ShapeKind::Rectangle, Rect::new(10.0, 10.0, 30.0, 30.0)).unwrap();
    let b = e.add_shape(ShapeKind::Ellipse, Rect::new(40.0, 20.0, 60.0, 50.0)).unwrap();
    e.select_ids(&[a, b], false);
    let c = e.create_component().unwrap();
    let n = e.doc().get(c).unwrap();
    assert_eq!((n.kind, n.link, n.name.as_str()), (NodeKind::Frame, Some(ComponentLink::Main), "Component 1"));
    assert_eq!((n.transform, n.size), (Affine::translate((10.0, 10.0)), Size::new(50.0, 40.0)));
    assert_eq!(n.children, vec![a, b]);
    assert_eq!(rf_scene::world_bounds(e.doc(), a), Some(Rect::new(10.0, 10.0, 30.0, 30.0)), "world positions kept");
    assert_eq!(e.main_components(), vec![c]);
    e.undo();
    assert!(e.doc().get(c).is_none());
    e.clear_selection();
    assert_eq!(e.create_component(), Err(ComponentError::NothingSelected));
}

#[test]
fn sync_of_200_instances_of_a_20_node_main_is_fast() {
    let mut e = Editor::new(Document::new(1));
    let m = e.add_frame(Rect::new(0.0, 0.0, 400.0, 40.0)).unwrap();
    let mut first = None;
    for k in 0..19 {
        let x = 2.0 + 20.0 * f64::from(k);
        let id = e.add_shape(ShapeKind::Rectangle, Rect::new(x, 5.0, x + 15.0, 30.0)).unwrap();
        first.get_or_insert(id);
    }
    e.select_ids(&[m], false);
    e.create_component().unwrap();
    for k in 0..200 {
        e.create_instance(m, Point::new(1000.0 + 500.0 * f64::from(k % 20), 100.0 * f64::from(k / 20))).unwrap();
    }
    let r = first.unwrap();
    let start = std::time::Instant::now();
    set_fill(&mut e, r, solid(0.5));
    let took = start.elapsed();
    let synced = tree(e.doc()).values().filter(|n| n.origin == Some(r) && n.fills == vec![solid(0.5)]).count();
    assert_eq!(synced, 200);
    eprintln!("sync of 200 instances x 20 nodes: {took:?}");
    assert!(took < std::time::Duration::from_secs(1), "{took:?}");
}

/// The visibility and text content of `id`.
fn shown(e: &Editor, id: NodeId) -> (bool, String) {
    let n = e.doc().get(id).unwrap();
    (n.visible, if let NodeProps::Text(t) = &n.props { t.content.clone() } else { String::new() })
}

#[test]
fn boolean_and_text_properties_drive_bound_layers_of_instances() {
    let (mut e, m, r, t) = card();
    let steps = e.undo.len();
    e.add_property(m, PropDef::new("Show box", PropValue::Bool(false)), Some(r)).unwrap();
    assert_eq!(e.undo.len(), steps + 1);
    e.add_property(m, PropDef::new("Label", PropValue::Text(String::new())), Some(t)).unwrap();
    // Defaults come from the layers; names are unique; a text property needs a text layer.
    let defs = e.doc().get(m).unwrap().comp.defs.clone();
    assert_eq!((defs[0].value.clone(), defs[1].value.clone()), (PropValue::Bool(true), PropValue::Text("Hi".into())));
    assert_eq!(e.doc().get(r).unwrap().comp.binds, vec!["Show box".to_string()]);
    assert_eq!(e.add_property(m, PropDef::new("Label", PropValue::Bool(true)), None), Err(ComponentError::BadProperty));
    assert_eq!(e.add_property(m, PropDef::new("X", PropValue::Text(String::new())), Some(r)), Err(ComponentError::BadProperty));
    assert_eq!(e.add_property(r, PropDef::new("Y", PropValue::Bool(true)), None), Err(ComponentError::NotMain));
    let a = e.create_instance(m, Point::new(300.0, 100.0)).unwrap();
    let b = e.create_instance(m, Point::new(300.0, 300.0)).unwrap();
    let (ra, ta) = (mirror(&e, a, r), mirror(&e, a, t));
    let (before, base) = (tree(e.doc()), e.undo.len());
    e.set_property_value(a, "Show box", Some(PropValue::Bool(false))).unwrap();
    e.set_property_value(a, "Label", Some(PropValue::Text("Buy".into()))).unwrap();
    assert_eq!((shown(&e, ra).0, shown(&e, ta).1), (false, "Buy".to_string()));
    assert!(e.doc().get(ra).unwrap().overrides.is_empty(), "values are not field overrides");
    assert_eq!(shown(&e, mirror(&e, b, t)).1, "Hi", "other instances keep the default");
    assert_eq!(e.property_values(a)[1].1, PropValue::Text("Buy".into()));
    assert_eq!(e.property_values(b)[1].1, PropValue::Text("Hi".into()));
    // Values stay when the main changes.
    set_fill(&mut e, r, solid(0.5));
    assert_eq!((shown(&e, ra).0, e.doc().get(ra).unwrap().fills.clone()), (false, vec![solid(0.5)]));
    assert!(e.set_text(t, TextProps::new("Main", 12.0), Size::new(30.0, 12.0)));
    assert_eq!(shown(&e, ta).1, "Buy");
    // Wrong types and unknown names are refused.
    assert_eq!(e.set_property_value(a, "Label", Some(PropValue::Bool(true))), Err(ComponentError::BadProperty));
    assert_eq!(e.set_property_value(a, "Nope", Some(PropValue::Bool(true))), Err(ComponentError::BadProperty));
    assert_eq!(e.set_property_value(r, "Label", None), Err(ComponentError::NotInstance));
    // Reset to the default.
    e.set_property_value(a, "Label", None).unwrap();
    assert_eq!(shown(&e, ta).1, "Main");
    // Rename follows to bindings and values; a new default shows in the main and the
    // instances without a value.
    e.set_property_value(a, "Show box", Some(PropValue::Bool(true))).unwrap();
    let mut d = PropDef::new("Box", PropValue::Bool(false));
    d.description = "Shows the box".into();
    e.edit_property(m, "Show box", d).unwrap();
    assert_eq!(e.doc().get(r).unwrap().comp.binds, vec!["Box".to_string()]);
    assert_eq!(e.doc().get(a).unwrap().comp.values.get("Box"), Some(&PropValue::Bool(true)));
    assert!(!shown(&e, r).0 && !shown(&e, mirror(&e, b, r)).0 && shown(&e, ra).0);
    // Removing it drops bindings and values.
    e.remove_property(m, "Box").unwrap();
    assert!(e.doc().get(r).unwrap().comp.binds.is_empty() && e.doc().get(a).unwrap().comp.values.is_empty());
    assert_eq!(e.doc().get(m).unwrap().comp.defs.len(), 1);
    // Unbind / bind.
    e.bind_property(t, "Label", false).unwrap();
    assert!(e.doc().get(t).unwrap().comp.binds.is_empty());
    e.bind_property(t, "Label", true).unwrap();
    assert_eq!(e.bind_property(ra, "Label", true), Err(ComponentError::BadProperty), "not inside an instance");
    e.set_component_description(m, "A card").unwrap();
    assert_eq!(e.doc().get(m).unwrap().comp.description, "A card");
    assert_eq!(e.undo.len(), base + 11, "one step each");
    while e.undo.len() > base {
        e.undo();
    }
    assert_eq!(tree(e.doc()), before, "every step undoes exactly");
}

/// Card main with a nested instance of Icon A; mains Icon A and Icon B (each holding a
/// rectangle); returns (editor, card, nested, a, b, b's rectangle).
fn icons() -> (Editor, NodeId, NodeId, NodeId, NodeId, NodeId) {
    let (mut e, card_main, _, _) = card();
    let mut icon = |x: f64| {
        let f = e.add_frame(Rect::new(x, 200.0, x + 20.0, 220.0)).unwrap();
        let r = e.add_shape(ShapeKind::Rectangle, Rect::new(x + 2.0, 202.0, x + 8.0, 208.0)).unwrap();
        e.select_ids(&[f], false);
        e.create_component().unwrap();
        (f, r)
    };
    let (a, _) = icon(0.0);
    let (b, rb) = icon(100.0);
    let nested = e.create_instance(a, Point::new(80.0, 25.0)).unwrap();
    assert_eq!(e.doc().get(nested).unwrap().parent, Some(card_main));
    (e, card_main, nested, a, b, rb)
}

#[test]
fn instance_swap_properties_pick_what_a_nested_instance_shows() {
    let (mut e, card_main, nested, a, b, rb) = icons();
    let mut def = PropDef::new("Icon", PropValue::Swap(b));
    def.preferred = vec![a, b];
    e.add_property(card_main, def, Some(nested)).unwrap();
    let d = e.doc().get(card_main).unwrap().comp.defs[0].clone();
    assert_eq!((d.value, d.preferred), (PropValue::Swap(a), vec![a, b]), "default from the nested instance");
    let i = e.create_instance(card_main, Point::new(300.0, 100.0)).unwrap();
    let copy = mirror(&e, i, nested);
    e.set_property_value(i, "Icon", Some(PropValue::Swap(b))).unwrap();
    let c = e.doc().get(copy).unwrap();
    assert_eq!(c.link, Some(ComponentLink::Instance { main: b }));
    let inner = c.children[0];
    assert_eq!(e.doc().get(inner).unwrap().origin, Some(rb), "mirrors B's layers");
    assert!(rf_io_valid(e.doc()));
    // B's edits reach it; A's do not.
    set_fill(&mut e, rb, solid(0.5));
    assert_eq!(e.doc().get(inner).unwrap().fills, vec![solid(0.5)]);
    // Back to the default.
    e.set_property_value(i, "Icon", None).unwrap();
    let c = e.doc().get(copy).unwrap();
    assert_eq!(c.link, Some(ComponentLink::Instance { main: a }));
    assert_eq!(e.doc().get(c.children[0]).unwrap().origin, Some(e.doc().get(nested).unwrap().children[0]));
    // Not a main; would contain itself.
    assert_eq!(e.set_property_value(i, "Icon", Some(PropValue::Swap(nested))), Err(ComponentError::NotMain));
    let z = e.add_frame(Rect::new(0.0, 400.0, 200.0, 500.0)).unwrap();
    e.select_ids(&[z], false);
    e.create_component().unwrap();
    let iz = e.create_instance(card_main, Point::new(100.0, 450.0)).unwrap();
    assert_eq!(e.doc().get(iz).unwrap().parent, Some(z));
    assert_eq!(e.set_property_value(iz, "Icon", Some(PropValue::Swap(z))), Err(ComponentError::Cycle));
    // Detaching a swapped instance keeps the nested one an instance of B.
    e.set_property_value(i, "Icon", Some(PropValue::Swap(b))).unwrap();
    e.detach(&[i]).unwrap();
    let c = e.doc().get(copy).unwrap();
    assert_eq!((c.link, c.origin), (Some(ComponentLink::Instance { main: b }), None));
    assert_eq!(e.doc().get(c.children[0]).unwrap().origin, Some(rb));
    assert!(rf_io_valid(e.doc()));
    // A new default in the main swaps the main's own nested instance.
    e.edit_property(card_main, "Icon", PropDef::new("Icon", PropValue::Swap(b))).unwrap();
    assert_eq!(e.doc().get(nested).unwrap().link, Some(ComponentLink::Instance { main: b }));
}

#[test]
fn exposed_nested_instances_and_variant_properties() {
    let (mut e, card_main, nested, a, _, _) = icons();
    let ra = e.doc().get(a).unwrap().children[0];
    e.add_property(a, PropDef::new("Dot", PropValue::Bool(true)), Some(ra)).unwrap();
    let i = e.create_instance(card_main, Point::new(300.0, 100.0)).unwrap();
    assert!(rf_model::exposed_instances(e.doc(), i).is_empty());
    e.set_exposed(nested, true).unwrap();
    let copy = mirror(&e, i, nested);
    assert_eq!(rf_model::exposed_instances(e.doc(), i), vec![copy]);
    assert_eq!(e.set_exposed(copy, true), Err(ComponentError::NotInstance));
    // Its properties are set on the nested copy.
    e.set_property_value(copy, "Dot", Some(PropValue::Bool(false))).unwrap();
    let dot = e.doc().get(copy).unwrap().children[0];
    assert!(!e.doc().get(dot).unwrap().visible);
    assert!(e.doc().get(mirror(&e, nested, ra)).unwrap().visible, "the main's nested instance keeps the default");
    // Variant properties come from a component set and swap the instance.
    let set = e.add_frame(Rect::new(0.0, 600.0, 300.0, 700.0)).unwrap();
    let mut v = Vec::new();
    for (k, name) in ["Size=Small", "Size=Large"].into_iter().enumerate() {
        let x = 10.0 + 100.0 * k as f64;
        let f = e.add_frame(Rect::new(x, 610.0, x + 50.0, 640.0)).unwrap();
        assert_eq!(e.doc().get(f).unwrap().parent, Some(set));
        e.select_ids(&[f], false);
        e.create_component().unwrap();
        e.doc.get_mut(f).unwrap().name = name.into();
        v.push(f);
    }
    assert_eq!(crate::variant_properties(e.doc(), v[0]), vec![("Size".into(), "Small".into(), vec!["Small".into(), "Large".into()])]);
    let iv = e.create_instance(v[0], Point::new(500.0, 800.0)).unwrap();
    e.set_property_value(iv, "Size", Some(PropValue::Text("Large".into()))).unwrap();
    assert_eq!(e.doc().get(iv).unwrap().link, Some(ComponentLink::Instance { main: v[1] }));
    assert_eq!(e.set_property_value(iv, "Size", Some(PropValue::Text("Huge".into()))), Err(ComponentError::BadProperty));
}

#[test]
fn push_to_main_moves_overrides_into_the_main() {
    let (mut e, m, r, t) = card();
    let a = e.create_instance(m, Point::new(300.0, 100.0)).unwrap();
    let b = e.create_instance(m, Point::new(300.0, 300.0)).unwrap();
    let (ra, ta) = (mirror(&e, a, r), mirror(&e, a, t));
    set_fill(&mut e, ra, solid(0.25));
    let mut p = TextProps::new("Bye", 12.0);
    p.auto_resize = rf_model::TextAutoResize::WidthAndHeight;
    assert!(e.set_text(ta, p, Size::new(25.0, 12.0)));
    let before = tree(e.doc());
    let steps = e.undo.len();
    e.push_to_main(a).unwrap();
    assert_eq!(e.undo.len(), steps + 1);
    assert_eq!(e.doc().get(r).unwrap().fills, vec![solid(0.25)]);
    assert_eq!(shown(&e, t).1, "Bye");
    assert!(e.doc().get(ra).unwrap().overrides.is_empty() && e.doc().get(ta).unwrap().overrides.is_empty());
    assert_eq!(e.doc().get(mirror(&e, b, r)).unwrap().fills, vec![solid(0.25)], "other instances follow");
    // Main edits reach the pushed instance again.
    set_fill(&mut e, r, solid(0.5));
    assert_eq!(e.doc().get(ra).unwrap().fills, vec![solid(0.5)]);
    e.undo();
    e.undo();
    assert_eq!(tree(e.doc()), before);
    assert_eq!(e.push_to_main(ra), Err(ComponentError::NotInstance));
}
