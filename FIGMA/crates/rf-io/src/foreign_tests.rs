use std::f64::consts::PI;

use kurbo::Shape;
use rf_model::{Document, Node, NodeId, NodeKind, NodeProps};

use crate::foreign::{import_foreign_into, ForeignImport};

pub(crate) fn import(bytes: &[u8], ext: &str) -> (Document, ForeignImport) {
    let mut doc = Document::new(0);
    let r = import_foreign_into(&mut doc, bytes, "file", ext).expect("import");
    crate::document_to_string(&doc).expect("a valid document");
    (doc, r)
}

/// Every node under `id`, depth first.
pub(crate) fn all<'a>(doc: &'a Document, id: NodeId) -> Vec<&'a Node> {
    doc.children(id).iter().flat_map(|c| std::iter::once(doc.get(*c).unwrap()).chain(all(doc, *c))).collect()
}

pub(crate) fn named<'a>(doc: &'a Document, name: &str) -> &'a Node {
    all(doc, doc.first_page()).into_iter().find(|n| n.name == name).unwrap_or_else(|| panic!("no layer {name}"))
}

fn dxf(pairs: &str) -> Vec<u8> {
    pairs.split_whitespace().collect::<Vec<_>>().join("\r\n").into_bytes()
}

#[test]
fn dxf_entities_layers_and_blocks() {
    let bytes = dxf("0 SECTION 2 TABLES 0 LAYER 2 walls 62 1 0 ENDSEC
        0 SECTION 2 BLOCKS 0 BLOCK 2 dot 10 0 20 0 0 CIRCLE 8 0 10 0 20 0 40 5 0 ENDBLK 0 ENDSEC
        0 SECTION 2 ENTITIES
        0 LINE 8 walls 10 0 20 0 11 100 21 0
        0 LWPOLYLINE 8 walls 70 1 10 0 20 0 10 100 20 0 42 1 10 100 20 50
        0 ARC 10 50 20 50 40 10 50 0 51 90
        0 ELLIPSE 10 0 20 0 11 20 21 0 40 0.5
        0 SPLINE 71 3 40 0 40 0 40 0 40 0 40 1 40 1 40 1 40 1 10 0 20 0 10 0 20 10 10 10 20 10 10 10 20 0
        0 POLYLINE 70 0 0 VERTEX 10 1 20 1 0 VERTEX 10 2 20 2 0 SEQEND
        0 TEXT 10 0 20 80 40 10 1 Hello%%d
        0 INSERT 8 walls 2 dot 10 200 20 0 41 2 42 2
        0 3DFACE 8 walls
        0 ENDSEC 0 EOF");
    let (doc, r) = import(&bytes, "DXF");
    assert_eq!(r.nodes.len(), 1);
    assert_eq!(r.unsupported.get("unsupported entity"), Some(&1));
    let frame = doc.get(r.nodes[0]).unwrap();
    assert_eq!(frame.kind, NodeKind::Frame);
    let walls = named(&doc, "walls");
    assert_eq!(walls.children.len(), 3);
    assert_eq!(named(&doc, "0").children.len(), 5);
    // The line is 100 long and y points down: the arc above it in the drawing is above it.
    let line = named(&doc, "LINE");
    assert_eq!(line.size.width, 100.0);
    assert!(named(&doc, "ARC").transform.translation().y < line.transform.translation().y);
    // The block's circle: radius 5 scaled by 2, on the insert's layer in its colour.
    let dot = named(&doc, "CIRCLE");
    assert_eq!(dot.parent, Some(walls.id));
    assert!((dot.size.width - 20.0).abs() < 0.1, "{dot:?}");
    assert_eq!(dot.strokes[0].paint.solid_color().unwrap().r, 1.0);
    let NodeProps::Text(t) = &named(&doc, "Text").props else { panic!("text") };
    assert_eq!(t.content, "Hello\u{b0}");
    let NodeProps::Vector { path } = &named(&doc, "SPLINE").props else { panic!("spline") };
    // Control points (0,0) (0,10) (10,10) (10,0): the curve is exactly that Bezier.
    assert!((path.bounding_box().height() - 7.5).abs() < 1e-6);
    // A bulge of 1 is a half circle of diameter 50.
    let poly = named(&doc, "LWPOLYLINE");
    assert!((poly.size.width - 125.0).abs() < 0.1, "{} {PI}", poly.size.width);
}

#[test]
fn dxf_errors_add_nothing() {
    let mut doc = Document::new(0);
    for bad in [&b"AutoCAD Binary DXF\r\n"[..], b"not a dxf\nat all\n", b"0\nEOF\n"] {
        assert!(import_foreign_into(&mut doc, bad, "x", "dxf").is_err());
    }
    assert!(import_foreign_into(&mut doc, b"x", "x", "xyz").is_err());
    assert!(doc.children(doc.first_page()).is_empty());
}

pub(crate) fn zip_of(files: &[(&str, &[u8])]) -> Vec<u8> {
    use std::io::Write;
    let mut w = zip::ZipWriter::new(std::io::Cursor::new(Vec::new()));
    for (name, data) in files {
        w.start_file(*name, zip::write::SimpleFileOptions::default()).unwrap();
        w.write_all(data).unwrap();
    }
    w.finish().unwrap().into_inner()
}

#[test]
fn sketch_artboards_shapes_text_symbols_and_images() {
    use serde_json::json;
    let frame = |x: f64, y: f64, w: f64, h: f64| json!({"x": x, "y": y, "width": w, "height": h});
    let red = json!({"red": 1, "green": 0, "blue": 0, "alpha": 1});
    let style = json!({
        "fills": [{"isEnabled": true, "fillType": 0, "color": red}],
        "borders": [{"isEnabled": true, "fillType": 0, "color": red, "thickness": 2, "position": 1}],
        "shadows": [{"isEnabled": true, "color": red, "offsetX": 1, "offsetY": 2, "blurRadius": 3, "spread": 0}],
        "contextSettings": {"opacity": 0.5, "blendMode": 2}
    });
    let label = json!({"_class": "text", "name": "label", "do_objectID": "T1", "frame": frame(0.0, 0.0, 80.0, 20.0),
        "attributedString": {"string": "Hi there", "attributes": [
            {"location": 0, "length": 2, "attributes": {"MSAttributedStringFontAttribute": {"attributes": {"name": "HelveticaNeue-Bold", "size": 16}}}},
            {"location": 3, "length": 5, "attributes": {"MSAttributedStringFontAttribute": {"attributes": {"name": "HelveticaNeue", "size": 16}}}}
        ]}});
    let master = json!({"_class": "symbolMaster", "name": "Button", "do_objectID": "M", "symbolID": "S1",
        "frame": frame(400.0, 0.0, 100.0, 40.0), "layers": [label]});
    let rect = json!({"_class": "rectangle", "name": "box", "frame": frame(10.0, 10.0, 50.0, 30.0), "fixedRadius": 4, "style": style});
    let path = json!({"_class": "shapePath", "name": "tri", "isClosed": true, "frame": frame(0.0, 50.0, 10.0, 10.0), "points": [
        {"point": "{0, 1}"}, {"point": "{0.5, 0}"}, {"point": "{1, 1}"}]});
    let instance = json!({"_class": "symbolInstance", "name": "button 1", "symbolID": "S1", "frame": frame(10.0, 80.0, 100.0, 40.0),
        "overrideValues": [{"overrideName": "T1_stringValue", "value": "Buy"}]});
    let bitmap = json!({"_class": "bitmap", "name": "photo", "frame": frame(0.0, 0.0, 2.0, 2.0), "image": {"_ref": "images/a.png"}});
    let board = json!({"_class": "artboard", "name": "Board", "frame": frame(0.0, 0.0, 200.0, 200.0),
        "layers": [rect, path, instance, {"_class": "group", "name": "g", "frame": frame(5.0, 5.0, 2.0, 2.0), "layers": [bitmap]}]});
    let png = crate::encode_png(2, 2, &[255; 16]).unwrap();
    let bytes = zip_of(&[
        ("document.json", json!({"pages": [{"_ref": "pages/a"}, {"_ref": "pages/b"}]}).to_string().as_bytes()),
        ("pages/a.json", json!({"name": "one", "layers": [board]}).to_string().as_bytes()),
        ("pages/b.json", json!({"name": "Symbols", "layers": [master]}).to_string().as_bytes()),
        ("images/a.png", &png),
    ]);
    let (doc, r) = import(&bytes, "sketch");
    assert!(r.unsupported.is_empty(), "{:?}", r.unsupported);
    assert_eq!(r.nodes.len(), 2);
    let rect = named(&doc, "box");
    assert_eq!(rect.props, NodeProps::RoundedRect { radii: [4.0; 4] });
    assert_eq!((rect.opacity, rect.blend_mode, rect.effects.len()), (0.5, rf_model::BlendMode::Multiply, 1));
    assert_eq!(rect.strokes[0].align, rf_model::StrokeAlign::Inside);
    assert_eq!(named(&doc, "tri").kind, NodeKind::Vector);
    assert!(named(&doc, "photo").fills[0].image().is_some());
    let main = named(&doc, "Button");
    assert_eq!(main.link, Some(rf_model::ComponentLink::Main));
    // The second page sits to the right of the first.
    assert!(main.transform.translation().x >= 300.0);
    let instance = named(&doc, "button 1");
    assert_eq!(instance.link, Some(rf_model::ComponentLink::Instance { main: main.id }));
    let copy = doc.get(instance.children[0]).unwrap();
    assert_eq!(copy.origin, Some(main.children[0]));
    let NodeProps::Text(t) = &copy.props else { panic!("text") };
    assert_eq!((t.content.as_str(), t.family.as_str(), t.weight), ("Buy", "Helvetica Neue", 700));
    let NodeProps::Text(t) = &doc.get(main.children[0]).unwrap().props else { panic!("text") };
    assert_eq!((t.runs.len(), t.runs[0].start, t.runs[0].end, t.runs[0].style.weight), (1, 3, 8, Some(400)));
}

/// A one-page 100x100 PDF with `content` as its page content (no xref: it is rebuilt).
fn pdf(content: &str) -> Vec<u8> {
    format!(
        "%PDF-1.7\n1 0 obj<</Type/Catalog/Pages 2 0 R>>endobj\n2 0 obj<</Type/Pages/Kids[3 0 R]/Count 1>>endobj\n\
         3 0 obj<</Type/Page/Parent 2 0 R/MediaBox[0 0 100 100]/Contents 4 0 R/Resources<</Font<</F 5 0 R>>>>>>endobj\n\
         4 0 obj<</Length {}>>stream\n{content}\nendstream endobj\n\
         5 0 obj<</Type/Font/Subtype/Type1/BaseFont/Helvetica>>endobj\ntrailer<</Root 1 0 R>>\n%%EOF",
        content.len()
    )
    .into_bytes()
}

#[test]
fn pdf_paths_strokes_and_text() {
    let bytes = pdf("1 0 0 rg 10 10 30 20 re f 0 0 1 RG 4 w 0 50 m 20 90 40 90 60 50 c S 0 g BT /F 12 Tf 10 70 Td (Hi) Tj ET");
    let (doc, r) = import(&bytes, "pdf");
    assert!(r.unsupported.is_empty(), "{:?}", r.unsupported);
    let frame = doc.get(r.nodes[0]).unwrap();
    assert_eq!((frame.kind, frame.size.width, frame.size.height), (NodeKind::Frame, 100.0, 100.0));
    let layers = all(&doc, frame.id);
    assert_eq!(layers.len(), 3, "{layers:?}");
    // y points down: the rectangle near the bottom of the PDF page is near the bottom.
    assert_eq!(layers[0].transform.translation(), kurbo::Vec2::new(10.0, 70.0));
    assert_eq!(layers[0].fills[0].solid_color().unwrap().r, 1.0);
    assert_eq!((layers[1].strokes[0].width, layers[1].fills.len()), (4.0, 0));
    let text = layers[2];
    assert!(text.name == "Text" && text.size.width > 5.0 && text.size.height > 5.0 && text.size.height < 12.0, "{text:?}");
}

#[test]
fn rf_pdf_export_imports_back_with_its_image() {
    let png = crate::encode_png(2, 2, &[255; 16]).unwrap();
    let mut doc = Document::new(0);
    let image = doc.add_image(crate::image_blob_from_bytes(&png).unwrap()).unwrap();
    let mut n = rf_model::NewNode::new(NodeKind::RoundedRectangle, "photo", kurbo::Size::new(40.0, 40.0));
    n.fills = vec![rf_model::Paint::Image(rf_model::ImagePaint::new(image, rf_model::ImageScaleMode::Fill))];
    let page = doc.first_page();
    let id = doc.insert(page, 0, n).unwrap();
    let exported = crate::export_pdf(&doc, &[id]).unwrap();
    let (back, r) = import(&exported.bytes, "ai");
    let image = all(&back, r.nodes[0]).into_iter().find(|n| n.name == "Image").expect("an image layer");
    let shown = image.transform.transform_rect_bbox(image.size.to_rect());
    assert!((shown.width() - 40.0).abs() < 0.1 && (shown.height() - 40.0).abs() < 0.1, "{shown:?}");
    assert!(import_foreign_into(&mut Document::new(0), b"%!PS-Adobe", "x", "ai").is_err());
}

/// A 4x4 RGB PSD: a folder "set" holding a 2x1 layer (RLE, then raw channels) at (1, 2).
fn psd() -> Vec<u8> {
    let be32 = |v: u32| v.to_be_bytes().to_vec();
    let extra = |name: &str, section: Option<u32>| {
        let mut e = [be32(0), be32(0)].concat();
        e.push(name.len() as u8);
        e.extend(name.bytes());
        while (e.len() - 8) % 4 != 0 {
            e.push(0);
        }
        if let Some(kind) = section {
            e.extend([&b"8BIMlsct"[..], &be32(4), &be32(kind)].concat());
        }
        e
    };
    let record = |rect: [u32; 4], channels: &[(i16, u32)], blend: &[u8], opacity: u8, flags: u8, extra: Vec<u8>| {
        let mut r: Vec<u8> = rect.iter().flat_map(|v| v.to_be_bytes()).collect();
        r.extend((channels.len() as u16).to_be_bytes());
        for (id, len) in channels {
            r.extend(id.to_be_bytes());
            r.extend(len.to_be_bytes());
        }
        r.extend([b"8BIM", blend, &[opacity, 0, flags, 0]].concat());
        r.extend(be32(extra.len() as u32));
        r.extend(extra);
        r
    };
    let mut info = 3u16.to_be_bytes().to_vec();
    info.extend(record([0; 4], &[], b"norm", 255, 0, extra("</group>", Some(3))));
    // Red is RLE (a run of two 255s), green and blue raw.
    info.extend(record([2, 1, 3, 3], &[(0, 6), (1, 4), (2, 4)], b"mul ", 128, 2, extra("dot", None)));
    info.extend(record([0; 4], &[], b"pass", 255, 0, extra("set", Some(1))));
    info.extend([0, 1, 0, 2, 0xff, 0xff]);
    info.extend([0, 0, 0, 0, 0, 0, 0, 0]);
    let mut out = b"8BPS".to_vec();
    out.extend([0, 1, 0, 0, 0, 0, 0, 0, 0, 3]);
    out.extend([be32(4), be32(4)].concat());
    out.extend([0, 8, 0, 3]);
    out.extend([be32(0), be32(0)].concat());
    out.extend(be32(info.len() as u32 + 4));
    out.extend(be32(info.len() as u32));
    out.extend(info);
    out
}

#[test]
fn psd_layers_and_folders() {
    let (doc, r) = import(&psd(), "psd");
    assert!(r.unsupported.is_empty(), "{:?}", r.unsupported);
    let frame = doc.get(r.nodes[0]).unwrap();
    assert_eq!((frame.size.width, frame.size.height), (4.0, 4.0));
    let set = named(&doc, "set");
    assert_eq!((set.kind, set.children.len()), (NodeKind::Group, 1));
    let dot = named(&doc, "dot");
    assert_eq!(dot.transform.translation(), kurbo::Vec2::new(1.0, 2.0));
    assert_eq!((dot.visible, dot.blend_mode), (false, rf_model::BlendMode::Multiply));
    assert!((dot.opacity - 128.0 / 255.0).abs() < 1e-6);
    let blob = doc.image(&dot.fills[0].image().unwrap().image).unwrap();
    assert_eq!((blob.width, blob.height), (2, 1));
    for cut in [3, 30, psd().len() - 3] {
        assert!(import_foreign_into(&mut Document::new(0), &psd()[..cut], "x", "psd").is_err(), "{cut}");
    }
}

#[test]
fn penpot_export_imports_back() {
    use kurbo::{Affine, Point, Size};
    use rf_model::{Color, Effect, EffectKind, ImagePaint, ImageScaleMode, NewNode, Paint, Stroke, TextProps};
    let mut doc = Document::new(0);
    let png = crate::encode_png(2, 2, &[255; 16]).unwrap();
    let image = doc.add_image(crate::image_blob_from_bytes(&png).unwrap()).unwrap();
    let page = doc.first_page();
    let red = Paint::Solid(Color { r: 1.0, g: 0.0, b: 0.0, a: 1.0 });
    let add = |doc: &mut Document, parent, kind, name: &str, size: Size, at: Affine| {
        let mut n = NewNode::new(kind, name, size);
        n.transform = at;
        n.fills = vec![red.clone()];
        let i = doc.children(parent).len();
        doc.insert(parent, i, n).unwrap()
    };
    let board = add(&mut doc, page, NodeKind::Frame, "board", Size::new(200.0, 100.0), Affine::translate((50.0, 60.0)));
    let turned = Affine::translate((30.0, 20.0)) * Affine::rotate(0.5);
    let rect = add(&mut doc, board, NodeKind::RoundedRectangle, "rect", Size::new(40.0, 10.0), turned);
    let n = doc.get_mut(rect).unwrap();
    n.strokes = vec![Stroke::new(red.clone(), 3.0)];
    n.effects = vec![Effect::new(EffectKind::DropShadow)];
    n.opacity = 0.5;
    let photo = add(&mut doc, board, NodeKind::Ellipse, "photo", Size::new(10.0, 10.0), Affine::translate((100.0, 10.0)));
    doc.get_mut(photo).unwrap().fills = vec![Paint::Image(ImagePaint::new(image, ImageScaleMode::Fill))];
    let star = add(&mut doc, board, NodeKind::Star, "star", Size::new(20.0, 20.0), Affine::translate((10.0, 60.0)));
    let label = add(&mut doc, board, NodeKind::Text, "label", Size::new(80.0, 20.0), Affine::translate((60.0, 60.0)));
    doc.get_mut(label).unwrap().props = NodeProps::Text(TextProps::new("one\ntwo", 14.0));

    let exported = crate::export_penpot(&doc, "test").unwrap();
    assert!(exported.warnings.is_empty(), "{:?}", exported.warnings);
    let (back, r) = import(&exported.bytes, "penpot");
    assert!(r.unsupported.is_empty(), "{:?}", r.unsupported);
    for (name, id) in [("board", board), ("rect", rect), ("photo", photo), ("label", label)] {
        let (a, b) = (doc.get(id).unwrap(), named(&back, name));
        assert_eq!((b.kind, b.size.width.round(), b.size.height.round()), (a.kind, a.size.width, a.size.height), "{name}");
        for p in [Point::ZERO, Point::new(10.0, 5.0)] {
            assert!((a.transform * p).distance(b.transform * p) < 1e-6, "{name}");
        }
    }
    let r = named(&back, "rect");
    assert_eq!((r.opacity, r.strokes[0].width, r.effects.len()), (0.5, 3.0, 1));
    assert!(named(&back, "photo").fills[0].image().is_some());
    let (a, b) = (doc.get(star).unwrap(), named(&back, "star"));
    let bounds = |n: &Node| (n.transform * rf_model::local_path(n)).bounding_box();
    assert!((bounds(a).center() - bounds(b).center()).hypot() < 0.01);
    let NodeProps::Text(t) = &named(&back, "label").props else { panic!("text") };
    assert_eq!(t.content, "one\ntwo");
}
