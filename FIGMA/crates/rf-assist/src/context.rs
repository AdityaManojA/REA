//! What the model sees: the tools it is offered, a compact summary of the document added
//! to each request, and the safety check run before each tool call.

use rf_editor::Editor;
use rf_mcp_core::{format_id, is_read_only, kind_name, list_tools, parse_id, Mode};
use rf_model::{Document, NodeId, NodeKind};
use serde_json::Value;

use crate::{clip, ToolDef};

/// The default set: reading, editing, layout (create/update fields), styles, variables,
/// components and render. Smaller sets work better with fewer, familiar tools.
const CURATED: [&str; 23] = [
    "doc_summary",
    "get_tree",
    "get_nodes",
    "get_selection",
    "set_selection",
    "create",
    "update",
    "arrange",
    "delete",
    "duplicate",
    "repeat",
    "batch",
    "list_styles",
    "create_style",
    "update_style",
    "list_variables",
    "set_variable",
    "bind_variable",
    "create_component",
    "create_instance",
    "detach",
    "render",
    "inspect",
];

/// Never offered: file writes and reads (the assistant never touches files), and undo/redo
/// (it would undo the user's own steps; the user undoes the assistant with Ctrl+Z), also
/// through the command registry's run_command (edit.undo).
const NEVER: [&str; 10] = [
    "save",
    "export",
    "export_png",
    "export_code",
    "import_svg",
    "undo_redo",
    "list_commands",
    "run_command",
    "prototype_record",
    "library_link",
];

/// The tools offered to the model: the curated set, or (`all`) every live tool but `NEVER`.
pub fn tool_defs(all: bool) -> Vec<ToolDef> {
    list_tools(Mode::Live)
        .into_iter()
        .filter(|t| !NEVER.contains(&t.name) && (all || CURATED.contains(&t.name)))
        .map(|t| {
            let mut schema = t.input_schema;
            if let Some(o) = schema.as_object_mut() {
                o.remove("$schema");
            }
            ToolDef {
                name: t.name.to_string(),
                description: t.description.to_string(),
                schema,
            }
        })
        .collect()
}

/// Characters of layer rows in the context.
const TREE_CHARS: usize = 3000;
const LIST_ITEMS: usize = 30;
const SELECTION_ITEMS: usize = 20;

fn row(doc: &Document, id: NodeId) -> String {
    let Some(n) = doc.get(id) else {
        return format_id(id);
    };
    let b = rf_scene::world_bounds(doc, id).unwrap_or_default();
    format!(
        "{} {} \"{}\" {:.0},{:.0} {:.0}x{:.0}",
        format_id(id),
        kind_name(n.kind),
        clip(&n.name, 40),
        b.x0,
        b.y0,
        b.width(),
        b.height()
    )
}

/// A short list with "and N more".
fn list(items: Vec<String>) -> String {
    if items.is_empty() {
        return "none".into();
    }
    let more = items.len().saturating_sub(LIST_ITEMS);
    let mut s = items
        .into_iter()
        .take(LIST_ITEMS)
        .collect::<Vec<_>>()
        .join(", ");
    if more > 0 {
        s.push_str(&format!(" and {more} more"));
    }
    s
}

/// Every node under `id`, depth-first, with its depth below `id`.
fn walk(doc: &Document, id: NodeId, depth: usize, out: &mut Vec<(NodeId, usize)>) {
    for c in doc.children(id) {
        out.push((*c, depth));
        walk(doc, *c, depth + 1, out);
    }
}

/// The document as the model sees it with each request: page, selection, layers (capped),
/// style, variable and component names.
pub fn doc_context(ed: &Editor) -> String {
    let doc = ed.doc();
    let page = ed.current_page();
    let page_name = doc.get(page).map_or("", |n| n.name.as_str());
    let mut s = format!(
        "Current page: \"{page_name}\" (root id {}); the document has {} page(s).\n",
        format_id(page),
        doc.pages().len()
    );
    let sel = ed.selection();
    if sel.is_empty() {
        s.push_str("Selection: nothing selected.\n");
    } else {
        s.push_str(&format!("Selection ({}):\n", sel.len()));
        for id in sel.iter().take(SELECTION_ITEMS) {
            s.push_str(&format!("- {}\n", row(doc, *id)));
        }
    }
    let mut nodes = Vec::new();
    walk(doc, page, 0, &mut nodes);
    s.push_str("Layers on this page (id kind \"name\" x,y wxh; indented = inside):\n");
    let mut used = 0;
    for (i, (id, depth)) in nodes.iter().enumerate() {
        let line = format!("{}{}\n", "  ".repeat(*depth), row(doc, *id));
        if used + line.len() > TREE_CHARS {
            s.push_str(&format!(
                "… {} more layers (call get_tree to see them)\n",
                nodes.len() - i
            ));
            break;
        }
        used += line.len();
        s.push_str(&line);
    }
    if nodes.is_empty() {
        s.push_str("(the page is empty)\n");
    }
    let data = doc.data();
    s.push_str(&format!(
        "Styles: {}\n",
        list(data.styles.values().map(|st| st.name.clone()).collect())
    ));
    let vars = data
        .variables
        .iter()
        .flat_map(|c| {
            c.variables
                .iter()
                .map(move |v| format!("{}/{}", c.name, v.name))
        })
        .collect();
    s.push_str(&format!("Variables: {}\n", list(vars)));
    let mut all = Vec::new();
    walk(doc, doc.root(), 0, &mut all);
    let comps = all
        .iter()
        .filter(|(id, _)| doc.get(*id).is_some_and(|n| n.kind == NodeKind::Symbol))
        .map(|(id, _)| row(doc, *id))
        .collect();
    s.push_str(&format!("Components: {}\n", list(comps)));
    s
}

/// Layers removed or replaced above this ask the user first.
pub const ASK_ABOVE: usize = 5;

/// Why the user must allow this call first, or `None`: it removes or replaces more than
/// `ASK_ABOVE` layers (counting what is inside them), or changes layers on another page.
pub fn needs_ask(ed: &Editor, name: &str, args: &Value) -> Option<String> {
    if is_read_only(name) {
        return None;
    }
    let doc = ed.doc();
    let subtree = |id: NodeId| {
        let mut v = Vec::new();
        walk(doc, id, 0, &mut v);
        1 + v.len()
    };
    let ids = |v: &Value| -> Vec<NodeId> {
        v["ids"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(|s| parse_id(s.as_str()?).ok())
            .filter(|id| doc.get(*id).is_some())
            .collect()
    };
    let removed: usize = match name {
        "delete" | "boolean" => ids(args).into_iter().map(subtree).sum(),
        "batch" => args["ops"]
            .as_array()
            .into_iter()
            .flatten()
            .filter(|op| op["tool"] == "delete")
            .map(|op| ids(&op["params"]).into_iter().map(subtree).sum::<usize>())
            .sum(),
        _ => 0,
    };
    if removed > ASK_ABOVE {
        return Some(format!(
            "The assistant wants to remove or replace {removed} layers ({name})."
        ));
    }
    let mut mentioned = Vec::new();
    collect_ids(args, &mut mentioned);
    let page = ed.current_page();
    let other = mentioned
        .into_iter()
        .filter_map(|id| rf_scene::page_of(doc, id))
        .find(|p| *p != page)?;
    let other_name = doc.get(other).map_or("", |n| n.name.as_str());
    Some(format!(
        "The assistant wants to change layers on another page (\"{other_name}\") with {name}."
    ))
}

/// Every string in `v` that parses as a node id (unknown ones are dropped by `page_of`).
fn collect_ids(v: &Value, out: &mut Vec<NodeId>) {
    match v {
        Value::String(s) => out.extend(parse_id(s).ok()),
        Value::Array(a) => a.iter().for_each(|x| collect_ids(x, out)),
        Value::Object(o) => o.values().for_each(|x| collect_ids(x, out)),
        _ => {}
    }
}
