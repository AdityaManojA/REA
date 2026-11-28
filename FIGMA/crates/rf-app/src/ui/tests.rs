use super::*;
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
    Model { editor: ed, tool: Tool::Select, zoom: 1.0, file_name: "Untitled".into(), dirty: false }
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
    for dy in (0..200).step_by(4) {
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
    let first_row = rows(ed.doc())[0].id;
    assert_eq!(selected, Some(first_row));
    // The Undo button is disabled: clicking all along the top bar never yields Undo.
    for x in (0..W as i32).step_by(6) {
        let acts = click(&ctx, &m, Pos2::new(x as f32, canvas.y0 as f32 / 2.0));
        assert!(!acts.contains(&Action::Undo) && !acts.contains(&Action::Redo), "{acts:?}");
    }
}

// ---- off-screen GPU frame ----

fn block_on<F: std::future::Future>(f: F) -> F::Output {
    let mut cx = std::task::Context::from_waker(std::task::Waker::noop());
    let mut f = std::pin::pin!(f);
    loop {
        if let std::task::Poll::Ready(v) = f.as_mut().poll(&mut cx) {
            return v;
        }
        std::thread::yield_now();
    }
}

#[test]
fn one_ui_frame_draws_through_egui_wgpu_offscreen() {
    let instance = wgpu::Instance::new(wgpu::InstanceDescriptor::new_without_display_handle());
    let Ok(adapter) = block_on(instance.request_adapter(&wgpu::RequestAdapterOptions::default())) else {
        eprintln!("skipped: no GPU adapter");
        return;
    };
    let (device, queue) = block_on(adapter.request_device(&wgpu::DeviceDescriptor::default())).unwrap();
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
    assert!(near(px(4, h - 4), PANEL), "toolbar pixel {:?}", px(4, h - 4));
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
