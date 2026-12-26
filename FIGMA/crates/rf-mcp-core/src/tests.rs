use super::*;
use serde_json::json;
use std::sync::atomic::{AtomicU32, Ordering};

fn temp_dir() -> PathBuf {
    static N: AtomicU32 = AtomicU32::new(0);
    let d = std::env::temp_dir().join(format!("rf-mcp-core-{}-{}", std::process::id(), N.fetch_add(1, Ordering::Relaxed)));
    let _ = std::fs::remove_dir_all(&d);
    std::fs::create_dir_all(&d).unwrap();
    d
}

fn session() -> Session {
    Session::open(&temp_dir().join("t.rf"), true).unwrap()
}

/// The document must still pass rf-io validation.
fn valid(s: &Session) {
    rf_io::document_to_string(s.doc()).expect("document passes rf-io validation");
}

/// Document as JSON without the id counter (ids are never reused, so undo keeps it).
fn snapshot(s: &Session) -> serde_json::Value {
    let mut v = serde_json::to_value(s.doc()).unwrap();
    v.as_object_mut().unwrap().remove("next_seq");
    v
}

fn artboard(s: &mut Session) -> String {
    s.doc_summary().artboards[0].id.clone()
}

fn create(s: &mut Session, v: serde_json::Value) -> ToolResult<Created> {
    let r = s.create(&serde_json::from_value(v).unwrap());
    valid(s);
    r
}

fn rect(s: &mut Session, x: f64, y: f64) -> String {
    create(s, json!({"kind":"rect","x":x,"y":y,"w":50,"h":20})).unwrap().id
}

fn update(s: &mut Session, v: serde_json::Value) -> ToolResult<Updated> {
    let r = s.update(&serde_json::from_value(v).unwrap());
    valid(s);
    r
}

fn arrange(s: &mut Session, v: serde_json::Value) -> ToolResult<Arranged> {
    let r = s.arrange(&serde_json::from_value(v).unwrap());
    valid(s);
    r
}

fn batch(s: &mut Session, v: serde_json::Value) -> ToolResult<BatchOut> {
    let r = s.batch(&serde_json::from_value(v).unwrap());
    valid(s);
    r
}

fn info(s: &mut Session, id: &str) -> NodeInfo {
    s.get_nodes(&IdsParams { ids: vec![id.into()] }).unwrap().nodes.remove(0)
}

fn undo(s: &mut Session, n: u32) -> UndoRedoOut {
    let r = s.undo_redo(&UndoRedoParams { action: UndoAction::Undo, steps: Some(n) }).unwrap();
    valid(s);
    r
}

/// Rejected call: the document and history are untouched and the error says how to fix it.
fn rejected<T: std::fmt::Debug>(s: &Session, before: &serde_json::Value, r: ToolResult<T>, needle: &str) {
    let e = r.expect_err("call should be rejected");
    assert!(
        e.message.contains(needle) || e.hint.contains(needle),
        "expected {needle:?} in {e:?}"
    );
    assert!(!e.hint.is_empty());
    assert_eq!(&snapshot(s), before, "a rejected call must not change the document");
    valid(s);
}

#[test]
fn ids_parse_strictly() {
    assert_eq!(parse_id("1:23").unwrap(), NodeId { session: 1, seq: 23 });
    assert_eq!(format_id(NodeId { session: 4, seq: 0 }), "4:0");
    for bad in ["", "1", "1:", ":2", "1:2:3", " 1:2", "1:2 ", "+1:2", "-1:2", "1:x", "1:99999999999", "１:2"] {
        let e = parse_id(bad).unwrap_err();
        assert!(e.hint.contains("get_tree"), "{bad}");
    }
}

#[test]
fn colours_parse_strictly() {
    let c = parse_color("#FF8000").unwrap();
    assert_eq!((c.r, c.b, c.a), (1.0, 0.0, 1.0));
    assert!((c.g - 128.0 / 255.0).abs() < 1e-6);
    assert_eq!(parse_color("#ff000080").unwrap().a, 128.0 / 255.0);
    for bad in ["", "FF0000", "#FFF", "#FF00001", "#GG0000", "#FF 000", "red", "#FF0000FF00", "#ＦＦ0000"] {
        assert!(parse_color(bad).is_err(), "{bad}");
    }
    assert_eq!(format_color(parse_color("#1e88e5").unwrap()), "#1E88E5");
    assert_eq!(format_color(parse_color("#1E88E580").unwrap()), "#1E88E580");
}

#[test]
fn new_document_summary() {
    let mut s = session();
    let d = s.doc_summary();
    assert_eq!(d.file, "t.rf");
    assert!(!d.dirty && !d.can_undo && !d.can_redo);
    assert_eq!(d.node_count, 1);
    assert_eq!(d.artboards.len(), 1);
    let a = &d.artboards[0];
    assert_eq!((a.x, a.y, a.w, a.h), (0.0, 0.0, 800.0, 600.0));
    valid(&s);
}

#[test]
fn open_without_create_fails_for_missing_file() {
    let e = Session::open(&temp_dir().join("missing.rf"), false).err().unwrap();
    assert!(e.contains("--create"));
}

#[test]
fn create_rect_with_paint_in_artboard_is_one_step() {
    let mut s = session();
    let ab = artboard(&mut s);
    let c = create(
        &mut s,
        json!({"kind":"rect","x":10,"y":20,"w":100,"h":50,"name":"Card","fill":"#FF0000",
               "stroke":{"color":"#000000","width":2},"corner_radius":8}),
    )
    .unwrap();
    assert_eq!(c.parent, ab);
    assert_eq!(c.name, "Card");
    assert_eq!(c.bounds, Bounds { x: 10.0, y: 20.0, w: 100.0, h: 50.0 });
    let n = info(&mut s, &c.id);
    assert_eq!(n.kind, "rect");
    assert_eq!(n.fills, ["#FF0000"]);
    assert_eq!(n.strokes, [StrokeOut { color: "#000000".into(), width: 2.0, options: Default::default() }]);
    assert_eq!(n.corner_radius, Some([8.0; 4]));
    assert_eq!(s.doc_summary().undo_label.as_deref(), Some("create rect"));
    assert!(s.is_dirty());
    let r = undo(&mut s, 1);
    assert_eq!(r.done, 1);
    assert!(!r.can_undo, "create (incl. paint and name) was ONE undo step");
    assert!(s.get_nodes(&IdsParams { ids: vec![c.id] }).is_err());
}

#[test]
fn create_other_kinds_and_parents() {
    let mut s = session();
    let root = s.doc_summary().root_id;
    let e = create(&mut s, json!({"kind":"ellipse","x":900,"y":0,"w":40,"h":40,"fill":null})).unwrap();
    assert_eq!(e.parent, root, "outside every artboard: the root");
    assert!(info(&mut s, &e.id).fills.is_empty());
    let l = create(&mut s, json!({"kind":"line","x1":10,"y1":10,"x2":110,"y2":10,"stroke":{"color":"#00FF00","width":3}})).unwrap();
    let li = info(&mut s, &l.id);
    assert_eq!(li.line, Some([10.0, 10.0, 110.0, 10.0]));
    assert_eq!(li.strokes[0].width, 3.0);
    let t = create(&mut s, json!({"kind":"text","x":20,"y":30,"text":{"content":"Hello","font_size":32,"weight":700,"align":"center"}})).unwrap();
    let ti = info(&mut s, &t.id);
    let tp = ti.text.unwrap();
    assert_eq!((tp.content.as_str(), tp.font_size, tp.weight, tp.align), ("Hello", 32.0, 700, Align::Center));
    assert!(ti.w > 0.0 && ti.h > 0.0, "text box is measured");
    let wrapped = create(&mut s, json!({"kind":"text","x":20,"y":100,"w":60,"text":{"content":"a long line of words"}})).unwrap();
    assert_eq!(wrapped.bounds.w, 60.0);
    assert!(wrapped.bounds.h > ti.h * 0.5);
    // explicit parent: the root, although the point is inside the artboard
    let r = create(&mut s, json!({"kind":"rect","x":10,"y":10,"w":10,"h":10,"parent":root})).unwrap();
    assert_eq!(r.parent, root);
    assert_eq!(r.bounds.x, 10.0);
    assert_eq!(s.doc_summary().node_count, 6);
}

#[test]
fn create_rejections_change_nothing() {
    let mut s = session();
    let r = rect(&mut s, 0.0, 0.0);
    let before = snapshot(&s);
    let cases: Vec<(serde_json::Value, &str)> = vec![
        (json!({"kind":"rect","x":0,"y":0,"w":10,"h":10,"fill":"red"}), "#RRGGBB"),
        (json!({"kind":"rect","x":0,"y":0,"w":10,"h":10,"fill":"#12345"}), "#RRGGBB"),
        (json!({"kind":"rect","x":1e8,"y":0,"w":10,"h":10}), "out of range"),
        (json!({"kind":"rect","x":0,"y":0,"w":2e6,"h":10}), "out of range"),
        (json!({"kind":"rect","x":0,"y":0,"w":-1,"h":10}), "out of range"),
        (json!({"kind":"rect","x":0,"y":0,"w":0,"h":10}), "at least 1"),
        (json!({"kind":"rect","x":0,"y":0,"w":10}), "h is required"),
        (json!({"kind":"rect","x":0,"y":0,"w":10,"h":10,"x1":3}), "does not apply"),
        (json!({"kind":"line","x":0,"x1":0,"y1":0,"x2":5,"y2":5}), "does not apply"),
        (json!({"kind":"line","x1":0,"y1":0,"x2":0.5,"y2":0}), "shorter"),
        (json!({"kind":"ellipse","x":0,"y":0,"w":10,"h":10,"corner_radius":3}), "rect and frame only"),
        (json!({"kind":"text","x":0,"y":0}), "text"),
        (json!({"kind":"text","x":0,"y":0,"text":{}}), "content"),
        (json!({"kind":"text","x":0,"y":0,"text":{"content":""}}), "empty"),
        (json!({"kind":"text","x":0,"y":0,"text":{"content":"a","font_size":5000}}), "out of range"),
        (json!({"kind":"text","x":0,"y":0,"text":{"content":"a","weight":950}}), "100..=900"),
        (json!({"kind":"text","x":0,"y":0,"h":5,"text":{"content":"a"}}), "h cannot"),
        (json!({"kind":"rect","x":0,"y":0,"w":10,"h":10,"text":{"content":"a"}}), "text"),
        (json!({"kind":"rect","x":0,"y":0,"w":10,"h":10,"parent":"9:9"}), "get_tree"),
        (json!({"kind":"rect","x":0,"y":0,"w":10,"h":10,"parent":r}), "not a frame or group"),
        (json!({"kind":"rect","x":0,"y":0,"w":10,"h":10,"name":"x".repeat(201)}), "1..=200"),
        (json!({"kind":"rect","x":0,"y":0,"w":10,"h":10,"name":"  "}), "1..=200"),
        (json!({"kind":"rect","x":0,"y":0,"w":10,"h":10,"stroke":{"color":"#000000","width":-1}}), "out of range"),
    ];
    for (v, needle) in cases {
        let r = create(&mut s, v.clone());
        rejected(&s, &before, r, needle);
        assert_eq!(s.doc_summary().undo_label.as_deref(), Some("create rect"), "{v}");
    }
    // Values JSON cannot carry are still checked when called directly.
    for bad in [f64::NAN, f64::INFINITY] {
        let mut p: CreateParams = serde_json::from_value(json!({"kind":"rect","x":0,"y":0,"w":5,"h":5})).unwrap();
        p.x = Some(bad);
        let r = s.create(&p);
        rejected(&s, &before, r, "finite");
    }
    // Unknown fields are refused by the parameter types.
    assert!(serde_json::from_value::<CreateParams>(json!({"kind":"rect","colour":"#000000"})).is_err());
    assert!(serde_json::from_value::<CreateParams>(json!({"kind":"hexagon"})).is_err());
}

#[test]
fn update_geometry_paint_and_flags_as_one_step() {
    let mut s = session();
    let id = rect(&mut s, 10.0, 10.0);
    let u = update(
        &mut s,
        json!({"id":id,"x":200,"y":150,"w":120,"h":80,"fill":"#00FF00","stroke":null,"name":"Box","corner_radius":4}),
    )
    .unwrap();
    assert!(u.changed);
    assert_eq!(u.bounds, Bounds { x: 200.0, y: 150.0, w: 120.0, h: 80.0 });
    let n = info(&mut s, &id);
    assert_eq!((n.name.as_str(), n.fills[0].as_hex().unwrap()), ("Box", "#00FF00"));
    assert_eq!(n.corner_radius, Some([4.0; 4]));
    assert_eq!(s.doc_summary().undo_label.as_deref(), Some("Update Rectangle 1"));
    // Same values again: idempotent, no new step.
    let again = update(&mut s, json!({"id":id,"x":200,"y":150,"w":120,"h":80,"fill":"#00FF00"})).unwrap();
    assert!(!again.changed);
    undo(&mut s, 1);
    assert_eq!(info(&mut s, &id).x, 10.0, "the whole update was one step");
    // rotation, clamp note, flags
    let u = update(&mut s, json!({"id":id,"rotation":45,"corner_radius":1000})).unwrap();
    assert!(u.note.unwrap().contains("clamped"));
    assert!((info(&mut s, &id).rotation - 45.0).abs() < 1e-6);
    update(&mut s, json!({"id":id,"visible":false,"locked":true})).unwrap();
    let n = info(&mut s, &id);
    assert!(!n.visible && n.locked);
}

#[test]
fn update_rejections() {
    let mut s = session();
    let id = rect(&mut s, 10.0, 10.0);
    let t = create(&mut s, json!({"kind":"text","x":0,"y":0,"text":{"content":"Hi"}})).unwrap().id;
    let root = s.doc_summary().root_id;
    let before = snapshot(&s);
    let cases: Vec<(serde_json::Value, &str)> = vec![
        (json!({"id":"1:999"}), "get_tree"),
        (json!({"id":"abc","x":1}), "malformed"),
        (json!({"id":root,"x":1}), "root"),
        (json!({"id":id}), "nothing to update"),
        (json!({"id":id,"fill":"#00FF0"}), "#RRGGBB"),
        (json!({"id":id,"x":-2e7}), "out of range"),
        (json!({"id":id,"rotation":1e9}), "out of range"),
        (json!({"id":id,"text":{"content":"x"}}), "not text"),
        (json!({"id":t,"h":40}), "h cannot"),
        (json!({"id":t,"corner_radius":3}), "rect and frame only"),
        (json!({"id":t,"text":{"content":""}}), "delete"),
    ];
    for (v, needle) in cases {
        let r = update(&mut s, v);
        rejected(&s, &before, r, needle);
    }
    // Locked nodes need an explicit unlock.
    update(&mut s, json!({"id":id,"locked":true})).unwrap();
    let before = snapshot(&s);
    let r = update(&mut s, json!({"id":id,"x":50}));
    rejected(&s, &before, r, "locked");
    update(&mut s, json!({"id":id,"x":50,"locked":false})).unwrap();
    assert_eq!(info(&mut s, &id).x, 50.0);
}

#[test]
fn update_text_remeasures() {
    let mut s = session();
    let t = create(&mut s, json!({"kind":"text","x":0,"y":0,"text":{"content":"Hi","font_size":20}})).unwrap();
    let u = update(&mut s, json!({"id":t.id,"text":{"content":"Hello there, wider"}})).unwrap();
    assert!(u.bounds.w > t.bounds.w, "auto-width text grows with its content");
    let u = update(&mut s, json!({"id":t.id,"w":50})).unwrap();
    assert_eq!(u.bounds.w, 50.0);
    assert!(u.bounds.h > t.bounds.h, "wrapped at 50 it takes more lines");
    let u = update(&mut s, json!({"id":t.id,"text":{"font_size":40}})).unwrap();
    assert_eq!(u.bounds.w, 50.0, "a chosen wrap width is kept");
    assert_eq!(info(&mut s, &t.id).text.unwrap().content, "Hello there, wider");
}

#[test]
fn arrange_move_z_and_reparent() {
    let mut s = session();
    let ab = artboard(&mut s);
    let root = s.doc_summary().root_id;
    let a = rect(&mut s, 0.0, 0.0);
    let b = rect(&mut s, 10.0, 0.0);
    let c = rect(&mut s, 20.0, 0.0);
    let order = |s: &mut Session| info(s, &ab).children;
    assert_eq!(order(&mut s), [a.clone(), b.clone(), c.clone()]);
    let r = arrange(&mut s, json!({"ids":[a,b],"dx":5,"dy":-3})).unwrap();
    assert_eq!(r.changed.len(), 2);
    assert_eq!((info(&mut s, &a).x, info(&mut s, &a).y, info(&mut s, &b).x), (5.0, -3.0, 15.0));
    arrange(&mut s, json!({"ids":[a,b],"z":"front"})).unwrap();
    assert_eq!(order(&mut s), [c.clone(), a.clone(), b.clone()]);
    arrange(&mut s, json!({"ids":[a,b],"z":"back"})).unwrap();
    assert_eq!(order(&mut s), [a.clone(), b.clone(), c.clone()]);
    arrange(&mut s, json!({"ids":[a],"z":"forward"})).unwrap();
    assert_eq!(order(&mut s), [b.clone(), a.clone(), c.clone()]);
    arrange(&mut s, json!({"ids":[c],"z":"backward"})).unwrap();
    assert_eq!(order(&mut s), [b.clone(), c.clone(), a.clone()]);
    let r = arrange(&mut s, json!({"ids":[a],"z":"front"})).unwrap();
    assert!(r.changed.is_empty(), "already in front");
    // reparent to the root at the back, world position kept
    let x = info(&mut s, &c).x;
    arrange(&mut s, json!({"ids":[c],"parent":root,"index":0})).unwrap();
    let ci = info(&mut s, &c);
    assert_eq!((ci.parent.as_deref(), ci.x), (Some(root.as_str()), x));
    assert_eq!(info(&mut s, &root).children[0], c);
    undo(&mut s, 1);
    assert_eq!(info(&mut s, &c).parent.as_deref(), Some(ab.as_str()));
    // rejections
    let before = snapshot(&s);
    let cases: Vec<(serde_json::Value, &str)> = vec![
        (json!({"ids":[a]}), "exactly one"),
        (json!({"ids":[a],"dx":1,"z":"front"}), "exactly one"),
        (json!({"ids":[a],"index":0,"z":"back"}), "exactly one"),
        (json!({"ids":[],"dx":1}), "1..=500"),
        (json!({"ids":[a],"dx":f64::MAX}), "out of range"),
        (json!({"ids":[ab],"parent":a}), "not a frame or group"),
        (json!({"ids":[ab],"parent":ab}), "itself"),
        (json!({"ids":[a],"parent":root,"index":99}), "out of range"),
        (json!({"ids":["7:7"],"dx":1}), "get_tree"),
    ];
    for (v, needle) in cases {
        let r = arrange(&mut s, v);
        rejected(&s, &before, r, needle);
    }
    assert!(serde_json::from_value::<ArrangeParams>(json!({"ids":[a],"z":"top"})).is_err());
}

#[test]
fn delete_reports_ignored_ids() {
    let mut s = session();
    let a = rect(&mut s, 0.0, 0.0);
    let b = rect(&mut s, 10.0, 0.0);
    let root = s.doc_summary().root_id;
    update(&mut s, json!({"id":b,"locked":true})).unwrap();
    let r = s.delete(&IdsParams { ids: vec![a.clone(), "5:5".into(), root.clone(), b.clone(), a.clone()] }).unwrap();
    valid(&s);
    assert_eq!(r.deleted, std::slice::from_ref(&a));
    assert_eq!(r.removed_nodes, 1);
    let ignored: Vec<&str> = r.ignored.iter().map(|i| i.id.as_str()).collect();
    assert_eq!(ignored, ["5:5", root.as_str(), b.as_str()]);
    assert!(r.ignored[2].reason.contains("locked"));
    // Deleting an artboard removes its subtree in one step.
    let ab = artboard(&mut s);
    let r = s.delete(&IdsParams { ids: vec![ab] }).unwrap();
    valid(&s);
    assert_eq!(r.removed_nodes, 2);
    assert_eq!(s.doc_summary().node_count, 0);
    undo(&mut s, 1);
    assert_eq!(s.doc_summary().node_count, 2);
    assert!(s.delete(&IdsParams { ids: vec!["x".into()] }).is_err(), "malformed ids are errors");
    assert!(s.delete(&IdsParams { ids: vec![] }).is_err());
}

#[test]
fn duplicate_offsets_and_is_one_step() {
    let mut s = session();
    let a = rect(&mut s, 0.0, 0.0);
    let b = rect(&mut s, 100.0, 0.0);
    let r = s.duplicate(&DuplicateParams { ids: vec![a.clone(), b], dx: Some(0.0), dy: Some(40.0) }).unwrap();
    valid(&s);
    assert_eq!(r.ids.len(), 2);
    let c = info(&mut s, &r.ids[0]);
    assert_eq!((c.x, c.y, c.w), (0.0, 40.0, 50.0));
    let r2 = s.duplicate(&DuplicateParams { ids: vec![a], dx: None, dy: None }).unwrap();
    assert_eq!((info(&mut s, &r2.ids[0]).x, info(&mut s, &r2.ids[0]).y), (10.0, 10.0));
    undo(&mut s, 2);
    assert_eq!(s.doc_summary().node_count, 3);
    assert!(s.duplicate(&DuplicateParams { ids: vec!["1:0".into()], dx: None, dy: None }).is_err(), "root");
    assert!(s.duplicate(&DuplicateParams { ids: vec![r.ids[0].clone()], dx: Some(f64::NAN), dy: None }).is_err());
}

#[test]
fn undo_redo_steps_and_labels() {
    let mut s = session();
    rect(&mut s, 0.0, 0.0);
    rect(&mut s, 0.0, 30.0);
    let r = s.undo_redo(&UndoRedoParams { action: UndoAction::Undo, steps: Some(5) }).unwrap();
    assert_eq!(r.done, 2);
    assert_eq!(r.labels, ["create rect", "create rect"]);
    assert!(!r.can_undo && r.can_redo && !r.dirty);
    let r = s.undo_redo(&UndoRedoParams { action: UndoAction::Redo, steps: None }).unwrap();
    assert_eq!((r.done, r.dirty), (1, true));
    for bad in [0, 51] {
        assert!(s.undo_redo(&UndoRedoParams { action: UndoAction::Redo, steps: Some(bad) }).is_err());
    }
}

#[test]
fn get_tree_pages_cover_every_node_exactly_once() {
    let mut s = session();
    let ab = artboard(&mut s);
    let root = s.doc_summary().root_id;
    // nested groups are not creatable; nest by moving rects? rects are not containers, so
    // build depth with frames from the model instead.
    for i in 0..23 {
        rect(&mut s, f64::from(i) * 3.0, 0.0);
    }
    create(&mut s, json!({"kind":"rect","x":2000,"y":0,"w":10,"h":10})).unwrap();
    let mut seen = Vec::new();
    let mut cursor = None;
    loop {
        let page = s.get_tree(&GetTreeParams { root: None, depth: Some(6), cursor: cursor.clone(), limit: Some(7) }).unwrap();
        assert!(page.rows.len() <= 7);
        assert_eq!(page.total, 25);
        seen.extend(page.rows.iter().map(|r| r.id.clone()));
        match page.next_cursor {
            Some(c) => cursor = Some(c),
            None => break,
        }
    }
    let mut unique = seen.clone();
    unique.sort();
    unique.dedup();
    assert_eq!(unique.len(), seen.len(), "no node twice");
    assert_eq!(seen.len(), s.doc().len() - 2, "every node once (all but the document root and the page)");
    assert_eq!(seen[0], ab);
    // depth 1 lists only the root's children, with child counts
    let p = s.get_tree(&GetTreeParams { depth: Some(1), ..Default::default() }).unwrap();
    assert_eq!(p.total, 2);
    assert_eq!(p.rows[0].child_count, 23);
    assert_eq!(p.rows[0].parent, root);
    // a subtree root
    let p = s.get_tree(&GetTreeParams { root: Some(ab.clone()), ..Default::default() }).unwrap();
    assert_eq!(p.total, 23);
    assert_eq!(p.rows[0].depth, 1);
    for (params, needle) in [
        (GetTreeParams { depth: Some(0), ..Default::default() }, "1..=6"),
        (GetTreeParams { depth: Some(7), ..Default::default() }, "1..=6"),
        (GetTreeParams { limit: Some(0), ..Default::default() }, "1..=500"),
        (GetTreeParams { limit: Some(501), ..Default::default() }, "1..=500"),
        (GetTreeParams { cursor: Some("abc".into()), ..Default::default() }, "next_cursor"),
        (GetTreeParams { cursor: Some("999".into()), ..Default::default() }, "next_cursor"),
        (GetTreeParams { cursor: Some("+1".into()), ..Default::default() }, "next_cursor"),
        (GetTreeParams { root: Some("3:3".into()), ..Default::default() }, "get_tree"),
    ] {
        let e = s.get_tree(&params).unwrap_err();
        assert!(e.message.contains(needle) || e.hint.contains(needle), "{e:?}");
    }
}

#[test]
fn get_nodes_and_selection() {
    let mut s = session();
    let a = rect(&mut s, 0.0, 0.0);
    let b = rect(&mut s, 100.0, 0.0);
    s.save().unwrap();
    assert_eq!(s.get_nodes(&IdsParams { ids: vec![a.clone(), b.clone()] }).unwrap().nodes.len(), 2);
    let e = s.get_nodes(&IdsParams { ids: vec!["1:77".into()] }).unwrap_err();
    assert_eq!(e.message, "unknown id \"1:77\"");
    assert_eq!(e.hint, "call get_tree to list ids");
    assert!(s.get_nodes(&IdsParams { ids: vec![a.clone(); 51] }).is_err());
    assert!(s.get_nodes(&IdsParams { ids: vec![] }).is_err());
    let sel = s.set_selection(&SetSelectionParams { ids: vec![a.clone()], additive: None }).unwrap();
    assert_eq!(sel.ids, std::slice::from_ref(&a));
    for _ in 0..2 {
        let sel = s.set_selection(&SetSelectionParams { ids: vec![b.clone()], additive: Some(true) }).unwrap();
        assert_eq!(sel.ids, [a.clone(), b.clone()], "additive select is idempotent");
    }
    assert_eq!(s.get_selection().bounds, Some(Bounds { x: 0.0, y: 0.0, w: 150.0, h: 20.0 }));
    assert!(s.set_selection(&SetSelectionParams { ids: vec!["1:0".into()], additive: None }).is_err());
    assert!(s.set_selection(&SetSelectionParams { ids: vec!["9:9".into()], additive: None }).is_err());
    assert_eq!(s.get_selection().ids.len(), 2, "failed calls keep the selection");
    assert!(s.set_selection(&SetSelectionParams { ids: vec![], additive: None }).unwrap().ids.is_empty());
    assert!(!s.is_dirty(), "selection is not an edit");
}

#[test]
fn batch_is_one_step_and_resolves_references() {
    let mut s = session();
    rect(&mut s, 0.0, 0.0);
    let r = batch(
        &mut s,
        json!({"label":"Make button","ops":[
            {"tool":"create","params":{"kind":"rect","x":100,"y":100,"w":120,"h":40,"fill":"#1E88E5"}},
            {"tool":"create","params":{"kind":"text","x":110,"y":110,"text":{"content":"OK"}}},
            {"tool":"update","params":{"id":"$1","name":"Button","corner_radius":8}},
            {"tool":"arrange","params":{"ids":["$1","$2"],"dx":10}},
            {"tool":"duplicate","params":{"ids":["$1"],"dy":60}},
            {"tool":"update","params":{"id":"$5","fill":"#43A047"}}
        ]}),
    )
    .unwrap();
    assert_eq!(r.results.len(), 6);
    let button = r.results[0]["id"].as_str().unwrap().to_string();
    let copy = r.results[4]["ids"][0].as_str().unwrap().to_string();
    let n = info(&mut s, &button);
    assert_eq!((n.name.as_str(), n.x), ("Button", 110.0));
    let c = info(&mut s, &copy);
    assert_eq!((c.fills[0].as_hex().unwrap(), c.y), ("#43A047", 160.0));
    assert_eq!(s.doc_summary().undo_label.as_deref(), Some("Make button"));
    assert_eq!(s.doc_summary().node_count, 5);
    let u = undo(&mut s, 1);
    assert_eq!(u.labels, ["Make button"]);
    assert_eq!(s.doc_summary().node_count, 2, "the whole batch was one undo step");
}

#[test]
fn failing_batch_rolls_back_completely() {
    let mut s = session();
    let a = rect(&mut s, 0.0, 0.0);
    s.set_selection(&SetSelectionParams { ids: vec![a.clone()], additive: None }).unwrap();
    let before = snapshot(&s);
    let summary = s.doc_summary();
    let r = batch(
        &mut s,
        json!({"label":"Broken","ops":[
            {"tool":"create","params":{"kind":"rect","x":0,"y":0,"w":10,"h":10}},
            {"tool":"update","params":{"id":a,"fill":"#000000","x":300}},
            {"tool":"delete","params":{"ids":[a]}},
            {"tool":"update","params":{"id":"$1","fill":"blue"}}
        ]}),
    );
    let e = r.unwrap_err();
    assert!(e.message.starts_with("op 4 (update) failed: invalid colour"), "{e:?}");
    assert!(e.message.contains("rolled back"));
    assert!(e.hint.contains("#RRGGBB"));
    assert_eq!(snapshot(&s), before, "document equals the pre-batch document");
    assert_eq!(s.doc_summary(), summary, "history, dirty flag and selection unchanged");
    assert_eq!(s.get_selection().ids, [a]);
}

#[test]
fn batch_rejections() {
    let mut s = session();
    let a = rect(&mut s, 0.0, 0.0);
    let before = snapshot(&s);
    let op = json!({"tool":"update","params":{"id":a,"x":1}});
    let cases: Vec<(serde_json::Value, &str)> = vec![
        (json!({"label":"x","ops":vec![op.clone(); 201]}), "1..=200"),
        (json!({"label":"x","ops":[]}), "1..=200"),
        (json!({"label":"","ops":[op.clone()]}), "label"),
        (json!({"label":"x","ops":[op.clone(), {"tool":"get_tree","params":{}}]}), "not allowed in a batch"),
        (json!({"label":"x","ops":[{"tool":"render","params":{}}]}), "not allowed in a batch"),
        (json!({"label":"x","ops":[{"tool":"batch","params":{}}]}), "not allowed in a batch"),
        (json!({"label":"x","ops":[{"tool":"save","params":{}}]}), "not allowed in a batch"),
        (json!({"label":"x","ops":[op.clone(), {"tool":"update","params":{"id":"$2","x":1}}]}), "earlier op"),
        (json!({"label":"x","ops":[op.clone(), {"tool":"update","params":{"id":"$1","x":1}}]}), "no single id"),
        (json!({"label":"x","ops":[{"tool":"update","params":{"id":"$0","x":1}}]}), "earlier op"),
        (json!({"label":"x","ops":[{"tool":"update","params":{"id":a,"bogus":1}}]}), "invalid params for update"),
    ];
    for (v, needle) in cases {
        let r = batch(&mut s, v);
        rejected(&s, &before, r, needle);
    }
    // 200 ops is fine and still one step.
    let ops: Vec<_> = (0..200).map(|i| json!({"tool":"update","params":{"id":a,"x":i}})).collect();
    batch(&mut s, json!({"label":"Many","ops":ops})).unwrap();
    assert_eq!(info(&mut s, &a).x, 199.0);
    undo(&mut s, 1);
    assert_eq!(info(&mut s, &a).x, 0.0);
}

#[test]
fn export_paths_must_stay_in_the_document_folder() {
    let mut s = session();
    let dir = s.path().parent().unwrap().to_path_buf();
    std::fs::create_dir_all(dir.join("sub")).unwrap();
    let ok = render::resolve_export_path(&dir, "sub/./x.PNG").unwrap();
    assert_eq!(ok, dir.join("sub").join("x.PNG"));
    for (bad, needle) in [
        ("../x.png", ".."),
        ("sub/../../x.png", ".."),
        ("/tmp/x.png", "absolute"),
        ("x.txt", ".png"),
        ("x", ".png"),
        (".png", ".png"),
        ("", "invalid"),
        ("missing/x.png", "does not exist"),
        ("a\nb.png", "invalid"),
    ] {
        let e = render::resolve_export_path(&dir, bad).unwrap_err();
        assert!(e.message.contains(needle) || e.hint.contains(needle), "{bad}: {e:?}");
    }
    #[cfg(unix)]
    {
        let outside = temp_dir();
        std::os::unix::fs::symlink(&outside, dir.join("escape")).unwrap();
        let e = render::resolve_export_path(&dir, "escape/x.png").unwrap_err();
        assert!(e.message.contains("outside"), "{e:?}");
        std::os::unix::fs::symlink(outside.join("t.png"), dir.join("link.png")).unwrap();
        let e = render::resolve_export_path(&dir, "link.png").unwrap_err();
        assert!(e.message.contains("link"), "{e:?}");
    }
    let r = s.export_png(&ExportPngParams { path: "../evil.png".into(), node: None, scale: None });
    assert!(r.is_err());
    assert!(!dir.parent().unwrap().join("evil.png").exists());
}

#[test]
fn render_and_export_validate_inputs() {
    let mut s = session();
    for bad in [0.05, 4.5, f64::NAN] {
        assert!(s.render(&RenderParams { node: None, scale: Some(bad) }).unwrap_err().hint.contains("0.1..=4"));
    }
    assert!(s.render(&RenderParams { node: Some("1:44".into()), scale: None }).is_err());
    let mut empty = Session { ed: Editor::new(Document::new(1)), path: s.path.clone(), host: Headless::default() };
    assert!(empty.render(&RenderParams::default()).unwrap_err().message.contains("nothing"));
}

#[test]
fn image_size_caps_the_long_side() {
    let r = Rect::new(0.0, 0.0, 800.0, 600.0);
    assert_eq!(render::image_size(r, 1.0, 1568), (800, 600, 1.0));
    let (w, h, s) = render::image_size(r, 4.0, 1568);
    assert_eq!((w, h), (1568, 1176));
    assert!((s - 1.96).abs() < 1e-12);
    assert_eq!(render::image_size(Rect::new(0.0, 0.0, 100.0, 0.0), 1.0, 1568), (100, 1, 1.0));
}

#[test]
fn save_reload_and_recovery() {
    let mut s = session();
    assert_eq!(s.write_recovery().unwrap(), None, "clean: no recovery file");
    rect(&mut s, 5.0, 5.0);
    let rec = s.write_recovery().unwrap().unwrap();
    assert!(rec.to_string_lossy().ends_with("t.rf.unsaved"));
    assert_eq!(&rf_io::load_document(&rec).unwrap(), s.doc());
    s.save().unwrap();
    assert!(!s.is_dirty());
    assert_eq!(&rf_io::load_document(s.path()).unwrap(), s.doc());
    let reopened = Session::open(s.path(), false).unwrap();
    assert_eq!(reopened.doc(), s.doc());
}

fn png_pixels(png: &[u8]) -> (u32, u32, Vec<u8>) {
    let dec = ::png::Decoder::new(std::io::Cursor::new(png));
    let mut reader = dec.read_info().unwrap();
    let mut buf = vec![0; reader.output_buffer_size().unwrap()];
    let info = reader.next_frame(&mut buf).unwrap();
    buf.truncate(info.buffer_size());
    (info.width, info.height, buf)
}

/// Scripted scenario: a card with a title and three buttons, moved, rendered, saved and
/// reloaded.
#[test]
fn scenario_card_with_buttons() {
    let mut s = session();
    let r = batch(
        &mut s,
        json!({"label":"Card","ops":[
            {"tool":"create","params":{"kind":"rect","x":100,"y":100,"w":400,"h":220,"name":"Card","fill":"#FFFFFF",
                                       "stroke":{"color":"#DDDDDD","width":1},"corner_radius":12}},
            {"tool":"create","params":{"kind":"text","x":124,"y":120,"name":"Title","text":{"content":"Pick a plan","font_size":28,"weight":700}}},
            {"tool":"create","params":{"kind":"rect","x":124,"y":240,"w":110,"h":48,"name":"Button 1","fill":"#E53935"}},
            {"tool":"create","params":{"kind":"rect","x":245,"y":240,"w":110,"h":48,"name":"Button 2","fill":"#43A047"}},
            {"tool":"create","params":{"kind":"rect","x":366,"y":240,"w":110,"h":48,"name":"Button 3","fill":"#1E88E5"}}
        ]}),
    )
    .unwrap();
    let ids: Vec<String> = r.results.iter().map(|v| v["id"].as_str().unwrap().to_string()).collect();
    arrange(&mut s, json!({"ids":ids,"dx":50,"dy":40})).unwrap();
    assert_eq!(info(&mut s, &ids[4]).x, 416.0);
    match s.render(&RenderParams { node: None, scale: Some(1.0) }) {
        Err(e) if e.message.contains("no GPU adapter") => {
            eprintln!("SKIPPED render checks in scenario_card_with_buttons: no GPU adapter");
        }
        Err(e) => panic!("{e}"),
        Ok(img) => {
            assert_eq!((img.width, img.height), (800, 600), "the artboard bounds everything");
            let (w, h, px) = png_pixels(&img.png);
            assert_eq!((w, h), (800, 600));
            let at = |x: u32, y: u32| px[((y * w + x) * 4) as usize..][..4].to_vec();
            // Button 3 centre: (416 + 55, 280 + 24)
            let b3 = at(471, 304);
            assert!(b3[0] < 60 && b3[1] > 110 && b3[1] < 160 && b3[2] > 200 && b3[3] == 255, "{b3:?}");
            let b1 = at(174 + 55, 304);
            assert!(b1[0] > 200 && b1[1] < 80, "{b1:?}");
            assert_eq!(at(700, 50), [255, 255, 255, 255], "artboard white");
            // card interior below the buttons stays white; old button position is now card
            assert_eq!(at(180, 350), [255, 255, 255, 255]);
            // the title drew some dark pixels in its box
            let t = info(&mut s, &ids[1]);
            let dark = (t.y as u32..(t.y + t.h) as u32)
                .flat_map(|y| (t.x as u32..(t.x + t.w) as u32).map(move |x| (x, y)))
                .filter(|(x, y)| at(*x, *y)[0] < 100)
                .count();
            assert!(dark > 20, "title glyphs rendered ({dark} dark px)");
            // a node render is cropped to its bounds
            let one = s.render(&RenderParams { node: Some(ids[2].clone()), scale: Some(2.0) }).unwrap();
            assert_eq!((one.width, one.height), (220, 96));
            // export inside the folder
            let e = s.export_png(&ExportPngParams { path: "card.png".into(), node: Some(ids[0].clone()), scale: None }).unwrap();
            // The card's 1-wide centred stroke adds half a unit (1 px at 2x) on each side.
            assert_eq!((e.width, e.height), (802, 442));
            assert!(s.path().parent().unwrap().join("card.png").exists());
        }
    }
    s.save().unwrap();
    let back = rf_io::load_document(s.path()).unwrap();
    assert_eq!(&back, s.doc());
    let mut n = Session::open(s.path(), false).unwrap();
    assert_eq!(n.get_tree(&GetTreeParams::default()).unwrap().total, 6);
}

// ---- appearance: gradients, multiple paints, opacity, blend ----

#[test]
fn gradient_and_multi_paint_inputs_round_trip_through_get_nodes() {
    let mut s = session();
    let id = create(
        &mut s,
        json!({"kind":"rect","x":10,"y":10,"w":100,"h":50,
            "fills":["#FF0000",
                     {"type":"linear","angle":90,"opacity":0.5,"stops":[{"offset":0,"color":"#FFFFFF"},{"offset":1,"color":"#00000080"}]},
                     {"type":"radial","center":[0.25,0.5],"radius":0.75,"visible":false,"stops":[{"offset":0,"color":"#00FF00"},{"offset":0.5,"color":"#0000FF"},{"offset":1,"color":"#000000"}]}],
            "strokes":[{"color":"#000000","width":1},{"color":{"type":"angular","angle":45,"stops":[{"offset":0,"color":"#FF0000"},{"offset":1,"color":"#0000FF"}]},"width":4}],
            "opacity":0.75,"blend_mode":"multiply"}),
    )
    .unwrap()
    .id;
    assert_eq!(s.doc_summary().undo_label.as_deref(), Some("create rect"));
    let n = info(&mut s, &id);
    assert_eq!(n.fills.len(), 3);
    assert_eq!(n.fills[0], "#FF0000");
    let v = serde_json::to_value(&n).unwrap();
    assert_eq!(v["fills"][1], json!({"type":"linear","angle":90.0,"opacity":0.5,"stops":[{"offset":0.0,"color":"#FFFFFF"},{"offset":1.0,"color":"#00000080"}]}));
    assert_eq!(v["fills"][2]["type"], "radial");
    assert_eq!(v["fills"][2]["center"], json!([0.25, 0.5]));
    assert_eq!(v["fills"][2]["radius"], json!(0.75));
    assert_eq!(v["fills"][2]["visible"], json!(false));
    assert_eq!(v["strokes"][0]["color"], "#000000");
    assert_eq!(v["strokes"][1]["color"]["type"], "angular");
    assert_eq!(v["strokes"][1]["color"]["angle"], json!(45.0));
    assert_eq!((v["opacity"].clone(), v["blend_mode"].clone()), (json!(0.75), json!("multiply")));
    // What get_nodes reports is accepted back unchanged.
    let back = update(&mut s, json!({"id":id,"fills":v["fills"],"strokes":v["strokes"],"opacity":0.75,"blend_mode":"multiply"})).unwrap();
    assert!(!back.changed, "re-applying the reported paints changes nothing");
    // A linear gradient off the centre line reports exact start/end points.
    update(&mut s, json!({"id":id,"fill":{"type":"linear","start":[0,0],"end":[0.5,0.25],"stops":[{"offset":0,"color":"#FFFFFF"},{"offset":1,"color":"#000000"}]}})).unwrap();
    let v = serde_json::to_value(info(&mut s, &id)).unwrap();
    assert_eq!((v["fills"][0]["start"].clone(), v["fills"][0]["end"].clone()), (json!([0.0, 0.0]), json!([0.5, 0.25])));
    assert!(v["fills"][0].get("angle").is_none());
    // The hex forms work exactly as before; null and [] clear.
    update(&mut s, json!({"id":id,"fill":"#123456","stroke":{"color":"#654321","width":2}})).unwrap();
    let n = info(&mut s, &id);
    assert_eq!((n.fills.clone(), n.strokes.len()), (vec![PaintIn::Hex("#123456".into())], 1));
    update(&mut s, json!({"id":id,"fills":[],"stroke":null,"opacity":1,"blend_mode":"normal"})).unwrap();
    let n = info(&mut s, &id);
    assert!(n.fills.is_empty() && n.strokes.is_empty());
    assert_eq!((n.opacity, n.blend_mode), (1.0, BlendModeIn::Normal));
}

#[test]
fn opacity_and_blend_alone_are_one_update_step() {
    let mut s = session();
    let id = rect(&mut s, 10.0, 10.0);
    let before = s.doc_summary();
    let r = update(&mut s, json!({"id":id,"opacity":0.3,"blend_mode":"color_dodge"})).unwrap();
    assert!(r.changed);
    let n = s.doc().get(parse_id(&id).unwrap()).unwrap();
    assert_eq!((n.opacity, n.blend_mode), (0.3, rf_model::BlendMode::ColorDodge));
    let u = undo(&mut s, 1);
    assert_eq!(u.done, 1);
    assert_eq!(s.doc_summary().node_count, before.node_count);
    assert_eq!(info(&mut s, &id).opacity, 1.0);
}

#[test]
fn bad_paints_are_rejected_and_change_nothing() {
    let mut s = session();
    let id = rect(&mut s, 10.0, 10.0);
    let before = snapshot(&s);
    let stops = |a: f64, b: f64| json!([{"offset":a,"color":"#FFFFFF"},{"offset":b,"color":"#000000"}]);
    let cases = [
        (json!({"id":id,"fill":{"type":"linear","stops":[{"offset":0,"color":"#FFFFFF"}]}}), "2..=32 stops"),
        (json!({"id":id,"fill":{"type":"linear"}}), "needs stops"),
        (json!({"id":id,"fill":{"type":"linear","stops":stops(0.8, 0.2)}}), "ascending"),
        (json!({"id":id,"fill":{"type":"linear","stops":stops(0.0, 1.5)}}), "offset"),
        (json!({"id":id,"fill":{"type":"linear","stops":[{"offset":0,"color":"red"},{"offset":1,"color":"#000000"}]}}), "#RRGGBB"),
        (json!({"id":id,"fill":{"type":"linear","angle":10,"start":[0,0],"end":[1,1],"stops":stops(0.0, 1.0)}}), "angle, or both"),
        (json!({"id":id,"fill":{"type":"linear","start":[0,0],"stops":stops(0.0, 1.0)}}), "angle, or both"),
        (json!({"id":id,"fill":{"type":"radial","angle":10,"stops":stops(0.0, 1.0)}}), "does not apply"),
        (json!({"id":id,"fill":{"type":"radial","radius":0,"stops":stops(0.0, 1.0)}}), "radius"),
        (json!({"id":id,"fill":{"type":"angular","center":[500,0],"stops":stops(0.0, 1.0)}}), "center"),
        (json!({"id":id,"fill":{"type":"solid"}}), "needs color"),
        (json!({"id":id,"fill":{"type":"solid","color":"#FFFFFF","opacity":2}}), "opacity"),
        (json!({"id":id,"fill":"#FFFFFF","fills":["#000000"]}), "not both"),
        (json!({"id":id,"stroke":null,"strokes":[]}), "not both"),
        (json!({"id":id,"fills":vec!["#000000"; 17]}), "at most 16"),
        (json!({"id":id,"strokes":[{"color":{"type":"linear","stops":stops(1.0, 0.0)},"width":1}]}), "ascending"),
        (json!({"id":id,"opacity":1.5}), "opacity"),
    ];
    for (v, needle) in cases {
        let r = update(&mut s, v.clone());
        rejected(&s, &before, r, needle);
    }
    let too_many: Vec<serde_json::Value> = (0..33).map(|i| json!({"offset": f64::from(i) / 32.0, "color":"#000000"})).collect();
    let r = update(&mut s, json!({"id":id,"fill":{"type":"linear","stops":too_many}}));
    rejected(&s, &before, r, "2..=32 stops");
    // Shapes the parameter types refuse outright.
    for bad in [
        json!({"id":id,"blend_mode":"plus"}),
        json!({"id":id,"fill":{"type":"conic","stops":[]}}),
        json!({"id":id,"fill":{"type":"solid","color":"#FFFFFF","bogus":1}}),
        json!({"id":id,"fill":5}),
    ] {
        assert!(serde_json::from_value::<UpdateParams>(bad.clone()).is_err(), "{bad}");
    }
}

#[test]
fn render_shows_gradients_and_layer_opacity() {
    let mut s = session();
    let id = create(&mut s, json!({"kind":"rect","x":0,"y":0,"w":100,"h":20,
        "fill":{"type":"linear","stops":[{"offset":0,"color":"#FF0000"},{"offset":1,"color":"#0000FF"}]}})).unwrap().id;
    let img = match s.render(&RenderParams { node: Some(id.clone()), scale: Some(1.0) }) {
        Ok(r) => r,
        Err(e) if e.message.contains("adapter") || e.message.contains("GPU") => {
            println!("SKIPPED: {e}");
            return;
        }
        Err(e) => panic!("{e}"),
    };
    let (w, _, px) = png_pixels(&img.png);
    let at = |x: u32| &px[((10 * w + x) * 4) as usize..((10 * w + x) * 4 + 4) as usize];
    assert!(at(1)[0] > 220 && at(1)[2] < 40, "left red: {:?}", at(1));
    assert!(at(w - 2)[2] > 220 && at(w - 2)[0] < 40, "right blue: {:?}", at(w - 2));
    update(&mut s, json!({"id":id,"opacity":0.5})).unwrap();
    let img = s.render(&RenderParams { node: Some(id), scale: Some(1.0) }).unwrap();
    let (w, _, px) = png_pixels(&img.png);
    let i = ((10 * w + 1) * 4) as usize;
    let c = &px[i..i + 3];
    // Half-transparent red over the white artboard.
    assert!(c[0] > 245 && (i32::from(c[1]) - 128).abs() <= 8 && (i32::from(c[2]) - 128).abs() <= 8, "{c:?}");
}

/// Frame, polygon and star creation and the text layout fields.
mod shapes_text;
/// Stroke options (align, caps, joins, dashes, arrowheads).
mod strokes;
/// Image fills from files, SVG import and export.
mod images;
/// Figma REST file import.
mod figma;
/// Web page (HTML) import.
mod html;

/// The dispatcher, the host, view and page tools.
mod dispatch;

/// Nested frames, clip content, constraints and frame corner radii.
mod structure;

/// Shadows and blurs.
mod effects;

/// Boolean operations and masks.
mod vectors;

/// Mixed-style text runs on create, update and get.
mod text_runs;

/// Batch reply modes, the repeat tool and batch defaults.
mod repeat;

/// Wave 4 preparation: text measuring and the empty tool groups.
mod wave4;
mod variables;

/// Wave 4, part 2: style tools and the `style` field of update.
mod styles;

/// Wave 8: layout grids, layout grid styles and sections.
mod grids;

/// Wave 4, part 3: component tools and `component` / `overrides` in get_nodes.
mod components;

/// Wave 4, part 1: `layout` and `item` on create, update and get_nodes.
mod layout;

/// Wave 5: inspect, export_code and `handoff` on get_nodes and update.
mod inspect;

/// Wave 6: `prototype` on get_nodes and update, the flows and presenter_settings tools.
mod prototype;
