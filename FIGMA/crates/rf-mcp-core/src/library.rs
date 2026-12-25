//! Library tools (wave 11): publish this document as a library, link library files, list
//! their assets, copy one in and pull in the changes. Libraries are read from disk on each
//! call. Linking reads a file inside the document's folder; a library linked in the app may
//! live elsewhere and is read where its link points.

use std::path::PathBuf;

use rf_model::{AssetKind, Document, LibraryLink, Published};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::dispatch::{edit, schema, ToolOutput, ToolSpec, READ};
use crate::{err, format_id, parse_id, Ctx, Mode, ToolError, ToolResult};

const PUBLISH: &str = "Publish this document as a library (publish: true, default) so other documents can link it and use its \
components, styles and variable collections; publish: false stops publishing. name: shown in other documents (default: the \
file name). The library keeps its id across renames. One undo step. Other documents see changes once this one is saved.";
const LINK: &str = "Link a library: path is a published .rf file inside this document's folder (relative). One undo step. \
Returns its id, name and assets (as library_list).";
const UNLINK: &str = "Unlink a library by id (copies already made stay, without update notices). One undo step.";
const LIST: &str = "The linked libraries (or only library: id) with their assets: kind (component, style, collection), id in \
the library, name, local: the copy's id here when imported, changed: true when the library's version differs from the copy. \
status: ok, missing (file not found), unreadable or not_a_library.";
const IMPORT: &str = "Copy asset (its id in the library, from library_list) of a linked library into this document with a link \
back, as one undo step: a component onto the current page right of its content (with the styles, variables and images it uses; \
nested library components link to their copies when imported first, else are detached), a style, or a whole variable \
collection. Returns the copy's id (a node, style or collection id); an asset already imported returns its copy.";
const UPDATE: &str = "Pull the changed assets of every linked library (or only library: id) into their copies, as ONE undo step. \
Components keep their id (instances follow; overrides on replaced layers reset), styles their id, collections match modes and \
variables by name (bindings keep working). Returns what was updated.";

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct PublishParams {
    pub publish: Option<bool>,
    pub name: Option<String>,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct LinkParams {
    pub path: String,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct LibraryParams {
    /// A linked library's id; default all.
    pub library: Option<String>,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ImportParams {
    pub library: String,
    /// The asset's id in the library.
    pub asset: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, JsonSchema)]
pub struct PublishedOut {
    pub published: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub id: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, JsonSchema)]
pub struct AssetOut {
    pub kind: String,
    pub id: String,
    pub name: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub local: Option<String>,
    pub changed: bool,
}

#[derive(Debug, Clone, PartialEq, Serialize, JsonSchema)]
pub struct LibraryOut {
    pub id: String,
    pub name: String,
    pub path: String,
    pub status: String,
    pub assets: Vec<AssetOut>,
}

#[derive(Debug, Clone, PartialEq, Serialize, JsonSchema)]
pub struct LibrariesOut {
    pub libraries: Vec<LibraryOut>,
}

#[derive(Debug, Clone, PartialEq, Serialize, JsonSchema)]
pub struct ImportedOut {
    pub kind: String,
    pub local: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, JsonSchema)]
pub struct UpdatedOut {
    pub updated: Vec<AssetOut>,
}

pub(crate) fn tools(_mode: Mode) -> Vec<ToolSpec> {
    let t = |name, description, input_schema, annotations| ToolSpec { name, description, input_schema, annotations };
    vec![
        t("library_publish", PUBLISH, schema::<PublishParams>(), edit(false, true)),
        t("library_link", LINK, schema::<LinkParams>(), edit(false, true)),
        t("library_unlink", UNLINK, schema::<LibraryParams>(), edit(false, true)),
        t("library_list", LIST, schema::<LibraryParams>(), READ),
        t("library_import", IMPORT, schema::<ImportParams>(), edit(false, true)),
        t("library_update", UPDATE, schema::<LibraryParams>(), edit(false, false)),
    ]
}

pub(crate) fn call(ctx: &mut Ctx<'_>, name: &str, args: Value) -> Result<ToolOutput, Value> {
    use crate::dispatch::parse;
    Ok(match name {
        "library_publish" => ToolOutput::json(parse::<PublishParams>(name, args).and_then(|p| ctx.library_publish(&p))),
        "library_link" => ToolOutput::json(parse::<LinkParams>(name, args).and_then(|p| ctx.library_link(&p))),
        "library_unlink" => ToolOutput::json(parse::<LibraryParams>(name, args).and_then(|p| ctx.library_unlink(&p))),
        "library_list" => ToolOutput::json(parse::<LibraryParams>(name, args).and_then(|p| ctx.library_list(&p))),
        "library_import" => ToolOutput::json(parse::<ImportParams>(name, args).and_then(|p| ctx.library_import(&p))),
        "library_update" => ToolOutput::json(parse::<LibraryParams>(name, args).and_then(|p| ctx.library_update(&p))),
        _ => return Err(args),
    })
}

fn kind_name(k: AssetKind) -> String {
    match k {
        AssetKind::Component => "component",
        AssetKind::Style => "style",
        AssetKind::Collection => "collection",
    }
    .into()
}

/// A loaded library, or why it could not be.
pub enum Loaded {
    Ok(Box<Document>),
    Missing,
    Unreadable(String),
    NotALibrary,
}

/// Loads the library file at `path`, checking it is the published library `id` (any
/// published library when `id` is `None`).
pub fn load_library(path: &std::path::Path, id: Option<&str>) -> Loaded {
    if !path.is_file() {
        return Loaded::Missing;
    }
    match rf_io::load_document(path) {
        Ok(d) => match rf_editor::library_id(&d) {
            Some(found) if id.is_none_or(|i| i == found) => Loaded::Ok(Box::new(d)),
            _ => Loaded::NotALibrary,
        },
        Err(e) => Loaded::Unreadable(e.to_string()),
    }
}

impl Ctx<'_> {
    fn link_path(&self, link: &LibraryLink) -> PathBuf {
        rf_io::resolve_library_path(self.path.as_deref(), &link.path)
    }

    fn links(&self, only: Option<&str>) -> ToolResult<Vec<LibraryLink>> {
        let links = self.ed.library().links.clone();
        match only {
            None => Ok(links),
            Some(id) => {
                let l = links.into_iter().find(|l| l.id == id).ok_or_else(|| ToolError::new(format!("no linked library {id:?}"), "library_list gives the linked libraries' ids"))?;
                Ok(vec![l])
            }
        }
    }

    fn loaded(&self, link: &LibraryLink) -> ToolResult<Document> {
        match load_library(&self.link_path(link), Some(&link.id)) {
            Loaded::Ok(d) => Ok(*d),
            Loaded::Missing => err(format!("the library file {:?} was not found", link.path), "move it back, or unlink and link it again"),
            Loaded::Unreadable(e) => err(format!("the library file {:?} could not be read: {e}", link.path), "open it in rf to check it"),
            Loaded::NotALibrary => err(format!("{:?} is no longer the published library {:?}", link.path, link.name), "publish it again, or unlink it"),
        }
    }

    pub fn library_publish(&mut self, p: &PublishParams) -> ToolResult<PublishedOut> {
        let mut lib = self.ed.library().clone();
        if p.publish.unwrap_or(true) {
            let default = self.path.as_deref().and_then(|p| p.file_stem()).map_or_else(|| "Library".to_string(), |s| s.to_string_lossy().into_owned());
            let name = match &p.name {
                Some(n) => crate::check_name(n)?,
                None => lib.published.as_ref().map_or(default, |x| x.name.clone()),
            };
            let id = lib.published.as_ref().map_or_else(|| rf_io::new_library_id(&self.path.as_deref().map(|p| p.display().to_string()).unwrap_or_default()), |x| x.id.clone());
            lib.published = Some(Published { id, name });
        } else {
            lib.published = None;
        }
        self.edit("Publish library", |s| {
            s.ed.set_library(lib);
            Ok(())
        })?;
        let pubd = self.ed.library().published.clone();
        Ok(PublishedOut { published: pubd.is_some(), id: pubd.as_ref().map(|x| x.id.clone()), name: pubd.map(|x| x.name) })
    }

    pub fn library_link(&mut self, p: &LinkParams) -> ToolResult<LibraryOut> {
        let path = crate::render::resolve_input_path(&self.dir()?, &p.path, &[rf_io::FILE_EXTENSION])?;
        if self.path.as_deref().and_then(|d| std::fs::canonicalize(d).ok()).is_some_and(|d| d == path) {
            return err("a document cannot link itself", "link another .rf file");
        }
        let lib = match load_library(&path, None) {
            Loaded::Ok(d) => *d,
            Loaded::NotALibrary => return err(format!("{:?} is not published as a library", p.path), "open it and publish it (library_publish) first"),
            Loaded::Missing => return err(format!("{:?} was not found", p.path), "give a path relative to the document's folder"),
            Loaded::Unreadable(e) => return err(format!("{:?} could not be read: {e}", p.path), "check it is an rf document"),
        };
        let pubd = lib.data().library.published.clone().expect("checked by load_library");
        let mut data = self.ed.library().clone();
        let link = LibraryLink { id: pubd.id.clone(), name: pubd.name, path: rf_io::library_link_path(self.path.as_deref(), &path) };
        match data.links.iter_mut().find(|l| l.id == link.id) {
            Some(l) => *l = link,
            None => data.links.push(link),
        }
        if !data.is_valid() {
            return err("too many linked libraries", format!("at most {}", rf_model::MAX_LIBRARY_LINKS));
        }
        self.edit("Link library", |s| {
            s.ed.set_library(data);
            Ok(())
        })?;
        let mut out = self.library_list(&LibraryParams { library: Some(pubd.id) })?;
        Ok(out.libraries.remove(0))
    }

    pub fn library_unlink(&mut self, p: &LibraryParams) -> ToolResult<LibrariesOut> {
        let Some(id) = p.library.as_deref() else { return err("give library: the id to unlink", "library_list gives the ids") };
        self.links(Some(id))?;
        let mut data = self.ed.library().clone();
        data.links.retain(|l| l.id != id);
        data.imports.retain(|i| i.library != id);
        self.edit("Unlink library", |s| {
            s.ed.set_library(data);
            Ok(())
        })?;
        self.library_list(&LibraryParams::default())
    }

    pub fn library_list(&self, p: &LibraryParams) -> ToolResult<LibrariesOut> {
        let mut libraries = Vec::new();
        for link in self.links(p.library.as_deref())? {
            let (status, assets) = match load_library(&self.link_path(&link), Some(&link.id)) {
                Loaded::Ok(lib) => {
                    let changed: Vec<_> = self.ed.library_changes(&lib).into_iter().map(|c| c.source).collect();
                    let assets = rf_editor::library_assets(&lib)
                        .into_iter()
                        .map(|a| {
                            let local = self.ed.library().import_of(&link.id, a.id).map(|i| format_id(i.local));
                            AssetOut { kind: kind_name(a.kind), id: format_id(a.id), name: a.name, changed: changed.contains(&a.id), local }
                        })
                        .collect();
                    ("ok", assets)
                }
                Loaded::Missing => ("missing", Vec::new()),
                Loaded::Unreadable(_) => ("unreadable", Vec::new()),
                Loaded::NotALibrary => ("not_a_library", Vec::new()),
            };
            libraries.push(LibraryOut { id: link.id, name: link.name, path: link.path, status: status.into(), assets });
        }
        Ok(LibrariesOut { libraries })
    }

    pub fn library_import(&mut self, p: &ImportParams) -> ToolResult<ImportedOut> {
        let link = self.links(Some(&p.library))?.remove(0);
        let lib = self.loaded(&link)?;
        let asset = parse_id(&p.asset)?;
        let a = rf_editor::library_assets(&lib)
            .into_iter()
            .find(|a| a.id == asset)
            .ok_or_else(|| ToolError::new(format!("the library has no asset {}", p.asset), "library_list gives its assets' ids"))?;
        let local = self.edit("Import from library", |s| s.ed.import_library_asset(&lib, a.kind, a.id).map_err(|e| ToolError::new(e.to_string(), "check the asset and the document")))?;
        Ok(ImportedOut { kind: kind_name(a.kind), local: format_id(local) })
    }

    pub fn library_update(&mut self, p: &LibraryParams) -> ToolResult<UpdatedOut> {
        let libs = self.links(p.library.as_deref())?.iter().map(|l| self.loaded(l)).collect::<ToolResult<Vec<_>>>()?;
        let refs: Vec<&Document> = libs.iter().collect();
        let done = self.edit("Update from libraries", |s| s.ed.update_from_libraries(&refs).map_err(|e| ToolError::new(e.to_string(), "retry")))?;
        Ok(UpdatedOut {
            updated: done.into_iter().map(|c| AssetOut { kind: kind_name(c.kind), id: format_id(c.source), name: c.name, local: Some(format_id(c.local)), changed: false }).collect(),
        })
    }
}

#[cfg(test)]
mod tests {
    use kurbo::Size;
    use rf_editor::Editor;
    use rf_model::{Color, ComponentLink, NewNode, NodeKind, Paint};
    use serde_json::json;

    use super::*;
    use crate::{call_tool, Host};

    struct NoGpu;
    impl Host for NoGpu {}

    fn run(ed: &mut Editor, path: &std::path::Path, name: &str, args: Value) -> (Value, bool) {
        let mut host = NoGpu;
        let mut ctx = Ctx::new(ed, Some(path), &mut host);
        let out = call_tool(&mut ctx, Mode::Headless, name, args);
        (serde_json::from_str(out.text()).unwrap_or_else(|_| Value::String(out.text().into())), out.is_error)
    }

    fn library_doc(color: Color) -> Editor {
        let mut d = Document::new(5);
        let page = d.first_page();
        let b = d.insert(page, 0, NewNode::new(NodeKind::Frame, "Button", Size::new(100.0, 40.0))).unwrap();
        d.get_mut(b).unwrap().link = Some(ComponentLink::Main);
        let mut r = NewNode::new(NodeKind::RoundedRectangle, "Label", Size::new(80.0, 20.0));
        r.fills = vec![Paint::Solid(color)];
        d.insert(b, 0, r).unwrap();
        Editor::new(d)
    }

    #[test]
    fn publish_link_list_import_and_update_over_mcp() {
        let dir = std::env::temp_dir().join(format!("rf-mcp-lib-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let (lib_path, doc_path) = (dir.join("ui.rf"), dir.join("app.rf"));
        let red = Color { r: 1.0, g: 0.0, b: 0.0, a: 1.0 };
        let mut lib = library_doc(red);
        let (out, e) = run(&mut lib, &lib_path, "library_publish", json!({"name":"UI kit"}));
        assert!(!e && out["published"] == true, "{out}");
        rf_io::save_document(lib.doc(), &lib_path).unwrap();

        let mut ed = Editor::new(Document::new(1));
        let (out, e) = run(&mut ed, &doc_path, "library_link", json!({"path":"nope.rf"}));
        assert!(e, "{out}");
        let (out, e) = run(&mut ed, &doc_path, "library_link", json!({"path":"ui.rf"}));
        assert!(!e, "{out}");
        assert_eq!((out["name"].as_str(), out["path"].as_str(), out["status"].as_str()), (Some("UI kit"), Some("ui.rf"), Some("ok")));
        let lib_id = out["id"].as_str().unwrap().to_string();
        let asset = out["assets"][0]["id"].as_str().unwrap().to_string();
        assert_eq!(out["assets"][0]["kind"], "component");
        let (out, e) = run(&mut ed, &doc_path, "library_import", json!({"library": lib_id, "asset": asset}));
        assert!(!e, "{out}");
        let local = parse_id(out["local"].as_str().unwrap()).unwrap();
        assert_eq!(ed.doc().get(local).unwrap().link, Some(ComponentLink::Main));
        let (out, _) = run(&mut ed, &doc_path, "library_list", json!({}));
        assert_eq!(out["libraries"][0]["assets"][0]["changed"], false);
        assert_eq!(out["libraries"][0]["assets"][0]["local"].as_str(), Some(format_id(local).as_str()));

        // The library changes on disk.
        let blue = Color { r: 0.0, g: 0.0, b: 1.0, a: 1.0 };
        let mut lib2 = library_doc(blue);
        lib2.set_library(lib.library().clone());
        rf_io::save_document(lib2.doc(), &lib_path).unwrap();
        let (out, _) = run(&mut ed, &doc_path, "library_list", json!({"library": lib_id}));
        assert_eq!(out["libraries"][0]["assets"][0]["changed"], true, "{out}");
        let (out, e) = run(&mut ed, &doc_path, "library_update", json!({}));
        assert!(!e && out["updated"].as_array().unwrap().len() == 1, "{out}");
        let label = ed.doc().children(local)[0];
        assert_eq!(ed.doc().get(label).unwrap().fills, vec![Paint::Solid(blue)]);
        let (out, _) = run(&mut ed, &doc_path, "library_list", json!({}));
        assert_eq!(out["libraries"][0]["assets"][0]["changed"], false);
        // A missing file is reported, not an error, by list; unlink drops it.
        std::fs::remove_file(&lib_path).unwrap();
        let (out, _) = run(&mut ed, &doc_path, "library_list", json!({}));
        assert_eq!(out["libraries"][0]["status"], "missing");
        let (out, e) = run(&mut ed, &doc_path, "library_unlink", json!({"library": lib_id}));
        assert!(!e && out["libraries"].as_array().unwrap().is_empty(), "{out}");
        let _ = std::fs::remove_dir_all(&dir);
    }
}
