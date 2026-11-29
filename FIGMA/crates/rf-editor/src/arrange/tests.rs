use super::*;
use crate::{Handle, ResizeOpts};
use kurbo::Size;
use rf_model::{Color, Node, Paint, Stroke, TextProps};
use std::f64::consts::FRAC_PI_6;

fn grey() -> Paint {
    Paint::Solid(Color { r: 0.5, g: 0.5, b: 0.5, a: 1.0 })
}

fn add(doc: &mut Document, parent: NodeId, kind: NodeKind, name: &str, t: Affine, w: f64, h: f64) -> NodeId {
    let mut n = NewNode::new(kind, name, Size::new(w, h));
    n.transform = t;
    if kind != NodeKind::Group {
        n.fills.push(grey());
    }
    let i = doc.children(parent).len();
    doc.insert(parent, i, n).unwrap()
}

fn close(a: f64, b: f64) -> bool {
    (a - b).abs() < 1e-6
}

fn rect_close(a: Rect, b: Rect) -> bool {
    close(a.x0, b.x0) && close(a.y0, b.y0) && close(a.x1, b.x1) && close(a.y1, b.y1)
}

fn affine_close(a: Affine, b: Affine) -> bool {
    a.as_coeffs().iter().zip(b.as_coeffs()).all(|(x, y)| close(*x, y))
}

fn snapshot(d: &Document) -> Vec<Node> {
    let mut out = Vec::new();
    let mut st = vec![d.first_page()];
    while let Some(id) = st.pop() {
        let n = d.get(id).unwrap();
        out.push(n.clone());
        st.extend(n.children.iter().rev());
    }
    out
}

fn wb(e: &Editor, id: NodeId) -> Rect {
    node_bounds(e.doc(), id).unwrap()
}

/// Exactly one undo step since `depth`, and undoing it restores `before`.
fn one_step(e: &mut Editor, depth: usize, before: &[Node]) {
    assert_eq!(e.undo.len(), depth + 1, "one undo step");
    let after = snapshot(e.doc());
    assert!(e.undo());
    assert_eq!(snapshot(e.doc()), before, "undo restores");
    assert!(e.redo());
    assert_eq!(snapshot(e.doc()), after, "redo re-applies");
}

/// Artboard A (0,0 400x300) holding a frame F rotated 30° at (200,50) with children p, q;
/// a loose rect r at the root; a rotated ellipse s inside A.
fn scene() -> (Editor, [NodeId; 6]) {
    let mut d = Document::new(1);
    let root = d.first_page();
    let a = add(&mut d, root, NodeKind::Frame, "A", Affine::IDENTITY, 400.0, 300.0);
    let f = add(&mut d, a, NodeKind::Frame, "F", Affine::translate((200.0, 50.0)) * Affine::rotate(FRAC_PI_6), 120.0, 80.0);
    let p = add(&mut d, f, NodeKind::RoundedRectangle, "Rectangle 1", Affine::translate((10.0, 10.0)), 30.0, 20.0);
    let q = add(&mut d, f, NodeKind::RoundedRectangle, "Rectangle 2", Affine::translate((60.0, 40.0)) * Affine::rotate(0.4), 20.0, 30.0);
    let r = add(&mut d, root, NodeKind::RoundedRectangle, "r", Affine::translate((500.0, 400.0)), 40.0, 10.0);
    let s = add(&mut d, a, NodeKind::Ellipse, "Ellipse 1", Affine::translate((40.0, 200.0)) * Affine::rotate(-0.3), 50.0, 25.0);
    (Editor::new(d), [a, f, p, q, r, s])
}

#[test]
fn align_every_mode_on_rotated_and_nested_nodes() {
    use AlignMode::*;
    for mode in [Left, HCenter, Right, Top, VMiddle, Bottom] {
        let (mut e, [_, _, p, q, r, s]) = scene();
        let ids = [p, q, r, s];
        e.select_ids(&ids, false);
        let union = e.selection_bounds().unwrap();
        let sizes: Vec<Size> = ids.iter().map(|id| wb(&e, *id).size()).collect();
        let before = snapshot(e.doc());
        assert!(e.can_align());
        assert!(e.align(mode));
        for id in ids {
            let b = wb(&e, id);
            let ok = match mode {
                Left => close(b.x0, union.x0),
                HCenter => close(b.center().x, union.center().x),
                Right => close(b.x1, union.x1),
                Top => close(b.y0, union.y0),
                VMiddle => close(b.center().y, union.center().y),
                Bottom => close(b.y1, union.y1),
            };
            assert!(ok, "{mode:?} {id:?}: {b:?} vs {union:?}");
        }
        for (id, size) in ids.iter().zip(sizes) {
            let now = wb(&e, *id).size();
            assert!(close(now.width, size.width) && close(now.height, size.height), "only moved");
        }
        one_step(&mut e, 0, &before);
    }
}

#[test]
fn one_node_aligns_to_its_parent_and_root_nodes_cannot() {
    let (mut e, [a, f, p, _, r, s]) = scene();
    e.select_ids(&[s], false);
    assert!(e.align(AlignMode::Right));
    assert!(close(wb(&e, s).x1, wb(&e, a).x1));
    assert!(e.align(AlignMode::Bottom));
    assert!(close(wb(&e, s).y1, wb(&e, a).y1));
    // Inside the rotated frame: its world bounds.
    e.select_ids(&[p], false);
    assert!(e.align(AlignMode::Top));
    assert!(close(wb(&e, p).y0, wb(&e, f).y0));
    e.select_ids(&[r], false);
    assert!(!e.can_align() && !e.align(AlignMode::Left), "a root-level node has no container");
    assert!(!e.can_distribute());
}

#[test]
fn align_moves_an_ancestor_but_not_its_selected_descendant() {
    let (mut e, [_, f, p, _, r, _]) = scene();
    let p_local = e.doc().get(p).unwrap().transform;
    e.select_ids(&[f, p, r], false);
    assert!(e.align(AlignMode::Left));
    assert_eq!(e.doc().get(p).unwrap().transform, p_local, "moved with its parent only");
    assert!(close(wb(&e, f).x0, wb(&e, r).x0));
}

#[test]
fn distribute_spaces_evenly_both_axes() {
    for axis in [Axis::Horizontal, Axis::Vertical] {
        let (mut e, [_, _, p, q, r, s]) = scene();
        e.select_ids(&[p, q, r, s], false);
        let union = e.selection_bounds().unwrap();
        let before = snapshot(e.doc());
        assert!(e.can_distribute() && e.distribute(axis));
        let span = |b: Rect| if axis == Axis::Horizontal { (b.x0, b.x1) } else { (b.y0, b.y1) };
        let mut boxes: Vec<(f64, f64)> = [p, q, r, s].iter().map(|id| span(wb(&e, *id))).collect();
        boxes.sort_by(|a, b| (a.0 + a.1).total_cmp(&(b.0 + b.1)));
        let gaps: Vec<f64> = boxes.windows(2).map(|w| w[1].0 - w[0].1).collect();
        assert!(gaps.iter().all(|g| close(*g, gaps[0])), "{axis:?}: {gaps:?}");
        assert!(close(boxes[0].0, span(union).0) && close(boxes[3].1, span(union).1), "outer edges kept");
        one_step(&mut e, 0, &before);
    }
    let (mut e, [_, _, p, q, ..]) = scene();
    e.select_ids(&[p, q], false);
    assert!(!e.can_distribute() && !e.distribute(Axis::Horizontal), "needs three");
}

/// A text node and a group holding a rectangle and a text, in an artboard.
fn with_text() -> (Editor, [NodeId; 4]) {
    let (mut e, [a, ..]) = scene();
    let mut d = e.doc().clone();
    let mut t = NewNode::new(NodeKind::Text, "Text 1", Size::new(80.0, 20.0));
    t.transform = Affine::translate((20.0, 20.0));
    t.props = NodeProps::Text(TextProps::new("Hello", 16.0));
    let t = d.insert(a, d.children(a).len(), t.clone()).unwrap();
    let g = add(&mut d, a, NodeKind::Group, "Group 1", Affine::translate((150.0, 150.0)), 0.0, 0.0);
    let gr = add(&mut d, g, NodeKind::RoundedRectangle, "gr", Affine::rotate(0.2), 40.0, 20.0);
    let mut gt = NewNode::new(NodeKind::Text, "gt", Size::new(50.0, 18.0));
    gt.transform = Affine::translate((50.0, 30.0));
    gt.props = NodeProps::Text(TextProps::new("In group", 12.0));
    let gt = d.insert(g, 1, gt).unwrap();
    e.replace_document(d);
    (e, [t, g, gr, gt])
}

#[test]
fn flip_twice_is_identity_and_text_is_never_mirrored() {
    for axis in [Axis::Horizontal, Axis::Vertical] {
        let (mut e, [t, g, gr, gt]) = with_text();
        e.select_ids(&[t, g], false);
        let before = snapshot(e.doc());
        let world = |e: &Editor, id| world_transform(e.doc(), id).unwrap();
        let (t0, gt0, gr0) = (world(&e, t), world(&e, gt), world(&e, gr));
        let c = e.selection_bounds().unwrap().center();
        let tc = wb(&e, t).center();
        assert!(e.flip(axis));
        // Text: same linear part (not mirrored), centre mirrored about the selection centre.
        for (id, w0) in [(t, t0), (gt, gt0)] {
            let w = world(&e, id);
            assert!(w.determinant() > 0.0, "{axis:?}: text mirrored");
            let (a, b) = (w.as_coeffs(), w0.as_coeffs());
            assert!((0..4).all(|i| close(a[i], b[i])), "text linear part changed");
        }
        let tc2 = wb(&e, t).center();
        match axis {
            Axis::Horizontal => assert!(close(tc2.x, 2.0 * c.x - tc.x) && close(tc2.y, tc.y)),
            Axis::Vertical => assert!(close(tc2.y, 2.0 * c.y - tc.y) && close(tc2.x, tc.x)),
        }
        // The group's rectangle is mirrored.
        assert!(world(&e, gr).determinant() < 0.0 && !affine_close(world(&e, gr), gr0));
        one_step(&mut e, 0, &before);
        assert!(e.flip(axis));
        for (a, b) in snapshot(e.doc()).iter().zip(&before) {
            assert!(affine_close(a.transform, b.transform), "{axis:?}: twice = identity for {}", a.name);
        }
    }
}

#[test]
fn group_then_ungroup_keeps_world_transforms() {
    let (mut e, [_, f, p, q, _, s]) = scene();
    let world = |e: &Editor, id| world_transform(e.doc(), id).unwrap();
    let (p0, q0) = (world(&e, p), world(&e, q));
    e.select_ids(&[q, p], false);
    let before = snapshot(e.doc());
    let g = e.group_selection().unwrap();
    assert_eq!(e.selection(), &[g]);
    let gn = e.doc().get(g).unwrap();
    assert_eq!((gn.kind, gn.parent, gn.children.clone()), (NodeKind::Group, Some(f), vec![p, q]), "back-to-front order kept");
    assert_eq!(gn.name, "Group 1");
    assert_eq!(e.doc().children(f), &[g]);
    assert!(affine_close(world(&e, p), p0) && affine_close(world(&e, q), q0));
    assert!(rect_close(wb(&e, g), wb(&e, p).union(wb(&e, q))), "group bounds = children");
    one_step(&mut e, 0, &before);
    assert!(e.ungroup_selection());
    assert!(e.doc().get(g).is_none());
    assert_eq!(e.doc().children(f), &[p, q]);
    assert_eq!(e.selection(), &[p, q]);
    assert!(affine_close(world(&e, p), p0) && affine_close(world(&e, q), q0));
    assert_eq!(e.undo.len(), 2);
    assert!(e.undo());
    assert_eq!(e.doc().children(f), &[g]);
    // Refusals change nothing.
    e.select_ids(&[s, p], false);
    let snap = snapshot(e.doc());
    assert_eq!(e.group_selection(), Err(GroupError::DifferentParents));
    e.clear_selection();
    assert_eq!(e.group_selection(), Err(GroupError::NothingSelected));
    e.select_ids(&[e.doc().children(e.doc().first_page())[0]], false);
    assert_eq!(e.group_selection(), Err(GroupError::Artboards));
    e.select_ids(&[s], false);
    assert!(!e.ungroup_selection(), "not a group");
    assert_eq!(snapshot(e.doc()), snap);
}

#[test]
fn group_lands_at_the_front_most_selected_position() {
    let (mut e, [a, f, _, _, _, s]) = scene();
    // A's children: [f, s]; group them: the group sits where s (front-most) was.
    e.select_ids(&[s, f], false);
    let g = e.group_selection().unwrap();
    assert_eq!(e.doc().children(a), &[g]);
    assert_eq!(e.doc().children(g), &[f, s]);
}

#[test]
fn z_order_moves_within_the_parent() {
    let mut d = Document::new(1);
    let root = d.first_page();
    let ids: Vec<NodeId> = (0..5).map(|i| add(&mut d, root, NodeKind::Ellipse, &format!("n{i}"), Affine::IDENTITY, 5.0, 5.0)).collect();
    let mut e = Editor::new(d);
    let order = |e: &Editor| e.doc().children(root).iter().map(|id| ids.iter().position(|x| x == id).unwrap()).collect::<Vec<_>>();
    e.select_ids(&[ids[1], ids[2]], false);
    let before = snapshot(e.doc());
    assert!(e.reorder(ZOrder::Forward));
    assert_eq!(order(&e), [0, 3, 1, 2, 4]);
    one_step(&mut e, 0, &before);
    assert!(e.reorder(ZOrder::Front));
    assert_eq!(order(&e), [0, 3, 4, 1, 2]);
    assert!(!e.reorder(ZOrder::Front), "already in front: no step");
    assert!(e.reorder(ZOrder::Backward));
    assert_eq!(order(&e), [0, 3, 1, 2, 4]);
    assert!(e.reorder(ZOrder::Back));
    assert_eq!(order(&e), [1, 2, 0, 3, 4]);
    assert!(!e.reorder(ZOrder::Backward));
    assert_eq!(e.undo.len(), 4);
    assert_eq!(e.selection(), &[ids[1], ids[2]], "selection kept");
}

fn via_json(clip: &Document) -> Document {
    let text = rf_io::clipboard_to_string(clip).unwrap();
    assert!(text.starts_with(r#"{"format":"rf-clipboard","version":1,"nodes":["#), "{}", &text[..60.min(text.len())]);
    rf_io::clipboard_from_str(&text).unwrap().unwrap()
}

#[test]
fn copy_paste_round_trip_keeps_everything_but_ids_and_numbers_names() {
    let (mut e, [t, g, gr, gt]) = with_text();
    {
        // Give the rectangle a stroke and radius to carry over.
        let n = e.doc.get_mut(gr).unwrap();
        n.strokes.push(Stroke { paint: grey(), width: 3.0, ..Default::default() });
        n.props = NodeProps::RoundedRect { radii: [1.0, 2.0, 3.0, 4.0] };
    }
    e.select_ids(&[g, t, gt], false); // gt is inside g: copied once, with g
    let clip = via_json(&e.copy_selection().unwrap());
    assert_eq!(clip.children(clip.first_page()).len(), 2);
    let old_ids: Vec<NodeId> = snapshot(e.doc()).iter().map(|n| n.id).collect();
    let before = snapshot(e.doc());
    let pasted = e.paste(&clip, Vec2::new(10.0, 10.0));
    assert_eq!(pasted.len(), 2);
    assert_eq!(e.selection(), pasted.as_slice());
    // Document order: t (index 1 in A) before g (index 2).
    let (pt, pg) = (pasted[0], pasted[1]);
    assert_eq!(e.doc().get(pt).unwrap().name, "Text 2", "numbered names continue");
    assert_eq!(e.doc().get(pg).unwrap().name, "Group 2");
    for (orig, copy) in [(t, pt), (g, pg)] {
        let (o, c) = (subtree(e.doc(), orig), subtree(e.doc(), copy));
        assert_eq!(o.len(), c.len());
        for (o, c) in o.iter().zip(&c) {
            assert!(!old_ids.contains(&c.id), "fresh id");
            assert_eq!((o.kind, &o.props, &o.fills, &o.strokes, o.size, o.visible, o.locked), (c.kind, &c.props, &c.fills, &c.strokes, c.size, c.visible, c.locked));
            assert_eq!(o.children.len(), c.children.len());
            let (ob, cb) = (wb(&e, o.id), wb(&e, c.id));
            assert!(rect_close(ob + Vec2::new(10.0, 10.0), cb), "{}: {ob:?} -> {cb:?}", o.name);
        }
    }
    // Landed in the artboard under them, on top.
    let a = e.doc().get(t).unwrap().parent.unwrap();
    assert_eq!(&e.doc().children(a)[e.doc().children(a).len() - 2..], &[pt, pg]);
    one_step(&mut e, 0, &before);
    // Paste in place: same world position.
    let again = e.paste(&clip, Vec2::ZERO);
    assert!(rect_close(wb(&e, again[0]), wb(&e, t)));
    // Cut: copy + delete as one step.
    e.select_ids(&[t], false);
    let depth = e.undo.len();
    let cut = e.cut_selection().unwrap();
    assert!(e.doc().get(t).is_none() && e.undo.len() == depth + 1);
    assert_eq!(cut.children(cut.first_page()).len(), 1);
}

#[test]
fn invalid_or_hostile_clipboard_text_is_rejected_and_plain_text_is_not_ours() {
    let (e, _) = with_text();
    let good = rf_io::clipboard_to_string(&{
        let mut e2 = Editor::new(e.doc().clone());
        e2.select_all();
        e2.copy_selection().unwrap()
    })
    .unwrap();
    // Not rf data: None (the app may paste it as text or ignore it).
    for s in ["hello", "", "{}", r#"{"format":"rf","version":1}"#, "[1,2]", "{\"a\":"] {
        assert!(matches!(rf_io::clipboard_from_str(s), Ok(None)), "{s:?}");
    }
    let node = |id: u32, parent: &str, extra: &str| {
        format!(r#"{{"id":{{"session":1,"seq":{id}}},"kind":"RoundedRectangle","name":"n","parent":{parent},"children":[],"transform":[1,0,0,1,0,0],"size":{{"width":1,"height":1}},"props":{{"RoundedRect":{{"radii":[0,0,0,0]}}}},"fills":[],"strokes":[],"visible":true,"locked":false{extra}}}"#)
    };
    let wrap = |nodes: &str| format!(r#"{{"format":"rf-clipboard","version":1,"nodes":[{nodes}]}}"#);
    assert!(rf_io::clipboard_from_str(&wrap(&node(1, "null", ""))).unwrap().is_some(), "minimal valid payload");
    let bad = [
        good[..good.len() / 2].to_string(),                                    // truncated
        good.replace(r#""version":1"#, r#""version":2"#),                      // future version
        wrap(""),                                                              // no nodes
        wrap(&format!("{},{}", node(1, "null", ""), node(1, "null", ""))),     // duplicate ids
        wrap(&node(1, r#"{"session":1,"seq":9}"#, "")),                        // dangling parent
        wrap(&node(1, "null", "").replace(r#""width":1"#, r#""width":-5"#)),   // negative size
        wrap(&node(1, "null", "").replace("[1,0,0,1,0,0]", "[1,0,0,1,1e999,0]")), // overflow
        wrap(&node(4294967295, "null", "").replace(r#""session":1"#, r#""session":4294967295"#)), // reserved id
        wrap(&node(1, "null", "").replace(r#""children":[]"#, r#""children":[{"session":1,"seq":1}]"#)), // cycle
        wrap(&format!("{},{}", node(1, r#"{"session":1,"seq":2}"#, ""), node(2, r#"{"session":1,"seq":1}"#, ""))), // loop, no top
        wrap(&node(1, "null", "").replace(r#"{"RoundedRect":{"radii":[0,0,0,0]}}"#, &format!(r#"{{"Text":{{"content":"{}","font_size":12.0}}}}"#, "x".repeat(100_001)))),
        format!(r#"{{"format":"rf-clipboard","version":1,"nodes":[{}"#, " ".repeat(rf_io::MAX_CLIPBOARD_BYTES)), // oversized
        wrap(&(0..=rf_io::MAX_CLIPBOARD_NODES as u32).map(|i| node(i + 1, "null", "")).collect::<Vec<_>>().join(",")), // too many
    ];
    for (i, s) in bad.iter().enumerate() {
        assert!(rf_io::clipboard_from_str(s).is_err(), "case {i} accepted");
    }
}

#[test]
fn alt_drag_duplicate_is_one_step_and_cancel_removes_the_copies() {
    let (mut e, [_, _, p, q, ..]) = scene();
    e.select_ids(&[p, q], false);
    let before = snapshot(e.doc());
    let (pb, qb) = (wb(&e, p), wb(&e, q));
    e.begin_move_duplicate();
    e.update_drag(Vec2::new(30.0, 5.0));
    e.end_drag();
    let copies = e.selection().to_vec();
    assert_eq!(copies.len(), 2);
    assert!(!copies.contains(&p) && !copies.contains(&q));
    assert!(rect_close(wb(&e, p), pb) && rect_close(wb(&e, q), qb), "originals stay");
    assert!(rect_close(wb(&e, copies[0]), pb + Vec2::new(30.0, 5.0)));
    assert_eq!(e.doc().get(copies[0]).unwrap().name, "Rectangle 3");
    one_step(&mut e, 0, &before);
    assert!(e.undo());
    assert_eq!(e.selection(), &[p, q], "undo restores the selection before the copy");
    e.begin_move_duplicate();
    e.update_drag(Vec2::new(30.0, 5.0));
    e.cancel_drag();
    assert_eq!(snapshot(e.doc()), before);
    assert_eq!(e.selection(), &[p, q]);
    assert!(!e.can_undo(), "a cancelled Alt-drag leaves no step");
}

#[test]
fn shift_keeps_the_aspect_ratio_and_alt_resizes_about_the_centre() {
    let (mut e, [.., r, _]) = scene(); // r: 40 x 10 at (500,400)
    e.select_ids(&[r], false);
    e.begin_resize(Handle::BottomRight);
    e.update_drag_with(Vec2::new(40.0, 2.0), ResizeOpts { keep_aspect: true, from_centre: false });
    e.end_drag();
    assert!(rect_close(wb(&e, r), Rect::new(500.0, 400.0, 580.0, 420.0)), "{:?}", wb(&e, r));
    e.begin_resize(Handle::Right);
    e.update_drag_with(Vec2::new(10.0, 0.0), ResizeOpts { keep_aspect: false, from_centre: true });
    e.end_drag();
    assert!(rect_close(wb(&e, r), Rect::new(490.0, 400.0, 590.0, 420.0)), "{:?}", wb(&e, r));
    e.begin_resize(Handle::TopLeft);
    e.update_drag_with(Vec2::new(10.0, 50.0), ResizeOpts { keep_aspect: true, from_centre: true });
    e.end_drag();
    let b = wb(&e, r);
    assert!(close(b.width() / b.height(), 5.0) && close(b.center().x, 540.0) && close(b.center().y, 410.0), "{b:?}");
    assert_eq!(e.undo.len(), 3);
}
