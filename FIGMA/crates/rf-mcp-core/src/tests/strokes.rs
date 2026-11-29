use super::*;

#[test]
fn stroke_options_are_set_and_reported() {
    let mut s = session();
    let c = create(
        &mut s,
        json!({"kind":"rect","x":10,"y":20,"w":100,"h":50,
               "stroke":{"color":"#000000","width":4,"align":"outside","cap":"butt","join":"miter","dashes":[8,4]}}),
    )
    .unwrap();
    let n = info(&mut s, &c.id);
    let o = &n.strokes[0].options;
    assert_eq!((o.align, o.cap, o.join), (Some(StrokeAlignIn::Outside), Some(StrokeCapIn::Butt), Some(StrokeJoinIn::Miter)));
    assert_eq!(o.dashes, Some(vec![8.0, 4.0]));
    let json = serde_json::to_value(&n.strokes[0]).unwrap();
    assert_eq!(json["align"], "outside", "options are flattened into the stroke object");
    assert!(json.get("start_arrow").is_none(), "defaults are not reported");
    // A node's render region includes its outside stroke.
    match s.render(&RenderParams { node: Some(c.id.clone()), scale: None }) {
        Err(e) if e.message.contains("no GPU adapter") => println!("SKIPPED render bounds check: {e}"),
        r => assert_eq!(r.unwrap().bounds, Bounds { x: 6.0, y: 16.0, w: 108.0, h: 58.0 }),
    }
    let l = create(
        &mut s,
        json!({"kind":"line","x1":10,"y1":200,"x2":110,"y2":200,
               "stroke":{"color":"#00FF00","width":3,"start_arrow":"circle","end_arrow":"triangle"}}),
    )
    .unwrap();
    let o = &info(&mut s, &l.id).strokes[0].options;
    assert_eq!((o.start_arrow, o.end_arrow), (Some(ArrowIn::Circle), Some(ArrowIn::Triangle)));
    valid(&s);
}

#[test]
fn bad_stroke_options_are_rejected() {
    let mut s = session();
    let id = rect(&mut s, 10.0, 10.0);
    let before = snapshot(&s);
    for (stroke, needle) in [
        (json!({"color":"#000000","width":1,"dashes":[4]}), "dashes"),
        (json!({"color":"#000000","width":1,"dashes":[4,0]}), "dashes"),
        (json!({"color":"#000000","width":1,"dashes":[1,1,1,1,1,1,1,1,1]}), "dashes"),
    ] {
        let r = update(&mut s, json!({"id": id, "stroke": stroke}));
        rejected(&s, &before, r, needle);
    }
    for stroke in [json!({"color":"#000000","width":1,"cap":"pointy"}), json!({"color":"#000000","width":1,"miter":2})] {
        assert!(serde_json::from_value::<UpdateParams>(json!({"id": id, "stroke": stroke})).is_err(), "unknown values are refused");
    }
}
