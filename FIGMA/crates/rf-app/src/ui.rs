//! The UI around the canvas (egui): toolbar, top bar, properties and layers. `panels` lays
//! out one frame and returns what the user asked for as `Action`s, which the app applies
//! after the frame; `Gui` connects egui to the window and draws it onto the surface.

use std::time::Duration;

use egui::{
    Align, Align2, Color32, CornerRadius, DragValue, FontId, Layout, Pos2, Rect, Sense, Shape, Stroke, StrokeKind, Ui,
};
use kurbo::Point;
use rf_editor::Editor;
use rf_model::{Color, NodeId};
use vello::wgpu;
use winit::window::Window;

use crate::canvas::UiWants;
use crate::input::{FileAction, Tool};
use crate::layers::{kind_label, rows, Row};
use crate::props::{summarize, Field, PaintEdit, Summary, Value};

// ---- look ----

const ACCENT: Color32 = Color32::from_rgb(24, 119, 242); // = rf_render::SELECTION_BLUE
const PANEL: Color32 = Color32::from_rgb(44, 44, 46);
const PANEL_DARK: Color32 = Color32::from_rgb(36, 36, 38);
const WIDGET: Color32 = Color32::from_rgb(58, 58, 61);
const HOVER: Color32 = Color32::from_rgb(70, 70, 74);
const TEXT: Color32 = Color32::from_rgb(226, 226, 230);
const TEXT_WEAK: Color32 = Color32::from_rgb(150, 150, 156);
/// Canvas background behind artboards: darker than the panels.
pub const CANVAS: vello::peniko::Color = vello::peniko::Color::from_rgba8(30, 30, 32, 255);

const TOOLBAR_W: f32 = 44.0;
const TOOL_BUTTON: f32 = 32.0;
const RIGHT_PANEL_W: f32 = 248.0;
const ROW_H: f32 = 20.0;
const INDENT: f32 = 12.0;
/// Fill given when the fill checkbox is turned on (the editor's default shape grey).
const DEFAULT_FILL: Color = Color { r: 0.5, g: 0.5, b: 0.5, a: 1.0 };

fn apply_theme(ctx: &egui::Context) {
    ctx.set_theme(egui::Theme::Dark);
    let mut v = egui::Visuals::dark();
    v.panel_fill = PANEL;
    v.window_fill = PANEL;
    v.extreme_bg_color = PANEL_DARK;
    v.faint_bg_color = PANEL_DARK;
    v.override_text_color = Some(TEXT);
    v.selection.bg_fill = ACCENT;
    v.selection.stroke = Stroke::new(1.0, TEXT);
    v.hyperlink_color = ACCENT;
    v.widgets.inactive.weak_bg_fill = WIDGET;
    v.widgets.inactive.bg_fill = WIDGET;
    v.widgets.hovered.weak_bg_fill = HOVER;
    v.widgets.hovered.bg_fill = HOVER;
    v.widgets.active.weak_bg_fill = ACCENT;
    v.widgets.active.bg_fill = ACCENT;
    v.widgets.noninteractive.bg_stroke = Stroke::new(1.0, Color32::from_rgb(30, 30, 32));
    ctx.set_visuals_of(egui::Theme::Dark, v);
    ctx.all_styles_mut(|s| {
        s.spacing.item_spacing = egui::vec2(6.0, 4.0);
        s.spacing.button_padding = egui::vec2(6.0, 2.0);
        s.spacing.interact_size.y = 20.0;
    });
    // Ctrl +/- belong to nobody yet; they must not rescale the whole UI.
    ctx.options_mut(|o| o.zoom_with_keyboard = false);
}

// ---- tools ----

/// One toolbar button. Add a tool here (and an `Icon`) to put it in the toolbar.
pub struct ToolButton {
    pub tool: Tool,
    pub name: &'static str,
    pub shortcut: &'static str,
    pub icon: Icon,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Icon {
    Arrow,
    Rectangle,
    Ellipse,
    Line,
}

pub const TOOLS: &[ToolButton] = &[
    ToolButton { tool: Tool::Select, name: "Select", shortcut: "V", icon: Icon::Arrow },
    ToolButton { tool: Tool::Rectangle, name: "Rectangle", shortcut: "R", icon: Icon::Rectangle },
    ToolButton { tool: Tool::Ellipse, name: "Ellipse", shortcut: "O", icon: Icon::Ellipse },
    ToolButton { tool: Tool::Line, name: "Line", shortcut: "L", icon: Icon::Line },
];

fn paint_icon(p: &egui::Painter, r: Rect, icon: Icon, color: Color32) {
    let s = Stroke::new(1.5, color);
    let r = r.shrink(9.0);
    match icon {
        Icon::Arrow => {
            let at = |x: f32, y: f32| Pos2::new(r.left() + x * r.width(), r.top() + y * r.height());
            let pts = vec![at(0.15, 0.0), at(0.85, 0.62), at(0.5, 0.62), at(0.68, 1.0), at(0.52, 1.0), at(0.35, 0.68), at(0.15, 0.85)];
            p.add(Shape::convex_polygon(vec![at(0.15, 0.0), at(0.85, 0.62), at(0.15, 0.85)], color, Stroke::NONE));
            p.add(Shape::closed_line(pts, s));
        }
        Icon::Rectangle => _ = p.rect_stroke(r, 1.0, s, StrokeKind::Middle),
        Icon::Ellipse => _ = p.circle_stroke(r.center(), r.width() / 2.0, s),
        Icon::Line => _ = p.line_segment([r.left_bottom(), r.right_top()], s),
    }
}

// ---- actions ----

/// What the user asked for in one UI frame.
#[derive(Debug, Clone, PartialEq)]
pub enum Action {
    File(FileAction),
    Undo,
    Redo,
    Tool(Tool),
    ZoomOut,
    ZoomIn,
    Zoom100,
    Fit,
    /// From the layers list; `add` = Shift held.
    Select { id: NodeId, add: bool },
    /// `dragging`: the gesture continues in later frames.
    Geometry { field: Field, value: f64, dragging: bool },
    Paint { edit: PaintEdit, dragging: bool },
    /// The pointer is up: any property gesture is over.
    EndGesture,
}

/// What the panels show: read once per frame from the app.
pub struct Model<'a> {
    pub editor: &'a Editor,
    pub tool: Tool,
    pub zoom: f64,
    pub file_name: String,
    pub dirty: bool,
}

pub struct FrameOut {
    pub actions: Vec<Action>,
    /// The area left for the canvas, logical pixels.
    pub canvas: kurbo::Rect,
}

/// Lays out all panels in the root `ui` for one frame.
pub fn panels(ui: &mut Ui, m: &Model) -> FrameOut {
    let mut out = Vec::new();
    egui::Panel::top("rf-top").resizable(false).show(ui, |ui| top_bar(ui, m, &mut out));
    egui::Panel::left("rf-tools").resizable(false).exact_size(TOOLBAR_W).show(ui, |ui| toolbar(ui, m, &mut out));
    egui::Panel::right("rf-side")
        .resizable(true)
        .default_size(RIGHT_PANEL_W)
        .size_range(200.0..=480.0)
        .show(ui, |ui| side_panel(ui, m, &mut out));
    if !ui.input(|i| i.pointer.any_down()) {
        out.push(Action::EndGesture);
    }
    let r = ui.available_rect_before_wrap();
    let canvas = kurbo::Rect::new(r.min.x.into(), r.min.y.into(), r.max.x.into(), r.max.y.into());
    FrameOut { actions: out, canvas }
}

fn top_bar(ui: &mut Ui, m: &Model, out: &mut Vec<Action>) {
    ui.add_space(4.0);
    ui.horizontal(|ui| {
        let star = if m.dirty { " *" } else { "" };
        ui.label(egui::RichText::new(format!("{}{star}", m.file_name)).strong())
            .on_hover_text(if m.dirty { "Unsaved changes" } else { "Saved" });
        ui.separator();
        let file = [
            ("New", "Ctrl+N", FileAction::New),
            ("Open…", "Ctrl+O", FileAction::Open),
            ("Save", "Ctrl+S (Save As: Ctrl+Shift+S)", FileAction::Save),
            ("Export PNG…", "Ctrl+Shift+E", FileAction::ExportPng),
        ];
        for (label, keys, action) in file {
            if ui.button(label).on_hover_text(keys).clicked() {
                out.push(Action::File(action));
            }
        }
        ui.separator();
        if ui.add_enabled(m.editor.can_undo(), egui::Button::new("Undo")).on_hover_text("Ctrl+Z").clicked() {
            out.push(Action::Undo);
        }
        let redo = egui::Button::new("Redo");
        if ui.add_enabled(m.editor.can_redo(), redo).on_hover_text("Ctrl+Shift+Z / Ctrl+Y").clicked() {
            out.push(Action::Redo);
        }
        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
            // Right to left: last item first.
            if ui.button("Fit").on_hover_text("Fit the document in view").clicked() {
                out.push(Action::Fit);
            }
            if ui.button("100%").on_hover_text("Actual size").clicked() {
                out.push(Action::Zoom100);
            }
            if ui.button("+").on_hover_text("Zoom in (Ctrl + wheel)").clicked() {
                out.push(Action::ZoomIn);
            }
            ui.add_sized([44.0, 20.0], egui::Label::new(format!("{:.0}%", m.zoom * 100.0)));
            if ui.button("−").on_hover_text("Zoom out (Ctrl + wheel)").clicked() {
                out.push(Action::ZoomOut);
            }
        });
    });
    ui.add_space(2.0);
}

fn toolbar(ui: &mut Ui, m: &Model, out: &mut Vec<Action>) {
    ui.add_space(6.0);
    ui.vertical_centered(|ui| {
        for t in TOOLS {
            let (rect, resp) = ui.allocate_exact_size(egui::vec2(TOOL_BUTTON, TOOL_BUTTON), Sense::click());
            let active = m.tool == t.tool;
            let bg = if active {
                ACCENT
            } else if resp.hovered() {
                HOVER
            } else {
                Color32::TRANSPARENT
            };
            ui.painter().rect_filled(rect, 4.0, bg);
            paint_icon(ui.painter(), rect, t.icon, if active { Color32::WHITE } else { TEXT });
            if resp.on_hover_text(format!("{} ({})", t.name, t.shortcut)).clicked() {
                out.push(Action::Tool(t.tool));
            }
        }
    });
}

fn side_panel(ui: &mut Ui, m: &Model, out: &mut Vec<Action>) {
    ui.add_space(6.0);
    ui.label(egui::RichText::new("Properties").strong());
    ui.add_space(2.0);
    match summarize(m.editor) {
        None => _ = ui.label(egui::RichText::new("Nothing selected").color(TEXT_WEAK)),
        Some(s) => properties(ui, &s, out),
    }
    ui.add_space(6.0);
    ui.separator();
    ui.label(egui::RichText::new("Layers").strong());
    layers(ui, m, out);
}

fn to_c32(c: Color) -> Color32 {
    let u = |v: f32| (v.clamp(0.0, 1.0) * 255.0).round() as u8;
    Color32::from_rgba_unmultiplied(u(c.r), u(c.g), u(c.b), u(c.a))
}

fn from_c32(c: Color32) -> Color {
    let [r, g, b, a] = c.to_srgba_unmultiplied().map(|v| f32::from(v) / 255.0);
    Color { r, g, b, a }
}

/// A number field; reports a change as an action. `mixed` shows "Mixed" instead of the value.
fn number(ui: &mut Ui, value: f64, mixed: bool, speed: f64, min: f64, on_change: impl FnOnce(f64, bool) -> Action) -> Option<Action> {
    let mut v = value;
    let mut dv = DragValue::new(&mut v).speed(speed).range(min..=f64::MAX).max_decimals(2).update_while_editing(false);
    if mixed {
        dv = dv.custom_formatter(|_, _| "Mixed".to_string());
    }
    let resp = ui.add_sized([64.0, 20.0], dv);
    (resp.changed() && v != value).then(|| on_change(v, resp.dragged()))
}

/// A colour swatch with a picker; changes while the pointer is down continue one gesture.
fn colour(ui: &mut Ui, c: Color, edit: impl FnOnce(Color) -> PaintEdit) -> Option<Action> {
    let mut c32 = to_c32(c);
    let resp = egui::color_picker::color_edit_button_srgba(ui, &mut c32, egui::color_picker::Alpha::OnlyBlend);
    let dragging = ui.input(|i| i.pointer.any_down());
    (resp.changed() && c32 != to_c32(c)).then(|| Action::Paint { edit: edit(from_c32(c32)), dragging })
}

fn properties(ui: &mut Ui, s: &Summary, out: &mut Vec<Action>) {
    if s.count > 1 {
        ui.label(egui::RichText::new(format!("{} selected", s.count)).color(TEXT_WEAK));
    }
    let b = s.bounds;
    egui::Grid::new("rf-geometry").num_columns(4).spacing([6.0, 4.0]).show(ui, |ui| {
        let fields = [(Field::X, "X", b.x0, f64::MIN), (Field::Y, "Y", b.y0, f64::MIN), (Field::W, "W", b.width(), 1.0), (Field::H, "H", b.height(), 0.0)];
        for (i, (field, label, value, min)) in fields.into_iter().enumerate() {
            ui.label(egui::RichText::new(label).color(TEXT_WEAK));
            out.extend(number(ui, value, false, 1.0, min, |value, dragging| Action::Geometry { field, value, dragging }));
            if i % 2 == 1 {
                ui.end_row();
            }
        }
    });
    ui.horizontal(|ui| {
        ui.label(egui::RichText::new("Rotation").color(TEXT_WEAK));
        let text = match s.rotation {
            Value::Same(d) => format!("{d:.1}°"),
            Value::Mixed => "Mixed".into(),
            Value::None => "–".into(),
        };
        ui.label(text).on_hover_text("Read-only: rf-editor has no rotate call yet");
    });
    if s.radius != Value::None {
        ui.horizontal(|ui| {
            ui.label(egui::RichText::new("Corner radius").color(TEXT_WEAK));
            let text = match s.radius {
                Value::Same(r) => format!("{r:.1}"),
                _ => "Mixed".into(),
            };
            ui.label(text).on_hover_text("Read-only: rf-editor has no corner-radius call yet");
        });
    }

    ui.add_space(4.0);
    ui.label(egui::RichText::new("Fill").strong());
    ui.horizontal(|ui| {
        let on = matches!(s.fill, Value::Same(Some(_)));
        let mut checked = on;
        let cb = egui::Checkbox::new(&mut checked, "").indeterminate(s.fill == Value::Mixed);
        // The editor can set a fill but not remove one: the box can only be turned on.
        let resp = ui.add_enabled(!on, cb).on_disabled_hover_text("Removing a fill needs an rf-editor call that does not exist yet");
        if resp.changed() && checked {
            out.push(Action::Paint { edit: PaintEdit::Fill(DEFAULT_FILL), dragging: false });
        }
        match s.fill {
            Value::Same(Some(c)) => out.extend(colour(ui, c, PaintEdit::Fill)),
            Value::Mixed => {
                ui.label(egui::RichText::new("Mixed").color(TEXT_WEAK));
            }
            _ => {}
        }
    });

    ui.add_space(4.0);
    ui.label(egui::RichText::new("Stroke").strong());
    ui.horizontal(|ui| {
        let mut on = s.stroke_on == Value::Same(true);
        let cb = egui::Checkbox::new(&mut on, "").indeterminate(s.stroke_on == Value::Mixed);
        if ui.add(cb).changed() {
            out.push(Action::Paint { edit: PaintEdit::StrokeOn(on), dragging: false });
        }
        if s.stroke_on != Value::Same(false) {
            match s.stroke_color {
                Value::Same(c) => out.extend(colour(ui, c, PaintEdit::StrokeColor)),
                _ => _ = ui.label(egui::RichText::new("Mixed").color(TEXT_WEAK)),
            }
            let (w, mixed) = match s.stroke_width {
                Value::Same(w) => (w, false),
                _ => (1.0, true),
            };
            out.extend(number(ui, w, mixed, 0.1, 0.0, |v, dragging| Action::Paint { edit: PaintEdit::StrokeWidth(v), dragging }));
        }
    });
}

fn layers(ui: &mut Ui, m: &Model, out: &mut Vec<Action>) {
    let selection = m.editor.selection();
    egui::ScrollArea::vertical().auto_shrink([false, false]).show(ui, |ui| {
        for row in rows(m.editor.doc()) {
            layer_row(ui, &row, selection.contains(&row.id), out);
        }
    });
}

fn layer_row(ui: &mut Ui, row: &Row, selected: bool, out: &mut Vec<Action>) {
    let width = ui.available_width();
    let (rect, resp) = ui.allocate_exact_size(egui::vec2(width, ROW_H), Sense::click());
    let p = ui.painter();
    if selected {
        p.rect_filled(rect, 2.0, ACCENT.gamma_multiply(0.55));
    } else if resp.hovered() {
        p.rect_filled(rect, 2.0, HOVER);
    }
    let dim = if row.visible { TEXT } else { TEXT_WEAK };
    let mut x = rect.left() + 4.0 + row.depth as f32 * INDENT;
    let font = FontId::proportional(12.5);
    let kind = p.text(Pos2::new(x, rect.center().y), Align2::LEFT_CENTER, kind_label(row.kind), FontId::proportional(11.0), TEXT_WEAK);
    x = kind.right() + 6.0;
    p.text(Pos2::new(x, rect.center().y), Align2::LEFT_CENTER, &row.name, font, dim);
    // Read-only status icons on the right: rf-editor has no undoable hide/lock calls yet.
    let lock = Rect::from_center_size(Pos2::new(rect.right() - 12.0, rect.center().y), egui::vec2(12.0, 12.0));
    let eye = lock.translate(egui::vec2(-18.0, 0.0));
    paint_eye(p, eye, row.visible);
    if row.locked {
        paint_lock(p, lock);
    }
    let state = format!(
        "{}{} (visibility and lock are read-only for now)",
        if row.visible { "Visible" } else { "Hidden" },
        if row.locked { ", locked" } else { "" }
    );
    let resp = resp.on_hover_text(state);
    if resp.clicked() {
        out.push(Action::Select { id: row.id, add: ui.input(|i| i.modifiers.shift) });
    }
}

fn paint_eye(p: &egui::Painter, r: Rect, visible: bool) {
    let color = if visible { TEXT_WEAK } else { TEXT_WEAK.gamma_multiply(0.6) };
    let s = Stroke::new(1.0, color);
    let c = r.center();
    let (w, h) = (r.width() / 2.0, r.height() * 0.3);
    let top: Vec<Pos2> = (0..=8).map(|i| {
        let t = i as f32 / 8.0 * std::f32::consts::PI;
        Pos2::new(c.x - w * t.cos(), c.y - h * t.sin())
    }).collect();
    let bottom: Vec<Pos2> = top.iter().map(|q| Pos2::new(q.x, 2.0 * c.y - q.y)).collect();
    p.add(Shape::line(top, s));
    p.add(Shape::line(bottom, s));
    p.circle_filled(c, 1.8, color);
    if !visible {
        p.line_segment([r.left_bottom(), r.right_top()], s);
    }
}

fn paint_lock(p: &egui::Painter, r: Rect) {
    let s = Stroke::new(1.0, TEXT_WEAK);
    let body = Rect::from_min_max(Pos2::new(r.left() + 2.0, r.center().y - 1.0), Pos2::new(r.right() - 2.0, r.bottom()));
    p.rect_filled(body, CornerRadius::same(1), TEXT_WEAK);
    p.circle_stroke(Pos2::new(r.center().x, r.center().y - 1.5), 2.8, s);
}

// ---- egui <-> window and GPU ----

/// A click on a button or checkbox may leave it focused; only text fields should keep the
/// keyboard, so single-key tool shortcuts keep working after clicking the UI.
fn release_button_focus(ctx: &egui::Context) {
    let released = ctx.input(|i| i.pointer.any_released());
    if released && !ctx.text_edit_focused() {
        if let Some(id) = ctx.memory(|m| m.focused()) {
            ctx.memory_mut(|m| m.surrender_focus(id));
        }
    }
}

struct Painted {
    jobs: Vec<egui::ClippedPrimitive>,
    textures: egui::TexturesDelta,
    pixels_per_point: f32,
}

/// Draws tessellated egui output with wgpu (no window needed).
pub struct UiPainter {
    renderer: egui_wgpu::Renderer,
    /// Output of the last frame, until `paint` draws it.
    painted: Option<Painted>,
}

impl UiPainter {
    pub fn new(device: &wgpu::Device, format: wgpu::TextureFormat) -> Self {
        let renderer = egui_wgpu::Renderer::new(device, format, egui_wgpu::RendererOptions::default());
        Self { renderer, painted: None }
    }

    /// Tessellates one frame's shapes and keeps them, with its texture changes, for `paint`.
    pub fn store(&mut self, ctx: &egui::Context, full: egui::FullOutput) {
        let jobs = ctx.tessellate(full.shapes, full.pixels_per_point);
        // A frame that was never drawn (occluded window) still owes its texture changes.
        let textures = match self.painted.take() {
            Some(mut old) => {
                old.textures.append(full.textures_delta);
                old.textures
            }
            None => full.textures_delta,
        };
        self.painted = Some(Painted { jobs, textures, pixels_per_point: full.pixels_per_point });
    }

    /// Draws the stored frame over `view` (which already holds the canvas). Returns command
    /// buffers to submit before `encoder`'s.
    pub fn paint(
        &mut self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        encoder: &mut wgpu::CommandEncoder,
        view: &wgpu::TextureView,
        size: (u32, u32),
    ) -> Vec<wgpu::CommandBuffer> {
        let Some(mut p) = self.painted.take() else { return Vec::new() };
        for (id, deltas) in &p.textures.set {
            for delta in deltas {
                self.renderer.update_texture(device, queue, *id, delta);
            }
        }
        let screen = egui_wgpu::ScreenDescriptor { size_in_pixels: [size.0, size.1], pixels_per_point: p.pixels_per_point };
        let cmds = self.renderer.update_buffers(device, queue, encoder, &p.jobs, &screen);
        let pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
            label: Some("rf ui"),
            color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                view,
                depth_slice: None,
                resolve_target: None,
                ops: wgpu::Operations { load: wgpu::LoadOp::Load, store: wgpu::StoreOp::Store },
            })],
            ..Default::default()
        });
        self.renderer.render(&mut pass.forget_lifetime(), &p.jobs, &screen);
        for id in &p.textures.free {
            self.renderer.free_texture(id);
        }
        p.textures.clear();
        cmds
    }
}

impl Drop for UiPainter {
    fn drop(&mut self) {
        // Undrawn texture changes die with the renderer (egui asserts they were handled).
        if let Some(p) = &mut self.painted {
            p.textures.clear();
        }
    }
}

/// egui state for the window: input translation, the UI context and its painter.
pub struct Gui {
    ctx: egui::Context,
    state: egui_winit::State,
    pub painter: UiPainter,
}

impl Gui {
    pub fn new(window: &Window, device: &wgpu::Device, format: wgpu::TextureFormat) -> Self {
        let ctx = egui::Context::default();
        apply_theme(&ctx);
        let max_side = device.limits().max_texture_dimension_2d as usize;
        let state = egui_winit::State::new(
            ctx.clone(),
            egui::ViewportId::ROOT,
            window,
            Some(window.scale_factor() as f32),
            window.theme(),
            Some(max_side),
        );
        Self { ctx, state, painter: UiPainter::new(device, format) }
    }

    /// Feeds a window event to egui; true when egui needs a repaint for it.
    pub fn on_event(&mut self, window: &Window, event: &winit::event::WindowEvent) -> bool {
        self.state.on_window_event(window, event).repaint
    }

    /// What egui wanted as of its last frame. `cursor` (logical pixels) outside `canvas` is
    /// always over a panel, even if egui has not run a frame since the pointer got there.
    pub fn wants(&self, cursor: Point, canvas: kurbo::Rect) -> UiWants {
        UiWants {
            pointer: self.ctx.egui_wants_pointer_input() || self.ctx.is_pointer_over_egui() || !canvas.contains(cursor),
            keyboard: self.ctx.egui_wants_keyboard_input(),
        }
    }

    /// Runs one UI frame. Returns the frame's output and when egui wants the next frame
    /// (`None` = only on input).
    pub fn run(&mut self, window: &Window, model: &Model) -> (FrameOut, Option<Duration>) {
        let raw = self.state.take_egui_input(window);
        let mut frame = None;
        let mut full = self.ctx.run_ui(raw, |ui| frame = Some(panels(ui, model)));
        release_button_focus(&self.ctx);
        let repaint = full.viewport_output.get(&egui::ViewportId::ROOT).map(|v| v.repaint_delay);
        self.state.handle_platform_output(window, std::mem::take(&mut full.platform_output));
        self.painter.store(&self.ctx, full);
        let frame = frame.unwrap_or(FrameOut { actions: Vec::new(), canvas: kurbo::Rect::ZERO });
        (frame, repaint.filter(|d| *d < Duration::from_secs(3600)))
    }
}

#[cfg(test)]
mod tests;
