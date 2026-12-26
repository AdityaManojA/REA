//! The app's side of the quick-actions palette, find and replace and version snapshots.

use std::path::PathBuf;
use crate::time::{Instant, SystemTime};

use winit::event::{MouseButton, WindowEvent};
use winit::keyboard::{Key, NamedKey};

use crate::palette::PanelAction;
use crate::ui::{colour_picker, PageCmd};
use crate::{files, find, palette, recovery, rename, select_menu, shortcuts, snapshots, App};

/// Where auto-save copies go: `recovery` in rf's per-user folder.
pub(crate) fn recovery_dir() -> Option<PathBuf> {
    crate::settings::rf_dir().map(|d| d.join("recovery"))
}

impl App {
    /// Right click on the canvas: the menu of every layer under the pointer.
    pub(crate) fn open_select_menu(&mut self) -> bool {
        let Some(ctx) = self.gui.as_ref().map(|g| g.ctx().clone()) else { return false };
        let at = self.input.cursor();
        let ids = self.input.layers_at(at);
        select_menu::open(&ctx, egui::pos2(at.x as f32, at.y as f32), ids);
        true
    }

    /// While the eyedropper waits: a left click on the canvas reads the colour there, Esc or
    /// a click elsewhere gives up. `Some(redraw)` when the event was the eyedropper's.
    pub(crate) fn eyedropper_event(&mut self, event: &WindowEvent) -> Option<bool> {
        let ctx = self.gui.as_ref()?.ctx().clone();
        if !colour_picker::picking(&ctx) {
            return None;
        }
        match event {
            WindowEvent::KeyboardInput { event, .. } if event.state.is_pressed() && event.logical_key == Key::Named(NamedKey::Escape) => {
                colour_picker::cancel(&ctx);
                self.input.notice = None;
                Some(true)
            }
            WindowEvent::MouseInput { state, button: MouseButton::Left, .. } if state.is_pressed() => {
                self.input.notice = None;
                let at = self.input.cursor();
                if !self.canvas.contains(at) || self.ui_wants().pointer {
                    colour_picker::cancel(&ctx);
                    return None;
                }
                let (x, y) = ((at.x * self.scale) as u32, (at.y * self.scale) as u32);
                #[cfg(target_arch = "wasm32")]
                self.renderer.as_ref()?.read_pixel_then(x, y, |px| crate::web::post(crate::web::Done::Pixel(px)));
                #[cfg(not(target_arch = "wasm32"))]
                Self::eyedropper_picked(&ctx, self.renderer.as_ref()?.read_pixel(x, y));
                Some(true)
            }
            _ => None,
        }
    }

    /// The eyedropper's colour, or its end when `px` is `None` (nothing to read).
    pub(crate) fn eyedropper_picked(ctx: &egui::Context, px: Option<[u8; 4]>) {
        match px {
            Some([r, g, b, _]) => colour_picker::picked(ctx, [r, g, b]),
            None => colour_picker::cancel(ctx),
        }
    }

    /// Copies an unsaved document for crash recovery when due; returns when to look again.
    pub(crate) fn auto_save(&mut self) -> Option<Instant> {
        let (ed, dirty) = (&self.input.editor, self.input.editor.is_dirty());
        self.recovery.tick(ed.doc(), self.path.as_deref(), dirty, Instant::now());
        self.recovery.deadline(dirty)
    }

    /// rf is stopping on an error: keep the unsaved changes for the next start.
    #[cfg(not(target_arch = "wasm32"))]
    pub(crate) fn keep_recovery_copy(&mut self) {
        if self.input.editor.is_dirty() {
            self.recovery.write_now(self.input.editor.doc(), self.path.as_deref());
        }
    }

    /// Offers to restore what a crash left behind, newest first, until one is restored.
    pub(crate) fn offer_recovery(&mut self) {
        let Some(dir) = recovery_dir() else { return };
        // A file opened from the command line with unsaved changes cannot happen; be safe.
        if self.input.editor.is_dirty() {
            return;
        }
        for orphan in recovery::orphans(&dir) {
            let doc = match orphan.load() {
                Ok(d) => d,
                Err(e) => {
                    rlog!("rf: a recovery copy could not be read: {e}");
                    continue;
                }
            };
            let name = files::display_name(orphan.path.as_deref());
            let age = orphan.written.elapsed().unwrap_or_default().as_secs() / 60;
            let w = self.dialog_parent();
            match files::confirm_recover(w.as_deref(), &name, age) {
                Some(true) => {
                    let path = orphan.path.clone();
                    self.install(doc, path);
                    self.input.editor.mark_unsaved();
                    self.recovery.adopt(orphan);
                    break;
                }
                Some(false) => orphan.discard(),
                None => {}
            }
        }
        self.after_dialogs();
        self.redraw();
    }

    /// Runs a palette, find or version command; true when something visible changed.
    pub(crate) fn panel(&mut self, a: PanelAction) -> bool {
        // The browser has no folder beside the document to keep versions in.
        if cfg!(target_arch = "wasm32") && matches!(a, PanelAction::SaveVersion | PanelAction::History) {
            self.input.notice = Some(files::desktop_only("Version history"));
            return true;
        }
        let ctx = self.gui.as_ref().map(|g| g.ctx().clone());
        match a {
            PanelAction::Palette => ctx.iter().for_each(palette::toggle),
            PanelAction::Find => ctx.iter().for_each(find::open),
            PanelAction::Shortcuts => ctx.iter().for_each(shortcuts::toggle),
            PanelAction::Variables => ctx.iter().for_each(crate::ui::toggle_variables_window),
            PanelAction::Icons => ctx.iter().for_each(crate::icons::toggle),
            PanelAction::SpellFix { .. } | PanelAction::SpellLearn(_) | PanelAction::SpellToggle | PanelAction::SpellDictionary => return self.spell(a),
            PanelAction::PlaceIcon(name) => {
                let centre = self.input.view.screen_to_world(self.canvas.center());
                self.input.notice = crate::icons::place(&mut self.input, &name, centre);
            }
            PanelAction::SelectAll => self.input.editor.select_all(),
            PanelAction::LightTheme => {
                self.settings.light = !self.settings.light;
                self.settings.save();
                ctx.iter().for_each(|c| crate::ui::theme::set_light(c, self.settings.light));
            }
            PanelAction::Rename => ctx.iter().for_each(rename::open),
            PanelAction::RenameLayers(names) => return rename::apply(&mut self.input.editor, &names),
            PanelAction::Library(c) => return self.library_cmd(c),
            PanelAction::Script(c) => return self.script_cmd(c),
            PanelAction::Collab(c) => return self.collab_cmd(c),
            PanelAction::FindGo(id) => {
                // A match on another page: show that page first.
                if let Some(page) = rf_scene::page_of(self.input.editor.doc(), id) {
                    self.input.go_to_page(page);
                }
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
        if cfg!(target_arch = "wasm32") {
            return;
        }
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

    /// Runs a page command; true when something visible changed. Each page keeps its own
    /// view (`Input::sync_page_view`).
    pub(crate) fn page_cmd(&mut self, cmd: PageCmd) -> bool {
        self.input.cancel();
        let ed = &mut self.input.editor;
        let current = ed.current_page();
        let changed = match cmd {
            PageCmd::Go(id) => return self.input.go_to_page(id),
            PageCmd::Prev => return self.input.step_page(-1),
            PageCmd::Next => return self.input.step_page(1),
            PageCmd::Add => ed.add_page(None).is_some(),
            PageCmd::Duplicate(id) => ed.duplicate_page(id.unwrap_or(current)).is_some(),
            PageCmd::Delete(id) => ed.delete_page(id.unwrap_or(current)),
            PageCmd::Move(id, by) => {
                let id = id.unwrap_or(current);
                let at = ed.doc().pages().iter().position(|p| *p == id);
                at.and_then(|i| i.checked_add_signed(by.into())).is_some_and(|i| ed.move_page(id, i))
            }
        };
        self.input.sync_page_view();
        changed
    }

    /// The current page's name when the document has more than one page.
    fn page_name(&self) -> Option<String> {
        let ed = &self.input.editor;
        (ed.doc().pages().len() > 1).then(|| ed.doc().get(ed.current_page()).map(|p| p.name.clone())).flatten()
    }

    /// The file name, or a preview's name.
    fn file_name(&self) -> String {
        match (&self.path, &self.untitled) {
            (None, Some(n)) => n.clone(),
            _ => files::display_name(self.path.as_deref()),
        }
    }

    /// The document's name in the top bar: its file name or a preview's name, with
    /// " — page" when there is more than one page.
    pub(crate) fn doc_name(&self) -> String {
        match self.page_name() {
            Some(p) => format!("{} — {p}", self.file_name()),
            None => self.file_name(),
        }
    }

    /// `rf — name` (with " — page" when there is more than one page), `*` when dirty.
    pub(crate) fn window_title(&self) -> String {
        files::window_title(&self.file_name(), self.page_name().as_deref(), self.input.editor.is_dirty())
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
    fn page_commands_keys_titles_and_per_page_views() {
        use crate::input::{KeyIn, Mods};
        use crate::ui::PageCmd;
        let mut app = App::new(BackendChoice::Auto);
        let p1 = app.input.editor.current_page();
        assert_eq!(app.doc_name(), "Untitled", "one page: no page name");
        assert!(app.apply(Action::Page(PageCmd::Add)));
        let p2 = app.input.editor.current_page();
        assert_ne!(p1, p2);
        assert_eq!(app.doc_name(), "Untitled — Page 2");
        assert_eq!(app.window_title(), "rf — Untitled — Page 2*");
        // Each page keeps its own zoom.
        app.input.view.zoom = 3.0;
        assert!(app.input.key(KeyIn::PageUp, Mods::default()), "Page Up: the previous page");
        assert_eq!(app.input.editor.current_page(), p1);
        assert_eq!(app.input.view.zoom, 1.0, "page 1's own view");
        app.input.view.zoom = 0.5;
        assert!(app.input.key(KeyIn::PageDown, Mods::default()));
        assert_eq!((app.input.editor.current_page(), app.input.view.zoom), (p2, 3.0));
        assert!(!app.input.key(KeyIn::PageDown, Mods::default()), "no page after the last");
        assert!(app.apply(Action::Page(PageCmd::Go(p1))));
        assert_eq!(app.input.view.zoom, 0.5);
        // Undo of the add shows page 1; redo page 2 with its view.
        assert!(app.apply(Action::Page(PageCmd::Move(None, 1))), "page 1 moves down");
        assert_eq!(app.input.editor.doc().pages(), vec![p2, p1]);
        app.apply(Action::Undo);
        app.apply(Action::Undo);
        assert_eq!(app.input.editor.doc().pages(), vec![p1]);
        app.apply(Action::Redo);
        assert_eq!((app.input.editor.current_page(), app.input.view.zoom), (p2, 3.0));
        assert!(app.apply(Action::Page(PageCmd::Duplicate(None))));
        assert_eq!(app.input.editor.doc().pages().len(), 3);
        assert!(app.apply(Action::Page(PageCmd::Delete(None))));
        assert_eq!(app.input.editor.doc().pages().len(), 2);
        // A new document forgets the views.
        app.install(crate::files::new_document(), None);
        assert_eq!(app.input.editor.doc().pages().len(), 1);
        assert_eq!(app.doc_name(), "Untitled");
    }

    #[test]
    fn find_goes_to_a_match_on_another_page() {
        let mut app = App::new(BackendChoice::Auto);
        let p1 = app.input.editor.current_page();
        app.apply(Action::Page(crate::ui::PageCmd::Add));
        let p2 = app.input.editor.current_page();
        let t = crate::text::create_with(&mut app.input.editor, kurbo::Point::new(10.0, 10.0), "Text");
        crate::text::apply(&mut app.input.editor, t, rf_model::TextProps::new("needle", 24.0));
        app.apply(Action::Page(crate::ui::PageCmd::Go(p1)));
        let hits = crate::find::find_matches(app.input.editor.doc(), "needle", Default::default());
        assert_eq!(hits.iter().map(|h| h.id).collect::<Vec<_>>(), [t], "every page is searched");
        assert!(app.apply(Action::Panel(PanelAction::FindGo(t))));
        assert_eq!(app.input.editor.current_page(), p2, "switched to the match's page");
        assert_eq!(app.input.editor.selection(), [t]);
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
