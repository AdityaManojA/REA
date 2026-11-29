//! The pages list, the split right panel and the shortcuts window (simulated egui frames).

use super::*;

/// The demo document with a second page "Page 2" holding one rectangle; Page 1 current.
fn two_pages() -> (Editor, NodeId, NodeId) {
    let mut ed = Editor::new(demo_document());
    let p1 = ed.current_page();
    let p2 = ed.add_page(None).unwrap();
    ed.add_shape(rf_editor::ShapeKind::Rectangle, kurbo::Rect::new(0.0, 0.0, 10.0, 10.0)).unwrap();
    assert!(ed.set_current_page(p1));
    (ed, p1, p2)
}

fn secondary_click(ctx: &egui::Context, m: &Model, at: Pos2) -> Vec<Action> {
    let press = |pressed| Event::PointerButton { pos: at, button: PointerButton::Secondary, pressed, modifiers: Default::default() };
    let size = egui::vec2(W, H);
    let mut a = frame(ctx, m, size, vec![Event::PointerMoved(at), press(true)]).0.actions;
    a.extend(frame(ctx, m, size, vec![press(false)]).0.actions);
    a.retain(|x| *x != Action::EndGesture);
    a
}

#[test]
fn pages_list_switches_adds_renames_and_deletes() {
    let (ed, p1, p2) = two_pages();
    let ctx = ctx();
    let m = model(&ed);
    // Click: the other page; the current one sends nothing.
    assert_eq!(click_widget(&ctx, &m, "page 1"), [Action::Page(PageCmd::Go(p2))]);
    assert_eq!(click_widget(&ctx, &m, "page 0"), []);
    assert_eq!(click_widget(&ctx, &m, "page add"), [Action::Page(PageCmd::Add)]);
    // Right-click: the page's menu (a fresh context each time, as a real second click
    // would come much later).
    let white = rf_model::Color { r: 1.0, g: 1.0, b: 1.0, a: 1.0 };
    let menu = [
        ("Delete", Action::Page(PageCmd::Delete(Some(p2)))),
        ("Move up", Action::Page(PageCmd::Move(Some(p2), -1))),
        ("Duplicate", Action::Page(PageCmd::Duplicate(Some(p2)))),
        ("White", Action::Paint { edit: PaintEdit::PageBackground(p2, white), dragging: false }),
    ];
    for (item, want) in menu {
        let ctx = self::ctx();
        frame(&ctx, &m, egui::vec2(W, H), vec![]);
        secondary_click(&ctx, &m, rect_of(&ctx, "page 1").unwrap().center());
        assert_eq!(click_widget(&ctx, &m, &format!("page menu {item}")), [want], "{item}");
    }
    // Double-click renames inline.
    let ctx = self::ctx();
    frame(&ctx, &m, egui::vec2(W, H), vec![]);
    let at = rect_of(&ctx, "page 0").unwrap().center();
    let press = |pressed| Event::PointerButton { pos: at, button: PointerButton::Primary, pressed, modifiers: Default::default() };
    let size = egui::vec2(W, H);
    for e in [vec![Event::PointerMoved(at), press(true)], vec![press(false)], vec![press(true)], vec![press(false)], vec![], vec![]] {
        frame(&ctx, &m, size, e);
    }
    assert!(ctx.egui_wants_keyboard_input(), "rename field focused");
    let mut acts = frame(&ctx, &m, size, vec![Event::Text("Cover".into())]).0.actions;
    acts.extend(frame(&ctx, &m, size, vec![key(egui::Key::Enter)]).0.actions);
    acts.extend(frame(&ctx, &m, size, vec![]).0.actions);
    assert!(acts.contains(&Action::Rename { id: p1, name: "Cover".into() }), "{acts:?}");
}

#[test]
fn the_last_page_cannot_be_deleted_from_its_menu() {
    let ed = Editor::new(demo_document());
    let ctx = ctx();
    let m = model(&ed);
    frame(&ctx, &m, egui::vec2(W, H), vec![]);
    secondary_click(&ctx, &m, rect_of(&ctx, "page 0").unwrap().center());
    assert_eq!(click_widget(&ctx, &m, "page menu Delete"), [], "disabled");
}

#[test]
fn layers_list_shows_the_current_page_only() {
    let (mut ed, _, p2) = two_pages();
    let rows1: Vec<NodeId> = rows(ed.doc(), ed.current_page()).iter().map(|r| r.id).collect();
    assert!(ed.set_current_page(p2));
    let rows2 = rows(ed.doc(), ed.current_page());
    assert_eq!(rows2.len(), 1);
    assert!(!rows1.contains(&rows2[0].id));
    // Its row is the one the panel shows: clicking down the list selects it.
    let ctx = ctx();
    let m = model(&ed);
    let canvas = frame(&ctx, &m, egui::vec2(W, H), vec![]).0.canvas;
    let x = (canvas.x1 as f32 + W) / 2.0 - 30.0;
    let found = (canvas.y0 as i32..H as i32).step_by(5).find_map(|y| {
        click(&ctx, &m, Pos2::new(x, y as f32)).into_iter().find_map(|a| match a {
            Action::Select { id, .. } => Some(id),
            _ => None,
        })
    });
    assert_eq!(found, Some(rows2[0].id));
}

#[test]
fn nothing_selected_shows_a_short_hint_the_background_and_a_shortcuts_button() {
    let ed = Editor::new(demo_document());
    let ctx = ctx();
    let m = model(&ed);
    assert_eq!(click_widget(&ctx, &m, "shortcuts button"), [Action::Panel(crate::palette::PanelAction::Shortcuts)]);
    // The hint is short: the properties region ends well above the middle of the window.
    let props = rect_of(&ctx, "properties region").unwrap();
    assert!(props.height() < 160.0, "{props:?}");
    // Help menu > Keyboard shortcuts.
    click_widget(&ctx, &m, "help");
    assert_eq!(click_widget(&ctx, &m, "help Keyboard shortcuts"), [Action::Panel(crate::palette::PanelAction::Shortcuts)]);
}

#[test]
fn the_shortcuts_window_lists_every_command_and_filters() {
    let ed = Editor::new(demo_document());
    let ctx = ctx();
    let m = model(&ed);
    crate::shortcuts::toggle(&ctx);
    // A tall window, so every row is laid out (rows record their rects as they are drawn).
    let size = egui::vec2(W, 4000.0);
    let mut scroll_to_end = Vec::new();
    for _ in 0..3 {
        frame(&ctx, &m, size, std::mem::take(&mut scroll_to_end));
    }
    assert!(crate::shortcuts::is_open(&ctx));
    let cmds = crate::palette::commands();
    let listed = |ctx: &egui::Context, id: &str| rect_of(ctx, &format!("shortcut {id}")).is_some();
    for c in &cmds {
        assert!(listed(&ctx, c.id), "{} ({}) is not in the shortcuts window", c.label, c.id);
    }
    // Typing filters: a fresh context, so no rect is left from the full list.
    let ctx = self::ctx();
    crate::shortcuts::toggle(&ctx);
    frame(&ctx, &m, size, vec![]);
    frame(&ctx, &m, size, vec![Event::Text("page".into())]);
    // Forget the rects of the frames before the query, then draw once more.
    ctx.data_mut(|d| {
        for c in &cmds {
            d.remove::<Rect>(egui::Id::unique(("rf-test-rect", format!("shortcut {}", c.id).as_str())));
        }
    });
    frame(&ctx, &m, size, vec![]);
    assert!(listed(&ctx, "page.next") && listed(&ctx, "page.add"));
    assert!(!listed(&ctx, "tool.rectangle"));
    // Esc in the search field closes it.
    frame(&ctx, &m, size, vec![key(egui::Key::Escape)]);
    frame(&ctx, &m, size, vec![]);
    assert!(!crate::shortcuts::is_open(&ctx));
}

#[test]
fn the_two_regions_scroll_independently_and_the_divider_moves() {
    let mut ed = Editor::new(demo_document());
    // A frame selected: long properties. Many pages: a long pages list.
    for _ in 0..30 {
        ed.add_page(None);
    }
    let p1 = ed.doc().pages()[0];
    assert!(ed.set_current_page(p1));
    let board = rows(ed.doc(), p1)[0].id;
    ed.select_ids(&[board], false);
    let ctx = ctx();
    let m = model(&ed);
    let size = egui::vec2(W, H);
    frame(&ctx, &m, size, vec![]);
    let props = rect_of(&ctx, "properties region").unwrap();
    let lower = rect_of(&ctx, "pages layers region").unwrap();
    let divider = rect_of(&ctx, "divider").unwrap();
    assert!(props.bottom() <= divider.top() + 0.5 && divider.bottom() <= lower.top() + 0.5, "{props:?} {divider:?} {lower:?}");
    assert!(lower.bottom() <= H + 0.5, "the lower region ends at the window's bottom: {lower:?}");
    // Scrolling the lower region moves its rows, not the properties (scrolling animates:
    // run frames until it settles).
    let settle = |ctx: &egui::Context| {
        let mut last = None;
        for _ in 0..200 {
            frame(ctx, &m, size, vec![]);
            let now = (rect_of(ctx, "page 0"), rect_of(ctx, "align 0"));
            if last == Some(now) {
                return;
            }
            last = Some(now);
        }
        panic!("scrolling never settled");
    };
    let row = |ctx: &egui::Context| rect_of(ctx, "page 0").unwrap();
    let align_y = |ctx: &egui::Context| rect_of(ctx, "align 0").unwrap().top();
    settle(&ctx);
    let (row0, align0) = (row(&ctx), align_y(&ctx));
    let wheel = |at: Pos2| {
        let e = Event::MouseWheel { unit: egui::MouseWheelUnit::Point, delta: egui::vec2(0.0, -120.0), phase: egui::TouchPhase::Move, source: egui::MouseWheelSource::Wheel, modifiers: Default::default() };
        vec![Event::PointerMoved(at), e]
    };
    frame(&ctx, &m, size, wheel(lower.center()));
    settle(&ctx);
    assert!(row(&ctx).top() < row0.top() - 50.0, "the pages list scrolled: {row0:?} -> {:?}", row(&ctx));
    assert_eq!(align_y(&ctx), align0, "the properties did not move");
    // Scrolling the properties moves them, not the lower region.
    let row1 = row(&ctx);
    frame(&ctx, &m, size, wheel(props.center()));
    settle(&ctx);
    assert!(align_y(&ctx) < align0 - 50.0, "the properties scrolled");
    assert_eq!(row(&ctx), row1, "the pages list did not move");
    // Dragging the divider down makes the properties region taller; it is remembered.
    let at = divider.center();
    let drag = |e: Vec<Event>| frame(&ctx, &m, size, e);
    drag(vec![Event::PointerMoved(at), Event::PointerButton { pos: at, button: PointerButton::Primary, pressed: true, modifiers: Default::default() }]);
    let to = at + egui::vec2(0.0, 120.0);
    drag(vec![Event::PointerMoved(at + egui::vec2(0.0, 60.0))]);
    drag(vec![Event::PointerMoved(to)]);
    drag(vec![Event::PointerButton { pos: to, button: PointerButton::Primary, pressed: false, modifiers: Default::default() }]);
    drag(vec![]);
    let taller = rect_of(&ctx, "properties region").unwrap();
    assert!(taller.height() > props.height() + 80.0, "{props:?} -> {taller:?}");
}

#[test]
fn long_names_never_widen_the_panel() {
    let mut ed = Editor::new(demo_document());
    let long = "A very long page name that goes on and on and on, far wider than the panel ever is".repeat(3);
    let p = ed.current_page();
    ed.rename(p, long.clone());
    let first = rows(ed.doc(), p)[0].id;
    ed.rename(first, long.clone());
    ed.add_page(Some(&long));
    assert!(ed.set_current_page(p));
    let ctx = ctx();
    let m = model(&ed);
    let size = egui::vec2(W, H);
    frame(&ctx, &m, size, vec![]);
    let canvas = frame(&ctx, &m, size, vec![]).0.canvas;
    assert!((canvas.x1 - f64::from(W - RIGHT_PANEL_W)).abs() <= 2.0, "the panel kept its width: {canvas:?}");
    let row = rect_of(&ctx, "page 0").unwrap();
    assert!(row.right() <= W + 0.5, "{row:?}");
}
