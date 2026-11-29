//! `rf-mcp`: a stdio MCP server that lets an MCP client read and edit one `.rf` document.
//! Only protocol messages go to stdout; logs go to stderr.

use std::path::PathBuf;
use std::sync::{Arc, Mutex, MutexGuard};

use rf_mcp_core::{
    ArrangeParams, BatchParams, CreateParams, DuplicateParams, ExportParams, ExportPngParams, GetTreeParams, IdsParams,
    ImportSvgParams,
    RenderParams, Session, SetSelectionParams, ToolError, UndoRedoParams, UpdateParams,
};
use rmcp::handler::server::router::tool::ToolRouter;
use rmcp::handler::server::wrapper::Parameters;
use rmcp::model::{CallToolResult, ContentBlock};
use rmcp::{tool, tool_handler, tool_router, ServerHandler, ServiceExt};
use serde::Serialize;

/// Appended to every tool that takes or returns geometry.
macro_rules! coords {
    () => {
        " Coordinates: world units (= pixels at 100%), origin at the canvas top-left, y grows \
         downward; x, y, w, h are a node's world-space bounding box. Ids look like \"1:23\"."
    };
}

const DOC_SUMMARY: &str = concat!(
    "Overview of the open document: file name, unsaved-changes flag, root id, artboards ",
    "(id, name, bounds), node and selection counts, undo/redo availability. Call this first. ",
    "Edits are NOT saved automatically: call save to write the file.",
    coords!()
);
const GET_TREE: &str = concat!(
    "List nodes depth-first, back to front, as rows {id, kind, name, parent, depth, x, y, w, h, ",
    "visible, locked, child_count}. root: subtree to list (default: whole document); depth 1..6 ",
    "(default 2); limit 1..500 (default 100); pass next_cursor as cursor for the next page.",
    coords!()
);
const GET_NODES: &str = concat!(
    "Full properties of up to 50 nodes: bounds, local size, rotation (degrees), fills and strokes ",
    "(bottom to top; hex, or a paint object for gradients / paint opacity), opacity, blend_mode, ",
    "corner radii, text properties, line end points, children, flags.",
    coords!()
);
const GET_SELECTION: &str = concat!("Ids and union bounds of the current selection.", coords!());
const SET_SELECTION: &str =
    "Select nodes by id (replaces the selection, or adds with additive=true; [] clears). Not an undo step. Ids look like \"1:23\".";
const CREATE: &str = concat!(
    "Create one node; returns id and bounds. kind: rect | ellipse | polygon (sides) | star (points, ",
    "inner_ratio) | frame (in a frame: nested, else an artboard): x, y, w, h >= 1; line (x1, y1, x2, y2); ",
    "text (x, y, text.content; w wraps; h needs text.auto_resize fixed). ",
    "Default parent: the top-most artboard containing the node, else the root; or give parent (a frame, ",
    "group or the root). fill (hex or gradient), stroke {color, width}, fills/strokes; null = none; ",
    "opacity, blend_mode. ",
    "One undo step; the new node becomes the selection.",
    coords!()
);
const UPDATE: &str = concat!(
    "Change one node: any of x, y, w, h (new bounding box), rotation (degrees), corner_radius (rect), ",
    "fill / fills, stroke / strokes, opacity, blend_mode (as in create), name, visible, locked, text {content, ",
    "font_size, family, weight, italic, align, line_height (\"auto\"/\"120%\"/\"28px\"), letter_spacing, ",
    "paragraph_spacing, case, underline, strikethrough, vertical_align, auto_resize}. Text: w = wrap ",
    "width, h needs fixed. Locked nodes need ",
    "locked:false in the same call. One undo step; repeating the same call changes nothing.",
    coords!()
);
const ARRANGE: &str = concat!(
    "Arrange nodes with exactly one of: {dx, dy} move by; {z: front|back|forward|backward} restack ",
    "among siblings; {parent, index?} move into a frame/group/the root keeping world position ",
    "(index 0 = back, default front). One undo step.",
    coords!()
);
const DELETE: &str =
    "Delete nodes (with their children). Unknown, locked and root ids are skipped and listed under ignored. One undo step. Ids look like \"1:23\".";
const DUPLICATE: &str = concat!(
    "Copy up to 50 nodes (with children) just above the originals, offset by dx, dy (default 10, 10). ",
    "Returns the copies' ids. One undo step.",
    coords!()
);
const UNDO_REDO: &str =
    "Undo or redo 1..50 steps (action: undo | redo). Returns the labels of the steps undone/redone.";
const RENDER: &str = concat!(
    "Render to a PNG image to check your work: the whole document (default) or one node's bounds. ",
    "scale 0.1..4 (default 1 px per unit); the longest side is capped at 1568 px (scale is reduced and ",
    "a note says so). Transparent where nothing is drawn.",
    coords!()
);
const SAVE: &str = "Write the document to its .rf file (atomic). Nothing is saved until this is called.";
const EXPORT_PNG: &str = concat!(
    "Export a PNG file. path: relative to the document's folder, ending in .png, no \"..\" ",
    "(e.g. \"exports/card.png\"; the folder must exist). node: optional; scale 0.1..4 (default 2, capped ",
    "at 8192 px).",
    coords!()
);
const EXPORT: &str = concat!(
    "Export nodes (ids; default: whole document) as png, jpg (white background) or svg. path: relative ",
    "to the document's folder, ending in the format's extension, no \"..\". scale 0.01..8 (default 1; ",
    "PNG/JPG capped at 8192 px)."
);
const IMPORT_SVG: &str = concat!(
    "Import an .svg file from the document's folder (relative path, <= 16 MB) as one editable group ",
    "named after the file, in SVG units, under parent (default root). One undo step. Returns the group ",
    "id, its children and any skipped features (text, clip paths, masks, filters, patterns). Image fills: ",
    "create/update take fill {\"type\":\"image\",\"image_path\":\"photo.png\",\"mode\":\"fill|fit|crop|tile\"}."
);
const BATCH: &str = concat!(
    "Run up to 200 edits as ONE undo step labelled label. ops: [{tool, params}] where tool is create, ",
    "update, arrange, delete, duplicate or set_selection and params are that tool's parameters. A string ",
    "\"$N\" in params is replaced by the id made by op N (1-based; create, or duplicate of one node). ",
    "If any op fails, the whole batch is rolled back and the error names the op.",
    coords!()
);

#[derive(Clone)]
struct RfServer {
    session: Arc<Mutex<Session>>,
    tool_router: ToolRouter<Self>,
}

fn reply<T: Serialize>(r: Result<T, ToolError>) -> CallToolResult {
    match r {
        Ok(v) => match serde_json::to_string(&v) {
            Ok(s) => CallToolResult::success(vec![ContentBlock::text(s)]),
            Err(e) => CallToolResult::error(vec![ContentBlock::text(format!("error: could not encode the result: {e}"))]),
        },
        Err(e) => CallToolResult::error(vec![ContentBlock::text(format!("error: {}\nhint: {}", e.message, e.hint))]),
    }
}

fn base64(bytes: &[u8]) -> String {
    const T: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::with_capacity(bytes.len().div_ceil(3) * 4);
    for c in bytes.chunks(3) {
        let n = (u32::from(c[0]) << 16) | (u32::from(*c.get(1).unwrap_or(&0)) << 8) | u32::from(*c.get(2).unwrap_or(&0));
        for (i, shift) in [18, 12, 6, 0].into_iter().enumerate() {
            if i <= c.len() {
                out.push(T[(n >> shift) as usize & 63] as char);
            } else {
                out.push('=');
            }
        }
    }
    out
}

impl RfServer {
    fn s(&self) -> MutexGuard<'_, Session> {
        // A panic while holding the lock cannot leave a half-applied edit visible: every
        // edit is grouped and validated, so keep serving.
        self.session.lock().unwrap_or_else(|e| e.into_inner())
    }
}

#[tool_router]
impl RfServer {
    fn new(session: Session) -> Self {
        RfServer { session: Arc::new(Mutex::new(session)), tool_router: Self::tool_router() }
    }

    #[tool(description = DOC_SUMMARY, annotations(read_only_hint = true, open_world_hint = false))]
    fn doc_summary(&self) -> CallToolResult {
        reply(Ok(self.s().doc_summary()))
    }

    #[tool(description = GET_TREE, annotations(read_only_hint = true, open_world_hint = false))]
    fn get_tree(&self, Parameters(p): Parameters<GetTreeParams>) -> CallToolResult {
        reply(self.s().get_tree(&p))
    }

    #[tool(description = GET_NODES, annotations(read_only_hint = true, open_world_hint = false))]
    fn get_nodes(&self, Parameters(p): Parameters<IdsParams>) -> CallToolResult {
        reply(self.s().get_nodes(&p))
    }

    #[tool(description = GET_SELECTION, annotations(read_only_hint = true, open_world_hint = false))]
    fn get_selection(&self) -> CallToolResult {
        reply(Ok(self.s().get_selection()))
    }

    #[tool(
        description = SET_SELECTION,
        annotations(read_only_hint = false, destructive_hint = false, idempotent_hint = true, open_world_hint = false)
    )]
    fn set_selection(&self, Parameters(p): Parameters<SetSelectionParams>) -> CallToolResult {
        reply(self.s().set_selection(&p))
    }

    #[tool(
        description = CREATE,
        annotations(read_only_hint = false, destructive_hint = false, idempotent_hint = false, open_world_hint = false)
    )]
    fn create(&self, Parameters(p): Parameters<CreateParams>) -> CallToolResult {
        reply(self.s().create(&p))
    }

    #[tool(
        description = UPDATE,
        annotations(read_only_hint = false, destructive_hint = false, idempotent_hint = true, open_world_hint = false)
    )]
    fn update(&self, Parameters(p): Parameters<UpdateParams>) -> CallToolResult {
        reply(self.s().update(&p))
    }

    #[tool(
        description = ARRANGE,
        annotations(read_only_hint = false, destructive_hint = false, idempotent_hint = false, open_world_hint = false)
    )]
    fn arrange(&self, Parameters(p): Parameters<ArrangeParams>) -> CallToolResult {
        reply(self.s().arrange(&p))
    }

    #[tool(
        description = DELETE,
        annotations(read_only_hint = false, destructive_hint = true, idempotent_hint = true, open_world_hint = false)
    )]
    fn delete(&self, Parameters(p): Parameters<IdsParams>) -> CallToolResult {
        reply(self.s().delete(&p))
    }

    #[tool(
        description = DUPLICATE,
        annotations(read_only_hint = false, destructive_hint = false, idempotent_hint = false, open_world_hint = false)
    )]
    fn duplicate(&self, Parameters(p): Parameters<DuplicateParams>) -> CallToolResult {
        reply(self.s().duplicate(&p))
    }

    #[tool(
        description = UNDO_REDO,
        annotations(read_only_hint = false, destructive_hint = true, idempotent_hint = false, open_world_hint = false)
    )]
    fn undo_redo(&self, Parameters(p): Parameters<UndoRedoParams>) -> CallToolResult {
        reply(self.s().undo_redo(&p))
    }

    #[tool(description = RENDER, annotations(read_only_hint = true, open_world_hint = false))]
    fn render(&self, Parameters(p): Parameters<RenderParams>) -> CallToolResult {
        match self.s().render(&p) {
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
                CallToolResult::success(vec![ContentBlock::image(base64(&img.png), "image/png"), ContentBlock::text(line)])
            }
            Err(e) => reply::<()>(Err(e)),
        }
    }

    #[tool(
        description = SAVE,
        annotations(read_only_hint = false, destructive_hint = true, idempotent_hint = true, open_world_hint = false)
    )]
    fn save(&self) -> CallToolResult {
        let r = self.s().save();
        if let Ok(s) = &r {
            eprintln!("rf-mcp: saved {}", s.path);
        }
        reply(r)
    }

    #[tool(
        description = EXPORT_PNG,
        annotations(read_only_hint = false, destructive_hint = true, idempotent_hint = true, open_world_hint = false)
    )]
    fn export_png(&self, Parameters(p): Parameters<ExportPngParams>) -> CallToolResult {
        reply(self.s().export_png(&p))
    }

    #[tool(
        description = EXPORT,
        annotations(read_only_hint = false, destructive_hint = true, idempotent_hint = true, open_world_hint = false)
    )]
    fn export(&self, Parameters(p): Parameters<ExportParams>) -> CallToolResult {
        reply(self.s().export(&p))
    }

    #[tool(
        description = IMPORT_SVG,
        annotations(read_only_hint = false, destructive_hint = false, idempotent_hint = false, open_world_hint = false)
    )]
    fn import_svg(&self, Parameters(p): Parameters<ImportSvgParams>) -> CallToolResult {
        reply(self.s().import_svg(&p))
    }

    #[tool(
        description = BATCH,
        annotations(read_only_hint = false, destructive_hint = true, idempotent_hint = false, open_world_hint = false)
    )]
    fn batch(&self, Parameters(p): Parameters<BatchParams>) -> CallToolResult {
        reply(self.s().batch(&p))
    }
}

#[tool_handler(
    router = self.tool_router,
    name = "rf-mcp",
    instructions = "This server edits one rf vector design document (.rf).\n\
1. Call doc_summary, then get_tree (and get_nodes for details) before editing.\n\
2. Coordinates are world pixels, origin top-left, y down; ids look like \"1:23\".\n\
3. Use batch for multi-step edits: one undo step, all-or-nothing; \"$N\" refers to op N's new id.\n\
4. Call render to look at the result before and after larger changes.\n\
5. Edits are not saved automatically: call save when the user wants the file written.\n\
6. Errors include a hint saying how to fix the call; undo_redo reverts mistakes."
)]
impl ServerHandler for RfServer {}

const USAGE: &str = "usage: rf-mcp --file <path.rf> [--create]\n\
Serves the document over MCP on stdin/stdout. --create makes a new document (one white\n\
800x600 artboard) when the file does not exist. Edits are saved only by the save tool;\n\
unsaved changes are written to <file>.unsaved when the server stops.";

fn parse_args() -> Result<(PathBuf, bool), String> {
    let mut file = None;
    let mut create = false;
    let mut args = std::env::args_os().skip(1);
    while let Some(a) = args.next() {
        match a.to_str() {
            Some("--file") => file = Some(PathBuf::from(args.next().ok_or("--file needs a path")?)),
            Some("--create") => create = true,
            Some("--help" | "-h") => return Err(USAGE.into()),
            Some("--version" | "-V") => return Err(format!("rf-mcp {}", env!("CARGO_PKG_VERSION"))),
            _ => return Err(format!("unknown argument {a:?}\n{USAGE}")),
        }
    }
    let file = file.ok_or(USAGE)?;
    if !file.extension().is_some_and(|e| e.eq_ignore_ascii_case("rf")) {
        return Err(format!("{} is not a .rf file", file.display()));
    }
    Ok((file, create))
}

fn main() -> std::process::ExitCode {
    let (file, create) = match parse_args() {
        Ok(a) => a,
        Err(msg) => {
            eprintln!("{msg}");
            return std::process::ExitCode::from(2);
        }
    };
    let session = match Session::open(&file, create) {
        Ok(s) => s,
        Err(e) => {
            eprintln!("rf-mcp: {e}");
            return std::process::ExitCode::FAILURE;
        }
    };
    eprintln!("rf-mcp: serving {}", session.path().display());
    let runtime = match tokio::runtime::Builder::new_current_thread().enable_all().build() {
        Ok(r) => r,
        Err(e) => {
            eprintln!("rf-mcp: could not start the runtime: {e}");
            return std::process::ExitCode::FAILURE;
        }
    };
    let server = RfServer::new(session);
    let shared = server.session.clone();
    let result = runtime.block_on(async move {
        let service = server.serve(rmcp::transport::stdio()).await.map_err(|e| e.to_string())?;
        let cancel = service.cancellation_token();
        tokio::select! {
            r = service.waiting() => r.map(|_| ()).map_err(|e| e.to_string()),
            _ = tokio::signal::ctrl_c() => {
                eprintln!("rf-mcp: interrupted");
                cancel.cancel();
                Ok(())
            }
        }
    });
    if let Err(e) = &result {
        eprintln!("rf-mcp: server error: {e}");
    }
    let session = shared.lock().unwrap_or_else(|e| e.into_inner());
    match session.write_recovery() {
        Ok(Some(p)) => eprintln!("rf-mcp: unsaved changes written to {}", p.display()),
        Ok(None) => {}
        Err(e) => eprintln!("rf-mcp: could not write the recovery file: {e}"),
    }
    eprintln!("rf-mcp: stopped");
    // The stdin reader may still block on a pending read; do not wait for it.
    runtime.shutdown_background();
    if result.is_ok() { std::process::ExitCode::SUCCESS } else { std::process::ExitCode::FAILURE }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn base64_matches_rfc4648_vectors() {
        let cases = [("", ""), ("f", "Zg=="), ("fo", "Zm8="), ("foo", "Zm9v"), ("foob", "Zm9vYg=="), ("foobar", "Zm9vYmFy")];
        for (raw, enc) in cases {
            assert_eq!(base64(raw.as_bytes()), enc);
        }
        assert_eq!(base64(&[0xff, 0xfe, 0x00]), "//4A");
    }

    #[test]
    fn tool_descriptions_are_concise() {
        for d in [DOC_SUMMARY, GET_TREE, GET_NODES, CREATE, UPDATE, ARRANGE, DELETE, DUPLICATE, RENDER, SAVE, EXPORT_PNG, EXPORT, IMPORT_SVG, BATCH] {
            assert!(d.len() < 700, "keep descriptions concise: {d}");
        }
    }
}
