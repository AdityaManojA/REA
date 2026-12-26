//! Wave 5: the inspect and export_code tools; `handoff` in get_nodes and update.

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

#[test]
fn inspect_measures_and_writes_css() {
    let mut s = session();
    let ab = artboard(&mut s);
    let row = create(
        &mut s,
        json!({"kind":"frame","parent":ab,"x":20,"y":30,"w":200,"h":60,"fill":"#FFFFFF"}),
    )
    .unwrap()
    .id;
    update(
        &mut s,
        json!({"id":row,"layout":{"gap":12,"padding":[16,8,16,8],"cross_align":"center"}}),
    )
    .unwrap();
    let a = create(
        &mut s,
        json!({"kind":"rect","parent":row,"x":0,"y":0,"w":40,"h":20,"fill":"#FF000080"}),
    )
    .unwrap()
    .id;
    let b = create(
        &mut s,
        json!({"kind":"rect","parent":row,"x":0,"y":0,"w":40,"h":20}),
    )
    .unwrap()
    .id;
    let tools: Vec<&str> = list_tools(Mode::Headless).iter().map(|t| t.name).collect();
    assert!(tools.contains(&"inspect") && tools.contains(&"export_code"));
    assert!(is_read_only("inspect"));
    let r = call(&mut s, "inspect", json!({"id":row}));
    assert_eq!(
        (r["position"]["x"].as_f64(), r["position"]["y"].as_f64()),
        (Some(20.0), Some(30.0)),
        "{r}"
    );
    assert_eq!(r["position"]["frame"], json!(ab));
    assert_eq!(r["auto_layout"]["gap"], json!(12.0));
    assert_eq!(r["auto_layout"]["measured_gaps"], json!([12.0]));
    let css = r["css"].as_str().unwrap();
    assert!(
        css.contains("display: flex;")
            && css.contains("gap: 12px;")
            && css.contains("padding: 8px 16px 8px 16px;"),
        "{css}"
    );
    let r = call(
        &mut s,
        "inspect",
        json!({"id":a,"other":b,"color_format":"rgb","unit":"rem"}),
    );
    assert_eq!(
        r["colours"][0],
        json!({"role":"fill","value":"rgba(255, 0, 0, 0.5)"})
    );
    assert_eq!(r["distances"]["right"], json!(12.0), "{r}");
    assert_eq!(r["distances"]["inside"], json!(false));
    assert!(r["css"].as_str().unwrap().contains("width: 2.5rem;"), "{r}");
    let e = call_err(&mut s, "inspect", json!({"id":"9:9"}));
    assert!(e.contains("unknown id"), "{e}");
}

#[test]
fn export_code_returns_and_writes_the_page() {
    let mut s = session();
    let ab = artboard(&mut s);
    create(
        &mut s,
        json!({"kind":"text","parent":ab,"x":10,"y":10,"text":{"content":"Hello <b>"}}),
    )
    .unwrap();
    create(
        &mut s,
        json!({"kind":"star","parent":ab,"x":100,"y":10,"w":20,"h":20,"fill":"#000000"}),
    )
    .unwrap();
    let r = call(&mut s, "export_code", json!({"id":ab}));
    let html = r["html"].as_str().unwrap();
    assert!(
        html.contains("Hello &lt;b&gt;</p>")
            && html.contains("<img class=\"star-1\" src=\"assets/star-1.svg\""),
        "{html}"
    );
    assert!(r["css"].as_str().unwrap().contains(".artboard {"));
    assert_eq!(r["assets"], json!(["assets/star-1.svg"]));
    assert!(r["notes"][0].as_str().unwrap().contains("SVG"));
    assert!(r.get("written").is_none());
    let dir = s.path().parent().unwrap().to_path_buf();
    std::fs::create_dir_all(dir.join("web")).unwrap();
    let r = call(&mut s, "export_code", json!({"id":ab,"folder":"web"}));
    assert_eq!(r["written"].as_array().unwrap().len(), 3);
    assert!(dir.join("web/index.html").exists() && dir.join("web/assets/star-1.svg").exists());
    for bad in ["../out", "/tmp", "missing"] {
        call_err(&mut s, "export_code", json!({"id":ab,"folder":bad}));
    }
    // React + Tailwind: JSX in `html`, a component file written.
    let r = call(&mut s, "export_code", json!({"id":ab,"format":"react","folder":"web"}));
    let jsx = r["html"].as_str().unwrap();
    assert!(jsx.contains("export default function Artboard()") && jsx.contains("className=\""), "{jsx}");
    assert!(dir.join("web/Artboard.jsx").exists());
}

#[test]
fn handoff_through_update_and_get_nodes() {
    let mut s = session();
    let ab = artboard(&mut s);
    let r = rect(&mut s, 10.0, 10.0);
    assert!(
        serde_json::to_value(info(&mut s, &r))
            .unwrap()
            .get("handoff")
            .is_none(),
        "nothing to show"
    );
    assert_eq!(
        serde_json::to_value(info(&mut s, &ab)).unwrap()["handoff"],
        json!({"ready":"not_ready"})
    );
    let h = json!({"annotations":[{"text":"Brand colour","properties":["fill"]}],"links":[{"title":"Ticket","url":"https://example.com/t/1"}]});
    update(&mut s, json!({"id":r,"handoff":h})).unwrap();
    assert_eq!(
        serde_json::to_value(info(&mut s, &r)).unwrap()["handoff"],
        h
    );
    update(&mut s, json!({"id":ab,"handoff":{"ready":true}})).unwrap();
    assert_eq!(
        serde_json::to_value(info(&mut s, &ab)).unwrap()["handoff"]["ready"],
        json!("ready")
    );
    update(&mut s, json!({"id":r,"opacity":0.5})).unwrap();
    assert_eq!(
        serde_json::to_value(info(&mut s, &ab)).unwrap()["handoff"]["ready"],
        json!("changed")
    );
    let e = call_err(&mut s, "update", json!({"id":r,"handoff":{"ready":true}}));
    assert!(
        e.contains("top-level frames") || e.contains("directly on a page"),
        "{e}"
    );
    let e = call_err(
        &mut s,
        "update",
        json!({"id":r,"handoff":{"links":[{"url":"javascript:alert(1)"}]}}),
    );
    assert!(e.contains("invalid dev link"), "{e}");
    call_err(
        &mut s,
        "update",
        json!({"id":r,"handoff":{"annotations":[{"text":"x","properties":["colour"]}]}}),
    );
    // One undo step each.
    undo(&mut s, 2);
    assert_eq!(
        serde_json::to_value(info(&mut s, &ab)).unwrap()["handoff"]["ready"],
        json!("not_ready")
    );
    undo(&mut s, 1);
    assert!(serde_json::to_value(info(&mut s, &r))
        .unwrap()
        .get("handoff")
        .is_none());
}
