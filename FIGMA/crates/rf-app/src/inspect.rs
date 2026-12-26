//! Inspect mode for developer handoff (wave 5), the app's side: which UI actions edit the
//! design (refused while inspecting), and the Inspect panel's commands: Copy as CSS, Export
//! code (HTML + CSS), asset downloads, annotations and dev links, ready for handoff.
//! The panel itself is `ui/inspect_panel.rs`, the canvas side `input/inspect.rs`.

use std::path::Path;

use rf_io::CssUnit;
use rf_model::{Handoff, ImageId, NodeId};

use crate::files::{self, IoCmd};
use crate::input::{AppCommand, EditCmd, Tool, READ_ONLY};
use crate::palette::PanelAction;
use crate::ui::{Action, PageCmd};
use crate::{export, App};

/// A command of Inspect mode (top bar, Inspect panel, Edit menu, quick actions).
#[derive(Debug, Clone, PartialEq)]
pub enum InspectCmd {
    /// Inspect mode on or off (Shift+D).
    Toggle,
    /// Copy the selected layers' CSS.
    CopyCss(CssUnit),
    /// Write the single selected layer as HTML + CSS (index.html, styles.css, assets/) into
    /// a folder the user picks.
    ExportCode(CssUnit),
    /// The same as a React function component with Tailwind classes (`<Name>.jsx`).
    ExportReact(CssUnit),
    /// Save one asset of a layer into a folder the user picks.
    ExportAsset(NodeId, AssetKind),
    /// Replace a layer's annotations and dev links (one undo step).
    SetHandoff(NodeId, Handoff),
    /// Mark a top-level frame ready for handoff as it is now, or clear the mark.
    SetReady(NodeId, bool),
}

/// What an Assets row saves.
#[derive(Debug, Clone, PartialEq)]
pub enum AssetKind {
    /// The layer's export settings (as File → Export does).
    Settings,
    /// The layer as an SVG file (icons).
    Svg,
    /// An image fill's own file, as it was placed (PNG, JPEG, WebP or GIF).
    Image(ImageId),
}

/// True when `action` would change the design: refused in Inspect mode. Selection, zoom,
/// pages, copying, exporting, undo / redo and handoff edits stay available.
pub fn edits_design(action: &Action) -> bool {
    match action {
        Action::Edit(EditCmd::GoToMain) => false,
        Action::Edit(_) => true,
        Action::Command(c) => matches!(
            c,
            AppCommand::Cut | AppCommand::Paste | AppCommand::PasteInPlace
        ),
        Action::Tool(t) => *t != Tool::Select,
        Action::Io(c) => matches!(
            c,
            IoCmd::PlaceImage | IoCmd::Import | IoCmd::SetExport(..) | IoCmd::ImageMode(..)
        ),
        Action::Page(p) => matches!(
            p,
            PageCmd::Add | PageCmd::Duplicate(_) | PageCmd::Delete(_) | PageCmd::Move(..)
        ),
        Action::Panel(p) => matches!(
            p,
            PanelAction::Replace(_) | PanelAction::RenameLayers(_) | PanelAction::VersionRestore(_) | PanelAction::PlaceIcon(_)
        ),
        Action::SetVisible { .. }
        | Action::SetLocked { .. }
        | Action::Rename { .. }
        | Action::SetGrids { .. }
        | Action::Structure(_) => true,
        Action::TextBegin(_)
        | Action::TextContent { .. }
        | Action::TextStyle { .. }
        | Action::Geometry { .. }
        | Action::Paint { .. } => true,
        Action::LayoutEdit(_)
        | Action::StyleEdit(_)
        | Action::ComponentEdit(_)
        | Action::VariableEdit(_) => true,
        Action::File(_)
        | Action::Undo
        | Action::Redo
        | Action::ZoomOut
        | Action::ZoomIn
        | Action::Zoom100
        | Action::Fit
        | Action::Present => false,
        Action::Select { .. }
        | Action::TextCommit
        | Action::EndGesture
        | Action::View(_)
        | Action::AssistantAccess
        | Action::Chat(_)
        | Action::Inspect(_) => false,
        Action::Proto(e) => !matches!(e, crate::ui::ProtoEdit::Tab(_)),
    }
}

/// The CSS of `ids` (each as a block named after its layer), with the notes on what CSS
/// leaves out as comments.
pub fn css_text(doc: &rf_model::Document, ids: &[NodeId], unit: CssUnit) -> String {
    let mut out = String::new();
    for &id in ids {
        let Some(n) = doc.get(id) else { continue };
        let css = rf_io::node_css(doc, id, unit);
        if !out.is_empty() {
            out.push('\n');
        }
        for note in &css.notes {
            out.push_str(&format!("/* {} */\n", note.replace("*/", "* /")));
        }
        let class = Some(rf_io::css_ident(&n.name))
            .filter(|c| !c.is_empty())
            .unwrap_or_else(|| "layer".into());
        out.push_str(&css.text(&format!(".{class}")));
    }
    out
}

/// Writes `kind` of `id` into `folder`; the file written.
pub fn write_asset(
    doc: &rf_model::Document,
    id: NodeId,
    kind: &AssetKind,
    folder: &Path,
) -> Result<Vec<std::path::PathBuf>, String> {
    let n = doc.get(id).ok_or("the layer is gone")?;
    let stem = export::safe_file_stem(&n.name);
    let (name, bytes) = match kind {
        AssetKind::Settings => return Err("use the export settings".into()),
        AssetKind::Svg => (
            format!("{stem}.svg"),
            rf_io::export_svg(doc, &[id], 1.0)
                .map_err(|e| e.to_string())?
                .into_bytes(),
        ),
        AssetKind::Image(img) => {
            let blob = doc.image(img).ok_or("the image is gone")?;
            (rf_io::image_file_name(doc, img), blob.bytes.to_vec())
        }
    };
    let path = folder.join(name);
    crate::files::write(&path, &bytes).map_err(|e| format!("{}: {e}", path.display()))?;
    Ok(vec![path])
}

impl App {
    /// Runs an Inspect command; true when something visible changed.
    pub(crate) fn inspect(&mut self, cmd: InspectCmd) -> bool {
        let ed = &mut self.input.editor;
        match cmd {
            InspectCmd::Toggle => {
                self.props.end(ed);
                let on = !self.input.inspect;
                self.input.set_inspect(on);
            }
            InspectCmd::CopyCss(unit) => {
                let text = css_text(ed.doc(), ed.selection(), unit);
                if text.is_empty() {
                    return false;
                }
                self.clipboard.set(text);
                self.input.notice = Some("CSS copied".into());
            }
            InspectCmd::ExportCode(unit) => self.export_code(unit, false),
            InspectCmd::ExportReact(unit) => self.export_code(unit, true),
            InspectCmd::ExportAsset(id, AssetKind::Settings) => {
                return self.run_io(IoCmd::ExportNode(id))
            }
            InspectCmd::ExportAsset(id, kind) => {
                let w = self.dialog_parent();
                let Some(folder) = files::pick_folder(w.as_deref(), "Save asset to folder") else {
                    return false;
                };
                match write_asset(self.input.editor.doc(), id, &kind, &folder) {
                    Ok(p) => self.input.notice = Some(format!("Saved {}", p[0].display())),
                    Err(e) => self.error_dialog(format!("Could not save the asset:\n\n{e}")),
                }
            }
            InspectCmd::SetHandoff(id, h) => return ed.set_handoff(id, h),
            InspectCmd::SetReady(id, ready) => return ed.set_ready(id, ready),
        }
        true
    }

    /// Export code for the single selected layer into a folder the user picks.
    fn export_code(&mut self, unit: CssUnit, react: bool) {
        let ed = &self.input.editor;
        let &[id] = ed.selection() else {
            self.input.notice = Some("Export code: select one frame or layer".into());
            return;
        };
        let export = if react { rf_io::export_react } else { rf_io::export_code };
        let e = match export(ed.doc(), id, unit) {
            Ok(e) => e,
            Err(e) => return self.error_dialog(format!("Could not export code:\n\n{e}")),
        };
        let w = self.dialog_parent();
        let Some(folder) = files::pick_folder(w.as_deref(), "Export code to folder") else {
            return;
        };
        match rf_io::write_code_export(&e, &folder) {
            Ok(written) => {
                let mut text = format!(
                    "Exported {} files to {}",
                    written.len(),
                    folder.display()
                );
                if !e.notes.is_empty() {
                    text.push_str("\n\nNot exported as designed:\n");
                    text.push_str(&e.notes.join("\n"));
                }
                files::show_info(w.as_deref(), &text);
            }
            Err(e) => self.error_dialog(format!("Could not write the code export:\n\n{e}")),
        }
    }

    /// Inspect mode refuses `action` when it would change the design; true when refused
    /// (the reason is shown as a notice).
    pub(crate) fn refused_in_inspect(&mut self, action: &Action) -> bool {
        let refuse = self.input.inspect && edits_design(action);
        if refuse {
            self.input.notice = Some(READ_ONLY.into());
        }
        refuse
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::input::KeyIn;
    use rf_render::BackendChoice;

    #[test]
    fn inspect_mode_through_the_app_refuses_edits_but_takes_handoff_and_copy() {
        let mut app = App::new(BackendChoice::Auto);
        let id = crate::layers::rows(app.input.editor.doc(), app.input.editor.current_page())[0].id;
        assert!(app.apply(Action::Inspect(InspectCmd::Toggle)));
        assert!(app.input.inspect);
        app.apply(Action::Select { id, add: false });
        assert_eq!(app.input.editor.selection(), [id]);
        let n = app.input.editor.doc().len();
        app.apply(Action::Edit(EditCmd::Delete));
        app.apply(Action::Rename {
            id,
            name: "X".into(),
        });
        app.apply(Action::Tool(Tool::Rectangle));
        assert_eq!(app.input.editor.doc().len(), n);
        assert_ne!(app.input.editor.doc().get(id).unwrap().name, "X");
        assert_eq!(app.input.notice.as_deref(), Some(READ_ONLY));
        assert!(!app.input.editor.can_undo());
        // Handoff edits are allowed and undoable.
        let mut h = Handoff::default();
        h.annotations.push(rf_model::Annotation {
            text: "Check spacing".into(),
            properties: Vec::new(),
        });
        assert!(app.apply(Action::Inspect(InspectCmd::SetHandoff(id, h.clone()))));
        assert_eq!(app.input.editor.doc().get(id).unwrap().handoff, h);
        app.apply(Action::Undo);
        assert!(app.input.editor.doc().get(id).unwrap().handoff.is_empty());
        // Copy as CSS goes to the clipboard.
        app.apply(Action::Inspect(InspectCmd::CopyCss(CssUnit::Px)));
        let text = app.clipboard.get().unwrap();
        assert!(text.contains("width:"), "{text}");
        // Shift+D leaves.
        assert!(app.input.key(
            KeyIn::Char('d'),
            crate::input::Mods {
                shift: true,
                ..Default::default()
            }
        ));
        assert!(!app.input.inspect);
    }

    #[test]
    fn assets_are_written_as_svg_or_the_image_file() {
        let mut doc = rf_model::Document::new(1);
        let page = doc.first_page();
        let png = rf_io::encode_png(1, 1, &[0, 0, 255, 255]).unwrap();
        let img = doc
            .add_image(rf_io::image_blob_from_bytes(&png).unwrap())
            .unwrap();
        let mut n = rf_model::NewNode::new(
            rf_model::NodeKind::Star,
            "Star icon",
            kurbo::Size::new(16.0, 16.0),
        );
        n.fills = vec![rf_model::Paint::Image(rf_model::ImagePaint::new(
            img.clone(),
            rf_model::ImageScaleMode::Fill,
        ))];
        let id = doc.insert(page, 0, n).unwrap();
        let dir = std::env::temp_dir().join(format!("rf-inspect-assets-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let svg = write_asset(&doc, id, &AssetKind::Svg, &dir).unwrap();
        assert!(std::fs::read_to_string(&svg[0])
            .unwrap()
            .starts_with("<svg"));
        let file = write_asset(&doc, id, &AssetKind::Image(img), &dir).unwrap();
        assert_eq!(std::fs::read(&file[0]).unwrap(), png);
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
