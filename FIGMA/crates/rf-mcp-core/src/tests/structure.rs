use super::*;

#[test]
fn frames_nest_and_report_clip_constraints_and_radii() {
    let mut s = session();
    let a = artboard(&mut s);
    assert_eq!(info(&mut s, &a).clips_content, Some(true));
    let f = create(&mut s, json!({"kind":"frame","parent":a,"x":100,"y":100,"w":200,"h":100,
        "corner_radius":8,"clips_content":false,"constraints":{"horizontal":"left_right"}})).unwrap();
    assert_eq!(f.parent, a, "a frame inside a frame");
    let n = info(&mut s, &f.id);
    assert_eq!((n.kind.as_str(), n.corner_radius, n.clips_content), ("frame", Some([8.0; 4]), Some(false)));
    assert_eq!(n.constraints, Some(ConstraintsIo { horizontal: Some(HConstraint::LeftRight), vertical: Some(VConstraint::Top) }));
    // A frame inside the nested frame.
    let g = create(&mut s, json!({"kind":"frame","parent":f.id,"x":110,"y":110,"w":20,"h":20})).unwrap();
    assert_eq!(g.parent, f.id);
    assert_eq!(info(&mut s, &g.id).corner_radius, Some([0.0; 4]), "square until set");
    let r = rect(&mut s, 10.0, 10.0);
    let ri = info(&mut s, &r);
    assert_eq!((ri.clips_content, ri.constraints.unwrap().vertical), (None, Some(VConstraint::Top)));
    // Updates: one axis keeps the other.
    update(&mut s, json!({"id":f.id,"constraints":{"vertical":"scale"},"clips_content":true,"corner_radius":4})).unwrap();
    let n = info(&mut s, &f.id);
    assert_eq!(n.constraints, Some(ConstraintsIo { horizontal: Some(HConstraint::LeftRight), vertical: Some(VConstraint::Scale) }));
    assert_eq!((n.clips_content, n.corner_radius), (Some(true), Some([4.0; 4])));
    assert_eq!(undo(&mut s, 1).done, 1);
    assert_eq!(info(&mut s, &f.id).clips_content, Some(false), "the update was one step");
}

#[test]
fn resizing_a_frame_moves_its_children_by_their_constraints() {
    let mut s = session();
    let a = artboard(&mut s);
    let f = create(&mut s, json!({"kind":"frame","parent":a,"x":0,"y":0,"w":200,"h":100})).unwrap().id;
    let r = create(&mut s, json!({"kind":"rect","parent":f,"x":150,"y":10,"w":40,"h":20,
        "constraints":{"horizontal":"right","vertical":"top_bottom"}})).unwrap().id;
    update(&mut s, json!({"id":f,"w":300,"h":150})).unwrap();
    let n = info(&mut s, &r);
    assert_eq!((n.x, n.y, n.w, n.h), (250.0, 10.0, 40.0, 70.0));
    assert_eq!(undo(&mut s, 1).done, 1);
    let n = info(&mut s, &r);
    assert_eq!((n.x, n.y, n.w, n.h), (150.0, 10.0, 40.0, 20.0), "frame and child in one step");
}

#[test]
fn structure_fields_are_checked() {
    let mut s = session();
    let r = rect(&mut s, 10.0, 10.0);
    let before = snapshot(&s);
    let res = s.create(&serde_json::from_value(json!({"kind":"rect","x":0,"y":0,"w":10,"h":10,"clips_content":true})).unwrap());
    rejected(&s, &before, res, "frame only");
    let res = s.update(&serde_json::from_value(json!({"id":r,"clips_content":false})).unwrap());
    rejected(&s, &before, res, "frame only");
    for bad in [json!({"id":r,"constraints":{"horizontal":"top"}}), json!({"id":r,"constraints":{"h":"left"}})] {
        assert!(serde_json::from_value::<UpdateParams>(bad.clone()).is_err(), "{bad}");
    }
}

#[test]
fn render_clips_frame_content() {
    let mut s = session();
    let a = artboard(&mut s);
    let f = create(&mut s, json!({"kind":"frame","parent":a,"x":100,"y":100,"w":50,"h":50,"fill":"#0000FF"})).unwrap().id;
    create(&mut s, json!({"kind":"rect","parent":f,"x":130,"y":110,"w":40,"h":20,"fill":"#FF0000"})).unwrap();
    let px_at = |s: &mut Session, x: u32, y: u32| {
        let img = s.render(&RenderParams { node: Some(a.clone()), scale: Some(1.0) })?;
        let (w, _, px) = png_pixels(&img.png);
        let i = ((y * w + x) * 4) as usize;
        Ok::<[u8; 3], ToolError>([px[i], px[i + 1], px[i + 2]])
    };
    let inside = match px_at(&mut s, 140, 120) {
        Ok(p) => p,
        Err(e) if e.message.contains("adapter") || e.message.contains("GPU") => {
            println!("SKIPPED: render clip checks: {e}");
            return;
        }
        Err(e) => panic!("{e}"),
    };
    assert_eq!(inside, [255, 0, 0]);
    assert_eq!(px_at(&mut s, 160, 120).unwrap(), [255, 255, 255], "clipped: the artboard shows");
    update(&mut s, json!({"id":f,"clips_content":false})).unwrap();
    assert_eq!(px_at(&mut s, 160, 120).unwrap(), [255, 0, 0], "clip off: the overflow shows");
}
