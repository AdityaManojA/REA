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
use crate::{bad, IoError};

/// A frame exported as a small web page.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct CodeExport {
    /// `index.html`.
    pub html: String,
    /// `styles.css`.
    pub css: String,
    /// Files under `assets/`: (path relative to the export folder, contents).
    pub assets: Vec<(String, Vec<u8>)>,
    /// What was left out or approximated, one line per layer and issue.
    pub notes: Vec<String>,
}

/// Exports node `id` (usually a frame) and its visible subtree.
pub fn export_code(doc: &Document, id: NodeId, unit: CssUnit) -> Result<CodeExport, IoError> {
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
    };
    w.cx.assets = "assets/";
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
        html,
        css,
        assets: w.assets,
        notes: w.cx.notes,
    })
}

/// Writes `index.html`, `styles.css` and the assets into `folder` (created if missing).
/// Returns the files written.
pub fn write_code_export(e: &CodeExport, folder: &Path) -> Result<Vec<PathBuf>, IoError> {
    let mut files = vec![
        (folder.join("index.html"), e.html.as_bytes()),
        (folder.join("styles.css"), e.css.as_bytes()),
    ];
    for (rel, bytes) in &e.assets {
        files.push((folder.join(rel), bytes.as_slice()));
    }
    std::fs::create_dir_all(folder.join("assets")).map_err(IoError::Io)?;
    for (path, bytes) in &files {
        std::fs::write(path, bytes).map_err(IoError::Io)?;
    }
    Ok(files.into_iter().map(|(p, _)| p).collect())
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
}

impl Writer<'_> {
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
            let content = match &n.props {
                rf_model::NodeProps::Text(t) => escape(&t.content),
                _ => String::new(),
            };
            let _ = writeln!(self.body, "{pad}<p class=\"{class}\">{content}</p>");
            self.rules.push_str(&rule(&format!(".{class}"), &decls));
            self.rules.push('\n');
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
            let _ = writeln!(
                self.body,
                "{pad}<img class=\"{class}\" src=\"assets/{file}\" alt=\"{}\">",
                escape(&n.name)
            );
            self.rules.push_str(&rule(&format!(".{class}"), &decls));
            self.rules.push('\n');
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
        self.rules.push_str(&rule(&format!(".{class}"), &decls));
        self.rules.push('\n');
        if kids.is_empty() {
            let _ = writeln!(self.body, "{pad}<div class=\"{class}\"></div>");
            return;
        }
        let _ = writeln!(self.body, "{pad}<div class=\"{class}\">");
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
        let _ = writeln!(
            self.body,
            "{pad}<img class=\"{class}\" src=\"{file}\" alt=\"{}\">",
            escape(&n.name)
        );
        self.add_asset(file, svg.into_bytes());
        self.rules.push_str(&rule(&format!(".{class}"), &decls));
        self.rules.push('\n');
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
