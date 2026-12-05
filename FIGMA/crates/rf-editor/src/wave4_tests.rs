//! Wave 4 preparation: the generic ops, the settle hook (empty stages change nothing), the
//! text measurer, and copy / paste of the new reference fields.

use super::*;
use rf_model::{
    BindField, CollectionId, ComponentLink, DocData, Mode, ModeId, OverrideField, Style, StyleId, StyleValue, VarKind, VarValue,
    Variable, VariableCollection, VariableId,
};

fn red() -> Paint {
    Paint::Solid(Color { r: 1.0, g: 0.0, b: 0.0, a: 1.0 })
}

fn rect(doc: &mut Document, parent: NodeId, x: f64) -> NodeId {
    let mut n = NewNode::new(NodeKind::RoundedRectangle, "Rectangle 1", Size::new(20.0, 10.0));
    n.transform = Affine::translate((x, 0.0));
    let i = doc.children(parent).len();
    doc.insert(parent, i, n).unwrap()
}

fn frame(doc: &mut Document, parent: NodeId, x: f64) -> NodeId {
    let mut n = NewNode::new(NodeKind::Frame, "Frame 1", Size::new(100.0, 100.0));
    n.transform = Affine::translate((x, 0.0));
    let i = doc.children(parent).len();
    doc.insert(parent, i, n).unwrap()
}

/// A paint style "Red" and a collection "Theme" (modes Light, Dark) with a colour and a
/// number variable.
fn with_data(doc: &mut Document) -> (StyleId, CollectionId, [ModeId; 2], VariableId, VariableId) {
    let s = StyleId(doc.alloc_id());
    let c = CollectionId(doc.alloc_id());
    let modes = [ModeId(doc.alloc_id()), ModeId(doc.alloc_id())];
    let (fg, gap) = (VariableId(doc.alloc_id()), VariableId(doc.alloc_id()));
    let black = Color { r: 0.0, g: 0.0, b: 0.0, a: 1.0 };
    doc.data_mut().styles.insert(s, Style { id: s, name: "Red".into(), value: StyleValue::Paint(vec![red()]), bindings: Default::default() });
    doc.data_mut().variables.push(VariableCollection {
        id: c,
        name: "Theme".into(),
        modes: vec![Mode { id: modes[0], name: "Light".into() }, Mode { id: modes[1], name: "Dark".into() }],
        variables: vec![
            Variable { id: fg, name: "fg".into(), kind: VarKind::Color, values: modes.iter().map(|m| (*m, VarValue::Color(black))).collect(), aliases: Default::default(), scopes: Vec::new() },
            Variable { id: gap, name: "gap".into(), kind: VarKind::Number, values: modes.iter().map(|m| (*m, VarValue::Number(8.0))).collect(), aliases: Default::default(), scopes: Vec::new() },
        ],
    });
    (s, c, modes, fg, gap)
}

// ---- generic ops ----

#[test]
fn set_node_undoes_and_redoes_every_field_but_keeps_the_tree() {
    let mut d = Document::new(1);
    let page = d.first_page();
    let f = frame(&mut d, page, 0.0);
    let child = rect(&mut d, f, 5.0);
    let (s, c, modes, fg, _) = with_data(&mut d);
    let mut e = Editor::new(d);
    let before = e.doc().clone();
    let old = e.doc().get(f).unwrap().clone();
    let mut new = old.clone();
    new.name = "Card".into();
    new.fills = vec![red()];
    new.style_refs.fill = Some(s);
    new.link = Some(ComponentLink::Main);
    new.bindings.insert(BindField::Fill(0), fg);
    new.var_modes.insert(c, modes[1]);
    new.overrides = vec![OverrideField::Fills];
    // Tree fields in the op are ignored: the node keeps its own.
    new.children.clear();
    new.parent = None;
    let op = Op::SetNode { old: Box::new(old), new: Box::new(new.clone()) };
    op.apply(&mut e.doc);
    e.commit(vec![op], Vec::new(), Vec::new());
    let after = e.doc().clone();
    let n = after.get(f).unwrap();
    assert_eq!((n.name.as_str(), n.link, n.style_refs.fill), ("Card", Some(ComponentLink::Main), Some(s)));
    assert_eq!((n.parent, n.children.as_slice()), (Some(page), &[child][..]));
    assert!(e.undo());
    assert_eq!(*e.doc(), before);
    assert!(e.redo());
    assert_eq!(*e.doc(), after);
}

#[test]
fn set_doc_data_undoes_and_redoes() {
    let mut e = Editor::new(Document::new(1));
    let before = e.doc().clone();
    let mut d = e.doc().clone();
    with_data(&mut d);
    let new = d.data().clone();
    let old = std::mem::replace(e.doc.data_mut(), new.clone());
    e.commit(vec![Op::SetDocData { old: Box::new(old), new: Box::new(new.clone()) }], Vec::new(), Vec::new());
    assert_eq!(*e.doc().data(), new);
    assert!(e.undo());
    assert_eq!(*e.doc(), before);
    assert!(e.doc().data().is_empty());
    assert!(e.redo());
    assert_eq!(*e.doc().data(), new);
}

#[test]
fn generic_ops_fold_into_a_property_session_and_vanish_when_unchanged() {
    let mut d = Document::new(1);
    let page = d.first_page();
    let r = rect(&mut d, page, 0.0);
    let mut e = Editor::new(d);
    let orig = e.doc().get(r).unwrap().clone();
    e.begin_paint_edit();
    for name in ["a", "b", "Rectangle 1"] {
        let old = e.doc().get(r).unwrap().clone();
        let new = Node { name: name.into(), ..old.clone() };
        set_node(&mut e.doc, &new);
        e.commit_property(vec![Op::SetNode { old: Box::new(old), new: Box::new(new) }]);
    }
    assert_eq!(e.undo.len(), 1, "one step for the session");
    assert_eq!(e.undo[0].ops.len(), 1, "later values absorbed");
    e.end_paint_edit();
    assert!(!e.can_undo(), "a session ending where it started leaves no step");
    assert_eq!(*e.doc().get(r).unwrap(), orig);
}

// ---- settle ----

/// Op counts of every undo step.
fn step_sizes(e: &Editor) -> Vec<usize> {
    e.undo.iter().map(|s| s.ops.len()).collect()
}

fn has_generic_ops(e: &Editor) -> bool {
    e.undo.iter().flat_map(|s| &s.ops).any(|op| matches!(op, Op::SetNode { .. } | Op::SetDocData { .. }))
}

#[test]
fn empty_settle_stages_add_nothing_to_existing_edits() {
    let mut e = Editor::new(Document::new(1));
    let f = e.add_frame(Rect::new(0.0, 0.0, 400.0, 300.0)).unwrap();
    let r = e.add_shape(ShapeKind::Rectangle, Rect::new(10.0, 10.0, 60.0, 50.0)).unwrap();
    e.add_text(Point::new(20.0, 200.0), TextProps::new("hello", 20.0), Size::new(50.0, 24.0)).unwrap();
    e.select_ids(&[r], false);
    e.begin_move();
    e.update_drag(Vec2::new(15.0, 5.0));
    e.end_drag();
    e.set_fill(Color { r: 1.0, g: 0.0, b: 0.0, a: 1.0 });
    e.begin_paint_edit();
    e.set_opacity(0.5);
    e.set_opacity(0.4);
    e.end_paint_edit();
    e.duplicate_selection();
    let clip = e.copy_selection().unwrap();
    e.paste(&clip, Vec2::new(30.0, 30.0));
    // A frame resize (its children keep left / top constraints: unchanged).
    e.select_ids(&[f], false);
    e.begin_resize(Handle::BottomRight);
    e.update_drag(Vec2::new(50.0, 40.0));
    e.end_drag();
    // One op per command, as before the settle hook.
    assert_eq!(step_sizes(&e), [1; 9]);
    assert!(!has_generic_ops(&e));
    let done = e.doc().clone();
    // Settling again finds nothing to do.
    let steps: Vec<Vec<Op>> = e.undo.iter().map(|s| s.ops.iter().map(clone_op).collect()).collect();
    for ops in steps {
        let n = ops.len();
        assert_eq!(e.settled(ops).len(), n);
    }
    assert_eq!(*e.doc(), done);
    while e.undo() {}
    assert!(!e.is_dirty());
    while e.redo() {}
    assert_eq!(*e.doc(), done);
}

/// The ops the commands above make, copied (Op is not Clone).
fn clone_op(op: &Op) -> Op {
    match op {
        Op::SetGeometry { node, old, new } => Op::SetGeometry { node: *node, old: *old, new: *new },
        Op::SetPaint { node, old, new } => Op::SetPaint { node: *node, old: old.clone(), new: new.clone() },
        Op::SetLayer { node, old, new } => Op::SetLayer { node: *node, old: *old, new: *new },
        Op::Insert { nodes, index } => Op::Insert { nodes: nodes.clone(), index: *index },
        other => panic!("not used here: {:?}", std::mem::discriminant(other)),
    }
}

// ---- text measurer ----

#[test]
fn the_text_measurer_is_installed_used_and_kept_across_documents() {
    let mut e = Editor::new(Document::new(1));
    let p = TextProps::new("abc", 10.0);
    assert_eq!(e.measure_text(&p, None), None, "none installed");
    let calls = Arc::new(std::sync::atomic::AtomicUsize::new(0));
    let seen = calls.clone();
    e.set_text_measure(Arc::new(move |p: &TextProps, wrap: Option<f64>| {
        seen.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        let natural = p.content.chars().count() as f64 * p.font_size;
        Size::new(wrap.unwrap_or(natural), p.font_size * 1.5)
    }));
    assert_eq!(e.measure_text(&p, None), Some(Size::new(30.0, 15.0)));
    assert_eq!(e.measure_text(&p, Some(12.0)), Some(Size::new(12.0, 15.0)));
    assert!(e.text_measure.as_ref().is_some_and(|m| m(&p, None) == Size::new(30.0, 15.0)), "what the settle stages get");
    e.replace_document(Document::new(2));
    assert_eq!(e.measure_text(&p, Some(1.0)), Some(Size::new(1.0, 15.0)), "kept by replace_document");
    assert_eq!(calls.load(std::sync::atomic::Ordering::Relaxed), 4);
}

// ---- copy, duplicate, paste ----

/// A document with style, variables, a main component frame `main` holding `inner`, an
/// instance `inst` of it holding `copy` (origin `inner`), and a plain rectangle using them.
struct Fixture {
    doc: Document,
    style: StyleId,
    col: CollectionId,
    modes: [ModeId; 2],
    fg: VariableId,
    main: NodeId,
    inner: NodeId,
    inst: NodeId,
    copy: NodeId,
    plain: NodeId,
}

fn fixture() -> Fixture {
    let mut doc = Document::new(1);
    let page = doc.first_page();
    let main = frame(&mut doc, page, 0.0);
    let inner = rect(&mut doc, main, 5.0);
    let inst = frame(&mut doc, page, 200.0);
    let copy = rect(&mut doc, inst, 5.0);
    let plain = rect(&mut doc, page, 400.0);
    let (style, col, modes, fg, _) = with_data(&mut doc);
    doc.get_mut(main).unwrap().link = Some(ComponentLink::Main);
    let n = doc.get_mut(inst).unwrap();
    n.link = Some(ComponentLink::Instance { main });
    n.overrides = vec![OverrideField::Size];
    let n = doc.get_mut(copy).unwrap();
    n.origin = Some(inner);
    n.overrides = vec![OverrideField::Fills];
    let n = doc.get_mut(plain).unwrap();
    n.style_refs.fill = Some(style);
    n.bindings.insert(BindField::Stroke(0), fg);
    n.var_modes.insert(col, modes[1]);
    Fixture { doc, style, col, modes, fg, main, inner, inst, copy, plain }
}

fn pasted_node(e: &Editor, ids: &[NodeId], i: usize) -> Node {
    e.doc().get(ids[i]).unwrap().clone()
}

#[test]
fn copy_carries_only_the_styles_and_collections_used() {
    let fx = fixture();
    let mut e = Editor::new(fx.doc);
    e.select_ids(&[fx.inst], false);
    let clip = e.copy_selection().unwrap();
    assert!(clip.data().is_empty(), "an instance uses no style or variable");
    e.select_ids(&[fx.plain], false);
    let clip = e.copy_selection().unwrap();
    assert_eq!(clip.data().styles.keys().copied().collect::<Vec<_>>(), [fx.style]);
    assert_eq!(clip.data().variables.iter().map(|c| c.id).collect::<Vec<_>>(), [fx.col], "once, for a binding and a mode");
}

#[test]
fn paste_in_the_same_document_keeps_every_reference() {
    let fx = fixture();
    let mut e = Editor::new(fx.doc);
    e.select_ids(&[fx.inst, fx.plain], false);
    let clip = e.copy_selection().unwrap();
    let data = e.doc().data().clone();
    let pasted = e.paste(&clip, Vec2::new(0.0, 300.0));
    assert_eq!(pasted.len(), 2);
    assert_eq!(*e.doc().data(), data, "nothing imported");
    assert!(!has_generic_ops(&e));
    let inst = pasted_node(&e, &pasted, 0);
    assert_eq!((inst.link, inst.overrides.as_slice()), (Some(ComponentLink::Instance { main: fx.main }), &[OverrideField::Size][..]));
    let inner = e.doc().get(inst.children[0]).unwrap();
    assert_eq!((inner.origin, inner.overrides.as_slice()), (Some(fx.inner), &[OverrideField::Fills][..]));
    let plain = pasted_node(&e, &pasted, 1);
    assert_eq!(plain.style_refs.fill, Some(fx.style));
    assert_eq!(plain.bindings.get(&BindField::Stroke(0)), Some(&fx.fg));
    assert_eq!(plain.var_modes.get(&fx.col), Some(&fx.modes[1]));
}

#[test]
fn a_main_copied_with_its_instance_is_linked_to_the_copy() {
    let fx = fixture();
    let mut e = Editor::new(fx.doc);
    e.select_ids(&[fx.main, fx.inst], false);
    let clip = e.copy_selection().unwrap();
    let pasted = e.paste(&clip, Vec2::new(0.0, 300.0));
    let (main, inst) = (pasted_node(&e, &pasted, 0), pasted_node(&e, &pasted, 1));
    assert_eq!(main.link, Some(ComponentLink::Main));
    assert_eq!(inst.link, Some(ComponentLink::Instance { main: main.id }));
    assert_eq!(e.doc().get(inst.children[0]).unwrap().origin, Some(main.children[0]));
    // Duplicating keeps every field too; links inside the copied subtree follow it.
    e.select_ids(&[fx.inst], false);
    e.duplicate_selection();
    let dup = e.doc().get(e.selection()[0]).unwrap().clone();
    assert_eq!((dup.link, dup.overrides.as_slice()), (Some(ComponentLink::Instance { main: fx.main }), &[OverrideField::Size][..]));
    assert_eq!(e.doc().get(dup.children[0]).unwrap().origin, Some(fx.inner));
}

#[test]
fn paste_into_another_document_imports_styles_and_variables_and_detaches_instances() {
    let fx = fixture();
    let mut src = Editor::new(fx.doc);
    src.select_ids(&[fx.inst, fx.plain], false);
    let clip = src.copy_selection().unwrap();
    let mut d = Document::new(1);
    // The target already has an unrelated style under the same id: not reused.
    let page = d.first_page();
    let _ = (frame(&mut d, page, 0.0), rect(&mut d, page, 0.0), rect(&mut d, page, 0.0));
    let taken = StyleId(fx.style.0);
    d.data_mut().styles.insert(taken, Style { id: taken, name: "Other".into(), value: StyleValue::Effect(Vec::new()), bindings: Default::default() });
    let mut e = Editor::new(d);
    let before = e.doc().clone();
    let pasted = e.paste(&clip, Vec2::ZERO);
    assert_eq!(pasted.len(), 2);
    let inst = pasted_node(&e, &pasted, 0);
    assert_eq!((inst.link, inst.overrides.len()), (None, 0), "no main here: a plain frame");
    let inner = e.doc().get(inst.children[0]).unwrap();
    assert_eq!((inner.origin, inner.overrides.len()), (None, 0));
    let plain = pasted_node(&e, &pasted, 1);
    let data = e.doc().data();
    let sid = plain.style_refs.fill.unwrap();
    assert_ne!(sid, fx.style, "a fresh id");
    assert_eq!(data.style(sid).map(|s| s.name.as_str()), Some("Red"));
    assert_eq!(data.styles.len(), 2);
    let (col, var) = data.variable(*plain.bindings.get(&BindField::Stroke(0)).unwrap()).unwrap();
    assert_eq!((col.name.as_str(), var.name.as_str()), ("Theme", "fg"));
    assert_ne!(col.id, fx.col);
    assert_eq!(plain.var_modes.get(&col.id), Some(&col.modes[1].id), "the same mode, renamed");
    assert!(col.variables.iter().all(|v| v.values.keys().all(|m| col.has_mode(*m))));
    assert!(rf_io::document_to_string(e.doc()).is_ok(), "valid");
    assert!(e.undo());
    assert_eq!(*e.doc().data(), *before.data(), "undo removes the imported styles and variables");
    assert!(e.redo());
    assert_eq!(e.doc().data().styles.len(), 2);
}

#[test]
fn paste_through_the_clipboard_text_keeps_the_references() {
    let fx = fixture();
    let mut e = Editor::new(fx.doc);
    e.select_ids(&[fx.inst, fx.plain], false);
    let text = rf_io::clipboard_to_string(&e.copy_selection().unwrap()).unwrap();
    let clip = rf_io::clipboard_from_str(&text).unwrap().unwrap();
    let pasted = e.paste(&clip, Vec2::new(0.0, 300.0));
    let (inst, plain) = (pasted_node(&e, &pasted, 0), pasted_node(&e, &pasted, 1));
    assert_eq!(inst.link, Some(ComponentLink::Instance { main: fx.main }));
    assert_eq!(plain.style_refs.fill, Some(fx.style));
    assert_eq!(plain.bindings.get(&BindField::Stroke(0)), Some(&fx.fg));
    assert!(!has_generic_ops(&e), "nothing imported");
}

#[test]
fn an_instance_pasted_into_its_own_main_is_detached() {
    let fx = fixture();
    let mut e = Editor::new(fx.doc);
    e.select_ids(&[fx.inst], false);
    let clip = e.copy_selection().unwrap();
    // Over the main component (an artboard): pasted inside it.
    let pasted = e.paste(&clip, Vec2::new(-200.0, 0.0));
    let n = pasted_node(&e, &pasted, 0);
    assert_eq!(n.parent, Some(fx.main));
    assert_eq!(n.link, None);
    assert!(rf_io::document_to_string(e.doc()).is_ok());
}

#[test]
fn restoring_a_version_brings_back_its_styles_and_variables() {
    let fx = fixture();
    let snap = fx.doc.clone();
    let mut e = Editor::new(fx.doc);
    *e.doc.data_mut() = DocData::default();
    // The version's instance links its main among the restored pages.
    assert!(e.restore_snapshot(&snap));
    assert_eq!(*e.doc().data(), *snap.data());
    let page = e.doc().first_page();
    let kids = e.doc().children(page).to_vec();
    let (main, inst) = (e.doc().get(kids[0]).unwrap(), e.doc().get(kids[1]).unwrap());
    assert_eq!(inst.link, Some(ComponentLink::Instance { main: main.id }));
    assert!(e.undo());
    assert!(e.doc().data().is_empty());
}

#[test]
fn reference_fields_survive_copy_of_a_page() {
    let fx = fixture();
    let mut e = Editor::new(fx.doc);
    let page = e.doc().first_page();
    assert!(e.duplicate_page(page).is_some());
    let copy = e.current_page();
    assert_ne!(copy, page);
    let kids = e.doc().children(copy).to_vec();
    let (main, inst) = (e.doc().get(kids[0]).unwrap(), e.doc().get(kids[1]).unwrap());
    assert_eq!(inst.link, Some(ComponentLink::Instance { main: main.id }), "links follow the copied page");
    let _ = (fx.copy, fx.inst);
}
