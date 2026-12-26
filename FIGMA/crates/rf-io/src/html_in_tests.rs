use super::*;
use kurbo::Size;
use rf_model::{
    AutoLayout, Color, Constraint, CrossAlign, Document, Effect, LayoutDirection, MainAlign, NewNode, NodeId, NodeKind, NodeProps, Paint,
    SizeMode, TextAlign, TextAutoResize, TextCase, TextProps, Track,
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
fn a_landing_page_imports_as_auto_layout() {
    let (doc, r) = import(LANDING);
    let root = r.frame;
    let ctx = dump(&doc, root);
    assert!(r.unsupported.is_empty(), "{:?}", r.unsupported);
    let page = doc.get(root).unwrap();
    assert_eq!((page.name.as_str(), page.size.width), ("Landing", 800.0), "{ctx}");
    assert_eq!((page.item.size_h, page.item.size_v), (SizeMode::Fixed, SizeMode::Hug));
    assert_eq!(layout(&doc, root).direction, LayoutDirection::Vertical);
    assert_eq!(page.children.len(), 3, "{ctx}");

    // Flexbox: a row, space between, centred, padding from a custom property.
    let nav = find(&doc, root, "nav");
    let l = layout(&doc, nav);
    assert_eq!((l.direction, l.main_align, l.cross_align), (LayoutDirection::Horizontal, MainAlign::SpaceBetween, CrossAlign::Center));
    assert_eq!(l.padding, [24.0, 16.0, 24.0, 17.0], "the bottom border is inside: {ctx}");
    let n = doc.get(nav).unwrap();
    assert_eq!(n.item.size_h, SizeMode::Fill);
    let stroke = &n.strokes[0];
    assert_eq!(stroke.width, 1.0);
    let sides = stroke.sides.expect("only the bottom border");
    assert_eq!((sides.top, sides.right, sides.bottom, sides.left), (0.0, 0.0, 1.0, 0.0));
    let links = find(&doc, root, "links");
    assert_eq!(layout(&doc, links).gap, 20.0);
    let texts: Vec<_> = doc.children(links).iter().map(|c| text(&doc, *c).content.clone()).collect();
    assert_eq!(texts, ["Docs", "Pricing", "Blog"]);
    for c in doc.children(links) {
        assert_eq!(text(&doc, *c).auto_resize, TextAutoResize::WidthAndHeight);
        assert_eq!(text(&doc, *c).font_size, 14.0);
        assert_eq!(text(&doc, *c).family, "Inter");
    }

    // Block flow: a centred column with margins as spacers, mixed text styles.
    let hero = find(&doc, root, "hero");
    let l = layout(&doc, hero);
    assert_eq!((l.direction, l.cross_align, l.padding), (LayoutDirection::Vertical, CrossAlign::Center, [24.0, 64.0, 24.0, 64.0]));
    assert!(matches!(doc.get(hero).unwrap().fills.as_slice(), [Paint::LinearGradient(_)]), "{:?}", doc.get(hero).unwrap().fills);
    let h1 = find(&doc, root, "Design in code, edit in rf");
    let t = text(&doc, h1);
    assert_eq!((t.font_size, t.weight, t.align), (48.0, 700, TextAlign::Center));
    assert!(t.runs.iter().any(|run| run.style.italic == Some(true) && &t.content[run.start..run.end] == "edit"), "{:?}", t.runs);
    let lead = find(&doc, root, "Import a page and keep its auto layout.");
    let t = text(&doc, lead);
    assert!(t.runs.iter().any(|run| run.style.weight == Some(700) && &t.content[run.start..run.end] == "auto layout"), "{:?}", t.runs);
    assert_eq!(doc.get(lead).unwrap().item.max_w, Some(560.0));
    assert!(near(size(&doc, lead).0, 560.0) && near(at(&doc, root, lead).0, 120.0), "{ctx}");
    let spacers: Vec<f64> = doc.children(hero).iter().filter(|c| doc.get(**c).unwrap().name == "Spacer").map(|c| size(&doc, *c).1).collect();
    assert_eq!(spacers, [16.0, 24.0], "{ctx}");

    // An inline block: a hugging button whose label hugs its words.
    let btn = find(&doc, root, "btn");
    let n = doc.get(btn).unwrap();
    assert_eq!((n.item.size_h, n.item.size_v), (SizeMode::Hug, SizeMode::Hug));
    assert_eq!(n.props, NodeProps::RoundedRect { radii: [8.0; 4] });
    assert_eq!(n.fills, vec![Paint::Solid(Color { r: 0x33 as f32 / 255.0, g: 0x55 as f32 / 255.0, b: 1.0, a: 1.0 })]);
    assert_eq!(layout(&doc, btn).padding, [20.0, 12.0, 20.0, 12.0]);
    let label = doc.children(btn)[0];
    assert_eq!((text(&doc, label).auto_resize, text(&doc, label).weight), (TextAutoResize::WidthAndHeight, 600), "{ctx}");
    assert!(near(size(&doc, btn).0, size(&doc, label).0 + 40.0));
    assert!(near(at(&doc, root, btn).0 + size(&doc, btn).0 / 2.0, 400.0), "centred: {ctx}");

    // Grid: three equal columns (the narrow-screen @media rule does not apply at 800 px).
    let cards = find(&doc, root, "cards");
    let l = layout(&doc, cards);
    assert_eq!((l.direction, l.gap, l.cross_gap), (LayoutDirection::Grid, 16.0, 16.0));
    assert_eq!(l.columns, vec![Track::Fr(1.0); 3]);
    let card = doc.children(cards)[1];
    let n = doc.get(card).unwrap();
    assert_eq!((n.item.size_h, n.item.size_v), (SizeMode::Fill, SizeMode::Fill));
    assert!(near(size(&doc, card).0, 240.0) && near(at(&doc, root, card).0, 280.0), "{ctx}");
    assert_eq!(n.props, NodeProps::RoundedRect { radii: [12.0; 4] });
    match n.effects.as_slice() {
        [Effect::DropShadow { offset, blur, spread, color, .. }] => {
            assert_eq!((offset.x, offset.y, *blur, *spread), (0.0, 2.0, 8.0, 0.0));
            assert!((color.a - 0.08).abs() < 1e-6);
        }
        e => panic!("one drop shadow: {e:?}"),
    }
    // Paragraph margins stay inside a padded card: 16 between, 16 after the last.
    let l = layout(&doc, card);
    assert_eq!((l.gap, l.padding), (16.0, [21.0, 21.0, 21.0, 37.0]), "{ctx}");
}

#[test]
fn media_queries_follow_the_viewport() {
    let mut doc = Document::new(1);
    let src = HtmlSource { name: "Page", width: 500.0, jsx: false, files: &no_files };
    let r = import_html_into(&mut doc, LANDING, &src).unwrap();
    let cards = find(&doc, r.frame, "cards");
    assert_eq!(layout(&doc, cards).columns, vec![Track::Fr(1.0)]);
    assert_eq!(doc.get(r.frame).unwrap().size.width, 500.0);
    for width in [50.0, 20000.0, f64::NAN] {
        let src = HtmlSource { name: "Page", width, jsx: false, files: &no_files };
        assert!(import_html_into(&mut doc, LANDING, &src).is_err(), "{width}");
    }
}

#[test]
fn flex_rows_wrap_align_and_grow() {
    let (doc, r) = import(
        r#"<div id="bar" style="display:flex;flex-direction:row;flex-wrap:wrap;gap:8px 12px;align-items:flex-end;justify-content:center;padding:10px">
             <div id="a" style="width:100px;height:40px;background:red"></div>
             <div id="b" style="flex:1;height:20px;background:blue;min-width:50px;max-width:300px"></div>
             <div id="c" style="width:60px;height:30px;background:green;align-self:flex-start"></div>
           </div>
           <div id="col" style="display:flex;flex-direction:column;align-items:stretch;gap:4px;width:200px">
             <div id="d" style="height:10px;background:#000"></div>
             <div id="e" style="height:10px;width:50px;background:#000;align-self:center"></div>
           </div>"#,
    );
    let ctx = dump(&doc, r.frame);
    let bar = find(&doc, r.frame, "bar");
    let l = layout(&doc, bar);
    assert_eq!((l.direction, l.wrap, l.gap, l.cross_gap), (LayoutDirection::Horizontal, true, 12.0, 8.0), "{ctx}");
    assert_eq!((l.main_align, l.cross_align, l.padding), (MainAlign::Center, CrossAlign::End, [10.0; 4]));
    let b = doc.get(find(&doc, r.frame, "b")).unwrap();
    assert_eq!((b.item.size_h, b.item.min_w, b.item.max_w), (SizeMode::Fill, Some(50.0), Some(300.0)), "{ctx}");
    let a = find(&doc, r.frame, "a");
    assert_eq!(size(&doc, a), (100.0, 40.0));
    assert_eq!(doc.get(a).unwrap().fills, vec![Paint::Solid(Color { r: 1.0, g: 0.0, b: 0.0, a: 1.0 })]);
    // align-self: a wrapper (or the item's own alignment) keeps the third box at the top.
    let c = find(&doc, r.frame, "c");
    assert!(near(at(&doc, bar, c).1, 10.0), "{ctx}");
    let col = find(&doc, r.frame, "col");
    assert_eq!((layout(&doc, col).direction, size(&doc, col).0), (LayoutDirection::Vertical, 200.0));
    let d = find(&doc, r.frame, "d");
    assert_eq!((doc.get(d).unwrap().item.size_h, size(&doc, d).0), (SizeMode::Fill, 200.0), "{ctx}");
    let e = find(&doc, r.frame, "e");
    assert!(near(at(&doc, col, e).0, 75.0), "{ctx}");
}

#[test]
fn absolute_boxes_are_placed_against_their_containing_block() {
    let (doc, r) = import(
        r#"<div id="card" style="position:relative;width:300px;height:200px;background:#eee;overflow:hidden">
             <p style="margin:0">Body</p>
             <span id="badge" style="position:absolute;top:8px;right:8px;width:40px;height:20px;background:#f00"></span>
             <div id="cover" style="position:absolute;inset:0;background:rgba(0,0,0,.2)"></div>
           </div>"#,
    );
    let ctx = dump(&doc, r.frame);
    let card = find(&doc, r.frame, "card");
    assert!(doc.get(card).unwrap().clips_content, "overflow hidden clips");
    let badge = find(&doc, r.frame, "badge");
    let n = doc.get(badge).unwrap();
    assert!(n.item.absolute && n.parent == Some(card), "{ctx}");
    assert_eq!(n.constraints.horizontal, Constraint::Max);
    assert_eq!(at(&doc, card, badge), (252.0, 8.0), "{ctx}");
    assert_eq!(size(&doc, badge), (40.0, 20.0));
    let cover = find(&doc, r.frame, "cover");
    let n = doc.get(cover).unwrap();
    assert_eq!((at(&doc, card, cover), size(&doc, cover)), ((0.0, 0.0), (300.0, 200.0)), "{ctx}");
    assert_eq!((n.constraints.horizontal, n.constraints.vertical), (Constraint::Stretch, Constraint::Stretch));
    // The text stays in the flow.
    let body = find(&doc, r.frame, "Body");
    assert_eq!(at(&doc, card, body), (0.0, 0.0));
}

#[test]
fn images_svg_and_tables_import() {
    let png = crate::encode_png(2, 2, &[255; 16]).unwrap();
    let uri = format!("data:image/png;base64,{}", rf_model::base64_encode(&png));
    let files = move |url: &str| (url == "img/logo.png").then(|| png.clone());
    let html = format!(
        r#"<img alt="Inline" src="{uri}" style="width:40px;height:20px;object-fit:contain">
           <img alt="Linked" src="img/logo.png" width="16" height="16">
           <img alt="Missing" src="https://example.com/x.png" width="10" height="10">
           <svg id="icon" width="24" height="24" viewBox="0 0 24 24"><circle cx="12" cy="12" r="10" fill="currentColor"/></svg>
           <table id="grid" style="border-collapse:collapse"><tr><th>Name</th><th>Size</th></tr><tr><td colspan="2">Both</td></tr></table>"#
    );
    let (doc, r) = import_with(&html, false, &files);
    let ctx = dump(&doc, r.frame);
    for (name, size_) in [("Inline", (40.0, 20.0)), ("Linked", (16.0, 16.0))] {
        let id = find(&doc, r.frame, name);
        assert_eq!(size(&doc, id), size_, "{ctx}");
        assert!(matches!(doc.get(id).unwrap().fills.as_slice(), [Paint::Image(_)]), "{name}: {:?}", doc.get(id).unwrap().fills);
    }
    let missing = find(&doc, r.frame, "Missing");
    assert!(!matches!(doc.get(missing).unwrap().fills.as_slice(), [Paint::Image(_)]));
    assert!(r.unsupported.keys().any(|k| k.contains("image")), "{:?}", r.unsupported);
    let icon = find(&doc, r.frame, "icon");
    assert_eq!(size(&doc, icon), (24.0, 24.0), "{ctx}");
    let mut stack = vec![icon];
    let mut vectors = 0;
    while let Some(id) = stack.pop() {
        vectors += usize::from(matches!(doc.get(id).unwrap().kind, NodeKind::Vector | NodeKind::Ellipse));
        stack.extend(doc.children(id));
    }
    assert!(vectors > 0, "the SVG's shapes: {ctx}");
    let grid = find(&doc, r.frame, "grid");
    let l = layout(&doc, grid);
    assert_eq!((l.direction, l.columns.len()), (LayoutDirection::Grid, 2), "{ctx}");
    let both = find(&doc, r.frame, "Both");
    let cell = doc.get(both).unwrap().parent.unwrap();
    assert_eq!(doc.get(cell).unwrap().item.cell.map(|c| c.column_span), Some(2), "{ctx}");
}

#[test]
fn text_styles_cascade_and_inherit() {
    let (doc, r) = import(
        r#"<style>
             .t { font: italic 600 20px/30px "Source Sans 3", sans-serif; letter-spacing: 0.1em; text-transform: uppercase; text-align: right; color: #123456 }
             p.t span { color: rgb(255 0 0 / 50%); text-decoration: underline }
             #x { font-family: monospace; font-size: 10px; white-space: pre }
           </style>
           <p class="t">Hello <span>red</span> world</p>
           <pre id="x">a  b
c</pre>"#,
    );
    let ctx = dump(&doc, r.frame);
    let id = find(&doc, r.frame, "t");
    let t = text(&doc, id);
    assert_eq!(t.content, "Hello red world");
    assert_eq!((t.family.as_str(), t.weight, t.italic, t.font_size), ("Source Sans 3", 600, true, 20.0), "{ctx}");
    assert_eq!((t.case, t.align), (TextCase::Upper, TextAlign::Right));
    assert_eq!(t.line_height, rf_model::LineHeight::Px(30.0));
    assert!((t.letter_spacing - 2.0).abs() < 1e-9, "{}", t.letter_spacing);
    let red = t.runs.iter().find(|run| &t.content[run.start..run.end] == "red").expect("a run");
    assert_eq!(red.style.underline, Some(true));
    let c = red.style.fill.expect("a colour");
    assert!((c.r - 1.0).abs() < 1e-6 && (c.a - 0.5).abs() < 1e-6, "{c:?}");
    assert_eq!(doc.get(id).unwrap().fills, vec![Paint::Solid(Color { r: 0x12 as f32 / 255.0, g: 0x34 as f32 / 255.0, b: 0x56 as f32 / 255.0, a: 1.0 })]);
    let x = find(&doc, r.frame, "x");
    let t = text(&doc, x);
    assert_eq!((t.content.as_str(), t.family.as_str(), t.font_size), ("a  b\nc", "JetBrains Mono", 10.0), "{ctx}");
}

#[test]
fn fragments_jsx_and_failures() {
    // A fragment without <html> or <body> is a page too.
    let (doc, r) = import("<h2>Title</h2><p>Text</p>");
    assert_eq!(doc.children(r.frame).len(), 2, "{}", dump(&doc, r.frame));
    assert!((layout(&doc, r.frame).gap - 0.83 * 24.0).abs() < 1e-9, "collapsed margins: {}", dump(&doc, r.frame));
    // Unsupported CSS is counted, not fatal.
    let (_, r) = import(r#"<div style="float:left;width:10px;height:10px;background:red;clip-path:circle(50%)"></div>"#);
    assert!(!r.unsupported.is_empty());
    // rf's React export (Tailwind classes) and a JSX root element.
    let files = no_files;
    let (doc, r) = import_with(
        r#"export default function Card() { return (<div className="flex flex-col gap-2 p-4 w-[200px] bg-white rounded-lg"><p className="text-sm">Hi</p></div>); }"#,
        true,
        &files,
    );
    let l = layout(&doc, r.frame);
    assert_eq!((l.direction, l.gap, l.padding), (LayoutDirection::Vertical, 8.0, [16.0; 4]), "{}", dump(&doc, r.frame));
    assert_eq!(size(&doc, r.frame).0, 200.0);
    // Pages with nothing to draw fail, and leave the document as it was.
    let mut doc = Document::new(1);
    let before = doc.children(doc.first_page()).len();
    let src = HtmlSource { name: "Page", width: 800.0, jsx: false, files: &no_files };
    for page in ["", "<script>document.write('x')</script>", "<html><head><title>x</title></head><body></body></html>"] {
        assert!(import_html_into(&mut doc, page, &src).is_err(), "{page:?}");
    }
    assert_eq!(doc.children(doc.first_page()).len(), before);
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


#[test]
fn values_with_slashes_and_nested_functions_survive_the_cascade() {
    let (doc, r) = import(
        r#"<style>
             /* a comment { with braces } */
             .g { background: linear-gradient(90deg, rgba(255, 0, 0, 1) 0%, rgba(0, 0, 255, .5) 100%); height: 10px }
             .grid { display: grid; grid-template-columns: repeat(3, minmax(0, 1fr)); gap: 4px }
             .wide { grid-column: 1 / span 2; font: 700 12px/2 "Lato", sans-serif; aspect-ratio: 4 / 1 }
             .x { width: calc(100% - var(--gap, 20px)); height: 4px; background: red !important }
             .x { background: blue }
           </style>
           <div class="g"></div>
           <div class="grid"><p class="wide">Wide</p><p>B</p><p>C</p></div>
           <div class="x"></div>"#,
    );
    let ctx = dump(&doc, r.frame);
    match doc.get(find(&doc, r.frame, "g")).unwrap().fills.as_slice() {
        [Paint::LinearGradient(g)] => {
            assert_eq!(g.stops.len(), 2, "{g:?}");
            assert!((g.stops[1].color.a - 0.5).abs() < 1e-6 && g.stops[1].color.b == 1.0, "{g:?}");
        }
        f => panic!("a gradient: {f:?}"),
    }
    let grid = find(&doc, r.frame, "grid");
    assert_eq!(layout(&doc, grid).columns, vec![Track::Fr(1.0); 3], "{ctx}");
    let wide = doc.get(find(&doc, r.frame, "wide")).unwrap();
    assert_eq!(wide.item.cell.map(|c| (c.column, c.column_span)), Some((0, 2)), "{ctx}");
    let t = text(&doc, find(&doc, r.frame, "wide"));
    assert_eq!((t.family.as_str(), t.weight, t.line_height), ("Lato", 700, rf_model::LineHeight::Percent(200.0)));
    let x = find(&doc, r.frame, "x");
    assert!(near(size(&doc, x).0, 800.0 - 16.0 - 20.0), "{ctx}");
    assert_eq!(doc.get(x).unwrap().fills, vec![Paint::Solid(Color { r: 1.0, g: 0.0, b: 0.0, a: 1.0 })], "!important wins");
}


#[test]
fn content_gets_the_width_its_box_will_have() {
    let (doc, r) = import(
        r#"<style>
             .bar { display: flex; justify-content: space-between }
             .bar ul { display: flex; gap: 16px; list-style: none; margin: 0; padding: 0 }
             .wrap { max-width: 500px; margin: 0 auto }
             .cols { display: grid; grid-template-columns: repeat(auto-fit, minmax(150px, 1fr)); gap: 10px }
           </style>
           <div class="bar"><b>Logo</b><nav><ul><li>One</li><li>Two</li></ul></nav></div>
           <div class="wrap"><div class="cols"><i>a</i><i>b</i><i>c</i><i>d</i></div></div>"#,
    );
    let ctx = dump(&doc, r.frame);
    // A list in a hugging nav: its items keep their words on one line.
    let one = find(&doc, r.frame, "One");
    assert_eq!(text(&doc, one).auto_resize, TextAutoResize::WidthAndHeight, "{ctx}");
    assert!(size(&doc, one).0 > 20.0, "{ctx}");
    // A grid in a 500 px box fits three 150 px columns, not as many as the page would.
    let cols = find(&doc, r.frame, "cols");
    assert_eq!(layout(&doc, cols).columns.len(), 3, "{ctx}");
    assert!(near(size(&doc, cols).0, 500.0), "{ctx}");
}
