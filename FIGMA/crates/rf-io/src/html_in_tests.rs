use super::*;
use kurbo::{Affine, Size};
use rf_model::{
    AutoLayout, Color, CrossAlign, Document, Effect, LayoutDirection, MainAlign, NewNode, NodeId, NodeKind, NodeProps, Paint, SizeMode,
    TextAutoResize, TextProps, Track,
};

fn no_files(_: &str) -> Option<Vec<u8>> {
    None
}

fn import(html: &str) -> (Document, HtmlImport) {
    import_with(html, false, &no_files)
}

fn import_with(html: &str, jsx: bool, files: &(dyn Fn(&str) -> Option<Vec<u8>> + Sync)) -> (Document, HtmlImport) {
    let mut doc = Document::new(1);
    let src = HtmlSource { name: "Page", width: 800.0, jsx, files };
    let r = import_html_into(&mut doc, html, &src).expect("imports");
    (doc, r)
}

/// The layer named `name` under `root` (depth first).
fn find(doc: &Document, root: NodeId, name: &str) -> NodeId {
    let mut stack = vec![root];
    while let Some(id) = stack.pop() {
        if doc.get(id).is_some_and(|n| n.name == name) {
            return id;
        }
        stack.extend(doc.children(id).iter().rev());
    }
    panic!("no layer {name:?} in\n{}", dump(doc, root));
}

/// Position of `id` in `root`'s coordinates.
fn at(doc: &Document, root: NodeId, id: NodeId) -> (f64, f64) {
    let r = rf_scene::world_transform(doc, root).unwrap().inverse();
    let p = (r * rf_scene::world_transform(doc, id).unwrap()) * kurbo::Point::ZERO;
    (p.x, p.y)
}

fn size(doc: &Document, id: NodeId) -> (f64, f64) {
    let s = doc.get(id).unwrap().size;
    (s.width, s.height)
}

fn text(doc: &Document, id: NodeId) -> &TextProps {
    match &doc.get(id).unwrap().props {
        NodeProps::Text(t) => t,
        p => panic!("not a text: {p:?}"),
    }
}

fn layout(doc: &Document, id: NodeId) -> &AutoLayout {
    doc.get(id).unwrap().layout.as_ref().expect("has auto layout")
}

fn near(a: f64, b: f64) -> bool {
    (a - b).abs() < 0.75
}

/// The tree under `id` as indented lines: name, kind, position, size, layout.
fn dump(doc: &Document, id: NodeId) -> String {
    let mut out = String::new();
    fn go(doc: &Document, id: NodeId, depth: usize, out: &mut String) {
        let n = doc.get(id).unwrap();
        let t = n.transform.translation();
        let lay = n.layout.as_ref().map(|l| format!(" {:?} gap {} pad {:?} {:?}/{:?}", l.direction, l.gap, l.padding, l.main_align, l.cross_align)).unwrap_or_default();
        let content = match &n.props {
            NodeProps::Text(p) => format!(" {:?} {:?}", p.content, p.auto_resize),
            _ => String::new(),
        };
        out.push_str(&format!(
            "{}{} {:?} at ({:.1}, {:.1}) {:.1}x{:.1} [{:?}/{:?}]{lay}{content}\n",
            "  ".repeat(depth),
            n.name,
            n.kind,
            t.x,
            t.y,
            n.size.width,
            n.size.height,
            n.item.size_h,
            n.item.size_v
        ));
        for c in &n.children {
            go(doc, *c, depth + 1, out);
        }
    }
    go(doc, id, 0, &mut out);
    out
}

const LANDING: &str = r##"<!DOCTYPE html>
<html><head><title>Landing</title>
<style>
  :root { --brand: #3355ff; --pad: 24px; }
  * { box-sizing: border-box; }
  body { margin: 0; font-family: Inter, sans-serif; color: #111; }
  .nav { display: flex; justify-content: space-between; align-items: center; padding: 16px var(--pad); background: #fff; border-bottom: 1px solid #e5e5e5; }
  .links { display: flex; gap: 20px; }
  .links a { color: #444; text-decoration: none; font-size: 14px; }
  .hero { padding: 64px var(--pad); text-align: center; background: linear-gradient(180deg, #eef, #fff); }
  .hero h1 { font-size: 48px; margin: 0 0 16px; line-height: 1.1; }
  .hero p { font-size: 18px; color: #555; margin: 0 auto; max-width: 560px; }
  .btn { display: inline-block; margin-top: 24px; padding: 12px 20px; border-radius: 8px; background: var(--brand); color: white; font-weight: 600; }
  .cards { display: grid; grid-template-columns: repeat(3, 1fr); gap: 16px; padding: 0 var(--pad) 48px; }
  .card { padding: 20px; border-radius: 12px; border: 1px solid #ddd; box-shadow: 0 2px 8px rgba(0,0,0,.08); }
  .card h3 { margin: 0 0 8px; font-size: 18px; }
  @media (max-width: 600px) { .cards { grid-template-columns: 1fr; } }
</style></head>
<body>
  <nav class="nav"><strong class="logo">Acme</strong><div class="links"><a href="#">Docs</a><a href="#">Pricing</a><a href="#">Blog</a></div></nav>
  <section class="hero">
    <h1>Design in code, <em>edit</em> in rf</h1>
    <p>Import a page and keep its <b>auto layout</b>.</p>
    <a class="btn" href="#">Get started</a>
  </section>
  <div class="cards">
    <div class="card"><h3>Fast</h3><p>Rust all the way down.</p></div>
    <div class="card"><h3>Open</h3><p>Free and open source.</p></div>
    <div class="card"><h3>Yours</h3><p>Files stay on your disk.</p></div>
  </div>
</body></html>"##;

#[test]
fn landing_page_debug_dump() {
    let (doc, r) = import(LANDING);
    eprintln!("{}", dump(&doc, r.frame));
    eprintln!("{:?}", r.unsupported);
}

// ---- round trips through rf's own code export ----

fn solid(r: f32, g: f32, b: f32) -> Paint {
    Paint::Solid(Color { r, g, b, a: 1.0 })
}

fn node(doc: &mut Document, parent: NodeId, kind: NodeKind, name: &str, w: f64, h: f64) -> NodeId {
    let i = doc.children(parent).len();
    doc.insert(parent, i, NewNode::new(kind, name, Size::new(w, h))).unwrap()
}

fn text_node(doc: &mut Document, parent: NodeId, name: &str, content: &str, size: f64, fill_width: bool) -> NodeId {
    let id = node(doc, parent, NodeKind::Text, name, 10.0, 10.0);
    let n = doc.get_mut(id).unwrap();
    let mut p = TextProps::new(content, size);
    p.auto_resize = if fill_width { TextAutoResize::Height } else { TextAutoResize::WidthAndHeight };
    n.props = NodeProps::Text(p);
    n.fills = vec![solid(0.1, 0.1, 0.1)];
    if fill_width {
        n.item.size_h = SizeMode::Fill;
    }
    id
}

fn frame_with(doc: &mut Document, parent: NodeId, name: &str, layout: AutoLayout, sizing: (SizeMode, SizeMode), w: f64, h: f64) -> NodeId {
    let id = node(doc, parent, NodeKind::Frame, name, w, h);
    let n = doc.get_mut(id).unwrap();
    n.layout = Some(layout);
    n.item.size_h = sizing.0;
    n.item.size_v = sizing.1;
    n.clips_content = false;
    id
}

/// A card: a title, a row with a badge and a label, a 2 × 2 grid of tiles and a divider.
fn card() -> (Document, NodeId) {
    let mut doc = Document::new(1);
    let page = doc.first_page();
    let card = frame_with(
        &mut doc,
        page,
        "Card",
        AutoLayout { direction: LayoutDirection::Vertical, gap: 12.0, padding: [24.0; 4], ..AutoLayout::default() },
        (SizeMode::Fixed, SizeMode::Hug),
        360.0,
        10.0,
    );
    {
        let n = doc.get_mut(card).unwrap();
        n.fills = vec![solid(1.0, 1.0, 1.0)];
        n.props = NodeProps::RoundedRect { radii: [16.0; 4] };
        n.effects = vec![Effect::DropShadow { color: Color { r: 0.0, g: 0.0, b: 0.0, a: 0.1 }, offset: kurbo::Vec2::new(0.0, 4.0), blur: 12.0, spread: 0.0, visible: true, show_behind: false }];
    }
    text_node(&mut doc, card, "Title", "Weekly report", 20.0, true);
    let row = frame_with(
        &mut doc,
        card,
        "Row",
        AutoLayout { direction: LayoutDirection::Horizontal, gap: 8.0, cross_align: CrossAlign::Center, ..AutoLayout::default() },
        (SizeMode::Fill, SizeMode::Hug),
        10.0,
        10.0,
    );
    let badge = frame_with(
        &mut doc,
        row,
        "Badge",
        AutoLayout { direction: LayoutDirection::Horizontal, padding: [8.0, 4.0, 8.0, 4.0], ..AutoLayout::default() },
        (SizeMode::Hug, SizeMode::Hug),
        10.0,
        10.0,
    );
    doc.get_mut(badge).unwrap().fills = vec![solid(0.9, 0.92, 1.0)];
    text_node(&mut doc, badge, "New", "New", 12.0, false);
    text_node(&mut doc, row, "Label", "Updated today", 14.0, false);
    let grid = frame_with(
        &mut doc,
        card,
        "Tiles",
        AutoLayout {
            direction: LayoutDirection::Grid,
            gap: 8.0,
            cross_gap: 8.0,
            columns: vec![Track::Fr(1.0), Track::Fr(1.0)],
            ..AutoLayout::default()
        },
        (SizeMode::Fill, SizeMode::Hug),
        10.0,
        10.0,
    );
    for (k, c) in [(0.9, 0.3, 0.3), (0.3, 0.8, 0.4), (0.3, 0.5, 0.9), (0.9, 0.8, 0.2)].into_iter().enumerate() {
        let t = node(&mut doc, grid, NodeKind::RoundedRectangle, &format!("Tile {k}"), 10.0, 40.0);
        let n = doc.get_mut(t).unwrap();
        n.fills = vec![solid(c.0, c.1, c.2)];
        n.item.size_h = SizeMode::Fill;
    }
    let line = node(&mut doc, card, NodeKind::RoundedRectangle, "Divider", 10.0, 1.0);
    {
        let n = doc.get_mut(line).unwrap();
        n.fills = vec![solid(0.85, 0.85, 0.85)];
        n.item.size_h = SizeMode::Fill;
    }
    let m: rf_editor::TextMeasure = std::sync::Arc::new(|p: &TextProps, w: Option<f64>| rf_render::measure_text(p, w.unwrap_or(f64::INFINITY)));
    rf_editor::lay_out_tree(&mut doc, Some(&m), card);
    (doc, card)
}

/// What a layer is, for comparing trees: a box (frame or rectangle), text, or other.
fn shape(doc: &Document, id: NodeId) -> &'static str {
    match doc.get(id).unwrap().kind {
        NodeKind::Frame | NodeKind::RoundedRectangle => "box",
        NodeKind::Text => "text",
        _ => "other",
    }
}

/// Asserts `b` (imported) matches `a` (original): the same tree of boxes and texts, sizes
/// and places within `tol`.
fn same_tree(da: &Document, a: NodeId, db: &Document, b: NodeId, root_a: NodeId, root_b: NodeId, tol: f64) {
    let (na, nb) = (da.get(a).unwrap(), db.get(b).unwrap());
    let ctx = || format!("{} vs {}\noriginal:\n{}imported:\n{}", na.name, nb.name, dump(da, root_a), dump(db, root_b));
    assert_eq!(shape(da, a), shape(db, b), "{}", ctx());
    let (sa, sb) = (na.size, nb.size);
    assert!((sa.width - sb.width).abs() <= tol && (sa.height - sb.height).abs() <= tol, "size {sa:?} vs {sb:?}: {}", ctx());
    let (pa, pb) = (at(da, root_a, a), at(db, root_b, b));
    assert!((pa.0 - pb.0).abs() <= tol && (pa.1 - pb.1).abs() <= tol, "place {pa:?} vs {pb:?}: {}", ctx());
    if let (NodeProps::Text(ta), NodeProps::Text(tb)) = (&na.props, &nb.props) {
        assert_eq!(ta.content, tb.content);
        assert_eq!(ta.font_size, tb.font_size);
        assert_eq!(ta.weight, tb.weight);
    }
    let kids = |d: &Document, id: NodeId| -> Vec<NodeId> { d.children(id).iter().copied().filter(|c| d.get(*c).is_some_and(|n| n.name != "Spacer")).collect() };
    let (ka, kb) = (kids(da, a), kids(db, b));
    assert_eq!(ka.len(), kb.len(), "children of {}", ctx());
    for (x, y) in ka.into_iter().zip(kb) {
        same_tree(da, x, db, y, root_a, root_b, tol);
    }
}

/// A resolver over an export's files.
fn export_files(e: &crate::CodeExport) -> impl Fn(&str) -> Option<Vec<u8>> + Sync + '_ {
    move |url: &str| {
        let url = url.trim_start_matches("./");
        if url == "styles.css" {
            return Some(e.css.clone().into_bytes());
        }
        e.assets.iter().find(|(p, _)| p == url).map(|(_, b)| b.clone())
    }
}

#[test]
fn html_export_round_trips() {
    let (doc, card) = card();
    let e = crate::export_code(&doc, card, crate::CssUnit::Px).unwrap();
    let files = export_files(&e);
    let (back, r) = import_with(&e.html, false, &files);
    assert_eq!(back.get(r.frame).unwrap().name, "Card", "{}", dump(&back, r.frame));
    same_tree(&doc, card, &back, r.frame, card, r.frame, 1.0);
    let n = back.get(r.frame).unwrap();
    assert_eq!(n.props, NodeProps::RoundedRect { radii: [16.0; 4] });
    assert_eq!(n.effects, doc.get(card).unwrap().effects);
    assert_eq!(n.fills, vec![solid(1.0, 1.0, 1.0)]);
    let l = layout(&back, r.frame);
    assert_eq!((l.direction, l.gap, l.padding), (LayoutDirection::Vertical, 12.0, [24.0; 4]));
    let tiles = find(&back, r.frame, "tiles");
    assert_eq!(layout(&back, tiles).columns, vec![Track::Fr(1.0), Track::Fr(1.0)]);
    assert!(r.unsupported.is_empty(), "{:?}", r.unsupported);
}

#[test]
fn react_export_round_trips() {
    let (doc, card) = card();
    let e = crate::export_react(&doc, card, crate::CssUnit::Px).unwrap();
    let files = export_files(&e);
    let (back, r) = import_with(&e.html, true, &files);
    same_tree(&doc, card, &back, r.frame, card, r.frame, 1.0);
    let n = back.get(r.frame).unwrap();
    assert_eq!(n.props, NodeProps::RoundedRect { radii: [16.0; 4] });
    assert_eq!(n.effects, doc.get(card).unwrap().effects);
    assert!(r.unsupported.is_empty(), "{:?}\n{}", r.unsupported, e.html);
}
