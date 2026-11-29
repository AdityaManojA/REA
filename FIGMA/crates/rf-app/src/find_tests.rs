use super::*;
use kurbo::{Affine, Size};
use rf_model::{NewNode, NodeKind, TextProps};

fn opts(case_sensitive: bool, whole_word: bool, names: bool) -> FindOpts {
    FindOpts { case_sensitive, whole_word, names }
}

fn doc() -> (Document, NodeId, NodeId, NodeId) {
    let mut d = Document::new(1);
    let root = d.first_page();
    let mut t1 = NewNode::new(NodeKind::Text, "Title cat", Size::new(100.0, 20.0));
    t1.props = NodeProps::Text(TextProps::new("Cat and cat and catalog", 12.0));
    let t1 = d.insert(root, 0, t1).unwrap();
    let r = d.insert(root, 1, NewNode::new(NodeKind::RoundedRectangle, "cat box", Size::new(10.0, 10.0))).unwrap();
    let mut t2 = NewNode::new(NodeKind::Text, "Body", Size::new(100.0, 20.0));
    t2.props = NodeProps::Text(TextProps::new("no felines", 12.0));
    t2.transform = Affine::translate((0.0, 50.0));
    let t2 = d.insert(root, 2, t2).unwrap();
    (d, t1, r, t2)
}

#[test]
fn occurrences_respect_case_and_whole_words() {
    let s = "Cat and cat and catalog";
    assert_eq!(occurrences(s, "cat", opts(false, false, false)).len(), 3);
    assert_eq!(occurrences(s, "cat", opts(true, false, false)).len(), 2);
    assert_eq!(occurrences(s, "cat", opts(false, true, false)), [(0, 3), (8, 11)]);
    assert_eq!(occurrences("aaaa", "aa", FindOpts::default()).len(), 2, "non-overlapping");
    assert!(occurrences(s, "", FindOpts::default()).is_empty());
    assert_eq!(occurrences("ÉCOLE école", "école", FindOpts::default()).len(), 2, "Unicode case folding");
}

#[test]
fn counts_and_the_names_toggle() {
    let (d, t1, r, _) = doc();
    let m = find_matches(&d, "cat", FindOpts::default());
    assert_eq!(m, [Match { id: t1, field: Field::Content, count: 3 }]);
    let m = find_matches(&d, "cat", opts(false, false, true));
    assert_eq!(m.len(), 3);
    assert_eq!((m[1].id, m[1].field), (t1, Field::Name));
    assert_eq!((m[2].id, m[2].field), (r, Field::Name));
    assert!(find_matches(&d, "dog", opts(false, false, true)).is_empty());
}

#[test]
fn replace_in_and_replace_all() {
    assert_eq!(replace_in("Cat and cat", "cat", "dog", FindOpts::default()), ("dog and dog".into(), 2));
    assert_eq!(replace_in("Cat and cat", "cat", "dog", opts(true, false, false)), ("Cat and dog".into(), 1));
    assert_eq!(replace_in("cats cat", "cat", "x", opts(false, true, false)), ("cats x".into(), 1));
    let (d, t1, ..) = doc();
    let all = replace_all(&d, "cat", "dog", opts(false, false, true));
    assert_eq!(all, [(t1, "dog and dog and dogalog".to_string())], "names are never replaced");
}

#[test]
fn replace_all_is_one_undo_step_and_remeasures() {
    let (d, t1, _, t2) = doc();
    let mut ed = Editor::new(d);
    let before = ed.doc().get(t1).unwrap().size;
    let edits = vec![(t1, "x".to_string()), (t2, "a much longer text than before".to_string())];
    assert!(crate::find::apply_replace(&mut ed, &edits));
    let text = |ed: &Editor, id| match &ed.doc().get(id).unwrap().props {
        NodeProps::Text(t) => t.content.clone(),
        _ => unreachable!(),
    };
    assert_eq!((text(&ed, t1), text(&ed, t2).len()), ("x".to_string(), 30));
    assert!(ed.doc().get(t1).unwrap().size.width < before.width, "box re-measured");
    assert!(ed.undo());
    assert_eq!(text(&ed, t1), "Cat and cat and catalog");
    assert_eq!(text(&ed, t2), "no felines");
    assert!(!ed.can_undo(), "one step");
}

#[test]
fn reveal_keeps_visible_nodes_and_centres_others() {
    let canvas = Rect::new(50.0, 40.0, 850.0, 640.0);
    let view = Viewport { pan: Vec2::new(50.0, 40.0), zoom: 2.0 };
    let shown = Rect::new(10.0, 10.0, 20.0, 20.0);
    assert_eq!(reveal(view, canvas, shown), view);
    let far = Rect::new(1000.0, 1000.0, 1010.0, 1010.0);
    let v = reveal(view, canvas, far);
    assert_eq!(v.zoom, 2.0, "zoom kept");
    let centre = v.to_affine() * far.center();
    assert!((centre - canvas.center()).hypot() < 1e-9);
    let huge = Rect::new(1000.0, 1000.0, 3000.0, 3000.0);
    assert!(reveal(view, canvas, huge).zoom < 2.0, "too big at this zoom: fitted");
}

#[test]
fn panel_enter_goes_to_matches_and_replace_all_reports_every_node() {
    use egui::{Event, Key, RawInput};
    let (d, t1, _, t2) = doc();
    let ed = Editor::new(d);
    let ctx = egui::Context::default();
    let frame = |events: Vec<Event>| {
        let mut out = Vec::new();
        let raw = RawInput { screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(1200.0, 800.0))), events, ..Default::default() };
        ctx.run_ui(raw, |ui| show(ui.ctx(), &ed, &mut out)).textures_delta.clear();
        out
    };
    let enter = |modifiers| Event::Key { key: Key::Enter, physical_key: None, pressed: true, repeat: false, modifiers };
    open(&ctx);
    frame(vec![]);
    frame(vec![Event::Text("o".into())]);
    // "o" is in t1's content ("catalog") and t2's ("no").
    assert_eq!(frame(vec![enter(Modifiers::NONE)]), [Action::Panel(PanelAction::FindGo(t1))]);
    assert_eq!(frame(vec![enter(Modifiers::NONE)]), [Action::Panel(PanelAction::FindGo(t2))]);
    assert_eq!(frame(vec![enter(Modifiers::SHIFT)]), [Action::Panel(PanelAction::FindGo(t1))]);
    let all = ctx.data(|d| d.get_temp::<egui::Rect>(egui::Id::unique(("rf-test-rect", "find replace all")))).unwrap();
    let press = |pressed| Event::PointerButton { pos: all.center(), button: egui::PointerButton::Primary, pressed, modifiers: Default::default() };
    frame(vec![Event::PointerMoved(all.center()), press(true)]);
    let acts = frame(vec![press(false)]);
    let [Action::Panel(PanelAction::Replace(edits))] = acts.as_slice() else { panic!("{acts:?}") };
    assert_eq!(edits.iter().map(|e| e.0).collect::<Vec<_>>(), [t1, t2]);
}
