//! Wave 4, part 2: list_styles, create_style, update_style, delete_style and `style` on update.

use super::*;

fn call(s: &mut Session, tool: &str, args: serde_json::Value) -> serde_json::Value {
    let mut ctx = s.ctx();
    let out = call_tool(&mut ctx, Mode::Headless, tool, args);
    valid(s);
    assert!(!out.is_error, "{tool}: {}", out.text());
    serde_json::from_str(out.text()).unwrap()
}

fn call_err(s: &mut Session, tool: &str, args: serde_json::Value) -> String {
    let before = snapshot(s);
    let mut ctx = s.ctx();
    let out = call_tool(&mut ctx, Mode::Headless, tool, args);
    assert!(out.is_error, "{tool} should fail");
    assert_eq!(snapshot(s), before, "a failed call changes nothing");
    out.text().to_string()
}

fn fills(s: &mut Session, id: &str) -> Vec<String> {
    info(s, id).fills.iter().map(|f| serde_json::to_value(f).unwrap().as_str().unwrap().to_string()).collect()
}

#[test]
fn create_apply_update_and_delete_round_trip_with_undo() {
    let mut s = session();
    let (a, b) = (rect(&mut s, 0.0, 0.0), rect(&mut s, 100.0, 0.0));
    update(&mut s, json!({"id": a, "fill": "#FF0000"})).unwrap();
    // From a node's fill: the node is linked.
    let made = call(&mut s, "create_style", json!({"name": "Brand/Primary", "from": a, "slot": "fill"}));
    let sid = made["id"].as_str().unwrap().to_string();
    assert_eq!((made["kind"].as_str(), made["name"].as_str()), (Some("paint"), Some("Brand/Primary")));
    assert_eq!(serde_json::to_value(info(&mut s, &a).styles).unwrap()["fill"], sid);
    // Apply with update.
    let r = update(&mut s, json!({"id": b, "style": {"fill": sid}})).unwrap();
    assert!(r.changed);
    assert_eq!(fills(&mut s, &b), ["#FF0000"]);
    let listed = call(&mut s, "list_styles", json!({}));
    assert_eq!(listed["styles"][0]["paints"][0], "#FF0000");
    assert_eq!(listed["styles"][0]["used_by"], 2);
    assert_eq!(call(&mut s, "list_styles", json!({"kind": "text"}))["styles"].as_array().unwrap().len(), 0);
    // One update changes both nodes in one undo step.
    call(&mut s, "update_style", json!({"id": sid, "paints": ["#0000FF"]}));
    assert_eq!((fills(&mut s, &a), fills(&mut s, &b)), (vec!["#0000FF".to_string()], vec!["#0000FF".to_string()]));
    assert!(s.doc_summary().undo_label.is_some_and(|l| l.contains("Update style")));
    undo(&mut s, 1);
    assert_eq!((fills(&mut s, &a), fills(&mut s, &b)), (vec!["#FF0000".to_string()], vec!["#FF0000".to_string()]));
    assert!(s.doc_summary().undo_label.is_some_and(|l| !l.contains("Update style")), "the whole update was one step");
    // Rename and edit together are one step too.
    call(&mut s, "update_style", json!({"id": sid, "name": "Brand/Accent", "paints": ["#00FF00"]}));
    assert_eq!(call(&mut s, "list_styles", json!({}))["styles"][0]["name"], "Brand/Accent");
    undo(&mut s, 1);
    assert_eq!(call(&mut s, "list_styles", json!({}))["styles"][0]["name"], "Brand/Primary");
    // Detach with null; editing the style no longer reaches the node.
    update(&mut s, json!({"id": b, "style": {"fill": null}})).unwrap();
    assert!(info(&mut s, &b).styles.is_none());
    call(&mut s, "update_style", json!({"id": sid, "paints": ["#112233"]}));
    assert_eq!((fills(&mut s, &a), fills(&mut s, &b)), (vec!["#112233".to_string()], vec!["#FF0000".to_string()]));
    // Delete: values stay, links go.
    let del = call(&mut s, "delete_style", json!({"id": sid}));
    assert_eq!(del["detached"], 1);
    assert!(info(&mut s, &a).styles.is_none());
    assert_eq!(fills(&mut s, &a), ["#112233"]);
    assert!(call(&mut s, "list_styles", json!({}))["styles"].as_array().unwrap().is_empty());
    undo(&mut s, 1);
    assert_eq!(serde_json::to_value(info(&mut s, &a).styles).unwrap()["fill"], sid);
}

#[test]
fn styles_survive_save_and_reopen() {
    let dir = temp_dir();
    let path = dir.join("styles.rf");
    let mut s = Session::open(&path, true).unwrap();
    let a = rect(&mut s, 0.0, 0.0);
    update(&mut s, json!({"id": a, "effects": [{"type": "drop_shadow", "blur": 6}], "stroke": {"color": "#00FF00", "width": 2}})).unwrap();
    let shadow = call(&mut s, "create_style", json!({"name": "Shadow/Card", "from": a, "slot": "effect"}))["id"].as_str().unwrap().to_string();
    let stroke = call(&mut s, "create_style", json!({"name": "Line", "from": a, "slot": "stroke"}))["id"].as_str().unwrap().to_string();
    let text = call(&mut s, "create_style", json!({"name": "Type/Body", "text": {"font_size": 14, "weight": 500, "line_height": "150%"}}));
    s.save().unwrap();
    let mut back = Session::open(&path, false).unwrap();
    let listed = call(&mut back, "list_styles", json!({}));
    assert_eq!(listed["styles"].as_array().unwrap().len(), 3);
    let by = |name: &str| listed["styles"].as_array().unwrap().iter().find(|s| s["name"] == name).unwrap().clone();
    assert_eq!(by("Type/Body")["text"], json!({"font_size": 14.0, "weight": 500, "line_height": "150%"}));
    assert_eq!(by("Type/Body")["id"], text["id"]);
    assert_eq!(by("Shadow/Card")["effects"][0]["type"], "drop_shadow");
    assert_eq!(by("Line")["paints"][0], "#00FF00");
    let n = info(&mut back, &a);
    let st = serde_json::to_value(n.styles).unwrap();
    assert_eq!((st["effect"].as_str(), st["stroke"].as_str()), (Some(shadow.as_str()), Some(stroke.as_str())));
}

#[test]
fn text_styles_apply_to_text_and_merge_on_update() {
    let mut s = session();
    let t = create(&mut s, json!({"kind":"text","x":0,"y":0,"text":{"content":"Hello","font_size":20}})).unwrap().id;
    let r = rect(&mut s, 0.0, 50.0);
    let id = call(&mut s, "create_style", json!({"name": "Type/Title", "from": t, "slot": "text"}))["id"].as_str().unwrap().to_string();
    let t2 = create(&mut s, json!({"kind":"text","x":0,"y":100,"text":{"content":"World","font_size":10}})).unwrap().id;
    update(&mut s, json!({"id": t2, "style": {"text": id}})).unwrap();
    assert_eq!(info(&mut s, &t2).text.unwrap().font_size, 20.0);
    // Only the fields given change; both texts follow and their boxes are re-measured.
    let before = info(&mut s, &t2).w;
    call(&mut s, "update_style", json!({"id": id, "text": {"font_size": 40, "weight": 700}}));
    for n in [&t, &t2] {
        let i = info(&mut s, n);
        let tx = i.text.unwrap();
        assert_eq!((tx.font_size, tx.weight, tx.family.as_str()), (40.0, 700, ""));
    }
    assert!(info(&mut s, &t2).w > before * 1.5, "auto width box re-measured");
    // Editing the text by hand detaches; a text style cannot go on a rectangle.
    update(&mut s, json!({"id": t2, "text": {"font_size": 12}})).unwrap();
    assert!(info(&mut s, &t2).styles.is_none());
    let e = call_err(&mut s, "update", json!({"id": r, "style": {"text": id}}));
    assert!(e.contains("text"), "{e}");
}

#[test]
fn errors_say_how_to_fix_the_call_and_change_nothing() {
    let mut s = session();
    let a = rect(&mut s, 0.0, 0.0);
    update(&mut s, json!({"id": a, "fill": "#FF0000"})).unwrap();
    let sid = call(&mut s, "create_style", json!({"name": "Red", "from": a, "slot": "fill"}))["id"].as_str().unwrap().to_string();
    for (tool, args, needle) in [
        ("create_style", json!({"name": "", "paints": ["#000000"]}), "name"),
        ("create_style", json!({"name": "x"}), "nothing to make"),
        ("create_style", json!({"name": "x", "from": a}), "together"),
        ("create_style", json!({"name": "x", "from": a, "slot": "fill", "paints": ["#000000"]}), "combined"),
        ("create_style", json!({"name": "x", "paints": ["#000000"], "text": {"font_size": 12}}), "one kind"),
        ("create_style", json!({"name": "x", "from": a, "slot": "text"}), "text"),
        ("create_style", json!({"name": "x", "from": a, "slot": "effect"}), "effect"),
        ("create_style", json!({"name": "x", "paints": []}), "fill values"),
        ("create_style", json!({"name": "x", "text": {"font_size": 0}}), "font_size"),
        ("update_style", json!({"id": "1:9999", "name": "x"}), "no such style"),
        ("update_style", json!({"id": "nope", "name": "x"}), "malformed"),
        ("update_style", json!({"id": sid}), "nothing to update"),
        ("update_style", json!({"id": sid, "text": {"font_size": 12}}), "kind paint"),
        ("update_style", json!({"id": sid, "paints": ["#000000"], "effects": []}), "one kind"),
        ("update_style", json!({"id": sid, "name": "n".repeat(300)}), "name"),
        ("delete_style", json!({"id": "1:9999"}), "no such style"),
        ("update", json!({"id": a, "style": {"fill": "1:9999"}}), "no such style"),
        ("update", json!({"id": a, "style": {"fill": sid}, "fill": "#00FF00"}), "both given"),
        ("update", json!({"id": a, "style": {"effect": sid}}), "effect"),
        ("update", json!({"id": a, "style": {"bogus": sid}}), "bogus"),
    ] {
        let e = call_err(&mut s, tool, args);
        assert!(e.contains(needle), "{tool}: expected {needle:?} in {e}");
        assert!(e.contains("hint"), "{e}");
    }
}

#[test]
fn style_tools_are_listed_with_hints_and_style_works_in_batch() {
    let tools = list_tools(Mode::Live);
    for (name, read_only) in [("list_styles", true), ("create_style", false), ("update_style", false), ("delete_style", false)] {
        let t = tools.iter().find(|t| t.name == name).unwrap_or_else(|| panic!("{name} listed"));
        assert_eq!(t.annotations.read_only_hint, read_only, "{name}");
        assert_eq!(t.input_schema["type"], "object");
        assert!(t.description.len() > 40);
    }
    let update = tools.iter().find(|t| t.name == "update").unwrap();
    assert!(update.input_schema["properties"].get("style").is_some());
    let mut s = session();
    let (a, b) = (rect(&mut s, 0.0, 0.0), rect(&mut s, 0.0, 50.0));
    update_node_fill(&mut s, &a);
    let sid = call(&mut s, "create_style", json!({"name": "Red", "from": a, "slot": "fill"}))["id"].as_str().unwrap().to_string();
    let r = batch(&mut s, json!({"label": "apply", "ops": [{"tool": "update", "params": {"id": b, "style": {"fill": sid}}}, {"tool": "update", "params": {"id": a, "opacity": 0.5}}]}));
    assert!(r.is_ok(), "{r:?}");
    assert_eq!(fills(&mut s, &b), ["#FF0000"]);
    undo(&mut s, 1);
    assert_ne!(fills(&mut s, &b), ["#FF0000"], "the whole batch is one step");
}

fn update_node_fill(s: &mut Session, id: &str) {
    update(s, json!({"id": id, "fill": "#FF0000"})).unwrap();
}

#[test]
fn a_locked_node_cannot_be_restyled() {
    let mut s = session();
    let (a, b) = (rect(&mut s, 0.0, 0.0), rect(&mut s, 0.0, 50.0));
    update_node_fill(&mut s, &a);
    let sid = call(&mut s, "create_style", json!({"name": "Red", "from": a, "slot": "fill"}))["id"].as_str().unwrap().to_string();
    update(&mut s, json!({"id": b, "locked": true})).unwrap();
    let e = call_err(&mut s, "update", json!({"id": b, "style": {"fill": sid}}));
    assert!(e.contains("locked"), "{e}");
}
