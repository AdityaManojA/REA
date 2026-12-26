//! The command registry: one table of every command the app has (id, label, default
//! shortcut, when it applies, what it does). The quick-actions palette lists it, the
//! keyboard shortcuts window shows it, the menus take their labels and keys from it, the key
//! handler looks keys up in it, and MCP's `list_commands` / `run_command` run its scriptable
//! part. A shortcut is written once, here, in the form the README uses ("Ctrl+Shift+S").

use rf_editor::{AlignMode, Axis, BoolOp, Editor, StyleSlot, ZOrder};
use rf_render::ColourVision;

use crate::files::IoCmd;
use crate::inspect::InspectCmd;
use crate::input::{AppCommand, EditCmd, FileAction, KeyIn, Mods, Tool, ViewToggle};
use crate::palette::PanelAction;
use crate::ui::{Action, PageCmd, StyleEdit};
use rf_mcp_core::{CommandRow, Content, RunCommandOut, RunCommandParams, ToolError, ToolOutput};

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

/// Every command the app has, in menu order: the single source for the palette, the
/// shortcuts window, the menus' keys, the key handler and MCP.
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
        c("file.print", "Print (selection or page)…", "Ctrl+P", Always, A::Io(IoCmd::Print)),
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
        c("edit.rename", "Rename layers…", "Ctrl+R", Selection, A::Panel(PanelAction::Rename)),
        c("edit.find", "Find and replace…", "Ctrl+F", Always, A::Panel(PanelAction::Find)),
        c("edit.group", "Group", "Ctrl+G", Selection, edit(EditCmd::Group)),
        c("edit.ungroup", "Ungroup", "Ctrl+Shift+G", Selection, edit(EditCmd::Ungroup)),
        c("arrange.front", "Bring to front", "]", Selection, edit(EditCmd::Order(ZOrder::Front))),
        c("arrange.forward", "Bring forward", "Ctrl+]", Selection, edit(EditCmd::Order(ZOrder::Forward))),
        c("arrange.backward", "Send backward", "Ctrl+[", Selection, edit(EditCmd::Order(ZOrder::Backward))),
        c("arrange.back", "Send to back", "[", Selection, edit(EditCmd::Order(ZOrder::Back))),
        c("arrange.flip_h", "Flip horizontal", "Shift+H", Selection, edit(EditCmd::Flip(Axis::Horizontal))),
        c("arrange.origin", "Rotation origin (show or hide)", "Shift+O", Selection, edit(EditCmd::RotationOrigin)),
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
        c("view.icons", "Icons…", "", Always, A::Panel(PanelAction::Icons)),
        c("view.spellcheck", "Spell check on or off", "", Always, A::Panel(PanelAction::SpellToggle)),
        c("view.spelling_dictionary", "Choose spelling dictionary…", "", Always, A::Panel(PanelAction::SpellDictionary)),
        c("view.assistant_panel", "Assistant panel (chat)", "", Always, A::Chat(crate::assistant_panel::ChatCmd::Toggle)),
        c("view.assistant", "Assistant access on or off", "", Always, A::AssistantAccess),
        c("view.inspect", "Inspect mode on or off", "Shift+D", Always, A::Inspect(InspectCmd::Toggle)),
        c("view.present", "Present prototype", "Ctrl+Alt+Enter", Always, A::Present),
        c("file.record_gif", "Record prototype as GIF…", "", Always, A::Io(IoCmd::RecordGif(None))),
        c("view.libraries", "Libraries…", "", Always, A::Panel(PanelAction::Library(crate::libraries::LibraryCmd::Toggle))),
        c("view.scripts", "Scripts…", "", Always, A::Panel(PanelAction::Script(crate::scripts_panel::ScriptCmd::Toggle))),
        c("file.collaborate", "Collaborate on the local network…", "", Always, A::Panel(PanelAction::Collab(crate::collab_app::CollabCmd::Toggle))),
        c("file.leave_session", "Leave the shared session", "", Always, A::Panel(PanelAction::Collab(crate::collab_app::CollabCmd::Leave))),
    ]
}


/// Second keys for a command, beyond its documented one: layouts where `/` or `+` need
/// Shift, and the common Ctrl+Y for redo.
const EXTRA_KEYS: [(&str, &str); 5] = [
    ("view.palette", "Ctrl+/"),
    ("view.palette", "Ctrl+Shift+/"),
    ("edit.redo", "Ctrl+Y"),
    ("view.zoom_in", "Ctrl++"),
    ("view.zoom_in", "Ctrl+Shift++"),
];

/// A key with its modifiers, as the key handler sees it.
pub type Chord = (KeyIn, Mods);

/// Parses a shortcut as the table writes it: modifiers `Ctrl+`, `Shift+`, `Alt+` (any
/// order), then one key: a character (letters any case), `Delete`, `Enter`, `Esc`, `Tab`,
/// `PageUp`, `PageDown` or `F1`. `None` for an empty or unknown shortcut.
pub fn parse_chord(text: &str) -> Option<Chord> {
    let mut mods = Mods::default();
    let mut rest = text.trim();
    loop {
        if let Some(r) = rest.strip_prefix("Ctrl+").filter(|r| !r.is_empty()) {
            mods.ctrl = true;
            rest = r;
        } else if let Some(r) = rest.strip_prefix("Shift+").filter(|r| !r.is_empty()) {
            mods.shift = true;
            rest = r;
        } else if let Some(r) = rest.strip_prefix("Alt+").filter(|r| !r.is_empty()) {
            mods.alt = true;
            rest = r;
        } else {
            break;
        }
    }
    let key = match rest {
        "Delete" | "Del" => KeyIn::Delete,
        "Enter" => KeyIn::Enter,
        "Esc" | "Escape" => KeyIn::Escape,
        "Tab" => KeyIn::Tab,
        "PageUp" => KeyIn::PageUp,
        "PageDown" => KeyIn::PageDown,
        "F1" => KeyIn::F1,
        _ => {
            let mut chars = rest.chars();
            let (Some(c), None) = (chars.next(), chars.next()) else { return None };
            KeyIn::Char(c.to_ascii_lowercase())
        }
    };
    Some((key, mods))
}

/// The command a key runs, if any: the table's shortcuts and `EXTRA_KEYS`, modifiers
/// matched exactly.
pub fn for_key(key: KeyIn, mods: Mods) -> Option<Command> {
    let cmds = commands();
    let hit = |keys: &str| parse_chord(keys) == Some((key, mods));
    if let Some(c) = cmds.iter().find(|c| hit(c.keys)) {
        return Some(c.clone());
    }
    let (id, _) = EXTRA_KEYS.iter().find(|(_, k)| hit(k))?;
    cmds.into_iter().find(|c| c.id == *id)
}

/// The command with this id.
pub fn by_id(id: &str) -> Option<Command> {
    commands().into_iter().find(|c| c.id == id)
}

/// Commands the canvas state machine runs itself (`Input::command`), after its own modes
/// (pen, vector editing, Inspect) have seen the key. Every other command is the app's.
pub fn is_canvas_command(action: &Action) -> bool {
    matches!(
        action,
        Action::Edit(_)
            | Action::View(_)
            | Action::Undo
            | Action::Redo
            | Action::Tool(_)
            | Action::Panel(PanelAction::SelectAll)
            | Action::Page(PageCmd::Prev | PageCmd::Next)
            | Action::LayoutEdit(crate::ui::LayoutEdit::Add)
    )
}

/// The app-level command a key runs (dialogs, panels, clipboard, zoom), if any; canvas
/// commands are left to `Input::key`.
pub fn app_key(key: KeyIn, mods: Mods) -> Option<Action> {
    for_key(key, mods).map(|c| c.action).filter(|a| !is_canvas_command(a))
}

/// True for commands that may repeat while their key is held (zoom, paste). Commands
/// that open a dialog or a panel run once per press.
pub fn repeats(action: &Action) -> bool {
    matches!(action, Action::Command(_) | Action::ZoomIn | Action::ZoomOut)
}

/// Commands MCP's `run_command` may run: canvas commands (edits, undo, view toggles,
/// tools, pages). Commands that open a dialog, a panel or the clipboard need the user.
pub fn scriptable(cmd: &Command) -> bool {
    is_canvas_command(&cmd.action)
}

/// A menu entry for command `id`: its label (or `label`), shortcut and enabled state come
/// from the registry; a click sends its action and closes the menu. `selected`: a
/// checkable entry's state. Recorded for tests as `"<prefix> <label>"`.
pub fn menu_entry(ui: &mut egui::Ui, ed: &Editor, id: &str, label: Option<&str>, selected: Option<bool>, prefix: &str, out: &mut Vec<Action>) {
    let Some(cmd) = by_id(id) else {
        debug_assert!(false, "no command {id}");
        return;
    };
    let label = label.unwrap_or(cmd.label);
    let mut button = egui::Button::new(label).shortcut_text(cmd.keys);
    if let Some(on) = selected {
        button = button.selected(on);
    }
    let r = ui.add_enabled(cmd.when.holds(ed), button);
    crate::ui::record_rect(ui, &format!("{prefix} {label}"), r.rect);
    if r.clicked() {
        out.push(cmd.action);
        ui.close();
    }
}

/// MCP's `list_commands` and `run_command` (described in `rf_mcp_core`), answered here
/// because the registry and the canvas live in the app. `None` for every other tool.
/// `busy`: the user is mid-gesture, so commands are refused (as other editing tools are).
pub fn mcp_call(input: &mut crate::input::Input, busy: bool, name: &str, args: serde_json::Value) -> Option<ToolOutput> {
    let out = match name {
        "list_commands" => {
            let rows: Vec<CommandRow> = commands()
                .into_iter()
                .filter(scriptable)
                .map(|c| CommandRow { id: c.id.into(), label: c.label.into(), keys: c.keys.into(), enabled: c.when.holds(&input.editor) })
                .collect();
            json(serde_json::json!({ "commands": rows }))
        }
        "run_command" => match serde_json::from_value::<RunCommandParams>(if args.is_null() { serde_json::json!({}) } else { args }) {
            Ok(p) => match run_scripted(input, busy, &p.id) {
                Ok(changed) => json(serde_json::json!(RunCommandOut { id: p.id, changed })),
                Err(e) => ToolOutput::error(&e),
            },
            Err(e) => ToolOutput::error(&ToolError::new(format!("invalid arguments for run_command: {e}"), "pass {\"id\": \"edit.group\"}")),
        },
        _ => return None,
    };
    Some(out)
}

fn json(v: serde_json::Value) -> ToolOutput {
    ToolOutput { content: vec![Content::Text(v.to_string())], is_error: false }
}

/// Runs scriptable command `id` as one undo step labelled "Assistant: <label>".
fn run_scripted(input: &mut crate::input::Input, busy: bool, id: &str) -> Result<bool, ToolError> {
    let cmd = by_id(id).ok_or_else(|| ToolError::new(format!("no command {id:?}"), "list_commands gives the ids"))?;
    if !scriptable(&cmd) {
        return Err(ToolError::new(format!("{id} needs the user (a dialog, a panel or the clipboard)"), "ask the user to run it in rf"));
    }
    if !cmd.when.holds(&input.editor) {
        return Err(ToolError::new(format!("{id} does not apply now"), "it needs a selection (or more pages, or something to undo): check list_commands' enabled"));
    }
    if busy || input.editor.is_dragging() {
        return Err(ToolError::new("the user is dragging on the canvas right now", "wait a moment and retry the call"));
    }
    input.end_text_edit();
    input.notice = None;
    // Undo and redo are steps of their own; everything else is grouped and labelled.
    let grouped = !matches!(cmd.action, Action::Undo | Action::Redo);
    if grouped && !input.editor.begin_group(&format!("{}{}", crate::mcp_server::LABEL_PREFIX, cmd.label)) {
        return Err(ToolError::new("the editor is busy", "retry the call"));
    }
    let selection = input.editor.selection().to_vec();
    let ran = input.command(&cmd.action).unwrap_or(false);
    let stepped = grouped && input.editor.end_group();
    if let Some(why) = input.notice.take().or_else(|| input.editor.take_refusal()) {
        return Err(ToolError::new(why, "change the selection and retry"));
    }
    // Edits show as an undo step or a new selection; the others (undo, view toggles,
    // tools, pages) say themselves.
    let edits = matches!(cmd.action, Action::Edit(_) | Action::LayoutEdit(_) | Action::Panel(_));
    Ok(stepped || input.editor.selection() != selection || (!edits && ran))
}

#[cfg(test)]
#[path = "commands_tests.rs"]
mod tests;
