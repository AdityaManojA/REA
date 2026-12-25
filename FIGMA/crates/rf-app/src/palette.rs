//! The command table and the quick-actions palette (Ctrl+K or Ctrl+/): a search field over
//! every command, fuzzy-matched, each with its shortcut; Enter runs the selected one.

use std::path::PathBuf;

use egui::{Align2, Key, Modifiers, RichText};
use rf_editor::{AlignMode, Axis, BoolOp, Editor, StyleSlot, ZOrder};
use rf_model::NodeId;
use rf_render::ColourVision;

use crate::files::IoCmd;
use crate::inspect::InspectCmd;
use crate::input::{AppCommand, EditCmd, FileAction, KeyIn, Mods, Tool, ViewToggle};
use crate::ui::{Action, PageCmd, StyleEdit};

/// Commands of the palette, find/replace and version panels, applied by the app.
#[derive(Debug, Clone, PartialEq)]
pub enum PanelAction {
    /// Show (or hide) the quick-actions palette.
    Palette,
    /// Show the find and replace panel.
    Find,
    /// Ask for a version name (after a first save), then store a snapshot.
    SaveVersion,
    /// Show the version history panel.
    History,
    /// Show (or hide) the keyboard shortcuts window.
    Shortcuts,
    /// Show (or hide) the Variables window.
    Variables,
    SelectAll,
    /// Open the panel that renames the selected layers.
    Rename,
    /// Switch between the dark and the light theme.
    LightTheme,
    /// New layer names, as one undo step.
    RenameLayers(Vec<(NodeId, String)>),
    /// Select a match and bring it into view.
    FindGo(NodeId),
    /// New text content per node, as one undo step.
    Replace(Vec<(NodeId, String)>),
    /// Store a snapshot named so.
    SaveVersionNamed(String),
    VersionPreview(PathBuf),
    VersionRestore(PathBuf),
    VersionDelete(PathBuf),
}

/// When a command applies.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum When {
    Always,
    /// Something is selected (one layer aligns to its container).
    Selection,
    /// At least two nodes are selected (boolean operations).
    Two,
    /// At least three nodes are selected (distribute).
    Three,
    CanUndo,
    CanRedo,
    /// The document has more than one page.
    Pages,
}

impl When {
    pub fn holds(self, ed: &Editor) -> bool {
        let n = ed.selection().len();
        match self {
            When::Always => true,
            When::Selection => n > 0,
            When::Two => n >= 2,
            When::Three => n >= 3,
            When::CanUndo => ed.can_undo(),
            When::CanRedo => ed.can_redo(),
            When::Pages => ed.doc().pages().len() > 1,
        }
    }
}

/// One row of the command table.
#[derive(Debug, Clone, PartialEq)]
pub struct Command {
    pub id: &'static str,
    pub label: &'static str,
    /// Shortcut as the README and the hint write it ("" = none).
    pub keys: &'static str,
    pub when: When,
    pub action: Action,
}

fn c(id: &'static str, label: &'static str, keys: &'static str, when: When, action: Action) -> Command {
    Command { id, label, keys, when, action }
}

/// Every command the app has, in menu order. The single source for the palette.
pub fn commands() -> Vec<Command> {
    use Action as A;
    use When::*;
    let edit = A::Edit;
    vec![
        c("file.new", "New document", "Ctrl+N", Always, A::File(FileAction::New)),
        c("file.open", "Open…", "Ctrl+O", Always, A::File(FileAction::Open)),
        c("file.save", "Save", "Ctrl+S", Always, A::File(FileAction::Save)),
        c("file.save_as", "Save as…", "Ctrl+Shift+S", Always, A::File(FileAction::SaveAs)),
        c("file.export_png", "Export PNG…", "Ctrl+Shift+E", Always, A::File(FileAction::ExportPng)),
        c("file.save_version", "Save version…", "Ctrl+Alt+S", Always, A::Panel(PanelAction::SaveVersion)),
        c("file.history", "Version history…", "", Always, A::Panel(PanelAction::History)),
        c("file.place_image", "Place image…", "Ctrl+Shift+K", Always, A::Io(IoCmd::PlaceImage)),
        c("file.import", "Import…", "", Always, A::Io(IoCmd::Import)),
        c("file.export_penpot", "Export Penpot file…", "", Always, A::Io(IoCmd::ExportPenpot)),
        c("edit.copy_png", "Copy as PNG", "", Selection, A::Io(IoCmd::CopyAsPng)),
        c("edit.copy_svg", "Copy as SVG", "", Selection, A::Io(IoCmd::CopyAsSvg)),
        c("edit.copy_css", "Copy as CSS", "", Selection, A::Inspect(InspectCmd::CopyCss(rf_io::CssUnit::Px))),
        c("file.export_code", "Export code (HTML + CSS)…", "", Selection, A::Inspect(InspectCmd::ExportCode(rf_io::CssUnit::Px))),
        c("file.export_react", "Export code (React + Tailwind)…", "", Selection, A::Inspect(InspectCmd::ExportReact(rf_io::CssUnit::Px))),
        c("edit.undo", "Undo", "Ctrl+Z", CanUndo, A::Undo),
        c("edit.redo", "Redo", "Ctrl+Shift+Z", CanRedo, A::Redo),
        c("edit.cut", "Cut", "Ctrl+X", Selection, A::Command(AppCommand::Cut)),
        c("edit.copy", "Copy", "Ctrl+C", Selection, A::Command(AppCommand::Copy)),
        c("edit.paste", "Paste", "Ctrl+V", Always, A::Command(AppCommand::Paste)),
        c("edit.paste_in_place", "Paste in place", "Ctrl+Shift+V", Always, A::Command(AppCommand::PasteInPlace)),
        c("edit.duplicate", "Duplicate", "Ctrl+D", Selection, edit(EditCmd::Duplicate)),
        c("edit.delete", "Delete", "Delete", Selection, edit(EditCmd::Delete)),
        c("edit.select_all", "Select all", "Ctrl+A", Always, A::Panel(PanelAction::SelectAll)),
        c("edit.rename", "Rename layers…", "", Selection, A::Panel(PanelAction::Rename)),
        c("edit.find", "Find and replace…", "Ctrl+F", Always, A::Panel(PanelAction::Find)),
        c("edit.group", "Group", "Ctrl+G", Selection, edit(EditCmd::Group)),
        c("edit.ungroup", "Ungroup", "Ctrl+Shift+G", Selection, edit(EditCmd::Ungroup)),
        c("arrange.front", "Bring to front", "]", Selection, edit(EditCmd::Order(ZOrder::Front))),
        c("arrange.forward", "Bring forward", "Ctrl+]", Selection, edit(EditCmd::Order(ZOrder::Forward))),
        c("arrange.backward", "Send backward", "Ctrl+[", Selection, edit(EditCmd::Order(ZOrder::Backward))),
        c("arrange.back", "Send to back", "[", Selection, edit(EditCmd::Order(ZOrder::Back))),
        c("arrange.flip_h", "Flip horizontal", "Shift+H", Selection, edit(EditCmd::Flip(Axis::Horizontal))),
        c("arrange.origin", "Rotation origin (show or hide)", "", Selection, edit(EditCmd::RotationOrigin)),
        c("arrange.flip_v", "Flip vertical", "Shift+V", Selection, edit(EditCmd::Flip(Axis::Vertical))),
        c("shape.union", "Union selection", "Ctrl+Alt+U", Two, edit(EditCmd::Boolean(BoolOp::Union))),
        c("shape.subtract", "Subtract selection", "", Two, edit(EditCmd::Boolean(BoolOp::Subtract))),
        c("shape.intersect", "Intersect selection", "Ctrl+Alt+I", Two, edit(EditCmd::Boolean(BoolOp::Intersect))),
        c("shape.exclude", "Exclude selection", "Ctrl+Alt+X", Two, edit(EditCmd::Boolean(BoolOp::Exclude))),
        c("shape.flatten", "Flatten selection", "Ctrl+E", Selection, edit(EditCmd::Flatten)),
        c("shape.outline_stroke", "Outline stroke", "Ctrl+Shift+O", Selection, edit(EditCmd::OutlineStroke)),
        c("shape.mask", "Use as mask (on or off)", "Ctrl+Alt+M", Selection, edit(EditCmd::Mask)),
        c("layout.add", "Add auto layout", "Shift+A", Selection, A::LayoutEdit(crate::ui::LayoutEdit::Add)),
        c("layout.remove", "Remove auto layout", "", Selection, A::LayoutEdit(crate::ui::LayoutEdit::Remove)),
        c("component.create", "Create component", "Ctrl+Alt+K", Selection, edit(EditCmd::CreateComponent)),
        c("component.detach", "Detach instance", "Ctrl+Alt+B", Selection, edit(EditCmd::Detach)),
        c("component.go_to_main", "Go to main component", "", Selection, edit(EditCmd::GoToMain)),
        c("component.reset", "Reset instance overrides", "", Selection, edit(EditCmd::ResetOverrides)),
        c("align.left", "Align left", "Alt+A", Selection, edit(EditCmd::Align(AlignMode::Left))),
        c("align.hcenter", "Align horizontal centres", "Alt+H", Selection, edit(EditCmd::Align(AlignMode::HCenter))),
        c("align.right", "Align right", "Alt+D", Selection, edit(EditCmd::Align(AlignMode::Right))),
        c("align.top", "Align top", "Alt+W", Selection, edit(EditCmd::Align(AlignMode::Top))),
        c("align.vmiddle", "Align vertical middles", "Alt+V", Selection, edit(EditCmd::Align(AlignMode::VMiddle))),
        c("align.bottom", "Align bottom", "Alt+S", Selection, edit(EditCmd::Align(AlignMode::Bottom))),
        c("align.distribute_h", "Distribute horizontal spacing", "Alt+Shift+H", Three, edit(EditCmd::Distribute(Axis::Horizontal))),
        c("align.distribute_v", "Distribute vertical spacing", "Alt+Shift+V", Three, edit(EditCmd::Distribute(Axis::Vertical))),
        c("tool.select", "Select tool", "V", Always, A::Tool(Tool::Select)),
        c("tool.frame", "Frame tool", "F", Always, A::Tool(Tool::Frame)),
        c("tool.section", "Section tool", "", Always, A::Tool(Tool::Section)),
        c("tool.rectangle", "Rectangle tool", "R", Always, A::Tool(Tool::Rectangle)),
        c("tool.ellipse", "Ellipse tool", "O", Always, A::Tool(Tool::Ellipse)),
        c("tool.polygon", "Polygon tool", "", Always, A::Tool(Tool::Polygon)),
        c("tool.star", "Star tool", "", Always, A::Tool(Tool::Star)),
        c("tool.line", "Line tool", "L", Always, A::Tool(Tool::Line)),
        c("tool.text", "Text tool", "T", Always, A::Tool(Tool::Text)),
        c("tool.pen", "Pen tool", "P", Always, A::Tool(Tool::Pen)),
        c("view.zoom_in", "Zoom in", "Ctrl+=", Always, A::ZoomIn),
        c("view.zoom_out", "Zoom out", "Ctrl+-", Always, A::ZoomOut),
        c("view.zoom_100", "Zoom to 100%", "Ctrl+0", Always, A::Zoom100),
        c("view.fit", "Zoom to fit", "Ctrl+1", Always, A::Fit),
        c("view.protanopia", "Colour blindness preview: protanopia", "", Always, A::View(ViewToggle::ColourVision(ColourVision::Protanopia))),
        c("view.deuteranopia", "Colour blindness preview: deuteranopia", "", Always, A::View(ViewToggle::ColourVision(ColourVision::Deuteranopia))),
        c("view.tritanopia", "Colour blindness preview: tritanopia", "", Always, A::View(ViewToggle::ColourVision(ColourVision::Tritanopia))),
        c("view.achromatopsia", "Colour blindness preview: achromatopsia", "", Always, A::View(ViewToggle::ColourVision(ColourVision::Achromatopsia))),
        c("view.theme", "Light or dark theme", "", Always, A::Panel(PanelAction::LightTheme)),
        c("view.rulers", "Show or hide rulers", "Shift+R", Always, A::View(ViewToggle::Rulers)),
        c("view.guides", "Show or hide guides", "Ctrl+;", Always, A::View(ViewToggle::Guides)),
        c("view.grids", "Show or hide layout grids", "Ctrl+'", Always, A::View(ViewToggle::LayoutGrids)),
        c("view.snap_objects", "Snap to objects on or off", "", Always, A::View(ViewToggle::SnapObjects)),
        c("view.snap_pixels", "Snap to pixel grid on or off", "", Always, A::View(ViewToggle::SnapPixels)),
        c("view.palette", "Quick actions", "Ctrl+K", Always, A::Panel(PanelAction::Palette)),
        c("page.add", "Add page", "", Always, A::Page(PageCmd::Add)),
        c("page.duplicate", "Duplicate page", "", Always, A::Page(PageCmd::Duplicate(None))),
        c("page.delete", "Delete page", "", Pages, A::Page(PageCmd::Delete(None))),
        c("page.prev", "Previous page", "PageUp", Pages, A::Page(PageCmd::Prev)),
        c("page.next", "Next page", "PageDown", Pages, A::Page(PageCmd::Next)),
        c("page.move_up", "Move page up", "", Pages, A::Page(PageCmd::Move(None, -1))),
        c("page.move_down", "Move page down", "", Pages, A::Page(PageCmd::Move(None, 1))),
        c("style.create_fill", "Create fill style from selection", "", Selection, A::StyleEdit(StyleEdit::Create { slot: StyleSlot::Fill, name: None })),
        c("style.create_stroke", "Create stroke style from selection", "", Selection, A::StyleEdit(StyleEdit::Create { slot: StyleSlot::Stroke, name: None })),
        c("style.create_text", "Create text style from selection", "", Selection, A::StyleEdit(StyleEdit::Create { slot: StyleSlot::Text, name: None })),
        c("style.create_effect", "Create effect style from selection", "", Selection, A::StyleEdit(StyleEdit::Create { slot: StyleSlot::Effect, name: None })),
        c("style.create_grid", "Create layout grid style from selection", "", Selection, A::StyleEdit(StyleEdit::Create { slot: StyleSlot::Grid, name: None })),
        c("style.detach", "Detach styles from selection", "", Selection, A::StyleEdit(StyleEdit::DetachAll)),
        c("help.shortcuts", "Keyboard shortcuts", "F1", Always, A::Panel(PanelAction::Shortcuts)),
        c("view.variables", "Variables…", "", Always, A::Panel(PanelAction::Variables)),
        c("view.assistant_panel", "Assistant panel (chat)", "", Always, A::Chat(crate::assistant_panel::ChatCmd::Toggle)),
        c("view.assistant", "Assistant access on or off", "", Always, A::AssistantAccess),
        c("view.inspect", "Inspect mode on or off", "Shift+D", Always, A::Inspect(InspectCmd::Toggle)),
        c("view.present", "Present prototype", "Ctrl+Alt+Enter", Always, A::Present),
    ]
}

/// The palette, find, version-snapshot and shortcuts-window keys: Ctrl+K or Ctrl+/ (any
/// Shift, for layouts where `/` needs it), Ctrl+F, Ctrl+Alt+S, F1.
pub fn shortcut(key: KeyIn, mods: Mods) -> Option<PanelAction> {
    if key == KeyIn::F1 {
        return Some(PanelAction::Shortcuts);
    }
    let KeyIn::Char(ch) = key else { return None };
    match (ch, mods.ctrl, mods.shift, mods.alt) {
        ('k', true, false, false) | ('/', true, _, false) => Some(PanelAction::Palette),
        ('f', true, false, false) => Some(PanelAction::Find),
        ('r', true, false, false) => Some(PanelAction::Rename),
        ('s', true, false, true) => Some(PanelAction::SaveVersion),
        _ => None,
    }
}

/// Fuzzy score of `query` against `label`: `None` unless the query's characters appear in
/// order (case-insensitive). Each matched character scores 1, plus 3 at the start of a word
/// and 2 right after the previous match; a label that starts with the query gets 10 more.
pub fn score(query: &str, label: &str) -> Option<u32> {
    let q: Vec<char> = query.trim().to_lowercase().chars().filter(|c| !c.is_whitespace()).collect();
    if q.is_empty() {
        return Some(0);
    }
    let l: Vec<char> = label.to_lowercase().chars().collect();
    let mut total = 0;
    let mut at = 0;
    let mut last: Option<usize> = None;
    for qc in q {
        // Prefer the next word start holding the character, else its next occurrence.
        let word_start = |i: usize| i == 0 || !l[i - 1].is_alphanumeric();
        let next = (at..l.len()).find(|&i| l[i] == qc && word_start(i) && last.is_none_or(|p| i != p + 1));
        let near = (at..l.len()).find(|&i| l[i] == qc)?;
        // A consecutive match beats jumping to a later word start.
        let i = if last.is_some_and(|p| near == p + 1) { near } else { next.unwrap_or(near) };
        total += 1 + if word_start(i) { 3 } else { 0 } + if last.is_some_and(|p| i == p + 1) { 2 } else { 0 };
        last = Some(i);
        at = i + 1;
    }
    if label.to_lowercase().starts_with(&query.trim().to_lowercase()) {
        total += 10;
    }
    Some(total)
}

/// Indices into `cmds` of the commands matching `query`, best first (table order on ties).
pub fn filter(cmds: &[Command], query: &str) -> Vec<usize> {
    let mut hits: Vec<(u32, usize)> = cmds.iter().enumerate().filter_map(|(i, c)| score(query, c.label).map(|s| (s, i))).collect();
    hits.sort_by(|a, b| b.0.cmp(&a.0).then(a.1.cmp(&b.1)));
    hits.into_iter().map(|(_, i)| i).collect()
}

/// The palette's state, kept in egui's memory while it is open.
#[derive(Debug, Clone, Default)]
struct State {
    query: String,
    selected: usize,
    /// Give the search field the keyboard this frame.
    focus: bool,
    /// The search field had the keyboard at the end of the last frame (egui drops focus
    /// on Esc before widgets see it).
    typing: bool,
}

fn state_id() -> egui::Id {
    egui::Id::unique("rf-palette")
}

/// Shows the palette, or hides it when it is open.
pub fn toggle(ctx: &egui::Context) {
    ctx.data_mut(|d| {
        if d.get_temp::<State>(state_id()).is_some() {
            d.remove::<State>(state_id());
        } else {
            d.insert_temp(state_id(), State { focus: true, ..State::default() });
        }
    });
}

#[cfg(test)]
pub fn is_open(ctx: &egui::Context) -> bool {
    ctx.data(|d| d.get_temp::<State>(state_id()).is_some())
}

/// Draws the palette when it is open; a chosen command goes to `out` and closes it.
pub fn show(ctx: &egui::Context, ed: &Editor, out: &mut Vec<Action>) {
    let Some(mut st) = ctx.data(|d| d.get_temp::<State>(state_id())) else { return };
    let cmds = commands();
    let hits = filter(&cmds, &st.query);
    let mut close = false;
    let mut moved = false;
    egui::Window::new("Quick actions")
        .title_bar(false)
        .resizable(false)
        .collapsible(false)
        .anchor(Align2::CENTER_TOP, [0.0, 72.0])
        .fixed_size([380.0, 320.0])
        .show(ctx, |ui| {
            let field = egui::Id::unique("rf-palette-field");
            let focused = ui.memory(|mem| mem.has_focus(field));
            if focused {
                let (down, up, enter) = ui.input_mut(|i| {
                    (i.consume_key(Modifiers::NONE, Key::ArrowDown), i.consume_key(Modifiers::NONE, Key::ArrowUp), i.consume_key(Modifiers::NONE, Key::Enter))
                });
                if down && st.selected + 1 < hits.len() {
                    st.selected += 1;
                }
                if up {
                    st.selected = st.selected.saturating_sub(1);
                }
                moved = down || up;
                if enter {
                    // The selected command, or the first enabled one below it.
                    let pick = hits.iter().skip(st.selected).find(|i| cmds[**i].when.holds(ed));
                    if let Some(i) = pick {
                        out.push(cmds[*i].action.clone());
                    }
                    close = true;
                }
            }
            close |= st.typing && ui.input_mut(|i| i.consume_key(Modifiers::NONE, Key::Escape));
            let r = ui.add(egui::TextEdit::singleline(&mut st.query).id(field).hint_text("Search commands").desired_width(f32::INFINITY));
            crate::ui::record_rect(ui, "palette query", r.rect);
            if r.changed() {
                st.selected = 0;
            }
            if std::mem::take(&mut st.focus) {
                r.request_focus();
            }
            st.typing = r.has_focus();
            ui.separator();
            egui::ScrollArea::vertical().max_height(260.0).show(ui, |ui| {
                if hits.is_empty() {
                    ui.label(RichText::new("No matching command").weak());
                }
                for (row, i) in hits.iter().enumerate() {
                    let cmd = &cmds[*i];
                    let enabled = cmd.when.holds(ed);
                    let button = egui::Button::selectable(row == st.selected, cmd.label).shortcut_text(cmd.keys);
                    let resp = ui.add_enabled(enabled, button.min_size(egui::vec2(ui.available_width(), 0.0)));
                    crate::ui::record_rect(ui, &format!("palette {}", cmd.id), resp.rect);
                    if row == st.selected && moved {
                        resp.scroll_to_me(None);
                    }
                    if resp.clicked() {
                        out.push(cmd.action.clone());
                        close = true;
                    }
                }
            });
        });
    ctx.data_mut(|d| {
        if close {
            d.remove::<State>(state_id());
        } else {
            d.insert_temp(state_id(), st);
        }
    });
}

#[cfg(test)]
#[path = "palette_tests.rs"]
mod tests;
