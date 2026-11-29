use super::*;

#[test]
fn runs_round_trip_with_character_offsets() {
    let mut s = session();
    artboard(&mut s);
    let t = create(
        &mut s,
        json!({"kind":"text","x":10,"y":10,"text":{"content":"Gr\u{fc}\u{df}e world","runs":[
            {"start":0,"end":5,"weight":700,"color":"#FF0000"},
            {"start":6,"end":11,"italic":true,"font_size":40,"letter_spacing":1.5}
        ]}}),
    )
    .unwrap();
    let out = info(&mut s, &t.id).text.unwrap();
    assert_eq!(out.runs.len(), 2);
    assert_eq!((out.runs[0].start, out.runs[0].end, out.runs[0].color.as_deref()), (0, 5, Some("#FF0000")));
    assert_eq!((out.runs[1].start, out.runs[1].end, out.runs[1].font_size), (6, 11, Some(40.0)));
    let one = create(&mut s, json!({"kind":"text","x":10,"y":80,"text":{"content":"Gr\u{fc}\u{df}e world"}})).unwrap();
    assert!(t.bounds.h > one.bounds.h, "the 40 px run makes the box taller");
    let plain = serde_json::to_value(info(&mut s, &one.id).text.unwrap()).unwrap();
    assert!(plain.get("runs").is_none(), "single-style text lists no runs: {plain}");
    valid(&s);
}

#[test]
fn update_keeps_runs_with_the_text_replaces_them_or_applies_to_all() {
    let mut s = session();
    artboard(&mut s);
    let t = create(&mut s, json!({"kind":"text","x":10,"y":10,"text":{"content":"Hello world","runs":[{"start":6,"end":11,"weight":700}]}})).unwrap().id;
    // A content change keeps the styled end where it was.
    update(&mut s, json!({"id":t,"text":{"content":"Hello big world"}})).unwrap();
    let r = &info(&mut s, &t).text.unwrap().runs;
    assert_eq!((r[0].start, r[0].end), (10, 15));
    // A weight for the whole text drops the runs' own weights.
    update(&mut s, json!({"id":t,"text":{"weight":300}})).unwrap();
    let out = info(&mut s, &t).text.unwrap();
    assert!(out.runs.is_empty() && out.weight == 300);
    // Runs replace the old ones; [] clears; equal neighbours merge.
    update(&mut s, json!({"id":t,"text":{"runs":[{"start":0,"end":2,"underline":true},{"start":2,"end":4,"underline":true}]}})).unwrap();
    let r = info(&mut s, &t).text.unwrap().runs;
    assert_eq!((r.len(), r[0].start, r[0].end), (1, 0, 4));
    update(&mut s, json!({"id":t,"text":{"runs":[]}})).unwrap();
    assert!(info(&mut s, &t).text.unwrap().runs.is_empty());
    assert_eq!(s.doc_summary().undo_label.as_deref(), Some("Update Text 1"), "each update one step");
}

#[test]
fn bad_runs_are_refused_with_hints() {
    let mut s = session();
    artboard(&mut s);
    let t = create(&mut s, json!({"kind":"text","x":10,"y":10,"text":{"content":"abc\u{e9}"}})).unwrap().id;
    let before = snapshot(&s);
    for (runs, needle) in [
        (json!([{"start":0,"end":5,"weight":700}]), "character range"),
        (json!([{"start":2,"end":2,"weight":700}]), "character range"),
        (json!([{"start":0,"end":1}]), "sets no style"),
        (json!([{"start":0,"end":1,"weight":950}]), "weight"),
        (json!([{"start":0,"end":1,"font_size":0}]), "font_size"),
        (json!([{"start":0,"end":1,"letter_spacing":5000}]), "letter_spacing"),
        (json!([{"start":0,"end":1,"color":"red"}]), "colour"),
        (json!([{"start":0,"end":3,"italic":true},{"start":2,"end":4,"weight":700}]), "overlap"),
    ] {
        let r = update(&mut s, json!({"id":t,"text":{"runs":runs}}));
        rejected(&s, &before, r, needle);
    }
    assert!(serde_json::from_value::<TextRun>(json!({"start":0,"end":1,"bold":true})).is_err(), "unknown fields");
}
