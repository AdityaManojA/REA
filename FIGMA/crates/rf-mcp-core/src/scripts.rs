//! Saved scripts (wave 11): named lists of tool calls kept in the document, rerun as one
//! undo step through the same dispatch as any tool call.
//!
//! A script's source is JSON: a list of `{"tool": name, "params": {...}}` objects
//! (`"arguments"` is accepted for `"params"`). In params, `"$selected"` stands for the id of
//! the first layer selected when the run starts; a call with `"each": true` runs once per
//! selected layer, `"$selected"` being that layer and `"$n"` its number (1, 2, ...). So
//! scripts are reusable: "rename the selected layers Item 1, Item 2, ..." is
//! `[{"tool": "update", "each": true, "params": {"id": "$selected", "name": "Item $n"}}]`.
//! Scripts live in the document so they travel with the file and undo like any edit.

use rf_model::{Script, MAX_SCRIPTS, MAX_SCRIPT_BYTES, MAX_SCRIPT_NAME_CHARS};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::dispatch::{edit, schema, ToolOutput, ToolSpec, READ};
use crate::{err, Ctx, Mode, ToolError, ToolResult};

/// Most calls in one script.
pub const MAX_SCRIPT_CALLS: usize = 500;
/// Tools a script may not call (they would undo, save or nest scripts inside its step).
const NOT_IN_SCRIPTS: [&str; 4] = ["run_script", "undo_redo", "save", "save_script"];

const LIST: &str = "The document's saved scripts: name and number of calls (source: true adds each script's JSON).";
const SAVE: &str = "Save (or replace) a script by name: calls is a list of {\"tool\": name, \"params\": {...}} tool calls, run \
in order. In params \"$selected\" is the first layer selected when the script starts; a call with \"each\": true runs once per \
selected layer (\"$selected\" = that layer, \"$n\" = 1, 2, ...). Scripts are stored in the document. One undo step.";
const DELETE: &str = "Delete a saved script by name. One undo step.";
const RUN: &str = "Run a saved script by name (or calls given inline, as for save_script) as ONE undo step labelled with its \
name. Calls run in order through the normal tools; the first that fails undoes the whole run and is reported. A script cannot \
call run_script, save_script, save or undo_redo.";

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ListScriptsParams {
    pub source: Option<bool>,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct SaveScriptParams {
    pub name: String,
    pub calls: Vec<Value>,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ScriptNameParams {
    pub name: String,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct RunScriptParams {
    pub name: Option<String>,
    pub calls: Option<Vec<Value>>,
}

#[derive(Debug, Clone, PartialEq, Serialize, JsonSchema)]
pub struct ScriptOut {
    pub name: String,
    pub calls: usize,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub source: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, JsonSchema)]
pub struct ScriptsOut {
    pub scripts: Vec<ScriptOut>,
}

#[derive(Debug, Clone, PartialEq, Serialize, JsonSchema)]
pub struct ScriptRun {
    pub ran: usize,
    /// Each call's result (text, cut to 300 characters).
    pub results: Vec<String>,
}

pub(crate) fn tools(_mode: Mode) -> Vec<ToolSpec> {
    let t = |name, description, input_schema, annotations| ToolSpec { name, description, input_schema, annotations };
    vec![
        t("list_scripts", LIST, schema::<ListScriptsParams>(), READ),
        t("save_script", SAVE, schema::<SaveScriptParams>(), edit(false, true)),
        t("delete_script", DELETE, schema::<ScriptNameParams>(), edit(true, true)),
        t("run_script", RUN, schema::<RunScriptParams>(), edit(true, false)),
    ]
}

pub(crate) fn call(ctx: &mut Ctx<'_>, name: &str, args: Value) -> Result<ToolOutput, Value> {
    use crate::dispatch::parse;
    Ok(match name {
        "list_scripts" => ToolOutput::json(parse::<ListScriptsParams>(name, args).map(|p| ctx.list_scripts(&p))),
        "save_script" => ToolOutput::json(parse::<SaveScriptParams>(name, args).and_then(|p| ctx.save_script(&p))),
        "delete_script" => ToolOutput::json(parse::<ScriptNameParams>(name, args).and_then(|p| ctx.delete_script(&p))),
        "run_script" => ToolOutput::json(parse::<RunScriptParams>(name, args).and_then(|p| ctx.run_script(&p))),
        _ => return Err(args),
    })
}

/// The tool calls of a script's JSON source: (tool, params) in order.
pub fn parse_script(source: &str) -> ToolResult<Vec<ScriptCall>> {
    let v: Value = serde_json::from_str(source).map_err(|e| ToolError::new(format!("the script is not valid JSON: {e}"), "write a list of {\"tool\": name, \"params\": {...}}"))?;
    let Value::Array(items) = v else { return err("the script is not a list", "write a list of {\"tool\": name, \"params\": {...}}") };
    calls_of(&items)
}

/// One call of a script.
#[derive(Debug, Clone, PartialEq)]
pub struct ScriptCall {
    pub tool: String,
    pub params: Value,
    /// Run once per selected layer.
    pub each: bool,
}

fn calls_of(items: &[Value]) -> ToolResult<Vec<ScriptCall>> {
    if items.len() > MAX_SCRIPT_CALLS {
        return err(format!("the script has {} calls", items.len()), format!("at most {MAX_SCRIPT_CALLS}"));
    }
    let shape = "each call is {\"tool\": name, \"params\": {...}} (optionally \"each\": true)";
    items
        .iter()
        .enumerate()
        .map(|(i, item)| {
            let n = i + 1;
            let obj = item.as_object().ok_or_else(|| ToolError::new(format!("call {n} is not an object"), shape))?;
            if let Some(k) = obj.keys().find(|k| !matches!(k.as_str(), "tool" | "params" | "arguments" | "each")) {
                return err(format!("call {n} has an unknown field {k:?}"), shape);
            }
            let tool = obj.get("tool").and_then(Value::as_str).ok_or_else(|| ToolError::new(format!("call {n} has no tool"), shape))?;
            if NOT_IN_SCRIPTS.contains(&tool) {
                return err(format!("call {n}: a script cannot call {tool}"), "leave it out");
            }
            let each = match obj.get("each") {
                None => false,
                Some(Value::Bool(b)) => *b,
                Some(_) => return err(format!("call {n}: each must be true or false"), shape),
            };
            let params = obj.get("params").or_else(|| obj.get("arguments")).cloned().unwrap_or(Value::Object(Default::default()));
            Ok(ScriptCall { tool: tool.to_string(), params, each })
        })
        .collect()
}

/// `v` with `"$selected"` and `"$n"` replaced inside every string.
fn substitute(v: &Value, selected: &str, n: usize) -> Value {
    match v {
        Value::String(s) => Value::String(s.replace("$selected", selected).replace("$n", &n.to_string())),
        Value::Array(a) => Value::Array(a.iter().map(|x| substitute(x, selected, n)).collect()),
        Value::Object(o) => Value::Object(o.iter().map(|(k, x)| (k.clone(), substitute(x, selected, n))).collect()),
        other => other.clone(),
    }
}

fn mentions_selected(v: &Value) -> bool {
    match v {
        Value::String(s) => s.contains("$selected"),
        Value::Array(a) => a.iter().any(mentions_selected),
        Value::Object(o) => o.values().any(mentions_selected),
        _ => false,
    }
}

/// The (tool, params) calls a run makes, with `selection` (ids) as it is when it starts.
pub fn expand_calls(calls: &[ScriptCall], selection: &[String]) -> ToolResult<Vec<(String, Value)>> {
    let mut out = Vec::new();
    for (i, c) in calls.iter().enumerate() {
        if (c.each || mentions_selected(&c.params)) && selection.is_empty() {
            return err(format!("call {} works on the selection, and nothing is selected", i + 1), "select layers first");
        }
        if c.each {
            out.extend(selection.iter().enumerate().map(|(k, id)| (c.tool.clone(), substitute(&c.params, id, k + 1))));
        } else {
            let first = selection.first().map_or("", String::as_str);
            out.push((c.tool.clone(), substitute(&c.params, first, 1)));
        }
    }
    if out.len() > MAX_SCRIPT_CALLS * 4 {
        return err(format!("the run would make {} calls", out.len()), "select fewer layers");
    }
    Ok(out)
}

fn script_name(name: &str) -> ToolResult<String> {
    let t = name.trim();
    if t.is_empty() || t.chars().count() > MAX_SCRIPT_NAME_CHARS || t.chars().any(char::is_control) {
        return err("invalid script name", format!("1 to {MAX_SCRIPT_NAME_CHARS} characters"));
    }
    Ok(t.to_string())
}

impl Ctx<'_> {
    pub fn list_scripts(&self, p: &ListScriptsParams) -> ScriptsOut {
        let scripts = self
            .ed
            .scripts()
            .iter()
            .map(|s| ScriptOut { name: s.name.clone(), calls: parse_script(&s.source).map_or(0, |c| c.len()), source: (p.source == Some(true)).then(|| s.source.clone()) })
            .collect();
        ScriptsOut { scripts }
    }

    pub fn save_script(&mut self, p: &SaveScriptParams) -> ToolResult<ScriptsOut> {
        let name = script_name(&p.name)?;
        calls_of(&p.calls)?;
        let source = serde_json::to_string_pretty(&p.calls).map_err(|e| ToolError::new(e.to_string(), "retry"))?;
        if source.len() > MAX_SCRIPT_BYTES {
            return err("the script is too long", format!("at most {} KB", MAX_SCRIPT_BYTES / 1024));
        }
        let mut scripts = self.ed.scripts().to_vec();
        let full = scripts.len() >= MAX_SCRIPTS;
        match scripts.iter_mut().find(|s| s.name == name) {
            Some(s) => s.source = source,
            None if full => return err("the document has the most scripts allowed", "delete one first"),
            None => scripts.push(Script { name, source }),
        }
        self.edit("Save script", |s| {
            s.ed.set_scripts(scripts);
            Ok(())
        })?;
        Ok(self.list_scripts(&ListScriptsParams::default()))
    }

    pub fn delete_script(&mut self, p: &ScriptNameParams) -> ToolResult<ScriptsOut> {
        let mut scripts = self.ed.scripts().to_vec();
        let before = scripts.len();
        scripts.retain(|s| s.name != p.name.trim());
        if scripts.len() == before {
            return err(format!("no script named {:?}", crate::truncate(&p.name, 40)), "list_scripts gives the names");
        }
        self.edit("Delete script", |s| {
            s.ed.set_scripts(scripts);
            Ok(())
        })?;
        Ok(self.list_scripts(&ListScriptsParams::default()))
    }

    pub fn run_script(&mut self, p: &RunScriptParams) -> ToolResult<ScriptRun> {
        let (label, calls) = match (&p.name, &p.calls) {
            (Some(name), None) => {
                let s = self.ed.scripts().iter().find(|s| s.name == name.trim()).ok_or_else(|| ToolError::new(format!("no script named {:?}", crate::truncate(name, 40)), "list_scripts gives the names"))?;
                (format!("Script: {}", s.name), parse_script(&s.source)?)
            }
            (None, Some(calls)) => ("Script".to_string(), calls_of(calls)?),
            _ => return err("give name or calls", "name runs a saved script; calls runs a list given here"),
        };
        let selection: Vec<String> = self.ed.selection().iter().map(|id| crate::format_id(*id)).collect();
        let calls = expand_calls(&calls, &selection)?;
        let mode = if self.host.view().is_some() { Mode::Live } else { Mode::Headless };
        self.edit(&label, |s| {
            let mut results = Vec::with_capacity(calls.len());
            for (i, (tool, args)) in calls.into_iter().enumerate() {
                let out = crate::call_tool(s, mode, &tool, args);
                let text: String = out.text().chars().take(300).collect();
                if out.is_error {
                    return err(format!("call {} ({tool}) failed, nothing was changed: {text}", i + 1), "fix that call and run the script again");
                }
                results.push(text);
            }
            Ok(ScriptRun { ran: results.len(), results })
        })
    }
}

#[cfg(test)]
mod tests {
    use rf_editor::Editor;
    use rf_model::Document;
    use serde_json::json;

    use super::*;
    use crate::{call_tool, Host};

    struct NoGpu;
    impl Host for NoGpu {}

    fn run(ed: &mut Editor, name: &str, args: Value) -> (Value, bool) {
        let mut host = NoGpu;
        let mut ctx = Ctx::new(ed, None, &mut host);
        let out = call_tool(&mut ctx, Mode::Headless, name, args);
        (serde_json::from_str(out.text()).unwrap_or_else(|_| Value::String(out.text().into())), out.is_error)
    }

    fn undo_steps(ed: &mut Editor) -> usize {
        let mut n = 0;
        while ed.undo() {
            n += 1;
        }
        for _ in 0..n {
            ed.redo();
        }
        n
    }

    #[test]
    fn scripts_save_list_run_as_one_step_and_roll_back_on_failure() {
        let mut ed = Editor::new(Document::new(1));
        let calls = json!([
            {"tool":"create","params":{"kind":"rect","x":0,"y":0,"w":10,"h":10,"name":"A"}},
            {"tool":"create","arguments":{"kind":"ellipse","x":20,"y":0,"w":10,"h":10}},
            {"tool":"get_tree"}
        ]);
        let (out, e) = run(&mut ed, "save_script", json!({"name":"Two shapes","calls":calls}));
        assert!(!e, "{out}");
        assert_eq!(out["scripts"][0]["calls"], 3);
        assert_eq!(undo_steps(&mut ed), 1);
        let (out, e) = run(&mut ed, "run_script", json!({"name":"Two shapes"}));
        assert!(!e, "{out}");
        assert_eq!(out["ran"], 3);
        assert_eq!(ed.doc().children(ed.doc().first_page()).len(), 2);
        assert_eq!(undo_steps(&mut ed), 2, "the run is one step");
        // A failing call undoes the whole run.
        let bad = json!([{"tool":"create","params":{"kind":"rect","x":0,"y":0,"w":10,"h":10}},{"tool":"update","params":{"id":"9:9","x":5}}]);
        let (out, e) = run(&mut ed, "run_script", json!({"calls":bad}));
        assert!(e && out.to_string().contains("call 2 (update) failed"), "{out}");
        assert_eq!(ed.doc().children(ed.doc().first_page()).len(), 2);
        assert_eq!(undo_steps(&mut ed), 2);
        // Refused calls and sources.
        for (calls, needle) in [(json!([{"tool":"run_script","params":{}}]), "cannot call run_script"), (json!([{"tool":"create","x":1}]), "unknown field"), (json!([1]), "not an object")] {
            let (out, e) = run(&mut ed, "save_script", json!({"name":"x","calls":calls}));
            assert!(e && out.to_string().contains(needle), "{needle}: {out}");
        }
        assert!(parse_script("{}").is_err() && parse_script("[]").unwrap().is_empty());
        // Per selected layer: rename them Item 1, Item 2.
        let rename = json!([{"tool":"update","each":true,"params":{"id":"$selected","name":"Item $n"}}]);
        ed.select_ids(&[], false);
        let (out, e) = run(&mut ed, "run_script", json!({"calls":rename}));
        assert!(e && out.to_string().contains("nothing is selected"), "{out}");
        let kids = ed.doc().children(ed.doc().first_page()).to_vec();
        ed.select_ids(&kids, false);
        let (out, e) = run(&mut ed, "run_script", json!({"calls":rename}));
        assert!(!e && out["ran"] == 2, "{out}");
        let names: Vec<String> = kids.iter().map(|k| ed.doc().get(*k).unwrap().name.clone()).collect();
        assert_eq!(names, ["Item 1", "Item 2"]);
        let (out, e) = run(&mut ed, "delete_script", json!({"name":"Two shapes"}));
        assert!(!e && out["scripts"].as_array().unwrap().is_empty(), "{out}");
    }
}
