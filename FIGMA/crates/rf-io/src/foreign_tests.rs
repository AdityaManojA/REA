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
