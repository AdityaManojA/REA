//! The UI around the canvas (egui): toolbar, top bar, properties and layers. `panels` lays
//! out one frame and returns what the user asked for as `Action`s, which the app applies
//! after the frame; `Gui` connects egui to the window and draws it onto the surface.

use std::time::Duration;

use egui::{
    Align, Align2, Color32, CornerRadius, DragValue, FontId, Layout, Pos2, Rect, Sense, Shape, Stroke, StrokeKind, Ui,
};
use kurbo::Point;
use rf_editor::{AlignMode, Axis, Editor, ZOrder};
use rf_model::{Color, NodeId, TextAlign, TextProps};
use vello::wgpu;
use winit::window::Window;

use crate::canvas::UiWants;
use crate::files::IoCmd;
use crate::input::{AppCommand, EditCmd, FileAction, Tool, ViewToggle};
use crate::layers::{rows, Row};
use rf_model::NodeKind;
use crate::props::{summarize, Field, PaintEdit, Summary, TextEdit, Value};

// ---- look ----

const ACCENT: Color32 = Color32::from_rgb(24, 119, 242); // = rf_render::SELECTION_BLUE
const PANEL: Color32 = Color32::from_rgb(44, 44, 46);
const PANEL_DARK: Color32 = Color32::from_rgb(36, 36, 38);
const WIDGET: Color32 = Color32::from_rgb(58, 58, 61);
const HOVER: Color32 = Color32::from_rgb(70, 70, 74);
const TEXT: Color32 = Color32::from_rgb(226, 226, 230);
const TEXT_WEAK: Color32 = Color32::from_rgb(150, 150, 156);

const TOOLBAR_W: f32 = 44.0;
const TOOL_BUTTON: f32 = 32.0;
const RIGHT_PANEL_W: f32 = 248.0;
const ROW_H: f32 = 20.0;
const INDENT: f32 = 12.0;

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
    Frame,
    Rectangle,
    Ellipse,
    Polygon,
    Star,
    Line,
    Text,
    Pen,
}

pub const TOOLS: &[ToolButton] = &[
    ToolButton { tool: Tool::Select, name: "Select", shortcut: "V", icon: Icon::Arrow },
    ToolButton { tool: Tool::Frame, name: "Frame", shortcut: "F", icon: Icon::Frame },
    ToolButton { tool: Tool::Rectangle, name: "Rectangle", shortcut: "R", icon: Icon::Rectangle },
    ToolButton { tool: Tool::Ellipse, name: "Ellipse", shortcut: "O", icon: Icon::Ellipse },
    ToolButton { tool: Tool::Polygon, name: "Polygon", shortcut: "", icon: Icon::Polygon },
    ToolButton { tool: Tool::Star, name: "Star", shortcut: "", icon: Icon::Star },
    ToolButton { tool: Tool::Line, name: "Line", shortcut: "L", icon: Icon::Line },
    ToolButton { tool: Tool::Text, name: "Text", shortcut: "T", icon: Icon::Text },
    ToolButton { tool: Tool::Pen, name: "Pen", shortcut: "P", icon: Icon::Pen },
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
        Icon::Frame => {
            for f in [0.3, 0.7] {
                let (x, y) = (r.left() + r.width() * f, r.top() + r.height() * f);
                p.line_segment([Pos2::new(x, r.top()), Pos2::new(x, r.bottom())], s);
                p.line_segment([Pos2::new(r.left(), y), Pos2::new(r.right(), y)], s);
            }
        }
        Icon::Rectangle => _ = p.rect_stroke(r, 1.0, s, StrokeKind::Middle),
        Icon::Ellipse => _ = p.circle_stroke(r.center(), r.width() / 2.0, s),
        Icon::Polygon | Icon::Star => {
            let (n, inner) = if icon == Icon::Star { (10, 0.45) } else { (3, 1.0) };
            let pts = (0..n)
                .map(|i| {
                    let a = -std::f32::consts::FRAC_PI_2 + std::f32::consts::TAU * i as f32 / n as f32;
                    let k = if i % 2 == 1 { inner } else { 1.0 } * r.width() / 2.0;
                    r.center() + egui::vec2(a.cos(), a.sin()) * k
                })
                .collect();
            p.add(Shape::closed_line(pts, s));
        }
        Icon::Line => _ = p.line_segment([r.left_bottom(), r.right_top()], s),
        Icon::Text => {
            p.line_segment([r.left_top(), r.right_top()], s);
            p.line_segment([r.center_top(), r.center_bottom()], s);
        }
        Icon::Pen => {
            // A nib: a point at the bottom, shoulders, a slit and a hole.
            let at = |x: f32, y: f32| Pos2::new(r.left() + x * r.width(), r.top() + y * r.height());
            p.add(Shape::closed_line(vec![at(0.5, 1.0), at(0.15, 0.45), at(0.35, 0.0), at(0.65, 0.0), at(0.85, 0.45)], s));
            p.line_segment([at(0.5, 1.0), at(0.5, 0.5)], s);
            p.circle_stroke(at(0.5, 0.42), 1.5, s);
        }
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
    /// An editing command (Edit menu, align buttons).
    Edit(EditCmd),
    /// A clipboard or zoom command (Edit menu).
    Command(AppCommand),
    SetVisible { id: NodeId, visible: bool },
    SetLocked { id: NodeId, locked: bool },
    Rename { id: NodeId, name: String },
    /// The text field took the keyboard: open a text-edit session on `id`.
    TextBegin(NodeId),
    /// The text field's content changed (the session stays open).
    TextContent { id: NodeId, content: String },
    /// The text field let go of the keyboard (focus moved, Esc): commit the session.
    TextCommit,
    TextStyle { id: NodeId, edit: TextEdit, dragging: bool },
    /// `dragging`: the gesture continues in later frames.
    Geometry { field: Field, value: f64, dragging: bool },
    Paint { edit: PaintEdit, dragging: bool },
    /// Import, export or copy-as command (`files::IoCmd`).
    Io(IoCmd),
    /// The pointer is up: any property gesture is over.
    EndGesture,
    /// A View menu toggle.
    View(ViewToggle),
    /// Sets or removes a frame's layout grid.
    SetGrid { id: NodeId, grid: Option<rf_model::LayoutGrid> },
    /// Quick actions, find and replace, version snapshots.
    Panel(crate::palette::PanelAction),
    /// Turn Assistant access (the live MCP server) on or off.
    AssistantAccess,
    /// The assistant panel (wave 7; `assistant_panel`).
    Chat(crate::assistant_panel::ChatCmd),
    /// A page command (pages list, palette, Page Up / Page Down).
    Page(PageCmd),
    /// Clip content, constraints, or a layer moved in the layers list.
    Structure(StructureEdit),
    /// Auto layout (wave 4, part 1; `layout_panel`).
    LayoutEdit(LayoutEdit),
    /// Shared styles (wave 4, part 2; `styles_panel`).
    StyleEdit(styles_panel::StyleEdit),
    /// Components and instances (wave 4, part 3; `components_panel`).
    ComponentEdit(ComponentEdit),
    /// Variables and modes (wave 4, part 4; `variables_panel`).
    VariableEdit(VariableEdit),
    /// Inspect mode and developer handoff (wave 5; `inspect`, `inspect_panel`).
    Inspect(crate::inspect::InspectCmd),
    /// Play the current page's prototype (wave 6; `present`).
    Present,
    /// The Prototype tab: interactions, scrolling, flows, presenter settings (wave 6;
    /// `prototype_panel`).
    Proto(ProtoEdit),
}

/// What the panels show: read once per frame from the app.
pub struct Model<'a> {
    pub editor: &'a Editor,
    pub tool: Tool,
    pub zoom: f64,
    pub file_name: String,
    pub dirty: bool,
    /// Give the text field the keyboard this frame (with its content selected).
    pub focus_text: bool,
    /// Cursor position and dragged size while a canvas drag is in progress, else a notice.
    pub status: Option<String>,
    /// Screen bounds (logical pixels) of the entered group or frame, outlined on the canvas.
    pub entered: Option<kurbo::Rect>,
    /// Rulers, view settings and the numbers drawn over the canvas.
    pub marks: crate::rulers::Marks,
    /// Assistant access is on: its address and calls served.
    pub assistant: Option<crate::mcp_server::Indicator>,
    /// Inspect mode: the side panel inspects instead of editing.
    pub inspect: bool,
    /// The right panel shows the Prototype tab (else Design).
    pub prototype: bool,
    /// The assistant panel's state (`None` in tests that do not show it).
    pub chat: Option<&'a crate::assistant_panel::Chat>,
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
        .show(ui, |ui| pages_panel::side_panel(ui, m, &mut out));
    if let Some(chat) = m.chat.filter(|c| c.open) {
        egui::Panel::right("rf-chat")
            .resizable(true)
            .default_size(crate::assistant_panel::WIDTH)
            .size_range(260.0..=560.0)
            .show(ui, |ui| crate::assistant_panel::show(ui, chat, m.editor, &mut out));
    }
    crate::palette::show(ui.ctx(), m.editor, &mut out);
    crate::find::show(ui.ctx(), m.editor, &mut out);
    crate::snapshots::show(ui.ctx(), &mut out);
    crate::shortcuts::show(ui.ctx(), &mut out);
    variables_panel::window(ui.ctx(), m.editor, &mut out);
    if !ui.input(|i| i.pointer.any_down()) {
        out.push(Action::EndGesture);
    }
    let r = ui.available_rect_before_wrap();
    if let Some(e) = m.entered {
        let e = Rect::from_min_max(Pos2::new(e.x0 as f32, e.y0 as f32), Pos2::new(e.x1 as f32, e.y1 as f32));
        ui.painter_at(r).rect_stroke(e.expand(2.0), 2.0, Stroke::new(1.0, ACCENT.gamma_multiply(0.5)), StrokeKind::Outside);
    }
    crate::rulers::paint(&ui.painter_at(r), r, &m.marks);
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
            ("Export…", "Ctrl+Shift+E: every layer with export settings (all pages), else the current page as a 2× PNG", FileAction::ExportPng),
        ];
        for (label, keys, action) in file {
            if ui.button(label).on_hover_text(keys).clicked() {
                out.push(Action::File(action));
            }
        }
        let io = [
            ("Place image…", "PNG, JPEG, WebP or GIF (first frame) as image-filled rectangles (Ctrl+Shift+K); or drop files on the canvas", IoCmd::PlaceImage),
            ("Import…", "SVG as editable layers, or images", IoCmd::Import),
        ];
        for (label, tip, cmd) in io {
            let r = ui.button(label).on_hover_text(tip);
            test_rect(ui, &format!("file {label}"), r.rect);
            if r.clicked() {
                out.push(Action::Io(cmd));
            }
        }
        ui.separator();
        let undo_tip = m.editor.undo_label().map_or_else(|| "Ctrl+Z".to_string(), |l| format!("Undo {l} (Ctrl+Z)"));
        if ui.add_enabled(m.editor.can_undo(), egui::Button::new("Undo")).on_hover_text(undo_tip).clicked() {
            out.push(Action::Undo);
        }
        let redo = egui::Button::new("Redo");
        if ui.add_enabled(m.editor.can_redo(), redo).on_hover_text("Ctrl+Shift+Z / Ctrl+Y").clicked() {
            out.push(Action::Redo);
        }
        edit_menu(ui, m, out);
        view_menu(ui, m, out);
        pages_panel::help_menu(ui, out);
        let r = ui.button("Present").on_hover_text("Play the page's prototype from the selected frame, else its first flow (Ctrl+Alt+Enter)");
        test_rect(ui, "present", r.rect);
        if r.clicked() {
            out.push(Action::Present);
        }
        let tip = "Inspect mode for developers: read-only canvas, measurements, CSS, annotations and dev links (Shift+D)";
        let r = ui.add(egui::Button::new("Inspect").selected(m.inspect)).on_hover_text(tip);
        test_rect(ui, "inspect toggle", r.rect);
        if r.clicked() {
            out.push(Action::Inspect(crate::inspect::InspectCmd::Toggle));
        }
        let tip = "Ask for changes in plain words: Claude, with your own API key, edits the document";
        let r = ui.add(egui::Button::new("Assistant").selected(m.chat.is_some_and(|c| c.open))).on_hover_text(tip);
        test_rect(ui, "assistant panel toggle", r.rect);
        if r.clicked() {
            out.push(Action::Chat(crate::assistant_panel::ChatCmd::Toggle));
        }
        if let Some(a) = &m.assistant {
            let dot = egui::Button::new(egui::RichText::new("● Assistant").color(Color32::from_rgb(76, 175, 80))).frame(false);
            let r = ui.add(dot).on_hover_text(a.tooltip());
            test_rect(ui, "assistant dot", r.rect);
            if r.clicked() {
                out.push(Action::AssistantAccess);
            }
        }
        if let Some(status) = &m.status {
            ui.separator();
            ui.label(egui::RichText::new(status).color(TEXT_WEAK).monospace());
        }
        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
            // Right to left: last item first.
            if ui.button("Fit").on_hover_text("Fit the page in view (Ctrl+1)").clicked() {
                out.push(Action::Fit);
            }
            if ui.button("Reset").on_hover_text("Zoom to 100% (Ctrl+0)").clicked() {
                out.push(Action::Zoom100);
            }
            if ui.button("+").on_hover_text("Zoom in (Ctrl+=, Ctrl + wheel)").clicked() {
                out.push(Action::ZoomIn);
            }
            ui.add_sized([44.0, 20.0], egui::Label::new(format!("{:.0}%", m.zoom * 100.0)));
            if ui.button("−").on_hover_text("Zoom out (Ctrl+-, Ctrl + wheel)").clicked() {
                out.push(Action::ZoomOut);
            }
        });
    });
    ui.add_space(2.0);
}

/// The Edit menu: clipboard, duplicate and delete, grouping, stacking and flips.
fn edit_menu(ui: &mut Ui, m: &Model, out: &mut Vec<Action>) {
    let any = !m.editor.selection().is_empty();
    let items: [(&str, &str, Action, bool); 14] = [
        ("Cut", "Ctrl+X", Action::Command(AppCommand::Cut), any),
        ("Copy", "Ctrl+C", Action::Command(AppCommand::Copy), any),
        ("Paste", "Ctrl+V", Action::Command(AppCommand::Paste), true),
        ("Paste in place", "Ctrl+Shift+V", Action::Command(AppCommand::PasteInPlace), true),
        ("Duplicate", "Ctrl+D", Action::Edit(EditCmd::Duplicate), any),
        ("Delete", "Del", Action::Edit(EditCmd::Delete), any),
        ("Group", "Ctrl+G", Action::Edit(EditCmd::Group), any),
        ("Ungroup", "Ctrl+Shift+G", Action::Edit(EditCmd::Ungroup), any),
        ("Bring to front", "]", Action::Edit(EditCmd::Order(ZOrder::Front)), any),
        ("Bring forward", "Ctrl+]", Action::Edit(EditCmd::Order(ZOrder::Forward)), any),
        ("Send backward", "Ctrl+[", Action::Edit(EditCmd::Order(ZOrder::Backward)), any),
        ("Send to back", "[", Action::Edit(EditCmd::Order(ZOrder::Back)), any),
        ("Flip horizontal", "Shift+H", Action::Edit(EditCmd::Flip(Axis::Horizontal)), any),
        ("Flip vertical", "Shift+V", Action::Edit(EditCmd::Flip(Axis::Vertical)), any),
    ];
    let menu = ui.menu_button("Edit", |ui| {
        for (i, (label, keys, action, enabled)) in items.into_iter().enumerate() {
            if matches!(i, 4 | 6 | 8 | 12) {
                ui.separator();
            }
            let r = ui.add_enabled(enabled, egui::Button::new(label).shortcut_text(keys));
            test_rect(ui, &format!("edit {label}"), r.rect);
            if r.clicked() {
                out.push(action);
                ui.close();
            }
        }
        ui.separator();
        for (label, cmd) in [("Copy as PNG", IoCmd::CopyAsPng), ("Copy as SVG", IoCmd::CopyAsSvg)] {
            let r = ui.add_enabled(any, egui::Button::new(label));
            test_rect(ui, &format!("edit {label}"), r.rect);
            if r.clicked() {
                out.push(Action::Io(cmd));
                ui.close();
            }
        }
        let r = ui.add_enabled(any, egui::Button::new("Copy as CSS"));
        test_rect(ui, "edit Copy as CSS", r.rect);
        if r.clicked() {
            out.push(Action::Inspect(crate::inspect::InspectCmd::CopyCss(rf_io::CssUnit::Px)));
            ui.close();
        }
    });
    test_rect(ui, "edit", menu.response.rect);
}

/// Layout grid of a single selected frame: on or off, and its cell size. One undo step per
/// change: a drag on the size applies when it ends, a typed size when it is committed.
fn layout_grid_row(ui: &mut Ui, m: &Model, out: &mut Vec<Action>) {
    let &[id] = m.editor.selection() else { return };
    let Some(n) = m.editor.doc().get(id).filter(|n| n.kind == NodeKind::Frame) else { return };
    let grid = n.layout_grid;
    ui.horizontal(|ui| {
        let mut on = grid.is_some();
        let r = ui.checkbox(&mut on, "Layout grid").on_hover_text("Uniform grid over the frame (Ctrl+' shows or hides all)");
        test_rect(ui, "grid on", r.rect);
        if r.changed() {
            out.push(Action::SetGrid { id, grid: on.then(rf_model::LayoutGrid::default) });
        }
        let Some(g) = grid else { return };
        let key = egui::Id::unique(("rf-grid-cell", id));
        let mut cell = ui.data(|d| d.get_temp::<f64>(key)).unwrap_or(g.cell);
        let range = rf_model::MIN_GRID_CELL..=rf_model::MAX_GRID_CELL;
        let r = ui.add(DragValue::new(&mut cell).range(range).speed(0.25).max_decimals(2).update_while_editing(false));
        test_rect(ui, "grid cell", r.rect);
        if r.dragged() {
            ui.data_mut(|d| d.insert_temp(key, cell));
        } else {
            ui.data_mut(|d| d.remove::<f64>(key));
            if (r.drag_stopped() || r.changed()) && cell != g.cell {
                out.push(Action::SetGrid { id, grid: Some(rf_model::LayoutGrid { cell, ..g }) });
            }
        }
    });
}

/// The View menu: rulers, guides, grids and snapping (checkable), and zoom.
fn view_menu(ui: &mut Ui, m: &Model, out: &mut Vec<Action>) {
    let o = m.marks.opts;
    let toggles = [
        ("Rulers", "Shift+R", ViewToggle::Rulers, o.rulers),
        ("Guides", "Ctrl+;", ViewToggle::Guides, o.guides),
        ("Layout grids", "Ctrl+'", ViewToggle::LayoutGrids, o.grids),
        ("Snap to objects", "Ctrl held: off", ViewToggle::SnapObjects, o.snap_objects),
        ("Snap to pixel grid", "", ViewToggle::SnapPixels, o.snap_pixels),
    ];
    let zoom = [
        ("Zoom in", "Ctrl+=", Action::ZoomIn),
        ("Zoom out", "Ctrl+-", Action::ZoomOut),
        ("Zoom to 100%", "Ctrl+0", Action::Zoom100),
        ("Zoom to fit", "Ctrl+1", Action::Fit),
    ];
    let menu = ui.menu_button("View", |ui| {
        for (label, keys, t, on) in toggles {
            let r = ui.add(egui::Button::new(label).selected(on).shortcut_text(keys));
            test_rect(ui, &format!("view {label}"), r.rect);
            if r.clicked() {
                out.push(Action::View(t));
                ui.close();
            }
        }
        ui.separator();
        let tip = "Let an AI assistant on this computer (an MCP client) read and edit this document live";
        let r = ui.add(egui::Button::new("Assistant access").selected(m.assistant.is_some())).on_hover_text(tip);
        test_rect(ui, "view Assistant access", r.rect);
        if r.clicked() {
            out.push(Action::AssistantAccess);
            ui.close();
        }
        ui.separator();
        for (label, keys, action) in zoom {
            let r = ui.add(egui::Button::new(label).shortcut_text(keys));
            test_rect(ui, &format!("view {label}"), r.rect);
            if r.clicked() {
                out.push(action);
                ui.close();
            }
        }
    });
    test_rect(ui, "view", menu.response.rect);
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
            let tip = if t.shortcut.is_empty() { t.name.to_owned() } else { format!("{} ({})", t.name, t.shortcut) };
            if resp.on_hover_text(tip).clicked() {
                out.push(Action::Tool(t.tool));
            }
        }
    });
}

/// The align and distribute buttons: (command, tooltip).
const ALIGN_BUTTONS: [(EditCmd, &str); 8] = [
    (EditCmd::Align(AlignMode::Left), "Align left (Alt+A)"),
    (EditCmd::Align(AlignMode::HCenter), "Align horizontal centres (Alt+H)"),
    (EditCmd::Align(AlignMode::Right), "Align right (Alt+D)"),
    (EditCmd::Align(AlignMode::Top), "Align top (Alt+W)"),
    (EditCmd::Align(AlignMode::VMiddle), "Align vertical middles (Alt+V)"),
    (EditCmd::Align(AlignMode::Bottom), "Align bottom (Alt+S)"),
    (EditCmd::Distribute(Axis::Horizontal), "Distribute horizontal spacing (Alt+Shift+H)"),
    (EditCmd::Distribute(Axis::Vertical), "Distribute vertical spacing (Alt+Shift+V)"),
];

/// Align (one layer: to its container) and distribute (three or more) buttons; each is
/// enabled only when it can do something.
fn align_row(ui: &mut Ui, ed: &Editor, out: &mut Vec<Action>) {
    let (align, distribute) = (ed.can_align(), ed.can_distribute());
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 2.0;
        for (i, (cmd, tip)) in ALIGN_BUTTONS.into_iter().enumerate() {
            if i == 6 {
                ui.add_space(6.0);
            }
            let enabled = if matches!(cmd, EditCmd::Distribute(_)) { distribute } else { align };
            let sense = if enabled { Sense::click() } else { Sense::hover() };
            let (rect, resp) = ui.allocate_exact_size(egui::vec2(22.0, 22.0), sense);
            test_rect(ui, &format!("align {i}"), rect);
            if enabled && resp.hovered() {
                ui.painter().rect_filled(rect, 3.0, HOVER);
            }
            paint_align_icon(ui.painter(), rect, cmd, if enabled { TEXT } else { TEXT_WEAK.gamma_multiply(0.5) });
            let tip = if i < 6 { format!("{tip}\nOne layer aligns to its container") } else { format!("{tip}\nNeeds three or more layers") };
            if resp.on_hover_text(tip).clicked() && enabled {
                out.push(Action::Edit(cmd));
            }
        }
    });
    ui.add_space(2.0);
}

/// A small glyph per align / distribute command: the reference line and two bars.
fn paint_align_icon(p: &egui::Painter, r: Rect, cmd: EditCmd, color: Color32) {
    let r = r.shrink(5.0);
    let s = Stroke::new(1.0, color);
    // Drawn for the horizontal family (x in 0..1 across, y down); vertical ones transposed.
    let (vertical, line, bars): (bool, Option<f32>, [(f32, f32, f32); 2]) = match cmd {
        EditCmd::Align(AlignMode::Left) => (false, Some(0.0), [(0.0, 0.9, 0.25), (0.0, 0.55, 0.7)]),
        EditCmd::Align(AlignMode::HCenter) => (false, Some(0.5), [(0.05, 0.95, 0.25), (0.25, 0.75, 0.7)]),
        EditCmd::Align(AlignMode::Right) => (false, Some(1.0), [(0.1, 1.0, 0.25), (0.45, 1.0, 0.7)]),
        EditCmd::Align(AlignMode::Top) => (true, Some(0.0), [(0.0, 0.9, 0.25), (0.0, 0.55, 0.7)]),
        EditCmd::Align(AlignMode::VMiddle) => (true, Some(0.5), [(0.05, 0.95, 0.25), (0.25, 0.75, 0.7)]),
        EditCmd::Align(AlignMode::Bottom) => (true, Some(1.0), [(0.1, 1.0, 0.25), (0.45, 1.0, 0.7)]),
        EditCmd::Distribute(Axis::Horizontal) => (true, None, [(0.1, 0.9, 0.2), (0.1, 0.9, 0.8)]),
        _ => (false, None, [(0.1, 0.9, 0.2), (0.1, 0.9, 0.8)]),
    };
    let at = |a: f32, b: f32| {
        let (x, y) = if vertical { (b, a) } else { (a, b) };
        Pos2::new(r.left() + x * r.width(), r.top() + y * r.height())
    };
    match line {
        Some(l) => _ = p.line_segment([at(l, -0.1), at(l, 1.1)], s),
        // Distribute: the two outer edges.
        None => {
            p.line_segment([at(-0.1, 0.0), at(1.1, 0.0)], s);
            p.line_segment([at(-0.1, 1.0), at(1.1, 1.0)], s);
        }
    }
    for (a0, a1, b) in bars {
        let (q0, q1) = (at(a0, b - 0.12), at(a1, b + 0.12));
        p.rect_filled(Rect::from_two_pos(q0, q1), 1.0, color);
    }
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

fn properties(ui: &mut Ui, m: &Model, s: &Summary, focus_text: bool, out: &mut Vec<Action>) {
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
        ui.label(egui::RichText::new("Rotation°").color(TEXT_WEAK));
        let (d, mixed) = match s.rotation {
            Value::Same(d) => (d, false),
            _ => (0.0, true),
        };
        let edit = |v, dragging| Action::Paint { edit: PaintEdit::Rotation(v), dragging };
        out.extend(number(ui, d, mixed, 1.0, f64::MIN, edit));
        if s.radius != Value::None {
            ui.label(egui::RichText::new("Radius").color(TEXT_WEAK));
            let (r, mixed) = match s.radius {
                Value::Same(r) => (r, false),
                _ => (0.0, true),
            };
            out.extend(number(ui, r, mixed, 0.5, 0.0, |v, dragging| Action::Paint { edit: PaintEdit::Radius(v), dragging }));
        }
    });
    shape_section(ui, s, out);
    variables_panel::bind_row(ui, m, variables_panel::Group::Size, out);
    if let Some((id, view)) = &s.text {
        text_section(ui, *id, view, focus_text, out);
        variables_panel::bind_row(ui, m, variables_panel::Group::Text, out);
    }

    paint_panel::appearance(ui, &s.appearance, out);
    variables_panel::bind_row(ui, m, variables_panel::Group::Appearance, out);
    effects_panel::section(ui, &s.effects, out);
}

/// Independent corner radii (behind a toggle), ellipse arcs and polygon / star counts and ratio.
fn shape_section(ui: &mut Ui, s: &Summary, out: &mut Vec<Action>) {
    if s.arc_start != Value::None {
        // Start in degrees; sweep and ratio in percent, as Figma shows them.
        ui.horizontal_wrapped(|ui| {
            let fields = [
                ("start", "Start°", s.arc_start, 1.0),
                ("sweep", "Sweep %", s.arc_sweep.map(|v| v / 3.6), 0.5),
                ("ratio", "Ratio %", s.arc_ratio.map(|v| v * 100.0), 0.5),
            ];
            for (i, (key, label, value, speed)) in fields.into_iter().enumerate() {
                let edit = move |v: f64| match i {
                    0 => PaintEdit::EllipseArc(Some(v), None, None),
                    1 => PaintEdit::EllipseArc(None, Some(v * 3.6), None),
                    _ => PaintEdit::EllipseArc(None, None, Some(v / 100.0)),
                };
                ui.label(egui::RichText::new(label).color(TEXT_WEAK));
                let (v, mixed) = match value {
                    Value::Same(v) => (v, false),
                    _ => (0.0, true),
                };
                let min = if i == 0 { f64::MIN } else { 0.0 };
                let r = number_with_rect(ui, v, mixed, speed, min, |v, dragging| Action::Paint { edit: edit(v), dragging }, out);
                test_rect(ui, &format!("arc {key}"), r);
            }
        });
    }
    if let Value::Same(radii) = s.radii {
        let key = egui::Id::unique("rf-independent-corners");
        let mut open = ui.data(|d| d.get_temp::<bool>(key)).unwrap_or(false);
        let r = ui.toggle_value(&mut open, "Independent corners");
        test_rect(ui, "corners", r.rect);
        ui.data_mut(|d| d.insert_temp(key, open));
        if open {
            egui::Grid::new("rf-corners").num_columns(4).spacing([6.0, 4.0]).show(ui, |ui| {
                for (i, label) in ["TL", "TR", "BR", "BL"].into_iter().enumerate() {
                    ui.label(egui::RichText::new(label).color(TEXT_WEAK));
                    let edit = |v, dragging| {
                        let mut new = radii;
                        new[i] = v;
                        Action::Paint { edit: PaintEdit::Radii(new), dragging }
                    };
                    let r = number_with_rect(ui, radii[i], false, 0.5, 0.0, edit, out);
                    test_rect(ui, &format!("corner {i}"), r);
                    if i % 2 == 1 {
                        ui.end_row();
                    }
                }
            });
        }
    }
    if s.point_count == Value::None {
        return;
    }
    ui.horizontal(|ui| {
        ui.label(egui::RichText::new("Count").color(TEXT_WEAK));
        let (n, mixed) = match s.point_count {
            Value::Same(n) => (f64::from(n), false),
            _ => (5.0, true),
        };
        let edit = |v: f64, dragging| Action::Paint { edit: PaintEdit::PointCount(v.round().clamp(3.0, 60.0) as u32), dragging };
        let r = number_with_rect(ui, n, mixed, 0.1, f64::from(rf_model::MIN_POINT_COUNT), edit, out);
        test_rect(ui, "count", r);
        if s.star_ratio != Value::None {
            ui.label(egui::RichText::new("Ratio").color(TEXT_WEAK));
            let (v, mixed) = match s.star_ratio {
                Value::Same(v) => (v, false),
                _ => (0.5, true),
            };
            let edit = |v: f64, dragging| Action::Paint { edit: PaintEdit::StarRatio(v), dragging };
            let r = number_with_rect(ui, v, mixed, 0.005, rf_model::MIN_STAR_RATIO, edit, out);
            test_rect(ui, "ratio", r);
        }
    });
}

/// `number`, pushing its action into `out` and returning the field's rect.
fn number_with_rect(ui: &mut Ui, value: f64, mixed: bool, speed: f64, min: f64, on_change: impl FnOnce(f64, bool) -> Action, out: &mut Vec<Action>) -> Rect {
    let mut v = value;
    let mut dv = DragValue::new(&mut v).speed(speed).range(min..=f64::MAX).max_decimals(2).update_while_editing(false);
    if mixed {
        dv = dv.custom_formatter(|_, _| "Mixed".to_string());
    }
    let resp = ui.add_sized([64.0, 20.0], dv);
    out.extend((resp.changed() && v != value).then(|| on_change(v, resp.dragged())));
    resp.rect
}

/// Content, font size and alignment of the single selected text node. The field's focus
/// opens and commits the text-edit session; each change is applied live. Character styles
/// show the selection's while the text is edited on the canvas ("Mixed" where they differ)
/// and apply to it.
fn text_section(ui: &mut Ui, id: NodeId, view: &crate::text::TextView, focus: bool, out: &mut Vec<Action>) {
    let (props, mixed) = (&view.props, &view.mixed);
    ui.add_space(4.0);
    ui.horizontal(|ui| {
        ui.label(egui::RichText::new(if view.editing { "Text (selection)" } else { "Text" }).strong());
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| styles_panel::style_picker(ui, rf_editor::StyleSlot::Text, out));
    });
    let mut content = props.content.clone();
    let field = egui::TextEdit::multiline(&mut content).id_salt(("rf-text", id)).desired_rows(3).desired_width(f32::INFINITY);
    let resp = ui.add(field);
    if focus {
        resp.request_focus();
        let mut state = egui::text_edit::TextEditState::load(ui.ctx(), resp.id).unwrap_or_default();
        state.cursor.set_char_range(Some(egui::text_selection::CCursorRange::select_all_str(&content)));
        state.store(ui.ctx(), resp.id);
    }
    // A focus request gives the focus without a `gained_focus` report.
    if focus || resp.gained_focus() {
        out.push(Action::TextBegin(id));
    }
    if resp.changed() {
        out.push(Action::TextContent { id, content });
    }
    if resp.lost_focus() {
        out.push(Action::TextCommit);
    }
    ui.horizontal(|ui| {
        ui.label(egui::RichText::new("Size").color(TEXT_WEAK));
        let edit = |v, dragging| Action::TextStyle { id, edit: TextEdit::FontSize(v), dragging };
        let r = number_with_rect(ui, props.font_size, mixed.font_size, 0.5, rf_model::MIN_FONT_SIZE, edit, out);
        test_rect(ui, "font size", r);
        ui.label(egui::RichText::new("Letter").color(TEXT_WEAK)).on_hover_text("Letter spacing");
        let edit = |v: f64, dragging| Action::TextStyle { id, edit: TextEdit::LetterSpacing(v as f32), dragging };
        let r = number_with_rect(ui, f64::from(props.letter_spacing), mixed.letter_spacing, 0.1, -f64::from(rf_model::MAX_SPACING), edit, out);
        test_rect(ui, "letter", r);
    });
    text_colour_row(ui, id, view, out);
    text_layout_rows(ui, id, props, mixed, out);
    typography(ui, id, props, mixed, out);
}

/// The characters' colour: while editing on the canvas a colour for the selection; else,
/// when parts of the text have their own colours, "Mixed" and a reset to the node's fills.
fn text_colour_row(ui: &mut Ui, id: NodeId, view: &crate::text::TextView, out: &mut Vec<Action>) {
    if !view.editing && !view.mixed.fill && view.props.runs.iter().all(|r| r.style.fill.is_none()) {
        return;
    }
    ui.horizontal(|ui| {
        ui.label(egui::RichText::new("Colour").color(TEXT_WEAK)).on_hover_text("Colour of these characters");
        if view.editing {
            let start = view.fill.unwrap_or(Color { r: 0.0, g: 0.0, b: 0.0, a: 1.0 });
            let mut c32 = to_c32(start);
            let r = egui::color_picker::color_edit_button_srgba(ui, &mut c32, egui::color_picker::Alpha::OnlyBlend);
            test_rect(ui, "text colour", r.rect);
            if r.changed() && c32 != to_c32(start) {
                out.push(Action::TextStyle { id, edit: TextEdit::Fill(Some(from_c32(c32))), dragging: false });
            }
        }
        if view.mixed.fill {
            ui.label(egui::RichText::new("Mixed").color(TEXT_WEAK));
        }
        let r = ui.button("Reset").on_hover_text("Use the layer's fill");
        test_rect(ui, "text colour reset", r.rect);
        if r.clicked() {
            out.push(Action::TextStyle { id, edit: TextEdit::Fill(None), dragging: false });
        }
    });
}

/// One row of mutually exclusive choices; a click on another one becomes a text style.
fn choices<T: Copy + PartialEq>(ui: &mut Ui, label: &str, id: NodeId, current: T, items: &[(T, &str, &str)], edit: impl Fn(T) -> TextEdit, out: &mut Vec<Action>) {
    ui.horizontal(|ui| {
        ui.label(egui::RichText::new(label).color(TEXT_WEAK));
        ui.spacing_mut().item_spacing.x = 3.0;
        for &(value, text, key) in items {
            let r = ui.selectable_label(current == value, text);
            test_rect(ui, key, r.rect);
            if r.clicked() && current != value {
                out.push(Action::TextStyle { id, edit: edit(value), dragging: false });
            }
        }
    });
}

/// Alignment, line height, paragraph spacing, case, decoration, vertical alignment and
/// auto-resize mode of the single selected text node.
fn text_layout_rows(ui: &mut Ui, id: NodeId, props: &TextProps, mixed: &rf_model::MixedStyle, out: &mut Vec<Action>) {
    use rf_model::{LineHeight, TextAutoResize as R, TextCase as C, TextVerticalAlign as V};
    let aligns = [(TextAlign::Left, "Left", "align left"), (TextAlign::Center, "Centre", "align centre"), (TextAlign::Right, "Right", "align right"), (TextAlign::Justify, "Justify", "align justify")];
    choices(ui, "Align", id, props.align, &aligns, TextEdit::Align, out);
    // Line height: a value (Auto shows "Auto") and its unit; a unit change converts.
    ui.horizontal(|ui| {
        ui.label(egui::RichText::new("Line").color(TEXT_WEAK)).on_hover_text("Line height");
        let fs = props.font_size as f32;
        let (mut v, auto) = match props.line_height {
            LineHeight::Auto => (fs * 1.2, true),
            LineHeight::Px(v) | LineHeight::Percent(v) => (v, false),
        };
        let start = v;
        let mut dv = DragValue::new(&mut v).speed(0.5).range(1.0..=1000.0).max_decimals(1).update_while_editing(false);
        if auto {
            dv = dv.custom_formatter(|_, _| "Auto".to_string());
        }
        let r = ui.add_sized([56.0, 20.0], dv);
        test_rect(ui, "line value", r.rect);
        if r.changed() && v != start {
            let lh = if matches!(props.line_height, LineHeight::Percent(_)) { LineHeight::Percent(v) } else { LineHeight::Px(v) };
            out.push(Action::TextStyle { id, edit: TextEdit::LineHeight(lh), dragging: r.dragged() });
        }
        ui.spacing_mut().item_spacing.x = 3.0;
        let px = match props.line_height {
            LineHeight::Auto => (fs * 1.2).round(),
            LineHeight::Px(v) => v,
            LineHeight::Percent(p) => (p * fs / 100.0).round(),
        };
        let units = [(LineHeight::Auto, "Auto", "line auto"), (LineHeight::Percent((px / fs * 100.0).round()), "%", "line %"), (LineHeight::Px(px), "px", "line px")];
        for (lh, text, key) in units {
            let on = std::mem::discriminant(&lh) == std::mem::discriminant(&props.line_height);
            let r = ui.selectable_label(on, text);
            test_rect(ui, key, r.rect);
            if r.clicked() && !on {
                out.push(Action::TextStyle { id, edit: TextEdit::LineHeight(lh), dragging: false });
            }
        }
    });
    ui.horizontal(|ui| {
        ui.label(egui::RichText::new("Paragraph").color(TEXT_WEAK)).on_hover_text("Space between paragraphs");
        let edit = |v: f64, dragging| Action::TextStyle { id, edit: TextEdit::ParagraphSpacing(v as f32), dragging };
        let r = number_with_rect(ui, f64::from(props.paragraph_spacing), false, 0.5, 0.0, edit, out);
        test_rect(ui, "paragraph", r);
    });
    ui.horizontal(|ui| {
        ui.label(egui::RichText::new("Case").color(TEXT_WEAK));
        ui.spacing_mut().item_spacing.x = 3.0;
        for (c, text, key, tip) in [(C::Original, "—", "case original", "As typed"), (C::Upper, "AB", "case upper", "Upper case"), (C::Lower, "ab", "case lower", "Lower case"), (C::Title, "Ab", "case title", "Title case")] {
            let r = ui.selectable_label(props.case == c, text).on_hover_text(tip);
            test_rect(ui, key, r.rect);
            if r.clicked() && props.case != c {
                out.push(Action::TextStyle { id, edit: TextEdit::Case(c), dragging: false });
            }
        }
        ui.add_space(6.0);
        // Mixed shows as off; a click turns it on everywhere.
        let underline = props.underline && !mixed.underline;
        let r = ui.selectable_label(underline, egui::RichText::new("U").underline()).on_hover_text(if mixed.underline { "Underline (mixed)" } else { "Underline" });
        test_rect(ui, "underline", r.rect);
        if r.clicked() {
            out.push(Action::TextStyle { id, edit: TextEdit::Underline(!underline), dragging: false });
        }
        let strike = props.strikethrough && !mixed.strikethrough;
        let r = ui.selectable_label(strike, egui::RichText::new("S").strikethrough()).on_hover_text(if mixed.strikethrough { "Strikethrough (mixed)" } else { "Strikethrough" });
        test_rect(ui, "strikethrough", r.rect);
        if r.clicked() {
            out.push(Action::TextStyle { id, edit: TextEdit::Strikethrough(!strike), dragging: false });
        }
    });
    let valign = [(V::Top, "Top", "valign top"), (V::Middle, "Middle", "valign middle"), (V::Bottom, "Bottom", "valign bottom")];
    choices(ui, "Vertical", id, props.vertical_align, &valign, TextEdit::VerticalAlign, out);
    let modes = [(R::WidthAndHeight, "Auto width", "resize width"), (R::Height, "Auto height", "resize height"), (R::Fixed, "Fixed", "resize fixed")];
    choices(ui, "Box", id, props.auto_resize, &modes, TextEdit::AutoResize, out);
}

/// CSS weight steps and their names, for the weight picker.
const WEIGHT_NAMES: [(u16, &str); 9] = [
    (100, "Thin"),
    (200, "ExtraLight"),
    (300, "Light"),
    (400, "Regular"),
    (500, "Medium"),
    (600, "SemiBold"),
    (700, "Bold"),
    (800, "ExtraBold"),
    (900, "Black"),
];

fn weight_name(w: u16) -> String {
    WEIGHT_NAMES.iter().find(|(v, _)| *v == w).map_or_else(|| w.to_string(), |(_, n)| (*n).to_owned())
}

/// Family picker (searchable; bundled families first), weight and italic of the single
/// selected text node. Entries are drawn in the UI font, not previewed in their own face.
fn typography(ui: &mut Ui, id: NodeId, props: &TextProps, mixed: &rf_model::MixedStyle, out: &mut Vec<Action>) {
    let shown = if props.family.is_empty() { rf_render::DEFAULT_FAMILY } else { props.family.as_str() };
    let listed = crate::props::family_info(&props.family);
    // An unlisted family renders in the default family, so offer the default's styles.
    let info = listed.or_else(|| crate::props::family_info(""));
    let style = |edit| Action::TextStyle { id, edit, dragging: false };
    ui.horizontal(|ui| {
        ui.label(egui::RichText::new("Font").color(TEXT_WEAK));
        let label = if mixed.family {
            "Mixed".to_owned()
        } else if listed.is_some() {
            shown.to_owned()
        } else {
            format!("{shown} (missing)")
        };
        let opened = ui.make_persistent_id(("rf-font-open", id));
        let combo = egui::ComboBox::from_id_salt(("rf-font", id))
            .selected_text(label)
            .width(ui.available_width())
            .height(320.0)
            .close_behavior(egui::PopupCloseBehavior::CloseOnClickOutside)
            .show_ui(ui, |ui| {
                if let Some(name) = family_list(ui, opened, shown) {
                    ui.close();
                    if name != shown {
                        out.push(style(TextEdit::Family(name)));
                    }
                }
            });
        test_rect(ui, "font", combo.response.rect);
        if combo.inner.is_none() {
            ui.data_mut(|d| d.remove::<String>(opened));
        }
    });
    let Some(info) = info else { return };
    ui.horizontal(|ui| {
        if info.weights.len() > 1 {
            ui.label(egui::RichText::new("Weight").color(TEXT_WEAK));
            let weight = if mixed.weight { "Mixed".to_owned() } else { weight_name(props.weight) };
            let combo = egui::ComboBox::from_id_salt(("rf-weight", id)).selected_text(weight).width(104.0).show_ui(ui, |ui| {
                for &w in &info.weights {
                    let r = ui.selectable_label(w == props.weight, weight_name(w));
                    test_rect(ui, &format!("weight {w}"), r.rect);
                    if r.clicked() && w != props.weight {
                        out.push(style(TextEdit::Weight(w)));
                    }
                }
            });
            test_rect(ui, "weight", combo.response.rect);
        }
        let mut italic = props.italic && !mixed.italic;
        let label = if mixed.italic { "Italic (mixed)" } else { "Italic" };
        let r = ui
            .add_enabled(info.has_italic || props.italic, egui::Checkbox::new(&mut italic, label))
            .on_disabled_hover_text("This family has no italic");
        test_rect(ui, "italic", r.rect);
        if r.changed() {
            out.push(style(TextEdit::Italic(italic)));
        }
    });
}

/// The family popup: a search field (focused on open; Enter picks the first match) over
/// the bundled then system families. Returns the clicked family. `state` holds the query.
fn family_list(ui: &mut Ui, state: egui::Id, current: &str) -> Option<String> {
    let first_frame = ui.data(|d| d.get_temp::<String>(state).is_none());
    let mut query = ui.data_mut(|d| d.get_temp_mut_or_default::<String>(state).clone());
    let field = ui.add(egui::TextEdit::singleline(&mut query).hint_text("Search fonts").desired_width(f32::INFINITY));
    if first_frame {
        field.request_focus();
    }
    let enter = field.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter));
    ui.data_mut(|d| d.insert_temp(state, query.clone()));
    let needle = query.trim().to_lowercase();
    let matches = rf_render::font_families().iter().filter(|f| needle.is_empty() || f.name.to_lowercase().contains(&needle));
    if enter {
        return matches.clone().next().map(|f| f.name.clone());
    }
    let mut picked = None;
    egui::ScrollArea::vertical().max_height(280.0).show(ui, |ui| {
        let mut heading = None;
        for f in matches {
            if heading != Some(f.bundled) {
                heading = Some(f.bundled);
                ui.label(egui::RichText::new(if f.bundled { "Bundled" } else { "System" }).small().color(TEXT_WEAK));
            }
            let r = ui.selectable_label(f.name == current, &f.name);
            test_rect(ui, &format!("family {}", f.name), r.rect);
            if r.clicked() {
                picked = Some(f.name.clone());
            }
        }
    });
    picked
}

/// Tests find widgets by the rects recorded here; a no-op in the app.
#[cfg(test)]
fn test_rect(ui: &Ui, key: &str, rect: Rect) {
    ui.ctx().data_mut(|d| d.insert_temp(egui::Id::unique(("rf-test-rect", key)), rect));
}

#[cfg(not(test))]
fn test_rect(_: &Ui, _: &str, _: Rect) {}

/// `test_rect` for the app's other UI modules (palette, find, versions).
pub(crate) fn record_rect(ui: &Ui, key: &str, rect: Rect) {
    test_rect(ui, key, rect);
}

/// Layer rename in progress: node, edited name, and whether the field still has to take
/// the keyboard. Kept in egui's memory between frames.
type Renaming = (NodeId, String, bool);

/// One row of the layers list; its response (dragging it moves the layer).
fn layer_row(ui: &mut Ui, row: &Row, selected: bool, out: &mut Vec<Action>) -> egui::Response {
    let width = ui.available_width();
    let (rect, resp) = ui.allocate_exact_size(egui::vec2(width, ROW_H), Sense::click_and_drag());
    let lock = Rect::from_center_size(Pos2::new(rect.right() - 12.0, rect.center().y), egui::vec2(12.0, 12.0));
    let eye = lock.translate(egui::vec2(-18.0, 0.0));
    // Added after the row, so they take the clicks over it.
    let eye_resp = ui.interact(eye.expand(3.0), ui.scope_id().with(("rf-eye", row.id)), Sense::click());
    let lock_resp = ui.interact(lock.expand(3.0), ui.scope_id().with(("rf-lock", row.id)), Sense::click());
    let p = ui.painter();
    if selected {
        p.rect_filled(rect, 2.0, ACCENT.gamma_multiply(0.55));
    } else if resp.hovered() {
        p.rect_filled(rect, 2.0, HOVER);
    }
    // Hidden nodes: the whole row dimmed.
    let (strong, weak) = if row.visible { (TEXT, TEXT_WEAK) } else { (TEXT_WEAK.gamma_multiply(0.7), TEXT_WEAK.gamma_multiply(0.5)) };
    let mut x = rect.left() + 4.0 + row.depth as f32 * INDENT;
    let icon = Rect::from_center_size(Pos2::new(x + 6.0, rect.center().y), egui::vec2(11.0, 11.0));
    if row.mask {
        // A mask: a ring around a dot.
        p.circle_stroke(icon.center(), 5.0, Stroke::new(1.2, weak));
        p.circle_filled(icon.center(), 2.5, weak);
    } else if !components_panel::paint_link_icon(p, icon, row.link) {
        paint_kind_icon(p, icon, row.kind, weak);
    } else {
        test_rect(ui, &format!("component icon {:?}", row.id), icon);
    }
    x = icon.right() + 6.0;
    let text = Rect::from_min_max(Pos2::new(x, rect.top()), Pos2::new(eye.left() - 4.0, rect.bottom()));
    let mut resp = resp;
    if !pages_panel::rename_field(ui, row.id, text, out) && pages_panel::paint_elided(ui, text, &row.name, strong) {
        resp = resp.on_hover_text(&row.name);
    }
    // Always visible: dim when shown / unlocked, bright when hidden / locked.
    let (eye_resp, lock_resp) = (eye_resp.on_hover_text(if row.visible { "Hide" } else { "Show" }), lock_resp.on_hover_text(if row.locked { "Unlock" } else { "Lock" }));
    let boost = |hovered: bool| if hovered { 0.8 } else { 0.45 };
    paint_eye(ui.painter(), eye, row.visible, boost(eye_resp.hovered()));
    paint_lock(ui.painter(), lock, if row.locked { TEXT } else { TEXT_WEAK.gamma_multiply(boost(lock_resp.hovered())) });
    if eye_resp.clicked() {
        out.push(Action::SetVisible { id: row.id, visible: !row.visible });
    } else if lock_resp.clicked() {
        out.push(Action::SetLocked { id: row.id, locked: !row.locked });
    } else if resp.clicked() {
        out.push(Action::Select { id: row.id, add: ui.input(|i| i.modifiers.shift) });
    }
    if resp.double_clicked() {
        pages_panel::start_rename(ui, row.id, &row.name);
    }
    resp.context_menu(|ui| {
        let r = ui.button(if row.mask { "Remove mask" } else { "Use as mask" });
        test_rect(ui, "layer mask", r.rect);
        if r.clicked() {
            if !selected {
                out.push(Action::Select { id: row.id, add: false });
            }
            out.push(Action::Edit(EditCmd::Mask));
            ui.close();
        }
    });
    resp
}

fn paint_eye(p: &egui::Painter, r: Rect, visible: bool, dim: f32) {
    let color = if visible { TEXT_WEAK.gamma_multiply(dim) } else { TEXT };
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

/// A small drawn glyph per node kind, so the row text is just the name.
fn paint_kind_icon(p: &egui::Painter, r: Rect, kind: NodeKind, color: Color32) {
    let s = Stroke::new(1.2, color);
    let c = r.center();
    match kind {
        NodeKind::Line => _ = p.line_segment([r.left_bottom(), r.right_top()], s),
        NodeKind::Ellipse => _ = p.circle_stroke(c, r.width() / 2.0 - 0.5, s),
        NodeKind::Text => _ = p.text(c, Align2::CENTER_CENTER, "T", FontId::proportional(12.0), color),
        NodeKind::Frame => {
            // Artboard: a hash.
            for f in [0.35, 0.65] {
                let (x, y) = (r.left() + r.width() * f, r.top() + r.height() * f);
                p.line_segment([Pos2::new(x, r.top()), Pos2::new(x, r.bottom())], s);
                p.line_segment([Pos2::new(r.left(), y), Pos2::new(r.right(), y)], s);
            }
        }
        NodeKind::Group => _ = p.rect_stroke(r, 0.0, Stroke::new(1.0, color), egui::StrokeKind::Inside),
        _ => _ = p.rect_stroke(r.shrink(1.0), 1.5, s, egui::StrokeKind::Inside),
    }
}

fn paint_lock(p: &egui::Painter, r: Rect, color: Color32) {
    let s = Stroke::new(1.0, color);
    let body = Rect::from_min_max(Pos2::new(r.left() + 2.0, r.center().y - 1.0), Pos2::new(r.right() - 2.0, r.bottom()));
    p.rect_filled(body, CornerRadius::same(1), color);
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

/// Tab outside a text field cycles layers on the canvas; egui would otherwise give the
/// keyboard to the first button, and every later key would go to the UI.
fn keep_tab_for_the_canvas(ctx: &egui::Context, raw: &mut egui::RawInput) {
    if !ctx.text_edit_focused() {
        raw.events.retain(|e| !matches!(e, egui::Event::Key { key: egui::Key::Tab, .. }));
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
    /// The caret of the text edited on the canvas (logical pixels): the input method is on
    /// and its candidate window goes there.
    pub ime_caret: Option<kurbo::Rect>,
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
        Self { ctx, state, painter: UiPainter::new(device, format), ime_caret: None }
    }

    /// The UI context (the palette, find and version panels keep their state in it).
    pub fn ctx(&self) -> &egui::Context {
        &self.ctx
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
    /// Runs one UI frame of the presenter (`present_panel`) in place of the editor's panels.
    pub fn run_present(&mut self, window: &Window, model: &present_panel::PresentModel) -> ((Vec<crate::present::PresentAction>, kurbo::Rect), Option<Duration>) {
        let raw = self.state.take_egui_input(window);
        let mut frame = None;
        let mut full = self.ctx.run_ui(raw, |ui| frame = Some(present_panel::panels(ui, model)));
        release_button_focus(&self.ctx);
        let repaint = full.viewport_output.get(&egui::ViewportId::ROOT).map(|v| v.repaint_delay);
        self.state.handle_platform_output(window, std::mem::take(&mut full.platform_output));
        self.painter.store(&self.ctx, full);
        (frame.unwrap_or_default(), repaint.filter(|d| *d < Duration::from_secs(3600)))
    }

    pub fn run(&mut self, window: &Window, model: &Model) -> (FrameOut, Option<Duration>) {
        let mut raw = self.state.take_egui_input(window);
        keep_tab_for_the_canvas(&self.ctx, &mut raw);
        let mut frame = None;
        let ime = self.ime_caret;
        let mut full = self.ctx.run_ui(raw, |ui| {
            frame = Some(panels(ui, model));
            if let Some(r) = ime {
                let rect = Rect::from_min_max(Pos2::new(r.x0 as f32, r.y0 as f32), Pos2::new(r.x1 as f32, r.y1 as f32));
                // A focused panel field keeps its own.
                ui.ctx().output_mut(|o| {
                    o.ime.get_or_insert(egui::output::IMEOutput { purpose: egui::IMEPurpose::Normal, rect, cursor_rect: rect, should_interrupt_composition: false });
                });
            }
        });
        release_button_focus(&self.ctx);
        let repaint = full.viewport_output.get(&egui::ViewportId::ROOT).map(|v| v.repaint_delay);
        self.state.handle_platform_output(window, std::mem::take(&mut full.platform_output));
        self.painter.store(&self.ctx, full);
        let frame = frame.unwrap_or(FrameOut { actions: Vec::new(), canvas: kurbo::Rect::ZERO });
        (frame, repaint.filter(|d| *d < Duration::from_secs(3600)))
    }
}

mod effects_panel;
mod export_panel;
mod paint_panel;
mod pages_panel;
pub use pages_panel::PageCmd;
mod stroke_panel;
mod structure_panel;
pub use structure_panel::StructureEdit;
// Wave 4 sections; each owns its file.
mod component_props_panel;
mod components_panel;
mod inspect_panel;
mod layout_panel;
mod prototype_panel;
pub use prototype_panel::ProtoEdit;
mod styles_panel;
mod variables_panel;
// Wave 6: the presenter's bar.
pub mod present_panel;
pub use components_panel::ComponentEdit;
pub use layout_panel::LayoutEdit;
pub use styles_panel::StyleEdit;
pub use variables_panel::VariableEdit;
pub(crate) use variables_panel::toggle as toggle_variables_window;

#[cfg(test)]
mod tests;
