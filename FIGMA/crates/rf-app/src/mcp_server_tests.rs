use super::*;
use crate::ui::{self, Action, Model};
use egui::{Event, PointerButton, Pos2, RawInput};
use rf_editor::Editor;
use rf_mcp::http1;
use serde_json::{json, Value};
use std::time::Duration;

fn temp(name: &str) -> PathBuf {
    let d = std::env::temp_dir().join(format!("rf-app-mcp-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&d);
    std::fs::create_dir_all(&d).unwrap();
    d
}

fn no_wake() -> Wake {
    Arc::new(|| {})
}

#[test]
fn turning_on_asks_once_per_run_and_off_never() {
    let dir = temp("toggle");
    let disc = dir.join("mcp.json");
    let mut a = Assistant::default();
    assert!(!a.is_on() && a.indicator().is_none(), "off by default");
    a.toggle(|| false, no_wake(), Some(disc.clone())).unwrap();
    assert!(!a.is_on(), "declined");
    let mut asked = 0;
    a.toggle(|| { asked += 1; true }, no_wake(), Some(disc.clone())).unwrap();
    assert_eq!(asked, 1);
    let ind = a.indicator().unwrap();
    assert!(ind.addr.starts_with("127.0.0.1:") && ind.calls == 0, "{ind:?}");
    assert!(ind.tooltip().contains(&ind.addr) && !ind.tooltip().contains(a.server().unwrap().token()));
    assert!(disc.exists());
    a.toggle(|| panic!("turning off never asks"), no_wake(), Some(disc.clone())).unwrap();
    assert!(!a.is_on() && !disc.exists());
    a.toggle(|| panic!("asked only once per run"), no_wake(), Some(disc.clone())).unwrap();
    assert!(a.is_on());
    drop(a);
    assert!(!disc.exists(), "app exit removes the discovery file");
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn discovery_file_sits_beside_the_log() {
    let disc = rf_mcp::discovery::default_path();
    assert_eq!(disc.as_deref().and_then(|p| p.parent()), crate::logging::log_path().as_deref().and_then(|p| p.parent()));
}

/// Sends a tool call from another thread while the "UI" pumps the app.
fn call(app: &mut App, name: &str, args: Value) -> Value {
    let s = app.assistant.server().unwrap();
    let (addr, auth) = (s.addr(), format!("Bearer {}", s.token()));
    let body = json!({"jsonrpc":"2.0","id":1,"method":"tools/call","params":{"name":name,"arguments":args}}).to_string();
    let h = std::thread::spawn(move || {
        let headers = [("Authorization", auth.as_str()), ("Content-Type", "application/json"), ("Accept", "application/json, text/event-stream")];
        http1::request(addr, "POST", "/mcp", &headers, body.as_bytes(), Duration::from_secs(20)).unwrap()
    });
    while !h.is_finished() {
        app.pump_assistant();
        std::thread::sleep(Duration::from_millis(2));
    }
    let r = h.join().unwrap();
    http1::messages(&r).remove(0)["result"].clone()
}

fn ok(app: &mut App, name: &str, args: Value) -> Value {
    let r = call(app, name, args);
    assert_eq!(r["isError"], false, "{name}: {r}");
    serde_json::from_str(r["content"][0]["text"].as_str().unwrap()).unwrap()
}

#[test]
fn the_app_runs_calls_on_its_own_editor() {
    let mut app = App::new(BackendChoice::Auto);
    app.install(rf_mcp_core::new_document(), None);
    app.assistant.toggle(|| true, no_wake(), None).unwrap();
    // Live edit, labelled for the undo history.
    let made = ok(&mut app, "create", json!({"kind":"rect","x":10,"y":10,"w":40,"h":40}));
    assert_eq!(app.input.editor.undo_label(), Some("Assistant: create rect"));
    let id = rf_mcp_core::parse_id(made["id"].as_str().unwrap()).unwrap();
    // The user selects in the layers list; the assistant sees it.
    app.apply(Action::Select { id, add: false });
    assert_eq!(ok(&mut app, "get_selection", json!({}))["ids"], json!([made["id"]]));
    // The assistant sees the user's view, and can move it.
    let v = ok(&mut app, "get_viewport", json!({}));
    assert_eq!(v["zoom"], 1.0);
    ok(&mut app, "set_viewport", json!({"x":0,"y":0,"zoom":2}));
    assert_eq!(app.input.view.zoom, 2.0);
    // An open text session is committed before an assistant edit (as for any action).
    let t = crate::text::create(&mut app.input.editor, kurbo::Point::new(300.0, 300.0), None).unwrap();
    app.apply(Action::TextContent { id: t, content: "Hi".into() });
    assert_eq!(app.input.editor.text_editing(), Some(t));
    ok(&mut app, "get_tree", json!({}));
    assert_eq!(app.input.editor.text_editing(), Some(t), "reads leave the user's typing alone");
    ok(&mut app, "update", json!({"id": made["id"], "x": 20}));
    assert_eq!(app.input.editor.text_editing(), None);
    assert!(app.input.editor.undo(), "the assistant's update");
    assert!(app.input.editor.undo(), "the user's typing, one step");
    // A user drag in progress: edits are refused with a retry hint.
    app.input.editor.select_ids(&[id], false);
    app.input.editor.begin_move();
    let r = call(&mut app, "delete", json!({"ids":[made["id"]]}));
    assert_eq!(r["isError"], true);
    assert!(r["content"][0]["text"].as_str().unwrap().contains("retry"));
    app.input.editor.end_drag();
    // Untitled document: file tools say to save first.
    let r = call(&mut app, "save", json!({}));
    assert!(r["content"][0]["text"].as_str().unwrap().contains("save the document"), "{r}");
    assert!(app.assistant.indicator().unwrap().calls >= 8);
}

fn model(ed: &Editor, assistant: Option<Indicator>) -> Model<'_> {
    Model {
        editor: ed,
        tool: crate::input::Tool::Select,
        zoom: 1.0,
        file_name: "Untitled".into(),
        dirty: false,
        focus_text: false,
        status: None,
        entered: None,
        marks: Default::default(),
        assistant,
        inspect: false,
        prototype: false,
        chat: None,
    }
}

/// One UI frame; returns its actions.
fn frame(ctx: &egui::Context, m: &Model, events: Vec<Event>) -> Vec<Action> {
    let raw = RawInput { screen_rect: Some(egui::Rect::from_min_size(Pos2::ZERO, egui::vec2(1400.0, 800.0))), events, ..Default::default() };
    let mut out = Vec::new();
    let mut full = ctx.run_ui(raw, |ui| out = ui::panels(ui, m).actions);
    full.textures_delta.clear();
    out.retain(|a| *a != Action::EndGesture);
    out
}

fn rect_of(ctx: &egui::Context, key: &str) -> Option<egui::Rect> {
    ctx.data(|d| d.get_temp::<egui::Rect>(egui::Id::unique(("rf-test-rect", key))))
}

fn click_widget(ctx: &egui::Context, m: &Model, key: &str) -> Vec<Action> {
    frame(ctx, m, vec![]);
    let r = rect_of(ctx, key).unwrap_or_else(|| panic!("no widget {key}"));
    click(ctx, m, r.center())
}

fn click(ctx: &egui::Context, m: &Model, at: Pos2) -> Vec<Action> {
    let press = |pressed| Event::PointerButton { pos: at, button: PointerButton::Primary, pressed, modifiers: Default::default() };
    let mut a = frame(ctx, m, vec![Event::PointerMoved(at), press(true)]);
    a.extend(frame(ctx, m, vec![press(false)]));
    a
}

#[test]
fn the_indicator_shows_only_while_on_and_the_toggles_emit_the_action() {
    let ed = Editor::new(rf_mcp_core::new_document());
    let ctx = egui::Context::default();
    let off = model(&ed, None);
    frame(&ctx, &off, vec![]);
    assert!(rect_of(&ctx, "assistant dot").is_none(), "no indicator while off");
    // View menu > Assistant access.
    click_widget(&ctx, &off, "view");
    assert_eq!(click_widget(&ctx, &off, "view Assistant access"), [Action::AssistantAccess]);
    // On: the dot shows, and clicking it turns access off.
    let on = model(&ed, Some(Indicator { addr: "127.0.0.1:5000".into(), calls: 3 }));
    assert_eq!(click_widget(&ctx, &on, "assistant dot"), [Action::AssistantAccess]);
    // The palette lists the toggle.
    assert!(crate::palette::commands().iter().any(|c| c.action == Action::AssistantAccess && c.id == "view.assistant"));
}

#[test]
fn an_assistant_edit_commits_on_canvas_typing_first_and_sees_its_runs() {
    use crate::input::TextKey;
    let mut app = App::new(BackendChoice::Auto);
    app.install(rf_mcp_core::new_document(), None);
    app.assistant.toggle(|| true, no_wake(), None).unwrap();
    let mut cb = crate::clip::Clipboard::new();
    let none = crate::input::Mods::default();
    app.input.set_tool(crate::input::Tool::Text);
    app.input.pointer_down(kurbo::Point::new(300.0, 300.0), crate::input::Button::Left, none);
    app.input.pointer_up(kurbo::Point::new(300.0, 300.0), crate::input::Button::Left);
    let t = app.input.editor.canvas_text_node().expect("editing on the canvas");
    for k in ["Hi", " there"] {
        app.input.text_key(&TextKey::Text(k.into()), none, &mut cb);
    }
    app.input.text_key(&TextKey::Home, none, &mut cb);
    app.input.text_key(&TextKey::End, crate::input::Mods { shift: true, ..none }, &mut cb);
    app.input.text_key(&TextKey::Ctrl('b'), crate::input::Mods { ctrl: true, ..none }, &mut cb);
    let id = rf_mcp_core::format_id(t);
    let got = ok(&mut app, "get_nodes", json!({"ids":[id]}));
    assert_eq!(got["nodes"][0]["text"]["runs"][0]["weight"], 700, "reads see the live text: {got}");
    assert_eq!(app.input.editor.canvas_text_node(), Some(t), "reads leave the edit open");
    ok(&mut app, "update", json!({"id": id, "text": {"runs": [{"start": 0, "end": 2, "color": "#00FF00"}]}}));
    assert_eq!(app.input.editor.canvas_text_node(), None, "committed before the edit");
    let p = crate::text::text_props(&app.input.editor, t).unwrap().0;
    assert_eq!((p.content.as_str(), p.runs.len()), ("Hi there", 1));
    assert!(app.input.text_marks(std::time::Instant::now()).is_none(), "no caret left behind");
    assert!(app.input.editor.undo(), "the assistant's update");
    assert!(app.input.editor.undo(), "the user's new text with its typing, one step");
    assert!(app.input.editor.doc().get(t).is_none());
}
