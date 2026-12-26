//! import_html (wave 13, code to design): a web page, or rf's own React + Tailwind export, as
//! a frame with auto layout.

use std::path::Path;

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::dispatch::{edit, schema, Mode, ToolOutput, ToolSpec};
use crate::{err, format_id, render, Ctx, ToolError, ToolResult};

const IMPORT_HTML: &str = concat!(
    "Import a web page as editable layers: one frame with auto layout (block flow as a vertical layout, flexbox as rows or ",
    "columns that may wrap, CSS grid as a grid, tables as grids), text with mixed styles, backgrounds and gradients, ",
    "borders, corner radii, shadows, blurs, opacity, clipping, images and inline SVG. Give path (an .html or .htm page, or ",
    "rf's own React + Tailwind export .jsx, inside the document's folder; the style sheets and images it links are read from ",
    "that folder, never from the network) or html (the markup itself; linked files then come from the document's folder). ",
    "width: the viewport in CSS px (default 1440). Scripts do not run: pages built by JavaScript, and other React ",
    "components, must be rendered to HTML first. parent: a container for the frame (default the page). One undo step. ",
    "Returns the frame's id, name and size, and what was left out."
);

#[derive(Debug, Clone, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ImportHtmlParams {
    /// An .html, .htm or .jsx file inside the document's folder (relative path, at most 8 MB).
    #[serde(default)]
    pub path: Option<String>,
    /// The markup itself, instead of a file.
    #[serde(default)]
    pub html: Option<String>,
    /// The viewport width in CSS px (100 to 10000; default 1440).
    #[serde(default)]
    pub width: Option<f64>,
    /// Container for the frame (default: the page).
    #[serde(default)]
    pub parent: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, JsonSchema)]
pub struct HtmlImported {
    /// The new frame.
    pub id: String,
    pub name: String,
    pub width: f64,
    pub height: f64,
    /// Left out or approximated, e.g. "imported with 2 unsupported features: CSS float (1), …".
    #[serde(skip_serializing_if = "Option::is_none")]
    pub unsupported: Option<String>,
}

pub(crate) fn tools(_mode: Mode) -> Vec<ToolSpec> {
    vec![ToolSpec { name: "import_html", description: IMPORT_HTML, input_schema: schema::<ImportHtmlParams>(), annotations: edit(false, false) }]
}

pub(crate) fn call(ctx: &mut Ctx<'_>, name: &str, args: Value) -> Result<ToolOutput, Value> {
    match name {
        "import_html" => Ok(ToolOutput::json(crate::dispatch::parse::<ImportHtmlParams>(name, args).and_then(|p| ctx.import_html(&p)))),
        _ => Err(args),
    }
}

impl Ctx<'_> {
    pub fn import_html(&mut self, p: &ImportHtmlParams) -> ToolResult<HtmlImported> {
        let dir = self.dir()?;
        let width = p.width.unwrap_or(rf_io::DEFAULT_VIEWPORT);
        if !(width.is_finite() && (rf_io::MIN_VIEWPORT..=rf_io::MAX_VIEWPORT).contains(&width)) {
            return err(format!("width {width} is out of range"), "give a viewport width from 100 to 10000 CSS px");
        }
        let (text, base, name, jsx) = match (&p.path, &p.html) {
            (Some(rel), None) => {
                let path = render::resolve_input_path(&dir, rel, &rf_io::HTML_EXTENSIONS)?;
                let bytes = render::read_limited(&path, rf_io::MAX_HTML_BYTES)?;
                let text = String::from_utf8(bytes).map_err(|_| ToolError::new("the page is not UTF-8 text", "save it as UTF-8"))?;
                let jsx = path.extension().is_some_and(|e| e.eq_ignore_ascii_case("jsx"));
                let name = path.file_name().map_or_else(|| "Page".into(), |n| n.to_string_lossy().into_owned());
                let base = path.parent().map_or_else(|| dir.clone(), Path::to_path_buf);
                (text, base, name, jsx)
            }
            (None, Some(html)) if html.len() <= rf_io::MAX_HTML_BYTES => (html.clone(), dir.clone(), "Page".to_string(), false),
            (None, Some(_)) => return err("html is larger than 8 MB", "import a smaller page"),
            _ => return err("give either path or html", "path: an .html, .htm or .jsx file in the document's folder; html: the markup"),
        };
        let parent = p.parent.as_deref().map(|s| self.container(s)).transpose()?;
        let files = rf_io::html_files_in(&base, &dir);
        let src = rf_io::HtmlSource { name: &name, width, jsx, files: &files };
        let mut doc = rf_model::Document::new(0);
        let imp = rf_io::import_html_into(&mut doc, &text, &src)
            .map_err(|e| ToolError::new(format!("could not import the page: {e}"), "give an HTML page, or rf's React + Tailwind export"))?;
        let unsupported = rf_io::unsupported_summary(&imp.unsupported);
        self.room_for(doc.len().saturating_sub(1))?;
        self.edit("Import HTML", |s| {
            let made = s.ed.paste(&doc, kurbo::Vec2::ZERO);
            let Some(&frame) = made.first() else {
                return err("the page could not be added", "the document's images may be full (256 MB decoded)");
            };
            if let Some(parent) = parent {
                if s.doc().get(frame).and_then(|n| n.parent) != Some(parent) {
                    let index = s.doc().children(parent).len();
                    if !s.ed.move_node(frame, parent, index) {
                        return err("could not move the frame into parent", "pass a frame, group or the root");
                    }
                }
            }
            s.select(&made);
            let n = s.doc().get(frame).ok_or_else(|| ToolError::new("the frame is missing", "try again"))?;
            Ok(HtmlImported { id: format_id(frame), name: n.name.clone(), width: n.size.width, height: n.size.height, unsupported })
        })
    }
}
