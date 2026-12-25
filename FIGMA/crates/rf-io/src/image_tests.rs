//! Image blobs in files and on the clipboard, export settings, JPEG encoding.

use super::*;
use kurbo::Size;
use rf_model::{
    ExportFormat, ExportSetting, ImageBlob, ImageId, ImagePaint, ImageScaleMode, NewNode, NodeKind, Paint, MAX_IMAGE_BYTES,
};

fn png_bytes(w: u32, h: u32) -> Vec<u8> {
    let rgba: Vec<u8> = (0..w * h).flat_map(|i| [(i * 13) as u8, 40, 90, 255]).collect();
    encode_png(w, h, &rgba).unwrap()
}

/// A document with a rectangle filled with a `w` × `h` PNG; returns it and the image id.
fn doc_with_image(w: u32, h: u32) -> (Document, ImageId) {
    let mut d = Document::new(3);
    let blob = image_blob_from_bytes(&png_bytes(w, h)).unwrap();
    let id = d.add_image(blob).unwrap();
    let mut n = NewNode::new(NodeKind::RoundedRectangle, "photo", Size::new(40.0, 20.0));
    n.fills = vec![Paint::Image(ImagePaint::new(id.clone(), ImageScaleMode::Fit)).with_style(0.5, true)];
    d.insert(d.first_page(), 0, n).unwrap();
    (d, id)
}

fn crc32(data: &[u8]) -> u32 {
    let mut c = 0xffff_ffffu32;
    for b in data {
        c ^= u32::from(*b);
        for _ in 0..8 {
            c = if c & 1 != 0 { 0xedb8_8320 ^ (c >> 1) } else { c >> 1 };
        }
    }
    !c
}

/// A PNG whose header claims `w` × `h` (with a valid header checksum) but whose pixel data
/// is for 1 × 1.
fn png_claiming(w: u32, h: u32) -> Vec<u8> {
    let mut b = png_bytes(1, 1);
    b[16..20].copy_from_slice(&w.to_be_bytes());
    b[20..24].copy_from_slice(&h.to_be_bytes());
    let crc = crc32(&b[12..29]);
    b[29..33].copy_from_slice(&crc.to_be_bytes());
    b
}

#[test]
fn image_blob_round_trips_through_a_file_as_base64() {
    let (d, id) = doc_with_image(3, 2);
    let text = document_to_string(&d).unwrap();
    let v: serde_json::Value = serde_json::from_str(&text).unwrap();
    let stored = &v["document"]["images"][&id.0];
    assert_eq!((stored["format"].as_str(), stored["width"].as_u64(), stored["height"].as_u64()), (Some("Png"), Some(3), Some(2)));
    assert_eq!(rf_model::base64_decode(stored["bytes"].as_str().unwrap()).unwrap(), png_bytes(3, 2), "original bytes, lossless");
    let back = document_from_str(&text).unwrap();
    assert_eq!(back, d);
    let path = std::env::temp_dir().join(format!("rf-img-{}.rf", std::process::id()));
    save_document(&d, &path).unwrap();
    assert_eq!(load_document(&path).unwrap(), d);
    let _ = std::fs::remove_file(path);
}

#[test]
fn unreferenced_blobs_are_dropped_on_save() {
    let (mut d, used) = doc_with_image(2, 2);
    let unused = d.add_image(image_blob_from_bytes(&png_bytes(5, 5)).unwrap()).unwrap();
    assert_eq!(d.images().len(), 2, "kept in memory (undo may need it)");
    let back = document_from_str(&document_to_string(&d).unwrap()).unwrap();
    assert!(back.image(&used).is_some() && back.image(&unused).is_none());
    d.drop_unused_images();
    assert_eq!(back, d);
    // Adding the same bytes twice stores one blob.
    assert_eq!(d.add_image(image_blob_from_bytes(&png_bytes(2, 2)).unwrap()).unwrap(), used);
    assert_eq!(d.images().len(), 1);
}

#[test]
fn files_without_images_or_export_settings_still_load_and_write_neither() {
    let d = Document::new(1);
    let text = document_to_string(&d).unwrap();
    assert!(!text.contains("images") && !text.contains("export_settings"));
    assert_eq!(document_from_str(&text).unwrap(), d);
}

#[test]
fn garbage_truncated_and_oversized_images_are_rejected_without_panic() {
    let good = png_bytes(4, 4);
    assert!(image_blob_from_bytes(&good).is_ok());
    for n in [0, 4, 8, 16, 33, good.len() / 2, good.len() - 13] {
        assert!(image_blob_from_bytes(&good[..n]).is_err(), "truncated at {n}");
    }
    let mut seed = 12345u32;
    for len in [10usize, 100, 1000] {
        for magic in [&b"\x89PNG\r\n\x1a\n"[..], &[0xff, 0xd8, 0xff][..], b"GIF89a", b"RIFF\0\0\0\0WEBP", b"<svg"] {
            let mut b = magic.to_vec();
            b.extend((0..len).map(|_| {
                seed = seed.wrapping_mul(1_103_515_245).wrapping_add(12345);
                (seed >> 16) as u8
            }));
            assert!(image_blob_from_bytes(&b).is_err());
        }
    }
    let e = image_blob_from_bytes(&png_claiming(20_000, 1)).unwrap_err().to_string();
    assert!(e.contains("16384"), "{e}");
    assert!(image_blob_from_bytes(&png_claiming(8, 8)).is_err(), "header and data disagree");
    let big = vec![0u8; MAX_IMAGE_BYTES + 1];
    assert!(image_blob_from_bytes(&big).unwrap_err().to_string().contains("limit is 32 MB"));
}

#[test]
fn the_decoded_total_per_document_is_capped() {
    let mut d = Document::new(1);
    // 16384 × 4096 × 4 = 256 MB exactly: the cap. The header alone sets the size here.
    let blob = |w: u32, h: u32| ImageBlob { format: rf_model::ImageFormat::Png, width: w, height: h, bytes: png_claiming(w, h).into() };
    d.add_image(blob(16_384, 4096)).unwrap();
    assert_eq!(d.add_image(blob(1, 1)), Err(rf_model::ImageError::DocumentFull));
}

#[test]
fn tampered_or_missing_images_are_rejected_on_load() {
    let (d, id) = doc_with_image(2, 2);
    let good: serde_json::Value = serde_json::from_str(&document_to_string(&d).unwrap()).unwrap();
    let edit = |f: &dyn Fn(&mut serde_json::Value)| {
        let mut v = good.clone();
        f(&mut v);
        document_from_str(&v.to_string())
    };
    let img = |v: &mut serde_json::Value| v["document"]["images"][&id.0].clone();
    // Bytes that do not hash to the id.
    assert!(edit(&|v| {
        let mut b = img(v);
        b["bytes"] = rf_model::base64_encode(&png_bytes(2, 3)).into();
        v["document"]["images"][&id.0] = b;
    })
    .is_err());
    // Wrong stored size, bad base64, image missing.
    assert!(edit(&|v| v["document"]["images"][&id.0]["width"] = 9.into()).is_err());
    assert!(edit(&|v| v["document"]["images"][&id.0]["bytes"] = "@@@".into()).is_err());
    assert!(edit(&|v| v["document"]["images"] = serde_json::json!({})).is_err());
    // A malformed id in a paint.
    let bad = edit(&|v| {
        let nodes = v["document"]["nodes"].as_array_mut().unwrap();
        let n = nodes.iter_mut().find(|n| n["name"] == "photo").unwrap();
        n["fills"][0]["Styled"]["paint"]["Image"]["image"] = "nothex".into();
    });
    assert!(bad.is_err());
}

#[test]
fn clipboard_carries_the_images_its_nodes_use() {
    let (d, id) = doc_with_image(2, 2);
    let text = clipboard_to_string(&d).unwrap();
    assert!(text.contains(&id.0));
    let clip = clipboard_from_str(&text).unwrap().unwrap();
    assert!(clip.image(&id).is_some());
    // Clipboard text with a reference but no image is refused.
    let mut v: serde_json::Value = serde_json::from_str(&text).unwrap();
    v.as_object_mut().unwrap().remove("images");
    assert!(clipboard_from_str(&v.to_string()).is_err());
}

#[test]
fn export_settings_round_trip_and_are_checked() {
    let mut d = Document::new(1);
    let n = d.insert(d.first_page(), 0, NewNode::new(NodeKind::Frame, "f", Size::new(10.0, 10.0))).unwrap();
    let settings = vec![ExportSetting::new(ExportFormat::Png, 2.0), ExportSetting { suffix: "-dark".into(), ..ExportSetting::new(ExportFormat::Svg, 1.0) }];
    d.get_mut(n).unwrap().export_settings = settings.clone();
    let back = document_from_str(&document_to_string(&d).unwrap()).unwrap();
    assert_eq!(back.get(n).unwrap().export_settings, settings);
    d.get_mut(n).unwrap().export_settings = vec![ExportSetting::new(ExportFormat::Jpg, 9.0)];
    assert!(document_to_string(&d).is_err());
    d.get_mut(n).unwrap().export_settings = vec![ExportSetting { suffix: "a/b".into(), ..ExportSetting::new(ExportFormat::Jpg, 1.0) }];
    assert!(document_to_string(&d).is_err());
}

#[test]
fn jpeg_has_no_alpha_and_is_composited_over_white() {
    // 8×8: left half transparent, right half opaque blue.
    let rgba: Vec<u8> = (0..64).flat_map(|i| if i % 8 < 4 { [0, 0, 0, 0] } else { [0, 0, 255, 255] }).collect();
    let jpg = encode_jpeg(8, 8, &rgba, 90).unwrap();
    assert_eq!(&jpg[..3], &[0xff, 0xd8, 0xff]);
    let img = image::load_from_memory(&jpg).unwrap();
    assert_eq!(img.color(), image::ColorType::Rgb8, "no alpha channel");
    let img = img.to_rgb8();
    let near = |p: &image::Rgb<u8>, want: [u8; 3]| p.0.iter().zip(want).all(|(a, b)| a.abs_diff(b) <= 24);
    assert!(near(img.get_pixel(0, 4), [255, 255, 255]), "{:?}", img.get_pixel(0, 4));
    assert!(near(img.get_pixel(7, 4), [0, 0, 255]), "{:?}", img.get_pixel(7, 4));
    assert!(encode_jpeg(0, 8, &[], 90).is_err());
}

#[test]
fn adjusted_images_export_their_adjusted_pixels_to_svg_and_pdf() {
    let (mut d, id) = doc_with_image(3, 2);
    let node = d.children(d.first_page())[0];
    let plain_svg = export_svg(&d, &[node], 1.0).unwrap();
    let adjust = rf_model::ImageAdjust { saturation: -1.0, ..Default::default() };
    d.get_mut(node).unwrap().fills = vec![Paint::Image(ImagePaint { adjust, ..ImagePaint::new(id, ImageScaleMode::Fit) })];
    let svg = export_svg(&d, &[node], 1.0).unwrap();
    assert_ne!(svg, plain_svg);
    let b64 = svg.split("data:image/png;base64,").nth(1).unwrap().split('"').next().unwrap();
    let png = rf_model::base64_decode(b64).unwrap();
    let px = rf_render::decode_image(&png).unwrap();
    assert!(px.rgba.chunks(4).all(|p| p[0] == p[1] && p[1] == p[2]), "greyscale pixels embedded");
    let pdf = crate::export_pdf(&d, &[node]).unwrap();
    assert!(pdf.warnings.is_empty(), "{:?}", pdf.warnings);
    // The adjustment survives a save and load.
    let back = document_from_str(&document_to_string(&d).unwrap()).unwrap();
    assert_eq!(back.get(node).unwrap().fills[0].image().unwrap().adjust, adjust);
}
