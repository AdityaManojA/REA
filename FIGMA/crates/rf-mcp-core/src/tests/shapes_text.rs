use super::*;

#[test]
fn create_frame_top_level_and_nested() {
    let mut s = session();
    let board = artboard(&mut s);
    let root = s.doc_summary().root_id;
    // Off the artboard: a new white artboard at the top level.
    let f = create(&mut s, json!({"kind":"frame","x":1000,"y":0,"w":300,"h":200})).unwrap();
    assert_eq!((f.parent.as_str(), f.name.as_str()), (root.as_str(), "Frame 1"));
    assert_eq!(f.bounds, Bounds { x: 1000.0, y: 0.0, w: 300.0, h: 200.0 });
    let n = info(&mut s, &f.id);
    assert_eq!((n.kind.as_str(), n.fills.len(), n.strokes.len()), ("frame", 1, 0));
    assert_eq!(s.doc_summary().artboards.len(), 2);
    assert_eq!(s.doc_summary().undo_label.as_deref(), Some("create frame"));
    // Inside the artboard: a nested frame there, stroked, no fill; then one inside that.
    let inner = create(&mut s, json!({"kind":"frame","x":20,"y":20,"w":200,"h":100})).unwrap();
    assert_eq!((inner.parent.as_str(), inner.name.as_str()), (board.as_str(), "Frame 2"));
    let n = info(&mut s, &inner.id);
    assert_eq!((n.fills.len(), n.strokes.len()), (0, 1));
    let deeper = create(&mut s, json!({"kind":"frame","x":30,"y":30,"w":20,"h":20,"fill":"#FF0000"})).unwrap();
    assert_eq!(deeper.parent, inner.id);
    assert_eq!(info(&mut s, &deeper.id).fills.len(), 1, "the call's fill applies");
    // A shape drawn into the nested frame lands in its artboard (shapes go to artboards).
    undo(&mut s, 3);
    assert_eq!(s.doc_summary().artboards.len(), 1);
    let before = snapshot(&s);
    for (v, needle) in [
        (json!({"kind":"frame","x":0,"y":0,"w":0.5,"h":10}), "at least 1"),
        (json!({"kind":"frame","x":0,"y":0,"w":10}), "h is required"),
        (json!({"kind":"ellipse","x":0,"y":0,"w":10,"h":10,"clips_content":false}), "frame only"),
        (json!({"kind":"frame","x":0,"y":0,"w":10,"h":10,"sides":5}), "polygon only"),
    ] {
        let r = create(&mut s, v);
        rejected(&s, &before, r, needle);
    }
}

#[test]
fn create_polygon_and_star_with_counts() {
    let mut s = session();
    let p = create(&mut s, json!({"kind":"polygon","x":10,"y":10,"w":60,"h":60,"sides":6})).unwrap();
    let n = info(&mut s, &p.id);
    assert_eq!((n.kind.as_str(), n.name.as_str(), n.sides, n.points), ("polygon", "Polygon 1", Some(6), None));
    let st = create(&mut s, json!({"kind":"star","x":100,"y":10,"w":60,"h":60,"points":7,"inner_ratio":0.3})).unwrap();
    let n = info(&mut s, &st.id);
    assert_eq!((n.kind.as_str(), n.name.as_str(), n.points, n.inner_ratio, n.sides), ("star", "Star 1", Some(7), Some(0.3), None));
    let d = create(&mut s, json!({"kind":"star","x":200,"y":10,"w":60,"h":60})).unwrap();
    assert_eq!((info(&mut s, &d.id).points, info(&mut s, &d.id).inner_ratio), (Some(5), Some(0.5)), "defaults");
    let tri = create(&mut s, json!({"kind":"polygon","x":300,"y":10,"w":60,"h":60})).unwrap();
    assert_eq!(info(&mut s, &tri.id).sides, Some(3));
    // One undo step each, counts included.
    assert_eq!(s.doc_summary().undo_label.as_deref(), Some("create polygon"));
    undo(&mut s, 3);
    assert_eq!(info(&mut s, &p.id).sides, Some(6));
    undo(&mut s, 1);
    assert!(s.get_nodes(&IdsParams { ids: vec![p.id.clone()] }).is_err());
    let before = snapshot(&s);
    for (v, needle) in [
        (json!({"kind":"polygon","x":0,"y":0,"w":10,"h":10,"sides":2}), "3..=60"),
        (json!({"kind":"polygon","x":0,"y":0,"w":10,"h":10,"sides":61}), "3..=60"),
        (json!({"kind":"star","x":0,"y":0,"w":10,"h":10,"points":61}), "3..=60"),
        (json!({"kind":"star","x":0,"y":0,"w":10,"h":10,"inner_ratio":0.99}), "out of range"),
        (json!({"kind":"star","x":0,"y":0,"w":10,"h":10,"inner_ratio":0.01}), "out of range"),
        (json!({"kind":"star","x":0,"y":0,"w":10,"h":10,"sides":5}), "polygon only"),
        (json!({"kind":"polygon","x":0,"y":0,"w":10,"h":10,"points":5}), "star only"),
        (json!({"kind":"rect","x":0,"y":0,"w":10,"h":10,"inner_ratio":0.5}), "star only"),
    ] {
        let r = create(&mut s, v);
        rejected(&s, &before, r, needle);
    }
}

#[test]
fn ellipse_arcs_create_report_and_update() {
    let mut s = session();
    let e = create(&mut s, json!({"kind":"ellipse","x":10,"y":10,"w":60,"h":60,"arc":{"sweep":90}})).unwrap();
    let n = info(&mut s, &e.id);
    assert_eq!(n.arc, Some(shapes::ArcIo { start: Some(0.0), sweep: Some(90.0), inner_ratio: Some(0.0) }));
    assert_eq!(s.doc_summary().undo_label.as_deref(), Some("create ellipse"));
    // A quarter pie: the bounds are still the ellipse's box.
    assert_eq!(e.bounds, Bounds { x: 10.0, y: 10.0, w: 60.0, h: 60.0 });
    // Update changes only the values given; the whole ellipse reports no arc.
    let u = update(&mut s, json!({"id": e.id, "arc": {"start": -90, "inner_ratio": 0.5}})).unwrap();
    assert!(u.changed);
    assert_eq!(info(&mut s, &e.id).arc, Some(shapes::ArcIo { start: Some(270.0), sweep: Some(90.0), inner_ratio: Some(0.5) }));
    update(&mut s, json!({"id": e.id, "arc": {"start": 0, "sweep": 360, "inner_ratio": 0}})).unwrap();
    assert_eq!(info(&mut s, &e.id).arc, None);
    let r = rect(&mut s, 200.0, 10.0);
    let before = snapshot(&s);
    for (v, needle) in [
        (json!({"kind":"rect","x":0,"y":0,"w":10,"h":10,"arc":{"sweep":90}}), "ellipse only"),
        (json!({"kind":"ellipse","x":0,"y":0,"w":10,"h":10,"arc":{"sweep":400}}), "out of range"),
        (json!({"kind":"ellipse","x":0,"y":0,"w":10,"h":10,"arc":{"inner_ratio":1.5}}), "out of range"),
    ] {
        let r = create(&mut s, v);
        rejected(&s, &before, r, needle);
    }
    let u = update(&mut s, json!({"id": r, "arc": {"sweep": 90}}));
    rejected(&s, &before, u, "ellipse only");
}

#[test]
fn text_layout_fields_create_report_and_update() {
    let mut s = session();
    let t = create(
        &mut s,
        json!({"kind":"text","x":0,"y":0,"text":{"content":"hello","font_size":20,"line_height":"150%","letter_spacing":2,
            "paragraph_spacing":4,"case":"upper","underline":true,"strikethrough":true,"vertical_align":"middle","align":"justify"}}),
    )
    .unwrap();
    let out = info(&mut s, &t.id).text.unwrap();
    assert_eq!((out.line_height.as_str(), out.letter_spacing, out.paragraph_spacing), ("150%", 2.0, 4.0));
    assert_eq!((out.case, out.underline, out.strikethrough), (Case::Upper, true, true));
    assert_eq!((out.vertical_align, out.align, out.auto_resize), (VerticalAlign::Middle, Align::Justify, AutoResize::WidthAndHeight));
    assert_eq!(out.content, "hello", "case is not applied to the stored content");
    // Line height forms and their effect on the box.
    let h0 = t.bounds.h;
    let u = update(&mut s, json!({"id":t.id,"text":{"line_height":"60px"}})).unwrap();
    assert!((u.bounds.h - 60.0).abs() < 0.5, "{u:?}");
    assert_eq!(info(&mut s, &t.id).text.unwrap().line_height, "60px");
    update(&mut s, json!({"id":t.id,"text":{"line_height":"auto"}})).unwrap();
    assert_eq!(info(&mut s, &t.id).text.unwrap().line_height, "auto");
    let u = update(&mut s, json!({"id":t.id,"text":{"line_height":"40"}})).unwrap();
    assert!(u.bounds.h < h0 * 2.0 && (u.bounds.h - 40.0).abs() < 0.5);
    // Letter spacing widens the auto-width box.
    let w0 = info(&mut s, &t.id).w;
    let u = update(&mut s, json!({"id":t.id,"text":{"letter_spacing":10}})).unwrap();
    assert!(u.bounds.w >= w0 + 39.0, "5 letters, 2 -> 10 each: {w0} -> {}", u.bounds.w);
    let before = snapshot(&s);
    for (v, needle) in [
        (json!({"id":t.id,"text":{"line_height":"0"}}), "line_height"),
        (json!({"id":t.id,"text":{"line_height":"1001px"}}), "line_height"),
        (json!({"id":t.id,"text":{"line_height":"2000%"}}), "line_height"),
        (json!({"id":t.id,"text":{"line_height":"tall"}}), "line_height"),
        (json!({"id":t.id,"text":{"letter_spacing":1001}}), "out of range"),
        (json!({"id":t.id,"text":{"paragraph_spacing":-1}}), "out of range"),
        (json!({"id":t.id,"h":40}), "h cannot"),
        (json!({"id":t.id,"w":40,"text":{"auto_resize":"width_and_height"}}), "w cannot"),
    ] {
        let r = update(&mut s, v);
        rejected(&s, &before, r, needle);
    }
    for bad in [json!({"case":"loud"}), json!({"vertical_align":"centre"}), json!({"auto_resize":"auto"}), json!({"align":"middle"})] {
        assert!(serde_json::from_value::<TextIn>(bad.clone()).is_err(), "{bad}");
    }
}

#[test]
fn text_auto_resize_modes_through_create_and_update() {
    let mut s = session();
    // w on create wraps (auto height); fixed takes w and h as given.
    let wrapped = create(&mut s, json!({"kind":"text","x":0,"y":0,"w":60,"text":{"content":"a long line of words"}})).unwrap();
    assert_eq!(info(&mut s, &wrapped.id).text.unwrap().auto_resize, AutoResize::Height);
    let fixed = create(&mut s, json!({"kind":"text","x":0,"y":200,"w":120,"h":90,"text":{"content":"box","auto_resize":"fixed"}})).unwrap();
    assert_eq!((fixed.bounds.w, fixed.bounds.h), (120.0, 90.0));
    let r = create(&mut s, json!({"kind":"text","x":0,"y":0,"h":5,"text":{"content":"a","auto_resize":"height"}}));
    assert!(r.unwrap_err().message.contains("h cannot"));
    // A fixed box keeps its size whatever the content; h can change.
    let u = update(&mut s, json!({"id":fixed.id,"text":{"content":"much longer content than before"}})).unwrap();
    assert_eq!((u.bounds.w, u.bounds.h), (120.0, 90.0));
    let u = update(&mut s, json!({"id":fixed.id,"h":30})).unwrap();
    assert_eq!(u.bounds.h, 30.0);
    // Back to auto width: the box fits the text on one line.
    let u = update(&mut s, json!({"id":fixed.id,"text":{"auto_resize":"width_and_height"}})).unwrap();
    assert!(u.bounds.w > 120.0 && u.bounds.h < 60.0, "{u:?}");
    // An auto-width text given w wraps there (auto height), and h with fixed in one call.
    let u = update(&mut s, json!({"id":fixed.id,"w":80})).unwrap();
    assert_eq!(u.bounds.w, 80.0);
    assert_eq!(info(&mut s, &fixed.id).text.unwrap().auto_resize, AutoResize::Height);
    let u = update(&mut s, json!({"id":fixed.id,"w":200,"h":200,"text":{"auto_resize":"fixed"}})).unwrap();
    assert_eq!((u.bounds.w, u.bounds.h), (200.0, 200.0));
    valid(&s);
    // The file keeps the modes.
    s.save().unwrap();
    let back = rf_io::load_document(s.path()).unwrap();
    assert_eq!(&back, s.doc());
}
