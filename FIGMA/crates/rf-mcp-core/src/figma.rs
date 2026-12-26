//! import_figma (wave 9): a Figma REST API file response (JSON) added as new pages.

use std::path::{Component, Path, PathBuf};

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::dispatch::{edit, schema, Mode, ToolOutput, ToolSpec};
use crate::{format_id, render, Ctx, ToolError, ToolResult};

const IMPORT_FIGMA: &str = concat!(
    "Import a Figma REST API file response (the JSON of GET /v1/files/:key, best fetched with geometry=paths) from the ",
    "document's folder (relative path, <= 256 MB): each of its pages is added after the last page, with frames, groups, ",
    "sections, components, shapes, vectors and text as editable layers (fills, strokes, effects, constraints, auto layout, ",
    "layout grids). images: a folder (relative) of the file's image fills named by image reference (<ref>.png etc.); default ",
    "<name>_images or images beside the file. Instances become plain frames. One undo step. Returns the new page ids and ",
    "what was skipped."
);

#[derive(Debug, Clone, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ImportFigmaParams {
    /// A .json file inside the document's folder.
    pub path: String,
    /// A folder inside the document's folder holding image fills named by image reference.
    #[serde(default)]
    pub images: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, JsonSchema)]
pub struct FigmaImported {
    /// The new pages, in order (the first is shown).
    pub pages: Vec<String>,
    /// Skipped or approximated features, e.g. "imported with 2 unsupported features: STICKY layer (1), ...".
    #[serde(skip_serializing_if = "Option::is_none")]
    pub unsupported: Option<String>,
}

pub(crate) fn tools(_mode: Mode) -> Vec<ToolSpec> {
    vec![ToolSpec { name: "import_figma", description: IMPORT_FIGMA, input_schema: schema::<ImportFigmaParams>(), annotations: edit(false, false) }]
}

pub(crate) fn call(ctx: &mut Ctx<'_>, name: &str, args: Value) -> Result<ToolOutput, Value> {
    match name {
        "import_figma" => Ok(ToolOutput::json(crate::dispatch::parse::<ImportFigmaParams>(name, args).and_then(|p| ctx.import_figma(&p)))),
        _ => Err(args),
    }
}

/// `rel` as an existing folder inside `dir` (canonical).
fn resolve_folder(dir: &Path, rel: &str) -> ToolResult<PathBuf> {
    let hint = "give a folder relative to the document's folder";
    let p = Path::new(rel);
    if rel.is_empty() || rel.chars().any(char::is_control) || !p.components().all(|c| matches!(c, Component::Normal(_) | Component::CurDir)) {
        return Err(ToolError::new(format!("images {rel:?} is empty, absolute or contains \"..\""), hint));
    }
    match std::fs::canonicalize(dir.join(p)) {
        Ok(full) if full.starts_with(dir) && full.is_dir() => Ok(full),
        _ => Err(ToolError::new(format!("images {rel:?} is not a folder inside the document's folder"), hint)),
    }
}

impl Ctx<'_> {
    pub fn import_figma(&mut self, p: &ImportFigmaParams) -> ToolResult<FigmaImported> {
        let dir = self.dir()?;
        let path = render::resolve_input_path(&dir, &p.path, &["json"])?;
        let images = match &p.images {
            Some(rel) => Some(resolve_folder(&dir, rel)?),
            None => rf_io::figma_images_beside(&path).and_then(|d| std::fs::canonicalize(d).ok()).filter(|d| d.starts_with(&dir)),
        };
        let bytes = render::read_limited(&path, rf_io::MAX_FIGMA_JSON_BYTES)?;
        let text = String::from_utf8(bytes).map_err(|_| ToolError::new("the file is not UTF-8 text", "save it as UTF-8"))?;
        let lookup = images.map(rf_io::figma_image_dir);
        let none = |_: &str| None;
        let look: &dyn Fn(&str) -> Option<Vec<u8>> = match &lookup {
            Some(f) => f,
            None => &none,
        };
        let imp = rf_io::import_figma_json(&text, look)
            .map_err(|e| ToolError::new(format!("could not import {:?}: {e}", p.path), "pass the JSON of a Figma REST file response"))?;
        self.room_for(imp.doc.len())?;
        let unsupported = imp.summary();
        self.edit("Import Figma file", |s| {
            let pages = s.ed.add_pages_from(&imp.doc, "Import Figma file");
            if pages.is_empty() {
                return Err(ToolError::new("no page could be added", "the document may already have 200 pages"));
            }
            Ok(FigmaImported { pages: pages.iter().map(|id| format_id(*id)).collect(), unsupported })
        })
    }
}
