//! Wave 6: `prototype` in get_nodes and update; the flows and presenter_settings tools.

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

/// Two screens and a button on the first: (a, b, button).
fn screens(s: &mut Session) -> (String, String, String) {
    let a = artboard(s);
    let b = create(s, json!({"kind":"frame","x":1000,"y":0,"w":300,"h":500}))
        .unwrap()
        .id;
    let button = create(
        s,
        json!({"kind":"rect","parent":a,"x":10,"y":10,"w":50,"h":20}),
    )
    .unwrap()
    .id;
    (a, b, button)
}

#[test]
fn interactions_overflow_and_scroll_are_read_and_written() {
    let mut s = session();
    let (a, b, button) = screens(&mut s);
    let nav = json!({"trigger":{"type":"click"},"actions":[{"type":"navigate","to":b,"transition":{"kind":"push","direction":"left","duration_ms":400}}]});
    call(
        &mut s,
        "update",
        json!({"id":button,"prototype":{"interactions":[nav],"scroll":"fixed"}}),
    );
    call(
        &mut s,
        "update",
        json!({"id":a,"prototype":{"overflow":"vertical"}}),
    );
    let r = call(&mut s, "get_nodes", json!({"ids":[button, a]}));
    let p = &r["nodes"][0]["prototype"];
    assert_eq!(p["interactions"][0]["actions"][0]["to"], json!(b), "{p}");
    assert_eq!(
        p["interactions"][0]["actions"][0]["transition"]["easing"]["type"],
        json!("ease_out"),
        "defaults filled in"
    );
    assert_eq!(p["scroll"], json!("fixed"));
    assert_eq!(r["nodes"][1]["prototype"]["overflow"], json!("vertical"));
    // Clear errors, nothing changed.
    let to_self = json!({"trigger":{"type":"click"},"actions":[{"type":"navigate","to":button,"transition":{"kind":"instant"}}]});
    assert!(call_err(
        &mut s,
        "update",
        json!({"id":button,"prototype":{"interactions":[to_self]}})
    )
    .contains("top-level frame"));
    let bad_shape = json!({"trigger":{"type":"tap"},"actions":[]});
    assert!(call_err(
        &mut s,
        "update",
        json!({"id":button,"prototype":{"interactions":[bad_shape]}})
    )
    .contains("interaction 0"));
    let bad_id = json!({"trigger":{"type":"click"},"actions":[{"type":"navigate","to":"x","transition":{"kind":"instant"}}]});
    assert!(call_err(
        &mut s,
        "update",
        json!({"id":button,"prototype":{"interactions":[bad_id]}})
    )
    .contains("malformed id"));
    assert!(call_err(
        &mut s,
        "update",
        json!({"id":button,"prototype":{"overflow":"both"}})
    )
    .contains("Only frames scroll"));
    // Expressions are checked with the presenter's parser.
    call(
        &mut s,
        "set_variable",
        json!({"collection":"State","name":"count","type":"number","value":0}),
    );
    let list = call(&mut s, "list_variables", json!({}));
    let var = list["collections"][0]["variables"][0]["id"].clone();
    let set = |v: &str| json!({"trigger":{"type":"click"},"actions":[{"type":"set_variable","variable":var,"value":v}]});
    call(
        &mut s,
        "update",
        json!({"id":button,"prototype":{"interactions":[set("count + 1")]}}),
    );
    assert!(call_err(
        &mut s,
        "update",
        json!({"id":button,"prototype":{"interactions":[set("count +")]}})
    )
    .contains("Expression"));
    // A deleted destination is reported as missing.
    call(
        &mut s,
        "update",
        json!({"id":button,"prototype":{"interactions":[nav]}}),
    );
    call(&mut s, "delete", json!({"ids":[b]}));
    let r = call(&mut s, "get_nodes", json!({"ids":[button]}));
    assert_eq!(r["nodes"][0]["prototype"]["missing"], json!([b]));
}

#[test]
fn flows_and_presenter_settings() {
    let mut s = session();
    let (a, b, button) = screens(&mut s);
    let tools: Vec<&str> = list_tools(Mode::Headless).iter().map(|t| t.name).collect();
    assert!(tools.contains(&"flows") && tools.contains(&"presenter_settings"));
    assert_eq!(call(&mut s, "flows", json!({}))["flows"], json!([]));
    call(&mut s, "flows", json!({"action":"add","start":a}));
    let r = call(
        &mut s,
        "flows",
        json!({"action":"add","start":b,"name":"Checkout","description":"Pay"}),
    );
    assert_eq!(r["flows"][0]["name"], json!("Flow 1"));
    assert_eq!(
        r["flows"][1],
        json!({"name":"Checkout","start":b,"start_name":r["flows"][1]["start_name"],"description":"Pay"})
    );
    assert!(
        call_err(&mut s, "flows", json!({"action":"add","start":button}))
            .contains("top-level frame")
    );
    assert!(
        call_err(&mut s, "flows", json!({"action":"rename","index":0})).contains("name is needed")
    );
    call(
        &mut s,
        "flows",
        json!({"action":"rename","index":0,"name":"Main"}),
    );
    call(
        &mut s,
        "flows",
        json!({"action":"set_start","index":0,"start":b}),
    );
    let r = call(&mut s, "flows", json!({"action":"remove","index":1}));
    assert_eq!(
        (
            r["flows"][0]["name"].as_str(),
            r["flows"][0]["start"].clone()
        ),
        (Some("Main"), json!(b))
    );
    let r = call(
        &mut s,
        "presenter_settings",
        json!({"device":"Phone","background":"#101010"}),
    );
    assert_eq!(r["device"], json!("Phone"));
    assert_eq!(r["background"], json!("#101010"));
    assert_eq!(r["hotspot_hints"], json!(true));
    assert!(
        call_err(&mut s, "presenter_settings", json!({"device":"Watch"}))
            .contains("unknown device")
    );
    let r = call(&mut s, "presenter_settings", json!({"device":null}));
    assert_eq!(r["device"], json!(null));
    let r = call(&mut s, "presenter_settings", json!({"reset":true}));
    assert_eq!(
        (r["background"].clone(), r["hotspot_hints"].clone()),
        (json!(null), json!(true))
    );
}
