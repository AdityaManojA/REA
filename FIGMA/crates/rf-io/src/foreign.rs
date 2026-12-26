//! Import of other design and drawing formats: DXF, Sketch, PDF (and PDF-compatible AI),
//! PSD and Penpot. Each importer adds layers to the first page of a document and counts
//! what it had to leave out. No file, network or font access beyond the given bytes.

use std::collections::BTreeMap;
use std::io::Read;

use kurbo::{Affine, BezPath, Shape, Size};
use rf_model::{Document, ImagePaint, ImageScaleMode, NewNode, NodeId, NodeKind, NodeProps, Paint, Stroke, TextProps};

use crate::{bad, IoError};

/// Largest file accepted, in bytes.
pub const MAX_FOREIGN_BYTES: usize = 128 * 1024 * 1024;
/// At most this many nodes are created by one import.
pub const MAX_FOREIGN_NODES: usize = 50_000;
/// Extensions `import_foreign_into` accepts (lower case).
pub const FOREIGN_EXTENSIONS: [&str; 6] = ["sketch", "penpot", "pdf", "ai", "psd", "dxf"];

/// What an import added.
#[derive(Debug)]
pub struct ForeignImport {
    /// The new top-level layers on the document's first page, back to front.
    pub nodes: Vec<NodeId>,
    /// Skipped or approximated features and how often they occurred, by name.
    pub unsupported: BTreeMap<&'static str, usize>,
}

/// Imports `bytes`, a file called `name` with extension `ext`, onto `doc`'s first page.
/// On error `doc` gains no layer (images already added stay unused).
pub fn import_foreign_into(doc: &mut Document, bytes: &[u8], name: &str, ext: &str) -> Result<ForeignImport, IoError> {
    if bytes.len() > MAX_FOREIGN_BYTES {
        return Err(bad(format!("file larger than {} MB", MAX_FOREIGN_BYTES / (1024 * 1024))));
    }
    let ext = ext.to_ascii_lowercase();
    let page = doc.first_page();
    let before = doc.children(page).len();
    // Parsers may recurse or panic on crafted input: run on a thread with a generous stack.
    let result = std::thread::scope(|s| {
        std::thread::Builder::new()
            .name("rf-import".into())
            .stack_size(64 * 1024 * 1024)
            .spawn_scoped(s, || {
                let mut b = Build { doc: &mut *doc, unsupported: BTreeMap::new(), count: 0 };
                match ext.as_str() {
                    "dxf" => crate::dxf_in::import(&mut b, bytes, name),
                    "sketch" => crate::sketch_in::import(&mut b, bytes),
                    "pdf" | "ai" => crate::pdf_in::import(&mut b, bytes),
                    "psd" => crate::psd_in::import(&mut b, bytes, name),
                    "penpot" => crate::penpot::import(&mut b, bytes),
                    _ => Err(bad(format!(".{ext} files cannot be imported"))),
                }?;
                Ok(b.unsupported)
            })
            .map_err(|e| bad(format!("could not start the importer: {e}")))?
            .join()
            .unwrap_or_else(|_| Err(bad("the file could not be parsed")))
    });
    let nodes: Vec<NodeId> = doc.children(page)[before..].to_vec();
    // Nothing invalid may reach the editor.
    let result = result.and_then(|u| {
        if nodes.is_empty() {
            return Err(bad("the file has nothing rf can import"));
        }
        crate::validate_clip(doc)?;
        Ok(u)
    });
    match result {
        Ok(unsupported) => Ok(ForeignImport { nodes, unsupported }),
        Err(e) => {
            for id in nodes {
                let _ = doc.remove(id);
            }
            Err(e)
        }
    }
}

/// The nodes an importer is adding.
pub(crate) struct Build<'a> {
    pub doc: &'a mut Document,
    pub unsupported: BTreeMap<&'static str, usize>,
    count: usize,
}

impl Build<'_> {
    pub fn page(&self) -> NodeId {
        self.doc.first_page()
    }

    pub fn skip(&mut self, what: &'static str) {
        *self.unsupported.entry(what).or_default() += 1;
    }

    /// Appends `n` to `parent`.
    pub fn add(&mut self, parent: NodeId, mut n: NewNode) -> Result<NodeId, IoError> {
        self.count += 1;
        if self.count > MAX_FOREIGN_NODES {
            return Err(bad(format!("the file has more than {MAX_FOREIGN_NODES} elements")));
        }
        let side = |v: f64| if v.is_finite() { v.clamp(0.0, 1e7) } else { 0.0 };
        n.size = Size::new(side(n.size.width), side(n.size.height));
        if !n.transform.as_coeffs().iter().all(|v| v.is_finite()) {
            n.transform = Affine::IDENTITY;
        }
        let i = self.doc.children(parent).len();
        self.doc.insert(parent, i, n).map_err(|e| bad(e.to_string()))
    }

    /// Moves each source page's layers (top-level ids) right of the previous ones.
    pub fn side_by_side(&mut self, pages: &[Vec<NodeId>]) {
        let mut right: Option<f64> = None;
        for layers in pages {
            let bounds = layers.iter().filter_map(|id| rf_scene::node_bounds(self.doc, *id)).reduce(|a, b| a.union(b));
            let Some(bounds) = bounds else { continue };
            let dx = right.map_or(0.0, |r| r + 100.0 - bounds.x0);
            for id in layers {
                if let Some(n) = self.doc.get_mut(*id) {
                    n.transform = Affine::translate((dx, 0.0)) * n.transform;
                }
            }
            right = Some(bounds.x1 + dx);
        }
    }

    /// A vector layer for `path`, given in `parent`'s coordinates. `None` when there is
    /// nothing to draw.
    pub fn vector(
        &mut self,
        parent: NodeId,
        name: &str,
        mut path: BezPath,
        fills: Vec<Paint>,
        strokes: Vec<Stroke>,
    ) -> Result<Option<NodeId>, IoError> {
        let bb = path.bounding_box();
        let ok = [bb.x0, bb.y0, bb.x1, bb.y1].iter().all(|v| v.is_finite() && v.abs() < 1e7);
        if !ok || path.elements().len() < 2 || (fills.is_empty() && strokes.is_empty()) {
            return Ok(None);
        }
        path.apply_affine(Affine::translate(-bb.origin().to_vec2()));
        let mut n = NewNode::new(NodeKind::Vector, name, bb.size());
        n.transform = Affine::translate(bb.origin().to_vec2());
        n.props = NodeProps::Vector { path };
        n.fills = fills;
        n.strokes = strokes;
        self.add(parent, n).map(Some)
    }

    /// An image fill for encoded `bytes`; `None` (counted) when rf cannot read them.
    pub fn image_paint(&mut self, bytes: &[u8], mode: ImageScaleMode) -> Option<Paint> {
        let blob = crate::image_blob_from_bytes(bytes).ok();
        let id = blob.and_then(|b| self.doc.add_image(b).ok());
        if id.is_none() {
            self.skip("unreadable or oversized image");
        }
        Some(Paint::Image(ImagePaint::new(id?, mode)))
    }

    /// A text layer. Its box is `size` (with the text's own resize mode), or fitted to the
    /// text when `None`. `None` is returned (counted) for text rf cannot hold.
    pub fn text(&mut self, parent: NodeId, name: &str, props: TextProps, transform: Affine, size: Option<Size>, fills: Vec<Paint>) -> Result<Option<NodeId>, IoError> {
        if !props.is_valid() {
            self.skip("unreadable text");
            return Ok(None);
        }
        let size = size.unwrap_or_else(|| rf_render::measure_text(&props, 0.0));
        let mut n = NewNode::new(NodeKind::Text, name, size);
        n.transform = transform;
        n.props = NodeProps::Text(props);
        n.fills = fills;
        self.add(parent, n).map(Some)
    }
}

pub(crate) type Zip<'a> = zip::ZipArchive<std::io::Cursor<&'a [u8]>>;

/// A file inside a zip archive, at most `MAX_FOREIGN_BYTES` when inflated.
pub(crate) fn zip_entry(zip: &mut Zip, path: &str, budget: &mut usize) -> Option<Vec<u8>> {
    let file = zip.by_name(path).ok()?;
    let mut out = Vec::new();
    file.take(*budget as u64 + 1).read_to_end(&mut out).ok()?;
    // The budget is shared by every entry of the archive, so inflated data stays bounded.
    *budget = budget.checked_sub(out.len())?;
    Some(out)
}

pub(crate) fn open_zip(bytes: &[u8]) -> Result<Zip<'_>, IoError> {
    zip::ZipArchive::new(std::io::Cursor::new(bytes)).map_err(|e| bad(format!("not a zip archive: {e}")))
}
