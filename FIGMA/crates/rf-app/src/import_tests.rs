//! Placing images and importing SVG through files, drops and the clipboard: one node (or
//! group) and one undo step per batch, on the artboard under the drop point.

use super::*;
use crate::clip::{paste, Clipboard, Place, SystemClipboard};
use kurbo::Vec2;
use rf_editor::Editor;
use rf_model::{Color, NodeProps};
use rf_scene::{node_bounds, Viewport};

/// An 800×600 artboard at the origin.
fn input() -> (Input, NodeId) {
    let mut doc = Document::new(1);
    let mut f = NewNode::new(NodeKind::Frame, "Artboard", Size::new(800.0, 600.0));
    f.fills.push(Paint::Solid(Color { r: 1.0, g: 1.0, b: 1.0, a: 1.0 }));
    let board = doc.insert(doc.first_page(), 0, f).unwrap();
    (Input::new(Editor::new(doc), Viewport { pan: Vec2::ZERO, zoom: 1.0 }), board)
}

const VIEW: Rect = Rect::new(0.0, 0.0, 800.0, 600.0);

fn png(w: u32, h: u32) -> Vec<u8> {
    let rgba: Vec<u8> = (0..w * h).flat_map(|i| [(i % 251) as u8, 100, 50, 255]).collect();
    rf_io::encode_png(w, h, &rgba).unwrap()
}

fn temp_dir(tag: &str) -> PathBuf {
    let d = std::env::temp_dir().join(format!("rf-import-{tag}-{}", std::process::id()));
    std::fs::create_dir_all(&d).unwrap();
    d
}

fn steps(i: &mut Input) -> usize {
    let mut n = 0;
    while i.editor.undo() {
        n += 1;
    }
    for _ in 0..n {
        i.editor.redo();
    }
    n
}

#[test]
fn placed_images_are_sized_to_the_image_and_fit_80_percent_of_the_view() {
    assert_eq!(placed_size(120, 80, VIEW), Size::new(120.0, 80.0));
    assert_eq!(placed_size(2000, 500, VIEW), Size::new(640.0, 160.0));
    assert_eq!(placed_size(100, 1000, Rect::new(0.0, 0.0, 100.0, 100.0)), Size::new(8.0, 80.0));
}

#[test]
fn a_batch_of_files_is_one_undo_step_on_the_artboard_under_the_drop_point() {
    let dir = temp_dir("batch");
    let (a, b, bad, txt) = (dir.join("photo.png"), dir.join("wide.PNG"), dir.join("broken.jpg"), dir.join("notes.txt"));
    std::fs::write(&a, png(40, 20)).unwrap();
    std::fs::write(&b, png(2000, 100)).unwrap();
    std::fs::write(&bad, b"\xff\xd8\xffnot really").unwrap();
    std::fs::write(&txt, "hi").unwrap();
    let svg = dir.join("logo.svg");
    std::fs::write(&svg, r##"<svg xmlns="http://www.w3.org/2000/svg" width="30" height="30"><rect width="30" height="30" fill="#f00"/></svg>"##).unwrap();
    let (mut i, board) = input();
    let files = [a, b, bad, txt, svg].map(Source::Path);
    let report = import_files(&mut i, &files, Point::new(300.0, 200.0), VIEW);
    assert_eq!(report.placed, 3, "{report:?}");
    let note = report.notice().unwrap();
    assert!(note.contains("broken.jpg") && note.contains("notes.txt: not an SVG"), "{note}");
    assert_eq!(steps(&mut i), 1, "one undo step for the whole batch");
    let doc = i.editor.doc();
    let sel = i.editor.selection().to_vec();
    assert_eq!(sel.len(), 3, "everything placed is selected");
    let names: Vec<&str> = sel.iter().map(|id| doc.get(*id).unwrap().name.as_str()).collect();
    assert_eq!(names, ["photo.png", "wide.PNG", "logo.svg"], "in file order, cascading");
    for id in &sel {
        assert_eq!(doc.get(*id).unwrap().parent, Some(board), "on the artboard");
    }
    let photo = doc.get(sel[0]).unwrap();
    assert_eq!(photo.size, Size::new(40.0, 20.0));
    assert!(matches!(photo.fills[0].image(), Some(ip) if ip.mode == rf_model::ImageScaleMode::Fill));
    assert_eq!(doc.get(sel[1]).unwrap().size, Size::new(640.0, 32.0), "scaled down to 80% of the view");
    assert_eq!(doc.get(sel[2]).unwrap().kind, NodeKind::Group);
    assert_eq!(doc.images().len(), 2);
    // The batch is centred on the drop point.
    let all = sel.iter().map(|id| node_bounds(doc, *id).unwrap()).reduce(|a, b| a.union(b)).unwrap();
    assert!((all.center() - Point::new(300.0, 200.0)).hypot() < 1e-6, "{all:?}");
    // Undo removes them all; the file then keeps no image.
    assert!(i.editor.undo());
    assert_eq!(i.editor.doc().children(board).len(), 0);
    let saved = rf_io::document_from_str(&rf_io::document_to_string(i.editor.doc()).unwrap()).unwrap();
    assert!(saved.images().is_empty());
    assert!(i.editor.redo());
    assert!(matches!(i.editor.doc().get(sel[0]).map(|n| &n.props), Some(NodeProps::RoundedRect { .. })));
    assert_eq!(i.editor.selection(), &sel[..]);
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn nothing_importable_changes_nothing() {
    let dir = temp_dir("none");
    let bad = dir.join("x.gif");
    std::fs::write(&bad, b"GIF89a garbage").unwrap();
    let (mut i, _) = input();
    let before = i.editor.doc().clone();
    let r = import_files(&mut i, &[Source::Path(bad), Source::Path(dir.join("missing.png"))], Point::ZERO, VIEW);
    assert_eq!(r.placed, 0);
    assert_eq!(r.notes.len(), 2);
    assert_eq!(i.editor.doc(), &before);
    assert!(!i.editor.can_undo());
    let _ = std::fs::remove_dir_all(dir);
}

/// A system clipboard holding an image and/or text.
#[derive(Default)]
struct Board {
    text: Option<String>,
    image: Option<(u32, u32, Vec<u8>)>,
}

impl SystemClipboard for Board {
    fn get_text(&mut self) -> Option<String> {
        self.text.clone()
    }
    fn set_text(&mut self, text: &str) -> bool {
        self.text = Some(text.into());
        true
    }
    fn get_image(&mut self) -> Option<(u32, u32, Vec<u8>)> {
        self.image.clone()
    }
    fn set_image(&mut self, w: u32, h: u32, rgba: &[u8]) -> bool {
        self.image = Some((w, h, rgba.to_vec()));
        self.text = None;
        true
    }
}

const AT: Place = Place { pointer: Some(Point::new(100.0, 100.0)), centre: Point::new(400.0, 300.0), view: VIEW };

#[test]
fn a_clipboard_image_is_pasted_as_one_image_node_and_one_step() {
    let (mut i, board) = input();
    let rgba: Vec<u8> = (0..6 * 4).flat_map(|_| [0, 0, 255, 255]).collect();
    let mut cb = Clipboard::with_system(Box::new(Board { text: Some("ignored text".into()), image: Some((6, 4, rgba)) }));
    assert!(paste(&mut i, &mut cb, false, AT));
    assert_eq!(steps(&mut i), 1);
    let id = i.editor.selection()[0];
    let n = i.editor.doc().get(id).unwrap();
    assert_eq!((n.name.as_str(), n.size, n.parent), ("Pasted image", Size::new(6.0, 4.0), Some(board)));
    assert_eq!(node_bounds(i.editor.doc(), id).unwrap().center(), Point::new(100.0, 100.0));
    // Pixels the document cannot hold are refused with a notice.
    let (mut i, _) = input();
    let mut cb = Clipboard::with_system(Box::new(Board { text: None, image: Some((2, 2, vec![0; 3])) }));
    assert!(paste(&mut i, &mut cb, false, AT));
    assert!(i.notice.as_deref().is_some_and(|n| n.starts_with("Image not pasted")), "{:?}", i.notice);
    assert!(!i.editor.can_undo());
}

#[test]
fn svg_text_on_the_clipboard_is_imported_and_copy_as_svg_round_trips() {
    let (mut i, _) = input();
    let svg = r##"<svg xmlns="http://www.w3.org/2000/svg" width="20" height="10"><rect width="20" height="10" fill="#00f"/><filter id="f"><feTurbulence baseFrequency="1"/></filter><g filter="url(#f)"><rect width="1" height="1"/></g></svg>"##;
    let mut cb = Clipboard::with_system(Box::new(Board { text: Some(svg.into()), image: None }));
    assert!(paste(&mut i, &mut cb, false, AT));
    assert_eq!(steps(&mut i), 1);
    let g = i.editor.selection()[0];
    assert_eq!(i.editor.doc().get(g).unwrap().name, "Pasted SVG");
    assert!(i.notice.as_deref().is_some_and(|n| n.contains("filter (1)")), "{:?}", i.notice);
    // Copy as SVG puts SVG text on the clipboard; pasting it imports it again.
    assert!(crate::clip::copy_as(&mut i, &mut cb, true, rf_render::BackendChoice::Auto));
    let text = cb.get().unwrap();
    assert!(text.starts_with("<svg") && text.contains("fill=\"#0000ff\""), "{text}");
    assert!(paste(&mut i, &mut cb, false, AT));
    assert_eq!(steps(&mut i), 2);
}

#[test]
fn copy_as_png_places_an_image_and_pasting_it_back_makes_an_image_node() {
    let (mut i, _) = input();
    let svg = r##"<svg xmlns="http://www.w3.org/2000/svg" width="20" height="10"><rect width="20" height="10" fill="#00f"/></svg>"##;
    let mut cb = Clipboard::with_system(Box::new(Board { text: Some(svg.into()), image: None }));
    assert!(paste(&mut i, &mut cb, false, AT));
    assert!(crate::clip::copy_as(&mut i, &mut cb, false, rf_render::BackendChoice::Auto));
    if i.notice.as_deref().is_some_and(|n| n.contains("adapter")) {
        return println!("SKIPPED: no GPU adapter");
    }
    let (w, h, _) = cb.get_image().expect("an image on the clipboard");
    assert_eq!((w, h), (40, 20), "2× the selection");
    assert!(paste(&mut i, &mut cb, false, AT));
    let n = i.editor.doc().get(i.editor.selection()[0]).unwrap();
    assert_eq!((n.name.as_str(), n.size), ("Pasted image", Size::new(40.0, 20.0)));
}

#[test]
fn the_panel_commands_set_image_mode_and_export_settings_as_one_step_each() {
    let mut app = crate::App::new(rf_render::BackendChoice::Auto);
    let mut i = input().0;
    let rgba = vec![255u8; 4 * 4 * 4];
    assert_eq!(paste_pixels(&mut i, 4, 4, &rgba, Point::new(50.0, 50.0), VIEW).placed, 1);
    app.input = i;
    let id = app.input.editor.selection()[0];
    let steps0 = steps(&mut app.input);
    assert!(app.run_io(crate::files::IoCmd::ImageMode(0, rf_model::ImageScaleMode::Tile)));
    let mode = app.input.editor.doc().get(id).unwrap().fills[0].image().unwrap().mode;
    assert_eq!(mode, rf_model::ImageScaleMode::Tile);
    assert!(!app.run_io(crate::files::IoCmd::ImageMode(5, rf_model::ImageScaleMode::Fit)), "no such fill");
    let s = vec![rf_model::ExportSetting::new(rf_model::ExportFormat::Jpg, 2.0)];
    assert!(app.run_io(crate::files::IoCmd::SetExport(id, s.clone())));
    assert_eq!(app.input.editor.doc().get(id).unwrap().export_settings, s);
    assert_eq!(steps(&mut app.input), steps0 + 2);
}

#[test]
fn a_web_page_imports_as_one_frame_with_auto_layout_and_its_linked_files() {
    let dir = temp_dir("html");
    let site = dir.join("site");
    std::fs::create_dir_all(site.join("img")).unwrap();
    std::fs::write(dir.join("shared.css"), ".card { padding: 12px; background: #fafafa }").unwrap();
    std::fs::write(site.join("site.css"), "@import \"../shared.css\";\n.row { display: flex; gap: 10px }").unwrap();
    std::fs::write(site.join("img").join("dot.png"), png(8, 8)).unwrap();
    let page = site.join("index.html");
    std::fs::write(
        &page,
        r#"<html><head><title>Home</title><link rel="stylesheet" href="site.css"></head>
        <body><div class="row"><div class="card">One</div><img src="img/dot.png" width="16"><img src="/etc/passwd"></div></body></html>"#,
    )
    .unwrap();
    let (mut i, board) = input();
    let report = import_files(&mut i, &[Source::Path(page)], Point::new(400.0, 300.0), VIEW);
    assert_eq!(report.placed, 1, "{report:?}");
    assert!(report.notice().is_some_and(|n| n.contains("image not found")), "{report:?}");
    assert_eq!(steps(&mut i), 1, "one undo step");
    let doc = i.editor.doc();
    let frame = i.editor.selection()[0];
    let f = doc.get(frame).unwrap();
    assert_eq!((f.name.as_str(), f.kind, f.parent), ("Home", NodeKind::Frame, Some(board)));
    assert_eq!(f.size.width, rf_io::DEFAULT_VIEWPORT);
    let row = f.children[0];
    let l = doc.get(row).unwrap().layout.clone().expect("the flex row has auto layout");
    assert_eq!((l.direction, l.gap), (rf_model::LayoutDirection::Horizontal, 10.0));
    let kids = doc.children(row).to_vec();
    assert_eq!(kids.len(), 3, "the card, the image and a placeholder for the missing one");
    assert_eq!(doc.get(kids[0]).unwrap().layout.as_ref().map(|l| l.padding), Some([12.0; 4]), "the sheet's @import is read");
    let img = doc.get(kids[1]).unwrap();
    assert_eq!(img.size, Size::new(16.0, 16.0));
    assert!(img.fills.iter().any(|p| p.image().is_some()));
    let _ = std::fs::remove_dir_all(dir);
}
