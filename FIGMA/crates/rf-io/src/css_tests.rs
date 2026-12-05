use super::*;
use kurbo::Size;
use rf_model::{
    AutoLayout, CollectionId, GradientStop, LayoutItem, Mode, ModeId, NewNode, PaintKind, Stroke,
    Style, StyleValue, VarKind, Variable, VariableCollection,
};

fn rgb(r: f32, g: f32, b: f32) -> Color {
    Color { r, g, b, a: 1.0 }
}

/// A page with a 400×300 frame at (100, 50).
fn doc_with_frame() -> (Document, NodeId) {
    let mut doc = Document::new(1);
    let page = doc.first_page();
    let mut f = NewNode::new(NodeKind::Frame, "Card", Size::new(400.0, 300.0));
    f.transform = Affine::translate((100.0, 50.0));
    let f = doc.insert(page, 0, f).unwrap();
    (doc, f)
}

fn add(
    doc: &mut Document,
    parent: NodeId,
    kind: NodeKind,
    x: f64,
    y: f64,
    w: f64,
    h: f64,
) -> NodeId {
    let mut n = NewNode::new(kind, "Layer", Size::new(w, h));
    n.transform = Affine::translate((x, y));
    let i = doc.children(parent).len();
    doc.insert(parent, i, n).unwrap()
}

#[test]
fn colour_formats() {
    let c = Color {
        r: 1.0,
        g: 0.5,
        b: 0.0,
        a: 1.0,
    };
    assert_eq!(format_color(c, ColorFormat::Hex), "#FF8000");
    assert_eq!(format_color(c, ColorFormat::Rgb), "rgb(255, 128, 0)");
    assert_eq!(format_color(c, ColorFormat::Hsl), "hsl(30, 100%, 50%)");
    let t = Color { a: 0.5, ..c };
    assert_eq!(format_color(t, ColorFormat::Hex), "#FF800080");
    assert_eq!(css_color(t), "rgba(255, 128, 0, 0.5)");
    assert_eq!(
        format_color(rgb(0.5, 0.5, 0.5), ColorFormat::Hsl),
        "hsl(0, 0%, 50%)"
    );
    assert_eq!(css_ident("Brand / Primary 2"), "brand-primary-2");
    assert_eq!(css_ident("3 columns"), "n3-columns");
}

#[test]
fn auto_layout_frame_is_a_flexbox_with_its_gap_and_padding() {
    let (mut doc, f) = doc_with_frame();
    let n = doc.get_mut(f).unwrap();
    n.layout = Some(AutoLayout {
        gap: 12.0,
        padding: [16.0, 8.0, 16.0, 8.0],
        cross_align: CrossAlign::Center,
        ..Default::default()
    });
    let kid = add(
        &mut doc,
        f,
        NodeKind::RoundedRectangle,
        16.0,
        8.0,
        50.0,
        20.0,
    );
    let fill = add(
        &mut doc,
        f,
        NodeKind::RoundedRectangle,
        78.0,
        8.0,
        50.0,
        20.0,
    );
    doc.get_mut(fill).unwrap().item = LayoutItem {
        size_h: SizeMode::Fill,
        ..Default::default()
    };
    let css = node_css(&doc, f, CssUnit::Px);
    assert_eq!(css.get("display"), Some("flex"));
    assert_eq!(css.get("flex-direction"), Some("row"));
    assert_eq!(css.get("gap"), Some("12px"));
    assert_eq!(css.get("padding"), Some("8px 16px 8px 16px"));
    assert_eq!(css.get("align-items"), Some("center"));
    assert_eq!(
        css.get("position"),
        None,
        "a top-level frame is not positioned"
    );
    let k = node_css(&doc, kid, CssUnit::Px);
    assert_eq!(
        (k.get("position"), k.get("width"), k.get("flex-shrink")),
        (None, Some("50px"), Some("0")),
        "in the flow: sized, not placed"
    );
    let k = node_css(&doc, fill, CssUnit::Px);
    assert_eq!(
        (k.get("flex"), k.get("width")),
        (Some("1 1 0"), None),
        "fill shares the free space"
    );
    doc.get_mut(kid).unwrap().item.absolute = true;
    let k = node_css(&doc, kid, CssUnit::Px);
    assert_eq!(
        (k.get("position"), k.get("left"), k.get("top")),
        (Some("absolute"), Some("16px"), Some("8px"))
    );
}

#[test]
fn wrapping_columns_baseline_and_grids_map_to_css() {
    use rf_model::{GridCell, LayoutDirection, Track};
    let (mut doc, f) = doc_with_frame();
    doc.get_mut(f).unwrap().layout = Some(AutoLayout {
        direction: LayoutDirection::Vertical,
        wrap: true,
        gap: 4.0,
        cross_gap: 6.0,
        main_align: MainAlign::SpaceBetween,
        ..Default::default()
    });
    let css = node_css(&doc, f, CssUnit::Px);
    assert_eq!(
        (css.get("flex-direction"), css.get("flex-wrap"), css.get("column-gap"), css.get("row-gap")),
        (Some("column"), Some("wrap"), Some("6px"), None),
        "the gap is spaced out; columns are 6 apart"
    );
    assert_eq!(css.get("justify-content"), Some("space-between"));
    doc.get_mut(f).unwrap().layout = Some(AutoLayout { cross_align: CrossAlign::Baseline, ..Default::default() });
    assert_eq!(node_css(&doc, f, CssUnit::Px).get("align-items"), Some("baseline"));
    doc.get_mut(f).unwrap().layout = Some(AutoLayout {
        direction: LayoutDirection::Grid,
        gap: 8.0,
        cross_gap: 2.0,
        columns: vec![Track::Fixed(100.0), Track::Hug, Track::Fr(2.0)],
        main_align: MainAlign::Center,
        ..Default::default()
    });
    let kid = add(&mut doc, f, NodeKind::RoundedRectangle, 0.0, 0.0, 50.0, 20.0);
    doc.get_mut(kid).unwrap().item = LayoutItem {
        size_h: SizeMode::Fill,
        cell: Some(GridCell { column: 1, row: 0, column_span: 2, row_span: 1 }),
        ..Default::default()
    };
    let css = node_css(&doc, f, CssUnit::Px);
    assert_eq!(css.get("display"), Some("grid"));
    assert_eq!(css.get("grid-template-columns"), Some("100px max-content 2fr"));
    assert_eq!(css.get("grid-template-rows"), None, "rows added as needed");
    assert_eq!((css.get("column-gap"), css.get("row-gap")), (Some("8px"), Some("2px")));
    assert_eq!((css.get("justify-items"), css.get("align-items")), (Some("center"), Some("start")));
    let k = node_css(&doc, kid, CssUnit::Px);
    assert_eq!((k.get("grid-column"), k.get("grid-row")), (Some("2 / span 2"), Some("1 / span 1")));
    assert_eq!((k.get("justify-self"), k.get("width"), k.get("flex-shrink")), (Some("stretch"), None, None));
}

#[test]
fn bound_fill_and_paint_style_become_custom_properties() {
    let (mut doc, f) = doc_with_frame();
    let r = add(
        &mut doc,
        f,
        NodeKind::RoundedRectangle,
        10.0,
        10.0,
        40.0,
        40.0,
    );
    let ids: Vec<NodeId> = (0..4).map(|_| doc.alloc_id()).collect();
    let (mode, var) = (ModeId(ids[1]), VariableId(ids[2]));
    let brand = rgb(0.0, 0.4, 1.0);
    doc.data_mut().variables.push(VariableCollection {
        id: CollectionId(ids[0]),
        name: "Colours".into(),
        modes: vec![Mode {
            id: mode,
            name: "Light".into(),
        }],
        variables: vec![Variable {
            id: var,
            name: "Brand / Primary".into(),
            kind: VarKind::Color,
            values: [(mode, VarValue::Color(brand))].into(),
            aliases: Default::default(),
            scopes: Vec::new(),
        }],
    });
    let n = doc.get_mut(r).unwrap();
    n.fills = vec![Paint::Solid(brand)];
    n.bindings.insert(BindField::Fill(0), var);
    let css = node_css(&doc, r, CssUnit::Px);
    assert_eq!(css.get("background"), Some("var(--brand-primary, #0066FF)"));
    assert_eq!(
        css.vars.get("brand-primary").map(String::as_str),
        Some("#0066FF")
    );
    assert!(
        css.text(".layer")
            .starts_with(":root {\n  --brand-primary: #0066FF;\n}"),
        "{}",
        css.text(".layer")
    );
    // A paint style on the fills.
    let sid = StyleId(ids[3]);
    doc.data_mut().styles.insert(
        sid,
        Style {
            id: sid,
            name: "Surface".into(),
            value: StyleValue::Paint(vec![Paint::Solid(rgb(1.0, 1.0, 1.0))]),
            bindings: Default::default(),
        },
    );
    let n = doc.get_mut(r).unwrap();
    n.bindings.clear();
    n.fills = vec![Paint::Solid(rgb(1.0, 1.0, 1.0))];
    n.style_refs.fill = Some(sid);
    let css = node_css(&doc, r, CssUnit::Px);
    assert_eq!(css.get("background"), Some("var(--surface, #FFFFFF)"));
}

#[test]
fn several_fills_layer_top_first_and_gradients_follow_their_handles() {
    let (mut doc, f) = doc_with_frame();
    let r = add(
        &mut doc,
        f,
        NodeKind::RoundedRectangle,
        0.0,
        0.0,
        200.0,
        100.0,
    );
    let stops = vec![
        GradientStop::new(0.0, rgb(1.0, 0.0, 0.0)),
        GradientStop::new(1.0, rgb(0.0, 0.0, 1.0)),
    ];
    let lin = Paint::from_gradient(
        PaintKind::Linear,
        Gradient::new(PaintKind::Linear, stops.clone()),
    );
    doc.get_mut(r).unwrap().fills = vec![
        Paint::Solid(rgb(1.0, 1.0, 1.0)),
        lin,
        Paint::Solid(Color {
            r: 0.0,
            g: 0.0,
            b: 0.0,
            a: 0.5,
        })
        .with_style(0.5, true),
    ];
    let css = node_css(&doc, r, CssUnit::Px);
    assert_eq!(
        css.get("background"),
        Some("linear-gradient(rgba(0, 0, 0, 0.25), rgba(0, 0, 0, 0.25)), linear-gradient(90deg, #FF0000 0%, #0000FF 100%), #FFFFFF")
    );
    let radial = Paint::from_gradient(
        PaintKind::Radial,
        Gradient::new(PaintKind::Radial, stops.clone()),
    );
    let conic = Paint::from_gradient(PaintKind::Angular, Gradient::new(PaintKind::Angular, stops));
    doc.get_mut(r).unwrap().fills = vec![radial, conic];
    let bg = node_css(&doc, r, CssUnit::Px)
        .get("background")
        .unwrap()
        .to_string();
    assert!(
        bg.starts_with("conic-gradient(from 90deg at 100px 50px, "),
        "{bg}"
    );
    assert!(
        bg.contains("radial-gradient(ellipse 100px 50px at 100px 50px, #FF0000 0%, #0000FF 100%)"),
        "{bg}"
    );
}

#[test]
fn position_rotation_radii_strokes_effects_and_rem() {
    let (mut doc, f) = doc_with_frame();
    let r = add(
        &mut doc,
        f,
        NodeKind::RoundedRectangle,
        32.0,
        16.0,
        64.0,
        32.0,
    );
    let n = doc.get_mut(r).unwrap();
    n.props = NodeProps::RoundedRect {
        radii: [8.0, 8.0, 0.0, 0.0],
    };
    n.strokes = vec![Stroke {
        align: StrokeAlign::Inside,
        ..Stroke::new(Paint::Solid(rgb(0.0, 0.0, 0.0)), 2.0)
    }];
    n.effects = vec![
        Effect::new(rf_model::EffectKind::DropShadow),
        Effect::LayerBlur {
            radius: 8.0,
            visible: true,
        },
    ];
    n.opacity = 0.5;
    n.blend_mode = BlendMode::ColorDodge;
    let css = node_css(&doc, r, CssUnit::Px);
    assert_eq!(
        (css.get("position"), css.get("left"), css.get("top")),
        (Some("absolute"), Some("32px"), Some("16px"))
    );
    assert_eq!(css.get("border-radius"), Some("8px 8px 0 0"));
    assert_eq!(css.get("border"), Some("2px solid #000000"));
    assert_eq!(
        css.get("box-shadow"),
        Some("0 4px 4px 0 rgba(0, 0, 0, 0.25)")
    );
    assert_eq!(css.get("filter"), Some("blur(4px)"));
    assert_eq!(
        (css.get("opacity"), css.get("mix-blend-mode")),
        (Some("0.5"), Some("color-dodge"))
    );
    let rem = node_css(&doc, r, CssUnit::Rem(16.0));
    assert_eq!(
        (rem.get("left"), rem.get("width")),
        (Some("2rem"), Some("4rem"))
    );
    // Centre stroke: an outline pulled in by half its width. Rotation about the centre.
    let n = doc.get_mut(r).unwrap();
    n.strokes[0].align = StrokeAlign::Center;
    n.transform = Affine::translate((64.0, 32.0))
        * Affine::rotate(30f64.to_radians())
        * Affine::translate((-32.0, -16.0));
    let css = node_css(&doc, r, CssUnit::Px);
    assert_eq!(
        (css.get("outline"), css.get("outline-offset")),
        (Some("2px solid #000000"), Some("-1px"))
    );
    assert_eq!(
        (css.get("left"), css.get("top"), css.get("transform")),
        (Some("32px"), Some("16px"), Some("rotate(30deg)"))
    );
}

#[test]
fn text_typography_and_what_is_left_out() {
    let (mut doc, f) = doc_with_frame();
    let t = add(&mut doc, f, NodeKind::Text, 10.0, 10.0, 100.0, 20.0);
    let n = doc.get_mut(t).unwrap();
    let mut p = rf_model::TextProps::new("Hello", 18.0);
    p.family = "Roboto".into();
    p.weight = 700;
    p.italic = true;
    p.line_height = LineHeight::Percent(150.0);
    p.letter_spacing = 0.5;
    p.align = TextAlign::Center;
    p.underline = true;
    p.case = TextCase::Upper;
    p.paragraph_spacing = 4.0;
    n.props = NodeProps::Text(p);
    n.fills = vec![Paint::Solid(rgb(0.2, 0.2, 0.2))];
    let css = node_css(&doc, t, CssUnit::Px);
    for (prop, want) in [
        ("color", "#333333"),
        ("font-family", "\"Roboto\", sans-serif"),
        ("font-weight", "700"),
        ("font-style", "italic"),
        ("font-size", "18px"),
        ("line-height", "150%"),
        ("letter-spacing", "0.5px"),
        ("text-align", "center"),
        ("text-decoration", "underline"),
        ("text-transform", "uppercase"),
        ("white-space", "pre"),
    ] {
        assert_eq!(css.get(prop), Some(want), "{prop}");
    }
    assert_eq!(css.get("width"), None, "auto-width text sizes itself");
    assert!(
        css.notes.iter().any(|n| n.contains("paragraph spacing")),
        "{:?}",
        css.notes
    );
    // A vector: no background, a note.
    let v = add(&mut doc, f, NodeKind::Star, 0.0, 0.0, 10.0, 10.0);
    doc.get_mut(v).unwrap().fills = vec![Paint::Solid(rgb(1.0, 0.0, 0.0))];
    let css = node_css(&doc, v, CssUnit::Px);
    assert_eq!(css.get("background"), None);
    assert!(css.notes.iter().any(|n| n.contains("SVG")));
}
