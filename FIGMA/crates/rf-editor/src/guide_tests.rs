//! Tests for ruler guide commands.

use super::*;
use rf_model::{GridKind, GuideAxis, LayoutGrid, MAX_LAYOUT_GRIDS};

fn g(axis: GuideAxis, position: f64) -> Guide {
    Guide { axis, position }
}

#[test]
fn guide_commands_are_one_undo_step_each() {
    let mut e = Editor::new(Document::new(1));
    assert!(e.add_guide(g(GuideAxis::X, 10.0)));
    assert!(e.add_guide(g(GuideAxis::Y, 20.0)));
    assert!(e.move_guide(0, 15.0));
    assert!(!e.move_guide(0, 15.0), "unchanged: no step");
    assert!(!e.move_guide(5, 1.0), "out of range");
    assert!(!e.move_guide(0, f64::NAN));
    assert!(!e.add_guide(g(GuideAxis::X, f64::INFINITY)));
    assert!(e.remove_guide(1));
    assert!(!e.remove_guide(1));
    assert_eq!(e.doc().guides(), &[g(GuideAxis::X, 15.0)]);
    assert!(e.is_dirty());
    assert!(e.undo());
    assert_eq!(e.doc().guides(), &[g(GuideAxis::X, 15.0), g(GuideAxis::Y, 20.0)]);
    assert!(e.undo());
    assert_eq!(e.doc().guides(), &[g(GuideAxis::X, 10.0), g(GuideAxis::Y, 20.0)]);
    assert!(e.undo() && e.undo());
    assert!(e.doc().guides().is_empty());
    assert!(!e.is_dirty());
    assert!(e.redo());
    assert_eq!(e.doc().guides(), &[g(GuideAxis::X, 10.0)]);
}

#[test]
fn guide_commands_wait_for_a_drag() {
    let mut doc = Document::new(1);
    let n = doc.insert(doc.first_page(), 0, NewNode::new(NodeKind::RoundedRectangle, "r", Size::new(10.0, 10.0))).unwrap();
    let mut e = Editor::new(doc);
    e.select_ids(&[n], false);
    e.begin_move();
    assert!(!e.add_guide(g(GuideAxis::X, 1.0)));
    e.end_drag();
    assert!(e.add_guide(g(GuideAxis::X, 1.0)));
}

#[test]
fn guides_survive_save_and_load_and_old_files_load() {
    let mut e = Editor::new(Document::new(1));
    e.add_guide(g(GuideAxis::Y, -40.5));
    let text = rf_io::document_to_string(e.doc()).unwrap();
    let back = rf_io::document_from_str(&text).unwrap();
    assert_eq!(back.guides(), &[g(GuideAxis::Y, -40.5)]);
    // A file without guides (as written before they existed) loads with none.
    let old = rf_io::document_to_string(&Document::new(1)).unwrap();
    assert!(!old.contains("guides"));
    assert!(rf_io::document_from_str(&old).unwrap().guides().is_empty());
}

#[test]
fn layout_grids_on_frames_with_undo_copies_and_files() {
    let mut doc = Document::new(1);
    let f = doc.insert(doc.first_page(), 0, NewNode::new(NodeKind::Frame, "F", Size::new(100.0, 100.0))).unwrap();
    let r = doc.insert(doc.first_page(), 1, NewNode::new(NodeKind::RoundedRectangle, "r", Size::new(10.0, 10.0))).unwrap();
    let mut e = Editor::new(doc);
    let grid = LayoutGrid { cell: 8.0, ..LayoutGrid::default() };
    let cols = LayoutGrid::tracks_of(GridKind::Columns);
    let grids = vec![grid, cols];
    assert!(!e.set_layout_grids(r, vec![grid]), "frames only");
    assert!(!e.set_layout_grids(f, vec![LayoutGrid { cell: 0.5, ..grid }]), "cell below the minimum");
    assert!(!e.set_layout_grids(f, vec![LayoutGrid { count: Some(0), ..cols }]), "no columns");
    assert!(!e.set_layout_grids(f, vec![grid; MAX_LAYOUT_GRIDS + 1]), "too many");
    assert!(e.set_layout_grids(f, grids.clone()));
    assert!(!e.set_layout_grids(f, grids.clone()), "unchanged");
    assert_eq!(e.doc().get(f).unwrap().layout_grids, grids);
    // Survives save and load; a duplicate carries it.
    let back = rf_io::document_from_str(&rf_io::document_to_string(e.doc()).unwrap()).unwrap();
    assert_eq!(back.get(f).unwrap().layout_grids, grids);
    e.select_ids(&[f], false);
    e.duplicate_selection();
    let copy = e.selection()[0];
    assert_ne!(copy, f);
    assert_eq!(e.doc().get(copy).unwrap().layout_grids, grids);
    e.undo();
    assert!(e.set_layout_grids(f, Vec::new()));
    e.undo();
    assert_eq!(e.doc().get(f).unwrap().layout_grids, grids);
    e.undo();
    assert!(e.doc().get(f).unwrap().layout_grids.is_empty());
    // Files without grids do not mention them.
    assert!(!rf_io::document_to_string(e.doc()).unwrap().contains("layout_grid"));
}
