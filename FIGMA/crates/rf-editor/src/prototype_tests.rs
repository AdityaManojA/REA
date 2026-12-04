//! Prototyping edits: interactions, destinations, scrolling, flows, settings, copies.

use kurbo::{Point, Rect, Size, Vec2};
use rf_model::{
    Branch, ComponentLink, Expr, NewNode, OverlaySettings, PresentSettings, ScrollBehavior,
    TransitionKind, VarKind,
};

use super::*;
use crate::ShapeKind;

fn frame(e: &mut Editor, x: f64) -> NodeId {
    e.add_frame(Rect::new(x, 0.0, x + 100.0, 100.0)).unwrap()
}

/// Two screens on the page and a button inside the first: (editor, screen a, screen b, button).
fn screens() -> (Editor, NodeId, NodeId, NodeId) {
    let mut e = Editor::new(Document::new(1));
    let a = frame(&mut e, 0.0);
    let b = frame(&mut e, 200.0);
    let button = e
        .add_shape(ShapeKind::Rectangle, Rect::new(10.0, 10.0, 30.0, 30.0))
        .unwrap();
    assert_eq!(e.doc().get(button).unwrap().parent, Some(a));
    (e, a, b, button)
}

fn nav(to: NodeId) -> Interaction {
    Interaction {
        trigger: Trigger::Click,
        actions: vec![Action::Navigate {
            to,
            transition: Transition::default(),
            preserve_scroll: false,
        }],
    }
}

fn interactions(e: &Editor, id: NodeId) -> Vec<Interaction> {
    e.doc().get(id).unwrap().proto.interactions.clone()
}

#[test]
fn interactions_are_added_edited_reordered_and_removed_as_undo_steps() {
    let (mut e, a, b, button) = screens();
    assert_eq!(e.add_interaction(button, nav(b)), Ok(0));
    let mut hover = nav(a);
    hover.trigger = Trigger::Hover;
    assert_eq!(e.add_interaction(button, hover.clone()), Ok(1));
    assert_eq!(e.move_interaction(button, 1, 0), Ok(true));
    assert_eq!(interactions(&e, button), vec![hover.clone(), nav(b)]);
    let mut slow = nav(b);
    let Action::Navigate { transition, .. } = &mut slow.actions[0] else {
        unreachable!()
    };
    (transition.kind, transition.duration_ms) = (TransitionKind::Dissolve, 500);
    assert_eq!(e.set_interaction(button, 1, slow.clone()), Ok(true));
    assert_eq!(
        e.set_interaction(button, 1, slow.clone()),
        Ok(false),
        "unchanged: no step"
    );
    assert_eq!(e.remove_interaction(button, 0), Ok(true));
    assert_eq!(interactions(&e, button), vec![slow]);
    assert_eq!(e.remove_interaction(button, 3), Err(ProtoError::BadIndex));
    for _ in 0..5 {
        assert!(e.undo());
    }
    assert!(
        e.doc().get(button).unwrap().proto.is_empty(),
        "five steps, all undone"
    );
    assert!(e.redo());
    assert_eq!(interactions(&e, button), vec![nav(b)]);
}

#[test]
fn destinations_are_checked() {
    let (mut e, a, b, button) = screens();
    assert_eq!(
        e.add_interaction(button, nav(button)),
        Err(ProtoError::NotTopLevelFrame)
    );
    assert_eq!(
        e.add_interaction(button, nav(NodeId { session: 9, seq: 9 })),
        Err(ProtoError::NotTopLevelFrame),
        "unknown id"
    );
    // A frame on another page.
    let page2 = e.add_page(None).unwrap();
    let other = frame(&mut e, 0.0);
    e.set_current_page(e.doc().first_page());
    assert_eq!(e.doc().get(other).unwrap().parent, Some(page2));
    assert_eq!(
        e.add_interaction(button, nav(other)),
        Err(ProtoError::NotTopLevelFrame)
    );
    // Overlays: top-level frames too.
    let open = |to| Interaction {
        trigger: Trigger::Click,
        actions: vec![Action::OpenOverlay {
            to,
            transition: Transition::default(),
            overlay: OverlaySettings::default(),
        }],
    };
    assert!(e.add_interaction(button, open(b)).is_ok());
    assert_eq!(
        e.add_interaction(button, open(button)),
        Err(ProtoError::NotTopLevelFrame)
    );
    // Scroll to: inside a scrolling frame.
    let scroll = Interaction {
        trigger: Trigger::Click,
        actions: vec![Action::ScrollTo {
            to: button,
            transition: Transition::default(),
            offset: [0.0, 0.0],
        }],
    };
    assert_eq!(
        e.add_interaction(b, scroll.clone()),
        Err(ProtoError::NotScrollable)
    );
    assert_eq!(e.set_overflow(&[a], Overflow::Vertical), Ok(true));
    assert!(e.add_interaction(b, scroll).is_ok());
    // Links, keys, expressions, variables.
    let link = |url: &str| Interaction {
        trigger: Trigger::Key {
            key: "Shift+L".into(),
        },
        actions: vec![Action::OpenLink { url: url.into() }],
    };
    assert!(e
        .add_interaction(button, link("https://example.com"))
        .is_ok());
    assert_eq!(
        e.add_interaction(button, link("file:///x")),
        Err(ProtoError::Invalid)
    );
    let (col, mode) = e.create_collection("Theme").unwrap();
    let var = e
        .create_variable(col, "count", VarKind::Number, None)
        .unwrap();
    let set = |value: &str| Interaction {
        trigger: Trigger::Click,
        actions: vec![
            Action::SetVariable {
                variable: var,
                value: Expr(value.into()),
            },
            Action::SetVariableMode {
                collection: col,
                mode,
            },
        ],
    };
    assert!(e.add_interaction(button, set("count + 1")).is_ok());
    assert_eq!(
        e.add_interaction(button, set(" ")),
        Err(ProtoError::Invalid)
    );
    let bad_mode = Interaction {
        trigger: Trigger::Click,
        actions: vec![Action::SetVariableMode {
            collection: col,
            mode: ModeIdOf(var),
        }],
    };
    assert_eq!(
        e.add_interaction(button, bad_mode),
        Err(ProtoError::UnknownMode)
    );
    let cond = Interaction {
        trigger: Trigger::Click,
        actions: vec![Action::Conditional {
            branches: vec![
                Branch {
                    condition: Some(Expr("count > 1".into())),
                    actions: vec![nav(b).actions[0].clone()],
                },
                Branch {
                    condition: None,
                    actions: vec![Action::OpenLink {
                        url: "http://x.y".into(),
                    }],
                },
            ],
        }],
    };
    assert!(e.add_interaction(button, cond.clone()).is_ok());
    assert_eq!(destinations(&cond), vec![b]);
}

#[allow(non_snake_case)]
fn ModeIdOf(v: rf_model::VariableId) -> rf_model::ModeId {
    rf_model::ModeId(v.0)
}

#[test]
fn change_to_goes_to_another_variant_of_the_set() {
    let mut doc = Document::new(1);
    let page = doc.first_page();
    let set = doc
        .insert(
            page,
            0,
            NewNode::new(NodeKind::Frame, "Button", Size::new(300.0, 100.0)),
        )
        .unwrap();
    let variant = |doc: &mut Document, name: &str| {
        let v = doc
            .insert(
                set,
                doc.children(set).len(),
                NewNode::new(NodeKind::Frame, name, Size::new(80.0, 30.0)),
            )
            .unwrap();
        doc.get_mut(v).unwrap().link = Some(ComponentLink::Main);
        v
    };
    let rest = variant(&mut doc, "State=Rest");
    let hover = variant(&mut doc, "State=Hover");
    let label = doc
        .insert(
            rest,
            0,
            NewNode::new(NodeKind::RoundedRectangle, "Bg", Size::new(10.0, 10.0)),
        )
        .unwrap();
    let screen = doc
        .insert(
            page,
            1,
            NewNode::new(NodeKind::Frame, "Screen", Size::new(100.0, 100.0)),
        )
        .unwrap();
    let mut e = Editor::new(doc);
    assert_eq!(change_to_targets(e.doc(), label), vec![hover]);
    assert_eq!(
        connection_to(e.doc(), label, hover).actions[0],
        Action::ChangeTo {
            to: hover,
            transition: Transition::default()
        }
    );
    assert_eq!(e.connect(label, hover), Ok(0));
    assert_eq!(e.connect(rest, screen), Ok(0), "another frame: navigate");
    let change = |to| Interaction {
        trigger: Trigger::Hover,
        actions: vec![Action::ChangeTo {
            to,
            transition: Transition::default(),
        }],
    };
    assert_eq!(
        e.add_interaction(label, change(rest)),
        Err(ProtoError::NotVariant),
        "its own variant"
    );
    assert_eq!(
        e.add_interaction(screen, change(hover)),
        Err(ProtoError::NotVariant),
        "not in a set"
    );
    // An instance of a variant changes to the set's others too.
    let inst = e.create_instance(rest, Point::new(0.0, 300.0)).unwrap();
    assert_eq!(change_to_targets(e.doc(), inst), vec![hover]);
    assert!(e.add_interaction(inst, change(hover)).is_ok());
}

#[test]
fn connections_are_retargeted_and_removed() {
    let (mut e, a, b, button) = screens();
    let c = frame(&mut e, 400.0);
    e.connect(button, b).unwrap();
    assert_eq!(e.set_connection(button, 0, 0, Some(c)), Ok(true));
    assert_eq!(destinations(&interactions(&e, button)[0]), vec![c]);
    assert_eq!(
        e.set_connection(button, 0, 0, Some(button)),
        Err(ProtoError::NotTopLevelFrame)
    );
    assert_eq!(
        e.set_connection(button, 0, 1, Some(a)),
        Err(ProtoError::BadIndex)
    );
    assert_eq!(e.set_connection(button, 0, 0, None), Ok(true));
    assert!(
        interactions(&e, button).is_empty(),
        "no action left: the interaction goes too"
    );
}

#[test]
fn deleting_a_destination_keeps_the_interaction_and_drops_flows_starting_there() {
    let (mut e, a, b, button) = screens();
    let page = e.current_page();
    e.add_interaction(button, nav(b)).unwrap();
    assert_eq!(e.add_flow(page, b, None), Ok(0));
    assert_eq!(e.add_flow(page, a, Some("Sign up".into())), Ok(1));
    assert_eq!(e.flows(page)[0].name, "Flow 1");
    e.select_ids(&[b], false);
    e.delete_selection();
    assert_eq!(
        interactions(&e, button),
        vec![nav(b)],
        "kept, shown as missing"
    );
    assert_eq!(
        e.flows(page)
            .iter()
            .map(|f| f.name.as_str())
            .collect::<Vec<_>>(),
        ["Sign up"]
    );
    // The rest of the interaction can still be edited; a new missing destination cannot.
    let mut hover = nav(b);
    hover.trigger = Trigger::Hover;
    assert_eq!(e.set_interaction(button, 0, hover), Ok(true));
    assert_eq!(
        e.add_interaction(a, nav(b)),
        Err(ProtoError::NotTopLevelFrame)
    );
    e.undo();
    e.undo();
    assert_eq!(
        e.flows(page).len(),
        2,
        "undo brings the flow back with the frame"
    );
    assert!(e.doc().get(b).is_some());
}

#[test]
fn flows_and_presenter_settings() {
    let (mut e, a, b, button) = screens();
    let page = e.current_page();
    assert_eq!(e.add_flow(button, a, None), Err(ProtoError::NotAPage));
    assert_eq!(
        e.add_flow(page, button, None),
        Err(ProtoError::NotTopLevelFrame)
    );
    e.add_flow(page, a, None).unwrap();
    assert_eq!(e.add_flow(page, b, None), Ok(1));
    assert_eq!(e.flows(page)[1].name, "Flow 2");
    assert_eq!(e.rename_flow(page, 1, "Checkout".into()), Ok(true));
    assert_eq!(e.rename_flow(page, 1, " ".into()), Err(ProtoError::Invalid));
    assert_eq!(e.describe_flow(page, 1, "Pay and confirm".into()), Ok(true));
    assert_eq!(e.set_flow_start(page, 1, a), Ok(true));
    assert_eq!(e.set_flow_start(page, 5, a), Err(ProtoError::BadIndex));
    assert_eq!(e.remove_flow(page, 0), Ok(true));
    let f = &e.flows(page)[0];
    assert_eq!(
        (f.name.as_str(), f.start, f.description.as_str()),
        ("Checkout", a, "Pay and confirm")
    );
    let s = PresentSettings {
        device: Some("Phone".into()),
        background: None,
        hotspot_hints: false,
    };
    assert_eq!(e.set_present_settings(page, Some(s.clone())), Ok(true));
    assert_eq!(e.doc().get(page).unwrap().proto.settings, Some(s));
    // Overflow on frames, scroll behaviour on children of frames.
    assert_eq!(
        e.set_overflow(&[button], Overflow::Both),
        Err(ProtoError::NotAFrame)
    );
    assert_eq!(e.set_overflow(&[a, b], Overflow::Horizontal), Ok(true));
    assert_eq!(
        e.set_scroll_behavior(&[a], ScrollBehavior::Fixed),
        Err(ProtoError::NotInFrame)
    );
    assert_eq!(
        e.set_scroll_behavior(&[button], ScrollBehavior::Sticky),
        Ok(true)
    );
    assert!(e.undo());
    assert_eq!(
        e.doc().get(button).unwrap().proto.scroll,
        ScrollBehavior::Scrolls
    );
}

#[test]
fn copies_link_to_copies_inside_the_copied_set_and_keep_outside_links() {
    let (mut e, a, b, button) = screens();
    let back = e
        .add_shape(ShapeKind::Rectangle, Rect::new(210.0, 10.0, 230.0, 30.0))
        .unwrap();
    assert_eq!(e.doc().get(back).unwrap().parent, Some(b));
    e.add_interaction(button, nav(b)).unwrap();
    e.add_interaction(back, nav(a)).unwrap();
    // Both screens duplicated: the copies link to each other.
    e.select_ids(&[a, b], false);
    e.duplicate_selection();
    let copies = e.selection().to_vec();
    let (a2, b2) = (copies[0], copies[1]);
    let child = |e: &Editor, f: NodeId| e.doc().children(f)[0];
    assert_eq!(destinations(&interactions(&e, child(&e, a2))[0]), vec![b2]);
    assert_eq!(destinations(&interactions(&e, child(&e, b2))[0]), vec![a2]);
    // One screen copied and pasted: its link to the other stays.
    e.select_ids(&[a], false);
    let clip = e.copy_selection().unwrap();
    let pasted = e.paste(&clip, Vec2::new(0.0, 500.0));
    assert_eq!(
        destinations(&interactions(&e, child(&e, pasted[0]))[0]),
        vec![b]
    );
    // A duplicated page keeps its flows on its own copies.
    let page = e.current_page();
    e.add_flow(page, a, None).unwrap();
    let copy = e.duplicate_page(page).unwrap();
    let start = e.flows(copy)[0].start;
    assert_ne!(start, a);
    assert_eq!(e.doc().get(start).unwrap().parent, Some(copy));
}

#[test]
fn set_variable_actions_follow_their_collection_through_copy_and_paste() {
    let (mut e, _, _, button) = screens();
    let (col, _) = e.create_collection("State").unwrap();
    let var = e
        .create_variable(col, "open", VarKind::Boolean, None)
        .unwrap();
    let set = Interaction {
        trigger: Trigger::Click,
        actions: vec![Action::SetVariable {
            variable: var,
            value: Expr("not open".into()),
        }],
    };
    e.add_interaction(button, set).unwrap();
    e.select_ids(&[button], false);
    let clip = e.copy_selection().unwrap();
    let mut other = Editor::new(Document::new(2));
    let pasted = other.paste(&clip, Vec2::ZERO);
    let Action::SetVariable { variable, .. } =
        interactions(&other, pasted[0])[0].actions[0].clone()
    else {
        panic!()
    };
    assert!(
        other.doc().data().variable(variable).is_some(),
        "the collection came along"
    );
}

#[test]
fn an_installed_checker_checks_expressions_and_their_kinds() {
    let (mut e, _, _, button) = screens();
    // A stand-in for the presenter's checker: ">" gives true/false, "(" does not parse.
    e.set_expr_check(std::sync::Arc::new(|text: &str, _: &Document| {
        if text.contains('(') {
            Err("unclosed parenthesis".into())
        } else if text.contains('>') {
            Ok(VarKind::Boolean)
        } else {
            Ok(VarKind::Number)
        }
    }));
    let (col, _) = e.create_collection("C").unwrap();
    let var = e
        .create_variable(col, "count", VarKind::Number, None)
        .unwrap();
    let set = |value: &str| Interaction {
        trigger: Trigger::Click,
        actions: vec![Action::SetVariable {
            variable: var,
            value: Expr(value.into()),
        }],
    };
    assert!(e.add_interaction(button, set("count + 1")).is_ok());
    assert_eq!(
        e.add_interaction(button, set("(count")),
        Err(ProtoError::Expression("unclosed parenthesis".into()))
    );
    assert!(
        matches!(
            e.add_interaction(button, set("count > 1")),
            Err(ProtoError::Expression(_))
        ),
        "wrong kind"
    );
    let when = |c: &str| Interaction {
        trigger: Trigger::Click,
        actions: vec![Action::Conditional {
            branches: vec![Branch {
                condition: Some(Expr(c.into())),
                actions: vec![],
            }],
        }],
    };
    assert!(e.add_interaction(button, when("count > 1")).is_ok());
    assert!(
        e.add_interaction(button, when("count")).is_err(),
        "a condition is true or false"
    );
}
