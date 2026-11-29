use super::*;

fn repeat(s: &mut Session, v: serde_json::Value) -> ToolResult<Repeated> {
    let r = s.repeat(&serde_json::from_value(v).unwrap());
    valid(s);
    r
}

fn row(s: &mut Session) -> (String, String) {
    let bg = create(s, json!({"kind":"rect","x":100,"y":100,"w":200,"h":40,"fill":"#EEEEEE"})).unwrap().id;
    let label = create(s, json!({"kind":"text","x":110,"y":110,"text":{"content":"Row"}})).unwrap().id;
    (bg, label)
}

#[test]
fn batch_reply_modes() {
    let mut s = session();
    let old = rect(&mut s, 500.0, 500.0);
    let ops = json!([
        {"tool":"create","params":{"kind":"rect","x":0,"y":0,"w":10,"h":10}},
        {"tool":"create","params":{"kind":"rect","x":90,"y":40,"w":10,"h":10}},
        {"tool":"update","params":{"id":"$1","x":5}},
        {"tool":"duplicate","params":{"ids":["$1"],"dx":100,"dy":0}},
        {"tool":"repeat","params":{"sources":["$2"],"count":2,"dy":20}},
        {"tool":"set_selection","params":{"ids":["$1"]}},
        {"tool":"delete","params":{"ids":[old]}}
    ]);
    let run = |s: &mut Session, mode: Option<&str>| {
        let mut v = json!({"label":"Modes","ops":ops});
        if let Some(m) = mode {
            v["reply"] = json!(m);
        }
        let r = batch(s, v).unwrap();
        undo(s, 1);
        r
    };
    let full = run(&mut s, None);
    assert_eq!(full.results.len(), 7);
    let explicit = run(&mut s, Some("full"));
    let keys = |r: &BatchOut| r.results.iter().map(|v| v.as_object().unwrap().keys().cloned().collect::<Vec<_>>()).collect::<Vec<_>>();
    assert_eq!(keys(&full), keys(&explicit), "full is the default");
    let ids = run(&mut s, Some("ids"));
    assert!(ids.results.is_empty() && ids.bounds.is_none() && ids.ops == 0);
    assert_eq!(ids.ids.len(), 7, "one entry per op");
    let j = serde_json::to_value(&ids).unwrap();
    assert!(j.get("results").is_none() && j.get("ops").is_none());
    assert!(ids.ids[0].is_string() && ids.ids[0] != ids.ids[1]);
    assert_eq!(ids.ids[2], ids.ids[0], "update names the node it changed");
    assert_eq!(ids.ids[3].as_array().unwrap().len(), 1);
    assert_eq!(ids.ids[4].as_array().unwrap().len(), 2, "per-copy lists");
    assert_eq!(ids.ids[4][1].as_array().unwrap().len(), 1);
    assert_eq!(ids.ids[5], json!([]));
    assert_eq!(ids.ids[6], json!([old]));
    let none = run(&mut s, Some("none"));
    assert!(none.results.is_empty() && none.ids.is_empty());
    assert_eq!(none.ops, 7);
    let b = none.bounds.unwrap();
    // Union of x 5..115 and y 0..90; the deleted node does not count.
    assert_eq!((b.x, b.y, b.w, b.h), (5.0, 0.0, 110.0, 90.0));
}

#[test]
fn reply_errors_name_the_failing_op_in_every_mode() {
    let mut s = session();
    let before = snapshot(&s);
    for mode in ["full", "ids", "none"] {
        let r = batch(
            &mut s,
            json!({"label":"x","reply":mode,"ops":[
                {"tool":"create","params":{"kind":"rect","x":0,"y":0,"w":10,"h":10}},
                {"tool":"update","params":{"id":"$1","fill":"blue"}}]}),
        );
        rejected(&s, &before, r, "op 2 (update) failed");
    }
    let bad: Result<BatchParams, _> = serde_json::from_value(json!({"label":"x","reply":"loud","ops":[]}));
    assert!(bad.is_err(), "unknown reply mode");
}

#[test]
fn repeat_copies_shift_and_keep_order() {
    let mut s = session();
    let (bg, label) = row(&mut s);
    let r = repeat(&mut s, json!({"sources":[bg,label],"count":3,"dy":50})).unwrap();
    assert_eq!(r.copies.len(), 3);
    for (k, c) in r.copies.iter().enumerate() {
        let k = (k + 1) as f64;
        let (b, t) = (info(&mut s, &c[0]), info(&mut s, &c[1]));
        assert_eq!((b.x, b.y, b.w, b.h), (100.0, 100.0 + 50.0 * k, 200.0, 40.0));
        assert_eq!((t.x, t.y, t.kind.as_str()), (110.0, 110.0 + 50.0 * k, "text"));
        assert_eq!(b.parent, info(&mut s, &bg).parent);
    }
    assert_eq!(r.bounds, Bounds { x: 100.0, y: 150.0, w: 200.0, h: 140.0 });
    // Copies sit above their originals in order: bg, c1.bg, c2.bg, c3.bg before label? Each copy
    // is inserted just above the node it copies.
    let page = info(&mut s, &bg).parent;
    let kids = info(&mut s, page.as_deref().unwrap()).children;
    let pos = |id: &str| kids.iter().position(|k| k == id).unwrap();
    assert!(pos(&bg) < pos(&r.copies[0][0]) && pos(&r.copies[0][0]) < pos(&r.copies[1][0]) && pos(&r.copies[1][0]) < pos(&r.copies[2][0]));
    assert!(pos(&label) < pos(&r.copies[0][1]) && pos(&r.copies[0][1]) < pos(&r.copies[2][1]));
    assert_eq!(s.doc_summary().node_count, 1 + 2 + 6, "artboard + sources + copies");
    // Horizontal shift, negative shift and a reversed source order map copies to sources.
    let r = repeat(&mut s, json!({"sources":[label, bg],"count":2,"dx":-30})).unwrap();
    assert_eq!(info(&mut s, &r.copies[1][0]).kind, "text");
    assert_eq!((info(&mut s, &r.copies[1][1]).x, info(&mut s, &r.copies[1][0]).x), (40.0, 50.0));
}

#[test]
fn repeat_is_one_undo_step() {
    let mut s = session();
    let (bg, _) = row(&mut s);
    let n = s.doc_summary().node_count;
    repeat(&mut s, json!({"sources":[bg],"count":5,"dy":10})).unwrap();
    assert_eq!(s.doc_summary().node_count, n + 5);
    assert_eq!(s.doc_summary().undo_label.as_deref(), Some("Repeat"));
    assert_eq!(undo(&mut s, 1).labels, ["Repeat"]);
    assert_eq!(s.doc_summary().node_count, n);
}

#[test]
fn repeat_overrides_apply_per_copy_and_source() {
    let mut s = session();
    let (bg, label) = row(&mut s);
    let r = repeat(
        &mut s,
        json!({"sources":[bg,label],"count":3,"dy":50,"overrides":[
            {"copy":2,"node":1,"set":{"text":{"content":"Second","weight":700},"name":"Second label"}},
            {"copy":3,"set":{"fill":"#FF0000","w":150}},
            {"copy":1,"node":1,"set":{"x":400}}
        ]}),
    )
    .unwrap();
    let t = info(&mut s, &r.copies[1][1]);
    assert_eq!((t.name.as_str(), t.text.as_ref().unwrap().content.as_str()), ("Second label", "Second"));
    assert_eq!(info(&mut s, &r.copies[0][1]).x, 400.0);
    let b = info(&mut s, &r.copies[2][0]);
    assert_eq!((b.fills[0].as_hex().unwrap(), b.w), ("#FF0000", 150.0));
    assert_eq!(info(&mut s, &r.copies[1][0]).fills[0].as_hex().unwrap(), "#EEEEEE", "other copies untouched");
    assert_eq!(info(&mut s, &r.copies[0][1]).text.as_ref().unwrap().content, "Row");
}

#[test]
fn repeat_in_a_batch_takes_dollar_sources_and_makes_ids() {
    let mut s = session();
    let r = batch(
        &mut s,
        json!({"label":"Bars","reply":"ids","ops":[
            {"tool":"create","params":{"kind":"rect","x":0,"y":0,"w":20,"h":10,"fill":"#1E88E5"}},
            {"tool":"repeat","params":{"sources":["$1"],"count":4,"dx":30,"overrides":[{"copy":2,"set":{"h":80}}]}},
            {"tool":"repeat","params":{"sources":["$1"],"count":1,"dy":100}},
            {"tool":"update","params":{"id":"$3","name":"Single"}}
        ]}),
    )
    .unwrap();
    assert_eq!(r.ids[1].as_array().unwrap().len(), 4);
    assert_eq!(r.ids[1][0].as_array().unwrap().len(), 1);
    let copy2 = r.ids[1][1][0].as_str().unwrap();
    assert_eq!(info(&mut s, copy2).h, 80.0);
    assert_eq!(info(&mut s, r.ids[3].as_str().unwrap()).name, "Single", "a single copy has a $N id");
    assert_eq!(undo(&mut s, 1).labels, ["Bars"]);
    assert_eq!(s.doc_summary().node_count, 1, "only the artboard remains");
    // A multi-copy repeat has no single id.
    let before = snapshot(&s);
    let r = batch(
        &mut s,
        json!({"label":"x","ops":[
            {"tool":"create","params":{"kind":"rect","x":0,"y":0,"w":20,"h":10}},
            {"tool":"repeat","params":{"sources":["$1"],"count":2}},
            {"tool":"update","params":{"id":"$2","x":1}}]}),
    );
    rejected(&s, &before, r, "no single id");
}

#[test]
fn repeat_limits_and_bad_input() {
    let mut s = session();
    let (bg, label) = row(&mut s);
    let before = snapshot(&s);
    let one = |v: serde_json::Value| {
        let mut m = json!({"sources":[bg.clone()],"count":2});
        for (k, x) in v.as_object().unwrap() {
            m[k] = x.clone();
        }
        m
    };
    let cases: Vec<(serde_json::Value, &str)> = vec![
        (one(json!({"count":0})), "1..=200"),
        (one(json!({"count":201})), "1..=200"),
        (one(json!({"sources":[]})), "1..=50"),
        (one(json!({"sources":["9:99"]})), "unknown id"),
        (one(json!({"sources":[bg, bg]})), "twice"),
        (one(json!({"sources":["junk"]})), "get_tree"),
        (one(json!({"dx":1e12})), "dx"),
        (one(json!({"overrides":[{"copy":0,"set":{"x":1}}]})), "outside 1..=2"),
        (one(json!({"overrides":[{"copy":3,"set":{"x":1}}]})), "outside 1..=2"),
        (one(json!({"overrides":[{"copy":1,"node":1,"set":{"x":1}}]})), "node 1"),
        (one(json!({"overrides":[{"copy":1,"set":{"id":"1:1"}}]})), "must not contain id"),
        (one(json!({"overrides":[{"copy":1,"set":{"bogus":1}}]})), "not valid for update"),
        (one(json!({"overrides":[{"copy":2,"set":{"fill":"blue"}}]})), "override for copy 2 failed"),
        (one(json!({"overrides":[{"copy":1,"set":{"text":{"content":"x"}}}]})), "override for copy 1 failed"),
    ];
    for (v, needle) in cases {
        let r = repeat(&mut s, v);
        rejected(&s, &before, r, needle);
    }
    // Source inside another source.
    let frame = create(&mut s, json!({"kind":"frame","x":0,"y":400,"w":100,"h":100})).unwrap().id;
    let inner = create(&mut s, json!({"kind":"rect","parent":frame,"x":10,"y":410,"w":10,"h":10})).unwrap().id;
    let before = snapshot(&s);
    let r = repeat(&mut s, json!({"sources":[frame,inner],"count":1}));
    rejected(&s, &before, r, "inside source");
    // Unknown fields and the node cap.
    assert!(serde_json::from_value::<RepeatParams>(json!({"sources":[label],"count":1,"x":1})).is_err());
    let before = snapshot(&s);
    let r = repeat(&mut s, json!({"sources":[frame],"count":200}));
    assert!(r.is_ok());
    undo(&mut s, 1);
    assert_eq!(snapshot(&s), before);
}

#[test]
fn batch_defaults_fill_missing_fields_only() {
    let mut s = session();
    let r = batch(
        &mut s,
        json!({"label":"Defaults","defaults":{
            "fill":"#102030","text":{"font_size":14,"weight":600},"stroke":{"color":"#000000","width":2}},
        "ops":[
            {"tool":"create","params":{"kind":"rect","x":0,"y":0,"w":10,"h":10}},
            {"tool":"create","params":{"kind":"rect","x":0,"y":20,"w":10,"h":10,"fill":"#FFFFFF","stroke":{"width":4}}},
            {"tool":"create","params":{"kind":"text","x":0,"y":40,"text":{"content":"Hi","weight":400}}},
            {"tool":"create","params":{"kind":"rect","x":0,"y":60,"w":10,"h":10,"fill":null}}
        ]}),
    )
    .unwrap();
    let id = |i: usize| r.results[i]["id"].as_str().unwrap().to_string();
    let a = info(&mut s, &id(0));
    assert_eq!((a.fills[0].as_hex().unwrap(), a.strokes[0].width), ("#102030", 2.0));
    let b = info(&mut s, &id(1));
    assert_eq!((b.fills[0].as_hex().unwrap(), b.strokes[0].width), ("#FFFFFF", 4.0), "op wins; objects merge");
    let t = info(&mut s, &id(2));
    let tp = t.text.unwrap();
    assert_eq!((tp.font_size, tp.weight), (14.0, 400));
    assert!(info(&mut s, &id(3)).fills.is_empty(), "an explicit null stays");
    // kind is not a default; non-object defaults are refused.
    let before = snapshot(&s);
    let r = batch(&mut s, json!({"label":"x","defaults":{"kind":"rect"},"ops":[{"tool":"create","params":{"kind":"rect","x":0,"y":0,"w":1,"h":1}}]}));
    rejected(&s, &before, r, "kind");
    let r = batch(&mut s, json!({"label":"x","defaults":{"bogus":1},"ops":[{"tool":"create","params":{"kind":"rect","x":0,"y":0,"w":1,"h":1}}]}));
    rejected(&s, &before, r, "op 1 (create) failed");
    assert!(serde_json::from_value::<BatchParams>(json!({"label":"x","defaults":[1],"ops":[]})).is_err());
}

#[test]
fn building_100_nodes_with_repeat_has_a_small_reply() {
    let mut s = session();
    let ab = artboard(&mut s);
    let make = |reply: &str| {
        json!({"label":"Table","reply":reply,"defaults":{"parent":ab},"ops":[
            {"tool":"create","params":{"kind":"rect","x":0,"y":0,"w":400,"h":30,"fill":"#EEEEEE"}},
            {"tool":"create","params":{"kind":"text","x":10,"y":6,"text":{"content":"Row 1"}}},
            {"tool":"repeat","params":{"sources":["$1","$2"],"count":49,"dy":32,
                "overrides":[{"copy":1,"node":1,"set":{"text":{"content":"Row 2"}}}]}}
        ]})
    };
    let n = s.doc_summary().node_count;
    let none = batch(&mut s, make("none")).unwrap();
    assert_eq!(s.doc_summary().node_count, n + 100);
    let none_len = serde_json::to_string(&none).unwrap().len();
    undo(&mut s, 1);
    let ids_len = serde_json::to_string(&batch(&mut s, make("ids")).unwrap()).unwrap().len();
    undo(&mut s, 1);
    let full_len = serde_json::to_string(&batch(&mut s, make("full")).unwrap()).unwrap().len();
    undo(&mut s, 1);
    // The same 100 nodes made by 100 create ops, full reply (the old way).
    let ops: Vec<_> = (0..50)
        .flat_map(|i| {
            let y = f64::from(i) * 32.0;
            [
                json!({"tool":"create","params":{"kind":"rect","x":0,"y":y,"w":400,"h":30,"fill":"#EEEEEE"}}),
                json!({"tool":"create","params":{"kind":"text","x":10,"y":y + 6.0,"text":{"content":"Row"}}}),
            ]
        })
        .collect();
    let old_len = serde_json::to_string(&batch(&mut s, json!({"label":"Old","ops":ops})).unwrap()).unwrap().len();
    eprintln!("reply bytes for 100 nodes: old create x100 full = {old_len}, repeat full = {full_len}, ids = {ids_len}, none = {none_len}");
    assert!(none_len < 200, "none reply is {none_len} bytes");
    assert!(ids_len < 1500, "ids reply is {ids_len} bytes");
    assert!(old_len > 10 * ids_len);
}

#[test]
fn repeat_runs_through_the_dispatcher() {
    fn json_of(out: &ToolOutput) -> serde_json::Value {
        assert!(!out.is_error, "{}", out.text());
        serde_json::from_str(out.text()).unwrap()
    }
    let dir = temp_dir();
    let mut s = Session::open(&dir.join("d.rf"), true).unwrap();
    let mut ctx = s.ctx();
    let made = json_of(&call_tool(&mut ctx, Mode::Headless, "create", json!({"kind":"rect","x":0,"y":0,"w":10,"h":10})));
    let id = made["id"].as_str().unwrap();
    let out = json_of(&call_tool(&mut ctx, Mode::Headless, "repeat", json!({"sources":[id],"count":2,"dx":20})));
    assert_eq!(out["copies"].as_array().unwrap().len(), 2);
    assert_eq!(out["bounds"]["x"], 20.0);
    let bad = call_tool(&mut ctx, Mode::Headless, "repeat", json!({"sources":[id],"count":0}));
    assert!(bad.is_error && bad.text().contains("hint:"));
}
