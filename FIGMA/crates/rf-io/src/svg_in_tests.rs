//! SVG import of text, clip paths, masks, filters and image patterns.

use super::*;

fn nodes(imp: &SvgImport) -> Vec<&rf_model::Node> {
    let mut out = Vec::new();
    let mut stack = vec![imp.group];
    while let Some(id) = stack.pop() {
        let n = imp.doc.get(id).unwrap();
        stack.extend(n.children.iter().rev().copied());
        out.push(n);
    }
    out
}

fn named<'a>(imp: &'a SvgImport, name: &str) -> &'a rf_model::Node {
    nodes(imp).into_iter().find(|n| n.name == name).unwrap_or_else(|| panic!("no {name}"))
}

fn valid(imp: &SvgImport) {
    crate::document_to_string(&imp.doc).expect("a valid document");
}

#[test]
fn text_becomes_editable_text_layers() {
    let svg = r##"<svg xmlns="http://www.w3.org/2000/svg" xmlns:xlink="http://www.w3.org/1999/xlink" width="200" height="100">
      <style>.title { fill: #ff0000; }</style>
      <defs><text id="label" x="0" y="20" font-size="10">Reused</text></defs>
      <g transform="translate(50 10)">
        <text class="title" x="10" y="40" font-family="Inter, sans-serif" font-size="20" font-weight="bold">Hi <tspan fill="#0000ff" font-style="italic">there</tspan></text>
      </g>
      <text x="100" y="80" text-anchor="middle" font-size="16">Mid</text>
      <use xlink:href="#label" x="5"/>
    </svg>"##;
    let imp = import_svg(svg, "x").unwrap();
    valid(&imp);
    assert_eq!(imp.summary(), None);
    let texts: Vec<_> = nodes(&imp).into_iter().filter(|n| n.kind == NodeKind::Text).collect();
    assert_eq!(texts.len(), 3);
    let hi = named(&imp, "Hi there");
    let NodeProps::Text(p) = &hi.props else { panic!() };
    assert_eq!((p.family.as_str(), p.font_size, p.weight), ("Inter", 20.0, 700));
    // The class's fill (a style sheet) reaches the text through the parser.
    assert_eq!(hi.fills[0].solid_color(), Some(Color { r: 1.0, g: 0.0, b: 0.0, a: 1.0 }));
    assert_eq!(p.runs.len(), 1);
    assert_eq!((p.runs[0].start, p.runs[0].style.italic), (3, Some(true)));
    assert_eq!(p.runs[0].style.fill, Some(Color { r: 0.0, g: 0.0, b: 1.0, a: 1.0 }));
    // The first baseline sits near (60, 50) in the drawing.
    let b = rf_scene::world_bounds(&imp.doc, hi.id).unwrap();
    assert!((b.x0 - 60.0).abs() < 1e-6 && b.y0 < 50.0 && b.y0 > 25.0, "{b:?}");
    let mid = named(&imp, "Mid");
    let NodeProps::Text(p) = &mid.props else { panic!() };
    assert_eq!(p.align, TextAlign::Center);
    let b = rf_scene::world_bounds(&imp.doc, mid.id).unwrap();
    assert!((b.center().x - 100.0).abs() < 1.0, "{b:?}");
    assert_eq!(mid.fills[0].solid_color(), Some(Color { r: 0.0, g: 0.0, b: 0.0, a: 1.0 }));
    let reused = rf_scene::world_bounds(&imp.doc, named(&imp, "Reused").id).unwrap();
    assert!((reused.x0 - 5.0).abs() < 1e-6, "{reused:?}");
}

#[test]
fn clip_paths_and_masks_become_rf_masks() {
    let svg = r##"<svg xmlns="http://www.w3.org/2000/svg" width="100" height="100">
      <defs>
        <clipPath id="c"><circle cx="25" cy="25" r="20"/></clipPath>
        <mask id="m"><rect x="60" y="0" width="30" height="30" fill="white"/></mask>
      </defs>
      <g id="clipped" clip-path="url(#c)"><rect width="50" height="50" fill="red"/></g>
      <g id="masked" mask="url(#m)"><rect x="50" width="50" height="50" fill="blue"/></g>
      <g id="both" clip-path="url(#c)" mask="url(#m)"><rect width="100" height="100" fill="green"/></g>
    </svg>"##;
    let imp = import_svg(svg, "x").unwrap();
    valid(&imp);
    let kids = |n: &rf_model::Node| -> Vec<&rf_model::Node> { n.children.iter().map(|c| imp.doc.get(*c).unwrap()).collect() };
    let clipped = kids(named(&imp, "clipped"));
    assert_eq!(clipped.len(), 2);
    assert!(clipped[0].is_mask && clipped[0].kind == NodeKind::Vector && !clipped[1].is_mask);
    let b = rf_scene::world_bounds(&imp.doc, clipped[0].id).unwrap();
    assert!((b.x0 - 5.0).abs() < 1e-3 && (b.width() - 40.0).abs() < 1e-3, "{b:?}");
    let masked = kids(named(&imp, "masked"));
    assert!(masked[0].is_mask && masked[0].name == "Mask");
    let both = kids(named(&imp, "both"));
    assert!(both[0].is_mask && both[1].kind == NodeKind::Group);
    assert!(kids(both[1])[0].is_mask);
    assert_eq!(imp.unsupported.get("mask (used as its shapes' outline)"), Some(&2));
}

#[test]
fn drop_shadows_and_blurs_become_effects() {
    let svg = r##"<svg xmlns="http://www.w3.org/2000/svg" width="100" height="100">
      <filter id="s"><feDropShadow dx="2" dy="3" stdDeviation="4" flood-color="#000000" flood-opacity="0.5"/></filter>
      <filter id="b"><feGaussianBlur stdDeviation="3"/></filter>
      <filter id="x"><feTurbulence baseFrequency="0.1"/></filter>
      <g id="shadow" filter="url(#s)"><rect width="10" height="10"/></g>
      <g id="blur" filter="url(#b)"><rect x="20" width="10" height="10"/></g>
      <g id="other" filter="url(#x)"><rect x="40" width="10" height="10"/></g>
    </svg>"##;
    let imp = import_svg(svg, "x").unwrap();
    valid(&imp);
    match named(&imp, "shadow").effects[..] {
        [Effect::DropShadow { color, offset, blur, show_behind, .. }] => {
            assert_eq!((offset, blur, show_behind), (Vec2::new(2.0, 3.0), 8.0, true));
            assert!((color.a - 0.5).abs() < 1e-3);
        }
        ref e => panic!("{e:?}"),
    }
    assert!(matches!(named(&imp, "blur").effects[..], [Effect::LayerBlur { radius, .. }] if radius == 6.0));
    assert!(named(&imp, "other").effects.is_empty());
    assert_eq!(imp.unsupported.get("filter"), Some(&1));
}

#[test]
fn a_pattern_of_one_image_becomes_an_image_fill() {
    let png = crate::encode_png(2, 2, &[0, 255, 0, 255].repeat(4)).unwrap();
    let data = rf_model::base64_encode(&png);
    let svg = format!(
        r##"<svg xmlns="http://www.w3.org/2000/svg" width="100" height="100">
          <pattern id="p" patternContentUnits="objectBoundingBox" width="1" height="1"><image width="1" height="1" href="data:image/png;base64,{data}"/></pattern>
          <rect id="photo" width="40" height="30" fill="url(#p)"/>
        </svg>"##
    );
    let imp = import_svg(&svg, "x").unwrap();
    valid(&imp);
    let n = named(&imp, "photo");
    assert_eq!(n.fills[0].image().map(|i| i.mode), Some(ImageScaleMode::Fill));
    assert_eq!(imp.doc.images().len(), 1);
    assert_eq!(imp.summary(), None);
}
