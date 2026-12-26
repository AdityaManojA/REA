use super::*;

#[test]
fn import_html_adds_one_frame_as_one_step() {
    let mut s = session();
    let dir = s.path().parent().unwrap().to_path_buf();
    std::fs::create_dir_all(dir.join("site")).unwrap();
    std::fs::write(dir.join("site").join("site.css"), ".row { display: flex; gap: 12px; padding: 8px } .chip { padding: 4px 8px; background: #eef; border-radius: 6px }").unwrap();
    std::fs::write(
        dir.join("site").join("index.html"),
        r#"<html><head><title>Chips</title><link rel="stylesheet" href="site.css"></head><body><div class="row"><span class="chip">One</span><span class="chip">Two</span></div></body></html>"#,
    )
    .unwrap();
    let out = call_tool(&mut s.ctx(), Mode::Headless, "import_html", json!({"path":"site/index.html","width":600}));
    assert!(!out.is_error, "{}", out.text());
    let r: serde_json::Value = serde_json::from_str(out.text()).unwrap();
    assert_eq!(r["name"], "Chips");
    assert_eq!(r["width"], 600.0);
    valid(&s);
    assert_eq!(s.doc_summary().undo_label.as_deref(), Some("Import HTML"));
    let id = parse_id(r["id"].as_str().unwrap()).unwrap();
    let frame = s.doc().get(id).unwrap();
    let row = s.doc().get(frame.children[0]).unwrap();
    let l = row.layout.as_ref().expect("auto layout");
    assert_eq!((l.direction, l.gap, l.padding), (rf_model::LayoutDirection::Horizontal, 12.0, [8.0; 4]));
    assert_eq!(row.children.len(), 2);
    undo(&mut s, 1);
    assert!(s.doc().get(id).is_none(), "one undo step");
    // Markup given directly, into a parent.
    let out = call_tool(&mut s.ctx(), Mode::Headless, "import_html", json!({"html":"<div style=\"display:grid;grid-template-columns:1fr 1fr;gap:4px\"><p>A</p><p>B</p></div>"}));
    assert!(!out.is_error, "{}", out.text());
    let snap = snapshot(&s);
    for (args, needle) in [
        (json!({}), "either path or html"),
        (json!({"path":"site/index.html","html":"<p>x</p>"}), "either path or html"),
        (json!({"path":"../x.html"}), "\"..\""),
        (json!({"path":"site/site.css"}), "html"),
        (json!({"html":"<p>x</p>","width":5}), "out of range"),
        (json!({"html":"<script>render()</script>"}), "JavaScript"),
    ] {
        let out = call_tool(&mut s.ctx(), Mode::Headless, "import_html", args);
        assert!(out.is_error && out.text().contains(needle), "{needle}: {}", out.text());
    }
    assert_eq!(snapshot(&s), snap);
}
