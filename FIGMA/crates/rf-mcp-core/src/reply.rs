//! Batch reply modes and batch-wide create defaults.

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::{json, Map, Value};

/// How much a batch reply says.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "lowercase")]
pub enum ReplyMode {
    /// Every op's full result (default).
    #[default]
    Full,
    /// One entry per op: its id(s).
    Ids,
    /// Only the op count and the bounds of everything changed.
    None,
}

/// The ids an op's result names, as one reply entry (create/update: an id; others: a list;
/// repeat: a list per copy).
pub(crate) fn affected(tool: &str, result: &Value) -> Value {
    let key = match tool {
        "create" | "update" => "id",
        "duplicate" => "ids",
        "arrange" => "changed",
        "delete" => "deleted",
        "repeat" => "copies",
        _ => return json!([]),
    };
    result.get(key).cloned().unwrap_or_else(|| json!([]))
}

/// Every id string inside `v`.
pub(crate) fn collect_ids(v: &Value, out: &mut Vec<String>) {
    match v {
        Value::String(s) => out.push(s.clone()),
        Value::Array(a) => a.iter().for_each(|x| collect_ids(x, out)),
        _ => {}
    }
}

/// `params` of a create op with `defaults` filled in for fields the op does not set. Object
/// values (text, stroke) merge one level deep; `text` only applies to text nodes.
pub(crate) fn with_defaults(mut params: Value, defaults: &Map<String, Value>) -> Value {
    let Some(obj) = params.as_object_mut() else { return params };
    let is_text = obj.get("kind").and_then(Value::as_str) == Some("text");
    for (k, d) in defaults {
        if k == "text" && !is_text {
            continue;
        }
        match (obj.get_mut(k), d) {
            (None, _) => {
                obj.insert(k.clone(), d.clone());
            }
            (Some(Value::Object(o)), Value::Object(dm)) => {
                for (k2, d2) in dm {
                    o.entry(k2.clone()).or_insert_with(|| d2.clone());
                }
            }
            _ => {}
        }
    }
    params
}
