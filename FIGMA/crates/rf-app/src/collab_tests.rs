//! Two apps in one process sharing a document over TCP, through the app's own commands.

use super::*;
use kurbo::Rect;
use rf_editor::ShapeKind;
use rf_render::BackendChoice;

/// Ticks both apps until `done` holds.
fn pump(a: &mut App, b: &mut App, what: &str, done: impl Fn(&App, &App) -> bool) {
    let deadline = Instant::now() + Duration::from_secs(30);
    while !done(a, b) {
        a.collab_tick();
        b.collab_tick();
        assert!(Instant::now() < deadline, "waited too long for: {what}");
        std::thread::sleep(Duration::from_millis(5));
    }
}

fn people(a: &App) -> usize {
    a.collab.me.as_ref().map_or(0, |p| p.people().len())
}

#[test]
fn two_apps_edit_one_document_over_the_network() {
    let mut host = App::new(BackendChoice::Auto);
    host.collab_cmd(CollabCmd::Host { name: "Hana".into() });
    let (addr, code) = {
        let h = host.collab.host.as_ref().expect("hosting");
        (h.addr().to_string(), h.code().to_string())
    };
    let mut guest = App::new(BackendChoice::Auto);
    guest.collab_cmd(CollabCmd::Join { name: "Ana".into(), address: addr, code });
    pump(&mut host, &mut guest, "Ana joins", |h, g| people(h) == 2 && g.collab.me.is_some());
    assert!(rf_collab::client::same_document(host.input.editor.doc(), guest.input.editor.doc()));
    assert_eq!(guest.untitled.as_deref(), Some("Shared by Hana"));
    assert!(guest.input.editor.is_dirty(), "closing asks to save a copy");

    // Ana draws; Hana sees the layer and Ana's selection of it.
    let id = guest.input.editor.add_shape(ShapeKind::Rectangle, Rect::new(10.0, 10.0, 60.0, 60.0)).unwrap();
    guest.input.editor.select_ids(&[id], false);
    guest.collab.touch();
    pump(&mut host, &mut guest, "Hana gets the layer", |h, _| h.input.editor.doc().get(id).is_some());
    pump(&mut host, &mut guest, "Hana sees the selection", |h, _| {
        h.collab.me.as_ref().is_some_and(|p| p.others().any(|(who, pr)| who.name == "Ana" && pr.selection == [id]))
    });
    // Hana renames it; Ana gets that.
    assert!(host.input.editor.rename(id, "Hana's".into()));
    host.collab.touch();
    pump(&mut host, &mut guest, "Ana gets the name", |_, g| g.input.editor.doc().get(id).is_some_and(|n| n.name == "Hana's"));

    // Opening another document leaves the session.
    guest.install(rf_model::Document::new(1), None);
    assert!(guest.collab.me.is_none());
    pump(&mut host, &mut guest, "Ana is gone", |h, _| people(h) == 1);
    host.collab_cmd(CollabCmd::Leave);
    assert!(host.collab.host.is_none() && host.collab.me.is_none());
}
