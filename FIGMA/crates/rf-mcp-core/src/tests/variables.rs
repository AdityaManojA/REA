//! The variable tools through the dispatcher: list_variables, set_variable, bind_variable and
//! set_mode, with undo, refused calls and a save / open round trip.

use super::*;

fn call(s: &mut Session, tool: &str, args: serde_json::Value) -> ToolOutput {
    let out = call_tool(&mut s.ctx(), Mode::Headless, tool, args);
    valid(s);
    out
}

fn ok(s: &mut Session, tool: &str, args: serde_json::Value) -> serde_json::Value {
    let out = call(s, tool, args);
    assert!(!out.is_error, "{tool}: {}", out.text());
    serde_json::from_str(out.text()).unwrap()
}

/// A refused call: an error naming `needle`, with a hint, and nothing changed.
fn refused(s: &mut Session, tool: &str, args: serde_json::Value, needle: &str) {
    let before = snapshot(s);
    let depth = undo_depth(s);
    let out = call(s, tool, args);
    assert!(out.is_error, "{tool} should be refused");
    assert!(out.text().contains(needle), "{needle:?} not in {}", out.text());
    assert!(out.text().contains("hint:"), "{}", out.text());
    assert_eq!(snapshot(s), before, "a refused call changes nothing");
    assert_eq!(undo_depth(s), depth);
}

fn undo_depth(s: &mut Session) -> usize {
    let mut n = 0;
    while s.ed.undo() {
        n += 1;
    }
    for _ in 0..n {
        s.ed.redo();
    }
    n
}

/// A frame with a rectangle in it; returns (frame id, rect id).
fn scene(s: &mut Session) -> (String, String) {
    let frame = create(s, json!({"kind":"frame","x":0,"y":0,"w":300,"h":300,"fill":"#FFFFFF"})).unwrap().id;
    let rect = create(s, json!({"kind":"rect","x":10,"y":10,"w":40,"h":20,"fill":"#808080","parent":frame})).unwrap().id;
    (frame, rect)
}

fn theme(s: &mut Session) {
    ok(s, "set_variable", json!({"collection":"Theme","modes":["Light","Dark"],"name":"bg","type":"color","values":{"Light":"#FFFFFF","Dark":"#000000"}}));
    ok(s, "set_variable", json!({"collection":"Theme","name":"w","type":"number","values":{"Light":40,"Dark":90}}));
}

#[test]
fn the_tools_are_listed_with_hints_and_short_descriptions() {
    for mode in [Mode::Headless, Mode::Live] {
        let tools = list_tools(mode);
        for name in ["list_variables", "set_variable", "bind_variable", "set_mode", "bind_style_color", "export_variables_json", "import_variables_json"] {
            let t = tools.iter().find(|t| t.name == name).unwrap_or_else(|| panic!("{name} listed"));
            let read = name == "list_variables" || name == "export_variables_json";
            assert_eq!(t.annotations.read_only_hint, read);
            assert_eq!(is_read_only(name), read);
        }
    }
}

#[test]
fn set_variable_creates_the_collection_modes_and_variable_in_one_undo_step() {
    let mut s = session();
    let empty = ok(&mut s, "list_variables", json!({}));
    assert_eq!(empty, json!({"collections":[],"bindings":[],"frame_modes":[]}));
    let before = snapshot(&s);
    let set = ok(&mut s, "set_variable", json!({"collection":"Theme","modes":["Light","Dark"],"name":"bg","type":"color","values":{"Light":"#FFFFFF","Dark":"#000000"}}));
    assert_eq!(set["created"], true);
    assert_eq!(set["modes"].as_array().unwrap().iter().map(|m| m["name"].as_str().unwrap()).collect::<Vec<_>>(), ["Light", "Dark"]);
    let list = ok(&mut s, "list_variables", json!({}));
    let c = &list["collections"][0];
    assert_eq!(c["name"], "Theme");
    assert_eq!(c["variables"][0]["name"], "bg");
    assert_eq!(c["variables"][0]["type"], "color");
    assert_eq!(c["variables"][0]["values"], json!({"Light":"#FFFFFF","Dark":"#000000"}));
    assert_eq!(undo(&mut s, 1).done, 1);
    assert_eq!(snapshot(&s), before, "collection, modes and variable are one step");
}

#[test]
fn set_variable_updates_by_name_or_id_and_adds_modes() {
    let mut s = session();
    theme(&mut s);
    let list = ok(&mut s, "list_variables", json!({}));
    let id = list["collections"][0]["variables"][0]["id"].as_str().unwrap().to_string();
    let r = ok(&mut s, "set_variable", json!({"collection":"Theme","name":"bg","values":{"Dark":"#111111"}}));
    assert_eq!((r["created"].as_bool(), r["variable"].as_str()), (Some(false), Some(id.as_str())));
    // By id, with a new mode: it starts as the first mode's value.
    ok(&mut s, "set_variable", json!({"collection":"Theme","modes":["Light","Dark","Contrast"],"name":id,"values":{"Light":"#EEEEEE"}}));
    let v = &ok(&mut s, "list_variables", json!({}))["collections"][0]["variables"][0]["values"];
    assert_eq!(*v, json!({"Light":"#EEEEEE","Dark":"#111111","Contrast":"#FFFFFF"}));
    // value sets every mode.
    ok(&mut s, "set_variable", json!({"collection":"Theme","name":"bg","value":"#123456"}));
    let v = &ok(&mut s, "list_variables", json!({}))["collections"][0]["variables"][0]["values"];
    assert_eq!(*v, json!({"Light":"#123456","Dark":"#123456","Contrast":"#123456"}));
    // Another collection, a string and a boolean.
    ok(&mut s, "set_variable", json!({"collection":"Copy","name":"title","type":"string","value":"Hello"}));
    ok(&mut s, "set_variable", json!({"collection":"Copy","name":"on","type":"boolean","value":true}));
    let list = ok(&mut s, "list_variables", json!({}));
    assert_eq!(list["collections"][1]["variables"][0]["values"], json!({"Mode 1":"Hello"}));
    assert_eq!(list["collections"][1]["variables"][1]["values"], json!({"Mode 1":true}));
}

#[test]
fn set_variable_refusals_change_nothing() {
    let mut s = session();
    theme(&mut s);
    refused(&mut s, "set_variable", json!({"collection":"Theme","name":"bg","type":"number"}), "is a Color variable");
    refused(&mut s, "set_variable", json!({"collection":"Theme","name":"bg","value":5}), "expected a colour string");
    refused(&mut s, "set_variable", json!({"collection":"Theme","name":"w","value":"wide"}), "expected a finite number");
    refused(&mut s, "set_variable", json!({"collection":"Theme","name":"w","values":{"Sepia":1}}), "no mode");
    refused(&mut s, "set_variable", json!({"collection":"Theme","name":"fresh"}), "pass type");
    refused(&mut s, "set_variable", json!({"collection":"Theme","name":"bg","value":"#FFFFFF","values":{"Dark":"#000000"}}), "both given");
    refused(&mut s, "set_variable", json!({"collection":"Theme","name":"bg","value":"red"}), "invalid colour");
    refused(&mut s, "set_variable", json!({"collection":"1:999","name":"x","type":"number"}), "no variable collection");
    refused(&mut s, "set_variable", json!({"collection":"Theme","name":"","type":"number"}), "invalid name");
    refused(&mut s, "set_variable", json!({"collection":"Theme","name":"x","type":"number","extra":1}), "invalid arguments");
    // A half-made variable is rolled back with the rest.
    refused(&mut s, "set_variable", json!({"collection":"Fresh","name":"x","type":"number","values":{"Nope":1}}), "no mode");
    assert_eq!(ok(&mut s, "list_variables", json!({}))["collections"].as_array().unwrap().len(), 1);
}

#[test]
fn bind_and_set_mode_change_the_layers_and_undo_in_one_step() {
    let mut s = session();
    let (frame, rect) = scene(&mut s);
    theme(&mut s);
    let r = ok(&mut s, "bind_variable", json!({"ids":[rect],"field":"fill","variable":"bg"}));
    assert_eq!(r["changed"], 1);
    ok(&mut s, "bind_variable", json!({"ids":[rect],"field":"width","variable":"w","collection":"Theme"}));
    let white = rf_model::Paint::Solid(rf_model::Color { r: 1.0, g: 1.0, b: 1.0, a: 1.0 });
    assert_eq!(s.doc().get(parse_id(&rect).unwrap()).unwrap().fills, [white], "the Light value is written at once");
    assert_eq!(info(&mut s, &rect).w, 40.0);
    let list = ok(&mut s, "list_variables", json!({}));
    assert_eq!(list["bindings"].as_array().unwrap().len(), 2);
    assert_eq!(list["bindings"][0], json!({"node":rect,"field":"fill[0]","variable":list["collections"][0]["variables"][0]["id"],"name":"bg"}));
    // Dark on the frame: fill and width follow, in one step.
    let r = ok(&mut s, "set_mode", json!({"ids":[frame],"collection":"Theme","mode":"Dark"}));
    assert_eq!(r["changed"], 1);
    assert_eq!(info(&mut s, &rect).w, 90.0);
    let black = rf_model::Paint::Solid(rf_model::Color { r: 0.0, g: 0.0, b: 0.0, a: 1.0 });
    assert_eq!(s.doc().get(parse_id(&rect).unwrap()).unwrap().fills, [black]);
    let list = ok(&mut s, "list_variables", json!({}));
    assert_eq!(list["frame_modes"], json!([{"node":frame,"collection":"Theme","mode":"Dark"}]));
    undo(&mut s, 1);
    assert_eq!(info(&mut s, &rect).w, 40.0);
    // Inherit again; unbind keeps the value.
    ok(&mut s, "set_mode", json!({"ids":[frame],"collection":"Theme","mode":"Dark"}));
    ok(&mut s, "set_mode", json!({"ids":[frame],"collection":"Theme"}));
    assert_eq!(info(&mut s, &rect).w, 40.0);
    ok(&mut s, "set_mode", json!({"ids":[frame],"collection":"Theme","mode":"Dark"}));
    let r = ok(&mut s, "bind_variable", json!({"ids":[rect],"field":"width","unbind":true}));
    assert_eq!(r["changed"], 1);
    ok(&mut s, "set_mode", json!({"ids":[frame],"collection":"Theme","mode":"Light"}));
    assert_eq!(info(&mut s, &rect).w, 90.0, "unbound: keeps the Dark width");
    // The whole session of edits can be undone to the start.
    while s.ed.undo() {}
    assert!(ok(&mut s, "list_variables", json!({}))["collections"].as_array().unwrap().is_empty());
}

#[test]
fn bind_and_mode_refusals_change_nothing() {
    let mut s = session();
    let (frame, rect) = scene(&mut s);
    theme(&mut s);
    refused(&mut s, "bind_variable", json!({"ids":[rect],"field":"width","variable":"bg"}), "expected a Number value");
    refused(&mut s, "bind_variable", json!({"ids":[rect],"field":"fill","variable":"w"}), "expected a Color value");
    refused(&mut s, "bind_variable", json!({"ids":[rect],"field":"fill","index":3,"variable":"bg"}), "not a solid colour");
    refused(&mut s, "bind_variable", json!({"ids":[rect],"field":"font_size","variable":"w"}), "only text");
    refused(&mut s, "bind_variable", json!({"ids":[rect],"field":"gap","variable":"w"}), "only frames");
    refused(&mut s, "bind_variable", json!({"ids":[rect],"field":"width","variable":"nope"}), "no variable");
    refused(&mut s, "bind_variable", json!({"ids":[rect],"field":"width"}), "variable is missing");
    refused(&mut s, "bind_variable", json!({"ids":[rect],"field":"width","variable":"w","unbind":true}), "both given");
    refused(&mut s, "bind_variable", json!({"ids":[rect],"field":"width","index":1,"variable":"w"}), "index only");
    refused(&mut s, "bind_variable", json!({"ids":[],"field":"width","variable":"w"}), "1..=100");
    refused(&mut s, "bind_variable", json!({"ids":["x"],"field":"width","variable":"w"}), "malformed id");
    refused(&mut s, "bind_variable", json!({"ids":["1:99999"],"field":"width","variable":"w"}), "no such layer");
    refused(&mut s, "set_mode", json!({"ids":[rect],"collection":"Theme","mode":"Dark"}), "no such layer");
    refused(&mut s, "set_mode", json!({"ids":[frame],"collection":"Theme","mode":"Sepia"}), "no mode");
    refused(&mut s, "set_mode", json!({"ids":[frame],"collection":"Nope","mode":"Dark"}), "no variable collection");
    // The same variable name in two collections needs the collection.
    ok(&mut s, "set_variable", json!({"collection":"Other","name":"w","type":"number","value":5}));
    refused(&mut s, "bind_variable", json!({"ids":[rect],"field":"width","variable":"w"}), "several collections");
    assert_eq!(ok(&mut s, "bind_variable", json!({"ids":[rect],"field":"width","variable":"w","collection":"Other"}))["changed"], 1);
    assert_eq!(info(&mut s, &rect).w, 5.0);
}

#[test]
fn variables_survive_save_and_open() {
    let dir = temp_dir();
    let path = dir.join("v.rf");
    let (list_before, rect, w_before) = {
        let mut s = Session::open(&path, true).unwrap();
        let (frame, rect) = scene(&mut s);
        theme(&mut s);
        ok(&mut s, "bind_variable", json!({"ids":[rect],"field":"fill","variable":"bg"}));
        ok(&mut s, "bind_variable", json!({"ids":[rect],"field":"width","variable":"w"}));
        ok(&mut s, "set_mode", json!({"ids":[frame],"collection":"Theme","mode":"Dark"}));
        s.save().unwrap();
        let w = info(&mut s, &rect).w;
        (ok(&mut s, "list_variables", json!({})), rect, w)
    };
    let mut s = Session::open(&path, false).unwrap();
    assert_eq!(ok(&mut s, "list_variables", json!({})), list_before);
    assert_eq!(info(&mut s, &rect).w, w_before);
    assert_eq!(w_before, 90.0);
    // Still live after reopening: change a value and the bound width follows.
    ok(&mut s, "set_variable", json!({"collection":"Theme","name":"w","values":{"Dark":120}}));
    assert_eq!(info(&mut s, &rect).w, 120.0);
}

#[test]
fn aliases_scopes_and_style_colours_through_the_tools() {
    let mut s = session();
    let (frame, rect) = scene(&mut s);
    theme(&mut s);
    ok(&mut s, "set_variable", json!({"collection":"Prim","name":"brand/red","type":"color","value":"#FF0000"}));
    let r = ok(&mut s, "set_variable", json!({"collection":"Theme","name":"bg","aliases":{"Dark":"brand/red"},"scopes":["fill","stroke"]}));
    assert_eq!(r["created"], false);
    let list = ok(&mut s, "list_variables", json!({}));
    let bg = &list["collections"][0]["variables"][0];
    assert_eq!(bg["aliases"]["Dark"]["name"], "Prim/brand/red");
    assert_eq!(bg["values"]["Dark"], "#FF0000");
    assert_eq!(bg["scopes"], json!(["fill", "stroke"]));
    assert!(list["collections"][1]["variables"][0].get("aliases").is_none(), "absent when unused");
    ok(&mut s, "set_variable", json!({"collection":"Theme","name":"w","scopes":["size"]}));
    refused(&mut s, "bind_variable", json!({"ids":[rect],"field":"gap","variable":"w"}), "scopes");
    refused(&mut s, "set_variable", json!({"collection":"Theme","name":"w","scopes":["nope"]}), "unknown scope");
    refused(&mut s, "set_variable", json!({"collection":"Prim","name":"brand/red","aliases":{"Mode 1":"bg"}}), "back to the variable");
    ok(&mut s, "set_variable", json!({"collection":"Theme","name":"bg","aliases":{"Dark":null}}));
    // A style colour follows the layer's mode.
    ok(&mut s, "bind_variable", json!({"ids":[rect],"field":"fill","variable":"bg"}));
    ok(&mut s, "bind_variable", json!({"ids":[rect],"field":"fill","unbind":true}));
    let style = ok(&mut s, "create_style", json!({"name": "Surface", "from": rect, "slot": "fill"}))["id"].as_str().unwrap().to_string();
    let r = ok(&mut s, "bind_style_color", json!({"style":style,"variable":"bg"}));
    assert_eq!(r["index"], 0);
    ok(&mut s, "set_mode", json!({"ids":[frame],"collection":"Theme","mode":"Dark"}));
    let red = rf_model::Paint::Solid(rf_model::Color { r: 1.0, g: 0.0, b: 0.0, a: 1.0 }); // Dark kept the red it last resolved to
    assert_eq!(s.doc().get(parse_id(&rect).unwrap()).unwrap().fills, [red]);
    let list = ok(&mut s, "list_variables", json!({}));
    assert_eq!(list["style_bindings"][0]["name"], "bg");
    refused(&mut s, "bind_style_color", json!({"style":style,"variable":"w"}), "expected a Color");
    refused(&mut s, "bind_style_color", json!({"style":style,"index":4,"variable":"bg"}), "no solid colour");
    refused(&mut s, "bind_style_color", json!({"style":"x"}), "malformed style id");
    ok(&mut s, "bind_style_color", json!({"style":style,"unbind":true}));
    assert!(ok(&mut s, "list_variables", json!({})).get("style_bindings").is_none());
}

#[test]
fn tokens_export_and_import_through_the_tools() {
    let mut s = session();
    theme(&mut s);
    ok(&mut s, "set_variable", json!({"collection":"Theme","name":"brand/primary","type":"color","value":"#0066FF"}));
    let out = ok(&mut s, "export_variables_json", json!({"collection":"Theme"}));
    let text = out["json"].as_str().unwrap().to_string();
    let file: serde_json::Value = serde_json::from_str(&text).unwrap();
    assert_eq!(file["Dark"]["brand"]["primary"], json!({"$type":"color","$value":"#0066FF"}));
    assert_eq!(file["$extensions"]["rf"]["modes"], json!(["Light", "Dark"]));
    refused(&mut s, "export_variables_json", json!({"collection":"Nope"}), "no variable collection");
    // Into the same document: nothing changes but the data is accepted; into another name: a copy.
    let before = ok(&mut s, "list_variables", json!({}));
    let r = ok(&mut s, "import_variables_json", json!({"json": text.clone(), "collection": "Copy"}));
    assert_eq!((r["variables"].as_u64(), r["modes"].clone()), (Some(3), json!(["Light", "Dark"])));
    let list = ok(&mut s, "list_variables", json!({}));
    assert_eq!(list["collections"][1]["name"], "Copy");
    assert_eq!(list["collections"][1]["variables"].as_array().unwrap().len(), 3);
    assert_eq!(list["collections"][0], before["collections"][0]);
    assert_eq!(undo(&mut s, 1).done, 1);
    assert_eq!(ok(&mut s, "list_variables", json!({})), before);
    ok(&mut s, "import_variables_json", json!({"json": text}));
    assert_eq!(ok(&mut s, "list_variables", json!({})), before, "the same file into its own collection changes nothing");
    refused(&mut s, "import_variables_json", json!({"json": "{}"}), "no modes");
    refused(&mut s, "import_variables_json", json!({"json": "[1]"}), "JSON object");
    refused(&mut s, "import_variables_json", json!({"json": r##"{"A":{"x":{"$type":"color","$value":"#FFF"}}}"##}), "names no collection");
    refused(&mut s, "import_variables_json", json!({"json": r##"{"Light":{"bg":{"$type":"number","$value":1}}}"##, "collection":"Theme"}), "Color");
}
