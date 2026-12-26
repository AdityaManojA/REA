//! Copy, cut and paste of layers through the system clipboard. The payload is the JSON text
//! of `rf_io::clipboard_to_string`, so it also works between two running windows; an
//! in-process copy is kept for when the system clipboard is unavailable (and for tests,
//! which never touch the real one). Plain text that is not rf data becomes a text node;
//! an image on the clipboard becomes an image-filled rectangle; SVG markup is imported.

use kurbo::{Point, Rect, Vec2};
use rf_model::{TextProps, MAX_TEXT_CHARS};
use rf_render::measure_text;

use crate::input::{Input, Tool};
use crate::text;

/// Plain text with this many lines or more is not pasted as a text node.
pub const MAX_PASTE_LINES: usize = 25;

/// The system clipboard, as text.
pub trait SystemClipboard {
    fn get_text(&mut self) -> Option<String>;
    /// True when the text was placed.
    fn set_text(&mut self, text: &str) -> bool;
    /// The clipboard's image as straight-alpha RGBA8 (width, height, pixels), if it holds one.
    fn get_image(&mut self) -> Option<(u32, u32, Vec<u8>)> {
        None
    }
    /// True when the image was placed.
    fn set_image(&mut self, _width: u32, _height: u32, _rgba: &[u8]) -> bool {
        false
    }
}

/// The system clipboard (none in tests, nor in the browser, where copy and paste stay in the page).
#[cfg(not(any(test, target_arch = "wasm32")))]
struct Os(arboard::Clipboard);

#[cfg(not(any(test, target_arch = "wasm32")))]
impl SystemClipboard for Os {
    fn get_text(&mut self) -> Option<String> {
        self.0.get_text().ok()
    }

    fn set_text(&mut self, text: &str) -> bool {
        self.0.set_text(text).is_ok()
    }

    fn get_image(&mut self) -> Option<(u32, u32, Vec<u8>)> {
        let img = self.0.get_image().ok()?;
        let (w, h) = (u32::try_from(img.width).ok()?, u32::try_from(img.height).ok()?);
        // Untrusted: refuse sizes the document could not hold before copying the pixels.
        let max = rf_model::MAX_IMAGE_SIDE;
        (w > 0 && h > 0 && w <= max && h <= max && img.bytes.len() as u64 == u64::from(w) * u64::from(h) * 4)
            .then(|| (w, h, img.bytes.into_owned()))
    }

    fn set_image(&mut self, width: u32, height: u32, rgba: &[u8]) -> bool {
        let img = arboard::ImageData { width: width as usize, height: height as usize, bytes: rgba.into() };
        self.0.set_image(img).is_ok()
    }
}

pub struct Clipboard {
    system: Option<Box<dyn SystemClipboard>>,
    /// The last text we copied.
    local: Option<String>,
    /// The system clipboard refused the last copy: paste from `local`.
    local_newer: bool,
}

impl Clipboard {
    /// The system clipboard if there is one (never in tests), with the in-process fallback.
    pub fn new() -> Self {
        #[cfg(any(test, target_arch = "wasm32"))]
        let system = None;
        #[cfg(not(any(test, target_arch = "wasm32")))]
        let system = match arboard::Clipboard::new() {
            Ok(c) => Some(Box::new(Os(c)) as Box<dyn SystemClipboard>),
            Err(e) => {
                rlog!("rf: no system clipboard, copy/paste stays in this window: {e}");
                None
            }
        };
        Self { system, local: None, local_newer: false }
    }

    #[cfg(test)]
    pub fn with_system(system: Box<dyn SystemClipboard>) -> Self {
        Self { system: Some(system), local: None, local_newer: false }
    }

    pub fn set(&mut self, text: String) {
        let placed = self.system.as_mut().is_some_and(|s| s.set_text(&text));
        self.local_newer = !placed;
        self.local = Some(text);
    }

    pub fn get(&mut self) -> Option<String> {
        match &mut self.system {
            Some(s) if !self.local_newer => s.get_text(),
            _ => self.local.clone(),
        }
    }

    /// The system clipboard's image (never the in-process copy, which holds only text).
    pub fn get_image(&mut self) -> Option<(u32, u32, Vec<u8>)> {
        match &mut self.system {
            Some(s) if !self.local_newer => s.get_image(),
            _ => None,
        }
    }

    /// Places an image on the system clipboard; false when there is none or it refused.
    pub fn set_image(&mut self, width: u32, height: u32, rgba: &[u8]) -> bool {
        self.system.as_mut().is_some_and(|s| s.set_image(width, height, rgba))
    }
}

/// Where a paste goes (world space).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Place {
    /// The pointer, when it is over the canvas: pasted layers are centred on it.
    pub pointer: Option<Point>,
    /// The centre of the visible canvas: for pasted text when the pointer is elsewhere.
    pub centre: Point,
    /// The visible canvas: pasted images larger than 80% of it are scaled down.
    pub view: Rect,
}

/// Copies the selection to the clipboard (`cut`: then deletes it, one undo step). True when
/// something was copied.
pub fn copy(input: &mut Input, cb: &mut Clipboard, cut: bool) -> bool {
    input.end_text_edit();
    let Some(clip) = input.editor.copy_selection() else { return false };
    match rf_io::clipboard_to_string(&clip) {
        Ok(text) => cb.set(text),
        Err(e) => {
            input.notice = Some(format!("Could not copy: {e}"));
            return true;
        }
    }
    if cut {
        input.editor.delete_selection();
    }
    true
}

/// Pastes the clipboard: rf layers centred on the pointer when it is over the canvas, else
/// offset by (10,10) from where they were copied; `in_place` keeps their position. Invalid rf
/// data is refused with a notice; other text becomes a text node (see `paste_text`). True
/// when something visible changed.
pub fn paste(input: &mut Input, cb: &mut Clipboard, in_place: bool, place: Place) -> bool {
    input.end_text_edit();
    let at = place.pointer.unwrap_or(place.centre);
    let Some(text) = cb.get() else { return paste_image(input, cb, at, place.view) };
    match rf_io::clipboard_from_str(&text) {
        Ok(Some(clip)) => {
            let centre = clip
                .children(clip.first_page())
                .iter()
                .filter_map(|id| rf_scene::node_bounds(&clip, *id))
                .reduce(|a, b| a.union(b))
                .map(|b| b.center());
            let delta = match (in_place, place.pointer, centre) {
                (true, ..) => Vec2::ZERO,
                (false, Some(p), Some(c)) => p - c,
                _ => Vec2::new(10.0, 10.0),
            };
            !input.editor.paste(&clip, delta).is_empty()
        }
        Err(e) => {
            input.notice = Some(format!("Clipboard data not pasted: {e}"));
            true
        }
        Ok(None) => {
            if paste_image(input, cb, at, place.view) {
                return true;
            }
            match crate::import::paste_svg(input, &text, at) {
                Some(report) => {
                    input.notice = report.notice();
                    true
                }
                None => paste_text(input, &text, place),
            }
        }
    }
}

/// Pastes the clipboard's image, if it holds one; true when it did (or explained why not).
fn paste_image(input: &mut Input, cb: &mut Clipboard, at: Point, view: Rect) -> bool {
    let Some((w, h, rgba)) = cb.get_image() else { return false };
    let report = crate::import::paste_pixels(input, w, h, &rgba, at, view);
    input.notice = report.notice();
    true
}

/// The selected nodes without those inside another selected node.
fn top_selection(input: &Input) -> Vec<rf_model::NodeId> {
    let doc = input.editor.doc();
    let sel = input.editor.selection();
    let inside = |id: rf_model::NodeId| {
        let mut cur = doc.get(id).and_then(|n| n.parent);
        while let Some(p) = cur {
            if sel.contains(&p) {
                return true;
            }
            cur = doc.get(p).and_then(|n| n.parent);
        }
        false
    };
    sel.iter().copied().filter(|id| !inside(*id)).collect()
}

/// Copies the selection as SVG text (`svg`) or as a 2× PNG image. True when something was
/// copied or a notice explains why not.
pub fn copy_as(input: &mut Input, cb: &mut Clipboard, svg: bool, backend: rf_render::BackendChoice) -> bool {
    input.end_text_edit();
    let ids = top_selection(input);
    if ids.is_empty() {
        return false;
    }
    let doc = input.editor.doc();
    if svg {
        match rf_io::export_svg(doc, &ids, 1.0) {
            Ok(text) => cb.set(text),
            Err(e) => input.notice = Some(format!("Could not copy as SVG: {e}")),
        }
        return true;
    }
    match crate::export::render_nodes(doc, &ids, 2.0, backend) {
        Ok(img) if cb.set_image(img.width, img.height, &img.rgba) => {}
        Ok(_) => input.notice = Some("Could not copy as PNG: the clipboard refused the image".into()),
        Err(e) => input.notice = Some(format!("Could not copy as PNG: {e}")),
    }
    true
}

/// Plain text becomes a new text node (24 px, auto width) centred on the pointer (else the
/// canvas centre), when the Text tool is active or nothing is selected; otherwise it is
/// ignored. Text of `MAX_PASTE_LINES` lines or more, or over the text size limit, is skipped
/// with a notice.
fn paste_text(input: &mut Input, text: &str, place: Place) -> bool {
    if input.tool != Tool::Text && !input.editor.selection().is_empty() {
        return false;
    }
    let text = text.replace("\r\n", "\n");
    let text = text.trim_end_matches('\n');
    if text.trim().is_empty() {
        return false;
    }
    let (lines, chars) = (text.lines().count(), text.chars().count());
    if lines >= MAX_PASTE_LINES || chars > MAX_TEXT_CHARS {
        input.notice = Some(format!("Text not pasted: {lines} lines, {chars} characters (up to {} lines)", MAX_PASTE_LINES - 1));
        return true;
    }
    let props = TextProps::new(text, text::NEW_FONT_SIZE);
    let size = measure_text(&props, f64::INFINITY);
    let at = place.pointer.unwrap_or(place.centre) - Vec2::new(size.width, size.height) / 2.0;
    let added = input.editor.add_text(at, props, size).is_some();
    if added {
        input.tool = Tool::Select;
    }
    added
}

#[cfg(test)]
mod tests {
    use super::*;
    use kurbo::{Affine, Rect, Size};
    use rf_editor::Editor;
    use rf_model::{Color, Document, NewNode, NodeKind, NodeProps, Paint};
    use rf_scene::{node_bounds, Viewport};
    use std::cell::RefCell;
    use std::rc::Rc;

    /// A system clipboard shared by two "windows".
    #[derive(Clone, Default)]
    struct Shared(Rc<RefCell<Option<String>>>);

    impl SystemClipboard for Shared {
        fn get_text(&mut self) -> Option<String> {
            self.0.borrow().clone()
        }
        fn set_text(&mut self, text: &str) -> bool {
            *self.0.borrow_mut() = Some(text.to_string());
            true
        }
    }

    /// Present but refusing every copy (as when another program holds it open).
    struct Refusing;

    impl SystemClipboard for Refusing {
        fn get_text(&mut self) -> Option<String> {
            Some("stale".into())
        }
        fn set_text(&mut self, _: &str) -> bool {
            false
        }
    }

    /// An artboard (0,0 800x600) with a red square "Rectangle 1" at (100,100) 50x50.
    fn window() -> (Input, rf_model::NodeId) {
        let mut doc = Document::new(1);
        let root = doc.first_page();
        let mut f = NewNode::new(NodeKind::Frame, "Artboard", Size::new(800.0, 600.0));
        f.fills.push(Paint::Solid(Color { r: 1.0, g: 1.0, b: 1.0, a: 1.0 }));
        let f = doc.insert(root, 0, f).unwrap();
        let mut n = NewNode::new(NodeKind::RoundedRectangle, "Rectangle 1", Size::new(50.0, 50.0));
        n.transform = Affine::translate((100.0, 100.0));
        n.fills.push(Paint::Solid(Color { r: 1.0, g: 0.0, b: 0.0, a: 1.0 }));
        let a = doc.insert(f, 0, n).unwrap();
        (Input::new(Editor::new(doc), Viewport { pan: Vec2::ZERO, zoom: 1.0 }), a)
    }

    const NOWHERE: Place = Place { pointer: None, centre: Point::new(400.0, 300.0), view: Rect::new(0.0, 0.0, 800.0, 600.0) };

    fn bounds(i: &Input, id: rf_model::NodeId) -> Rect {
        node_bounds(i.editor.doc(), id).unwrap()
    }

    #[test]
    fn copy_in_one_window_pastes_in_another() {
        let shared = Shared::default();
        let (mut one, a) = window();
        let (mut two, _) = window();
        let (mut cb1, mut cb2) = (Clipboard::with_system(Box::new(shared.clone())), Clipboard::with_system(Box::new(shared.clone())));
        one.editor.select_ids(&[a], false);
        assert!(copy(&mut one, &mut cb1, false));
        assert!(shared.0.borrow().as_deref().unwrap().starts_with(r#"{"format":"rf-clipboard""#));
        let before = two.editor.doc().len();
        assert!(paste(&mut two, &mut cb2, false, NOWHERE));
        assert_eq!(two.editor.doc().len(), before + 1);
        let p = two.editor.selection()[0];
        assert_eq!(bounds(&two, p), Rect::new(110.0, 110.0, 160.0, 160.0), "offset (10,10) without a pointer");
        assert_eq!(two.editor.doc().get(p).unwrap().name, "Rectangle 2");
        // Centred on the pointer; in place.
        assert!(paste(&mut two, &mut cb2, false, Place { pointer: Some(Point::new(500.0, 400.0)), ..NOWHERE }));
        assert_eq!(bounds(&two, two.editor.selection()[0]), Rect::new(475.0, 375.0, 525.0, 425.0));
        assert!(paste(&mut two, &mut cb2, true, Place { pointer: Some(Point::new(500.0, 400.0)), ..NOWHERE }));
        assert_eq!(bounds(&two, two.editor.selection()[0]), Rect::new(100.0, 100.0, 150.0, 150.0));
        // Each paste is one undo step.
        let mut steps = 0;
        while two.editor.undo() {
            steps += 1;
        }
        assert_eq!(steps, 3);
        // Cut: gone from the first window, one step, still pasteable.
        assert!(copy(&mut one, &mut cb1, true));
        assert!(one.editor.doc().get(a).is_none());
        assert!(one.editor.undo() && !one.editor.can_undo());
    }

    #[test]
    fn without_a_working_system_clipboard_the_local_copy_is_used() {
        for mut cb in [Clipboard::new(), Clipboard::with_system(Box::new(Refusing))] {
            let (mut i, a) = window();
            i.editor.select_ids(&[a], false);
            assert!(copy(&mut i, &mut cb, false));
            let before = i.editor.doc().len();
            assert!(paste(&mut i, &mut cb, false, NOWHERE));
            assert_eq!(i.editor.doc().len(), before + 1);
        }
        let (mut i, _) = window();
        assert!(!paste(&mut i, &mut Clipboard::new(), false, NOWHERE), "empty clipboard");
    }

    #[test]
    fn invalid_rf_data_is_refused_with_a_notice_and_changes_nothing() {
        let shared = Shared::default();
        let (mut i, _) = window();
        let mut cb = Clipboard::with_system(Box::new(shared.clone()));
        for bad in [
            r#"{"format":"rf-clipboard","version":1,"nodes":[{"id":1}]}"#.to_string(),
            r#"{"format":"rf-clipboard","version":9,"nodes":[]}"#.to_string(),
            r#"{"format":"rf-clipboard","version":1,"nodes":[{"#.to_string(),
        ] {
            *shared.0.borrow_mut() = Some(bad.clone());
            let doc = i.editor.doc().clone();
            assert!(paste(&mut i, &mut cb, false, NOWHERE));
            assert_eq!(i.editor.doc(), &doc, "{bad}");
            assert!(i.notice.as_deref().is_some_and(|n| n.starts_with("Clipboard data not pasted")), "{:?}", i.notice);
            assert!(!i.editor.can_undo());
        }
    }

    #[test]
    fn plain_text_becomes_a_text_node_only_when_nothing_is_selected_or_with_the_text_tool() {
        let shared = Shared::default();
        let (mut i, a) = window();
        let mut cb = Clipboard::with_system(Box::new(shared.clone()));
        *shared.0.borrow_mut() = Some("Hello\r\nworld\n".into());
        let at = Place { pointer: Some(Point::new(300.0, 200.0)), ..NOWHERE };
        assert!(paste(&mut i, &mut cb, false, at));
        let t = i.editor.selection()[0];
        let n = i.editor.doc().get(t).unwrap();
        let NodeProps::Text(p) = &n.props else { panic!("not text") };
        assert_eq!(p.content, "Hello\nworld");
        assert!((bounds(&i, t).center() - Point::new(300.0, 200.0)).hypot() < 1e-6, "centred on the pointer");
        // With a selection and the Select tool: ignored silently.
        i.editor.select_ids(&[a], false);
        let doc = i.editor.doc().clone();
        assert!(!paste(&mut i, &mut cb, false, at));
        assert_eq!(i.editor.doc(), &doc);
        assert_eq!(i.notice, None);
        // The Text tool pastes even with a selection, then returns to Select.
        i.tool = Tool::Text;
        assert!(paste(&mut i, &mut cb, false, NOWHERE));
        assert_eq!(i.tool, Tool::Select);
        // 25 lines or more: skipped with a notice.
        i.editor.clear_selection();
        *shared.0.borrow_mut() = Some(vec!["line"; MAX_PASTE_LINES].join("\n"));
        let doc = i.editor.doc().clone();
        assert!(paste(&mut i, &mut cb, false, at));
        assert_eq!(i.editor.doc(), &doc);
        assert!(i.notice.as_deref().is_some_and(|n| n.starts_with("Text not pasted: 25 lines")), "{:?}", i.notice);
        *shared.0.borrow_mut() = Some(vec!["line"; MAX_PASTE_LINES - 1].join("\n"));
        assert!(paste(&mut i, &mut cb, false, at));
        assert_ne!(i.editor.doc(), &doc, "24 lines are fine");
    }
}
