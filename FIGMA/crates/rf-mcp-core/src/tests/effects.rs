use super::*;

#[test]
fn effects_are_set_reported_and_rendered() {
    let mut s = session();
    let c = create(
        &mut s,
        json!({"kind":"ellipse","x":0,"y":0,"w":40,"h":40,"fill":"#0000FF",
               "effects":[{"type":"drop_shadow","color":"#FF0000","x":0,"y":30,"blur":0},{"type":"background_blur","blur":8}]}),
    )
    .unwrap();
    let n = info(&mut s, &c.id);
    assert_eq!(n.effects.len(), 2);
    let e = &n.effects[0];
    assert_eq!((e.kind, e.color.as_deref(), e.x, e.y, e.blur, e.spread, e.show_behind), (EffectType::DropShadow, Some("#FF0000"), Some(0.0), Some(30.0), Some(0.0), Some(0.0), Some(false)));
    assert_eq!((n.effects[1].kind, n.effects[1].blur, n.effects[1].color.as_deref()), (EffectType::BackgroundBlur, Some(8.0), None));
    // What get reports, update accepts back unchanged.
    let back = serde_json::to_value(&n.effects).unwrap();
    let u = update(&mut s, json!({"id":c.id,"effects":back})).unwrap();
    assert!(!u.changed);
    // The render region holds the shadow, and the shadow is drawn there.
    match s.render(&RenderParams { node: Some(c.id.clone()), scale: Some(1.0) }) {
        Err(e) if e.message.contains("adapter") || e.message.contains("GPU") => println!("SKIPPED: {e}"),
        r => {
            let img = r.unwrap();
            assert_eq!(img.bounds, Bounds { x: 0.0, y: 0.0, w: 40.0, h: 70.0 });
            let (w, _, px) = png_pixels(&img.png);
            let at = |x: u32, y: u32| px[((y * w + x) * 4) as usize..((y * w + x) * 4 + 4) as usize].to_vec();
            assert_eq!(at(20, 60), [255, 0, 0, 255], "the shadow");
            assert_eq!(at(20, 20), [0, 0, 255, 255], "the ellipse");
        }
    }
    // Replacing is one undo step; [] removes them.
    update(&mut s, json!({"id":c.id,"effects":[]})).unwrap();
    assert!(info(&mut s, &c.id).effects.is_empty());
    undo(&mut s, 1);
    assert_eq!(info(&mut s, &c.id).effects.len(), 2);
}

#[test]
fn bad_effects_are_rejected() {
    let mut s = session();
    let id = rect(&mut s, 0.0, 0.0);
    let before = snapshot(&s);
    let r = update(&mut s, json!({"id":id,"effects":[{"type":"layer_blur","blur":300}]}));
    rejected(&s, &before, r, "blur");
    let r = update(&mut s, json!({"id":id,"effects":[{"type":"layer_blur","x":3}]}));
    rejected(&s, &before, r, "shadows only");
    let r = update(&mut s, json!({"id":id,"effects":[{"type":"inner_shadow","show_behind":true}]}));
    rejected(&s, &before, r, "drop_shadow only");
    let r = update(&mut s, json!({"id":id,"effects":[{"type":"drop_shadow","color":"red"}]}));
    rejected(&s, &before, r, "colour");
    let r = update(&mut s, json!({"id":id,"effects":[{"type":"drop_shadow","spread":-2000}]}));
    rejected(&s, &before, r, "spread");
    let nine: Vec<_> = (0..9).map(|_| json!({"type":"layer_blur"})).collect();
    let r = update(&mut s, json!({"id":id,"effects":nine}));
    rejected(&s, &before, r, "at most 8");
    assert!(serde_json::from_value::<UpdateParams>(json!({"id":id,"effects":[{"type":"glow"}]})).is_err());
    assert!(serde_json::from_value::<UpdateParams>(json!({"id":id,"effects":[{"type":"layer_blur","opacity":1}]})).is_err());
}
