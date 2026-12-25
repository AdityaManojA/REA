use super::*;

const SAMPLE: &str = include_str!("../../../rf-io/src/fixtures/figma_rest.json");

#[test]
fn import_figma_adds_the_files_pages_as_one_step() {
    let mut s = session();
    let dir = s.path().parent().unwrap().to_path_buf();
    std::fs::write(dir.join("file.json"), SAMPLE).unwrap();
    std::fs::create_dir_all(dir.join("file_images")).unwrap();
    std::fs::write(dir.join("file_images").join("abc123.png"), rf_io::encode_png(1, 1, &[0, 0, 0, 255]).unwrap()).unwrap();
    let before = s.doc().pages().len();
    let out = call_tool(&mut s.ctx(), Mode::Headless, "import_figma", json!({"path":"file.json"}));
    assert!(!out.is_error, "{}", out.text());
    let r: serde_json::Value = serde_json::from_str(out.text()).unwrap();
    assert_eq!(r["pages"].as_array().unwrap().len(), 2);
    let u = r["unsupported"].as_str().unwrap();
    assert!(u.contains("STICKY layer (1)") && !u.contains("image fill"), "{u}");
    valid(&s);
    assert_eq!(s.doc().pages().len(), before + 2);
    assert_eq!(s.doc().images().len(), 1);
    assert_eq!(s.doc_summary().undo_label.as_deref(), Some("Import Figma file"));
    undo(&mut s, 1);
    assert_eq!(s.doc().pages().len(), before, "one undo step");
    let snap = snapshot(&s);
    for (args, needle) in [
        (json!({"path":"../x.json"}), "\"..\""),
        (json!({"path":"nope.json"}), "does not exist"),
        (json!({"path":"file.json","images":"/tmp"}), "absolute"),
        (json!({"path":"file.json","images":"missing"}), "not a folder"),
    ] {
        let out = call_tool(&mut s.ctx(), Mode::Headless, "import_figma", args);
        assert!(out.is_error && out.text().contains(needle), "{}", out.text());
    }
    std::fs::write(dir.join("bad.json"), "{\"a\":1}").unwrap();
    let out = call_tool(&mut s.ctx(), Mode::Headless, "import_figma", json!({"path":"bad.json"}));
    assert!(out.is_error && out.text().contains("could not import"), "{}", out.text());
    assert_eq!(snapshot(&s), snap);
}
