use super::*;
use crate::input::{Input, KeyIn, Mods};
use rf_render::demo_document;
use rf_scene::Viewport;

const fn m(ctrl: bool, shift: bool, alt: bool) -> Mods {
    Mods { ctrl, shift, alt }
}

#[test]
fn every_shortcut_parses_and_no_two_commands_share_one() {
    let cmds = commands();
    let mut chords = Vec::new();
    for c in cmds.iter().filter(|c| !c.keys.is_empty()) {
        let chord = parse_chord(c.keys).unwrap_or_else(|| panic!("{} ({}) does not parse", c.keys, c.id));
        assert!(!chords.contains(&chord), "{} is used twice", c.keys);
        chords.push(chord);
    }
    for (id, keys) in EXTRA_KEYS {
        assert!(by_id(id).is_some(), "{id}");
        let chord = parse_chord(keys).unwrap();
        assert!(!chords.contains(&chord), "{keys} is used twice");
        chords.push(chord);
    }
}

#[test]
fn chords_parse_as_the_readme_writes_them() {
    assert_eq!(parse_chord("Ctrl+Shift+S"), Some((KeyIn::Char('s'), m(true, true, false))));
    assert_eq!(parse_chord("Ctrl++"), Some((KeyIn::Char('+'), m(true, false, false))));
    assert_eq!(parse_chord("Ctrl+-"), Some((KeyIn::Char('-'), m(true, false, false))));
    assert_eq!(parse_chord("Alt+Shift+H"), Some((KeyIn::Char('h'), m(false, true, true))));
    assert_eq!(parse_chord("V"), Some((KeyIn::Char('v'), Mods::default())));
    assert_eq!(parse_chord("PageDown"), Some((KeyIn::PageDown, Mods::default())));
    assert_eq!(parse_chord("Ctrl+Alt+Enter"), Some((KeyIn::Enter, m(true, false, true))));
    assert_eq!(parse_chord(""), None);
    assert_eq!(parse_chord("Ctrl+Space"), None);
}

#[test]
fn keys_find_their_commands_with_exact_modifiers() {
    let id = |k, mods| for_key(k, mods).map(|c| c.id);
    assert_eq!(id(KeyIn::Char('s'), m(true, false, false)), Some("file.save"));
    assert_eq!(id(KeyIn::Char('s'), m(true, true, false)), Some("file.save_as"));
    assert_eq!(id(KeyIn::Char('s'), m(true, false, true)), Some("file.save_version"));
    assert_eq!(id(KeyIn::Char('s'), m(false, false, true)), Some("align.bottom"));
    assert_eq!(id(KeyIn::Char('s'), Mods::default()), None);
    assert_eq!(id(KeyIn::Char('y'), m(true, false, false)), Some("edit.redo"), "extra key");
    assert_eq!(id(KeyIn::Char('/'), m(true, true, false)), Some("view.palette"));
    assert_eq!(id(KeyIn::F1, Mods::default()), Some("help.shortcuts"));
}

#[test]
fn app_keys_leave_canvas_commands_to_the_canvas() {
    assert!(app_key(KeyIn::Char('z'), m(true, false, false)).is_none(), "undo is the canvas's (the pen takes it first)");
    assert!(app_key(KeyIn::Char('r'), Mods::default()).is_none());
    assert!(app_key(KeyIn::Char('g'), m(true, false, false)).is_none());
    assert_eq!(app_key(KeyIn::Char('o'), m(true, false, false)), Some(Action::File(FileAction::Open)));
    assert_eq!(app_key(KeyIn::Char('d'), m(false, true, false)), Some(Action::Inspect(InspectCmd::Toggle)));
    assert!(repeats(&Action::ZoomIn) && !repeats(&Action::File(FileAction::Open)));
}

#[test]
fn the_canvas_runs_every_canvas_command_of_the_table() {
    let mut i = Input::new(rf_editor::Editor::new(demo_document()), Viewport { pan: kurbo::Vec2::ZERO, zoom: 1.0 });
    for c in commands() {
        let canvas = is_canvas_command(&c.action);
        assert_eq!(i.command(&c.action).is_some(), canvas, "{}", c.id);
        assert_eq!(scriptable(&c), canvas);
    }
}

#[test]
fn mcp_lists_and_runs_scriptable_commands_as_one_labelled_step() {
    let mut i = Input::new(rf_editor::Editor::new(demo_document()), Viewport { pan: kurbo::Vec2::ZERO, zoom: 1.0 });
    let text = |o: &ToolOutput| o.text().to_string();
    let list = mcp_call(&mut i, false, "list_commands", serde_json::Value::Null).unwrap();
    assert!(!list.is_error);
    let rows: serde_json::Value = serde_json::from_str(&text(&list)).unwrap();
    let ids: Vec<&str> = rows["commands"].as_array().unwrap().iter().map(|r| r["id"].as_str().unwrap()).collect();
    assert!(ids.contains(&"edit.group") && ids.contains(&"align.left") && ids.contains(&"edit.undo"));
    assert!(!ids.contains(&"file.open") && !ids.contains(&"edit.paste"), "dialogs and the clipboard need the user");
    // Not available without a selection; unknown and user-only commands are errors.
    let run = |i: &mut Input, id: &str| mcp_call(i, false, "run_command", serde_json::json!({ "id": id })).unwrap();
    assert!(run(&mut i, "edit.group").is_error);
    assert!(run(&mut i, "nope").is_error);
    assert!(run(&mut i, "file.open").is_error);
    assert!(mcp_call(&mut i, false, "run_command", serde_json::json!({})).unwrap().is_error);
    let board = i.editor.doc().children(i.editor.doc().first_page())[0];
    let kids = i.editor.doc().children(board).to_vec();
    i.editor.select_ids(&kids[..2], false);
    assert!(mcp_call(&mut i, true, "run_command", serde_json::json!({ "id": "edit.group" })).unwrap().is_error, "refused mid-gesture");
    let out = run(&mut i, "edit.group");
    assert!(!out.is_error, "{}", text(&out));
    assert!(text(&out).contains("\"changed\":true"));
    assert_eq!(i.editor.undo_label(), Some("Assistant: Group"));
    assert_eq!(i.editor.doc().children(board).len(), kids.len() - 1);
    assert!(!run(&mut i, "edit.undo").is_error);
    assert_eq!(i.editor.doc().children(board).len(), kids.len());
    assert!(mcp_call(&mut i, false, "get_tree", serde_json::Value::Null).is_none(), "other tools are not the registry's");
}
