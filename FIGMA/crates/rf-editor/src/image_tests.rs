//! Image blobs travel with copied and pasted layers; export settings are undoable.

use super::*;
use rf_model::{ExportFormat, ExportSetting, ImageBlob, ImageFormat, ImagePaint, ImageScaleMode};
use std::sync::Arc;

/// A document with one rectangle filled with a (header-only) 2×2 PNG blob.
fn doc_with_image() -> (Document, NodeId, rf_model::ImageId) {
    let mut d = Document::new(1);
    let bytes: Arc<[u8]> = Arc::from(&b"\x89PNG\r\n\x1a\n-not-decoded-here"[..]);
    let img = d.add_image(ImageBlob { format: ImageFormat::Png, width: 2, height: 2, bytes }).unwrap();
    let mut n = NewNode::new(NodeKind::RoundedRectangle, "photo", Size::new(20.0, 20.0));
    n.fills = vec![Paint::Image(ImagePaint::new(img.clone(), ImageScaleMode::Fit))];
    let id = d.insert(d.first_page(), 0, n).unwrap();
    (d, id, img)
}

#[test]
fn copied_layers_carry_their_images_into_another_document() {
    let (d, id, img) = doc_with_image();
    let mut a = Editor::new(d);
    a.select_ids(&[id], false);
    let clip = a.copy_selection().unwrap();
    assert_eq!(clip.images().len(), 1);
    let mut b = Editor::new(Document::new(2));
    let pasted = b.paste(&clip, Vec2::ZERO);
    assert_eq!(pasted.len(), 1);
    assert!(b.doc().image(&img).is_some());
    // Undo removes the layer; the blob stays for redo (it is dropped when saving).
    assert!(b.undo() && b.doc().image(&img).is_some());
    assert!(b.redo());
    // A clip whose image is missing pastes nothing.
    let mut broken = Document::new(0);
    let mut n = NewNode::new(NodeKind::RoundedRectangle, "x", Size::new(5.0, 5.0));
    n.fills = vec![Paint::Image(ImagePaint::new(rf_model::ImageId::of(b"gone"), ImageScaleMode::Fill))];
    broken.insert(broken.first_page(), 0, n).unwrap();
    assert!(Editor::new(Document::new(3)).paste(&broken, Vec2::ZERO).is_empty());
}

#[test]
fn export_settings_are_one_undo_step_and_validated_and_copied() {
    let (d, id, _) = doc_with_image();
    let mut ed = Editor::new(d);
    let s = vec![ExportSetting::new(ExportFormat::Png, 2.0), ExportSetting::new(ExportFormat::Svg, 1.0)];
    assert!(ed.set_export_settings(id, s.clone()));
    assert!(!ed.set_export_settings(id, s.clone()), "unchanged");
    assert!(!ed.set_export_settings(id, vec![ExportSetting::new(ExportFormat::Jpg, 20.0)]), "invalid");
    assert!(!ed.set_export_settings(ed.doc().first_page(), s.clone()), "root");
    assert_eq!(ed.doc().get(id).unwrap().export_settings, s);
    assert!(ed.undo());
    assert!(ed.doc().get(id).unwrap().export_settings.is_empty());
    assert!(ed.redo());
    ed.select_ids(&[id], false);
    ed.duplicate_selection();
    let copy = ed.selection()[0];
    assert_ne!(copy, id);
    assert_eq!(ed.doc().get(copy).unwrap().export_settings, s, "duplicates keep export settings");
}
