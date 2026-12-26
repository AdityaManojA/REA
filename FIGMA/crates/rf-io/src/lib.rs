//! File I/O for rf documents: validated JSON load/save and PNG encoding.

use kurbo::{PathEl, Rect};
use rf_model::{
    Document, Node, NodeId, NodeProps, MAX_FAMILY_CHARS, MAX_FONT_SIZE, MAX_FONT_WEIGHT, MAX_LINE_HEIGHT_PERCENT,
    MAX_LINE_HEIGHT_PX, MAX_POINT_COUNT, MAX_SPACING, MAX_STAR_RATIO, MAX_STYLE_RUNS, MAX_TEXT_CHARS, MIN_FONT_SIZE, MIN_FONT_WEIGHT,
    MIN_POINT_COUNT, MIN_STAR_RATIO,
};
use rf_model::{Paint, MAX_GRADIENT_STOPS, MAX_PAINTS, MIN_GRADIENT_STOPS};
use rf_model::{MAX_DASHES, MAX_MITER_LIMIT, MIN_DASHES, MIN_MITER_LIMIT};
use serde::{Deserialize, Serialize};
use std::collections::HashSet;
use std::fmt;
use std::io::{Read, Write};
use std::path::{Path, PathBuf};

pub const FILE_EXTENSION: &str = "rf";

const FORMAT_TAG: &str = "rf";
const VERSION: u32 = 1;
/// Files hold images as base64 (each image up to 32 MB encoded, about 43 MB as text): 128 MB
/// fits a document with a few large photos while bounding what a load reads and parses.
const MAX_FILE_BYTES: u64 = 128 * 1024 * 1024;

#[derive(Debug)]
pub enum IoError {
    Io(std::io::Error),
    Parse(String),
    UnsupportedVersion(u32),
    Invalid(String),
    Encode(String),
}

impl fmt::Display for IoError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            IoError::Io(e) => write!(f, "I/O error: {e}"),
            IoError::Parse(m) => write!(f, "could not parse file: {m}"),
            IoError::UnsupportedVersion(v) => write!(f, "unsupported file version {v}"),
            IoError::Invalid(m) => write!(f, "invalid document: {m}"),
            IoError::Encode(m) => write!(f, "encode error: {m}"),
        }
    }
}

impl std::error::Error for IoError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            IoError::Io(e) => Some(e),
            _ => None,
        }
    }
}

impl From<std::io::Error> for IoError {
    fn from(e: std::io::Error) -> Self {
        IoError::Io(e)
    }
}

#[derive(Serialize)]
struct FileRef<'a> {
    format: &'static str,
    version: u32,
    document: &'a Document,
}

#[derive(Deserialize)]
struct Header {
    format: String,
    version: u32,
}

#[derive(Deserialize)]
struct FileOwned {
    document: Document,
}

pub fn document_to_string(doc: &Document) -> Result<String, IoError> {
    validate(doc)?;
    serde_json::to_string_pretty(&FileRef {
        format: FORMAT_TAG,
        version: VERSION,
        document: doc,
    })
    .map_err(|e| IoError::Encode(e.to_string()))
}

pub fn document_from_str(s: &str) -> Result<Document, IoError> {
    let value: serde_json::Value = serde_json::from_str(s).map_err(|e| IoError::Parse(e.to_string()))?;
    let header = Header::deserialize(&value).map_err(|e| IoError::Parse(e.to_string()))?;
    if header.format != FORMAT_TAG {
        return Err(IoError::Invalid(format!("wrong format tag {:?}", header.format)));
    }
    if header.version != VERSION {
        return Err(IoError::UnsupportedVersion(header.version));
    }
    // Document stores nodes in a map, which silently merges duplicate ids; check the raw list.
    if let Some(nodes) = value
        .pointer("/document/nodes")
        .and_then(serde_json::Value::as_array)
    {
        let mut seen = HashSet::new();
        for n in nodes {
            if let Some(id) = n.get("id") {
                if !seen.insert(id.to_string()) {
                    return Err(IoError::Invalid(format!("duplicate node id {id}")));
                }
            }
        }
    }
    unique_style_ids(value.pointer("/document/styles"))?;
    let legacy = legacy_text_nodes(value.pointer("/document/nodes"));
    let mut file = FileOwned::deserialize(value).map_err(|e| IoError::Parse(e.to_string()))?;
    validate(&file.document)?;
    infer_text_modes(&mut file.document, &legacy);
    Ok(file.document)
}

/// Document stores styles in a map, which silently merges duplicate ids; check the raw list.
fn unique_style_ids(styles: Option<&serde_json::Value>) -> Result<(), IoError> {
    let mut seen = HashSet::new();
    for s in styles.and_then(serde_json::Value::as_array).into_iter().flatten() {
        if let Some(id) = s.get("id").filter(|id| !seen.insert(id.to_string())) {
            return Err(IoError::Invalid(format!("duplicate style id {id}")));
        }
    }
    Ok(())
}

/// Ids of the text nodes in a raw node list saved without an auto-resize mode.
fn legacy_text_nodes(nodes: Option<&serde_json::Value>) -> Vec<NodeId> {
    let Some(nodes) = nodes.and_then(serde_json::Value::as_array) else { return Vec::new() };
    nodes
        .iter()
        .filter(|n| n.pointer("/props/Text").and_then(serde_json::Value::as_object).is_some_and(|t| !t.contains_key("auto_resize")))
        .filter_map(|n| NodeId::deserialize(n.get("id")?).ok())
        .collect()
}

/// Gives each of `ids` (text saved before auto-resize modes) the mode it behaved like: auto
/// width when its box is as wide as its unwrapped text, else auto height.
fn infer_text_modes(doc: &mut Document, ids: &[NodeId]) {
    for id in ids {
        if let Some(n) = doc.get_mut(*id) {
            let size = n.size;
            if let NodeProps::Text(p) = &mut n.props {
                p.auto_resize = rf_render::infer_auto_resize(p, size);
            }
        }
    }
}

pub fn save_document(doc: &Document, path: &Path) -> Result<(), IoError> {
    let text = document_to_string(doc)?;
    atomic_write(path, text.as_bytes())
}

pub fn load_document(path: &Path) -> Result<Document, IoError> {
    load_with_limit(path, MAX_FILE_BYTES)
}

fn load_with_limit(path: &Path, limit: u64) -> Result<Document, IoError> {
    let file = std::fs::File::open(path)?;
    if file.metadata()?.len() > limit {
        return Err(IoError::Invalid(format!("file larger than {limit} bytes")));
    }
    // Bounded read in case the file grows or reports a wrong length.
    let mut buf = Vec::new();
    file.take(limit + 1).read_to_end(&mut buf)?;
    if buf.len() as u64 > limit {
        return Err(IoError::Invalid(format!("file larger than {limit} bytes")));
    }
    let text = String::from_utf8(buf).map_err(|e| IoError::Parse(e.to_string()))?;
    document_from_str(&text)
}

/// Crash-safe write: `bytes` go to a temp file beside `path`, are flushed to disk, then the
/// temp file is renamed over `path`, so `path` holds the old content or the new, never part of
/// either. A symlink stays a link (its target is replaced) and the file keeps its permissions.
pub fn atomic_write(path: &Path, bytes: &[u8]) -> Result<(), IoError> {
    use std::sync::atomic::{AtomicU32, Ordering};
    static COUNTER: AtomicU32 = AtomicU32::new(0);
    // Fails for a file that does not exist yet: the path is then used as given.
    let resolved = if path.is_symlink() { std::fs::canonicalize(path).ok() } else { None };
    let path = resolved.as_deref().unwrap_or(path);
    let name = path
        .file_name()
        .ok_or_else(|| IoError::Invalid("path has no file name".into()))?;
    let mut tmp_name = name.to_os_string();
    tmp_name.push(format!(
        ".tmp{}-{}",
        std::process::id(),
        COUNTER.fetch_add(1, Ordering::Relaxed)
    ));
    let tmp: PathBuf = path.with_file_name(tmp_name);
    let result = (|| -> std::io::Result<()> {
        let mut f = std::fs::File::create(&tmp)?;
        f.write_all(bytes)?;
        if let Ok(old) = std::fs::metadata(path) {
            // A read-only target keeps the temp file writable so the rename below reports it.
            if !old.permissions().readonly() {
                f.set_permissions(old.permissions())?;
            }
        }
        f.sync_all()?;
        drop(f);
        rename_over(&tmp, path)?;
        // Make the rename itself durable. Windows cannot open a folder like this.
        #[cfg(unix)]
        if let Some(dir) = path.parent().filter(|d| !d.as_os_str().is_empty()) {
            let _ = std::fs::File::open(dir).and_then(|d| d.sync_all());
        }
        Ok(())
    })();
    if let Err(e) = result {
        let _ = std::fs::remove_file(&tmp);
        return Err(IoError::Io(e));
    }
    Ok(())
}

/// `rename`, which replaces an existing file on every platform. On Windows a virus scanner or
/// indexer can hold the target open for a moment, so a refusal is retried briefly.
fn rename_over(from: &Path, to: &Path) -> std::io::Result<()> {
    let mut tries = 0;
    loop {
        match std::fs::rename(from, to) {
            Err(e) if cfg!(windows) && e.kind() == std::io::ErrorKind::PermissionDenied && tries < 10 => {
                tries += 1;
                std::thread::sleep(std::time::Duration::from_millis(50));
            }
            r => return r,
        }
    }
}

fn bad(msg: impl Into<String>) -> IoError {
    IoError::Invalid(msg.into())
}

fn finite_all(vals: &[f64]) -> bool {
    vals.iter().all(|v| v.is_finite())
}

fn validate_node_numbers(n: &Node) -> Result<(), IoError> {
    let id = n.id;
    if !finite_all(&n.transform.as_coeffs()) {
        return Err(bad(format!("node {id:?}: non-finite transform")));
    }
    if !finite_all(&[n.size.width, n.size.height]) || n.size.width < 0.0 || n.size.height < 0.0 {
        return Err(bad(format!("node {id:?}: size must be finite and non-negative")));
    }
    for s in &n.strokes {
        if !s.width.is_finite() || s.width < 0.0 {
            return Err(bad(format!("node {id:?}: invalid stroke width")));
        }
        if !s.options_valid() {
            return Err(bad(format!(
                "node {id:?}: invalid stroke options (width and per-side widths in 0..={max}, miter limit in \
                 {MIN_MITER_LIMIT}..={MAX_MITER_LIMIT}, dashes empty or {MIN_DASHES}..={MAX_DASHES} positive \
                 lengths, finite dash offset)",
                max = rf_model::MAX_STROKE_LENGTH
            )));
        }
    }
    validate_appearance(n)?;
    if n.clips_content && n.kind != rf_model::NodeKind::Frame {
        return Err(bad(format!("node {id:?}: only frames clip their content")));
    }
    if !n.layout_grids.is_empty() && (n.kind != rf_model::NodeKind::Frame || !rf_model::valid_grids(&n.layout_grids)) {
        return Err(bad(format!(
            "node {id:?}: layout grids belong on frames, at most {} with cells in {}..={} and columns or rows with a count in 1..=200",
            rf_model::MAX_LAYOUT_GRIDS,
            rf_model::MIN_GRID_CELL,
            rf_model::MAX_GRID_CELL
        )));
    }
    match &n.props {
        NodeProps::RoundedRect { radii } => {
            if !finite_all(radii) || radii.iter().any(|r| *r < 0.0) {
                return Err(bad(format!("node {id:?}: invalid corner radii")));
            }
        }
        NodeProps::Star { points, inner_ratio } => {
            if !(MIN_POINT_COUNT..=MAX_POINT_COUNT).contains(points) {
                return Err(bad(format!("node {id:?}: star points must be in {MIN_POINT_COUNT}..={MAX_POINT_COUNT}")));
            }
            if !inner_ratio.is_finite() || !(MIN_STAR_RATIO..=MAX_STAR_RATIO).contains(inner_ratio) {
                return Err(bad(format!("node {id:?}: star inner ratio must be in {MIN_STAR_RATIO}..={MAX_STAR_RATIO}")));
            }
        }
        NodeProps::EllipseArc { start, sweep, inner_ratio } if !rf_model::valid_ellipse_arc(*start, *sweep, *inner_ratio) => {
            return Err(bad(format!(
                "node {id:?}: an ellipse arc needs a start within ±{} degrees, a sweep in 0..={} degrees and an inner \
                 ratio in 0..={}",
                rf_model::MAX_ARC_START,
                rf_model::MAX_ARC_SWEEP,
                rf_model::MAX_ARC_RATIO
            )));
        }
        NodeProps::RegularPolygon { sides } if !(MIN_POINT_COUNT..=MAX_POINT_COUNT).contains(sides) => {
            return Err(bad(format!("node {id:?}: polygon sides must be in {MIN_POINT_COUNT}..={MAX_POINT_COUNT}")));
        }
        NodeProps::Vector { path } => {
            let ok = path.elements().iter().all(|el| match *el {
                PathEl::MoveTo(p) | PathEl::LineTo(p) => finite_all(&[p.x, p.y]),
                PathEl::QuadTo(a, b) => finite_all(&[a.x, a.y, b.x, b.y]),
                PathEl::CurveTo(a, b, c) => finite_all(&[a.x, a.y, b.x, b.y, c.x, c.y]),
                PathEl::ClosePath => true,
            });
            if !ok {
                return Err(bad(format!("node {id:?}: non-finite path point")));
            }
        }
        NodeProps::Text(t) if !t.is_valid() => {
            return Err(bad(format!(
                "node {id:?}: text needs a font size in {MIN_FONT_SIZE}..={MAX_FONT_SIZE}, \
                 at most {MAX_TEXT_CHARS} chars, a weight in {MIN_FONT_WEIGHT}..={MAX_FONT_WEIGHT}, \
                 a family name of at most {MAX_FAMILY_CHARS} chars, a line height above 0 and at most \
                 {MAX_LINE_HEIGHT_PX} px or {MAX_LINE_HEIGHT_PERCENT} %, letter spacing within \
                 ±{MAX_SPACING}, paragraph spacing in 0..={MAX_SPACING} and at most {MAX_STYLE_RUNS} \
                 sorted, non-overlapping style runs on char boundaries with valid values"
            )));
        }
        _ => {}
    }
    Ok(())
}

/// Paint counts, colours, gradient stops, paint and layer opacity.
fn validate_appearance(n: &Node) -> Result<(), IoError> {
    let id = n.id;
    if n.fills.len() > MAX_PAINTS || n.strokes.len() > MAX_PAINTS {
        return Err(bad(format!("node {id:?}: at most {MAX_PAINTS} fills and {MAX_PAINTS} strokes")));
    }
    if !n.fills.iter().chain(n.strokes.iter().map(|s| &s.paint)).all(Paint::is_valid) {
        return Err(bad(format!(
            "node {id:?}: invalid paint (colour channels and opacity must be in 0..=1; a gradient needs \
             {MIN_GRADIENT_STOPS}..={MAX_GRADIENT_STOPS} stops sorted by offset in 0..=1 and finite points)"
        )));
    }
    if !rf_model::valid_opacity(n.opacity) {
        return Err(bad(format!("node {id:?}: opacity must be in 0..=1")));
    }
    if !rf_model::valid_effects(&n.effects) {
        return Err(bad(format!(
            "node {id:?}: at most {} effects, each with a blur in 0..={}, a spread within ±{}, an offset within \
             ±{} and colour channels in 0..=1",
            rf_model::MAX_EFFECTS,
            rf_model::MAX_EFFECT_BLUR,
            rf_model::MAX_EFFECT_SPREAD,
            rf_model::MAX_EFFECT_OFFSET
        )));
    }
    if n.export_settings.len() > rf_model::MAX_EXPORT_SETTINGS || !n.export_settings.iter().all(rf_model::ExportSetting::is_valid) {
        return Err(bad(format!(
            "node {id:?}: at most {} export settings, each with a scale in {}..={} and a suffix of at most {} \
             characters without path separators",
            rf_model::MAX_EXPORT_SETTINGS,
            rf_model::MIN_EXPORT_SCALE,
            rf_model::MAX_EXPORT_SCALE,
            rf_model::MAX_SUFFIX_CHARS
        )));
    }
    Ok(())
}

/// The checks every load and save makes, for documents that arrive some other way (changes
/// from other people in a shared session, `rf-collab`).
pub fn validate_document(doc: &Document) -> Result<(), IoError> {
    validate(doc)
}

/// Checks tree structure and numeric sanity using only the public `Document` API.
fn validate(doc: &Document) -> Result<(), IoError> {
    let d = doc.data();
    if !d.library.is_valid() {
        return Err(bad("invalid library links or imports"));
    }
    if d.scripts.len() > rf_model::MAX_SCRIPTS || !d.scripts.iter().all(rf_model::Script::is_valid) {
        return Err(bad(format!("at most {} scripts, each named and at most {} KB", rf_model::MAX_SCRIPTS, rf_model::MAX_SCRIPT_BYTES / 1024)));
    }
    validate_refs(doc, wave4::Refs::Closed)
}

/// `validate` for clipboard data, which may refer to nodes outside it.
fn validate_clip(doc: &Document) -> Result<(), IoError> {
    validate_refs(doc, wave4::Refs::ExternalNodes)
}

fn validate_refs(doc: &Document, refs: wave4::Refs) -> Result<(), IoError> {
    let root = doc.get(doc.root()).ok_or_else(|| bad("root node missing"))?;
    if root.parent.is_some() {
        return Err(bad("root has a parent"));
    }
    let mut seen: HashSet<NodeId> = HashSet::new();
    let mut stack = vec![root.id];
    seen.insert(root.id);
    while let Some(id) = stack.pop() {
        let node = doc.get(id).ok_or_else(|| bad("dangling node"))?;
        validate_node_numbers(node)?;
        for &c in &node.children {
            let child = doc
                .get(c)
                .ok_or_else(|| bad(format!("node {id:?} lists missing child {c:?}")))?;
            if child.parent != Some(id) {
                return Err(bad(format!("child {c:?} parent does not match {id:?}")));
            }
            if !seen.insert(c) {
                return Err(bad(format!("node {c:?} listed twice or in a cycle")));
            }
            stack.push(c);
        }
    }
    if seen.len() != doc.len() {
        return Err(bad("document contains nodes unreachable from the root"));
    }
    validate_pages(doc)?;
    images::validate_images(doc)?;
    for id in &seen {
        if let Some(missing) = doc.get(*id).and_then(|n| n.image_refs().find(|i| doc.image(i).is_none())) {
            return Err(bad(format!("node {id:?}: image fill refers to missing image {}", missing.0.chars().take(40).collect::<String>())));
        }
    }
    let mut nodes: Vec<&Node> = seen.iter().filter_map(|id| doc.get(*id)).collect();
    nodes.sort_by_key(|n| n.id);
    if let Some(n) = nodes.iter().find(|n| !n.handoff.is_valid()) {
        return Err(bad(format!("node {:?}: invalid handoff data (annotations, dev links)", n.id)));
    }
    if let Some(n) = nodes.iter().find(|n| !n.proto.is_valid()) {
        return Err(bad(format!("node {:?}: invalid prototype data (interactions, flows, presenter settings)", n.id)));
    }
    if let Some(n) = nodes.iter().find(|n| !n.comp.is_valid()) {
        return Err(bad(format!("node {:?}: invalid component properties (names, texts, limits)", n.id)));
    }
    wave4::validate_wave4(doc, &nodes, refs)
}

/// Pages: the root holds 1..=`MAX_PAGES` pages and nothing else; a page sits only under
/// the root and has no geometry; a section sits only directly on a page; only pages hold guides, at finite positions.
fn validate_pages(doc: &Document) -> Result<(), IoError> {
    let kids = doc.children(doc.root());
    if kids.is_empty() {
        return Err(bad("the document has no page"));
    }
    if kids.len() > rf_model::MAX_PAGES {
        return Err(bad(format!("the document has {} pages; at most {} are allowed", kids.len(), rf_model::MAX_PAGES)));
    }
    let mut stack = vec![doc.root()];
    while let Some(id) = stack.pop() {
        let Some(n) = doc.get(id) else { continue };
        stack.extend(n.children.iter().copied());
        let page = n.kind == rf_model::NodeKind::Page;
        let under_root = n.parent == Some(doc.root());
        if under_root && !page {
            return Err(bad(format!("node {id:?} sits directly under the root; only pages may")));
        }
        if page && !under_root {
            return Err(bad(format!("page {id:?} is not directly under the root (pages cannot be nested)")));
        }
        if page && (n.transform != kurbo::Affine::IDENTITY || n.size != kurbo::Size::ZERO) {
            return Err(bad(format!("page {id:?} must have no transform or size")));
        }
        if n.kind == rf_model::NodeKind::Section && !n.parent.and_then(|p| doc.get(p)).is_some_and(|p| p.kind == rf_model::NodeKind::Page) {
            return Err(bad(format!("section {id:?} must sit directly on a page")));
        }
        if !n.guides.is_empty() && !page {
            return Err(bad(format!("node {id:?}: only pages have guides")));
        }
        if n.guides.iter().any(|g| !g.position.is_finite()) {
            return Err(bad(format!("page {id:?}: guide at a non-finite position")));
        }
    }
    Ok(())
}

/// Encodes straight-alpha RGBA8 pixels as a PNG file (written atomically).
pub fn write_png(path: &Path, width: u32, height: u32, rgba8: &[u8]) -> Result<(), IoError> {
    atomic_write(path, &encode_png(width, height, rgba8)?)
}

/// Checks that `rgba8` is `width` × `height` RGBA8, both non-zero.
fn check_rgba(width: u32, height: u32, rgba8: &[u8]) -> Result<(), IoError> {
    if width == 0 || height == 0 {
        return Err(IoError::Encode("image size must be non-zero".into()));
    }
    let expected = u64::from(width) * u64::from(height) * 4;
    if rgba8.len() as u64 != expected {
        return Err(IoError::Encode(format!(
            "buffer length {} does not match {width}x{height} RGBA ({expected} bytes)",
            rgba8.len()
        )));
    }
    Ok(())
}

/// Encodes straight-alpha RGBA8 pixels as PNG bytes.
pub fn encode_png(width: u32, height: u32, rgba8: &[u8]) -> Result<Vec<u8>, IoError> {
    check_rgba(width, height, rgba8)?;
    let mut out = Vec::new();
    {
        let mut enc = png::Encoder::new(&mut out, width, height);
        enc.set_color(png::ColorType::Rgba);
        enc.set_depth(png::BitDepth::Eight);
        let mut w = enc
            .write_header()
            .map_err(|e| IoError::Encode(e.to_string()))?;
        w.write_image_data(rgba8)
            .map_err(|e| IoError::Encode(e.to_string()))?;
        w.finish().map_err(|e| IoError::Encode(e.to_string()))?;
    }
    Ok(out)
}

/// [`export_bounds_in`] the first page.
pub fn export_bounds(doc: &Document) -> Option<Rect> {
    export_bounds_in(doc, doc.first_page())
}

/// Union of visual bounds (outline plus stroke extent) of all visible nodes of `page` (the
/// page excluded); `None` if there are none. Nodes inside an invisible ancestor are skipped.
pub fn export_bounds_in(doc: &Document, page: NodeId) -> Option<Rect> {
    rf_scene::draw_order_in(doc, page)
        .into_iter()
        .filter_map(|id| rf_scene::visual_bounds(doc, id))
        .reduce(|a, b| a.union(b))
}

// ---- clipboard ----

const CLIPBOARD_TAG: &str = "rf-clipboard";
/// Clipboard text above this size is refused (it is untrusted input).
/// (64 MB: room for a copied layer with one large image as base64.)
pub const MAX_CLIPBOARD_BYTES: usize = 64 * 1024 * 1024;
/// At most this many nodes are pasted at once.
pub const MAX_CLIPBOARD_NODES: usize = 10_000;

#[derive(Serialize)]
struct ClipboardRef<'a> {
    format: &'static str,
    version: u32,
    nodes: &'a [Node],
    /// The images the nodes use (absent when none).
    #[serde(skip_serializing_if = "std::collections::BTreeMap::is_empty")]
    images: std::collections::BTreeMap<&'a rf_model::ImageId, &'a rf_model::ImageBlob>,
    /// The styles and variable collections the nodes use (absent when none; see
    /// `rf_editor::Editor::copy_selection`).
    #[serde(skip_serializing_if = "Vec::is_empty")]
    styles: Vec<&'a rf_model::Style>,
    #[serde(skip_serializing_if = "<[_]>::is_empty")]
    variables: &'a [rf_model::VariableCollection],
}

/// Clipboard text for the subtrees on `clip`'s first page (top nodes in world space, as
/// `rf_editor::Editor::copy_selection` builds them):
/// `{"format":"rf-clipboard","version":1,"nodes":[...]}`, nodes depth-first, the top ones
/// with `"parent": null`; plus `"images"`, `"styles"` and `"variables"` the nodes use, each
/// only when there are any. Component links and origins may point outside the payload (see
/// `Editor::paste`, which resolves or drops them).
pub fn clipboard_to_string(clip: &Document) -> Result<String, IoError> {
    validate_clip(clip)?;
    let root = clip.first_page();
    let mut nodes = Vec::new();
    let mut stack: Vec<NodeId> = clip.children(root).iter().rev().copied().collect();
    while let Some(id) = stack.pop() {
        let mut n = clip.get(id).ok_or_else(|| bad("dangling node"))?.clone();
        stack.extend(n.children.iter().rev());
        if n.parent == Some(root) {
            n.parent = None;
        }
        nodes.push(n);
    }
    let images = nodes.iter().flat_map(Node::image_refs).filter_map(|i| clip.images().get_key_value(i)).collect();
    let (styles, variables) = (clip.data().styles.values().collect(), clip.data().variables.as_slice());
    serde_json::to_string(&ClipboardRef { format: CLIPBOARD_TAG, version: VERSION, nodes: &nodes, images, styles, variables })
        .map_err(|e| IoError::Encode(e.to_string()))
}

/// Reads clipboard text written by `clipboard_to_string`, with the same checks as loading a
/// file plus the size and node caps. `Ok(None)` when the text is not rf clipboard data at
/// all (plain text, other JSON); `Err` when it is but is invalid. The subtrees come back on
/// the returned document's only page, top nodes in world space. Payloads hold layers only,
/// never pages (the same shape before and after pages existed).
pub fn clipboard_from_str(s: &str) -> Result<Option<Document>, IoError> {
    let ours = |s: &str| s.trim_start().starts_with(&format!("{{\"format\":\"{CLIPBOARD_TAG}\""));
    if s.len() > MAX_CLIPBOARD_BYTES {
        return if ours(s) { Err(bad(format!("clipboard data larger than {MAX_CLIPBOARD_BYTES} bytes"))) } else { Ok(None) };
    }
    let value: serde_json::Value = match serde_json::from_str(s) {
        Ok(v) => v,
        Err(e) if ours(s) => return Err(IoError::Parse(e.to_string())),
        Err(_) => return Ok(None),
    };
    if value.get("format").and_then(serde_json::Value::as_str) != Some(CLIPBOARD_TAG) {
        return Ok(None);
    }
    let header = Header::deserialize(&value).map_err(|e| IoError::Parse(e.to_string()))?;
    if header.version != VERSION {
        return Err(IoError::UnsupportedVersion(header.version));
    }
    let raw = value.get("nodes").cloned().ok_or_else(|| bad("no nodes"))?;
    let legacy = legacy_text_nodes(Some(&raw));
    let mut nodes: Vec<Node> = serde_json::from_value(raw).map_err(|e| IoError::Parse(e.to_string()))?;
    if nodes.is_empty() || nodes.len() > MAX_CLIPBOARD_NODES {
        return Err(bad(format!("clipboard needs 1 to {MAX_CLIPBOARD_NODES} nodes, has {}", nodes.len())));
    }
    let mut seen = HashSet::new();
    if let Some(n) = nodes.iter().find(|n| !seen.insert(n.id)) {
        return Err(bad(format!("duplicate node id {:?}", n.id)));
    }
    if let Some(n) = nodes.iter().find(|n| n.kind == rf_model::NodeKind::Page) {
        return Err(bad(format!("clipboard data cannot hold a page ({:?})", n.id)));
    }
    let root = NodeId { session: u32::MAX, seq: u32::MAX };
    if seen.contains(&root) {
        return Err(bad("reserved node id"));
    }
    let mut children = Vec::new();
    for n in nodes.iter_mut().filter(|n| n.parent.is_none()) {
        n.parent = Some(root);
        children.push(n.id);
    }
    let root_node = Node {
        id: root,
        kind: rf_model::NodeKind::Group,
        name: "clipboard".into(),
        parent: None,
        children,
        transform: kurbo::Affine::IDENTITY,
        size: kurbo::Size::ZERO,
        props: NodeProps::None,
        fills: Vec::new(),
        strokes: Vec::new(),
        visible: true,
        locked: true,
        opacity: 1.0,
        blend_mode: rf_model::BlendMode::Normal,
        export_settings: Vec::new(),
        layout_grids: Vec::new(),
        guides: Vec::new(),
        clips_content: false,
        constraints: rf_model::Constraints::default(),
        effects: Vec::new(),
        is_mask: false,
        layout: None,
        item: Default::default(),
        style_refs: Default::default(),
        link: None,
        origin: None,
        overrides: Vec::new(),
        bindings: Default::default(),
        var_modes: Default::default(),
        handoff: Default::default(),
        proto: Default::default(),
        comp: Default::default(),
    };
    nodes.push(root_node);
    unique_style_ids(value.get("styles"))?;
    let field = |k: &str, empty: serde_json::Value| value.get(k).cloned().unwrap_or(empty);
    let repr = serde_json::json!({
        "root": root, "nodes": nodes, "next_seq": 0, "session": root.session, "images": field("images", serde_json::json!({})),
        "styles": field("styles", serde_json::json!([])), "variables": field("variables", serde_json::json!([])),
    });
    let mut doc: Document = serde_json::from_value(repr).map_err(|e| IoError::Parse(e.to_string()))?;
    validate_clip(&doc)?;
    infer_text_modes(&mut doc, &legacy);
    Ok(Some(doc))
}

mod images;
mod wave4;
mod tokens;
pub use tokens::{export_tokens, parse_tokens, Tokens};
pub use images::{encode_jpeg, image_blob_from_bytes, read_image_file, write_jpeg, IMAGE_EXTENSIONS};
mod svg_in;
mod svg_text;
mod foreign;
mod dxf_in;
mod sketch_in;
mod pdf_in;
mod psd_in;
mod penpot;
pub use penpot::{export_penpot, PenpotExport};
pub use foreign::{import_foreign_into, ForeignImport, FOREIGN_EXTENSIONS, MAX_FOREIGN_BYTES};
mod svg_effects;
mod svg_out;
mod pdf_out;
mod gif_out;
mod library;
pub use library::{library_link_path, new_library_id, resolve_library_path};
pub use gif_out::{encode_gif, GifWriter, MAX_GIF_FRAMES};
pub use svg_in::{import_svg, import_svg_into, looks_like_svg, unsupported_summary, SvgImport, MAX_SVG_BYTES, MAX_SVG_NODES};
pub use svg_out::export_svg;
mod figma_in;
pub use figma_in::{figma_image_dir, figma_images_beside, import_figma_json, looks_like_figma_json, FigmaImport, MAX_FIGMA_JSON_BYTES, MAX_FIGMA_NODES};
// Wave 5: CSS for one node and HTML + CSS export of a frame.
mod css;
mod html_out;
mod react_out;
pub use css::{css_color, css_ident, format_color, image_file_name, node_css, ColorFormat, CssNames, CssUnit, Decl, NodeCss};
pub use html_out::{export_code, export_react, write_code_export, CodeExport};
mod html_dom;
mod css_in;
mod react_in;
mod html_in;
pub use html_in::{html_files_in, import_html_into, looks_like_html, HtmlImport, HtmlSource, DEFAULT_VIEWPORT, HTML_EXTENSIONS, MAX_HTML_BYTES, MAX_VIEWPORT, MIN_VIEWPORT};
pub use pdf_out::{export_pdf, export_pdf_page, PdfExport};

#[cfg(test)]
mod tests;
#[cfg(test)]
mod html_in_tests;
#[cfg(test)]
mod image_tests;
#[cfg(test)]
mod structure_tests;
#[cfg(test)]
mod svg_tests;
#[cfg(test)]
mod foreign_tests;
#[cfg(test)]
mod mask_tests;
#[cfg(test)]
mod stroke_tests;
#[cfg(test)]
mod wave4_tests;
#[cfg(test)]
mod style_tests;
#[cfg(test)]
mod prototype_tests;
