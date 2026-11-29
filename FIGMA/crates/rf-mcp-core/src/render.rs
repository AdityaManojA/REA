//! Off-screen rendering (the same steps as the app's PNG export) and export-path checks.

use std::path::{Component, Path, PathBuf};

use kurbo::{Rect, Vec2};
use rf_model::Document;
pub use rf_render::BackendChoice;
use rf_model::NodeId;
use rf_render::{build_page_scene, render_offscreen, RenderError};
use rf_scene::Viewport;
use vello::peniko::Color;
use vello::Scene;

use crate::{round3, to_bounds, Rendered, ToolError, ToolResult};

/// Longest side of an image returned to the client.
pub const RENDER_MAX_SIDE: u32 = 1568;
/// Longest side of an exported PNG file (as the app's export).
pub const EXPORT_MAX_SIDE: u32 = 8192;

/// Pixel size and scale for `bounds`: `scale`, reduced so neither side exceeds `max_side`;
/// each side is at least 1 px.
pub(crate) fn image_size(bounds: Rect, scale: f64, max_side: u32) -> (u32, u32, f64) {
    let (w, h) = (bounds.width(), bounds.height());
    let max = f64::from(max_side);
    let mut s = scale;
    if w * s > max {
        s = max / w;
    }
    if h * s > max {
        s = max / h;
    }
    let px = |len: f64| ((len * s).round() as u32).clamp(1, max_side);
    (px(w), px(h), s)
}

/// Straight-alpha RGBA8 pixels of the world region `bounds`, rendered off-screen with
/// `backend` (the same steps as the app's PNG export).
pub fn render_rgba(doc: &Document, page: NodeId, bounds: Rect, scale: f64, max_side: u32, backend: BackendChoice) -> ToolResult<(Vec<u8>, u32, u32, f64)> {
    let (width, height, scale) = image_size(bounds, scale, max_side);
    let view = Viewport { pan: Vec2::new(-bounds.x0 * scale, -bounds.y0 * scale), zoom: scale };
    let mut scene = Scene::new();
    build_page_scene(doc, page, &view, &mut scene);
    let rgba = render_offscreen(backend, &scene, width, height, Color::from_rgba8(0, 0, 0, 0)).map_err(|e| match e {
        RenderError::NoAdapter(_) => ToolError::new(
            "rendering is unavailable: no GPU adapter was found on this machine",
            "editing still works; check results with get_tree / get_nodes instead of render",
        ),
        other => ToolError::new(format!("rendering failed: {other}"), "retry; if it keeps failing, check results with get_nodes"),
    })?;
    Ok((rgba, width, height, scale))
}

pub(crate) fn encode_png(width: u32, height: u32, rgba: &[u8]) -> ToolResult<Vec<u8>> {
    let fail = |e: png::EncodingError| ToolError::new(format!("PNG encoding failed: {e}"), "retry with a smaller scale");
    let mut out = Vec::new();
    let mut enc = png::Encoder::new(&mut out, width, height);
    enc.set_color(png::ColorType::Rgba);
    enc.set_depth(png::BitDepth::Eight);
    let mut w = enc.write_header().map_err(fail)?;
    w.write_image_data(rgba).map_err(fail)?;
    w.finish().map_err(fail)?;
    Ok(out)
}

/// A `Rendered` from pixels rendered at `used` (asked: `scale`).
pub(crate) fn rendered(rgba: Vec<u8>, width: u32, height: u32, scale: f64, used: f64, bounds: Rect, max_side: u32) -> ToolResult<Rendered> {
    let note = (used < scale - 1e-9).then(|| {
        format!("scale reduced from {scale} to {} to fit {max_side} px; pass node or a smaller region for detail", round3(used))
    });
    Ok(Rendered { png: encode_png(width, height, &rgba)?, width, height, scale: round3(used), bounds: to_bounds(bounds), note })
}

/// Resolves `rel` (relative, ending in `.png`) inside `dir` (canonical). Rejects absolute
/// paths, `..`, missing folders, folders that resolve outside `dir` (symlinks) and an
/// existing target that is a symlink or a folder.
pub(crate) fn resolve_export_path(dir: &Path, rel: &str) -> ToolResult<PathBuf> {
    resolve_output_path(dir, rel, "png")
}

/// `resolve_export_path` for a file ending in `.<ext>`.
pub(crate) fn resolve_output_path(dir: &Path, rel: &str, ext: &str) -> ToolResult<PathBuf> {
    let hint = format!("give a path relative to the document's folder ending in .{ext}, e.g. \"exports/card.{ext}\"");
    let hint = hint.as_str();
    if rel.is_empty() || rel.len() > 1024 || rel.chars().any(char::is_control) {
        return Err(ToolError::new("invalid export path", hint));
    }
    let p = Path::new(rel);
    if !p.components().all(|c| matches!(c, Component::Normal(_) | Component::CurDir)) {
        return Err(ToolError::new(format!("path {rel:?} is absolute or contains \"..\""), hint));
    }
    let name = p.file_name().ok_or_else(|| ToolError::new("the path has no file name", hint))?;
    let png = Path::new(name).extension().is_some_and(|e| e.eq_ignore_ascii_case(ext));
    if !png || Path::new(name).file_stem().is_none_or(|s| s.is_empty()) {
        return Err(ToolError::new(format!("path {rel:?} does not end in .{ext}"), hint));
    }
    let parent = dir.join(p.parent().unwrap_or(Path::new("")));
    let parent = std::fs::canonicalize(&parent)
        .map_err(|_| ToolError::new(format!("folder of {rel:?} does not exist"), "write into the document's folder or an existing subfolder"))?;
    if !parent.starts_with(dir) {
        return Err(ToolError::new(format!("path {rel:?} resolves outside the document's folder"), hint));
    }
    let target = parent.join(name);
    if let Ok(m) = std::fs::symlink_metadata(&target) {
        if m.file_type().is_symlink() || m.is_dir() {
            return Err(ToolError::new(format!("{rel:?} exists and is a link or a folder"), "choose another file name"));
        }
    }
    Ok(target)
}

/// Resolves `rel` (relative, with one of `exts`) to an existing regular file inside `dir`
/// (canonical). Rejects absolute paths, `..`, links or folders resolving outside `dir`, and
/// anything that is not a file.
pub(crate) fn resolve_input_path(dir: &Path, rel: &str, exts: &[&str]) -> ToolResult<PathBuf> {
    let hint = format!("give a path relative to the document's folder ending in .{}", exts.join(", ."));
    if rel.is_empty() || rel.len() > 1024 || rel.chars().any(char::is_control) {
        return Err(ToolError::new("invalid path", hint));
    }
    let p = Path::new(rel);
    if !p.components().all(|c| matches!(c, Component::Normal(_) | Component::CurDir)) {
        return Err(ToolError::new(format!("path {rel:?} is absolute or contains \"..\""), hint));
    }
    let ok_ext = p.extension().and_then(|e| e.to_str()).is_some_and(|e| exts.iter().any(|x| x.eq_ignore_ascii_case(e)));
    if !ok_ext {
        return Err(ToolError::new(format!("path {rel:?} does not end in .{}", exts.join(", .")), hint));
    }
    let full = std::fs::canonicalize(dir.join(p)).map_err(|_| ToolError::new(format!("{rel:?} does not exist"), hint.clone()))?;
    if !full.starts_with(dir) {
        return Err(ToolError::new(format!("path {rel:?} resolves outside the document's folder"), hint));
    }
    if !full.is_file() {
        return Err(ToolError::new(format!("{rel:?} is not a file"), hint));
    }
    Ok(full)
}

/// Reads at most `limit` bytes; an error when the file is larger.
pub(crate) fn read_limited(path: &Path, limit: usize) -> ToolResult<Vec<u8>> {
    use std::io::Read;
    let mut buf = Vec::new();
    std::fs::File::open(path)
        .and_then(|f| f.take(limit as u64 + 1).read_to_end(&mut buf))
        .map_err(|e| ToolError::new(format!("could not read the file: {e}"), "check the file"))?;
    if buf.len() > limit {
        return Err(ToolError::new(format!("the file is larger than {} MB", limit / (1024 * 1024)), "use a smaller file"));
    }
    Ok(buf)
}
