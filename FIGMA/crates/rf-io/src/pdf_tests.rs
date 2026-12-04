//! PDF export: pages, sizes, real text, gradients, images, effects and what is reported.

use super::*;
use flate2::read::ZlibDecoder;
use kurbo::{Affine, Point, Size};
use rf_model::{
    Color as C, Effect, EffectKind, Gradient, GradientStop, ImagePaint, ImageScaleMode, NewNode, NodeKind, Paint, Stroke, StrokeAlign,
    TextProps,
};
use std::io::Read;

const BLACK: C = C { r: 0.0, g: 0.0, b: 0.0, a: 1.0 };

fn add(d: &mut Document, parent: NodeId, kind: NodeKind, (x, y, w, h): (f64, f64, f64, f64), fills: Vec<Paint>) -> NodeId {
    let mut n = NewNode::new(kind, "n", Size::new(w, h));
    n.transform = Affine::translate((x, y));
    n.fills = fills;
    let at = d.children(parent).len();
    d.insert(parent, at, n).unwrap()
}

fn solid(r: f32, g: f32, b: f32) -> Paint {
    Paint::Solid(C { r, g, b, a: 1.0 })
}

/// Page sizes from the page dictionaries (which krilla writes uncompressed).
fn page_sizes(pdf: &[u8]) -> Vec<(f64, f64)> {
    let text = String::from_utf8_lossy(pdf);
    let pages = text.matches("/Type/Page/").count();
    let boxes: Vec<(f64, f64)> = text
        .split("/MediaBox[")
        .skip(1)
        .map(|r| {
            let v: Vec<f64> = r[..r.find(']').unwrap()].split_whitespace().map(|n| n.parse().unwrap()).collect();
            (v[2] - v[0], v[3] - v[1])
        })
        .collect();
    assert_eq!(pages, boxes.len(), "every page has a media box");
    boxes
}

/// Every deflate stream of the file, inflated (streams that are not deflate are skipped).
fn streams(pdf: &[u8]) -> Vec<Vec<u8>> {
    let mut out = Vec::new();
    let mut at = 0;
    while let Some(i) = find(&pdf[at..], b"\nstream\n").map(|i| i + at) {
        let start = i + 8;
        let Some(end) = find(&pdf[start..], b"\nendstream").map(|e| e + start) else { break };
        let mut inflated = Vec::new();
        if ZlibDecoder::new(&pdf[start..end]).read_to_end(&mut inflated).is_ok() {
            out.push(inflated);
        }
        at = end;
    }
    out
}

fn find(hay: &[u8], needle: &[u8]) -> Option<usize> {
    hay.windows(needle.len()).position(|w| w == needle)
}

/// The text the file's ToUnicode maps give for its glyphs: what selecting and copying yields.
fn mapped_text(pdf: &[u8]) -> String {
    let mut out = String::new();
    for s in streams(pdf) {
        let s = String::from_utf8_lossy(&s).into_owned();
        for block in s.split("beginbfchar").skip(1) {
            for line in block.split("endbfchar").next().unwrap().lines() {
                let hex: Vec<&str> = line.split(['<', '>']).filter(|p| !p.trim().is_empty()).collect();
                if let [_, u] = hex[..] {
                    let units: Vec<u16> = (0..u.len() / 4).map(|i| u16::from_str_radix(&u[i * 4..i * 4 + 4], 16).unwrap()).collect();
                    out.push_str(&String::from_utf16_lossy(&units));
                }
            }
        }
    }
    out
}

fn text_node(d: &mut Document, parent: NodeId, props: TextProps) -> NodeId {
    let id = add(d, parent, NodeKind::Text, (5.0, 5.0, 200.0, 40.0), vec![Paint::Solid(BLACK)]);
    d.get_mut(id).unwrap().props = NodeProps::Text(props);
    id
}

#[test]
fn one_page_per_node_sized_to_its_bounds() {
    let mut d = Document::new(1);
    let page = d.first_page();
    let a = add(&mut d, page, NodeKind::RoundedRectangle, (10.0, 20.0, 120.0, 80.0), vec![solid(1.0, 0.0, 0.0)]);
    let b = add(&mut d, page, NodeKind::Ellipse, (200.0, 5.0, 50.5, 30.25), vec![solid(0.0, 0.0, 1.0)]);
    let c = add(&mut d, page, NodeKind::RoundedRectangle, (0.0, 0.0, 10.0, 10.0), vec![]);
    d.get_mut(c).unwrap().visible = false;
    let r = export_pdf(&d, &[a, b, c]).unwrap();
    assert!(r.bytes.starts_with(b"%PDF"));
    assert_eq!(page_sizes(&r.bytes), vec![(120.0, 80.0), (50.5, 30.25)]);
    assert_eq!(r.warnings.len(), 1, "the hidden layer is reported: {:?}", r.warnings);
    // No ids: one page for everything on the page, over the union of the bounds.
    let all = export_pdf(&d, &[]).unwrap();
    assert_eq!(page_sizes(&all.bytes), vec![(240.5, 95.0)]);
}

#[test]
fn nothing_to_export_is_an_error() {
    let d = Document::new(1);
    assert!(export_pdf(&d, &[]).is_err());
    let mut d = Document::new(1);
    let page = d.first_page();
    let a = add(&mut d, page, NodeKind::Ellipse, (0.0, 0.0, 5.0, 5.0), vec![]);
    d.get_mut(a).unwrap().visible = false;
    assert!(export_pdf(&d, &[a]).is_err());
}

#[test]
fn strokes_count_towards_the_page_size() {
    let mut d = Document::new(1);
    let page = d.first_page();
    let a = add(&mut d, page, NodeKind::RoundedRectangle, (50.0, 50.0, 100.0, 40.0), vec![]);
    let mut st = Stroke::new(Paint::Solid(BLACK), 10.0);
    st.align = StrokeAlign::Outside;
    d.get_mut(a).unwrap().strokes = vec![st];
    let r = export_pdf(&d, &[a]).unwrap();
    assert_eq!(page_sizes(&r.bytes), vec![(120.0, 60.0)], "like the PNG export: outline plus stroke");
}

#[test]
fn text_is_real_text_with_an_embedded_font() {
    let mut d = Document::new(1);
    let page = d.first_page();
    let mut props = TextProps::new("Hello PDF\nsecond line", 18.0);
    props.weight = 700;
    props.underline = true;
    let t = text_node(&mut d, page, props);
    let r = export_pdf(&d, &[t]).unwrap();
    assert!(r.warnings.is_empty(), "{:?}", r.warnings);
    let text = mapped_text(&r.bytes);
    for ch in "Hello PDFsecondline".chars().filter(|c| !c.is_whitespace()) {
        assert!(text.contains(ch), "{ch:?} is selectable text: {text:?}");
    }
    let raw = String::from_utf8_lossy(&r.bytes);
    assert!(raw.contains("/FontFile2") || raw.contains("/FontFile3") || raw.contains("/Type0"), "a font is embedded");
}

#[test]
fn style_runs_italics_and_gradient_text_export() {
    let mut d = Document::new(1);
    let page = d.first_page();
    let mut props = TextProps::new("Red and italic", 20.0);
    props.italic = true;
    props.runs.push(rf_model::StyleRun {
        start: 0,
        end: 3,
        style: rf_model::RunStyle { fill: Some(C { r: 1.0, g: 0.0, b: 0.0, a: 1.0 }), ..Default::default() },
    });
    let t = text_node(&mut d, page, props);
    let grad = Gradient {
        stops: vec![GradientStop::new(0.0, BLACK), GradientStop::new(1.0, C { r: 0.0, g: 0.0, b: 1.0, a: 1.0 })],
        start: Point::new(0.0, 0.0),
        end: Point::new(1.0, 0.0),
    };
    d.get_mut(t).unwrap().fills = vec![Paint::LinearGradient(grad)];
    d.get_mut(t).unwrap().strokes = vec![Stroke::new(Paint::Solid(BLACK), 0.5)];
    let r = export_pdf(&d, &[t]).unwrap();
    assert!(r.warnings.is_empty(), "{:?}", r.warnings);
    assert!(mapped_text(&r.bytes).contains('R'));
}

#[test]
fn gradients_export_as_shadings() {
    let g = |a: Point, b: Point| Gradient {
        stops: vec![
            GradientStop::new(0.0, C { r: 1.0, g: 0.0, b: 0.0, a: 1.0 }),
            GradientStop::new(1.0, C { r: 0.0, g: 0.0, b: 1.0, a: 0.5 }),
        ],
        start: a,
        end: b,
    };
    let mut d = Document::new(1);
    let page = d.first_page();
    let (c, e) = (Point::new(0.5, 0.5), Point::new(1.0, 0.5));
    let paints = [
        Paint::LinearGradient(g(Point::new(0.0, 0.0), Point::new(1.0, 1.0))),
        Paint::RadialGradient(g(c, e)),
        Paint::AngularGradient(g(c, e)),
        Paint::LinearGradient(g(Point::new(0.0, 0.0), Point::new(1.0, 0.0))).with_style(0.5, true),
    ];
    let ids: Vec<NodeId> =
        paints.into_iter().map(|p| add(&mut d, page, NodeKind::RoundedRectangle, (0.0, 0.0, 60.0, 40.0), vec![p])).collect();
    let r = export_pdf(&d, &ids).unwrap();
    assert!(r.warnings.is_empty(), "{:?}", r.warnings);
    assert_eq!(page_sizes(&r.bytes).len(), 4);
    assert!(String::from_utf8_lossy(&r.bytes).contains("/ShadingType"), "gradients are shadings");
}

#[test]
fn images_are_embedded_in_every_scale_mode() {
    let rgba: Vec<u8> = (0..8 * 8u32).flat_map(|i| [(i * 13) as u8, 40, 90, 255]).collect();
    let png = crate::encode_png(8, 8, &rgba).unwrap();
    let jpg = crate::encode_jpeg(8, 8, &rgba, 90).unwrap();
    let mut d = Document::new(1);
    let page = d.first_page();
    let mut ids = Vec::new();
    for bytes in [&png, &jpg] {
        let img = d.add_image(crate::image_blob_from_bytes(bytes).unwrap()).unwrap();
        for mode in [ImageScaleMode::Fill, ImageScaleMode::Fit, ImageScaleMode::Crop, ImageScaleMode::Tile] {
            let p = Paint::Image(ImagePaint::new(img.clone(), mode)).with_style(0.8, true);
            ids.push(add(&mut d, page, NodeKind::RoundedRectangle, (0.0, 0.0, 50.0, 30.0), vec![p]));
        }
    }
    let r = export_pdf(&d, &ids).unwrap();
    assert!(r.warnings.is_empty(), "{:?}", r.warnings);
    assert_eq!(page_sizes(&r.bytes).len(), 8);
    assert!(String::from_utf8_lossy(&r.bytes).contains("/Subtype/Image"));
}

#[test]
fn layers_clips_masks_and_strokes_export() {
    let mut d = Document::new(1);
    let page = d.first_page();
    let frame = add(&mut d, page, NodeKind::Frame, (0.0, 0.0, 100.0, 100.0), vec![solid(0.9, 0.9, 0.9)]);
    d.get_mut(frame).unwrap().clips_content = true;
    let mask = add(&mut d, frame, NodeKind::Ellipse, (10.0, 10.0, 80.0, 80.0), vec![]);
    d.get_mut(mask).unwrap().is_mask = true;
    let blended = add(&mut d, frame, NodeKind::RoundedRectangle, (20.0, 20.0, 100.0, 100.0), vec![solid(1.0, 0.0, 0.0)]);
    let n = d.get_mut(blended).unwrap();
    n.opacity = 0.5;
    n.blend_mode = rf_model::BlendMode::Multiply;
    let mut st = Stroke::new(Paint::Solid(BLACK), 4.0);
    st.dashes = vec![6.0, 3.0];
    st.align = StrokeAlign::Inside;
    n.strokes = vec![st];
    let line = add(&mut d, frame, NodeKind::Line, (0.0, 50.0, 100.0, 0.0), vec![]);
    d.get_mut(line).unwrap().strokes = vec![Stroke::new(Paint::Solid(BLACK), 2.0)];
    let r = export_pdf(&d, &[frame]).unwrap();
    assert!(r.warnings.is_empty(), "{:?}", r.warnings);
    assert_eq!(page_sizes(&r.bytes), vec![(100.0, 100.0)], "a clipping frame is its own size, not its overflowing content's");
    assert!(String::from_utf8_lossy(&r.bytes).contains("/Multiply"));
}

#[test]
fn ellipse_arcs_export_as_their_outline() {
    let mut d = Document::new(1);
    let page = d.first_page();
    let pie = add(&mut d, page, NodeKind::Ellipse, (0.0, 0.0, 60.0, 60.0), vec![solid(1.0, 0.0, 0.0)]);
    d.get_mut(pie).unwrap().props = rf_model::ellipse_props(0.0, 90.0, 0.0);
    let r = export_pdf(&d, &[pie]).unwrap();
    assert!(r.warnings.is_empty(), "{:?}", r.warnings);
    assert_eq!(page_sizes(&r.bytes), vec![(30.0, 30.0)], "the quarter pie's own extent");
}

#[test]
fn effects_are_drawn_as_images() {
    let mut d = Document::new(1);
    let page = d.first_page();
    let a = add(&mut d, page, NodeKind::RoundedRectangle, (0.0, 0.0, 40.0, 40.0), vec![solid(1.0, 0.0, 0.0)]);
    let b = add(&mut d, page, NodeKind::Ellipse, (50.0, 0.0, 40.0, 40.0), vec![solid(0.0, 1.0, 0.0)]);
    let c = add(&mut d, page, NodeKind::RoundedRectangle, (20.0, 10.0, 50.0, 20.0), vec![]);
    d.get_mut(a).unwrap().effects = vec![Effect::new(EffectKind::DropShadow), Effect::new(EffectKind::LayerBlur)];
    d.get_mut(b).unwrap().effects = vec![Effect::new(EffectKind::DropShadow), Effect::new(EffectKind::InnerShadow)];
    d.get_mut(c).unwrap().effects = vec![Effect::new(EffectKind::BackgroundBlur)];
    let r = export_pdf(&d, &[]).unwrap();
    assert!(r.bytes.starts_with(b"%PDF"));
    if !r.warnings.is_empty() {
        // Without a graphics adapter they are left out and said so, once per kind.
        println!("SKIPPED: no GPU adapter; effect images not checked");
        assert_eq!(r.warnings.len(), 4, "{:?}", r.warnings);
        assert!(r.warnings.iter().any(|w| w.contains("Drop shadow") && w.contains("2 layers")), "{:?}", r.warnings);
        assert!(r.warnings.iter().all(|w| w.contains("could not be rendered")), "{:?}", r.warnings);
        return;
    }
    // Drop shadows (2), the layer blur standing for the red square, the inner shadow and the
    // background blur: five images, each with its alpha as a soft mask; the red square's own
    // vector fill is not drawn.
    let text = String::from_utf8_lossy(&r.bytes);
    assert_eq!(text.matches("/Subtype/Image").count(), 10);
    assert_eq!(text.matches("/SMask").count(), 5);
    let content: Vec<u8> = streams(&r.bytes).concat();
    assert!(find(&content, b"1 0 0 rg").is_none(), "the blurred square is an image, not a red vector fill");
    assert!(find(&content, b"0 1 0 rg").is_some(), "the ellipse is still a vector");
}

#[test]
fn effect_images_sit_where_the_canvas_draws_them() {
    let mut d = Document::new(1);
    let page = d.first_page();
    let a = add(&mut d, page, NodeKind::Ellipse, (100.0, 50.0, 40.0, 30.0), vec![solid(1.0, 0.0, 0.0)]);
    let shadow = Effect::DropShadow { color: BLACK, offset: kurbo::Vec2::new(10.0, 0.0), blur: 0.0, spread: 0.0, visible: true, show_behind: false };
    d.get_mut(a).unwrap().effects = vec![shadow];
    let r = export_pdf(&d, &[a]).unwrap();
    if !r.warnings.is_empty() {
        return println!("SKIPPED: no GPU adapter; effect images not checked");
    }
    // The page is the ellipse and its shadow: 50 × 30; the image covers all of it.
    assert_eq!(page_sizes(&r.bytes), vec![(50.0, 30.0)]);
    let content = String::from_utf8_lossy(&streams(&r.bytes).concat()).to_string();
    let at = content.find(" cm/x0 Do").expect("the image is drawn");
    let m: Vec<f64> = content[..at].split_whitespace().rev().take(6).map(|v| v.parse().unwrap()).collect();
    // a b c d e f = 50 0 0 30 0 0: the whole page.
    let want = [0.0, 0.0, 30.0, 0.0, 0.0, 50.0];
    assert!(m.iter().zip(want).all(|(a, b)| (a - b).abs() < 1e-6), "image matrix (reversed) {m:?}");
}
