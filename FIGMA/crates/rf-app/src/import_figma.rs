//! Import… of a Figma REST API file response (a `.json` file): its pages are added after the
//! open document's pages as one undo step, the first one shown. Image fills are read from a
//! folder named `<file name>_images` or `images` beside the file. rf is not affiliated with
//! Figma, Inc.

use std::path::Path;

use crate::import::{Report, Source};
use crate::input::Input;

/// True for a `.json` path (the only JSON Import… takes is a Figma file).
pub fn is_json(path: &Path) -> bool {
    path.extension().is_some_and(|e| e.eq_ignore_ascii_case("json"))
}

/// Imports the Figma file `file` into `input`'s document; `placed` counts the new pages.
/// Image fills are found only beside a file on disk.
pub fn import_figma(input: &mut Input, file: &Source) -> Report {
    input.end_text_edit();
    input.cancel();
    let path = file.path();
    let name = path.file_name().map_or_else(|| "file".into(), |n| n.to_string_lossy().into_owned());
    let mut report = Report::default();
    let read = match file {
        Source::Path(path) => std::fs::metadata(path)
            .map_err(|e| e.to_string())
            .and_then(|m| if m.len() as usize > rf_io::MAX_FIGMA_JSON_BYTES { Err(format!("larger than {} MB", rf_io::MAX_FIGMA_JSON_BYTES >> 20)) } else { Ok(()) })
            .and_then(|()| std::fs::read_to_string(path).map_err(|e| e.to_string())),
        #[cfg(target_arch = "wasm32")]
        Source::Picked(..) => file.read(rf_io::MAX_FIGMA_JSON_BYTES).and_then(|b| String::from_utf8(b).map_err(|e| e.to_string())),
    };
    let lookup = matches!(file, Source::Path(_)).then(|| rf_io::figma_images_beside(path)).flatten().map(rf_io::figma_image_dir);
    let none = |_: &str| None;
    let look: &dyn Fn(&str) -> Option<Vec<u8>> = match &lookup {
        Some(f) => f,
        None => &none,
    };
    match read.and_then(|text| rf_io::import_figma_json(&text, look).map_err(|e| e.to_string())) {
        Ok(imp) => {
            let pages = input.editor.add_pages_from(&imp.doc, "Import Figma file");
            report.placed = pages.len();
            if pages.is_empty() {
                report.notes.push(format!("{name}: no page could be added (at most {} pages)", rf_model::MAX_PAGES));
            } else {
                input.tool = crate::input::Tool::Select;
                input.sync_page_view();
            }
            report.notes.extend(imp.summary().map(|s| format!("{name}: {s}")));
        }
        Err(e) => report.notes.push(format!("{name}: {e}")),
    }
    report
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_figma_json_file_adds_its_pages_with_images_from_the_folder_beside_it() {
        let dir = std::env::temp_dir().join(format!("rf-app-figma-{}", std::process::id()));
        std::fs::create_dir_all(dir.join("images")).unwrap();
        let json = dir.join("sample.json");
        std::fs::write(&json, include_str!("../../rf-io/src/fixtures/figma_rest.json")).unwrap();
        std::fs::write(dir.join("images").join("abc123.png"), rf_io::encode_png(1, 1, &[1, 2, 3, 255]).unwrap()).unwrap();
        let mut input = Input::new(rf_editor::Editor::new(crate::files::new_document()), rf_scene::Viewport { pan: kurbo::Vec2::ZERO, zoom: 1.0 });
        let r = import_figma(&mut input, &Source::Path(json.clone()));
        assert_eq!(r.placed, 2, "{:?}", r.notes);
        assert!(r.notes.iter().all(|n| !n.contains("image fill")), "{:?}", r.notes);
        assert_eq!(input.editor.doc().pages().len(), 3);
        assert_eq!(input.editor.doc().images().len(), 1);
        assert!(is_json(&json) && !is_json(&dir.join("a.svg")));
        let bad = import_figma(&mut input, &Source::Path(dir.join("missing.json")));
        assert_eq!(bad.placed, 0);
        assert_eq!(bad.notes.len(), 1);
        let _ = std::fs::remove_dir_all(&dir);
    }
}
