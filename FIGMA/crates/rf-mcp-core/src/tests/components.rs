//! Wave 4, part 3: create_component, create_instance, detach; `component` and `overrides` in
//! get_nodes; overrides through update; refused structure edits inside an instance.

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

fn component(s: &mut Session, id: &str) -> serde_json::Value {
    serde_json::to_value(info(s, id)).unwrap()["component"].clone()
}

fn overrides(s: &mut Session, id: &str) -> serde_json::Value {
    serde_json::to_value(info(s, id)).unwrap().get("overrides").cloned().unwrap_or(json!([]))
}

fn fill(s: &mut Session, id: &str) -> String {
    serde_json::to_value(&info(s, id).fills[0]).unwrap().as_str().unwrap().to_string()
}

#[test]
fn components_and_instances_round_trip_through_the_tools() {
    let mut s = session();
    let names: Vec<&str> = list_tools(Mode::Headless).iter().map(|t| t.name).collect();
    for t in ["create_component", "create_instance", "detach"] {
        assert!(names.contains(&t), "{t}");
    }
    let r = rect(&mut s, 10.0, 10.0);
    update(&mut s, json!({"id": r, "fill": "#FF0000"})).unwrap();
    // Wrapping a layer makes a new frame the main component.
    let main = call(&mut s, "create_component", json!({"ids": [r]}));
    let m = main["id"].as_str().unwrap().to_string();
    assert_eq!(main["children"], json!([r]));
    assert_eq!(component(&mut s, &m), json!({"role": "main"}));
    assert!(serde_json::to_value(info(&mut s, &r)).unwrap().get("component").is_none());
    // Two instances.
    let a = call(&mut s, "create_instance", json!({"main": m, "x": 500, "y": 100}));
    let b = call(&mut s, "create_instance", json!({"main": m}));
    let (a, b) = (a["id"].as_str().unwrap().to_string(), b["children"][0].as_str().unwrap().to_string());
    assert_eq!(component(&mut s, &a), json!({"role": "instance", "main": m}));
    let al = info(&mut s, &a).children[0].clone();
    assert_eq!(component(&mut s, &al), json!({"role": "instance_layer", "origin": r}));
    let ib = info(&mut s, &a);
    assert_eq!((ib.x + ib.w / 2.0, ib.y + ib.h / 2.0), (500.0, 100.0));
    // An override on one instance's layer; the main's next change reaches only the other.
    update(&mut s, json!({"id": al, "fill": "#00FF00"})).unwrap();
    assert_eq!(overrides(&mut s, &al), json!(["fills"]));
    update(&mut s, json!({"id": r, "fill": "#0000FF", "opacity": 0.5})).unwrap();
    assert_eq!((fill(&mut s, &al), info(&mut s, &al).opacity), ("#00FF00".to_string(), 0.5));
    assert_eq!(fill(&mut s, &b), "#0000FF");
    // One undo step for the propagation.
    undo(&mut s, 1);
    assert_eq!((fill(&mut s, &b), info(&mut s, &b).opacity), ("#FF0000".to_string(), 1.0));
    // Instance size is an override.
    update(&mut s, json!({"id": a, "w": 120})).unwrap();
    assert_eq!(overrides(&mut s, &a), json!(["size"]));
    // Structure edits inside an instance are refused with the reason.
    let e = call_err(&mut s, "delete", json!({"ids": [al]}));
    assert!(e.contains("inside an instance"), "{e}");
    let e = call_err(&mut s, "create", json!({"kind": "rect", "parent": a, "x": 0, "y": 0, "w": 5, "h": 5}));
    assert!(e.contains("inside an instance"), "{e}");
    // Detach: a plain frame and layer, same look.
    let d = call(&mut s, "detach", json!({"ids": [a]}));
    assert_eq!(d["ids"], json!([a]));
    assert!(serde_json::to_value(info(&mut s, &a)).unwrap().get("component").is_none());
    assert_eq!(fill(&mut s, &al), "#00FF00");
    let e = call_err(&mut s, "detach", json!({"ids": [r]}));
    assert!(e.contains("instance"), "{e}");
    let e = call_err(&mut s, "create_instance", json!({"main": r}));
    assert!(e.contains("not a main component"), "{e}");
    // Saved and opened again: everything kept.
    let text = rf_io::document_to_string(s.doc()).unwrap();
    assert_eq!(&rf_io::document_from_str(&text).unwrap(), s.doc());
}
