//! Library files (wave 11): where a linked library is, how its path is stored, and new
//! library ids.

use std::path::{Component, Path, PathBuf};

/// How `lib` is recorded in a document saved at `doc_path`: relative to the document's
/// folder when both are on the same drive (with `..` as needed, `/` separated), else
/// absolute.
pub fn library_link_path(doc_path: Option<&Path>, lib: &Path) -> String {
    let abs = |p: &Path| std::fs::canonicalize(p).unwrap_or_else(|_| p.to_path_buf());
    let lib_abs = abs(lib);
    let Some(dir) = doc_path.and_then(Path::parent).filter(|d| !d.as_os_str().is_empty()).map(abs) else {
        return lib_abs.display().to_string();
    };
    match relative(&dir, &lib_abs) {
        Some(rel) => rel,
        None => lib_abs.display().to_string(),
    }
}

/// `to` relative to the folder `from` (both absolute), `None` across drives or roots.
fn relative(from: &Path, to: &Path) -> Option<String> {
    let a: Vec<Component> = from.components().collect();
    let b: Vec<Component> = to.components().collect();
    if a.first() != b.first() {
        return None;
    }
    let common = a.iter().zip(&b).take_while(|(x, y)| x == y).count();
    let mut parts: Vec<String> = std::iter::repeat_n("..".to_string(), a.len() - common).collect();
    parts.extend(b[common..].iter().map(|c| c.as_os_str().to_string_lossy().into_owned()));
    (!parts.is_empty()).then(|| parts.join("/"))
}

/// The file a stored link path names, for a document saved at `doc_path` (a relative link
/// of an unsaved document is taken from the working folder).
pub fn resolve_library_path(doc_path: Option<&Path>, link: &str) -> PathBuf {
    let p = Path::new(link);
    if p.is_absolute() {
        return p.to_path_buf();
    }
    match doc_path.and_then(Path::parent) {
        Some(dir) => dir.join(p),
        None => p.to_path_buf(),
    }
}

/// A new library id: 16 hex digits from the time, the process and `seed` (the file path).
pub fn new_library_id(seed: &str) -> String {
    let nanos = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_nanos());
    let id = rf_model::ImageId::of(format!("{nanos}:{}:{seed}", std::process::id()).as_bytes());
    id.0[..16].to_string()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn links_are_relative_when_possible_and_resolve_back() {
        let dir = std::env::temp_dir().join(format!("rf-lib-{}", std::process::id()));
        std::fs::create_dir_all(dir.join("docs")).unwrap();
        std::fs::create_dir_all(dir.join("libs")).unwrap();
        let doc = dir.join("docs/app.rf");
        let lib = dir.join("libs/ui.rf");
        std::fs::write(&lib, "x").unwrap();
        let link = library_link_path(Some(&doc), &lib);
        assert_eq!(link, "../libs/ui.rf");
        let back = resolve_library_path(Some(&doc), &link);
        assert_eq!(std::fs::canonicalize(back).unwrap(), std::fs::canonicalize(&lib).unwrap());
        // Untitled: absolute.
        assert!(Path::new(&library_link_path(None, &lib)).is_absolute());
        assert_ne!(new_library_id("a"), new_library_id("a"));
        assert_eq!(new_library_id("a").len(), 16);
        let _ = std::fs::remove_dir_all(&dir);
    }
}
