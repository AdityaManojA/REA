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
