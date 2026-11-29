//! The app's side of the quick-actions palette, find and replace and version snapshots.

use std::time::{Instant, SystemTime};

use crate::palette::PanelAction;
use crate::{files, find, palette, snapshots, App};

impl App {
    /// Runs a palette, find or version command; true when something visible changed.
    pub(crate) fn panel(&mut self, a: PanelAction) -> bool {
        let ctx = self.gui.as_ref().map(|g| g.ctx().clone());
        match a {
            PanelAction::Palette => ctx.iter().for_each(palette::toggle),
            PanelAction::Find => ctx.iter().for_each(find::open),
            PanelAction::SelectAll => self.input.editor.select_all(),
            PanelAction::FindGo(id) => {
                self.input.editor.select_ids(&[id], false);
                if let Some(b) = rf_scene::node_bounds(self.input.editor.doc(), id) {
                    self.input.view = find::reveal(self.input.view, self.canvas, b);
                }
            }
            PanelAction::Replace(edits) => return find::apply_replace(&mut self.input.editor, &edits),
            PanelAction::SaveVersion => {
                if self.path.is_none() && !self.save(false) {
                    return false;
                }
                ctx.iter().for_each(snapshots::ask_name);
            }
            PanelAction::SaveVersionNamed(name) => {
                let Some(path) = self.path.clone() else { return false };
                if let Err(e) = snapshots::save(self.input.editor.doc(), &path, &name, SystemTime::now()) {
                    self.error_dialog(e);
                }
                self.refresh_versions();
            }
            PanelAction::History => match self.path.clone() {
                Some(p) => ctx.iter().for_each(|c| snapshots::show_history(c, snapshots::list(&p))),
                None => {
                    let w = self.dialog_parent();
                    files::show_info(w.as_deref(), "Save the document first: versions are stored next to its file.");
                }
            },
            PanelAction::VersionPreview(p) => {
                if !self.confirm_discard() {
                    return false;
                }
                match rf_io::load_document(&p) {
                    Ok(doc) => {
                        self.install(doc, None);
                        let name = p.file_name().and_then(|n| snapshots::parse_file_name(&n.to_string_lossy())).map_or_else(|| "Version".into(), |(_, n)| n);
                        self.untitled = Some(format!("{name} (version)"));
                    }
                    Err(e) => self.error_dialog(format!("Could not open {}:\n\n{e}", p.display())),
                }
            }
            PanelAction::VersionRestore(p) => match rf_io::load_document(&p) {
                Ok(doc) => {
                    self.input.cancel();
                    return self.input.editor.restore_snapshot(&doc);
                }
                Err(e) => self.error_dialog(format!("Could not open {}:\n\n{e}", p.display())),
            },
            PanelAction::VersionDelete(p) => {
                let Some(doc_path) = self.path.clone() else { return false };
                if let Err(e) = snapshots::delete(&doc_path, &p) {
                    self.error_dialog(e);
                }
                self.refresh_versions();
            }
        }
        true
    }

    fn refresh_versions(&self) {
        if let (Some(g), Some(p)) = (&self.gui, &self.path) {
            snapshots::refresh(g.ctx(), snapshots::list(p));
        }
    }

    /// Stores an automatic snapshot when one is due (see `snapshots::auto_due`) and prunes
    /// the old ones. Documents without a file are skipped.
    pub(crate) fn auto_snapshot(&mut self) {
        let now = Instant::now();
        if !snapshots::auto_due(self.last_auto, now, self.input.editor.is_dirty()) {
            return;
        }
        self.last_auto = now;
        let Some(path) = self.path.clone() else { return };
        match snapshots::save(self.input.editor.doc(), &path, snapshots::AUTO_NAME, SystemTime::now()) {
            Ok(_) => _ = snapshots::prune_autos(&path, snapshots::MAX_AUTO),
            Err(e) => rlog!("rf: automatic version failed: {e}"),
        }
        self.refresh_versions();
    }

    /// The document's name in the top bar and title: its file name, or a preview's name.
    pub(crate) fn doc_name(&self) -> String {
        match (&self.path, &self.untitled) {
            (None, Some(n)) => n.clone(),
            _ => files::display_name(self.path.as_deref()),
        }
    }

    /// `rf — name`, with `*` when dirty.
    pub(crate) fn window_title(&self) -> String {
        let dirty = self.input.editor.is_dirty();
        match (&self.path, &self.untitled) {
            (None, Some(n)) => format!("rf — {n}{}", if dirty { "*" } else { "" }),
            _ => files::window_title(self.path.as_deref(), dirty),
        }
    }
}

#[cfg(test)]
mod tests {
    use crate::palette::PanelAction;
    use crate::ui::Action;
    use crate::{snapshots, App};
    use rf_render::BackendChoice;

    #[test]
    fn versions_save_restore_undo_and_delete_through_the_app() {
        let dir = std::env::temp_dir().join(format!("rf-app-versions-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("doc.rf");
        let mut app = App::new(BackendChoice::Auto);
        rf_io::save_document(app.input.editor.doc(), &path).unwrap();
        app.path = Some(path.clone());
        app.input.editor.mark_saved();
        let count = |app: &App| app.input.editor.doc().len();
        let before = count(&app);
        assert!(app.apply(Action::Panel(PanelAction::SaveVersionNamed("start".into()))));
        let v = snapshots::list(&path);
        assert_eq!((v.len(), v[0].name.as_str()), (1, "start"));
        // Change the document, then restore the version: one undo step brings the change back.
        app.input.editor.select_all();
        app.apply(Action::Edit(crate::input::EditCmd::Delete));
        let changed = count(&app);
        assert!(changed < before);
        assert!(app.apply(Action::Panel(PanelAction::VersionRestore(v[0].path.clone()))));
        assert_eq!(count(&app), before);
        assert!(app.input.editor.is_dirty());
        app.apply(Action::Undo);
        assert_eq!(count(&app), changed, "restore undone");
        assert!(app.apply(Action::Panel(PanelAction::VersionDelete(v[0].path.clone()))));
        assert!(snapshots::list(&path).is_empty());
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn replace_and_find_go_through_the_app() {
        let mut app = App::new(BackendChoice::Auto);
        let doc = app.input.editor.doc();
        let text = rf_scene::draw_order(doc).into_iter().find(|id| matches!(doc.get(*id).unwrap().props, rf_model::NodeProps::Text(_))).unwrap();
        assert!(app.apply(Action::Panel(PanelAction::FindGo(text))));
        assert_eq!(app.input.editor.selection(), [text]);
        assert!(app.apply(Action::Panel(PanelAction::Replace(vec![(text, "Replaced".into())]))));
        assert!(app.input.editor.undo());
        assert!(!app.input.editor.can_undo(), "one step");
    }
}
