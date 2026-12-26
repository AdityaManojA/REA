//! Large-file benchmark (wave 12): documents of 10,000, 25,000 and 50,000 layers, timing what
//! one frame, one click, one edit with its settle pass, undo, save, load and the side panel
//! cost. Ignored by default; run it optimised:
//!
//! ```sh
//! cargo test --release -p rf-app --bin rf large_file -- --ignored --nocapture
//! ```
//!
//! `RF_BENCH_LAYERS=10000,50000` picks the sizes. Each document is a grid of phone-sized
//! artboards pasted from one: a header (a title and two button instances in auto layout), a
//! list of six auto-layout rows (an avatar bound to a colour variable and two texts), a group
//! of shapes using a fill style, and a card instance. The two main components sit on an
//! artboard of their own.

use std::sync::Arc;
use std::time::{Duration, Instant};

use kurbo::{Point, Rect, Size, Vec2};
use rf_editor::{Editor, ShapeKind, StyleSlot};
use rf_model::{BindField, Color, Document, ModeId, NodeId, Paint, StyleId, StyleValue, TextProps, VarKind, VarValue, VariableId};
use rf_scene::Viewport;
use vello::Scene;

use crate::input::Tool;
use crate::ui::{panels, Model};

const SCREEN: Size = Size::new(360.0, 640.0);
const GAP: f64 = 80.0;
/// The canvas of a 1600 x 1000 window, logical pixels (its top-left corner is the origin).
const CANVAS: Rect = Rect::new(0.0, 0.0, 1300.0, 950.0);
const WINDOW: egui::Vec2 = egui::vec2(1600.0, 1000.0);

/// A built document and what the measurements act on.
struct Bench {
    ed: Editor,
    artboards: usize,
    /// The main button component (two instances per artboard).
    button: NodeId,
    /// A fill style on five shapes per artboard.
    style: StyleId,
    /// A colour variable on six avatars per artboard, and its mode.
    variable: (VariableId, ModeId),
    /// The first artboard (the back-most) and, in it, a text in an auto-layout row and a
    /// shape in its group.
    board: NodeId,
    row_text: NodeId,
    shape: NodeId,
    /// On the first artboard's first avatar: a click searches every layer in front of it.
    back_point: Point,
    /// Between artboards: hits nothing.
    empty_point: Point,
}

fn colour(k: usize) -> Color {
    let v = (k % 7) as f32 / 7.0;
    Color { r: v, g: 0.4, b: 1.0 - v, a: 1.0 }
}

fn new_editor(doc: Document) -> Editor {
    let mut ed = Editor::new(doc);
    ed.set_text_measure(Arc::new(|p, wrap| rf_render::measure_text(p, wrap.unwrap_or(f64::INFINITY))));
    ed
}

fn text(ed: &mut Editor, at: Point, s: &str, size: f64) -> NodeId {
    let props = TextProps::new(s, size);
    let b = ed.measure_text(&props, None).expect("a measurer");
    ed.add_text(at, props, b).expect("a text")
}

fn shape(ed: &mut Editor, kind: ShapeKind, r: Rect) -> NodeId {
    ed.add_shape(kind, r).expect("a shape")
}

/// Wraps `ids` (siblings) in an auto-layout frame.
fn wrap(ed: &mut Editor, ids: &[NodeId]) -> NodeId {
    ed.select_ids(ids, false);
    ed.add_layout_selection().expect("auto layout")
}

/// The button and card main components, on an artboard left of the grid.
fn components(ed: &mut Editor) -> (NodeId, NodeId) {
    ed.add_frame(Rect::new(-700.0, 0.0, -200.0, 400.0)).expect("an artboard");
    let icon = shape(ed, ShapeKind::Rectangle, Rect::new(-680.0, 20.0, -664.0, 36.0));
    let label = text(ed, Point::new(-656.0, 20.0), "Button", 14.0);
    wrap(ed, &[icon, label]);
    let button = ed.create_component().expect("a component");
    let pic = shape(ed, ShapeKind::Rectangle, Rect::new(-680.0, 100.0, -520.0, 180.0));
    let title = text(ed, Point::new(-680.0, 190.0), "Card title", 16.0);
    let body = text(ed, Point::new(-680.0, 214.0), "A line of card text", 12.0);
    wrap(ed, &[pic, title, body]);
    let card = ed.create_component().expect("a component");
    (button, card)
}

/// The first artboard, at the origin; also makes the style and the variable.
fn first_artboard(ed: &mut Editor, button: NodeId, card: NodeId) -> (NodeId, NodeId, NodeId, StyleId, (VariableId, ModeId), Point) {
    let board = ed.add_frame(Rect::from_origin_size(Point::ZERO, SCREEN)).expect("an artboard");
    let title = text(ed, Point::new(16.0, 20.0), "Inbox", 20.0);
    let b1 = ed.create_instance(button, Point::new(230.0, 32.0)).expect("an instance");
    let b2 = ed.create_instance(button, Point::new(310.0, 32.0)).expect("an instance");
    wrap(ed, &[title, b1, b2]);
    let (mut rows, mut avatars, mut names) = (Vec::new(), Vec::new(), Vec::new());
    for r in 0..6 {
        let top = 72.0 + r as f64 * 52.0;
        let avatar = shape(ed, ShapeKind::Ellipse, Rect::new(16.0, top, 56.0, top + 40.0));
        let name = text(ed, Point::new(68.0, top), &format!("Person {r}"), 14.0);
        let line = text(ed, Point::new(68.0, top + 20.0), "Last message preview", 12.0);
        let row = wrap(ed, &[avatar, name, line]);
        rows.push(row);
        avatars.push(avatar);
        names.push(name);
    }
    wrap(ed, &rows);
    let mut shapes: Vec<NodeId> = (0..5).map(|k| 16.0 + k as f64 * 64.0).map(|x| shape(ed, ShapeKind::Rectangle, Rect::new(x, 390.0, x + 48.0, 438.0))).collect();
    shapes.push(shape(ed, ShapeKind::Star, Rect::new(300.0, 340.0, 340.0, 380.0)));
    ed.select_ids(&shapes, false);
    ed.group_selection().expect("a group");
    ed.create_instance(card, Point::new(180.0, 540.0)).expect("an instance");
    let style = ed.create_style(shapes[0], StyleSlot::Fill, "Brand").expect("a style");
    ed.apply_style(&shapes[1..5], StyleSlot::Fill, style).expect("styled");
    let (collection, mode) = ed.create_collection("Theme").expect("a collection");
    let variable = ed.create_variable(collection, "Avatar", VarKind::Color, Some(VarValue::Color(colour(1)))).expect("a variable");
    ed.bind(&avatars, BindField::Fill(0), variable).expect("bound");
    let back_point = rf_scene::world_bounds(ed.doc(), avatars[0]).expect("bounds").center();
    (board, names[0], shapes[0], style, (variable, mode), back_point)
}

/// A document of at least `layers` layers (nodes below the page).
fn build(layers: usize) -> Bench {
    let mut ed = new_editor(Document::new(1));
    let (button, card) = components(&mut ed);
    let before = ed.doc().len();
    let (board, row_text, shape, style, variable, back_point) = first_artboard(&mut ed, button, card);
    let per = ed.doc().len() - before;
    let artboards = layers.saturating_sub(before - 2).div_ceil(per).max(1);
    // Rows of artboards about as wide as they are tall.
    let cols = ((artboards as f64 * (SCREEN.height + GAP) / (SCREEN.width + GAP)).sqrt().ceil() as usize).clamp(1, artboards);
    let step = Vec2::new(SCREEN.width + GAP, SCREEN.height + GAP);
    ed.select_ids(&[board], false);
    let one = ed.copy_selection().expect("a copy");
    let mut row = vec![board];
    for c in 1..cols {
        row.extend(ed.paste(&one, Vec2::new(c as f64 * step.x, 0.0)));
    }
    ed.select_ids(&row, false);
    let whole_row = ed.copy_selection().expect("a copy");
    let full_rows = artboards / cols;
    for r in 1..full_rows {
        assert!(!ed.paste(&whole_row, Vec2::new(0.0, r as f64 * step.y)).is_empty());
    }
    for k in full_rows * cols..artboards {
        assert!(!ed.paste(&one, Vec2::new((k % cols) as f64 * step.x, (k / cols) as f64 * step.y)).is_empty());
    }
    // A freshly opened file: no history.
    let mut ed = new_editor(ed.doc().clone());
    ed.clear_selection();
    Bench { ed, artboards, button, style, variable, board, row_text, shape, back_point, empty_point: Point::new(SCREEN.width + GAP / 2.0, 100.0) }
}

/// The median of `reps` runs of `f`.
fn median(reps: usize, mut f: impl FnMut()) -> Duration {
    let mut times: Vec<Duration> = (0..reps)
        .map(|_| {
            let t = Instant::now();
            f();
            t.elapsed()
        })
        .collect();
    times.sort();
    times[reps / 2]
}

fn once<T>(f: impl FnOnce() -> T) -> (Duration, T) {
    let t = Instant::now();
    let v = f();
    (t.elapsed(), v)
}

fn ms(d: Duration) -> String {
    format!("{:.2} ms", d.as_secs_f64() * 1000.0)
}

/// Draws the current page at `view` into a fresh scene for the window, as the canvas does:
/// the first frame (text laid out), the median of the next five, and how many paths the
/// scene holds.
fn frames(ed: &Editor, view: &Viewport) -> (Duration, Duration, u32) {
    let (doc, page) = (ed.doc(), ed.current_page());
    let window = Rect::new(0.0, 0.0, f64::from(WINDOW.x), f64::from(WINDOW.y));
    let mut scene = Scene::new();
    let (first, ()) = once(|| rf_render::build_visible_scene(doc, page, view, window, &mut scene));
    let next = median(5, || {
        scene.reset();
        rf_render::build_visible_scene(doc, page, view, window, &mut scene);
    });
    (first, next, scene.encoding().n_paths)
}

/// One edit, then its undo and redo, three times (the medians are shown); each round ends
/// undone, so the document ends as it started.
fn edit(ed: &mut Editor, label: &str, mut f: impl FnMut(&mut Editor, usize)) {
    let (mut dos, mut undos, mut redos) = (Vec::new(), Vec::new(), Vec::new());
    for k in 0..3 {
        let len = ed.undo_len();
        dos.push(once(|| f(ed, k + 2)).0);
        assert_eq!(ed.undo_len(), len + 1, "{label}: one undo step");
        undos.push(once(|| assert!(ed.undo())).0);
        redos.push(once(|| assert!(ed.redo())).0);
        assert!(ed.undo());
    }
    let mid = |mut v: Vec<Duration>| {
        v.sort();
        v[1]
    };
    println!("  edit {label}: {}, undo {}, redo {}", ms(mid(dos)), ms(mid(undos)), ms(mid(redos)));
}

/// One side-panel frame (layers list included) as the app runs it: layout and tessellation.
fn panel_frame(ctx: &egui::Context, ed: &Editor) {
    let m = Model {
        editor: ed,
        tool: Tool::Select,
        zoom: 1.0,
        file_name: "Large".into(),
        dirty: false,
        focus_text: false,
        status: None,
        entered: None,
        marks: Default::default(),
        assistant: None,
        inspect: false,
        prototype: false,
        chat: None,
    };
    let raw = egui::RawInput { screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, WINDOW)), ..Default::default() };
    let mut full = ctx.run_ui(raw, |ui| _ = panels(ui, &m));
    full.textures_delta.clear();
    let ppp = full.pixels_per_point;
    std::hint::black_box(ctx.tessellate(full.shapes, ppp));
}

fn panel(ed: &Editor) -> Duration {
    let ctx = egui::Context::default();
    for _ in 0..3 {
        panel_frame(&ctx, ed);
    }
    median(5, || panel_frame(&ctx, ed))
}

fn run(layers: usize) {
    let (built, mut b) = once(|| build(layers));
    let page = b.ed.current_page();
    let count = rf_scene::draw_order_in(b.ed.doc(), page).len();
    println!("{count} layers on the page ({} artboards), built in {}", b.artboards, ms(built));

    // Drawing: the view a file opens at (100 %, the first artboards), then everything.
    let open = crate::canvas::initial_view(CANVAS);
    let (first, next, paths) = frames(&b.ed, &open);
    println!("  scene at 100 %: first frame {}, then {} per frame, {paths} paths", ms(first), ms(next));
    let bounds = crate::canvas::document_bounds(b.ed.doc(), page).expect("bounds");
    let fit = crate::canvas::fit(bounds, CANVAS).expect("a view");
    let (first, next, paths) = frames(&b.ed, &fit);
    println!("  scene fit to all ({:.0} %): first frame {}, then {} per frame, {paths} paths", fit.zoom * 100.0, ms(first), ms(next));

    // Clicks.
    let doc = b.ed.doc();
    let tol = 4.0;
    let mut hit = None;
    let back = median(5, || hit = rf_scene::hit_test_in(doc, page, b.back_point, tol));
    assert!(hit.is_some(), "the back-most avatar is hit");
    let empty = median(5, || hit = rf_scene::hit_test_in(doc, page, b.empty_point, tol));
    assert!(hit.is_none(), "nothing between artboards");
    let click = median(5, || hit = rf_scene::select_target_in(doc, page, b.back_point, tol, None, false));
    assert!(hit.is_some());
    println!("  hit test: back-most layer {}, empty canvas {}, click target {}", ms(back), ms(empty), ms(click));

    // Edits, each one undo step with its settle pass.
    let (shape, row_text, button, style, (variable, mode), board) = (b.shape, b.row_text, b.button, b.style, b.variable, b.board);
    edit(&mut b.ed, "fill of one shape", |ed, k| {
        ed.select_ids(&[shape], false);
        ed.set_fill(colour(k));
    });
    edit(&mut b.ed, "text in an auto-layout row", |ed, k| {
        let rf_model::NodeProps::Text(mut props) = ed.doc().get(row_text).expect("text").props.clone() else { panic!("not text") };
        props.content = format!("Person {}", "x".repeat(k));
        let size = ed.measure_text(&props, None).expect("measured");
        assert!(ed.set_text(row_text, props, size));
    });
    edit(&mut b.ed, "main component fill (all instances)", |ed, k| {
        ed.select_ids(&[button], false);
        ed.set_fill(colour(k));
    });
    edit(&mut b.ed, "fill style (all users)", |ed, k| {
        ed.update_style(style, StyleValue::Paint(vec![Paint::Solid(colour(k))])).expect("updated");
    });
    edit(&mut b.ed, "colour variable (all bound)", |ed, k| {
        ed.set_variable_value(variable, mode, VarValue::Color(colour(k))).expect("set");
    });
    let mut steps = Vec::new();
    edit(&mut b.ed, "drag an artboard (10 moves)", |ed, k| {
        ed.select_ids(&[board], false);
        ed.begin_move();
        for s in 1..=10 {
            steps.push(once(|| ed.update_drag(Vec2::new(s as f64 * k as f64, 5.0))).0);
        }
        ed.end_drag();
    });
    steps.sort();
    println!("  one drag move: {}", ms(steps[steps.len() / 2]));
    b.ed.clear_selection();

    // Files.
    let (save, text) = once(|| rf_io::document_to_string(b.ed.doc()).expect("saved"));
    let (load, doc) = once(|| rf_io::document_from_str(&text).expect("loaded"));
    assert_eq!(doc.len(), b.ed.doc().len());
    println!("  save {} ({:.1} MB), load {}", ms(save), text.len() as f64 / 1e6, ms(load));

    // The side panel with the layers list.
    let rows = median(5, || _ = std::hint::black_box(crate::layers::rows(b.ed.doc(), page)));
    let none = panel(&b.ed);
    b.ed.select_ids(&[row_text], false);
    let one = panel(&b.ed);
    b.ed.select_all();
    let all = b.ed.selection().len();
    let many = panel(&b.ed);
    println!("  side panel: nothing selected {}, one selected {}, {all} selected {}; layer rows alone {}", ms(none), ms(one), ms(many), ms(rows));
}

#[test]
#[ignore = "benchmark: run with --release --ignored --nocapture"]
fn large_file_benchmark() {
    let sizes = std::env::var("RF_BENCH_LAYERS").unwrap_or_else(|_| "10000,25000,50000".into());
    for n in sizes.split(',').filter_map(|s| s.trim().parse().ok()) {
        run(n);
    }
}
