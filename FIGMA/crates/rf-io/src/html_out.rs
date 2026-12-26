//! HTML + CSS export of a frame (wave 5): a readable nested `<div>` tree with one class per
//! layer, text as text, image-only layers as `<img>` (their image files copied out), vector
//! shapes as SVG images, auto-layout frames as flexbox and every other child absolutely
//! positioned in its parent. What is not exported is listed in `notes` (and in a comment at
//! the top of the page) instead of being written wrongly.

use std::fmt::Write as _;
use std::path::{Path, PathBuf};

use kurbo::Affine;
use rf_model::{Document, NodeId, NodeKind, Paint};
use rf_scene::world_transform;

use crate::css::{
    css_ident, image_file_name, root_block, rule, CssNames, CssUnit, Cx, Decl, Place, Shape,
};
use crate::react_out::{component_name, tailwind};
use crate::{bad, IoError};

/// A frame exported as a small web page.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct CodeExport {
    /// The main file's name: `index.html`, or `<Component>.jsx` for React + Tailwind.
    pub main_file: String,
    /// The main file's text: the page (HTML) or the component (React).
    pub html: String,
    /// `styles.css`; for React only the `:root` custom properties (empty: no file).
    pub css: String,
    /// Files under `assets/`: (path relative to the export folder, contents).
    pub assets: Vec<(String, Vec<u8>)>,
    /// What was left out or approximated, one line per layer and issue.
    pub notes: Vec<String>,
}

/// Exports node `id` (usually a frame) and its visible subtree.
pub fn export_code(doc: &Document, id: NodeId, unit: CssUnit) -> Result<CodeExport, IoError> {
    export(doc, id, unit, false)
}

/// Like [`export_code`], but as a React function component styled with Tailwind classes.
pub fn export_react(doc: &Document, id: NodeId, unit: CssUnit) -> Result<CodeExport, IoError> {
    export(doc, id, unit, true)
}

fn export(doc: &Document, id: NodeId, unit: CssUnit, react: bool) -> Result<CodeExport, IoError> {
    let n = doc
        .get(id)
        .filter(|n| n.kind != NodeKind::Page && id != doc.root())
        .ok_or_else(|| bad("nothing to export: not a layer"))?;
    if !n.visible {
        return Err(bad("nothing to export: the layer is hidden"));
    }
    let names = CssNames::new(doc);
    let mut w = Writer {
        cx: Cx::new(doc, &names, unit),
        body: String::new(),
        rules: String::new(),
        classes: Vec::new(),
        assets: Vec::new(),
        react,
    };
    w.cx.assets = "assets/";
    if react {
        return Ok(w.component(id, &n.name));
    }
    w.element(id, Place::Root, 2);
    let title = escape(&n.name);
    let mut html =
        String::from("<!DOCTYPE html>\n<html lang=\"en\">\n<head>\n<meta charset=\"utf-8\">\n");
    html.push_str("<meta name=\"viewport\" content=\"width=device-width, initial-scale=1\">\n");
    let _ = write!(
        html,
        "<title>{title}</title>\n<link rel=\"stylesheet\" href=\"styles.css\">\n</head>\n<body>\n"
    );
    if !w.cx.notes.is_empty() {
        html.push_str("<!--\nExported by rf. Not exported as designed:\n");
        for note in &w.cx.notes {
            let _ = writeln!(html, "- {}", note.replace("--", "- -"));
        }
        html.push_str("-->\n");
    }
    html.push_str(&w.body);
    html.push_str("</body>\n</html>\n");
    let mut css = format!("/* {} — exported by rf */\n\n", n.name.replace("*/", "* /"));
    css.push_str(&root_block(&w.cx.vars));
    css.push_str("* {\n  box-sizing: border-box;\n  margin: 0;\n}\n\n");
    css.push_str(&w.rules);
    Ok(CodeExport {
        main_file: "index.html".into(),
        html,
        css,
        assets: w.assets,
        notes: w.cx.notes,
    })
}

impl CodeExport {
    /// The export's files: (path relative to the export folder, contents).
    pub fn files(&self) -> Vec<(&str, &[u8])> {
        let mut files = vec![(self.main_file.as_str(), self.html.as_bytes())];
        if !self.css.is_empty() {
            files.push(("styles.css", self.css.as_bytes()));
        }
        files.extend(self.assets.iter().map(|(rel, bytes)| (rel.as_str(), bytes.as_slice())));
        files
    }

    /// The files as one zip archive, at the paths [`write_code_export`] writes them to
    /// (for the browser, which downloads a file instead of writing a folder).
    pub fn to_zip(&self) -> Result<Vec<u8>, IoError> {
        use std::io::Write as _;
        let fail = |e: &dyn std::fmt::Display| IoError::Encode(e.to_string());
        let mut zip = zip::ZipWriter::new(std::io::Cursor::new(Vec::new()));
        for (path, bytes) in self.files() {
            zip.start_file(path, zip::write::SimpleFileOptions::default()).map_err(|e| fail(&e))?;
            zip.write_all(bytes).map_err(|e| fail(&e))?;
        }
        Ok(zip.finish().map_err(|e| fail(&e))?.into_inner())
    }
}

/// Writes `index.html`, `styles.css` and the assets into `folder` (created if missing).
/// Returns the files written.
pub fn write_code_export(e: &CodeExport, folder: &Path) -> Result<Vec<PathBuf>, IoError> {
    let files = e.files();
    std::fs::create_dir_all(folder.join("assets")).map_err(IoError::Io)?;
    for (rel, bytes) in &files {
        std::fs::write(folder.join(rel), bytes).map_err(IoError::Io)?;
    }
    Ok(files.into_iter().map(|(rel, _)| folder.join(rel)).collect())
}

fn escape(s: &str) -> String {
    s.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
}

struct Writer<'a> {
    cx: Cx<'a>,
    body: String,
    rules: String,
    classes: Vec<String>,
    assets: Vec<(String, Vec<u8>)>,
    /// Write JSX with Tailwind classes instead of HTML with a stylesheet.
    react: bool,
}

impl Writer<'_> {
    /// The element's styling attribute: a class name (its rule goes to the stylesheet), or
    /// Tailwind classes in React.
    fn style_attr(&mut self, class: &str, decls: &[Decl]) -> String {
        if self.react {
            return format!("className=\"{}\"", escape(&tailwind(decls)));
        }
        self.rules.push_str(&rule(&format!(".{class}"), decls));
        self.rules.push('\n');
        format!("class=\"{class}\"")
    }

    /// The end of a childless void tag.
    fn void(&self) -> &'static str {
        if self.react {
            " />"
        } else {
            ">"
        }
    }

    /// The React component for `id`: its tree as JSX in a function component.
    fn component(&mut self, id: NodeId, name: &str) -> CodeExport {
        self.element(id, Place::Root, 3);
        let comp = component_name(name);
        let mut css = String::new();
        css.push_str(&root_block(&self.cx.vars));
        let mut jsx = String::new();
        if !self.cx.notes.is_empty() {
            jsx.push_str("// Exported by rf. Not exported as designed:\n");
            for note in &self.cx.notes {
                let _ = writeln!(jsx, "// - {}", note.replace('\n', " "));
            }
            jsx.push('\n');
        }
        if !css.is_empty() {
            jsx.push_str("import \"./styles.css\";\n\n");
        }
        let _ = write!(
            jsx,
            "export default function {comp}() {{\n  return (\n{}  );\n}}\n",
            self.body
        );
        CodeExport {
            main_file: format!("{comp}.jsx"),
            html: jsx,
            css,
            assets: std::mem::take(&mut self.assets),
            notes: std::mem::take(&mut self.cx.notes),
        }
    }

    /// A class name from the layer's name (or kind), unique in the export.
    fn class(&mut self, id: NodeId) -> String {
        let n = self.cx.doc.get(id).expect("exported nodes exist");
        let base = Some(css_ident(&n.name))
            .filter(|s| !s.is_empty())
            .unwrap_or_else(|| css_ident(&format!("{:?}", n.kind)));
        let mut c = base.clone();
        let mut k = 2;
        while self.classes.contains(&c) {
            c = format!("{base}-{k}");
            k += 1;
        }
        self.classes.push(c.clone());
        c
    }

    fn add_asset(&mut self, path: String, bytes: Vec<u8>) {
        if !self.assets.iter().any(|(p, _)| *p == path) {
            self.assets.push((path, bytes));
        }
    }

    /// Writes element `id` (and its children) at `place`, indented by `depth` levels.
    fn element(&mut self, id: NodeId, place: Place, depth: usize) {
        let doc = self.cx.doc;
        let Some(n) = doc.get(id) else { return };
        let pad = "  ".repeat(depth - 1);
        let shape = Shape::of(doc, id);
        if n.is_mask {
            // Not drawn itself; `Cx::element` words the note.
            self.cx.element(id, place, shape);
            return;
        }
        let class = self.class(id);
        if shape == Shape::Svg {
            return self.svg_image(id, &class, place, &pad);
        }
        let mut decls = self.cx.element(id, place, shape);
        if shape == Shape::Text {
            let mut content = match &n.props {
                rf_model::NodeProps::Text(t) => escape(&t.content),
                _ => String::new(),
            };
            if self.react {
                content = content.replace('{', "&#123;").replace('}', "&#125;");
            }
            let attr = self.style_attr(&class, &decls);
            let _ = writeln!(self.body, "{pad}<p {attr}>{content}</p>");
            return;
        }
        // A childless layer showing just one image: an <img>.
        let visible: Vec<&Paint> = n.fills.iter().filter(|p| p.visible()).collect();
        let lone_image = match visible.as_slice() {
            [p] if n.children.is_empty()
                && n.strokes.iter().all(|s| !s.paint.visible())
                && n.effects.is_empty() =>
            {
                p.image()
            }
            _ => None,
        };
        if let Some(ip) = lone_image {
            let file = image_file_name(doc, &ip.image);
            if let Some(blob) = doc.image(&ip.image) {
                self.add_asset(format!("assets/{file}"), blob.bytes.to_vec());
            }
            if let Some(d) = decls.iter_mut().find(|d| d.prop == "background") {
                let fit = if d.value.contains("contain") {
                    "contain"
                } else if d.value.contains("repeat") && !d.value.contains("no-repeat") {
                    "none"
                } else {
                    "cover"
                };
                *d = Decl {
                    prop: "object-fit".into(),
                    value: fit.into(),
                };
            }
            let attr = self.style_attr(&class, &decls);
            let end = self.void();
            let _ = writeln!(
                self.body,
                "{pad}<img {attr} src=\"assets/{file}\" alt=\"{}\"{end}",
                escape(&n.name)
            );
            return;
        }
        for ip in n
            .fills
            .iter()
            .filter(|p| p.visible())
            .filter_map(Paint::image)
        {
            if let Some(blob) = doc.image(&ip.image) {
                self.add_asset(
                    format!("assets/{}", image_file_name(doc, &ip.image)),
                    blob.bytes.to_vec(),
                );
            }
        }
        // Children: in this element's flexbox, or absolutely positioned in its box.
        let space = self.space(id, place);
        let kids: Vec<(NodeId, Place)> = n
            .children
            .iter()
            .filter_map(|c| doc.get(*c))
            .filter(|c| c.visible)
            .map(|c| {
                let p = match &n.layout {
                    Some(l) if n.kind == NodeKind::Frame && !c.item.absolute => {
                        Place::Flow(l.direction)
                    }
                    _ => Place::Absolute(space),
                };
                (c.id, p)
            })
            .collect();
        let positioned = !matches!(place, Place::Absolute(_));
        if positioned && kids.iter().any(|(_, p)| matches!(p, Place::Absolute(_))) {
            decls.insert(
                0,
                Decl {
                    prop: "position".into(),
                    value: "relative".into(),
                },
            );
        }
        let attr = self.style_attr(&class, &decls);
        if kids.is_empty() {
            let _ = writeln!(self.body, "{pad}<div {attr}></div>");
            return;
        }
        let _ = writeln!(self.body, "{pad}<div {attr}>");
        for (c, p) in kids {
            self.element(c, p, depth + 1);
        }
        let _ = writeln!(self.body, "{pad}</div>");
    }

    /// World points to `id`'s CSS coordinates (origin at its box's top-left). A group's box
    /// is its bounding box in its parent's coordinates.
    fn space(&self, id: NodeId, place: Place) -> Affine {
        let doc = self.cx.doc;
        let own = world_transform(doc, id).map_or(Affine::IDENTITY, |t| t.inverse());
        if doc.get(id).is_some_and(|n| n.kind == NodeKind::Group) {
            let parent = match place {
                Place::Absolute(s) => s,
                _ => doc
                    .get(id)
                    .and_then(|n| n.parent)
                    .and_then(|p| world_transform(doc, p))
                    .map_or(Affine::IDENTITY, |t| t.inverse()),
            };
            if let Some(b) = rf_scene::node_bounds(doc, id) {
                let b = parent.transform_rect_bbox(b);
                return Affine::translate((-b.x0, -b.y0)) * parent;
            }
        }
        own
    }

    /// A vector shape as an SVG file shown by an `<img>` over the SVG's own bounds.
    fn svg_image(&mut self, id: NodeId, class: &str, place: Place, pad: &str) {
        let doc = self.cx.doc;
        let n = doc.get(id).expect("checked by the caller");
        let svg = match crate::export_svg(doc, &[id], 1.0) {
            Ok(s) => s,
            Err(e) => {
                self.cx
                    .note(n, &format!("could not be exported as SVG ({e})"));
                return;
            }
        };
        // Its decls give position or flex sizing; size and place come from the SVG's view box,
        // which covers strokes and shadows (and already holds rotation, opacity and blend).
        self.cx.note(
            n,
            "a vector shape: CSS cannot draw it; it is exported as an SVG image",
        );
        let view = view_box(&svg);
        let mut decls = Vec::new();
        let d = |p: &str, v: String| Decl {
            prop: p.into(),
            value: v,
        };
        if let (Place::Absolute(space), Some(vb)) = (place, view) {
            let b = space.transform_rect_bbox(vb);
            decls.push(d("position", "absolute".into()));
            decls.push(d("left", self.cx.len(b.x0)));
            decls.push(d("top", self.cx.len(b.y0)));
        }
        if let Some(vb) = view {
            decls.push(d("width", self.cx.len(vb.width())));
            decls.push(d("height", self.cx.len(vb.height())));
            if matches!(place, Place::Flow(_)) {
                decls.push(d("flex-shrink", "0".into()));
            }
        }
        let file = format!("assets/{class}.svg");
        let attr = self.style_attr(class, &decls);
        let end = self.void();
        let _ = writeln!(
            self.body,
            "{pad}<img {attr} src=\"{file}\" alt=\"{}\"{end}",
            escape(&n.name)
        );
        self.add_asset(file, svg.into_bytes());
    }
}

/// The `viewBox` of an SVG written by `export_svg` (world units).
fn view_box(svg: &str) -> Option<kurbo::Rect> {
    let start = svg.find("viewBox=\"")? + 9;
    let end = start + svg[start..].find('"')?;
    let v: Vec<f64> = svg[start..end]
        .split_whitespace()
        .filter_map(|s| s.parse().ok())
        .collect();
    match v.as_slice() {
        [x, y, w, h] => Some(kurbo::Rect::new(*x, *y, x + w, y + h)),
        _ => None,
    }
}

#[cfg(test)]
#[path = "html_out_tests.rs"]
mod tests;
