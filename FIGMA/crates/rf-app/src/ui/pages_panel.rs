//! The right panel: two scrolling regions with a draggable divider (Properties above, Pages
//! and Layers below), the pages list, the short hint shown with nothing selected, and the
//! Help menu.

use super::*;
use crate::palette::PanelAction;

/// A page command: from the pages list, the palette, Page Up / Page Down.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum PageCmd {
    /// Show this page.
    Go(NodeId),
    /// The previous / next page (Page Up / Page Down).
    Prev,
    Next,
    Add,
    /// `None`: the current page.
    Duplicate(Option<NodeId>),
    Delete(Option<NodeId>),
    /// Up (-1) or down (+1) one place in the list; `None`: the current page.
    Move(Option<NodeId>, i8),
}

/// Smallest height of either region, logical pixels.
const MIN_REGION: f32 = 60.0;
const DIVIDER_H: f32 = 8.0;
/// Shown with nothing selected; the shortcuts window has the rest.
const HINT: [&str; 3] =
    ["V select · F frame · R rectangle · T text", "Click selects · drag on empty canvas selects an area", "Ctrl+K quick actions · F1 all shortcuts"];
/// Page backgrounds offered in a page's menu (the first is the default canvas colour).
const BACKGROUNDS: [(&str, Color); 4] = [
    ("Dark (default)", rf_model::DEFAULT_PAGE_BACKGROUND),
    ("Light grey", Color { r: 0.96, g: 0.96, b: 0.96, a: 1.0 }),
    ("White", Color { r: 1.0, g: 1.0, b: 1.0, a: 1.0 }),
    ("Black", Color { r: 0.0, g: 0.0, b: 0.0, a: 1.0 }),
];

/// Properties (top) and Pages + Layers (bottom), each scrolling on its own, split by a
/// divider whose position is kept in egui's memory. The top region is as tall as its
/// content up to the divider position.
pub(super) fn side_panel(ui: &mut Ui, m: &Model, out: &mut Vec<Action>) {
    let (split_key, drag_key) = (egui::Id::unique("rf-side-split"), egui::Id::unique("rf-side-split-drag"));
    ui.add_space(6.0);
    if m.inspect {
        ui.label(egui::RichText::new("Inspect").strong());
    } else {
        super::prototype_panel::tabs(ui, m, out);
    }
    ui.add_space(2.0);
    let total = ui.available_height();
    let max_top = (total - MIN_REGION - DIVIDER_H - 24.0).max(MIN_REGION);
    let split = ui.data(|d| d.get_temp::<f32>(split_key)).unwrap_or(total * 0.55).clamp(MIN_REGION, max_top);
    let dragging = ui.data(|d| d.get_temp::<bool>(drag_key)).unwrap_or(false);
    let width = ui.available_width();
    let top = egui::ScrollArea::vertical()
        .id_salt("rf-properties-region")
        .max_height(split)
        .auto_shrink([false, !dragging])
        .show(ui, |ui| {
            ui.set_max_width(width);
            properties_region(ui, m, out);
        });
    let (rect, resp) = ui.allocate_exact_size(egui::vec2(width, DIVIDER_H), Sense::drag());
    test_rect(ui, "divider", rect);
    // The region as shown (`inner_rect` is its largest size; it shrinks to short content).
    let shown = Rect::from_min_max(top.inner_rect.min, Pos2::new(top.inner_rect.max.x, rect.top() - ui.spacing().item_spacing.y));
    test_rect(ui, "properties region", shown);
    let resp = resp.on_hover_cursor(egui::CursorIcon::ResizeVertical);
    let active = resp.hovered() || resp.dragged();
    let y = rect.center().y;
    ui.painter().line_segment([Pos2::new(rect.left(), y), Pos2::new(rect.right(), y)], Stroke::new(1.0, if active { ACCENT } else { WIDGET }));
    if resp.dragged() {
        let h = (shown.height() + resp.drag_delta().y).clamp(MIN_REGION, max_top);
        ui.data_mut(|d| {
            d.insert_temp(split_key, h);
            d.insert_temp(drag_key, true);
        });
    } else if dragging {
        ui.data_mut(|d| d.insert_temp(drag_key, false));
    }
    let bottom = egui::ScrollArea::vertical().id_salt("rf-pages-layers-region").auto_shrink([false, false]).show(ui, |ui| {
        ui.set_max_width(width);
        pages_section(ui, m, out);
        ui.add_space(4.0);
        ui.separator();
        ui.label(egui::RichText::new("Layers").strong());
        let selection = m.editor.selection();
        let rows = rows(m.editor.doc(), m.editor.current_page());
        let mut rects = Vec::with_capacity(rows.len());
        for row in &rows {
            let resp = layer_row(ui, row, selection.contains(&row.id), out);
            structure_panel::drag_source(ui, row.id, &resp);
            rects.push(resp.rect);
        }
        structure_panel::layer_drop(ui, m.editor.doc(), &rows, &rects, out);
    });
    test_rect(ui, "pages layers region", bottom.inner_rect);
}

fn properties_region(ui: &mut Ui, m: &Model, out: &mut Vec<Action>) {
    if m.inspect {
        return super::inspect_panel::inspect_region(ui, m, out);
    }
    if m.prototype {
        return super::prototype_panel::prototype_region(ui, m, out);
    }
    styles_panel::publish(ui, m.editor);
    match summarize(m.editor) {
        None => nothing_selected(ui, m, out),
        Some(s) => {
            align_row(ui, m.editor, out);
            components_panel::components_section(ui, m, out);
            properties(ui, m, &s, m.focus_text, out);
            layout_panel::layout_section(ui, m, out);
            export_panel::image_section(ui, m.editor, out);
            export_panel::export_section(ui, m.editor, out);
            structure_panel::structure_section(ui, m, out);
            grid_panel::grid_section(ui, m, out);
        }
    }
    styles_panel::styles_section(ui, m, out);
    variables_panel::variables_section(ui, m, out);
    components_panel::assets_section(ui, m, out);
}

/// The page's background colour, three lines of hints and the shortcuts window's button.
fn nothing_selected(ui: &mut Ui, m: &Model, out: &mut Vec<Action>) {
    ui.label(egui::RichText::new("Nothing selected").color(TEXT_WEAK));
    let page = m.editor.current_page();
    if let Some(n) = m.editor.doc().get(page) {
        ui.horizontal(|ui| {
            ui.label(egui::RichText::new("Page background").color(TEXT_WEAK));
            out.extend(colour(ui, n.page_background(), |c| PaintEdit::PageBackground(page, c)));
        });
    }
    ui.add_space(2.0);
    for line in HINT {
        ui.add(egui::Label::new(egui::RichText::new(line).color(TEXT_WEAK).small()).truncate());
    }
    let r = ui.button("Shortcuts…").on_hover_text("Every command and its keys (F1)");
    test_rect(ui, "shortcuts button", r.rect);
    if r.clicked() {
        out.push(Action::Panel(PanelAction::Shortcuts));
    }
}

/// "Pages" with an add button, then one row per page: click shows it, double-click renames
/// it, right-click opens its menu.
fn pages_section(ui: &mut Ui, m: &Model, out: &mut Vec<Action>) {
    ui.horizontal(|ui| {
        ui.label(egui::RichText::new("Pages").strong());
        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
            let r = ui.small_button("+").on_hover_text("Add a page");
            test_rect(ui, "page add", r.rect);
            if r.clicked() {
                out.push(Action::Page(PageCmd::Add));
            }
        });
    });
    let pages = m.editor.pages();
    let current = m.editor.current_page();
    for (i, (id, name)) in pages.iter().enumerate() {
        page_row(ui, (*id, name), (i, pages.len()), *id == current, out);
    }
}

fn page_row(ui: &mut Ui, (id, name): (NodeId, &str), (i, n): (usize, usize), current: bool, out: &mut Vec<Action>) {
    let width = ui.available_width();
    let (rect, resp) = ui.allocate_exact_size(egui::vec2(width, ROW_H), Sense::click());
    test_rect(ui, &format!("page {i}"), rect);
    if current {
        ui.painter().rect_filled(rect, 2.0, ACCENT.gamma_multiply(0.55));
    } else if resp.hovered() {
        ui.painter().rect_filled(rect, 2.0, HOVER);
    }
    let text = Rect::from_min_max(Pos2::new(rect.left() + 6.0, rect.top()), Pos2::new(rect.right() - 4.0, rect.bottom()));
    let mut resp = resp;
    if !rename_field(ui, id, text, out) && paint_elided(ui, text, name, if current { Color32::WHITE } else { TEXT }) {
        resp = resp.on_hover_text(name);
    }
    if resp.clicked() && !current {
        out.push(Action::Page(PageCmd::Go(id)));
    }
    if resp.double_clicked() {
        start_rename(ui, id, name);
    }
    resp.context_menu(|ui| {
        let r = ui.button("Rename");
        test_rect(ui, "page menu Rename", r.rect);
        if r.clicked() {
            start_rename(ui, id, name);
            ui.close();
        }
        let mut item = |ui: &mut Ui, label: &str, enabled: bool, action: Action| {
            let r = ui.add_enabled(enabled, egui::Button::new(label));
            test_rect(ui, &format!("page menu {label}"), r.rect);
            if r.clicked() {
                out.push(action);
                ui.close();
            }
        };
        item(ui, "Duplicate", true, Action::Page(PageCmd::Duplicate(Some(id))));
        item(ui, "Delete", n > 1, Action::Page(PageCmd::Delete(Some(id))));
        item(ui, "Move up", i > 0, Action::Page(PageCmd::Move(Some(id), -1)));
        item(ui, "Move down", i + 1 < n, Action::Page(PageCmd::Move(Some(id), 1)));
        ui.separator();
        ui.label(egui::RichText::new("Background").color(TEXT_WEAK).small());
        for (label, c) in BACKGROUNDS {
            item(ui, label, true, Action::Paint { edit: PaintEdit::PageBackground(id, c), dragging: false });
        }
    });
}

/// Starts renaming `id` inline (layers and pages share one rename at a time).
pub(super) fn start_rename(ui: &Ui, id: NodeId, name: &str) {
    ui.data_mut(|d| d.insert_temp::<Renaming>(egui::Id::unique("rf-rename"), (id, name.to_owned(), true)));
}

/// The inline rename field of `id` over `r`, when `id` is being renamed: Enter or a click
/// elsewhere renames, Esc cancels. True when the field is shown.
pub(super) fn rename_field(ui: &mut Ui, id: NodeId, r: Rect, out: &mut Vec<Action>) -> bool {
    let key = egui::Id::unique("rf-rename");
    let Some((_, mut name, fresh)) = ui.data(|d| d.get_temp::<Renaming>(key)).filter(|r| r.0 == id) else { return false };
    let field = ui.put(r, egui::TextEdit::singleline(&mut name).id_salt(("rf-rename", id)));
    if fresh {
        field.request_focus();
        let mut state = egui::text_edit::TextEditState::load(ui.ctx(), field.id).unwrap_or_default();
        state.cursor.set_char_range(Some(egui::text_selection::CCursorRange::select_all_str(&name)));
        state.store(ui.ctx(), field.id);
    }
    if !fresh && !field.has_focus() {
        if !ui.input(|i| i.key_pressed(egui::Key::Escape)) {
            out.push(Action::Rename { id, name });
        }
        ui.data_mut(|d| d.remove::<Renaming>(key));
    } else {
        ui.data_mut(|d| d.insert_temp::<Renaming>(key, (id, name, false)));
    }
    true
}

/// Paints `text` vertically centred in `r`, cut with "…" when wider than `r`. True when
/// it was cut (the caller shows the whole text on hover).
pub(super) fn paint_elided(ui: &Ui, r: Rect, text: &str, color: Color32) -> bool {
    let mut job = egui::text::LayoutJob::simple_singleline(text.to_owned(), FontId::proportional(12.5), color);
    job.wrap = egui::text::TextWrapping::truncate_at_width(r.width().max(0.0));
    let galley = ui.painter().layout_job(job);
    let elided = galley.elided;
    let pos = Pos2::new(r.left(), r.center().y - galley.size().y / 2.0);
    ui.painter().with_clip_rect(r).galley(pos, galley, color);
    elided
}

/// The Help menu: the shortcuts window and the quick-actions palette.
pub(super) fn help_menu(ui: &mut Ui, out: &mut Vec<Action>) {
    let items = [("Keyboard shortcuts", "F1", PanelAction::Shortcuts), ("Quick actions", "Ctrl+K", PanelAction::Palette)];
    let menu = ui.menu_button("Help", |ui| {
        for (label, keys, a) in items {
            let r = ui.add(egui::Button::new(label).shortcut_text(keys));
            test_rect(ui, &format!("help {label}"), r.rect);
            if r.clicked() {
                out.push(Action::Panel(a));
                ui.close();
            }
        }
    });
    test_rect(ui, "help", menu.response.rect);
}
