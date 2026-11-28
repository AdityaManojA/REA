//! Text-node helpers shared by the canvas (Text tool, resize) and the properties panel:
//! measuring with rf-render and keeping each box's size in step with its text.

use kurbo::{Point, Size};
use rf_editor::Editor;
use rf_model::{NodeId, NodeProps, TextProps};
use rf_render::measure_text;

/// Content and font size of a text node made with the Text tool.
pub const PLACEHOLDER: &str = "Text";
pub const NEW_FONT_SIZE: f64 = 24.0;
/// A box this close (world units) to its text's unwrapped width is "auto width": it grows
/// and shrinks with its content. Any other width is a wrap width the user chose.
const AUTO_WIDTH_TOL: f64 = 0.5;

pub fn text_props(ed: &Editor, id: NodeId) -> Option<(TextProps, Size)> {
    let n = ed.doc().get(id)?;
    match &n.props {
        NodeProps::Text(p) => Some((p.clone(), n.size)),
        _ => None,
    }
}

pub fn is_auto_width(props: &TextProps, size: Size) -> bool {
    (measure_text(props, f64::INFINITY).width - size.width).abs() <= AUTO_WIDTH_TOL
}

/// Box for `new` text in a box that held `old` at `old_size`: an auto-width box fits the
/// new text unwrapped; any other keeps its wrap width. Height always from measurement.
pub fn box_for(old: &TextProps, old_size: Size, new: &TextProps) -> Size {
    let wrap = if is_auto_width(old, old_size) { f64::INFINITY } else { old_size.width };
    measure_text(new, wrap)
}

/// Creates a placeholder text node at `at` (world), auto width, or wrapped at `drag_width`
/// when the press was dragged; selects it and opens an edit session on it.
pub fn create(ed: &mut Editor, at: Point, drag_width: Option<f64>) -> Option<NodeId> {
    let props = TextProps::new(PLACEHOLDER, NEW_FONT_SIZE);
    let size = measure_text(&props, drag_width.map_or(f64::INFINITY, |w| w.max(1.0)));
    let id = ed.add_text(at, props, size)?;
    ed.begin_text_edit(id);
    Some(id)
}

/// Applies `new` to text node `id` with a re-measured box: inside the open session on `id`
/// if there is one, else as one undo step. False when nothing changed or `id` is not text.
pub fn apply(ed: &mut Editor, id: NodeId, new: TextProps) -> bool {
    let Some((old, size)) = text_props(ed, id) else { return false };
    if !new.is_valid() {
        return false;
    }
    let size = box_for(&old, size, &new);
    if ed.text_editing() == Some(id) {
        ed.update_text_edit(new, size)
    } else {
        ed.set_text(id, new, size)
    }
}

/// During a resize drag: re-measures every selected text node at its (new) wrap width and
/// fits its height. Call after each `update_drag`.
pub fn fit_heights(ed: &mut Editor) {
    let fits: Vec<(NodeId, f64)> = ed
        .selection()
        .iter()
        .filter_map(|id| text_props(ed, *id).map(|(p, s)| (*id, measure_text(&p, s.width).height)))
        .collect();
    for (id, h) in fits {
        ed.fit_text_height(id, h);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use kurbo::{Affine, Vec2};
    use rf_editor::Handle;
    use rf_model::{Document, NewNode, NodeKind, TextAlign};

    fn editor() -> Editor {
        let mut doc = Document::new(1);
        let root = doc.root();
        let mut f = NewNode::new(NodeKind::Frame, "A", Size::new(800.0, 600.0));
        f.transform = Affine::IDENTITY;
        doc.insert(root, 0, f).unwrap();
        Editor::new(doc)
    }

    #[test]
    fn created_text_is_auto_width_and_edits_keep_fitting() {
        let mut ed = editor();
        let id = create(&mut ed, Point::new(10.0, 10.0), None).unwrap();
        assert_eq!(ed.text_editing(), Some(id));
        assert_eq!(ed.selection(), &[id]);
        let (p, s) = text_props(&ed, id).unwrap();
        assert_eq!((p.content.as_str(), p.font_size), (PLACEHOLDER, NEW_FONT_SIZE));
        assert!(is_auto_width(&p, s) && s.width > 0.0 && s.height > 0.0, "{s:?}");
        // Longer content: the auto-width box grows; a bigger font grows it again.
        assert!(apply(&mut ed, id, TextProps::new("Hello wide world", NEW_FONT_SIZE)));
        let w1 = text_props(&ed, id).unwrap().1.width;
        assert!(w1 > s.width);
        assert!(apply(&mut ed, id, TextProps::new("Hello wide world", 48.0)));
        let (p, s2) = text_props(&ed, id).unwrap();
        assert!(s2.width > w1 && s2.height > s.height && is_auto_width(&p, s2));
        ed.commit_text_edit();
        assert!(ed.undo());
        assert!(ed.doc().get(id).is_some(), "the session was one step after the creation");
        assert_eq!(text_props(&ed, id).unwrap().0.content, PLACEHOLDER);
    }

    #[test]
    fn dragged_width_is_kept_as_wrap_width() {
        let mut ed = editor();
        let id = create(&mut ed, Point::new(10.0, 10.0), Some(60.0)).unwrap();
        ed.commit_text_edit();
        assert_eq!(text_props(&ed, id).unwrap().1.width, 60.0);
        let one_line = text_props(&ed, id).unwrap().1.height;
        // Outside a session: one undo step, width kept, text wraps onto more lines.
        let mut p = TextProps::new("a long line of text that wraps", NEW_FONT_SIZE);
        p.align = TextAlign::Center;
        assert!(apply(&mut ed, id, p.clone()));
        let s = text_props(&ed, id).unwrap().1;
        assert_eq!(s.width, 60.0);
        assert!(s.height > one_line * 1.5, "{s:?}");
        assert!(!apply(&mut ed, id, p), "unchanged");
    }

    #[test]
    fn side_handle_resize_refits_the_height() {
        let mut ed = editor();
        let id = create(&mut ed, Point::new(10.0, 10.0), None).unwrap();
        ed.commit_text_edit();
        apply(&mut ed, id, TextProps::new("several words in one line", NEW_FONT_SIZE));
        let before = text_props(&ed, id).unwrap().1;
        ed.begin_resize(Handle::Right);
        ed.update_drag(Vec2::new(-before.width / 2.0, 0.0));
        fit_heights(&mut ed);
        ed.end_drag();
        let after = text_props(&ed, id).unwrap().1;
        assert!(after.height > before.height * 1.5, "{before:?} -> {after:?}");
        assert!(ed.undo());
        assert_eq!(text_props(&ed, id).unwrap().1, before, "resize and refit are one step");
    }
}
