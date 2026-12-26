use super::*;
use kurbo::Size;
use rf_model::{
    AutoLayout, Color, ImageBlob, ImageFormat, ImagePaint, ImageScaleMode, NewNode, TextProps,
};

fn add(
    doc: &mut Document,
    parent: NodeId,
    kind: NodeKind,
    name: &str,
    (x, y, w, h): (f64, f64, f64, f64),
) -> NodeId {
    let mut n = NewNode::new(kind, name, Size::new(w, h));
    n.transform = Affine::translate((x, y));
    let i = doc.children(parent).len();
    doc.insert(parent, i, n).unwrap()
}

/// A screen with an auto-layout row (a text and a star), a free image and a masked layer.
fn screen() -> (Document, NodeId) {
    let mut doc = Document::new(1);
    let page = doc.first_page();
    let f = add(
        &mut doc,
        page,
        NodeKind::Frame,
        "Home <screen>",
        (100.0, 100.0, 320.0, 200.0),
    );
    doc.get_mut(f).unwrap().fills = vec![Paint::Solid(Color {
        r: 1.0,
        g: 1.0,
        b: 1.0,
        a: 1.0,
    })];
    let row = add(
        &mut doc,
        f,
        NodeKind::Frame,
        "Toolbar",
        (0.0, 0.0, 320.0, 40.0),
    );
    doc.get_mut(row).unwrap().layout = Some(AutoLayout {
        gap: 8.0,
        padding: [12.0; 4],
        ..Default::default()
    });
    let t = add(
        &mut doc,
        row,
        NodeKind::Text,
        "Title",
        (12.0, 12.0, 60.0, 16.0),
    );
    doc.get_mut(t).unwrap().props =
        rf_model::NodeProps::Text(TextProps::new("Fish & <chips>", 14.0));
    add(
        &mut doc,
        row,
        NodeKind::Star,
        "Icon",
        (80.0, 12.0, 16.0, 16.0),
    );
    let png = crate::encode_png(1, 1, &[255, 0, 0, 255]).unwrap();
    let blob = ImageBlob {
        format: ImageFormat::Png,
        width: 1,
        height: 1,
        bytes: png.into(),
    };
    let img = doc.add_image(blob).unwrap();
    let photo = add(
        &mut doc,
        f,
        NodeKind::RoundedRectangle,
        "Photo",
        (20.0, 60.0, 100.0, 80.0),
    );
    doc.get_mut(photo).unwrap().fills =
        vec![Paint::Image(ImagePaint::new(img, ImageScaleMode::Fit))];
    let m = add(
        &mut doc,
        f,
        NodeKind::Ellipse,
        "Mask",
        (200.0, 60.0, 50.0, 50.0),
    );
    doc.get_mut(m).unwrap().is_mask = true;
    let hidden = add(
        &mut doc,
        f,
        NodeKind::RoundedRectangle,
        "Hidden",
        (0.0, 0.0, 5.0, 5.0),
    );
    doc.get_mut(hidden).unwrap().visible = false;
    (doc, f)
}

#[test]
fn a_frame_exports_as_nested_divs_flexbox_text_images_and_svg() {
    let (doc, f) = screen();
    let e = export_code(&doc, f, CssUnit::Px).unwrap();
    let html = &e.html;
    assert!(html.contains("<link rel=\"stylesheet\" href=\"styles.css\">"));
    assert!(html.contains("<title>Home &lt;screen&gt;</title>"));
    assert!(html.contains("<div class=\"home-screen\">\n    <div class=\"toolbar\">\n      <p class=\"title\">Fish &amp; &lt;chips&gt;</p>"), "{html}");
    assert!(
        html.contains("<img class=\"icon\" src=\"assets/icon.svg\""),
        "{html}"
    );
    assert!(
        html.contains("<img class=\"photo\" src=\"assets/image-"),
        "{html}"
    );
    assert!(
        !html.contains("hidden") && !html.contains("class=\"mask\""),
        "hidden layers and masks are left out"
    );
    let css = &e.css;
    let block = |class: &str| {
        css.split(&format!(".{class} {{\n"))
            .nth(1)
            .and_then(|s| s.split('}').next())
            .unwrap_or("")
            .to_string()
    };
    let toolbar = block("toolbar");
    assert!(
        toolbar.contains("display: flex;")
            && toolbar.contains("gap: 8px;")
            && toolbar.contains("padding: 12px;"),
        "{toolbar}"
    );
    assert!(
        toolbar.contains("position: absolute;") && toolbar.contains("left: 0;"),
        "the toolbar is placed in its frame: {toolbar}"
    );
    assert!(
        !block("title").contains("position"),
        "auto layout places its children"
    );
    assert!(
        block("home-screen").contains("position: relative;"),
        "{css}"
    );
    let photo = block("photo");
    assert!(
        photo.contains("object-fit: contain;")
            && photo.contains("left: 20px;")
            && photo.contains("top: 60px;"),
        "{photo}"
    );
    assert!(css.contains("box-sizing: border-box"));
    // Assets: the image's own bytes and the star's SVG.
    let names: Vec<&str> = e.assets.iter().map(|(p, _)| p.as_str()).collect();
    assert_eq!(names.len(), 2, "{names:?}");
    assert!(names.contains(&"assets/icon.svg") && names.iter().any(|n| n.ends_with(".png")));
    // What is not exported is said, in the result and in the page.
    assert!(
        e.notes
            .iter()
            .any(|n| n.starts_with("Mask: used as a mask")),
        "{:?}",
        e.notes
    );
    assert!(
        e.notes
            .iter()
            .any(|n| n.starts_with("Icon: a vector shape")),
        "{:?}",
        e.notes
    );
    assert!(html.contains("Not exported as designed:"));
}

#[test]
fn write_and_refuse() {
    let (doc, f) = screen();
    let e = export_code(&doc, f, CssUnit::Rem(16.0)).unwrap();
    assert!(e.css.contains("width: 20rem;"), "{}", e.css);
    let dir = std::env::temp_dir().join(format!("rf-code-export-{}", std::process::id()));
    let files = write_code_export(&e, &dir).unwrap();
    assert_eq!(files.len(), 4);
    assert!(
        dir.join("index.html").exists()
            && dir.join("styles.css").exists()
            && dir.join("assets/icon.svg").exists()
    );
    // The zip (the browser's download) holds the same files at the same paths.
    let mut zip = zip::ZipArchive::new(std::io::Cursor::new(e.to_zip().unwrap())).unwrap();
    assert_eq!(zip.len(), files.len());
    for (rel, bytes) in e.files() {
        let mut back = Vec::new();
        std::io::Read::read_to_end(&mut zip.by_name(rel).unwrap(), &mut back).unwrap();
        assert_eq!(back, std::fs::read(dir.join(rel)).unwrap(), "{rel}");
        assert_eq!(back, bytes, "{rel}");
    }
    std::fs::remove_dir_all(&dir).unwrap();
    assert!(export_code(&doc, doc.first_page(), CssUnit::Px).is_err());
}

#[test]
fn handoff_data_is_saved_and_old_files_are_unchanged() {
    let (mut doc, f) = screen();
    let plain = crate::document_to_string(&doc).unwrap();
    assert!(!plain.contains("handoff"), "nothing written when empty");
    assert_eq!(
        crate::document_to_string(&crate::document_from_str(&plain).unwrap()).unwrap(),
        plain
    );
    let ready = rf_model::fingerprint(&doc, f);
    let h = &mut doc.get_mut(f).unwrap().handoff;
    h.annotations.push(rf_model::Annotation {
        text: "Use the grid".into(),
        properties: vec!["layout".into()],
    });
    h.links.push(rf_model::DevLink {
        title: "Spec".into(),
        url: "https://example.com/spec".into(),
    });
    h.ready = ready;
    let text = crate::document_to_string(&doc).unwrap();
    let back = crate::document_from_str(&text).unwrap();
    assert_eq!(back.get(f).unwrap().handoff, doc.get(f).unwrap().handoff);
    assert_eq!(
        rf_model::handoff_status(&back, f),
        Some(rf_model::HandoffStatus::Ready)
    );
    let bad = text.replace("https://example.com/spec", "javascript:alert(1)");
    assert!(
        crate::document_from_str(&bad).is_err(),
        "invalid dev links are refused on load"
    );
}

#[test]
fn a_frame_exports_as_a_react_component_with_tailwind_classes() {
    let (doc, f) = screen();
    let e = export_react(&doc, f, CssUnit::Px).unwrap();
    let jsx = &e.html;
    assert_eq!(e.main_file, "HomeScreen.jsx");
    assert!(jsx.contains("export default function HomeScreen() {\n  return (\n    <div className=\""), "{jsx}");
    assert!(jsx.contains("w-[320px]") && jsx.contains("h-[200px]"), "{jsx}");
    // The auto-layout row is flex with an exact gap and padding.
    let row = jsx.lines().find(|l| l.contains("flex-row")).expect("row");
    assert!(row.contains(" flex ") && row.contains("gap-[8px]") && row.contains("p-[12px]"), "{row}");
    // Text is escaped for JSX; images are self-closing; no stylesheet or class attribute.
    assert!(jsx.contains(">Fish &amp; &lt;chips&gt;</p>"), "{jsx}");
    assert!(jsx.contains("<img className=\"") && jsx.contains(" />"), "{jsx}");
    assert!(!jsx.contains("class=\"") && !jsx.contains("<link"), "{jsx}");
    assert!(jsx.contains("[background:"), "fills fall back to arbitrary properties: {jsx}");
    assert!(e.css.is_empty() && e.assets.iter().any(|a| a.0 == "assets/icon.svg"));
    let dir = std::env::temp_dir().join(format!("rf-react-{}", std::process::id()));
    let files = write_code_export(&e, &dir).unwrap();
    assert!(files.iter().any(|p| p.ends_with("HomeScreen.jsx")));
    assert!(!dir.join("styles.css").exists());
    std::fs::remove_dir_all(&dir).unwrap();
}

#[test]
fn tailwind_maps_grid_tracks_and_escapes_values() {
    use crate::react_out::{component_name, tailwind};
    let d = |p: &str, v: &str| Decl { prop: p.into(), value: v.into() };
    let t = tailwind(&[
        d("display", "grid"),
        d("grid-template-columns", "1fr 120px"),
        d("font-family", "\"Open_Sans\", sans-serif"),
        d("", "a comment"),
    ]);
    assert_eq!(t, "grid grid-cols-[1fr_120px] [font-family:'Open\\_Sans',_sans-serif]");
    assert_eq!(component_name("3d card!"), "N3dCard");
    assert_eq!(component_name("!!"), "Component");
}
