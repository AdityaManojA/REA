//! The tool table: names, descriptions, input schemas, hints, and ONE dispatcher from an
//! untrusted `(name, arguments)` pair to a tool. Both servers (headless file and live app)
//! are thin shells over [`list_tools`] and [`call_tool`], so they cannot drift apart.

use schemars::generate::SchemaSettings;
use schemars::JsonSchema;
use serde::de::DeserializeOwned;
use serde::Serialize;
use serde_json::Value;

use crate::*;

/// Where the tools run: on a file without a window, or inside the running app.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Mode {
    Headless,
    Live,
}

/// Behaviour hints, as MCP's tool annotations.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Hints {
    pub read_only_hint: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub destructive_hint: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub idempotent_hint: Option<bool>,
    pub open_world_hint: bool,
}

pub(crate) const READ: Hints = Hints { read_only_hint: true, destructive_hint: None, idempotent_hint: None, open_world_hint: false };

pub(crate) const fn edit(destructive: bool, idempotent: bool) -> Hints {
    Hints { read_only_hint: false, destructive_hint: Some(destructive), idempotent_hint: Some(idempotent), open_world_hint: false }
}

/// One tool as `tools/list` describes it.
#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ToolSpec {
    pub name: &'static str,
    pub description: &'static str,
    pub input_schema: Value,
    pub annotations: Hints,
}

/// One piece of a tool result.
#[derive(Debug, Clone, PartialEq)]
pub enum Content {
    Text(String),
    /// PNG bytes.
    Png(Vec<u8>),
}

/// A tool result: content blocks, and whether the call failed (a tool error, with a hint).
#[derive(Debug, Clone, PartialEq)]
pub struct ToolOutput {
    pub content: Vec<Content>,
    pub is_error: bool,
}

impl ToolOutput {
    pub fn error(e: &ToolError) -> Self {
        ToolOutput { content: vec![Content::Text(format!("error: {}\nhint: {}", e.message, e.hint))], is_error: true }
    }

    pub(crate) fn json<T: Serialize>(r: ToolResult<T>) -> Self {
        match r.and_then(|v| serde_json::to_string(&v).map_err(|e| ToolError::new(format!("could not encode the result: {e}"), "retry"))) {
            Ok(s) => ToolOutput { content: vec![Content::Text(s)], is_error: false },
            Err(e) => Self::error(&e),
        }
    }

    /// The first text block (tests and logs).
    pub fn text(&self) -> &str {
        self.content.iter().find_map(|c| match c {
            Content::Text(t) => Some(t.as_str()),
            Content::Png(_) => None,
        }).unwrap_or("")
    }
}

/// Appended to every tool that takes or returns geometry.
macro_rules! coords {
    () => {
        " Coordinates: world units (= pixels at 100%), origin at the canvas top-left, y grows \
         downward; x, y, w, h are a node's world-space bounding box. Ids look like \"1:23\"."
    };
}

pub const DOC_SUMMARY: &str = concat!(
    "Overview of the open document: file name, unsaved-changes flag, root id, artboards ",
    "(id, name, bounds), node and selection counts, undo/redo availability. Call this first. ",
    "Edits are NOT saved automatically: call save to write the file.",
    coords!()
);
pub const GET_TREE: &str = concat!(
    "List nodes depth-first, back to front, as rows {id, kind, name, parent, depth, x, y, w, h, ",
    "visible, locked, child_count}. root: subtree to list (default: whole document); depth 1..6 ",
    "(default 2); limit 1..500 (default 100); pass next_cursor as cursor for the next page.",
    coords!()
);
pub const GET_NODES: &str = concat!(
    "Full properties of up to 50 nodes: bounds, local size, rotation (degrees), fills and strokes ",
    "(bottom to top; hex, or a paint object for gradients / paint opacity), opacity, blend_mode, ",
    "corner radii, clips_content (frames), mask (when used as one), constraints, text properties, line end points, children, flags, styles (linked shared styles), layout_grids (frames), handoff (annotations, dev links, ready status), prototype (interactions, missing destinations, overflow, scroll).",
    coords!()
);
pub const GET_SELECTION: &str = concat!("Ids and union bounds of the current selection (in the app: what the user has selected now).", coords!());
pub const SET_SELECTION: &str =
    "Select nodes by id (replaces the selection, or adds with additive=true; [] clears). Not an undo step. Ids look like \"1:23\".";
pub const CREATE: &str = concat!(
    "Create one node; returns id and bounds. kind: rect | ellipse (arc {start, sweep, inner_ratio}: an arc, pie or donut) | polygon (sides) | star (points, ",
    "inner_ratio) | frame (in a frame: nested, else an artboard; layout_grids) | section (labelled area on the page for frames and layers; ",
    "no parent): x, y, w, h >= 1; line (x1, y1, x2, y2); ",
    "text (x, y, text.content; w wraps; h needs text.auto_resize fixed). ",
    "parent: a frame, group or the root (default: the artboard under the node, else the root). ",
    "fill (hex or gradient), stroke {color, width}, fills/strokes; null = none; opacity, blend_mode, ",
    "corner_radius, clips_content (frame), constraints. ",
    "One undo step; selects it.",
    coords!()
);
pub const UPDATE: &str = concat!(
    "Change one node: any of x, y, w, h (bounding box), ",
    "rotation (degrees), corner_radius, arc (ellipses), clips_content, mask, constraints, fill(s), stroke(s), opacity, ",
    "blend_mode (as in create), name, visible, locked, text {content, ",
    "font_size, family, weight, italic, align, line_height (\"auto\"/\"120%\"/\"28px\"), letter_spacing, ",
    "paragraph_spacing, case, underline, strikethrough, vertical_align, auto_resize}, style (link shared ",
    "styles: see list_styles), handoff {annotations, links, ready} (developer notes and links; ready marks a top-level frame), prototype {interactions, overflow, scroll}. Text: w = wrap ",
    "width, h needs fixed. Locked nodes need ",
    "locked:false in the same call. One undo step; repeating the same call changes nothing.",
    coords!()
);
pub const ARRANGE: &str = concat!(
    "Arrange nodes with exactly one of: {dx, dy} move by; {z: front|back|forward|backward} restack ",
    "among siblings; {parent, index?} move into a frame/group/the root keeping world position ",
    "(index 0 = back, default front). One undo step.",
    coords!()
);
pub const DELETE: &str =
    "Delete nodes (with their children). Unknown, locked and root ids are skipped and listed under ignored. One undo step. Ids look like \"1:23\".";
pub const DUPLICATE: &str = concat!(
    "Copy up to 50 nodes (with children) just above the originals, offset by dx, dy (default 10, 10). ",
    "Returns the copies' ids. One undo step.",
    coords!()
);
pub const REPEAT: &str = concat!(
    "Make count (1..=200) further copies of sources (ids), each shifted by dx, dy from the previous, ",
    "just above their originals. overrides: [{copy (1-based), node (index in sources, default 0), set}] ",
    "where set holds update's fields (text {content}, fill, w, name, x, y ...). One undo step. Returns ",
    "the copies' ids per copy. Use for rows, list items and chart bars; works in batch.",
    coords!()
);
pub const BOOLEAN: &str = concat!(
    "Combine two or more layers (ids; groups count as their contents; no text or artboards) into one ",
    "vector node that replaces them, painted like the bottom-most: op union | subtract (bottom-most ",
    "minus the rest) | intersect | exclude. Curves are flattened (within 0.01) and refitted. One undo ",
    "step; returns the new id and bounds.",
    coords!()
);
pub const UNDO_REDO: &str =
    "Undo or redo 1..50 steps (action: undo | redo). Returns the labels of the steps undone/redone.";
pub const RENDER: &str = concat!(
    "Render to a PNG image to check your work: the whole document (default) or one node's bounds. ",
    "scale 0.1..4 (default 1 px per unit); the longest side is capped at 1568 px (scale is reduced and ",
    "a note says so). Transparent where nothing is drawn.",
    coords!()
);
pub const SAVE: &str = "Write the document to its .rf file (atomic). Nothing is saved until this is called.";
pub const EXPORT_PNG: &str = concat!(
    "Export a PNG file. path: relative to the document's folder, ending in .png, no \"..\" ",
    "(e.g. \"exports/card.png\"; the folder must exist). node: optional; scale 0.1..4 (default 2, capped ",
    "at 8192 px).",
    coords!()
);
pub const EXPORT: &str = concat!(
    "Export nodes (ids; default: whole document) as png, jpg (white background), svg or pdf (vector, one ",
    "page per node, real text; the result lists any warnings for what it leaves out, such as effects). path: ",
    "relative to the document's folder, ending in the format's extension, no \"..\". scale 0.01..8 (default 1; ",
    "PNG/JPG capped at 8192 px; ignored by PDF)."
);
pub const IMPORT_SVG: &str = concat!(
    "Import a file from the document's folder (relative path) as editable layers: .svg as one group ",
    "named after the file, in SVG units (text becomes text layers, clip paths and masks rf masks, drop shadows and blurs effects; other filters and patterns are skipped); .dxf (ASCII) as a white frame with one group per DXF layer; .sketch (pages side by side, artboards, ",
    "symbols, text, images); .pdf or PDF-compatible .ai (a frame per page, text as outlines); .psd (8-bit, image layers and folders); .penpot (uncompressed layout). ",
    "Under parent (default the page). One undo step. Returns the new layers' ids, each followed by its ",
    "children, and any skipped features. Image fills: create/update take fill ",
    "{\"type\":\"image\",\"image_path\":\"photo.png\",\"mode\":\"fill|fit|crop|tile\"} plus optional \"adjust\": {exposure, contrast, saturation, temperature, tint} each -1..1."
);
pub const BATCH: &str = concat!(
    "Run up to 200 edits as ONE undo step labelled label. ops: [{tool, params}] where tool is create, ",
    "update, arrange, delete, duplicate, repeat or set_selection and params are that tool's parameters. ",
    "\"$N\" in params = the id made by op N (1-based; create, or a single copy). reply: full (default), ",
    "ids or none (count + bounds): pick ids/none for big builds. defaults: fields merged into creates that ",
    "omit them. Any failure rolls back everything and names the op.",
    coords!()
);
pub const LIST_PAGES: &str =
    "List the document's pages {id, name, current}. Every other tool works on the current page (in the app: the page the user sees).";
pub const SET_PAGE: &str =
    "Make page id current (from list_pages). Clears the selection; in the app the user's view switches to it. Not an undo step.";
pub const ADD_PAGE: &str = "Add an empty page (optional name) after the last one and make it current. One undo step.";
pub const GET_VIEWPORT: &str = concat!(
    "What the user is looking at in the app: the visible world region {x, y, w, h}, the zoom (screen ",
    "pixels per unit) and the canvas size in screen pixels. Pair with get_selection to work on what the ",
    "user is looking at.",
    coords!()
);
pub const SET_VIEWPORT: &str = concat!(
    "Move the user's view: {fit: \"all\"} or {fit: [ids]} zooms to fit; or {x, y, zoom?} centres the view ",
    "on a world point (zoom 0.02..256). Not an undo step; use sparingly, the user may be working there.",
    coords!()
);

/// How the server introduces itself.
pub fn instructions(mode: Mode) -> &'static str {
    match mode {
        Mode::Headless => "This server edits one rf vector design document (.rf).\n\
1. Call doc_summary, then get_tree (and get_nodes for details) before editing.\n\
2. Coordinates are world pixels, origin top-left, y down; ids look like \"1:23\".\n\
3. Use batch for multi-step edits: one undo step, all-or-nothing; \"$N\" refers to op N's new id.\n\
4. Call render to look at the result before and after larger changes.\n\
5. Edits are not saved automatically: call save when the user wants the file written.\n\
6. Errors include a hint saying how to fix the call; undo_redo reverts mistakes.",
        Mode::Live => "This server edits the document open in the running rf app, live: the user sees every edit \
and can undo it (Ctrl+Z); each call or batch is one undo step.\n\
1. Call doc_summary, then get_tree (and get_nodes for details) before editing.\n\
2. get_selection is what the user has selected right now and get_viewport what they are looking at: \
use them when the user says \"this\" or \"here\".\n\
3. Coordinates are world pixels, origin top-left, y down; ids look like \"1:23\".\n\
4. Use batch for multi-step edits: one undo step, all-or-nothing; \"$N\" refers to op N's new id.\n\
5. Call render to look at the result before and after larger changes.\n\
6. Edits are not saved automatically: call save only when the user asks.\n\
7. A refused call (the user is dragging, the app is busy) can be retried shortly.",
    }
}

/// Input schema of `T` as MCP wants it: JSON Schema 2020-12, root type object, no root
/// title or description.
pub(crate) fn schema<T: JsonSchema>() -> Value {
    let mut v = serde_json::to_value(SchemaSettings::draft2020_12().into_generator().into_root_schema_for::<T>()).unwrap_or(Value::Null);
    if let Some(o) = v.as_object_mut() {
        o.remove("title");
        o.remove("description");
        if o.get("type").is_none() {
            o.insert("type".into(), Value::String("object".into()));
        }
    }
    v
}

/// A module's tools in a mode, and its dispatcher: runs a tool of its own or hands the
/// arguments back.
type Group = (fn(Mode) -> Vec<ToolSpec>, fn(&mut Ctx<'_>, &str, Value) -> Result<ToolOutput, Value>);

/// Tool groups that live entirely in their own module (wave 4): listed after the core tools
/// and tried before them. Adding a tool to one is a change inside that module.
const GROUPS: [Group; 12] = [
    (crate::layout::tools, crate::layout::call),
    (crate::styles::tools, crate::styles::call),
    (crate::components::tools, crate::components::call),
    (crate::variables::tools, crate::variables::call),
    (crate::inspect::tools, crate::inspect::call),
    (crate::prototype::tools, crate::prototype::call),
    (crate::present::tools, crate::present::call),
    (crate::figma::tools, crate::figma::call),
    (crate::html::tools, crate::html::call),
    (crate::commands::tools, crate::commands::call),
    (crate::library::tools, crate::library::call),
    (crate::scripts::tools, crate::scripts::call),
];

/// Every tool available in `mode`, in a stable order.
pub fn list_tools(mode: Mode) -> Vec<ToolSpec> {
    let t = |name, description, input_schema, annotations| ToolSpec { name, description, input_schema, annotations };
    let mut v = vec![
        t("doc_summary", DOC_SUMMARY, schema::<NoParams>(), READ),
        t("get_tree", GET_TREE, schema::<GetTreeParams>(), READ),
        t("get_nodes", GET_NODES, schema::<IdsParams>(), READ),
        t("get_selection", GET_SELECTION, schema::<NoParams>(), READ),
        t("set_selection", SET_SELECTION, schema::<SetSelectionParams>(), edit(false, true)),
        t("create", CREATE, schema::<CreateParams>(), edit(false, false)),
        t("update", UPDATE, schema::<UpdateParams>(), edit(false, true)),
        t("arrange", ARRANGE, schema::<ArrangeParams>(), edit(false, false)),
        t("delete", DELETE, schema::<IdsParams>(), edit(true, true)),
        t("duplicate", DUPLICATE, schema::<DuplicateParams>(), edit(false, false)),
        t("repeat", REPEAT, schema::<RepeatParams>(), edit(false, false)),
        t("boolean", BOOLEAN, schema::<BooleanParams>(), edit(true, false)),
        t("undo_redo", UNDO_REDO, schema::<UndoRedoParams>(), edit(true, false)),
        t("render", RENDER, schema::<RenderParams>(), READ),
        t("save", SAVE, schema::<NoParams>(), edit(true, true)),
        t("export_png", EXPORT_PNG, schema::<ExportPngParams>(), edit(true, true)),
        t("export", EXPORT, schema::<ExportParams>(), edit(true, true)),
        t("import_svg", IMPORT_SVG, schema::<ImportSvgParams>(), edit(false, false)),
        t("batch", BATCH, schema::<BatchParams>(), edit(true, false)),
        t("list_pages", LIST_PAGES, schema::<NoParams>(), READ),
        t("set_page", SET_PAGE, schema::<SetPageParams>(), edit(false, true)),
        t("add_page", ADD_PAGE, schema::<AddPageParams>(), edit(false, false)),
    ];
    for (tools, _) in GROUPS {
        v.extend(tools(mode));
    }
    if mode == Mode::Live {
        v.push(t("get_viewport", GET_VIEWPORT, schema::<NoParams>(), READ));
        v.push(t("set_viewport", SET_VIEWPORT, schema::<SetViewportParams>(), edit(false, true)));
    }
    v
}

/// True for tools that never change the document, the selection or the view.
pub fn is_read_only(name: &str) -> bool {
    matches!(name, "doc_summary" | "get_tree" | "get_nodes" | "get_selection" | "render" | "get_viewport" | "list_pages")
        || GROUPS.iter().any(|(tools, _)| tools(Mode::Live).iter().any(|t| t.name == name && t.annotations.read_only_hint))
}

pub(crate) fn parse<T: DeserializeOwned>(tool: &str, args: Value) -> ToolResult<T> {
    // A missing arguments object is the same as an empty one.
    let args = if args.is_null() { Value::Object(Default::default()) } else { args };
    serde_json::from_value(args).map_err(|e| ToolError::new(format!("invalid arguments for {tool}: {e}"), format!("check the {tool} tool's input schema")))
}

/// Runs tool `name` with untrusted `args` against `ctx`. Unknown tools, tools not offered in
/// `mode` and malformed arguments are tool errors (with a hint), never panics.
pub fn call_tool(ctx: &mut Ctx, mode: Mode, name: &str, mut args: Value) -> ToolOutput {
    macro_rules! run {
        ($method:ident) => {{
            match parse::<NoParams>(name, args) {
                Ok(_) => ToolOutput::json(ctx.$method()),
                Err(e) => ToolOutput::error(&e),
            }
        }};
        ($method:ident, $ty:ty) => {{
            match parse::<$ty>(name, args) {
                Ok(p) => ToolOutput::json(ctx.$method(&p)),
                Err(e) => ToolOutput::error(&e),
            }
        }};
    }
    if !list_tools(mode).iter().any(|t| t.name == name) {
        let e = ToolError::new(format!("unknown tool {:?}", truncate(name, 40)), "call tools/list for the available tools");
        return ToolOutput::error(&e);
    }
    for (_, call) in GROUPS {
        match call(ctx, name, args) {
            Ok(out) => return out,
            Err(back) => args = back,
        }
    }
    match name {
        "doc_summary" => match parse::<NoParams>(name, args) {
            Ok(_) => ToolOutput::json(Ok(ctx.doc_summary())),
            Err(e) => ToolOutput::error(&e),
        },
        "get_selection" => match parse::<NoParams>(name, args) {
            Ok(_) => ToolOutput::json(Ok(ctx.get_selection())),
            Err(e) => ToolOutput::error(&e),
        },
        "get_tree" => run!(get_tree, GetTreeParams),
        "get_nodes" => run!(get_nodes, IdsParams),
        "set_selection" => run!(set_selection, SetSelectionParams),
        "create" => run!(create, CreateParams),
        "update" => run!(update, UpdateParams),
        "arrange" => run!(arrange, ArrangeParams),
        "delete" => run!(delete, IdsParams),
        "duplicate" => run!(duplicate, DuplicateParams),
        "repeat" => run!(repeat, RepeatParams),
        "boolean" => run!(boolean, BooleanParams),
        "undo_redo" => run!(undo_redo, UndoRedoParams),
        "save" => run!(save),
        "export_png" => run!(export_png, ExportPngParams),
        "export" => run!(export, ExportParams),
        "import_svg" => run!(import_svg, ImportSvgParams),
        "batch" => run!(batch, BatchParams),
        "get_viewport" => run!(get_viewport),
        "list_pages" => match parse::<NoParams>(name, args) {
            Ok(_) => ToolOutput::json(Ok(ctx.list_pages())),
            Err(e) => ToolOutput::error(&e),
        },
        "set_page" => run!(set_page, SetPageParams),
        "add_page" => run!(add_page, AddPageParams),
        "set_viewport" => run!(set_viewport, SetViewportParams),
        "render" => match parse::<RenderParams>(name, args).and_then(|p| ctx.render(&p)) {
            Ok(img) => {
                let b = img.bounds;
                let mut line = format!(
                    "rendered {}×{} px at scale {} of world region x={} y={} w={} h={}",
                    img.width, img.height, img.scale, b.x, b.y, b.w, b.h
                );
                if let Some(n) = &img.note {
                    line.push_str("; ");
                    line.push_str(n);
                }
                ToolOutput { content: vec![Content::Png(img.png), Content::Text(line)], is_error: false }
            }
            Err(e) => ToolOutput::error(&e),
        },
        _ => ToolOutput::error(&ToolError::new(format!("unknown tool {name:?}"), "call tools/list")),
    }
}
