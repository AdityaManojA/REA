use std::sync::Arc;

use kurbo::{Affine, Point, Size, Vec2};
use rf_editor::Editor;
use rf_model::{
    BindField, Branch, Color, ComponentLink, Direction, Document, Easing, Expr, Flow, Interaction,
    NewNode, NodeId, NodeKind, NodeProps, Overflow, OverlayPosition, OverlaySettings, Paint,
    ProtoAction as Action, ScrollBehavior, TextProps, Transition, TransitionKind, Trigger, VarKind,
    VarValue,
};

use super::*;

const WHITE: Color = Color {
    r: 1.0,
    g: 1.0,
    b: 1.0,
    a: 1.0,
};
const RED: Color = Color {
    r: 1.0,
    g: 0.0,
    b: 0.0,
    a: 1.0,
};

#[allow(clippy::too_many_arguments)]
fn add(
    doc: &mut Document,
    parent: NodeId,
    kind: NodeKind,
    name: &str,
    x: f64,
    y: f64,
    w: f64,
    h: f64,
) -> NodeId {
    let mut n = NewNode::new(kind, name, Size::new(w, h));
    n.transform = Affine::translate((x, y));
    n.fills = vec![Paint::Solid(WHITE)];
    let i = doc.children(parent).len();
    doc.insert(parent, i, n).unwrap()
}

fn frame(doc: &mut Document, parent: NodeId, name: &str, x: f64, y: f64, w: f64, h: f64) -> NodeId {
    add(doc, parent, NodeKind::Frame, name, x, y, w, h)
}

fn rect(doc: &mut Document, parent: NodeId, name: &str, x: f64, y: f64, w: f64, h: f64) -> NodeId {
    add(doc, parent, NodeKind::RoundedRectangle, name, x, y, w, h)
}

fn on(doc: &mut Document, id: NodeId, trigger: Trigger, actions: Vec<Action>) {
    doc.get_mut(id)
        .unwrap()
        .proto
        .interactions
        .push(Interaction { trigger, actions });
}

fn t(kind: TransitionKind, ms: u32) -> Transition {
    Transition {
        kind,
        duration_ms: ms,
        easing: Easing::Linear,
        direction: Direction::Left,
    }
}

fn nav(to: NodeId) -> Action {
    Action::Navigate {
        to,
        transition: Transition::default(),
        preserve_scroll: false,
    }
}

fn measure() -> rf_editor::TextMeasure {
    Arc::new(|p: &TextProps, _| Size::new(p.content.chars().count() as f64 * 10.0, 20.0))
}

/// Screens A (at 0,0) and B (at 1000,0), 400×800, on one page.
fn two_screens() -> (Document, NodeId, NodeId, NodeId) {
    let mut doc = Document::new(1);
    let page = doc.first_page();
    let a = frame(&mut doc, page, "A", 0.0, 0.0, 400.0, 800.0);
    let b = frame(&mut doc, page, "B", 1000.0, 0.0, 400.0, 800.0);
    (doc, page, a, b)
}

fn play(doc: &Document, page: NodeId, start: NodeId) -> Player {
    Player::new(doc, page, start, Some(measure())).unwrap()
}

#[test]
fn the_start_is_the_chosen_frame_else_the_first_flow_else_the_first_frame() {
    let (mut doc, page, a, b) = two_screens();
    let inner = rect(&mut doc, a, "r", 0.0, 0.0, 10.0, 10.0);
    assert_eq!(start_of(&doc, page, None), Some(a));
    assert_eq!(start_of(&doc, page, Some(b)), Some(b));
    assert_eq!(
        start_of(&doc, page, Some(inner)),
        Some(a),
        "not a top-level frame"
    );
    doc.get_mut(page).unwrap().proto.flows.push(Flow {
        name: "F".into(),
        start: b,
        description: String::new(),
    });
    assert_eq!(start_of(&doc, page, None), Some(b));
    assert!(Player::new(&doc, page, inner, None).is_err());
}

#[test]
fn click_navigates_back_returns_and_restart_starts_over() {
    let (mut doc, page, a, b) = two_screens();
    let btn = rect(&mut doc, a, "Next", 10.0, 10.0, 100.0, 40.0);
    on(
        &mut doc,
        btn,
        Trigger::Click,
        vec![Action::Navigate {
            to: b,
            transition: t(TransitionKind::Push, 300),
            preserve_scroll: false,
        }],
    );
    let back = rect(&mut doc, b, "Back", 10.0, 10.0, 100.0, 40.0);
    on(&mut doc, back, Trigger::Click, vec![Action::Back]);
    let mut p = play(&doc, page, a);
    p.click(Point::new(500.0, 500.0));
    assert_eq!(p.screen(), a, "outside the screen: nothing");
    p.click(Point::new(20.0, 20.0));
    assert_eq!(p.screen(), b);
    assert_eq!(p.history().len(), 1);
    assert!(p.is_animating());
    // Half way through a push left both screens are drawn, shifted by half a screen.
    p.advance(150.0);
    let f = p.frame(&[]);
    let xs: Vec<f64> = f
        .doc
        .children(f.page)
        .iter()
        .map(|c| f.doc.get(*c).unwrap().transform.translation().x)
        .collect();
    assert_eq!(xs, vec![-200.0, 200.0]);
    p.advance(200.0);
    assert!(!p.is_animating());
    // Back plays the push the other way.
    p.click(Point::new(20.0, 20.0));
    assert_eq!(p.screen(), a);
    p.advance(100.0);
    let f = p.frame(&[]);
    let xs: Vec<f64> = f
        .doc
        .children(f.page)
        .iter()
        .map(|c| f.doc.get(*c).unwrap().transform.translation().x)
        .collect();
    assert!(
        (xs[0] + 400.0 * (2.0 / 3.0)).abs() < 1e-6 && (xs[1] - 400.0 / 3.0).abs() < 1e-6,
        "{xs:?}"
    );
    p.advance(1000.0);
    p.click(Point::new(20.0, 20.0));
    p.restart();
    assert_eq!((p.screen(), p.history().len()), (a, 0));
}

#[test]
fn the_top_most_matching_layer_wins_and_others_let_input_through() {
    let (mut doc, page, a, b) = two_screens();
    let c = frame(&mut doc, page, "C", 2000.0, 0.0, 400.0, 800.0);
    let card = frame(&mut doc, a, "Card", 0.0, 0.0, 200.0, 200.0);
    let icon = rect(&mut doc, card, "Icon", 10.0, 10.0, 50.0, 50.0);
    let label = rect(&mut doc, card, "Label", 100.0, 10.0, 50.0, 50.0);
    let hidden = rect(&mut doc, card, "Hidden", 10.0, 100.0, 50.0, 50.0);
    // Sticks out of the clipping card: the part outside is not a hotspot.
    let wide = rect(&mut doc, card, "Wide", 150.0, 150.0, 200.0, 40.0);
    doc.get_mut(hidden).unwrap().visible = false;
    on(&mut doc, card, Trigger::Click, vec![nav(b)]);
    on(&mut doc, icon, Trigger::Click, vec![nav(c)]);
    on(&mut doc, hidden, Trigger::Click, vec![nav(c)]);
    on(&mut doc, wide, Trigger::Click, vec![nav(c)]);
    let _ = label;
    let go = |doc: &Document, at: Point| {
        let mut p = play(doc, page, a);
        p.click(at);
        p.screen()
    };
    assert_eq!(go(&doc, Point::new(20.0, 20.0)), c, "the icon on top wins");
    assert_eq!(
        go(&doc, Point::new(110.0, 20.0)),
        b,
        "the label has no click: the card gets it"
    );
    assert_eq!(
        go(&doc, Point::new(20.0, 110.0)),
        b,
        "hidden layers are not hotspots"
    );
    assert_eq!(go(&doc, Point::new(160.0, 160.0)), c);
    assert_eq!(go(&doc, Point::new(300.0, 160.0)), a, "clipped away");
    // A missing destination is skipped silently.
    doc.remove(c).unwrap();
    assert_eq!(go(&doc, Point::new(20.0, 20.0)), a);
}

#[test]
fn overlays_open_in_place_close_outside_stack_and_go_with_navigation() {
    let (mut doc, page, a, b) = two_screens();
    let menu = frame(&mut doc, page, "Menu", 2000.0, 0.0, 200.0, 100.0);
    let sheet = frame(&mut doc, page, "Sheet", 3000.0, 0.0, 400.0, 300.0);
    let open = rect(&mut doc, a, "Open", 0.0, 0.0, 50.0, 50.0);
    let pin = rect(&mut doc, a, "Pin", 100.0, 600.0, 50.0, 50.0);
    let item = rect(&mut doc, menu, "Item", 0.0, 0.0, 200.0, 50.0);
    let close = rect(&mut doc, menu, "Close", 0.0, 50.0, 200.0, 50.0);
    let dim = Some(Color {
        r: 0.0,
        g: 0.0,
        b: 0.0,
        a: 0.5,
    });
    on(
        &mut doc,
        open,
        Trigger::Click,
        vec![Action::OpenOverlay {
            to: menu,
            transition: t(TransitionKind::Dissolve, 200),
            overlay: OverlaySettings {
                background: dim,
                ..OverlaySettings::default()
            },
        }],
    );
    let manual = OverlaySettings {
        position: OverlayPosition::Manual {
            offset: [0.0, -100.0],
        },
        close_on_outside: false,
        background: None,
    };
    on(
        &mut doc,
        pin,
        Trigger::Click,
        vec![Action::OpenOverlay {
            to: menu,
            transition: Transition::default(),
            overlay: manual,
        }],
    );
    on(
        &mut doc,
        item,
        Trigger::Click,
        vec![Action::OpenOverlay {
            to: sheet,
            transition: Transition::default(),
            overlay: OverlaySettings {
                position: OverlayPosition::BottomCenter,
                ..OverlaySettings::default()
            },
        }],
    );
    on(&mut doc, close, Trigger::Click, vec![Action::CloseOverlay]);
    let mut p = play(&doc, page, a);
    p.click(Point::new(10.0, 10.0));
    assert_eq!(p.overlays().len(), 1);
    assert_eq!(p.overlays()[0].at, Vec2::new(100.0, 350.0), "centred");
    p.advance(100.0);
    // Half way: the background and the menu at half opacity.
    let f = p.frame(&[]);
    let kids: Vec<f32> = f
        .doc
        .children(f.page)
        .iter()
        .map(|c| f.doc.get(*c).unwrap().opacity)
        .collect();
    assert_eq!(
        kids,
        vec![1.0, 1.0, 0.5],
        "screen, background (its alpha fades), menu"
    );
    p.advance(200.0);
    // The menu covers the screen: its own layers take the click.
    p.click(Point::new(150.0, 370.0));
    assert_eq!(p.overlays().len(), 2);
    assert_eq!(p.overlays()[1].at, Vec2::new(0.0, 500.0), "bottom centre");
    // A click outside the top overlay closes it, and only it.
    p.click(Point::new(5.0, 5.0));
    assert_eq!(p.overlays().len(), 1);
    p.click(Point::new(150.0, 420.0));
    assert!(p.overlays().is_empty(), "close overlay");
    // Manual: from the layer that opened it; a click outside does not close it.
    p.click(Point::new(110.0, 610.0));
    assert_eq!(p.overlays()[0].at, Vec2::new(100.0, 500.0));
    p.click(Point::new(390.0, 10.0));
    assert_eq!(p.overlays().len(), 1);
    p.back();
    assert!(p.overlays().is_empty(), "back closes the top overlay first");
    // Navigating closes overlays.
    doc.get_mut(item).unwrap().proto.interactions.clear();
    on(&mut doc, item, Trigger::Click, vec![nav(b)]);
    let mut p = play(&doc, page, a);
    p.click(Point::new(10.0, 10.0));
    p.advance(500.0);
    p.click(Point::new(150.0, 370.0));
    assert_eq!((p.screen(), p.overlays().len()), (b, 0));
}

#[test]
fn swap_overlay_replaces_the_top_one() {
    let (mut doc, page, a, _) = two_screens();
    let one = frame(&mut doc, page, "One", 2000.0, 0.0, 200.0, 100.0);
    let two = frame(&mut doc, page, "Two", 3000.0, 0.0, 100.0, 100.0);
    on(
        &mut doc,
        a,
        Trigger::Key { key: "O".into() },
        vec![Action::OpenOverlay {
            to: one,
            transition: Transition::default(),
            overlay: OverlaySettings::default(),
        }],
    );
    on(
        &mut doc,
        one,
        Trigger::Key { key: "S".into() },
        vec![Action::SwapOverlay {
            to: two,
            transition: Transition::default(),
        }],
    );
    let mut p = play(&doc, page, a);
    assert!(p.key("o"));
    assert!(p.key("S"));
    assert_eq!(
        p.overlays()
            .iter()
            .map(|o| (o.frame, o.at))
            .collect::<Vec<_>>(),
        vec![(two, Vec2::new(150.0, 350.0))]
    );
}

#[test]
fn after_delay_counts_from_when_the_screen_or_overlay_appears() {
    let (mut doc, page, a, b) = two_screens();
    let toast = frame(&mut doc, page, "Toast", 2000.0, 0.0, 100.0, 50.0);
    on(
        &mut doc,
        a,
        Trigger::AfterDelay { delay_ms: 1000 },
        vec![Action::Navigate {
            to: b,
            transition: t(TransitionKind::Dissolve, 300),
            preserve_scroll: false,
        }],
    );
    on(
        &mut doc,
        b,
        Trigger::AfterDelay { delay_ms: 500 },
        vec![Action::OpenOverlay {
            to: toast,
            transition: Transition::default(),
            overlay: OverlaySettings::default(),
        }],
    );
    on(
        &mut doc,
        toast,
        Trigger::AfterDelay { delay_ms: 200 },
        vec![Action::CloseOverlay],
    );
    let mut p = play(&doc, page, a);
    assert_eq!(p.next_wake(), Some(1000.0));
    p.advance(999.0);
    assert_eq!(p.screen(), a);
    p.advance(1.0);
    assert_eq!(p.screen(), b);
    // B's timer starts once its 300 ms transition has played.
    p.advance(799.0);
    assert!(p.overlays().is_empty());
    p.advance(1.0);
    assert_eq!(p.overlays().len(), 1);
    p.advance(199.0);
    assert_eq!(p.overlays().len(), 1);
    p.advance(1.0);
    assert!(
        p.overlays().is_empty(),
        "the toast's timer counts from when it opened"
    );
    // Leaving a screen cancels its timers.
    let mut p = play(&doc, page, a);
    p.advance(1300.0);
    p.back();
    p.advance(10_000.0);
    assert_eq!(
        p.screen(),
        b,
        "A's timer ran again from its return; B's was cancelled when it left"
    );
}

#[test]
fn hover_and_press_revert_mouse_triggers_wait_their_delay() {
    let (mut doc, page, a, b) = two_screens();
    let tip = frame(&mut doc, page, "Tip", 2000.0, 0.0, 100.0, 50.0);
    let help = rect(&mut doc, a, "Help", 0.0, 0.0, 50.0, 50.0);
    let hold = rect(&mut doc, a, "Hold", 0.0, 100.0, 50.0, 50.0);
    let enter = rect(&mut doc, a, "Enter", 0.0, 200.0, 50.0, 50.0);
    on(
        &mut doc,
        help,
        Trigger::Hover,
        vec![Action::OpenOverlay {
            to: tip,
            transition: Transition::default(),
            overlay: OverlaySettings {
                position: OverlayPosition::TopRight,
                close_on_outside: false,
                background: None,
            },
        }],
    );
    on(&mut doc, hold, Trigger::Press, vec![nav(b)]);
    on(
        &mut doc,
        enter,
        Trigger::MouseEnter { delay_ms: 300 },
        vec![nav(b)],
    );
    let mut p = play(&doc, page, a);
    p.pointer_move(Point::new(10.0, 10.0));
    assert_eq!(p.overlays().len(), 1, "while hovering");
    p.pointer_move(Point::new(20.0, 20.0));
    assert_eq!(p.overlays().len(), 1);
    p.pointer_move(Point::new(200.0, 400.0));
    assert!(p.overlays().is_empty(), "reverts on leaving");
    p.pointer_move(Point::new(10.0, 110.0));
    p.pointer_down(Point::new(10.0, 110.0));
    assert_eq!(p.screen(), b, "while pressing");
    p.pointer_up(Point::new(10.0, 110.0));
    assert_eq!(p.screen(), a, "reverts on release");
    p.pointer_move(Point::new(10.0, 210.0));
    p.advance(299.0);
    assert_eq!(p.screen(), a);
    p.advance(1.0);
    assert_eq!(p.screen(), b, "mouse enter after its delay");
}

#[test]
fn key_triggers_match_their_key_or_combination() {
    let (mut doc, page, a, b) = two_screens();
    let c = frame(&mut doc, page, "C", 2000.0, 0.0, 400.0, 800.0);
    on(
        &mut doc,
        a,
        Trigger::Key {
            key: "Shift+K".into(),
        },
        vec![nav(b)],
    );
    on(
        &mut doc,
        a,
        Trigger::Key {
            key: "ArrowRight".into(),
        },
        vec![nav(c)],
    );
    let mut p = play(&doc, page, a);
    assert!(!p.key("K"), "K alone is not Shift+K");
    assert!(p.key("shift+k"));
    assert_eq!(p.screen(), b);
    let mut p = play(&doc, page, a);
    assert!(p.key("Right"));
    assert_eq!(p.screen(), c);
    assert_eq!(normalize_key("cmd+shift+ctrl+x"), "Ctrl+Shift+Meta+X");
    assert_eq!(normalize_key("esc"), "Escape");
}

/// A, with a 400×300 list scrolling vertically (content 900 tall), a fixed header and a
/// sticky bar at y 200.
fn scrolling() -> (Document, NodeId, NodeId, NodeId, NodeId, NodeId, NodeId) {
    let (mut doc, page, a, _) = two_screens();
    let list = frame(&mut doc, a, "List", 0.0, 100.0, 400.0, 300.0);
    doc.get_mut(list).unwrap().proto.overflow = Overflow::Vertical;
    let content = rect(&mut doc, list, "Content", 0.0, 0.0, 400.0, 900.0);
    let header = rect(&mut doc, list, "Header", 0.0, 0.0, 400.0, 40.0);
    doc.get_mut(header).unwrap().proto.scroll = ScrollBehavior::Fixed;
    let bar = rect(&mut doc, list, "Bar", 0.0, 200.0, 400.0, 20.0);
    doc.get_mut(bar).unwrap().proto.scroll = ScrollBehavior::Sticky;
    let end = rect(&mut doc, list, "End", 0.0, 800.0, 400.0, 50.0);
    (doc, page, a, list, content, header, end)
}

#[test]
fn scrolling_frames_scroll_with_fixed_and_sticky_layers() {
    let (doc, page, a, list, content, header, _) = scrolling();
    let mut p = play(&doc, page, a);
    assert!(p.wheel(Point::new(200.0, 200.0), Vec2::new(0.0, 250.0)));
    assert_eq!(p.scroll().get(&list), Some(&Vec2::new(0.0, 250.0)));
    assert!(
        !p.wheel(Point::new(200.0, 50.0), Vec2::new(0.0, 100.0)),
        "outside the list"
    );
    assert!(
        !p.wheel(Point::new(200.0, 200.0), Vec2::new(100.0, 0.0)),
        "it does not scroll sideways"
    );
    p.wheel(Point::new(200.0, 200.0), Vec2::new(0.0, 10_000.0));
    assert_eq!(
        p.scroll()[&list],
        Vec2::new(0.0, 600.0),
        "stops at the end of the content"
    );
    p.wheel(Point::new(200.0, 200.0), Vec2::new(0.0, -500.0));
    let d = p.display().doc.clone();
    let y = |name: &str| {
        d.children(d.first_page())
            .iter()
            .flat_map(|s| d.children(*s))
            .flat_map(|l| d.children(*l))
            .map(|c| d.get(*c).unwrap())
            .find(|n| n.name == name)
            .unwrap()
            .transform
            .translation()
            .y
    };
    assert_eq!(y("Content"), -100.0);
    assert_eq!(y("Header"), 0.0, "fixed stays");
    assert_eq!(y("Bar"), 100.0, "sticky still scrolls");
    p.wheel(Point::new(200.0, 200.0), Vec2::new(0.0, 200.0));
    let d = p.display().doc.clone();
    let list_kids: Vec<&str> = d
        .children(d.children(d.children(d.first_page())[0])[0])
        .iter()
        .map(|c| d.get(*c).unwrap().name.as_str())
        .collect();
    assert_eq!(
        list_kids,
        vec!["Content", "Bar", "End", "Header"],
        "fixed layers are drawn above the content"
    );
    let bar_y = d
        .children(d.children(d.children(d.first_page())[0])[0])
        .iter()
        .map(|c| d.get(*c).unwrap())
        .find(|n| n.name == "Bar")
        .unwrap()
        .transform
        .translation()
        .y;
    assert_eq!(bar_y, 0.0, "sticky stops at the edge");
    // Clicks meet the fixed header above the content.
    assert_eq!(p.display().hits(Point::new(10.0, 110.0))[0], header);
    assert_eq!(
        p.display().hits(Point::new(10.0, 300.0)).first(),
        Some(&content)
    );
    // Dragging scrolls too.
    let mut p = play(&doc, page, a);
    p.pointer_down(Point::new(200.0, 350.0));
    p.pointer_move(Point::new(200.0, 300.0));
    p.pointer_move(Point::new(200.0, 250.0));
    p.pointer_up(Point::new(200.0, 250.0));
    assert_eq!(p.scroll()[&list], Vec2::new(0.0, 100.0));
}

#[test]
fn scroll_to_brings_the_layer_in_less_its_offset_animated() {
    let (mut doc, page, a, list, _, _, end) = scrolling();
    on(
        &mut doc,
        a,
        Trigger::Key { key: "E".into() },
        vec![Action::ScrollTo {
            to: end,
            transition: t(TransitionKind::Dissolve, 100),
            offset: [0.0, 40.0],
        }],
    );
    let mut p = play(&doc, page, a);
    p.key("E");
    assert_eq!(
        p.scroll()[&list],
        Vec2::new(0.0, 600.0),
        "760 is past the end: clamped"
    );
    p.advance(50.0);
    let f = p.frame(&[]);
    let content = f.doc.children(f.doc.children(f.doc.children(f.page)[0])[0])[0];
    assert_eq!(
        f.doc.get(content).unwrap().transform.translation().y,
        -300.0,
        "half way"
    );
}

#[test]
fn navigating_resets_scroll_unless_it_preserves_it() {
    let (mut doc, page, a, list, ..) = scrolling();
    doc.get_mut(a).unwrap().proto.overflow = Overflow::Vertical;
    rect(&mut doc, a, "Tall", 0.0, 0.0, 10.0, 2000.0);
    let b = doc.children(page)[1];
    doc.get_mut(b).unwrap().proto.overflow = Overflow::Vertical;
    rect(&mut doc, b, "Tall", 0.0, 0.0, 10.0, 1000.0);
    on(&mut doc, a, Trigger::Key { key: "1".into() }, vec![nav(b)]);
    on(
        &mut doc,
        a,
        Trigger::Key { key: "2".into() },
        vec![Action::Navigate {
            to: b,
            transition: Transition::default(),
            preserve_scroll: true,
        }],
    );
    for (key, want) in [("1", None), ("2", Some(Vec2::new(0.0, 200.0)))] {
        let mut p = play(&doc, page, a);
        p.wheel(Point::new(200.0, 200.0), Vec2::new(0.0, 50.0));
        p.wheel(Point::new(200.0, 600.0), Vec2::new(0.0, 500.0));
        assert_eq!(p.scroll().get(&a), Some(&Vec2::new(0.0, 500.0)));
        assert!(p.scroll().contains_key(&list));
        p.key(key);
        assert_eq!(
            p.scroll().get(&b).copied(),
            want,
            "clamped to how far B scrolls"
        );
        p.back();
        assert_eq!(
            p.scroll().get(&a),
            Some(&Vec2::new(0.0, 500.0)),
            "back restores"
        );
    }
}

/// A "Count" collection with `count` (number, 1) and `label` (text), a "Theme" collection
/// (Light, Dark) with `tone` text "light" / "dark"; on A a hugging text bound to `label`.
fn variables() -> (
    Document,
    NodeId,
    NodeId,
    NodeId,
    rf_model::VariableId,
    rf_model::VariableId,
    rf_model::CollectionId,
    rf_model::ModeId,
) {
    let (mut doc, page, a, b) = two_screens();
    let text = {
        let mut n = NewNode::new(NodeKind::Text, "Label", Size::new(30.0, 20.0));
        n.props = NodeProps::Text(TextProps::new("one", 16.0));
        n.fills = vec![Paint::Solid(RED)];
        doc.insert(a, 0, n).unwrap()
    };
    let mut ed = Editor::new(doc);
    ed.set_text_measure(measure());
    let (c, _) = ed.create_collection("Count").unwrap();
    let count = ed
        .create_variable(c, "count", VarKind::Number, Some(VarValue::Number(1.0)))
        .unwrap();
    let label = ed
        .create_variable(
            c,
            "label",
            VarKind::String,
            Some(VarValue::String("one".into())),
        )
        .unwrap();
    let (theme, light) = ed.create_collection("Theme").unwrap();
    ed.rename_mode(theme, light, "Light").unwrap();
    let dark = ed.add_mode(theme, "Dark").unwrap();
    let tone = ed
        .create_variable(
            theme,
            "tone",
            VarKind::String,
            Some(VarValue::String("light".into())),
        )
        .unwrap();
    ed.set_variable_value(tone, dark, VarValue::String("dark".into()))
        .unwrap();
    ed.bind(&[text], BindField::TextContent, label).unwrap();
    let _ = b;
    (ed.doc().clone(), page, a, text, count, label, theme, dark)
}

#[test]
fn set_variable_conditionals_and_modes_play_on_a_copy_and_lay_out_again() {
    let (mut doc, page, a, text, count, label, theme, dark) = variables();
    let set = |var, e: &str| Action::SetVariable {
        variable: var,
        value: Expr(e.into()),
    };
    on(
        &mut doc,
        a,
        Trigger::Key { key: "Up".into() },
        vec![
            set(count, "count + 1"),
            Action::Conditional {
                branches: vec![
                    Branch {
                        condition: Some(Expr("count >= 3".into())),
                        actions: vec![set(label, "'many: ' + count")],
                    },
                    Branch {
                        condition: None,
                        actions: vec![set(label, "'n' + count")],
                    },
                ],
            },
        ],
    );
    on(
        &mut doc,
        a,
        Trigger::Key { key: "D".into() },
        vec![
            Action::SetVariableMode {
                collection: theme,
                mode: dark,
            },
            set(label, "tone"),
        ],
    );
    on(
        &mut doc,
        a,
        Trigger::Key { key: "X".into() },
        vec![set(count, "'text'"), set(count, "1 / 0")],
    );
    let mut p = play(&doc, page, a);
    p.key("ArrowUp");
    assert_eq!(p.variable_value(count, None), Some(VarValue::Number(2.0)));
    let content = |p: &Player| match &p.doc().get(text).unwrap().props {
        NodeProps::Text(t) => (t.content.clone(), p.doc().get(text).unwrap().size.width),
        _ => unreachable!(),
    };
    assert_eq!(
        content(&p),
        ("n2".into(), 20.0),
        "the bound text shows it and hugs it"
    );
    p.key("ArrowUp");
    assert_eq!(content(&p), ("many: 3".into(), 70.0));
    // A later expression sees the mode set before it.
    p.key("D");
    assert_eq!(p.mode(theme), Some(dark));
    assert_eq!(content(&p).0, "dark");
    // Wrong kinds and failures are skipped.
    p.key("X");
    assert_eq!(p.variable_value(count, None), Some(VarValue::Number(3.0)));
    assert_eq!(
        p.eval(a, "{tone}[Light] + count"),
        Ok(Value::Text("light3".into()))
    );
    // The document itself is untouched; restart starts from it.
    assert_eq!(
        doc.data().variable(count).unwrap().1.values.values().next(),
        Some(&VarValue::Number(1.0))
    );
    p.restart();
    assert_eq!(p.variable_value(count, None), Some(VarValue::Number(1.0)));
}

/// A component set "Toggle" with variants "State=Off" (40 wide) and "State=On" (80 wide),
/// each holding a "Knob"; an instance of Off on screen A.
fn toggle() -> (Document, NodeId, NodeId, NodeId, NodeId, NodeId) {
    let (mut doc, page, a, _) = two_screens();
    let set = frame(&mut doc, page, "Toggle", 2000.0, 0.0, 300.0, 100.0);
    let off = frame(&mut doc, set, "State=Off", 0.0, 0.0, 40.0, 20.0);
    let on_ = frame(&mut doc, set, "State=On", 100.0, 0.0, 80.0, 20.0);
    rect(&mut doc, off, "Knob", 0.0, 0.0, 20.0, 20.0);
    let k = rect(&mut doc, on_, "Knob", 60.0, 0.0, 20.0, 20.0);
    doc.get_mut(k).unwrap().fills = vec![Paint::Solid(RED)];
    for v in [off, on_] {
        doc.get_mut(v).unwrap().link = Some(ComponentLink::Main);
    }
    on(
        &mut doc,
        off,
        Trigger::Click,
        vec![Action::ChangeTo {
            to: on_,
            transition: t(TransitionKind::SmartAnimate, 200),
        }],
    );
    on(
        &mut doc,
        on_,
        Trigger::Click,
        vec![Action::ChangeTo {
            to: off,
            transition: Transition::default(),
        }],
    );
    let mut ed = Editor::new(doc);
    let inst = ed.create_instance(off, Point::new(120.0, 110.0)).unwrap();
    (ed.doc().clone(), page, a, off, on_, inst)
}

#[test]
fn instances_play_their_variants_interactions_and_change_in_place() {
    let (doc, page, a, off, on_, inst) = toggle();
    assert_eq!(doc.get(inst).unwrap().parent, Some(a));
    let mut p = play(&doc, page, a);
    p.click(Point::new(105.0, 105.0));
    assert_eq!(
        p.doc().get(inst).unwrap().link,
        Some(ComponentLink::Instance { main: on_ })
    );
    assert_eq!(p.doc().get(inst).unwrap().size.width, 80.0);
    // Smart animate half way: the knob travels and changes colour.
    p.advance(100.0);
    let f = p.frame(&[]);
    let knob = f.doc.children(f.doc.children(f.doc.children(f.page)[0])[0])[0];
    let k = f.doc.get(knob).unwrap();
    assert_eq!(k.transform.translation().x, 30.0);
    assert!(matches!(k.fills[0], Paint::Solid(c) if (c.g - 0.5).abs() < 1e-6));
    p.advance(100.0);
    // The On variant's own interaction now plays: back to Off.
    p.click(Point::new(105.0, 105.0));
    assert_eq!(
        p.doc().get(inst).unwrap().link,
        Some(ComponentLink::Instance { main: off })
    );
    // An interaction on the instance for the same trigger wins.
    let (mut doc, ..) = toggle();
    let b = doc.children(page)[1];
    on(&mut doc, inst, Trigger::Click, vec![nav(b)]);
    let mut p = play(&doc, page, a);
    p.click(Point::new(105.0, 105.0));
    assert_eq!(p.screen(), b);
    assert_eq!(
        p.doc().get(inst).unwrap().link,
        Some(ComponentLink::Instance { main: off })
    );
}

#[test]
fn hovering_a_variant_change_reverts_and_after_delay_chains_play_on() {
    let (mut doc, page, a, off, on_, inst) = toggle();
    doc.get_mut(off).unwrap().proto.interactions.clear();
    on(
        &mut doc,
        off,
        Trigger::Hover,
        vec![Action::ChangeTo {
            to: on_,
            transition: Transition::default(),
        }],
    );
    let mut p = play(&doc, page, a);
    p.pointer_move(Point::new(105.0, 105.0));
    assert_eq!(
        p.doc().get(inst).unwrap().link,
        Some(ComponentLink::Instance { main: on_ })
    );
    p.pointer_move(Point::new(140.0, 105.0));
    assert_eq!(
        p.doc().get(inst).unwrap().link,
        Some(ComponentLink::Instance { main: on_ }),
        "still over the (wider) instance"
    );
    p.pointer_move(Point::new(300.0, 500.0));
    assert_eq!(
        p.doc().get(inst).unwrap().link,
        Some(ComponentLink::Instance { main: off })
    );
    // Off → On after 100 ms, On → Off after 100 ms: each step counts from its variant.
    let (mut doc, page, a, off, on_, inst) = toggle();
    for (v, to) in [(off, on_), (on_, off)] {
        doc.get_mut(v).unwrap().proto.interactions = vec![Interaction {
            trigger: Trigger::AfterDelay { delay_ms: 100 },
            actions: vec![Action::ChangeTo {
                to,
                transition: Transition::default(),
            }],
        }];
    }
    let mut p = play(&doc, page, a);
    let main = |p: &Player| p.doc().get(inst).unwrap().link.and_then(|l| l.main());
    p.advance(100.0);
    assert_eq!(main(&p), Some(on_));
    p.advance(100.0);
    assert_eq!(main(&p), Some(off));
    p.advance(100.0);
    assert_eq!(main(&p), Some(on_));
}

#[test]
fn clicks_on_nothing_flash_hotspot_hints() {
    let (mut doc, page, a, b) = two_screens();
    let btn = rect(&mut doc, a, "Go", 0.0, 0.0, 50.0, 50.0);
    on(&mut doc, btn, Trigger::Click, vec![nav(b)]);
    let mut p = play(&doc, page, a);
    p.click(Point::new(300.0, 300.0));
    assert!(p.hints_showing());
    assert_eq!(p.hotspots(), vec![kurbo::Rect::new(0.0, 0.0, 50.0, 50.0)]);
    p.advance(HINT_MS);
    assert!(!p.hints_showing());
    doc.get_mut(page).unwrap().proto.settings = Some(rf_model::PresentSettings {
        device: None,
        background: None,
        hotspot_hints: false,
    });
    let mut p = play(&doc, page, a);
    p.click(Point::new(300.0, 300.0));
    assert!(!p.hints_showing(), "turned off");
}

#[test]
fn springs_play_until_they_settle_and_overshoot() {
    let (mut doc, page, a, b) = two_screens();
    let tr = Transition {
        kind: TransitionKind::MoveIn,
        direction: Direction::Left,
        duration_ms: 50,
        easing: Easing::BOUNCY,
    };
    on(
        &mut doc,
        a,
        Trigger::Key { key: "N".into() },
        vec![Action::Navigate {
            to: b,
            transition: tr,
            preserve_scroll: false,
        }],
    );
    let mut p = play(&doc, page, a);
    p.key("N");
    let mut min_x = f64::MAX;
    for _ in 0..40 {
        p.advance(10.0);
        let f = p.frame(&[]);
        if let Some(x) = f
            .doc
            .children(f.page)
            .get(1)
            .map(|c| f.doc.get(*c).unwrap().transform.translation().x)
        {
            min_x = min_x.min(x);
        }
    }
    assert!(p.is_animating(), "longer than its 50 ms duration field");
    assert!(min_x < -1.0, "overshoots past its resting place: {min_x}");
    p.advance(10_000.0);
    assert!(!p.is_animating());
}
