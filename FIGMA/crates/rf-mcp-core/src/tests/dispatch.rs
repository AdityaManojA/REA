//! `call_tool` / `list_tools`: every tool through the dispatcher, a fake host with a view,
//! untitled documents, the label prefix and the user-busy refusal.

use super::*;

/// A host with a canvas view whose rendering is fake (no GPU in CI).
struct FakeHost {
    view: rf_scene::Viewport,
    renders: u32,
}

impl Host for FakeHost {
    fn render_rgba(&mut self, _doc: &Document, _page: NodeId, b: Rect, scale: f64, max: u32) -> ToolResult<(Vec<u8>, u32, u32, f64)> {
        self.renders += 1;
        let (w, h, s) = render::image_size(b, scale, max);
        Ok((vec![255; (w * h * 4) as usize], w, h, s))
    }

    fn view(&mut self) -> Option<ViewHost<'_>> {
        let fit = |b: Rect, c: Rect| Some(rf_scene::Viewport { pan: Vec2::new(c.x0 - b.x0, c.y0 - b.y0), zoom: 1.0 });
        Some(ViewHost { view: &mut self.view, canvas: Rect::new(100.0, 50.0, 900.0, 650.0), fit })
    }
}

fn host() -> FakeHost {
    FakeHost { view: rf_scene::Viewport { pan: Vec2::new(100.0, 50.0), zoom: 1.0 }, renders: 0 }
}

fn json_of(out: &ToolOutput) -> serde_json::Value {
    assert!(!out.is_error, "{}", out.text());
    serde_json::from_str(out.text()).unwrap()
}

#[test]
fn list_tools_names_schemas_and_modes() {
    let headless: Vec<&str> = list_tools(Mode::Headless).iter().map(|t| t.name).collect();
    let live: Vec<&str> = list_tools(Mode::Live).iter().map(|t| t.name).collect();
    // 22 core tools (24 live) plus whatever the wave-4 tool groups offer.
    let grouped: usize = [crate::layout::tools, crate::styles::tools, crate::components::tools, crate::variables::tools, crate::inspect::tools, crate::prototype::tools, crate::present::tools, crate::figma::tools, crate::html::tools, crate::library::tools, crate::scripts::tools]
        .iter()
        .map(|tools| tools(Mode::Headless).len())
        .sum();
    assert_eq!(headless.len(), 22 + grouped);
    // The command registry's two tools are the app's, live only.
    assert_eq!(live.len(), 24 + grouped + 2);
    assert!(live.contains(&"list_commands") && live.contains(&"run_command") && !headless.contains(&"run_command"));
    assert!(live.ends_with(&["get_viewport", "set_viewport"]) && !headless.contains(&"get_viewport"));
    for t in list_tools(Mode::Live) {
        assert_eq!(t.input_schema["type"], "object", "{}", t.name);
        assert!(t.input_schema.get("title").is_none());
        assert_eq!(t.annotations.read_only_hint, is_read_only(t.name), "{}", t.name);
        assert!(t.description.len() < 900, "{}: {} chars", t.name, t.description.len());
    }
    let create = list_tools(Mode::Headless).into_iter().find(|t| t.name == "create").unwrap();
    assert_eq!(create.input_schema["properties"]["kind"]["$ref"], "#/$defs/CreateKind");
}

#[test]
fn every_tool_runs_through_the_dispatcher() {
    let dir = temp_dir();
    let mut s = Session::open(&dir.join("d.rf"), true).unwrap();
    std::fs::write(dir.join("i.svg"), r#"<svg xmlns="http://www.w3.org/2000/svg"><rect width="5" height="5"/></svg>"#).unwrap();
    let mut h = host();
    let path = s.path().to_path_buf();
    let mut ctx = Ctx::new(&mut s.ed, Some(&path), &mut h);
    let mut call = |name: &str, args: serde_json::Value| call_tool(&mut ctx, Mode::Live, name, args);
    let made = json_of(&call("create", json!({"kind":"rect","x":10,"y":10,"w":20,"h":20})));
    let id = made["id"].as_str().unwrap().to_string();
    let calls = [
        ("doc_summary", json!({})),
        ("get_tree", json!({})),
        ("get_nodes", json!({"ids":[id]})),
        ("get_selection", serde_json::Value::Null),
        ("set_selection", json!({"ids":[id]})),
        ("update", json!({"id":id,"x":30})),
        ("arrange", json!({"ids":[id],"dx":1})),
        ("duplicate", json!({"ids":[id]})),
        ("batch", json!({"label":"Two","ops":[{"tool":"create","params":{"kind":"ellipse","x":0,"y":0,"w":5,"h":5}}]})),
        ("undo_redo", json!({"action":"undo"})),
        ("export_png", json!({"path":"a.png"})),
        ("export", json!({"format":"svg","path":"a.svg"})),
        ("import_svg", json!({"path":"i.svg"})),
        ("list_pages", json!({})),
        ("add_page", json!({"name":"Second"})),
        ("set_page", json!({"id": "1:1"})),
        ("get_viewport", json!({})),
        ("set_viewport", json!({"fit":"all"})),
        ("delete", json!({"ids":[id]})),
        ("save", json!({})),
    ];
    for (name, args) in calls {
        let out = call(name, args);
        // set_page to "1:1" may not be a page id in this document: a tool error is fine.
        assert!(!out.is_error || name == "set_page", "{name}: {}", out.text());
    }
    let r = call("render", json!({"scale":0.5}));
    assert!(!r.is_error, "{}", r.text());
    assert!(matches!(&r.content[0], Content::Png(p) if p.starts_with(b"\x89PNG")));
    assert!(r.text().starts_with("rendered"), "{}", r.text());
    // Unknown tool, malformed arguments, unknown fields: tool errors with hints.
    for (name, args) in [("nope", json!({})), ("create", json!({"kind":"blob"})), ("doc_summary", json!({"x":1})), ("get_tree", json!([1]))] {
        let out = call(name, args);
        assert!(out.is_error && out.text().contains("hint:"), "{name}: {}", out.text());
    }
    drop(ctx);
    assert!(h.renders >= 2, "render and export_png use the host");
    assert!(dir.join("a.png").exists() && dir.join("a.svg").exists());
}

#[test]
fn headless_mode_has_no_view_tools() {
    let mut s = session();
    let out = call_tool(&mut s.ctx(), Mode::Headless, "get_viewport", json!({}));
    assert!(out.is_error && out.text().contains("unknown tool"));
    let mut ed = Editor::new(new_document());
    let mut h = Headless::default();
    let out = call_tool(&mut Ctx::new(&mut ed, None, &mut h), Mode::Live, "get_viewport", json!({}));
    assert!(out.is_error && out.text().contains("running app"), "{}", out.text());
}

#[test]
fn untitled_documents_refuse_file_tools_with_a_save_first_hint() {
    let dir = temp_dir();
    std::fs::write(dir.join("p.png"), b"x").unwrap();
    let mut ed = Editor::new(new_document());
    let mut h = host();
    let mut ctx = Ctx::new(&mut ed, None, &mut h);
    let file_tools = [
        ("save", json!({})),
        ("export_png", json!({"path":"a.png"})),
        ("export", json!({"format":"png","path":"a.png"})),
        ("import_svg", json!({"path":"a.svg"})),
        ("create", json!({"kind":"rect","x":0,"y":0,"w":5,"h":5,"fill":{"type":"image","image_path":"p.png"}})),
    ];
    for (name, args) in file_tools {
        let out = call_tool(&mut ctx, Mode::Live, name, args);
        assert!(out.is_error, "{name}");
        assert!(out.text().contains("not been saved yet") && out.text().contains("save the document"), "{name}: {}", out.text());
    }
    // Everything else works on an untitled document.
    assert_eq!(json_of(&call_tool(&mut ctx, Mode::Live, "doc_summary", json!({})))["file"], "Untitled");
    assert!(!call_tool(&mut ctx, Mode::Live, "create", json!({"kind":"rect","x":0,"y":0,"w":5,"h":5})).is_error);
    assert!(!call_tool(&mut ctx, Mode::Live, "render", json!({})).is_error);
}

#[test]
fn label_prefix_and_user_busy() {
    let mut ed = Editor::new(new_document());
    let mut h = host();
    {
        let mut ctx = Ctx::new(&mut ed, None, &mut h).with_label_prefix("Assistant: ");
        let out = call_tool(&mut ctx, Mode::Live, "batch", json!({"label":"Card","ops":[{"tool":"create","params":{"kind":"rect","x":0,"y":0,"w":5,"h":5}}]}));
        assert!(!out.is_error, "{}", out.text());
        assert_eq!(json_of(&out)["label"], "Card");
    }
    assert_eq!(ed.undo_label(), Some("Assistant: Card"));
    let n = ed.doc().len();
    let mut ctx = Ctx::new(&mut ed, None, &mut h).with_user_busy(true);
    for (name, args) in [("create", json!({"kind":"rect","x":0,"y":0,"w":5,"h":5})), ("set_page", json!({"id":"1:1"}))] {
        let out = call_tool(&mut ctx, Mode::Live, name, args);
        assert!(out.is_error, "{name}");
    }
    let out = call_tool(&mut ctx, Mode::Live, "create", json!({"kind":"rect","x":0,"y":0,"w":5,"h":5}));
    assert!(out.text().contains("dragging") && out.text().contains("retry"), "{}", out.text());
    assert!(!call_tool(&mut ctx, Mode::Live, "doc_summary", json!({})).is_error, "reads still work");
    drop(ctx);
    assert_eq!(ed.doc().len(), n);
}

#[test]
fn viewport_tools_read_and_move_the_view() {
    let mut ed = Editor::new(new_document());
    let mut h = host();
    let mut ctx = Ctx::new(&mut ed, None, &mut h);
    let v = json_of(&call_tool(&mut ctx, Mode::Live, "get_viewport", json!({})));
    assert_eq!(v["visible"], json!({"x":0.0,"y":0.0,"w":800.0,"h":600.0}));
    assert_eq!((v["zoom"].as_f64(), v["canvas_w"].as_f64()), (Some(1.0), Some(800.0)));
    let v = json_of(&call_tool(&mut ctx, Mode::Live, "set_viewport", json!({"x":1000,"y":500,"zoom":2})));
    assert_eq!(v["visible"], json!({"x":800.0,"y":350.0,"w":400.0,"h":300.0}));
    for bad in [json!({}), json!({"fit":"all","x":1}), json!({"zoom":1000}), json!({"fit":"some"}), json!({"fit":["9:9"]})] {
        assert!(call_tool(&mut ctx, Mode::Live, "set_viewport", bad.clone()).is_error, "{bad}");
    }
}

#[test]
fn page_tools_list_switch_and_add() {
    let mut ed = Editor::new(new_document());
    let mut h = host();
    let mut ctx = Ctx::new(&mut ed, None, &mut h).with_label_prefix("Assistant: ");
    let p = json_of(&call_tool(&mut ctx, Mode::Headless, "list_pages", json!({})));
    assert_eq!(p["pages"].as_array().unwrap().len(), 1);
    let first = p["pages"][0]["id"].as_str().unwrap().to_string();
    let p = json_of(&call_tool(&mut ctx, Mode::Headless, "add_page", json!({"name":"Two"})));
    assert_eq!(p["pages"][1], json!({"id": p["pages"][1]["id"], "name":"Two","current":true}));
    assert_eq!(json_of(&call_tool(&mut ctx, Mode::Headless, "doc_summary", json!({})))["artboards"], json!([]));
    let p = json_of(&call_tool(&mut ctx, Mode::Headless, "set_page", json!({"id": first})));
    assert_eq!(p["pages"][0]["current"], true);
    let art = json_of(&call_tool(&mut ctx, Mode::Headless, "doc_summary", json!({})))["artboards"][0]["id"].clone();
    assert!(call_tool(&mut ctx, Mode::Headless, "set_page", json!({"id": art})).is_error, "not a page");
    drop(ctx);
    assert_eq!(ed.undo_label(), Some("Assistant: Add page"));
}

#[test]
fn command_tools_without_a_registry_are_tool_errors() {
    let dir = temp_dir();
    let mut s = Session::open(&dir.join("d.rf"), true).unwrap();
    let mut h = host();
    let mut ctx = Ctx::new(&mut s.ed, None, &mut h);
    for name in ["list_commands", "run_command"] {
        assert!(call_tool(&mut ctx, Mode::Live, name, json!({"id": "edit.group"})).is_error);
        assert!(call_tool(&mut ctx, Mode::Headless, name, json!({})).text().contains("unknown tool"));
    }
}
