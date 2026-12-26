//! Spell check in text layers: while a text is edited on the canvas its misspelt words get
//! a red wavy underline (`rf_render::TextEditMarks::misspelt`); a right-click on one offers
//! suggestions and "Add to dictionary".
//!
//! Dictionaries are Hunspell `.aff` + `.dic` pairs read by `spellbook` (pure Rust, MPL-2.0).
//! None is bundled: the free English ones (SCOWL-based) use a custom licence that is not on
//! the accepted list in `about.toml`. rf uses, in order: the dictionary chosen with "Choose
//! spelling dictionary…", any `.dic` in rf's own `dictionaries` folder (`%LOCALAPPDATA%\rf`
//! on Windows, the cache folder elsewhere), then the system's (Linux `/usr/share/hunspell`
//! and `/usr/share/myspell`, macOS `~/Library/Spelling`, Windows LibreOffice's), for the
//! language of `LANG` and then English. The choice and the added words live in
//! `spelling.txt` in rf's folder (first line: the dictionary; then one word per line).

use std::collections::HashSet;
use std::ops::Range;
use std::path::{Path, PathBuf};
use std::sync::Mutex;

use egui::{Area, Key, Order, Pos2};
use rf_model::NodeId;
use spellbook::Dictionary;

use crate::palette::PanelAction;
use crate::ui::Action;
use crate::App;

/// Dictionaries larger than this are refused (en_US is about 0.6 MB).
const MAX_DICT_BYTES: u64 = 64 * 1024 * 1024;
/// At most this many suggestions are offered.
const MAX_SUGGESTIONS: usize = 6;

/// The loaded dictionary and the session's state.
#[derive(Default)]
struct Speller {
    dict: Option<Dictionary>,
    /// Where `dict` came from.
    source: Option<PathBuf>,
    /// Dictionaries were looked for (once per run, or after a new choice).
    looked: bool,
    off: bool,
    /// The user's words (added to `dict` too, kept for a reload).
    added: HashSet<String>,
    /// Last checked content and its misspelt ranges (checked once per change, not per frame).
    cache: Option<(String, Vec<Range<usize>>)>,
}

static SPELL: Mutex<Option<Speller>> = Mutex::new(None);

fn with<R>(f: impl FnOnce(&mut Speller) -> R) -> R {
    let mut guard = SPELL.lock().unwrap_or_else(|e| e.into_inner());
    let sp = guard.get_or_insert_with(Speller::default);
    if !sp.looked {
        sp.looked = true;
        let saved = settings_path().map(|p| read_settings(&p)).unwrap_or_default();
        sp.added.extend(saved.1);
        let found = saved.0.into_iter().chain(candidates(&Env::from_system())).find_map(|p| load(&p).ok().map(|d| (p, d)));
        if let Some((path, mut dict)) = found {
            for w in &sp.added {
                let _ = dict.add(w);
            }
            rlog!("rf: spelling dictionary {}", path.display());
            sp.dict = Some(dict);
            sp.source = Some(path);
        }
    }
    f(sp)
}

/// Where dictionaries may be, for `candidates` (tests pass their own).
#[derive(Debug, Default, Clone)]
pub struct Env {
    pub windows: bool,
    pub macos: bool,
    /// `LANG`, e.g. "de_DE.UTF-8".
    pub lang: Option<String>,
    pub home: Option<PathBuf>,
    /// rf's per-user folder.
    pub rf_dir: Option<PathBuf>,
    /// `ProgramFiles` (Windows).
    pub program_files: Option<PathBuf>,
}

impl Env {
    fn from_system() -> Self {
        let var = |k: &str| std::env::var(k).ok().filter(|v| !v.is_empty());
        Env {
            windows: cfg!(windows),
            macos: cfg!(target_os = "macos"),
            lang: var("LANG"),
            home: var("HOME").map(PathBuf::from),
            rf_dir: crate::settings::rf_dir(),
            program_files: var("ProgramFiles").map(PathBuf::from),
        }
    }
}

fn settings_path() -> Option<PathBuf> {
    crate::settings::rf_dir().map(|d| d.join("spelling.txt"))
}

/// The `.dic` files to try, best first: rf's own folder (any file), then the system's for
/// the `LANG` language and English.
pub fn candidates(env: &Env) -> Vec<PathBuf> {
    let mut out = Vec::new();
    if let Some(dir) = env.rf_dir.as_ref().map(|d| d.join("dictionaries")) {
        let mut own: Vec<PathBuf> = std::fs::read_dir(&dir).into_iter().flatten().flatten().map(|e| e.path()).filter(|p| p.extension().is_some_and(|e| e == "dic")).collect();
        own.sort();
        out.extend(own);
    }
    let mut langs: Vec<String> = env.lang.as_deref().and_then(|l| l.split(['.', '@']).next()).filter(|l| l.len() >= 2 && *l != "C" && *l != "POSIX").map(str::to_owned).into_iter().collect();
    langs.extend(["en_US", "en_GB"].map(String::from));
    langs.dedup();
    let mut dirs: Vec<PathBuf> = Vec::new();
    if env.windows {
        if let Some(pf) = &env.program_files {
            dirs.push(pf.join("LibreOffice").join("share").join("extensions").join("dict-en"));
        }
    } else if env.macos {
        if let Some(h) = &env.home {
            dirs.push(h.join("Library").join("Spelling"));
        }
        dirs.push(PathBuf::from("/Library/Spelling"));
    } else {
        dirs.extend(["/usr/share/hunspell", "/usr/share/myspell", "/usr/share/myspell/dicts"].map(PathBuf::from));
    }
    for lang in &langs {
        for d in &dirs {
            out.push(d.join(format!("{lang}.dic")));
        }
    }
    out
}

/// Reads the dictionary `dic` and the `.aff` beside it.
pub fn load(dic: &Path) -> Result<Dictionary, String> {
    let read = |p: &Path| -> Result<String, String> {
        let len = std::fs::metadata(p).map_err(|e| format!("{}: {e}", p.display()))?.len();
        if len > MAX_DICT_BYTES {
            return Err(format!("{} is larger than {} MB", p.display(), MAX_DICT_BYTES / (1024 * 1024)));
        }
        let bytes = std::fs::read(p).map_err(|e| format!("{}: {e}", p.display()))?;
        // Most dictionaries are UTF-8; older ones are Latin-1, which maps byte to char.
        Ok(String::from_utf8(bytes).unwrap_or_else(|e| e.into_bytes().iter().map(|b| char::from(*b)).collect()))
    };
    let aff = read(&dic.with_extension("aff"))?;
    let words = read(dic)?;
    Dictionary::new(&aff, &words).map_err(|e| format!("{}: {e}", dic.display()))
}

/// The saved choice (first line, when it names a `.dic`) and the user's words.
fn read_settings(path: &Path) -> (Option<PathBuf>, Vec<String>) {
    let text = std::fs::read_to_string(path).unwrap_or_default();
    let mut lines = text.lines();
    let first = lines.next().map(str::trim).filter(|l| l.ends_with(".dic")).map(PathBuf::from);
    (first, lines.map(str::trim).filter(|w| !w.is_empty()).map(str::to_owned).collect())
}

fn write_settings(sp: &Speller) {
    let Some(path) = settings_path() else { return };
    let mut text = sp.source.as_ref().map(|p| p.display().to_string()).unwrap_or_default();
    let mut words: Vec<&String> = sp.added.iter().collect();
    words.sort();
    for w in words {
        text.push('\n');
        text.push_str(w);
    }
    if let Some(dir) = path.parent() {
        let _ = std::fs::create_dir_all(dir);
    }
    if let Err(e) = std::fs::write(&path, text) {
        rlog!("rf: could not save {}: {e}", path.display());
    }
}

/// The words of `text` worth checking: runs of letters (with apostrophes inside, as in
/// "don't"); tokens holding digits or underscores, and single letters, are skipped.
pub fn words(text: &str) -> Vec<Range<usize>> {
    let mut out = Vec::new();
    let mut start: Option<usize> = None;
    let is_part = |c: char| c.is_alphanumeric() || c == '_' || c == '\'' || c == '\u{2019}';
    let push = |s: usize, e: usize, out: &mut Vec<Range<usize>>| {
        let tok = &text[s..e];
        let trimmed = tok.trim_start_matches(['\'', '\u{2019}']);
        let s = s + (tok.len() - trimmed.len());
        let trimmed = trimmed.trim_end_matches(['\'', '\u{2019}']);
        let e = s + trimmed.len();
        if trimmed.chars().count() > 1 && trimmed.chars().all(|c| c.is_alphabetic() || c == '\'' || c == '\u{2019}') {
            out.push(s..e);
        }
    };
    for (i, c) in text.char_indices() {
        match (is_part(c), start) {
            (true, None) => start = Some(i),
            (false, Some(s)) => {
                push(s, i, &mut out);
                start = None;
            }
            _ => {}
        }
    }
    if let Some(s) = start {
        push(s, text.len(), &mut out);
    }
    out
}

/// Misspelt words of `text` with `dict` (curly apostrophes checked as straight ones).
pub fn check(dict: &Dictionary, text: &str) -> Vec<Range<usize>> {
    words(text).into_iter().filter(|r| !dict.check(&text[r.clone()].replace('\u{2019}', "'"))).collect()
}

/// Misspelt words of `text` with the loaded dictionary; none when spell check is off or no
/// dictionary was found.
pub fn misspelt(text: &str) -> Vec<Range<usize>> {
    with(|sp| {
        let Some(dict) = sp.dict.as_ref().filter(|_| !sp.off) else { return Vec::new() };
        if let Some((t, r)) = &sp.cache {
            if t == text {
                return r.clone();
            }
        }
        let r = check(dict, text);
        sp.cache = Some((text.to_owned(), r.clone()));
        r
    })
}

/// Suggestions for `word`, best first.
fn suggest(word: &str) -> Vec<String> {
    with(|sp| {
        let mut out = Vec::new();
        if let Some(d) = &sp.dict {
            d.suggest(&word.replace('\u{2019}', "'"), &mut out);
        }
        out.truncate(MAX_SUGGESTIONS);
        out
    })
}

/// A line for the status bar about the state of spell check.
fn status() -> String {
    with(|sp| match (&sp.source, sp.off) {
        (_, true) => "Spell check is off".into(),
        (Some(p), false) => format!("Spell check is on ({})", p.file_name().map_or_else(String::new, |n| n.to_string_lossy().into_owned())),
        (None, false) => "Spell check: no dictionary found. Choose one with Choose spelling dictionary (a Hunspell .dic file with its .aff)".into(),
    })
}

/// The suggestions menu, kept in egui's memory while it is open.
#[derive(Debug, Clone)]
struct Menu {
    at: Pos2,
    node: NodeId,
    range: Range<usize>,
    word: String,
    suggestions: Vec<String>,
}

fn menu_id() -> egui::Id {
    egui::Id::unique("rf-spell-menu")
}

/// Draws the suggestions menu when it is open. A choice goes to `out` and closes it; so
/// do Esc and a press elsewhere.
pub fn show(ctx: &egui::Context, out: &mut Vec<Action>) {
    let Some(m) = ctx.data(|d| d.get_temp::<Menu>(menu_id())) else { return };
    let mut close = ctx.input(|i| i.key_pressed(Key::Escape));
    let area = Area::new(menu_id()).order(Order::Foreground).fixed_pos(m.at).show(ctx, |ui| {
        egui::Frame::popup(ui.style()).show(ui, |ui| {
            ui.set_min_width(140.0);
            if m.suggestions.is_empty() {
                ui.label(egui::RichText::new("No suggestions").weak());
            }
            for s in &m.suggestions {
                let r = ui.button(s);
                crate::ui::record_rect(ui, &format!("spell {s}"), r.rect);
                if r.clicked() {
                    out.push(Action::Panel(PanelAction::SpellFix { node: m.node, range: m.range.clone(), text: s.clone() }));
                    close = true;
                }
            }
            ui.separator();
            let r = ui.button("Add to dictionary");
            crate::ui::record_rect(ui, "spell add", r.rect);
            if r.clicked() {
                out.push(Action::Panel(PanelAction::SpellLearn(m.word.clone())));
                close = true;
            }
        });
    });
    let pressed_outside = ctx.input(|i| i.pointer.any_pressed() && i.pointer.interact_pos().is_some_and(|p| !area.response.rect.contains(p)));
    if close || pressed_outside {
        ctx.data_mut(|d| d.remove::<Menu>(menu_id()));
    }
}

impl App {
    /// A right-click on the canvas: on a misspelt word of the text being edited, opens the
    /// suggestions menu there. True when it opened.
    pub(crate) fn spell_menu(&mut self, screen: kurbo::Point) -> bool {
        let ed = &self.input.editor;
        let Some(node) = ed.canvas_text_node() else { return false };
        let world = self.input.view.screen_to_world(screen);
        let hit = rf_render::with_node_layout(ed.doc(), node, |layout, p, to_world| (layout.hit(to_world.inverse() * world).0, p.content.clone()));
        let Some((at, content)) = hit else { return false };
        let Some(range) = misspelt(&content).into_iter().find(|r| r.start <= at && at <= r.end) else { return false };
        let word = content[range.clone()].to_owned();
        let menu = Menu { at: Pos2::new(screen.x as f32, screen.y as f32), node, range, suggestions: suggest(&word), word };
        let Some(gui) = &self.gui else { return false };
        gui.ctx().data_mut(|d| d.insert_temp(menu_id(), menu));
        true
    }

    /// Runs a spell check command; true when something visible changed.
    pub(crate) fn spell(&mut self, a: PanelAction) -> bool {
        match a {
            PanelAction::SpellFix { node, range, text } => {
                let ed = &mut self.input.editor;
                if ed.canvas_text_node() != Some(node) {
                    return false;
                }
                ed.set_text_selection(rf_editor::TextSel { anchor: range.start, focus: range.end, upstream: false });
                ed.text_insert(&text, &crate::text::fit)
            }
            PanelAction::SpellLearn(word) => {
                with(|sp| {
                    if let Some(d) = &mut sp.dict {
                        let _ = d.add(&word);
                    }
                    sp.added.insert(word);
                    sp.cache = None;
                    write_settings(sp);
                });
                true
            }
            PanelAction::SpellToggle => {
                with(|sp| {
                    sp.off = !sp.off;
                    sp.cache = None;
                });
                self.input.notice = Some(status());
                true
            }
            PanelAction::SpellDictionary => self.choose_dictionary(),
            _ => false,
        }
    }

    /// Asks for a dictionary file and uses it (in the browser it arrives later, `web.rs`).
    fn choose_dictionary(&mut self) -> bool {
        #[cfg(target_arch = "wasm32")]
        {
            crate::web::pick(crate::web::Pick::Dictionary);
            false
        }
        #[cfg(not(target_arch = "wasm32"))]
        {
            let w = self.dialog_parent();
            let mut d = rfd::FileDialog::new().set_title("Choose spelling dictionary").add_filter("Hunspell dictionary (.dic with its .aff beside it)", &["dic"]);
            if let Some(w) = w.as_deref() {
                d = d.set_parent(w);
            }
            let Some(path) = d.pick_file() else { return false };
            let dict = load(&path);
            self.use_dictionary(dict, Some(path))
        }
    }

    /// Checks spelling with `dict` (read from `source`) and the user's words from now on.
    pub(crate) fn use_dictionary(&mut self, dict: Result<Dictionary, String>, source: Option<PathBuf>) -> bool {
        match dict {
            Ok(mut dict) => with(|sp| {
                for w in &sp.added {
                    let _ = dict.add(w);
                }
                sp.dict = Some(dict);
                sp.source = source;
                sp.off = false;
                sp.cache = None;
                write_settings(sp);
            }),
            Err(e) => {
                self.error_dialog(format!("Could not read the dictionary:\n\n{e}"));
                return false;
            }
        }
        self.input.notice = Some(status());
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const AFF: &str = "SET UTF-8\nTRY esianrtolcdugmphbyfvkwzESIANRTOLCDUGMPHBYFVKWZ'\n\nSFX S Y 1\nSFX S 0 s .\n";
    const DIC: &str = "5\nhello/S\nworld/S\ndon't\ncolour/S\nrf\n";

    fn dict() -> Dictionary {
        Dictionary::new(AFF, DIC).unwrap()
    }

    #[test]
    fn words_skip_numbers_single_letters_and_trim_quotes() {
        let t = "Hello, 'world' a 3rd x_y don’t v2 colours.";
        let w: Vec<&str> = words(t).into_iter().map(|r| &t[r]).collect();
        assert_eq!(w, ["Hello", "world", "don’t", "colours"]);
    }

    #[test]
    fn misspelt_words_are_found_with_a_hunspell_dictionary() {
        let d = dict();
        let t = "Hello wrld, don’t colours helo";
        let bad: Vec<&str> = check(&d, t).into_iter().map(|r| &t[r]).collect();
        assert_eq!(bad, ["wrld", "helo"]);
        let mut s = Vec::new();
        d.suggest("helo", &mut s);
        assert!(s.iter().any(|x| x == "hello"), "{s:?}");
    }

    #[test]
    fn dictionaries_load_from_files_and_candidates_follow_the_platform() {
        let dir = std::env::temp_dir().join(format!("rf-spell-{}", std::process::id()));
        std::fs::create_dir_all(dir.join("dictionaries")).unwrap();
        std::fs::write(dir.join("dictionaries").join("xx_XX.aff"), AFF).unwrap();
        std::fs::write(dir.join("dictionaries").join("xx_XX.dic"), DIC).unwrap();
        let d = load(&dir.join("dictionaries").join("xx_XX.dic")).unwrap();
        assert!(d.check("worlds") && !d.check("wrld"));
        assert!(load(&dir.join("missing.dic")).is_err());
        let env = Env { lang: Some("de_DE.UTF-8".into()), rf_dir: Some(dir.clone()), ..Env::default() };
        let c = candidates(&env);
        assert_eq!(c[0], dir.join("dictionaries").join("xx_XX.dic"), "rf's own folder first");
        assert_eq!(c[1], PathBuf::from("/usr/share/hunspell/de_DE.dic"), "then LANG's language");
        assert!(c.contains(&PathBuf::from("/usr/share/hunspell/en_US.dic")));
        let win = Env { windows: true, program_files: Some(PathBuf::from("C:/PF")), ..Env::default() };
        assert_eq!(candidates(&win)[0], PathBuf::from("C:/PF/LibreOffice/share/extensions/dict-en/en_US.dic"));
        std::fs::write(dir.join("spelling.txt"), "/x/en_US.dic\nrf\n\nfoo\n").unwrap();
        assert_eq!(read_settings(&dir.join("spelling.txt")), (Some(PathBuf::from("/x/en_US.dic")), vec!["rf".to_string(), "foo".to_string()]));
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn a_suggestion_replaces_the_word_and_editing_goes_on() {
        let mut app = App::new(rf_render::BackendChoice::Auto);
        let t = crate::text::create_with(&mut app.input.editor, kurbo::Point::new(-900.0, -900.0), "Helo wrld");
        assert!(app.input.editor.begin_canvas_text(t, rf_editor::TextSel::caret(0)));
        assert!(app.apply(Action::Panel(PanelAction::SpellFix { node: t, range: 5..9, text: "world".into() })));
        assert_eq!(app.input.editor.canvas_text_node(), Some(t), "still editing");
        assert_eq!(crate::text::text_props(&app.input.editor, t).unwrap().0.content, "Helo world");
        assert_eq!(app.input.editor.text_selection().map(|s| s.focus), Some(10));
        // A stale range (another node) changes nothing.
        let other = NodeId { session: 99, seq: 99 };
        assert!(!app.apply(Action::Panel(PanelAction::SpellFix { node: other, range: 0..4, text: "Hello".into() })));
    }

    #[test]
    fn the_menu_offers_suggestions_and_closes_on_a_choice() {
        let ctx = egui::Context::default();
        let node = NodeId { session: 1, seq: 5 };
        let m = Menu { at: Pos2::new(100.0, 100.0), node, range: 6..10, word: "wrld".into(), suggestions: vec!["world".into()] };
        ctx.data_mut(|d| d.insert_temp(menu_id(), m));
        let run = |events: Vec<egui::Event>| {
            let mut out = Vec::new();
            let raw = egui::RawInput { screen_rect: Some(egui::Rect::from_min_size(Pos2::ZERO, egui::vec2(800.0, 600.0))), events, ..Default::default() };
            let mut full = ctx.run_ui(raw, |ui| show(ui.ctx(), &mut out));
            full.textures_delta.clear();
            out
        };
        run(vec![]);
        let r = ctx.data(|d| d.get_temp::<egui::Rect>(egui::Id::unique(("rf-test-rect", "spell world")))).unwrap();
        let p = r.center();
        let press = |pressed| egui::Event::PointerButton { pos: p, button: egui::PointerButton::Primary, pressed, modifiers: egui::Modifiers::NONE };
        run(vec![egui::Event::PointerMoved(p)]);
        let out = run(vec![press(true), press(false)]);
        assert_eq!(out, [Action::Panel(PanelAction::SpellFix { node, range: 6..10, text: "world".into() })]);
        assert!(ctx.data(|d| d.get_temp::<Menu>(menu_id())).is_none());
    }
}
