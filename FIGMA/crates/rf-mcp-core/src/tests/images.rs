use super::*;

fn png_bytes(w: u32, h: u32) -> Vec<u8> {
    let rgba: Vec<u8> = (0..w * h).flat_map(|_| [0, 0, 255, 255]).collect();
    rf_io::encode_png(w, h, &rgba).unwrap()
}

fn dir(s: &Session) -> PathBuf {
    s.path().parent().unwrap().to_path_buf()
}

#[test]
fn image_fill_by_path_is_stored_and_reported_without_bytes() {
    let mut s = session();
    std::fs::write(dir(&s).join("photo.png"), png_bytes(4, 2)).unwrap();
    let r = create(&mut s, json!({"kind":"rect","x":10,"y":10,"w":40,"h":20,"fill":{"type":"image","image_path":"photo.png","mode":"fit","opacity":0.5}})).unwrap();
    assert_eq!(s.doc().images().len(), 1);
    let n = info(&mut s, &r.id);
    let PaintIn::Paint(spec) = &n.fills[0] else { panic!("{:?}", n.fills) };
    assert_eq!((spec.kind, spec.mode, spec.image_size, spec.opacity), (PaintType::Image, Some(ImageModeIn::Fit), Some([4, 2]), Some(0.5)));
    let id = spec.image.clone().unwrap();
    assert_eq!(id.len(), 32);
    let text = serde_json::to_string(&n).unwrap();
    assert!(!text.contains("base64") && text.len() < 2000, "no bytes in get_nodes: {text}");
    // The reported paint can be given back (reusing the stored image).
    let r2 = create(&mut s, json!({"kind":"ellipse","x":60,"y":10,"w":20,"h":20,"fills":[n.fills[0].clone()]})).unwrap();
    assert_eq!(info(&mut s, &r2.id).fills, n.fills);
    assert_eq!(s.doc().images().len(), 1);
    // Strokes cannot be images; unknown ids are refused.
    let before = snapshot(&s);
    let r = update(&mut s, json!({"id": r.id, "stroke": {"color": {"type":"image","image":id}, "width": 2}}));
    rejected(&s, &before, r, "fills only");
    let r = update(&mut s, json!({"id": r2.id, "fill": {"type":"image","image":"0123456789abcdef0123456789abcdef"}}));
    rejected(&s, &before, r, "not in the document");
    // Saved and reopened, the image is still there.
    s.save().unwrap();
    let again = Session::open(s.path(), false).unwrap();
    assert_eq!(again.doc().images().len(), 1);
}

#[test]
fn image_paths_outside_the_folder_or_oversized_or_garbage_are_rejected() {
    let mut s = session();
    let d = dir(&s);
    std::fs::write(d.join("bad.png"), b"\x89PNG\r\n\x1a\ngarbage").unwrap();
    std::fs::write(d.join("note.txt"), b"x").unwrap();
    let big = vec![0u8; rf_model::MAX_IMAGE_BYTES + 10];
    std::fs::write(d.join("big.png"), big).unwrap();
    let outside = d.parent().unwrap().join(format!("rf-outside-{}.png", std::process::id()));
    std::fs::write(&outside, png_bytes(1, 1)).unwrap();
    let board = artboard(&mut s);
    let before = snapshot(&s);
    for (path, needle) in [
        ("../".to_string() + outside.file_name().unwrap().to_str().unwrap(), "\"..\""),
        (outside.display().to_string(), "absolute"),
        ("missing.png".into(), "does not exist"),
        ("note.txt".into(), "does not end in"),
        ("bad.png".into(), "could not be"),
        ("big.png".into(), "32 MB"),
    ] {
        let r = update(&mut s, json!({"id": board, "fill": {"type":"image","image_path": path}}));
        rejected(&s, &before, r, needle);
    }
    #[cfg(unix)]
    {
        std::os::unix::fs::symlink(&outside, d.join("link.png")).unwrap();
        let r = update(&mut s, json!({"id": board, "fill": {"type":"image","image_path":"link.png"}}));
        rejected(&s, &before, r, "outside");
    }
    let _ = std::fs::remove_file(outside);
}

const SVG: &str = r##"<svg xmlns="http://www.w3.org/2000/svg" width="100" height="50">
  <rect id="a" width="40" height="40" fill="#ff0000"/>
  <g id="g" transform="translate(50 0)"><circle cx="20" cy="20" r="10" fill="#00ff00"/></g>
  <filter id="f"><feTurbulence baseFrequency="1"/></filter>
  <g filter="url(#f)"><rect y="45" width="5" height="5"/></g>
</svg>"##;

#[test]
fn import_svg_is_one_step_and_reports_skipped_features() {
    let mut s = session();
    std::fs::write(dir(&s).join("logo.svg"), SVG).unwrap();
    let board = artboard(&mut s);
    let r = s.import_svg(&ImportSvgParams { path: "logo.svg".into(), parent: Some(board.clone()) }).unwrap();
    valid(&s);
    assert_eq!(r.ids.len(), 4, "{r:?}");
    assert!(r.unsupported.as_deref().is_some_and(|u| u.contains("filter (1)")), "{r:?}");
    let g = info(&mut s, &r.ids[0]);
    assert_eq!((g.kind.as_str(), g.name.as_str(), g.parent.as_deref()), ("group", "logo.svg", Some(board.as_str())));
    assert_eq!(info(&mut s, &r.ids[1]).fills, vec![PaintIn::from("#FF0000")]);
    assert_eq!(s.doc_summary().undo_label.as_deref(), Some("Import SVG"));
    undo(&mut s, 1);
    assert!(s.doc().get(parse_id(&r.ids[0]).unwrap()).is_none(), "one undo step");
    let before = snapshot(&s);
    std::fs::write(dir(&s).join("broken.svg"), "<svg").unwrap();
    for (path, needle) in [("broken.svg", "could not import"), ("../x.svg", "\"..\""), ("logo.png", "does not end in .svg"), ("nope.svg", "does not exist")] {
        let r = s.import_svg(&ImportSvgParams { path: path.into(), parent: None });
        rejected(&s, &before, r, needle);
    }
}

#[test]
fn export_writes_png_jpg_and_svg_inside_the_folder_only() {
    let mut s = session();
    let a = rect(&mut s, 10.0, 10.0);
    let d = dir(&s);
    let svg = s.export(&ExportParams { ids: Some(vec![a.clone()]), format: ExportFormatIn::Svg, scale: Some(2.0), path: "out.svg".into() }).unwrap();
    let text = std::fs::read_to_string(&svg.path).unwrap();
    assert!(text.contains(r#"width="100" height="40" viewBox="10 10 50 20""#), "{text}");
    for (format, path) in [(ExportFormatIn::Png, "out.png"), (ExportFormatIn::Jpg, "out.jpg")] {
        match s.export(&ExportParams { ids: Some(vec![a.clone()]), format, scale: Some(2.0), path: path.into() }) {
            Ok(e) => {
                assert_eq!((e.width, e.height), (100, 40));
                let bytes = std::fs::read(d.join(path)).unwrap();
                let magic: &[u8] = if format == ExportFormatIn::Jpg { &[0xff, 0xd8, 0xff] } else { b"\x89PNG" };
                assert!(bytes.starts_with(magic));
            }
            Err(e) if e.message.contains("no GPU adapter") => return println!("SKIPPED: {e}"),
            Err(e) => panic!("{e}"),
        }
    }
    for (format, path, needle) in [
        (ExportFormatIn::Png, "../out.png", "\"..\""),
        (ExportFormatIn::Jpg, "out.png", "does not end in .jpg"),
        (ExportFormatIn::Svg, "missing/out.svg", "does not exist"),
    ] {
        let e = s.export(&ExportParams { ids: None, format, scale: None, path: path.into() }).unwrap_err();
        assert!(e.message.contains(needle), "{e:?}");
    }
    let e = s.export(&ExportParams { ids: None, format: ExportFormatIn::Png, scale: Some(9.0), path: "x.png".into() }).unwrap_err();
    assert!(e.message.contains("scale"), "{e:?}");
}

#[test]
fn export_writes_a_pdf_with_one_page_per_node_and_reports_what_it_leaves_out() {
    let mut s = session();
    let (a, b) = (rect(&mut s, 10.0, 10.0), rect(&mut s, 30.0, 20.0));
    let pdf = s.export(&ExportParams { ids: Some(vec![a.clone(), b]), format: ExportFormatIn::Pdf, scale: None, path: "out.pdf".into() }).unwrap();
    let bytes = std::fs::read(&pdf.path).unwrap();
    assert!(bytes.starts_with(b"%PDF"));
    assert_eq!(String::from_utf8_lossy(&bytes).matches("/Type/Page/").count(), 2);
    assert!(pdf.warnings.is_empty(), "{:?}", pdf.warnings);
    let whole = s.export(&ExportParams { ids: None, format: ExportFormatIn::Pdf, scale: None, path: "all.pdf".into() }).unwrap();
    assert!(std::fs::read(&whole.path).unwrap().starts_with(b"%PDF"));
    let e = s.export(&ExportParams { ids: Some(vec![a]), format: ExportFormatIn::Pdf, scale: None, path: "out.png".into() }).unwrap_err();
    assert!(e.message.contains("does not end in .pdf"), "{e:?}");
}

#[test]
fn import_of_other_formats_keeps_symbols_as_instances() {
    use std::io::Write;
    let mut s = session();
    let layers = serde_json::json!([
        {"_class": "symbolMaster", "name": "Button", "symbolID": "S", "frame": {"x": 0, "y": 0, "width": 80, "height": 20},
         "layers": [{"_class": "rectangle", "name": "bg", "frame": {"x": 0, "y": 0, "width": 80, "height": 20}}]},
        {"_class": "symbolInstance", "name": "copy", "symbolID": "S", "frame": {"x": 0, "y": 40, "width": 80, "height": 20}}
    ]);
    let mut zip = zip::ZipWriter::new(std::fs::File::create(dir(&s).join("kit.sketch")).unwrap());
    for (name, data) in [("document.json", serde_json::json!({"pages": [{"_ref": "pages/a"}]})), ("pages/a.json", serde_json::json!({"layers": layers}))] {
        zip.start_file(name, zip::write::SimpleFileOptions::default()).unwrap();
        zip.write_all(data.to_string().as_bytes()).unwrap();
    }
    zip.finish().unwrap();
    let r = s.import_svg(&ImportSvgParams { path: "kit.sketch".into(), parent: None }).unwrap();
    valid(&s);
    assert_eq!(r.unsupported, None);
    // Both top-level layers, each with its child.
    assert_eq!(r.ids.len(), 4, "{r:?}");
    let copy = s.doc().get(parse_id(&r.ids[2]).unwrap()).unwrap();
    assert!(matches!(copy.link, Some(rf_model::ComponentLink::Instance { main }) if main == parse_id(&r.ids[0]).unwrap()), "{:?}", copy.link);
    assert_eq!(copy.children.len(), 1);
    assert_eq!(s.doc_summary().undo_label.as_deref(), Some("Import"));
}

#[test]
fn image_adjustments_are_set_reported_and_range_checked() {
    let mut s = session();
    std::fs::write(dir(&s).join("photo.png"), png_bytes(4, 2)).unwrap();
    let fill = json!({"type":"image","image_path":"photo.png","adjust":{"exposure":0.5,"saturation":-1}});
    let r = create(&mut s, json!({"kind":"rect","x":10,"y":10,"w":40,"h":20,"fill":fill})).unwrap();
    let n = info(&mut s, &r.id);
    let PaintIn::Paint(spec) = &n.fills[0] else { panic!("{:?}", n.fills) };
    let a = spec.adjust.unwrap();
    assert_eq!((a.exposure, a.saturation, a.contrast), (Some(0.5), Some(-1.0), None));
    let before = snapshot(&s);
    let r = update(&mut s, json!({"id": r.id, "fill": {"type":"image","image":spec.image,"adjust":{"tint":2}}}));
    rejected(&s, &before, r, "adjust.tint");
    let r = update(&mut s, json!({"id": n.id, "fill": {"type":"solid","color":"#ff0000","adjust":{}}}));
    rejected(&s, &before, r, "adjust does not apply");
}
