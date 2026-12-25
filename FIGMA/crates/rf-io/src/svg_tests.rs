//! SVG import and export: structure, safety limits and a render round trip.

use super::*;
use kurbo::{Affine, Size, Vec2};
use rf_model::{
    Color, Gradient, GradientStop, ImagePaint, ImageScaleMode, NewNode, NodeKind, Paint, PaintKind, Stroke, StrokeCap,
};
use rf_scene::Viewport;

const FIXTURE: &str = r##"<svg xmlns="http://www.w3.org/2000/svg" width="100" height="100" viewBox="0 0 100 100">
  <defs>
    <linearGradient id="lg" x1="0" y1="0" x2="1" y2="0">
      <stop offset="0" stop-color="#ff0000"/>
      <stop offset="1" stop-color="#0000ff"/>
    </linearGradient>
  </defs>
  <g id="outer" transform="translate(10 10)">
    <rect id="bar" x="0" y="0" width="80" height="20" fill="url(#lg)"/>
    <g id="inner" opacity="0.5" transform="scale(2)">
      <circle id="dot" cx="20" cy="25" r="10" fill="#00ff00" stroke="#000000" stroke-width="2" stroke-linecap="butt"/>
    </g>
  </g>
</svg>"##;

fn children(doc: &Document, id: NodeId) -> Vec<&Node> {
    doc.children(id).iter().map(|c| doc.get(*c).unwrap()).collect()
}

fn render(doc: &Document, n: u32) -> Option<Vec<u8>> {
    let mut scene = vello::Scene::new();
    rf_render::build_scene(doc, &Viewport { pan: Vec2::ZERO, zoom: 1.0 }, &mut scene);
    let bg = vello::peniko::Color::from_rgba8(255, 255, 255, 255);
    match rf_render::render_offscreen(rf_render::BackendChoice::Auto, &scene, n, n, bg) {
        Ok(p) => Some(p),
        Err(rf_render::RenderError::NoAdapter(_)) => {
            println!("SKIPPED: no GPU adapter");
            None
        }
        Err(e) => panic!("{e}"),
    }
}

fn px(p: &[u8], n: usize, x: usize, y: usize) -> [u8; 3] {
    let i = (y * n + x) * 4;
    [p[i], p[i + 1], p[i + 2]]
}

#[track_caller]
fn near(got: [u8; 3], want: [u8; 3], tol: u8) {
    assert!(got.iter().zip(want).all(|(a, b)| a.abs_diff(b) <= tol), "got {got:?}, want {want:?}");
}

#[test]
fn nested_groups_transforms_gradient_and_stroke_become_rf_nodes() {
    let imp = import_svg(FIXTURE, "fixture.svg").unwrap();
    assert_eq!(imp.summary(), None);
    let doc = &imp.doc;
    let top = doc.get(imp.group).unwrap();
    assert_eq!((top.kind, top.name.as_str()), (NodeKind::Group, "fixture.svg"));
    let outer = children(doc, imp.group);
    assert_eq!(outer.len(), 1);
    let outer = outer[0];
    assert_eq!((outer.kind, outer.name.as_str(), outer.transform), (NodeKind::Group, "outer", Affine::translate((10.0, 10.0))));
    let kids = children(doc, outer.id);
    assert_eq!(kids.iter().map(|n| n.name.as_str()).collect::<Vec<_>>(), ["bar", "inner"]);
    let bar = kids[0];
    assert_eq!((bar.kind, bar.size), (NodeKind::Vector, Size::new(80.0, 20.0)));
    let g = bar.fills[0].gradient().expect("gradient fill");
    assert_eq!(bar.fills[0].kind(), PaintKind::Linear);
    // objectBoundingBox units map to the node's unit box.
    assert!((g.start - kurbo::Point::new(0.0, 0.0)).hypot() < 1e-6 && (g.end - kurbo::Point::new(1.0, 0.0)).hypot() < 1e-6, "{g:?}");
    assert_eq!(g.stops[0].color, Color { r: 1.0, g: 0.0, b: 0.0, a: 1.0 });
    let inner = kids[1];
    assert_eq!((inner.opacity, inner.transform), (0.5, Affine::scale(2.0)));
    let dot = children(doc, inner.id)[0];
    assert_eq!(dot.name, "dot");
    assert_eq!(dot.transform, Affine::translate((10.0, 15.0)));
    assert_eq!(dot.fills, vec![Paint::Solid(Color { r: 0.0, g: 1.0, b: 0.0, a: 1.0 })]);
    assert_eq!((dot.strokes[0].width, dot.strokes[0].cap), (2.0, StrokeCap::Butt));
    // The import is a valid document.
    document_to_string(doc).unwrap();
    // Pixels: the gradient bar runs red to blue; the half-transparent dot is light green.
    let Some(p) = render(doc, 100) else { return };
    near(px(&p, 100, 12, 20), [250, 0, 5], 12);
    near(px(&p, 100, 88, 20), [5, 0, 250], 12);
    near(px(&p, 100, 50, 60), [128, 255, 128], 6); // dot centre (2·(20,25) + (10,10))
    near(px(&p, 100, 50, 95), [255, 255, 255], 2);
}

#[test]
fn malformed_oversized_and_empty_svgs_are_rejected() {
    for bad in ["", "<svg", "not xml at all", "<svg xmlns='http://www.w3.org/2000/svg'><rect", "<html></html>"] {
        assert!(import_svg(bad, "x").is_err(), "{bad:?}");
    }
    let empty = r#"<svg xmlns="http://www.w3.org/2000/svg" width="10" height="10"/>"#;
    assert!(import_svg(empty, "x").is_err(), "nothing to import");
    let big = format!("<svg xmlns=\"http://www.w3.org/2000/svg\"><!--{}--></svg>", "x".repeat(MAX_SVG_BYTES));
    assert!(import_svg(&big, "x").unwrap_err().to_string().contains("16 MB"));
    // Truncations of a valid file never panic.
    for n in (0..FIXTURE.len()).step_by(37) {
        let _ = import_svg(&FIXTURE[..n], "x");
    }
}

#[test]
fn too_many_elements_are_refused() {
    let rects: String = (0..MAX_SVG_NODES + 1).map(|i| format!(r#"<rect x="{}" width="1" height="1"/>"#, i % 100)).collect();
    let svg = format!(r#"<svg xmlns="http://www.w3.org/2000/svg" width="100" height="100">{rects}</svg>"#);
    assert!(import_svg(&svg, "x").unwrap_err().to_string().contains("50000"));
}

#[test]
fn deep_nesting_does_not_crash() {
    let depth = 5000;
    let svg = format!(
        r#"<svg xmlns="http://www.w3.org/2000/svg" width="10" height="10">{}<rect width="5" height="5"/>{}</svg>"#,
        "<g opacity=\"0.99\">".repeat(depth),
        "</g>".repeat(depth)
    );
    let _ = import_svg(&svg, "x");
}

#[test]
fn external_hrefs_are_ignored_and_unsupported_features_summarised() {
    let svg = r##"<svg xmlns="http://www.w3.org/2000/svg" xmlns:xlink="http://www.w3.org/1999/xlink" width="100" height="100">
      <defs>
        <clipPath id="c"><rect width="10" height="10"/></clipPath>
        <pattern id="p" width="4" height="4" patternUnits="userSpaceOnUse"><rect width="2" height="2"/></pattern>
        <filter id="f"><feGaussianBlur stdDeviation="2"/></filter>
      </defs>
      <image href="file:///etc/passwd" width="10" height="10"/>
      <image xlink:href="http://example.com/a.png" width="10" height="10"/>
      <image href="secret.png" width="10" height="10"/>
      <g clip-path="url(#c)"><rect width="50" height="50" fill="red"/></g>
      <rect width="20" height="20" fill="url(#p)"/>
      <g filter="url(#f)"><rect x="60" width="20" height="20" fill="blue"/></g>
      <text x="5" y="90">Hello</text>
    </svg>"##;
    let imp = import_svg(svg, "x").unwrap();
    let s = imp.summary().unwrap();
    // The clip path, blur and text are imported now; a pattern without one image is not.
    for want in ["external image (3)", "pattern fill (1)"] {
        assert!(s.contains(want), "{s}");
    }
    assert!(s.starts_with("imported with 4 unsupported features"), "{s}");
    assert!(imp.doc.images().is_empty(), "nothing was read from disk or network");
}

fn png(w: u32, h: u32, rgb: [u8; 3]) -> Vec<u8> {
    let rgba: Vec<u8> = (0..w * h).flat_map(|_| [rgb[0], rgb[1], rgb[2], 255]).collect();
    encode_png(w, h, &rgba).unwrap()
}

#[test]
fn embedded_data_uri_images_become_image_fills() {
    let data = rf_model::base64_encode(&png(4, 2, [0, 0, 255]));
    let svg = format!(
        r#"<svg xmlns="http://www.w3.org/2000/svg" width="100" height="100"><image x="10" y="10" width="40" height="20" href="data:image/png;base64,{data}"/></svg>"#
    );
    let imp = import_svg(&svg, "x").unwrap();
    assert_eq!(imp.doc.images().len(), 1);
    let mut found = None;
    let mut stack = vec![imp.group];
    while let Some(id) = stack.pop() {
        let n = imp.doc.get(id).unwrap();
        stack.extend(n.children.iter().copied());
        if n.fills.iter().any(|p| p.image().is_some()) {
            found = Some(id);
        }
    }
    let id = found.expect("an image-filled node");
    let b = rf_scene::world_bounds(&imp.doc, id).unwrap();
    assert!((b.x0 - 10.0).abs() < 1e-6 && (b.width() - 40.0).abs() < 1e-6 && (b.height() - 20.0).abs() < 1e-6, "{b:?}");
    // Garbage in a data URI is skipped, not fatal.
    let svg = r#"<svg xmlns="http://www.w3.org/2000/svg" width="10" height="10"><image width="5" height="5" href="data:image/png;base64,iVBORw0KGgoAAAA="/><rect width="1" height="1"/></svg>"#;
    assert!(import_svg(svg, "x").is_ok());
}

/// A drawing without text, for export.
fn drawing() -> Document {
    let mut d = Document::new(1);
    let root = d.first_page();
    let red = Color { r: 1.0, g: 0.0, b: 0.0, a: 1.0 };
    let blue = Color { r: 0.0, g: 0.0, b: 1.0, a: 1.0 };
    #[allow(clippy::too_many_arguments)]
    fn add(d: &mut Document, parent: NodeId, kind: NodeKind, x: f64, y: f64, w: f64, h: f64, fills: Vec<Paint>) -> NodeId {
        let mut n = NewNode::new(kind, "n", Size::new(w, h));
        n.transform = Affine::translate((x, y));
        n.fills = fills;
        let i = d.children(parent).len();
        d.insert(parent, i, n).unwrap()
    }
    add(&mut d, root, NodeKind::RoundedRectangle, 0.0, 0.0, 100.0, 100.0, vec![Paint::Solid(Color { r: 0.9, g: 0.9, b: 0.8, a: 1.0 })]);
    add(&mut d, root, NodeKind::RoundedRectangle, 5.0, 5.0, 40.0, 30.0, vec![Paint::LinearGradient(Gradient::linear_at(0.0, vec![GradientStop::new(0.0, red), GradientStop::new(1.0, blue)]))]);
    let e = add(&mut d, root, NodeKind::Ellipse, 55.0, 5.0, 40.0, 40.0, vec![Paint::RadialGradient(Gradient::new(PaintKind::Radial, vec![GradientStop::new(0.0, blue), GradientStop::new(1.0, red)]))]);
    d.get_mut(e).unwrap().strokes = vec![Stroke::new(Paint::Solid(Color { r: 0.0, g: 0.0, b: 0.0, a: 1.0 }), 3.0)];
    let g = add(&mut d, root, NodeKind::Group, 0.0, 0.0, 0.0, 0.0, vec![]);
    d.get_mut(g).unwrap().opacity = 0.5;
    let s = add(&mut d, g, NodeKind::Star, 10.0, 55.0, 40.0, 40.0, vec![Paint::Solid(Color { r: 0.0, g: 0.6, b: 0.0, a: 1.0 })]);
    d.get_mut(s).unwrap().transform = Affine::translate((30.0, 75.0)) * Affine::rotate(0.3) * Affine::translate((-20.0, -20.0));
    let m = add(&mut d, root, NodeKind::RoundedRectangle, 60.0, 60.0, 30.0, 30.0, vec![Paint::Solid(Color { r: 0.2, g: 0.8, b: 1.0, a: 1.0 }).with_style(0.8, true)]);
    d.get_mut(m).unwrap().blend_mode = rf_model::BlendMode::Multiply;
    d
}

#[test]
fn export_writes_shapes_groups_defs_opacity_and_blend() {
    let mut d = drawing();
    let mut t = NewNode::new(NodeKind::Text, "label", Size::new(50.0, 20.0));
    let mut props = rf_model::TextProps::new("A & <B>", 12.0);
    props.family = "Inter".into();
    props.weight = 700;
    t.props = NodeProps::Text(props);
    t.fills = vec![Paint::Solid(Color { r: 0.0, g: 0.0, b: 0.0, a: 1.0 })];
    d.insert(d.first_page(), d.children(d.first_page()).len(), t).unwrap();
    let png = png(2, 2, [9, 9, 9]);
    let img = d.add_image(image_blob_from_bytes(&png).unwrap()).unwrap();
    let mut r = NewNode::new(NodeKind::RoundedRectangle, "photo", Size::new(10.0, 10.0));
    r.fills = vec![Paint::Image(ImagePaint::new(img, ImageScaleMode::Fit))];
    d.insert(d.first_page(), d.children(d.first_page()).len(), r).unwrap();
    let svg = export_svg(&d, &[], 1.0).unwrap();
    for want in [
        r#"viewBox="0 0 100 100""#,
        "<rect width=\"100\" height=\"100\" fill=\"#e6e6cc\"/>",
        "<linearGradient id=",
        "<radialGradient id=",
        "<ellipse cx=\"20\" cy=\"20\" rx=\"20\" ry=\"20\"",
        "stroke=\"#000000\" stroke-width=\"3\"",
        r#"opacity="0.5""#,
        "<path d=\"M",
        "style=\"mix-blend-mode:multiply\"",
        "fill-opacity=\"0.8\"",
        "font-family=\"Inter, sans-serif\" font-size=\"12\" font-weight=\"700\"",
        "A &amp; &lt;B&gt;",
        "Fonts are not embedded",
        "href=\"data:image/png;base64,",
        "clip-path=\"url(#clip",
    ] {
        assert!(svg.contains(want), "missing {want}\n{svg}");
    }
    assert!(roxmltree::Document::parse(&svg).is_ok(), "well-formed XML");
    // Only the given nodes; scale sets the size attributes.
    let first = d.children(d.first_page())[1];
    let one = export_svg(&d, &[first], 2.0).unwrap();
    assert!(one.contains(r#"width="80" height="60" viewBox="5 5 40 30""#), "{one}");
    assert!(!one.contains("<ellipse"));
    assert!(export_svg(&Document::new(1), &[], 1.0).is_err());
}

#[test]
fn ellipse_arcs_export_as_paths() {
    let mut d = Document::new(1);
    let mut n = NewNode::new(NodeKind::Ellipse, "donut", Size::new(40.0, 40.0));
    n.props = rf_model::ellipse_props(0.0, 360.0, 0.5);
    n.fills = vec![Paint::Solid(Color { r: 1.0, g: 0.0, b: 0.0, a: 1.0 })];
    let id = d.insert(d.first_page(), 0, n).unwrap();
    let svg = export_svg(&d, &[id], 1.0).unwrap();
    assert!(!svg.contains("<ellipse") && svg.contains("<path d=\"M"), "{svg}");
    // The hole survives the round trip: the middle stays empty, the ring filled.
    let back = import_svg(&svg, "x").unwrap().doc;
    for doc in [&d, &back] {
        let Some(p) = render(doc, 40) else { return };
        assert_eq!(px(&p, 40, 20, 20), [255, 255, 255], "the hole");
        assert_eq!(px(&p, 40, 35, 20), [255, 0, 0], "the ring");
    }
}

#[test]
fn export_then_import_renders_the_same() {
    let d = drawing();
    let svg = export_svg(&d, &[], 1.0).unwrap();
    let imp = import_svg(&svg, "round trip").unwrap();
    assert_eq!(imp.summary(), None, "{svg}");
    let Some(a) = render(&d, 100) else { return };
    let Some(b) = render(&imp.doc, 100) else { return };
    let mut worst = 0u8;
    let mut off = 0;
    for (pa, pb) in a.chunks(4).zip(b.chunks(4)) {
        let diff = pa.iter().zip(pb).map(|(x, y)| x.abs_diff(*y)).max().unwrap();
        worst = worst.max(diff);
        off += usize::from(diff > 24);
    }
    // Anti-aliased edges may differ slightly; interiors must match.
    assert!(off < 100, "{off} pixels differ by more than 24 (worst {worst})");
}

#[test]
fn effects_export_as_filters_where_svg_can_say_the_same() {
    use rf_model::{Effect, EffectKind};
    let mut doc = Document::new(1);
    let page = doc.first_page();
    let mut n = NewNode::new(NodeKind::Ellipse, "e", Size::new(20.0, 20.0));
    n.transform = Affine::translate((10.0, 10.0));
    n.fills = vec![Paint::Solid(Color { r: 0.0, g: 0.0, b: 1.0, a: 1.0 })];
    let id = doc.insert(page, 0, n).unwrap();
    let shadow = Effect::DropShadow {
        color: Color { r: 1.0, g: 0.0, b: 0.0, a: 0.5 },
        offset: Vec2::new(0.0, 30.0),
        blur: 4.0,
        spread: 0.0,
        visible: true,
        show_behind: false,
    };
    doc.get_mut(id).unwrap().effects =
        vec![shadow, Effect::new(EffectKind::InnerShadow), Effect::LayerBlur { radius: 2.0, visible: true }, Effect::new(EffectKind::BackgroundBlur)];
    let svg = export_svg(&doc, &[], 1.0).unwrap();
    assert!(svg.contains(r#"filter="url(#fx1)""#), "{svg}");
    for part in [r#"<filter id="fx1" filterUnits="userSpaceOnUse""#, r#"stdDeviation="2""#, r#"dy="30""#, "flood-color=\"#ff0000\" flood-opacity=\"0.5\"", r#"operator="out""#, r#"stdDeviation="1" result="lb""#] {
        assert!(svg.contains(part), "missing {part}: {svg}");
    }
    // The view box grows to hold the shadow (30 down, plus 3 sigma = 6 of blur) and the
    // layer blur (3 around).
    assert!(svg.contains(r#"viewBox="4 7 32 59""#), "{svg}");
    // A spread has no clean SVG equivalent: that shadow is left out, and with nothing else, so is the filter.
    let Effect::DropShadow { color, offset, blur, show_behind, visible, .. } = shadow else { unreachable!() };
    doc.get_mut(id).unwrap().effects = vec![Effect::DropShadow { color, offset, blur, spread: 3.0, visible, show_behind }];
    let svg = export_svg(&doc, &[], 1.0).unwrap();
    assert!(!svg.contains("<filter"), "{svg}");
    doc.get_mut(id).unwrap().effects = vec![shadow.with_visible(false)];
    assert!(!export_svg(&doc, &[], 1.0).unwrap().contains("filter"));
}

#[test]
fn a_section_exports_like_a_frame_without_clipping() {
    let mut d = Document::new(1);
    let mut s = NewNode::new(NodeKind::Section, "Flow", Size::new(100.0, 100.0));
    s.fills = vec![Paint::Solid(Color { r: 0.9, g: 0.9, b: 0.9, a: 1.0 })];
    let s = d.insert(d.first_page(), 0, s).unwrap();
    let mut r = NewNode::new(NodeKind::RoundedRectangle, "child", Size::new(80.0, 80.0));
    r.transform = Affine::translate((60.0, 60.0));
    r.fills = vec![Paint::Solid(Color { r: 1.0, g: 0.0, b: 0.0, a: 1.0 })];
    d.insert(s, 0, r).unwrap();
    let svg = export_svg(&d, &[], 1.0).unwrap();
    assert!(svg.contains("fill=\"#e6e6e6\"") && svg.contains("fill=\"#ff0000\""), "{svg}");
    assert!(!svg.contains("clip-path") && !svg.contains("<clipPath"), "{svg}");
    assert!(svg.contains("viewBox=\"0 0 100 100\""), "the section's own bounds, like a frame: {svg}");
}
