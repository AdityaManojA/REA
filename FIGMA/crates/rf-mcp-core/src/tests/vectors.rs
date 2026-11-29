use super::*;

fn ellipse(s: &mut Session, x: f64) -> String {
    create(s, json!({"kind":"ellipse","x":x,"y":0,"w":100,"h":100,"fill":"#ff0000"})).unwrap().id
}

#[test]
fn boolean_replaces_the_inputs_and_is_one_step() {
    let mut s = session();
    let (a, b) = (ellipse(&mut s, 0.0), ellipse(&mut s, 50.0));
    let before = snapshot(&s);
    let out = call_tool(&mut s.ctx(), Mode::Headless, "boolean", json!({"op":"union","ids":[a, b]}));
    assert!(!out.is_error, "{}", out.text());
    let v: serde_json::Value = serde_json::from_str(out.text()).unwrap();
    let id = v["id"].as_str().unwrap().to_string();
    assert_eq!(v["name"], "Union");
    assert!((v["bounds"]["w"].as_f64().unwrap() - 150.0).abs() < 0.1, "{v}");
    let n = info(&mut s, &id);
    assert_eq!((n.kind.as_str(), n.fills.len()), ("vector", 1));
    assert!(s.get_nodes(&IdsParams { ids: vec![a.clone()] }).is_err(), "the inputs are gone");
    valid(&s);
    assert_eq!(undo(&mut s, 1).done, 1);
    assert_eq!(snapshot(&s), before, "one undo step");
    // Refusals change nothing.
    let t = create(&mut s, json!({"kind":"text","x":0,"y":200,"text":{"content":"t"}})).unwrap().id;
    let before = snapshot(&s);
    let one = s.ctx().boolean(&BooleanParams { op: BooleanOp::Union, ids: vec![a.clone()] });
    rejected(&s, &before, one, "2..=");
    let text = s.ctx().boolean(&BooleanParams { op: BooleanOp::Intersect, ids: vec![a.clone(), t] });
    rejected(&s, &before, text, "Text");
    let far = ellipse(&mut s, 500.0);
    let before = snapshot(&s);
    let empty = s.ctx().boolean(&BooleanParams { op: BooleanOp::Intersect, ids: vec![a, far] });
    rejected(&s, &before, empty, "empty");
}

#[test]
fn mask_on_update_and_get() {
    let mut s = session();
    let ab = artboard(&mut s);
    let m = ellipse(&mut s, 0.0);
    assert!(!info(&mut s, &m).mask);
    let out = s.get_nodes(&IdsParams { ids: vec![m.clone()] }).unwrap();
    assert!(!serde_json::to_string(&out).unwrap().contains("\"mask\""), "listed only when true");
    update(&mut s, json!({"id":m,"mask":true})).unwrap();
    assert!(info(&mut s, &m).mask);
    assert_eq!(undo(&mut s, 1).done, 1);
    assert!(!info(&mut s, &m).mask);
    // Through a batch too, and refused on what has no outline.
    batch(&mut s, json!({"label":"mask","ops":[{"tool":"update","params":{"id":m,"mask":true}}]})).unwrap();
    assert!(info(&mut s, &m).mask);
    let before = snapshot(&s);
    let r = update(&mut s, json!({"id":ab,"mask":true}));
    rejected(&s, &before, r, "Artboards");
    let line = create(&mut s, json!({"kind":"line","x1":0,"y1":0,"x2":50,"y2":0})).unwrap().id;
    let before = snapshot(&s);
    let r = update(&mut s, json!({"id":line,"mask":true}));
    rejected(&s, &before, r, "mask");
}
