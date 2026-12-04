//! Prototype data (wave 6) in .rf files: saved, loaded back, checked on load; files without
//! it are written byte for byte as before.

use kurbo::Size;
use rf_model::{
    Document, Flow, Interaction, NewNode, NodeKind, Overflow, PresentSettings, ProtoAction,
    ScrollBehavior, Transition, Trigger,
};

#[test]
fn prototype_data_round_trips_and_invalid_data_is_refused() {
    let mut doc = Document::new(1);
    let page = doc.first_page();
    let a = doc
        .insert(
            page,
            0,
            NewNode::new(NodeKind::Frame, "A", Size::new(100.0, 100.0)),
        )
        .unwrap();
    let b = doc
        .insert(
            page,
            1,
            NewNode::new(NodeKind::Frame, "B", Size::new(100.0, 100.0)),
        )
        .unwrap();
    let button = doc
        .insert(
            a,
            0,
            NewNode::new(NodeKind::RoundedRectangle, "Go", Size::new(10.0, 10.0)),
        )
        .unwrap();
    let plain = crate::document_to_string(&doc).unwrap();
    assert!(!plain.contains("proto"), "nothing written when empty");
    doc.get_mut(button)
        .unwrap()
        .proto
        .interactions
        .push(Interaction {
            trigger: Trigger::Key {
                key: "Shift+K".into(),
            },
            actions: vec![
                ProtoAction::Navigate {
                    to: b,
                    transition: Transition::default(),
                    preserve_scroll: true,
                },
                ProtoAction::OpenLink {
                    url: "https://example.com/help".into(),
                },
            ],
        });
    doc.get_mut(button).unwrap().proto.scroll = ScrollBehavior::Fixed;
    doc.get_mut(a).unwrap().proto.overflow = Overflow::Vertical;
    let p = &mut doc.get_mut(page).unwrap().proto;
    p.flows.push(Flow {
        name: "Main".into(),
        start: a,
        description: "From the start".into(),
    });
    p.settings = Some(PresentSettings {
        device: Some("Phone".into()),
        background: None,
        hotspot_hints: true,
    });
    let text = crate::document_to_string(&doc).unwrap();
    let back = crate::document_from_str(&text).unwrap();
    for id in [page, a, button] {
        assert_eq!(back.get(id).unwrap().proto, doc.get(id).unwrap().proto);
    }
    assert_eq!(
        crate::document_to_string(&back).unwrap(),
        text,
        "byte-exact again"
    );
    let bad_link = text.replace("https://example.com/help", "javascript:alert(1)");
    assert!(crate::document_from_str(&bad_link).is_err());
    let bad_key = text.replace("Shift+K", "Shift+");
    assert!(crate::document_from_str(&bad_key).is_err());
    let bad_flow = text.replace("\"Main\"", "\"  \"");
    assert!(crate::document_from_str(&bad_flow).is_err());
    // A missing destination is not an error: it is skipped when played.
    let mut gone = doc.clone();
    gone.remove(b).unwrap();
    assert!(crate::document_from_str(&crate::document_to_string(&gone).unwrap()).is_ok());
}
