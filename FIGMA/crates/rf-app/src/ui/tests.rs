use super::*;
use crate::layers::rows;
use crate::appearance::{AppearanceEdit, ListKind};
use egui::{Event, PointerButton, RawInput, Vec2};
use rf_render::demo_document;

const W: f32 = 1200.0;
const H: f32 = 800.0;

fn ctx() -> egui::Context {
    let c = egui::Context::default();
    apply_theme(&c);
    c
}

fn raw(size: Vec2, events: Vec<Event>) -> RawInput {
    RawInput { screen_rect: Some(Rect::from_min_size(Pos2::ZERO, size)), events, ..Default::default() }
}

fn model(ed: &Editor) -> Model<'_> {
    Model { editor: ed, tool: Tool::Select, zoom: 1.0, file_name: "Untitled".into(), dirty: false, focus_text: false, status: None, entered: None, marks: Default::default(), assistant: None, inspect: false, prototype: false, chat: None }
}

fn frame_full(ctx: &egui::Context, m: &Model, size: Vec2, events: Vec<Event>) -> (FrameOut, egui::FullOutput) {
    let mut out = None;
    let full = ctx.run_ui(raw(size, events), |ui| out = Some(panels(ui, m)));
    release_button_focus(ctx);
    (out.unwrap(), full)
}

/// One frame whose drawing is discarded.
fn frame(ctx: &egui::Context, m: &Model, size: Vec2, events: Vec<Event>) -> (FrameOut, ()) {
    let (out, mut full) = frame_full(ctx, m, size, events);
    full.textures_delta.clear();
    (out, ())
}

fn click(ctx: &egui::Context, m: &Model, at: Pos2) -> Vec<Action> {
    let press = |pressed| Event::PointerButton { pos: at, button: PointerButton::Primary, pressed, modifiers: Default::default() };
    let size = egui::vec2(W, H);
    let mut actions = frame(ctx, m, size, vec![Event::PointerMoved(at), press(true)]).0.actions;
    actions.extend(frame(ctx, m, size, vec![press(false)]).0.actions);
    actions.retain(|a| *a != Action::EndGesture);
    actions
}

#[test]
fn panels_leave_the_canvas_in_the_middle() {
    let ed = Editor::new(demo_document());
    let ctx = ctx();
    let size = egui::vec2(W, H);
    frame(&ctx, &model(&ed), size, vec![]);
    let c = frame(&ctx, &model(&ed), size, vec![]).0.canvas;
    assert!((c.x0 - f64::from(TOOLBAR_W)).abs() <= 3.0, "{c:?}");
    assert!((c.x1 - f64::from(W - RIGHT_PANEL_W)).abs() <= 2.0, "{c:?}");
    assert!(c.y0 > 16.0 && c.y0 < 60.0, "{c:?}");
    assert_eq!(c.y1, f64::from(H));
}

#[test]
fn toolbar_buttons_select_their_tools_in_order() {
    let ed = Editor::new(demo_document());
    let ctx = ctx();
    let m = model(&ed);
    let canvas = frame(&ctx, &m, egui::vec2(W, H), vec![]).0.canvas;
    let mut found = Vec::new();
    for dy in (0..360).step_by(4) {
        let at = Pos2::new(TOOLBAR_W / 2.0, canvas.y0 as f32 + dy as f32);
        for a in click(&ctx, &m, at) {
            match a {
                Action::Tool(t) if found.last() != Some(&t) => found.push(t),
                Action::Tool(_) => {}
                other => panic!("unexpected {other:?}"),
            }
        }
    }
    let expected: Vec<Tool> = TOOLS.iter().map(|t| t.tool).collect();
    assert_eq!(found, expected);
    // Clicking a button does not leave it holding the keyboard.
    assert!(!ctx.egui_wants_keyboard_input());
}

#[test]
fn layer_rows_select_and_undo_is_disabled_without_history() {
    let ed = Editor::new(demo_document());
    let ctx = ctx();
    let m = model(&ed);
    let canvas = frame(&ctx, &m, egui::vec2(W, H), vec![]).0.canvas;
    // With nothing selected the right panel is short: the layers list starts within its top
    // part. Click down the panel until a row reports a selection.
    let x = (canvas.x1 as f32 + W) / 2.0;
    let mut selected = None;
    for y in (canvas.y0 as i32..400).step_by(5) {
        if let Some(Action::Select { id, add: false }) = click(&ctx, &m, Pos2::new(x, y as f32)).first() {
            selected = Some(*id);
            break;
        }
    }
    let first_row = rows(ed.doc(), ed.current_page())[0].id;
    assert_eq!(selected, Some(first_row));
    // The Undo button is disabled: clicking all along the top bar never yields Undo.
    for x in (0..W as i32).step_by(6) {
        let acts = click(&ctx, &m, Pos2::new(x as f32, canvas.y0 as f32 / 2.0));
        assert!(!acts.contains(&Action::Undo) && !acts.contains(&Action::Redo), "{acts:?}");
    }
}

// ---- off-screen GPU frame ----

#[test]
fn one_ui_frame_draws_through_egui_wgpu_offscreen() {
    // The device the app itself would open (same adapter choice and device options).
    let (device, queue) = match rf_render::offscreen_device(rf_render::BackendChoice::Auto) {
        Ok(d) => d,
        Err(rf_render::RenderError::NoAdapter(_)) => {
            eprintln!("skipped: no GPU adapter");
            return;
        }
        Err(e) => panic!("{e}"),
    };
    let (w, h) = (640u32, 400u32);
    let format = wgpu::TextureFormat::Rgba8Unorm;
    let target = device.create_texture(&wgpu::TextureDescriptor {
        label: None,
        size: wgpu::Extent3d { width: w, height: h, depth_or_array_layers: 1 },
        mip_level_count: 1,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D2,
        format,
        usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::COPY_SRC,
        view_formats: &[],
    });
    let view = target.create_view(&Default::default());
    let mut encoder = device.create_command_encoder(&Default::default());
    // Stand-in for the vello canvas: pure magenta.
    encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
        color_attachments: &[Some(wgpu::RenderPassColorAttachment {
            view: &view,
            depth_slice: None,
            resolve_target: None,
            ops: wgpu::Operations { load: wgpu::LoadOp::Clear(wgpu::Color { r: 1.0, g: 0.0, b: 1.0, a: 1.0 }), store: wgpu::StoreOp::Store },
        })],
        ..Default::default()
    });

    let ed = Editor::new(demo_document());
    let ctx = ctx();
    let size = egui::vec2(w as f32, h as f32);
    let (out, full) = frame_full(&ctx, &model(&ed), size, vec![]);
    let mut painter = UiPainter::new(&device, format);
    painter.store(&ctx, full);
    let extra = painter.paint(&device, &queue, &mut encoder, &view, (w, h));

    let padded = (w * 4).div_ceil(wgpu::COPY_BYTES_PER_ROW_ALIGNMENT) * wgpu::COPY_BYTES_PER_ROW_ALIGNMENT;
    let buffer = device.create_buffer(&wgpu::BufferDescriptor {
        label: None,
        size: u64::from(padded * h),
        usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
        mapped_at_creation: false,
    });
    encoder.copy_texture_to_buffer(
        target.as_image_copy(),
        wgpu::TexelCopyBufferInfo {
            buffer: &buffer,
            layout: wgpu::TexelCopyBufferLayout { offset: 0, bytes_per_row: Some(padded), rows_per_image: None },
        },
        wgpu::Extent3d { width: w, height: h, depth_or_array_layers: 1 },
    );
    queue.submit(extra.into_iter().chain([encoder.finish()]));
    buffer.map_async(wgpu::MapMode::Read, .., |r| r.unwrap());
    device.poll(wgpu::PollType::wait_indefinitely()).unwrap();
    let data = buffer.get_mapped_range(..).unwrap();
    let px = |x: u32, y: u32| {
        let i = (y * padded + x * 4) as usize;
        [data[i], data[i + 1], data[i + 2], data[i + 3]]
    };
    let near = |a: [u8; 4], b: Color32| a.iter().zip(b.to_array()).all(|(x, y)| x.abs_diff(y) <= 3);
    // Toolbar background under the bottom of the left panel; canvas untouched in the middle.
    assert!(near(px(4, h - 4), *theme::PANEL), "toolbar pixel {:?}", px(4, h - 4));
    let c = out.canvas.center();
    assert_eq!(px(c.x as u32, c.y as u32), [255, 0, 255, 255]);
}

#[test]
fn an_idle_ui_does_not_ask_for_more_frames() {
    let ed = Editor::new(demo_document());
    let ctx = ctx();
    let m = model(&ed);
    let mut delay = Duration::ZERO;
    for _ in 0..4 {
        let (_, mut full) = frame_full(&ctx, &m, egui::vec2(W, H), vec![]);
        full.textures_delta.clear();
        delay = full.viewport_output[&egui::ViewportId::ROOT].repaint_delay;
    }
    assert!(delay > Duration::from_secs(3600), "{delay:?}");
}

// ---- text field, layer toggles, rename, fill ----

/// The demo document with one text node added and selected (only that one).
fn with_text() -> (Editor, NodeId) {
    let mut ed = Editor::new(demo_document());
    let t = crate::text::create_with(&mut ed, kurbo::Point::new(-500.0, -500.0), "Text");
    (ed, t)
}

fn key(k: egui::Key) -> Event {
    Event::Key { key: k, physical_key: None, pressed: true, repeat: false, modifiers: Default::default() }
}

#[test]
fn text_field_takes_focus_begins_edits_and_commits_on_escape() {
    let (ed, t) = with_text();
    let ctx = ctx();
    let size = egui::vec2(W, H);
    let mut m = model(&ed);
    frame(&ctx, &m, size, vec![]);
    m.focus_text = true;
    let mut acts = frame(&ctx, &m, size, vec![]).0.actions;
    m.focus_text = false;
    acts.extend(frame(&ctx, &m, size, vec![]).0.actions);
    assert!(ctx.egui_wants_keyboard_input(), "the field holds the keyboard");
    // The placeholder is selected: typing replaces it.
    acts.extend(frame(&ctx, &m, size, vec![Event::Text("Hi".into())]).0.actions);
    assert!(acts.contains(&Action::TextBegin(t)), "{acts:?}");
    assert!(acts.contains(&Action::TextContent { id: t, content: "Hi".into() }), "{acts:?}");
    let mut acts = frame(&ctx, &m, size, vec![key(egui::Key::Escape)]).0.actions;
    acts.extend(frame(&ctx, &m, size, vec![]).0.actions);
    assert!(acts.contains(&Action::TextCommit), "{acts:?}");
    assert!(!ctx.egui_wants_keyboard_input());
}

#[test]
fn eye_and_lock_icons_toggle_and_double_click_renames() {
    let ed = Editor::new(demo_document());
    let ctx = ctx();
    let m = model(&ed);
    let canvas = frame(&ctx, &m, egui::vec2(W, H), vec![]).0.canvas;
    let first = rows(ed.doc(), ed.current_page())[0].clone();
    // Scan the right part of the first rows for the two icons.
    let (mut eye, mut lock) = (None, None);
    'scan: for y in (canvas.y0 as i32..400).step_by(4) {
        for x in (W as i32 - 60..W as i32).step_by(3) {
            let at = Pos2::new(x as f32, y as f32);
            for a in click(&ctx, &m, at) {
                match a {
                    Action::SetVisible { id, visible } if eye.is_none() => eye = Some((id, visible, at)),
                    Action::SetLocked { id, locked } if lock.is_none() => lock = Some((id, locked)),
                    // The pages list sits above the layers: its add button and rows.
                    Action::SetVisible { .. } | Action::SetLocked { .. } | Action::Select { .. } | Action::Page(_) => {}
                    other => panic!("unexpected {other:?}"),
                }
            }
            if eye.is_some() && lock.is_some() {
                break 'scan;
            }
        }
    }
    let (id, visible, at) = eye.expect("eye icon");
    assert_eq!((id, visible), (first.id, !first.visible));
    assert_eq!(lock, Some((first.id, !first.locked)));

    // Double-click the row's name, type, Enter. A fresh context: the scan's clicks above
    // would make the first of these a double-click already.
    let ctx = self::ctx();
    frame(&ctx, &m, egui::vec2(W, H), vec![]);
    let name_at = Pos2::new(canvas.x1 as f32 + 60.0, at.y);
    let size = egui::vec2(W, H);
    let press = |pressed| Event::PointerButton { pos: name_at, button: PointerButton::Primary, pressed, modifiers: Default::default() };
    let mut acts = Vec::new();
    for e in [vec![Event::PointerMoved(name_at), press(true)], vec![press(false)], vec![press(true)], vec![press(false)], vec![], vec![]] {
        acts.extend(frame(&ctx, &m, size, e).0.actions);
    }
    assert!(ctx.egui_wants_keyboard_input(), "rename field focused: {acts:?}");
    let mut acts = frame(&ctx, &m, size, vec![Event::Text("Logo".into())]).0.actions;
    acts.extend(frame(&ctx, &m, size, vec![key(egui::Key::Enter)]).0.actions);
    acts.extend(frame(&ctx, &m, size, vec![]).0.actions);
    assert!(acts.contains(&Action::Rename { id: first.id, name: "Logo".into() }), "{acts:?}");
}

#[test]
fn lock_icon_in_the_list_locks_and_deselects() {
    let mut ed = Editor::new(demo_document());
    let first = rows(ed.doc(), ed.current_page())[0].clone();
    assert!(!first.locked);
    ed.select_ids(&[first.id], false);
    assert_eq!(ed.selection(), [first.id]);
    // Scan the right edge of the list for a SetLocked click on the first row.
    let scan = |ed: &Editor| {
        let ctx = ctx();
        let m = model(ed);
        let canvas = frame(&ctx, &m, egui::vec2(W, H), vec![]).0.canvas;
        for y in (canvas.y0 as i32..H as i32).step_by(4) {
            for x in (W as i32 - 40..W as i32).step_by(3) {
                for a in click(&ctx, &m, Pos2::new(x as f32, y as f32)) {
                    if let Action::SetLocked { id, locked } = a {
                        return Some((id, locked));
                    }
                }
            }
        }
        None
    };
    let (id, locked) = scan(&ed).expect("lock control in the first row");
    assert_eq!((id, locked), (first.id, true));
    assert!(ed.set_locked(id, locked));
    assert!(ed.doc().get(first.id).unwrap().locked);
    assert!(!ed.selection().contains(&first.id), "locking drops the node from the selection");
    // Now locked: the same control asks to unlock.
    assert_eq!(scan(&ed), Some((first.id, false)));
}


// ---- typography: family, weight, italic ----

/// Rect a widget recorded in the last frame (see `test_rect`).
fn rect_of(ctx: &egui::Context, key: &str) -> Option<Rect> {
    ctx.data(|d| d.get_temp::<Rect>(egui::Id::unique(("rf-test-rect", key))))
}

/// Applies the `TextStyle` actions of `acts` the way the app does; returns how many.
fn apply_styles(ed: &mut Editor, acts: &[Action]) -> usize {
    let mut props = crate::props::Props::default();
    let mut n = 0;
    for a in acts {
        if let Action::TextStyle { id, edit, dragging } = a {
            props.set_text_style(ed, *id, edit.clone(), *dragging);
            n += 1;
        }
    }
    props.end(ed);
    n
}

fn undo_depth(ed: &mut Editor) -> usize {
    let mut n = 0;
    while ed.undo() {
        n += 1;
    }
    for _ in 0..n {
        ed.redo();
    }
    n
}

fn style_of(ed: &Editor, t: NodeId) -> (String, u16, bool, kurbo::Size) {
    let (p, s) = crate::text::text_props(ed, t).unwrap();
    (p.family, p.weight, p.italic, s)
}

/// Clicks `key`'s widget (after a frame that lays it out) and returns the actions.
fn click_widget(ctx: &egui::Context, m: &Model, key: &str) -> Vec<Action> {
    frame(ctx, m, egui::vec2(W, H), vec![]);
    let r = rect_of(ctx, key).unwrap_or_else(|| panic!("no widget {key}"));
    click(ctx, m, r.center())
}

#[test]
fn typography_controls_change_the_node_one_undo_step_each() {
    let (mut ed, t) = with_text();
    let size = egui::vec2(W, H);
    let ctx = ctx();
    let base = undo_depth(&mut ed);
    let s0 = style_of(&ed, t);
    assert_eq!((s0.0.as_str(), s0.1, s0.2), ("", 400, false));

    // Family by search: open, type, Enter picks the first match.
    let mut acts = click_widget(&ctx, &model(&ed), "font");
    let m = model(&ed);
    acts.extend(frame(&ctx, &m, size, vec![]).0.actions);
    assert!(ctx.egui_wants_keyboard_input(), "the search field has the keyboard");
    acts.extend(frame(&ctx, &m, size, vec![Event::Text("playf".into())]).0.actions);
    acts.extend(frame(&ctx, &m, size, vec![key(egui::Key::Enter)]).0.actions);
    acts.extend(frame(&ctx, &m, size, vec![]).0.actions);
    acts.retain(|a| *a != Action::EndGesture);
    assert_eq!(acts, [Action::TextStyle { id: t, edit: TextEdit::Family("Playfair Display".into()), dragging: false }]);
    assert_eq!(apply_styles(&mut ed, &acts), 1);
    let s1 = style_of(&ed, t);
    assert_eq!(s1.0, "Playfair Display");
    assert_ne!(s1.3, s0.3, "box re-measured");
    assert_eq!(undo_depth(&mut ed), base + 1);

    // Weight: open the picker, click Bold.
    click_widget(&ctx, &model(&ed), "weight");
    let acts = click_widget(&ctx, &model(&ed), "weight 700");
    assert_eq!(acts, [Action::TextStyle { id: t, edit: TextEdit::Weight(700), dragging: false }]);
    apply_styles(&mut ed, &acts);
    assert_eq!(style_of(&ed, t).1, 700);
    assert_eq!(undo_depth(&mut ed), base + 2);

    // Italic toggle.
    let acts = click_widget(&ctx, &model(&ed), "italic");
    assert_eq!(acts, [Action::TextStyle { id: t, edit: TextEdit::Italic(true), dragging: false }]);
    apply_styles(&mut ed, &acts);
    assert!(style_of(&ed, t).2);
    assert_eq!(undo_depth(&mut ed), base + 3);

    // Family by clicking an entry in the list.
    click_widget(&ctx, &model(&ed), "font");
    let acts = click_widget(&ctx, &model(&ed), "family Roboto");
    assert_eq!(acts, [Action::TextStyle { id: t, edit: TextEdit::Family("Roboto".into()), dragging: false }]);
    apply_styles(&mut ed, &acts);
    let s4 = style_of(&ed, t);
    assert_eq!((s4.0.as_str(), s4.1, s4.2), ("Roboto", 700, true));
    assert_eq!(undo_depth(&mut ed), base + 4);
    frame(&ctx, &model(&ed), size, vec![]);
    assert!(!ctx.egui_wants_keyboard_input(), "the popup closed");
}

#[test]
fn single_weight_family_hides_the_weight_picker_and_disables_italic() {
    let (mut ed, t) = with_text();
    let mut props = crate::props::Props::default();
    props.set_text_style(&mut ed, t, TextEdit::Family("Bebas Neue".into()), false);
    let ctx = ctx();
    let m = model(&ed);
    frame(&ctx, &m, egui::vec2(W, H), vec![]);
    assert!(rect_of(&ctx, "weight").is_none(), "one weight: no picker");
    assert!(click_widget(&ctx, &m, "italic").is_empty(), "no italic face: toggle disabled");
}

// ---- align buttons, Edit menu, Tab ----

/// Clicks every align / distribute button and returns their actions.
fn align_clicks(ed: &Editor) -> Vec<Action> {
    let ctx = ctx();
    let m = model(ed);
    frame(&ctx, &m, egui::vec2(W, H), vec![]);
    (0..8).flat_map(|i| click_widget(&ctx, &m, &format!("align {i}"))).filter(|a| matches!(a, Action::Edit(_))).collect()
}

#[test]
fn align_buttons_are_enabled_only_when_applicable() {
    use rf_editor::{AlignMode, Axis};
    let mut ed = Editor::new(demo_document());
    let rows = rows(ed.doc(), ed.current_page());
    let root = ed.doc().first_page();
    // One layer at the document root: nothing to align to.
    let top = rows.iter().find(|r| ed.doc().get(r.id).unwrap().parent == Some(root)).unwrap().id;
    ed.select_ids(&[top], false);
    assert!(!ed.can_align());
    assert_eq!(align_clicks(&ed), vec![]);
    // One layer inside an artboard: align (to the artboard), no distribute.
    let inner = rows.iter().find(|r| ed.doc().get(r.id).unwrap().parent.is_some_and(|p| p != root)).unwrap().id;
    ed.select_ids(&[inner], false);
    let acts = align_clicks(&ed);
    assert_eq!(acts.len(), 6, "{acts:?}");
    assert_eq!(acts[0], Action::Edit(EditCmd::Align(AlignMode::Left)));
    assert_eq!(acts[5], Action::Edit(EditCmd::Align(AlignMode::Bottom)));
    // Three layers: all eight.
    let three: Vec<NodeId> = rows.iter().filter(|r| ed.doc().get(r.id).unwrap().parent == ed.doc().get(inner).unwrap().parent).map(|r| r.id).take(3).collect();
    assert_eq!(three.len(), 3);
    ed.select_ids(&three, false);
    let acts = align_clicks(&ed);
    assert_eq!(acts.len(), 8, "{acts:?}");
    assert_eq!(acts[6], Action::Edit(EditCmd::Distribute(Axis::Horizontal)));
    assert_eq!(acts[7], Action::Edit(EditCmd::Distribute(Axis::Vertical)));
}

#[test]
fn edit_menu_items_send_their_commands() {
    let mut ed = Editor::new(demo_document());
    let ctx = ctx();
    let m = model(&ed);
    // Nothing selected: Copy is disabled, Paste is not.
    click_widget(&ctx, &m, "edit");
    assert_eq!(click_widget(&ctx, &m, "edit Copy"), vec![]);
    click_widget(&ctx, &m, "edit");
    assert_eq!(click_widget(&ctx, &m, "edit Paste"), vec![Action::Command(AppCommand::Paste)]);
    ed.select_ids(&[rows(ed.doc(), ed.current_page())[1].id], false);
    let m = model(&ed);
    for (item, want) in [
        ("Copy", Action::Command(AppCommand::Copy)),
        ("Group", Action::Edit(EditCmd::Group)),
        ("Bring to front", Action::Edit(EditCmd::Order(rf_editor::ZOrder::Front))),
        ("Flip vertical", Action::Edit(EditCmd::Flip(Axis::Vertical))),
    ] {
        click_widget(&ctx, &m, "edit");
        assert_eq!(click_widget(&ctx, &m, &format!("edit {item}")), vec![want], "{item}");
    }
}

#[test]
fn tab_never_moves_the_keyboard_into_the_panels() {
    let ed = Editor::new(demo_document());
    let ctx = ctx();
    let m = model(&ed);
    frame(&ctx, &m, egui::vec2(W, H), vec![]);
    for _ in 0..3 {
        let mut raw = raw(egui::vec2(W, H), vec![key(egui::Key::Tab)]);
        keep_tab_for_the_canvas(&ctx, &mut raw);
        ctx.run_ui(raw, |ui| _ = panels(ui, &m)).textures_delta.clear();
    }
    assert!(!ctx.egui_wants_keyboard_input(), "a button took the keyboard");
    // Without the filter egui would focus the first button.
    ctx.run_ui(raw(egui::vec2(W, H), vec![key(egui::Key::Tab)]), |ui| _ = panels(ui, &m)).textures_delta.clear();
    ctx.run_ui(raw(egui::vec2(W, H), vec![]), |ui| _ = panels(ui, &m)).textures_delta.clear();
    assert!(ctx.egui_wants_keyboard_input(), "the filter is what keeps it");
}

#[test]
fn entered_group_is_outlined_on_the_canvas() {
    let ed = Editor::new(demo_document());
    let ctx = ctx();
    let mut m = model(&ed);
    m.entered = Some(kurbo::Rect::new(400.0, 300.0, 500.0, 400.0));
    let (_, mut full) = frame_full(&ctx, &m, egui::vec2(W, H), vec![]);
    full.textures_delta.clear();
    let outlined = full.shapes.iter().any(|s| match &s.shape {
        Shape::Rect(r) => r.rect.min.x <= 398.5 && r.rect.max.x >= 501.5 && r.stroke.width > 0.0 && r.fill == Color32::TRANSPARENT,
        _ => false,
    });
    assert!(outlined);
}

/// Text layout controls, corner radii and polygon/star fields of the properties panel.
mod text_controls;
mod view_menu;
mod stroke_options;
mod pages;
mod structure;
mod effects;
mod styles;
mod variables;
mod components;
mod layout;
mod prototype;
mod assistant;
mod wave11;
mod collab;

// ---- appearance: fill / stroke lists, layer opacity, blend ----

/// Tall enough for a gradient's stops editor.
const TALL: f32 = 1400.0;

fn tall_frame(ctx: &egui::Context, m: &Model, events: Vec<Event>) -> Vec<Action> {
    let mut out = None;
    let mut full = ctx.run_ui(raw(egui::vec2(W, TALL), events), |ui| out = Some(panels(ui, m)));
    release_button_focus(ctx);
    full.textures_delta.clear();
    out.unwrap().actions
}

/// Clicks `key`'s widget; returns the actions without `EndGesture`.
fn tall_click(ed: &Editor, ctx: &egui::Context, key: &str) -> Vec<Action> {
    let m = model(ed);
    tall_frame(ctx, &m, vec![]);
    let at = rect_of(ctx, key).unwrap_or_else(|| panic!("no widget {key}")).center();
    let press = |pressed| Event::PointerButton { pos: at, button: PointerButton::Primary, pressed, modifiers: Default::default() };
    let mut acts = tall_frame(ctx, &m, vec![Event::PointerMoved(at), press(true)]);
    acts.extend(tall_frame(ctx, &m, vec![press(false)]));
    acts.retain(|a| *a != Action::EndGesture);
    acts
}

/// Drags `key`'s widget `dx` pixels in a few moves; returns its actions.
fn tall_drag(ed: &Editor, ctx: &egui::Context, key: &str, dx: f32) -> Vec<Action> {
    let m = model(ed);
    tall_frame(ctx, &m, vec![]);
    let at = rect_of(ctx, key).unwrap_or_else(|| panic!("no widget {key}")).center();
    let button = |pos, pressed| Event::PointerButton { pos, button: PointerButton::Primary, pressed, modifiers: Default::default() };
    let mut acts = tall_frame(ctx, &m, vec![Event::PointerMoved(at), button(at, true)]);
    for step in 1..=4 {
        let p = at + Vec2::new(dx * step as f32 / 4.0, 0.0);
        acts.extend(tall_frame(ctx, &m, vec![Event::PointerMoved(p)]));
    }
    acts.extend(tall_frame(ctx, &m, vec![button(at + Vec2::new(dx, 0.0), false)]));
    acts
}

/// Applies the paint actions as the app does (`EndGesture` ends a gesture); returns how many
/// undo steps were added.
fn apply_paint(ed: &mut Editor, acts: &[Action]) -> usize {
    // Counting the history by undo/redo resets the selection: keep it.
    let sel = ed.selection().to_vec();
    let before = undo_depth(ed);
    ed.select_ids(&sel, false);
    let mut props = crate::props::Props::default();
    for a in acts {
        match a {
            Action::Paint { edit, dragging } => props.set_paint(ed, *edit, *dragging),
            Action::EndGesture => props.end(ed),
            _ => {}
        }
    }
    props.end(ed);
    undo_depth(ed) - before
}

/// The demo document with one filled, unstroked rectangle selected.
fn with_rect() -> (Editor, NodeId) {
    let mut ed = Editor::new(demo_document());
    let id = rows(ed.doc(), ed.current_page())
        .into_iter()
        .map(|r| r.id)
        .find(|id| {
            let n = ed.doc().get(*id).unwrap();
            n.kind == NodeKind::RoundedRectangle && n.fills.len() == 1 && n.strokes.is_empty()
        })
        .expect("a filled rectangle in the demo");
    ed.select_ids(&[id], false);
    (ed, id)
}

#[test]
fn fill_list_add_reorder_hide_remove_each_one_step() {
    let (mut ed, id) = with_rect();
    let ctx = ctx();
    let first = ed.doc().get(id).unwrap().fills[0].clone();
    let fills = |ed: &Editor| ed.doc().get(id).unwrap().fills.clone();

    let acts = tall_click(&ed, &ctx, "fill add");
    assert_eq!(acts, [Action::Paint { edit: PaintEdit::Appearance(AppearanceEdit::Add(ListKind::Fill)), dragging: false }]);
    assert_eq!(apply_paint(&mut ed, &acts), 1);
    assert_eq!(fills(&ed).len(), 2);

    // The bottom fill (index 0) moves up.
    let acts = tall_click(&ed, &ctx, "fill 0 up");
    assert_eq!(apply_paint(&mut ed, &acts), 1);
    assert_eq!(fills(&ed)[1], first);
    assert!(tall_click(&ed, &ctx, "fill 0 down").is_empty(), "the bottom row cannot move down");

    let acts = tall_click(&ed, &ctx, "fill 1 eye");
    assert_eq!(apply_paint(&mut ed, &acts), 1);
    assert!(!fills(&ed)[1].visible());

    let acts = tall_click(&ed, &ctx, "fill 1 remove");
    assert_eq!(apply_paint(&mut ed, &acts), 1);
    assert_eq!(fills(&ed).len(), 1);
    assert_ne!(fills(&ed)[0], first);
}

#[test]
fn fill_type_to_gradient_then_stops_and_angle() {
    let (mut ed, id) = with_rect();
    let ctx = ctx();
    let paint = |ed: &Editor| ed.doc().get(id).unwrap().fills[0].clone();
    tall_click(&ed, &ctx, "fill 0 type");
    let acts = tall_click(&ed, &ctx, "fill 0 type Linear");
    assert_eq!(acts.len(), 1, "{acts:?}");
    assert_eq!(apply_paint(&mut ed, &acts), 1);
    assert_eq!(paint(&ed).kind(), rf_model::PaintKind::Linear);

    let acts = tall_click(&ed, &ctx, "fill 0 add stop");
    assert_eq!(apply_paint(&mut ed, &acts), 1);
    assert_eq!(paint(&ed).gradient().unwrap().stops.len(), 3);

    // Drag the middle stop's offset left: many values, one step.
    let acts = tall_drag(&ed, &ctx, "fill 0 stop 1", -30.0);
    assert!(acts.iter().filter(|a| matches!(a, Action::Paint { dragging: true, .. })).count() >= 2, "{acts:?}");
    assert_eq!(apply_paint(&mut ed, &acts), 1);
    let o = paint(&ed).gradient().unwrap().stops[1].offset;
    assert!((0.0..0.45).contains(&o), "offset {o}");

    let acts = tall_drag(&ed, &ctx, "fill 0 angle", 40.0);
    assert_eq!(apply_paint(&mut ed, &acts), 1);
    assert!(paint(&ed).gradient().unwrap().angle() > 5.0);

    let acts = tall_click(&ed, &ctx, "fill 0 stop 0 remove");
    assert_eq!(apply_paint(&mut ed, &acts), 1);
    assert_eq!(paint(&ed).gradient().unwrap().stops.len(), 2);
    assert!(tall_click(&ed, &ctx, "fill 0 stop 0 remove").is_empty(), "two stops are the minimum");
}

#[test]
fn paint_and_layer_opacity_fields_and_blend_dropdown() {
    let (mut ed, id) = with_rect();
    let ctx = ctx();
    let acts = tall_drag(&ed, &ctx, "fill 0 opacity", -40.0);
    assert_eq!(apply_paint(&mut ed, &acts), 1);
    let o = ed.doc().get(id).unwrap().fills[0].opacity();
    assert!(o < 0.8 && o > 0.2, "paint opacity {o}");

    let acts = tall_drag(&ed, &ctx, "layer opacity", -30.0);
    assert_eq!(apply_paint(&mut ed, &acts), 1);
    let o = ed.doc().get(id).unwrap().opacity;
    assert!(o < 0.9 && o > 0.4, "layer opacity {o}");

    tall_click(&ed, &ctx, "blend");
    let acts = tall_click(&ed, &ctx, "blend Multiply");
    assert_eq!(acts, [Action::Paint { edit: PaintEdit::Appearance(AppearanceEdit::Blend(rf_model::BlendMode::Multiply)), dragging: false }]);
    assert_eq!(apply_paint(&mut ed, &acts), 1);
    assert_eq!(ed.doc().get(id).unwrap().blend_mode, rf_model::BlendMode::Multiply);
}

#[test]
fn stroke_list_add_and_width_and_swatch() {
    let (mut ed, id) = with_rect();
    let ctx = ctx();
    let acts = tall_click(&ed, &ctx, "stroke add");
    assert_eq!(apply_paint(&mut ed, &acts), 1);
    assert_eq!(ed.doc().get(id).unwrap().strokes.len(), 1);
    let acts = tall_drag(&ed, &ctx, "stroke 0 width", 30.0);
    assert_eq!(apply_paint(&mut ed, &acts), 1);
    assert!(ed.doc().get(id).unwrap().strokes[0].width > 1.5);
    let acts = tall_click(&ed, &ctx, "swatch 2");
    assert_eq!(apply_paint(&mut ed, &acts), 1);
    let [r, g, b] = crate::input::PALETTE[2];
    let want = rf_model::Color { r: f32::from(r) / 255.0, g: f32::from(g) / 255.0, b: f32::from(b) / 255.0, a: 1.0 };
    assert_eq!(ed.doc().get(id).unwrap().fills, vec![rf_model::Paint::Solid(want)]);
}

#[test]
fn mixed_lists_show_mixed_and_plus_replaces_them() {
    let (mut ed, id) = with_rect();
    let parent = ed.doc().get(id).unwrap().parent;
    let other = rows(ed.doc(), ed.current_page()).into_iter().map(|r| r.id).find(|o| *o != id && ed.doc().get(*o).unwrap().parent == parent).unwrap();
    ed.select_ids(&[other], false);
    ed.set_fills(Vec::new());
    ed.select_ids(&[id, other], false);
    let ctx = ctx();
    tall_frame(&ctx, &model(&ed), vec![]);
    assert!(rect_of(&ctx, "fill 0 eye").is_none(), "no rows for a mixed list");
    let acts = tall_click(&ed, &ctx, "fill add");
    assert_eq!(apply_paint(&mut ed, &acts), 1);
    assert_eq!(ed.doc().get(id).unwrap().fills, ed.doc().get(other).unwrap().fills);
    assert_eq!(ed.doc().get(id).unwrap().fills.len(), 1);
}

#[test]
fn panel_glyphs_exist_in_the_ui_font() {
    let ctx = ctx();
    ctx.run_ui(raw(egui::vec2(W, H), vec![]), |_| {}).textures_delta.clear();
    let missing: String = "+%°–".chars().filter(|c| !ctx.fonts_mut(|f| f.has_glyph(&FontId::proportional(12.0), *c))).collect();
    assert!(missing.is_empty(), "missing glyphs: {missing:?}");
}
