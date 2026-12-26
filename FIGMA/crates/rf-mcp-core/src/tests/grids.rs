//! Wave 8: layout grids on frames, layout grid styles and sections.

use super::*;

fn call(s: &mut Session, tool: &str, args: serde_json::Value) -> serde_json::Value {
    let mut ctx = s.ctx();
    let out = call_tool(&mut ctx, Mode::Headless, tool, args);
    valid(s);
    assert!(!out.is_error, "{tool}: {}", out.text());
    serde_json::from_str(out.text()).unwrap()
}

fn frame(s: &mut Session, x: f64) -> String {
    create(s, json!({"kind":"frame","x":x,"y":0,"w":400,"h":300})).unwrap().id
}

fn grids(s: &mut Session, id: &str) -> serde_json::Value {
    serde_json::to_value(info(s, id).layout_grids).unwrap()
}

#[test]
fn frames_take_column_row_and_square_grids_and_report_them() {
    let mut s = session();
    let f = create(&mut s, json!({"kind":"frame","x":0,"y":0,"w":400,"h":300,"layout_grids":[
        {"kind":"columns","count":4,"gutter":16,"margin":24,"color":"#FF000033"},
        {"kind":"rows","count":0,"align":"start","size":40,"gutter":8},
        {"kind":"grid","cell":8}]}))
    .unwrap()
    .id;
    let g = grids(&mut s, &f);
    assert_eq!(g[0], json!({"kind":"columns","color":"#FF000033","count":4,"align":"stretch","size":80.0,"margin":24.0,"gutter":16.0}));
    assert_eq!((g[1]["count"].clone(), g[1]["align"].clone(), g[1]["size"].clone()), (json!(0), json!("start"), json!(40.0)), "0 is auto");
    assert_eq!((g[2]["kind"].clone(), g[2]["cell"].clone()), (json!("grid"), json!(8.0)));
    // An empty list removes them; one undo step brings them back.
    update(&mut s, json!({"id": f, "layout_grids": []})).unwrap();
    assert_eq!(grids(&mut s, &f), json!([]));
    undo(&mut s, 1);
    assert_eq!(grids(&mut s, &f).as_array().unwrap().len(), 3);
    // Bad input is refused and changes nothing.
    let r = rect(&mut s, 500.0, 0.0);
    let before = snapshot(&s);
    for (bad, needle) in [
        (json!([{"kind":"columns","count":300}]), "out of range"),
        (json!([{"kind":"columns","cell":8}]), "cell does not apply"),
        (json!([{"kind":"grid","gutter":8}]), "does not apply"),
        (json!([{"kind":"grid","cell":0}]), "out of range"),
        (json!([{"kind":"columns","align":"start","size":0}]), "out of range"),
        (json!([{"kind":"grid","color":"red"}]), "colour"),
        (serde_json::Value::Array(vec![json!({"kind":"grid"}); 9]), "at most 8"),
    ] {
        let r = update(&mut s, json!({"id": f, "layout_grids": bad}));
        let e = r.expect_err("rejected");
        assert!(e.message.contains(needle) || e.hint.contains(needle), "{needle}: {e:?}");
    }
    let e = update(&mut s, json!({"id": r, "layout_grids": [{"kind":"grid"}]})).expect_err("rects have none");
    assert!(e.message.contains("frame only"));
    assert_eq!(snapshot(&s), before);
}

#[test]
fn layout_grid_styles_list_create_update_apply_and_delete() {
    let mut s = session();
    let (a, b) = (frame(&mut s, 0.0), frame(&mut s, 500.0));
    update(&mut s, json!({"id": a, "layout_grids": [{"kind":"columns","count":12,"gutter":24}]})).unwrap();
    let made = call(&mut s, "create_style", json!({"name":"Grids/Twelve","from":a,"slot":"grid"}));
    let sid = made["id"].as_str().unwrap().to_string();
    assert_eq!(made["kind"], "grid");
    assert_eq!(serde_json::to_value(info(&mut s, &a).styles).unwrap()["grid"], sid);
    update(&mut s, json!({"id": b, "style": {"grid": sid}})).unwrap();
    assert_eq!(grids(&mut s, &b)[0]["count"], 12);
    let listed = call(&mut s, "list_styles", json!({"kind":"grid"}));
    assert_eq!((listed["styles"][0]["layout_grids"][0]["count"].clone(), listed["styles"][0]["used_by"].clone()), (json!(12), json!(2)));
    // Editing the style updates both frames in one undo step.
    call(&mut s, "update_style", json!({"id": sid, "layout_grids": [{"kind":"rows","count":3}, {"kind":"grid","cell":4}]}));
    for f in [&a, &b] {
        assert_eq!(grids(&mut s, f).as_array().unwrap().len(), 2, "{f}");
    }
    undo(&mut s, 1);
    assert_eq!((grids(&mut s, &a)[0]["count"].clone(), grids(&mut s, &b)[0]["count"].clone()), (json!(12), json!(12)));
    // A manual edit of the grids detaches; a free-standing style can be made from a value.
    update(&mut s, json!({"id": b, "layout_grids": [{"kind":"grid"}]})).unwrap();
    assert!(info(&mut s, &b).styles.is_none());
    let free = call(&mut s, "create_style", json!({"name":"Squares","layout_grids":[{"kind":"grid","cell":16}]}));
    assert_eq!(free["kind"], "grid");
    // Linking and setting the same property in one call is refused; a text style does not take grids.
    let e = update(&mut s, json!({"id": b, "style": {"grid": sid}, "layout_grids": []})).expect_err("both");
    assert!(e.message.contains("both given"));
    let text = call(&mut s, "create_style", json!({"name":"T","text":{"font_size":12}}));
    let mut ctx = s.ctx();
    let out = call_tool(&mut ctx, Mode::Headless, "update_style", json!({"id": text["id"], "layout_grids": [{"kind":"grid"}]}));
    assert!(out.is_error && out.text().contains("kind"), "{}", out.text());
    // Deleting keeps the grids.
    call(&mut s, "delete_style", json!({"id": sid}));
    assert_eq!(grids(&mut s, &a)[0]["count"], 12);
    assert!(info(&mut s, &a).styles.is_none());
}

#[test]
fn sections_are_created_on_the_page_and_hold_frames_and_layers() {
    let mut s = session();
    // Clear of the new document's own artboard.
    let loose = create(&mut s, json!({"kind":"frame","x":1120,"y":120,"w":100,"h":80})).unwrap().id;
    let sec = create(&mut s, json!({"kind":"section","x":1100,"y":100,"w":500,"h":400,"name":"Flow","fill":"#EEEEEE"})).unwrap();
    let n = info(&mut s, &sec.id);
    assert_eq!((n.kind.as_str(), n.name.as_str(), n.clips_content), ("section", "Flow", None));
    assert_eq!(serde_json::to_value(&n.fills).unwrap(), json!(["#EEEEEE"]));
    assert_eq!(info(&mut s, &loose).parent.as_deref(), Some(sec.id.as_str()), "layers inside move in");
    // Frames and layers can be created in it.
    let f = create(&mut s, json!({"kind":"frame","parent":sec.id,"x":1300,"y":300,"w":100,"h":100})).unwrap();
    let r = create(&mut s, json!({"kind":"rect","parent":sec.id,"x":1450,"y":150,"w":50,"h":50})).unwrap();
    assert_eq!((f.parent.as_str(), r.parent.as_str()), (sec.id.as_str(), sec.id.as_str()));
    // Moving the section moves them.
    update(&mut s, json!({"id": sec.id, "x": 1200})).unwrap();
    assert_eq!(info(&mut s, &r.id).x, 1550.0);
    // Never nested; frame-only fields are refused.
    let e = create(&mut s, json!({"kind":"section","parent":sec.id,"x":0,"y":0,"w":10,"h":10})).expect_err("nested");
    assert!(e.message.contains("on the page"));
    let e = create(&mut s, json!({"kind":"section","x":0,"y":0,"w":10,"h":10,"layout_grids":[]})).expect_err("grids");
    assert!(e.message.contains("frame only"));
    let tree = s.get_tree(&GetTreeParams { root: None, depth: Some(3), limit: None, cursor: None }).unwrap();
    assert_eq!(tree.rows.iter().find(|r| r.id == sec.id).map(|r| r.kind.as_str()), Some("section"));
}
