//! The browser build (WebAssembly on WebGPU; the page is `web/index.html`): start-up on the
//! page's canvas, messages in the page and files through the browser. Open, Import, Place
//! image, Import tokens and the spelling dictionary read files the user picks (the picker is
//! asynchronous: the files arrive as a `UserEvent::Web`); Save, Export and every other "save
//! to" download a file. Commands that need the desktop say so (`files::desktop_only`).
//!
//! The browser cannot wait for anything: the renderer is opened asynchronously, and PNG/JPG
//! exports render on the window's GPU device and download when the pixels come back.

use std::cell::RefCell;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use rf_model::NodeId;
use rf_render::{RenderError, Renderer};
use wasm_bindgen::{closure::Closure, JsCast, JsValue};
use winit::event_loop::{ActiveEventLoop, EventLoop, EventLoopProxy};
use winit::platform::web::{EventLoopExtWebSys, WindowAttributesExtWebSys};
use winit::window::{Window, WindowAttributes};

use crate::files::{self, IoCmd};
use crate::import::Source;
use crate::mcp_server::UserEvent;
use crate::{export, App};

/// Shown when the page gets no WebGPU device (vello draws with compute shaders, which WebGL lacks).
const NO_WEBGPU: &str = "rf needs WebGPU, which this browser does not offer or has turned off. \
Use a recent Chrome, Edge or Safari, or Firefox with WebGPU on, with hardware acceleration enabled.";

/// Larger picked files are refused before they are read (the largest import rf-io accepts).
const MAX_PICK_BYTES: f64 = rf_io::MAX_FIGMA_JSON_BYTES as f64;

/// A browser task's result, waiting for the event loop (`App::web_done`).
pub enum Done {
    /// The WebGPU renderer for the window, or why there is none.
    Renderer(Result<Box<Renderer>, RenderError>),
    /// Files the user picked: (name, contents).
    Picked(Pick, Vec<(String, Vec<u8>)>),
    /// A line for the status bar (an export finished or failed).
    Notice(String),
    /// The eyedropper's pixel (`None`: it could not be read).
    Pixel(Option<[u8; 4]>),
}

/// What picked files are for.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Pick {
    Open,
    Place,
    Import,
    Tokens,
    Dictionary,
}

thread_local! {
    static INBOX: RefCell<Vec<Done>> = const { RefCell::new(Vec::new()) };
    static PROXY: RefCell<Option<EventLoopProxy<UserEvent>>> = const { RefCell::new(None) };
}

/// Hands `d` to the event loop.
pub fn post(d: Done) {
    INBOX.with_borrow_mut(|i| i.push(d));
    PROXY.with_borrow(|p| {
        if let Some(p) = p {
            let _ = p.send_event(UserEvent::Web);
        }
    });
}

/// The entry point in the browser: runs the app on the page's `<canvas id="rf-canvas">`.
pub fn start() {
    crate::logging::init();
    crate::logging::install_panic_hook();
    rlog!("rf: starting {} in the browser", env!("CARGO_PKG_VERSION"));
    let event_loop = match EventLoop::<UserEvent>::with_user_event().build() {
        Ok(l) => l,
        Err(e) => {
            let msg = format!("rf could not start: {e}");
            crate::logging::fatal(&msg);
            return show_message(&msg);
        }
    };
    let proxy = event_loop.create_proxy();
    PROXY.with_borrow_mut(|p| *p = Some(proxy.clone()));
    let mut app = App::new(rf_render::BackendChoice::Auto);
    app.chat = crate::assistant_panel::Chat::new(App::chat_wake(Some(&proxy)));
    app.proxy = Some(proxy);
    // Both find nothing in the browser (no per-user folder): kept as on the desktop.
    if let Some(path) = crate::settings::default_path() {
        app.settings = crate::settings::Settings::load(path);
    }
    event_loop.spawn_app(app);
}

fn document() -> Option<web_sys::Document> {
    web_sys::window()?.document()
}

/// The window: the page's canvas (or a new one at the end of the page).
pub fn window_attributes() -> WindowAttributes {
    let canvas = document().and_then(|d| d.get_element_by_id("rf-canvas")).and_then(|e| e.dyn_into::<web_sys::HtmlCanvasElement>().ok());
    let append = canvas.is_none();
    Window::default_attributes().with_title("rf").with_canvas(canvas).with_append(append)
}

/// Opens WebGPU for `window`; the result arrives as `Done::Renderer`.
pub fn open_renderer(window: Arc<Window>) {
    let size = window.inner_size();
    wasm_bindgen_futures::spawn_local(async move {
        post(Done::Renderer(Renderer::new_web(window, size.width, size.height).await.map(Box::new)));
    });
}

/// Shows `text` in the page's message box over the canvas (no WebGPU, or rf stopped).
pub fn show_message(text: &str) {
    message_box(Some(text));
}

/// Shows `text` in the message box, or hides it (`None`: rf is running).
fn message_box(text: Option<&str>) {
    let Some(el) = document().and_then(|d| d.get_element_by_id("rf-message")) else { return };
    if let Some(t) = text {
        el.set_text_content(Some(t));
    }
    let _ = el.unchecked_ref::<web_sys::HtmlElement>().style().set_property("display", if text.is_some() { "block" } else { "none" });
}

/// The tab's title.
pub fn set_title(title: &str) {
    if let Some(d) = document() {
        d.set_title(title);
    }
}

/// Logs to the browser's console.
pub fn console(text: &str) {
    web_sys::console::log_1(&JsValue::from_str(text));
}

/// Opens `url` in a new tab (already checked by `files::openable_url`).
pub fn open_url(url: &str) -> bool {
    web_sys::window().is_some_and(|w| w.open_with_url_and_target_and_features(url, "_blank", "noopener,noreferrer").is_ok())
}

/// Downloads `bytes` as a file called `name`.
pub fn download(name: &str, bytes: &[u8]) -> std::io::Result<()> {
    let url = blob_url(bytes, "application/octet-stream")?;
    let a = document()
        .and_then(|d| d.create_element("a").ok())
        .and_then(|e| e.dyn_into::<web_sys::HtmlAnchorElement>().ok())
        .ok_or_else(|| std::io::Error::other("the page has no document"))?;
    a.set_href(&url);
    a.set_download(name);
    a.click();
    revoke_later(url);
    Ok(())
}

/// Opens `bytes` (a PDF) in a new tab, where the browser's viewer prints it.
fn open_pdf(bytes: &[u8]) -> std::io::Result<()> {
    let url = blob_url(bytes, "application/pdf")?;
    let w = web_sys::window().ok_or_else(|| std::io::Error::other("no window"))?;
    w.open_with_url_and_target(&url, "_blank").map_err(js_error)?;
    revoke_later(url);
    Ok(())
}

fn js_error(e: JsValue) -> std::io::Error {
    std::io::Error::other(e.as_string().unwrap_or_else(|| format!("{e:?}")))
}

fn blob_url(bytes: &[u8], mime: &str) -> std::io::Result<String> {
    let parts = js_sys::Array::of1(&js_sys::Uint8Array::from(bytes));
    let props = web_sys::BlobPropertyBag::new();
    props.set_type(mime);
    let blob = web_sys::Blob::new_with_u8_array_sequence_and_options(&parts, &props).map_err(js_error)?;
    web_sys::Url::create_object_url_with_blob(&blob).map_err(js_error)
}

/// Frees a blob URL once the browser has surely taken what it points to.
fn revoke_later(url: String) {
    let Some(w) = web_sys::window() else { return };
    let revoke = Closure::once_into_js(move || {
        let _ = web_sys::Url::revoke_object_url(&url);
    });
    let _ = w.set_timeout_with_callback_and_timeout_and_arguments_0(revoke.unchecked_ref(), 60_000);
}

/// The browser's "Save as": a file name for a download (`ext` added when it has none);
/// `None` when cancelled.
pub fn ask_name(title: &str, name: &str, ext: &str) -> Option<PathBuf> {
    let answer = web_sys::window()?.prompt_with_message_and_default(&format!("{title}: file name"), name).ok()??;
    let answer = answer.trim();
    if answer.is_empty() {
        return None;
    }
    let mut path = PathBuf::from(answer.replace(['/', '\\'], "-"));
    if path.extension().is_none() {
        path.set_extension(ext);
    }
    Some(path)
}

/// Asks for files to read; they arrive as `Done::Picked`.
pub fn pick(what: Pick) {
    let (title, filter, exts, many): (&str, &str, Vec<&str>, bool) = match what {
        Pick::Open => ("Open", "rf document", vec![rf_io::FILE_EXTENSION], false),
        Pick::Place => ("Place image", "Images (GIF: first frame)", rf_io::IMAGE_EXTENSIONS.to_vec(), true),
        Pick::Import => {
            let mut exts = vec!["svg", "json"];
            exts.extend(rf_io::IMAGE_EXTENSIONS);
            exts.extend(rf_io::HTML_EXTENSIONS);
            exts.extend(rf_io::FOREIGN_EXTENSIONS);
            ("Import", "SVG, image, web page, Figma JSON, design or drawing", exts, true)
        }
        Pick::Tokens => ("Import tokens", "JSON", vec!["json"], false),
        Pick::Dictionary => ("Choose spelling dictionary", "Hunspell dictionary (pick its .dic and .aff)", vec!["dic", "aff"], true),
    };
    let dialog = rfd::AsyncFileDialog::new().set_title(title).add_filter(filter, &exts);
    wasm_bindgen_futures::spawn_local(async move {
        let handles = if many { dialog.pick_files().await.unwrap_or_default() } else { dialog.pick_file().await.into_iter().collect() };
        let mut files = Vec::new();
        for h in handles {
            if h.inner().size() > MAX_PICK_BYTES {
                post(Done::Notice(format!("{} is too large to open", h.file_name())));
                continue;
            }
            files.push((h.file_name(), h.read().await));
        }
        if !files.is_empty() {
            post(Done::Picked(what, files));
        }
    });
}

impl App {
    /// Runs what browser tasks finished; true when something visible changed.
    pub(crate) fn web_done(&mut self, event_loop: &ActiveEventLoop) -> bool {
        let done = INBOX.with_borrow_mut(std::mem::take);
        let mut changed = false;
        for d in done {
            changed |= match d {
                Done::Renderer(Ok(mut r)) => {
                    if let Some(w) = self.window.clone() {
                        // The canvas may have been resized while the renderer was opening.
                        let size = w.inner_size();
                        r.resize(size.width, size.height);
                        w.focus_window();
                        self.attach(event_loop, w, Ok(*r));
                        message_box(None);
                    }
                    true
                }
                Done::Renderer(Err(e)) => {
                    rlog!("rf: no WebGPU: {e}");
                    show_message(&format!("{NO_WEBGPU}\n\n({e})"));
                    false
                }
                Done::Picked(what, files) => self.web_picked(what, files),
                Done::Notice(text) => {
                    self.input.notice = Some(text);
                    true
                }
                Done::Pixel(px) => {
                    let Some(ctx) = self.gui.as_ref().map(|g| g.ctx().clone()) else { continue };
                    Self::eyedropper_picked(&ctx, px);
                    true
                }
            };
        }
        self.after_dialogs();
        changed
    }

    fn web_picked(&mut self, what: Pick, files: Vec<(String, Vec<u8>)>) -> bool {
        self.props.end(&mut self.input.editor);
        self.input.end_text_edit();
        match what {
            Pick::Open => {
                let Some((name, bytes)) = files.into_iter().next() else { return false };
                let doc = String::from_utf8(bytes).map_err(|e| e.to_string()).and_then(|t| rf_io::document_from_str(&t).map_err(|e| e.to_string()));
                match doc {
                    Ok(doc) => self.install(doc, Some(PathBuf::from(name))),
                    Err(e) => self.error_dialog(format!("Could not open {name}:\n\n{e}")),
                }
                true
            }
            Pick::Place | Pick::Import => {
                let centre = self.input.view.screen_to_world(self.canvas.center());
                self.import(files.into_iter().map(|(name, bytes)| Source::Picked(name, bytes)).collect(), centre)
            }
            Pick::Tokens => {
                let Some((name, bytes)) = files.into_iter().next() else { return false };
                self.import_tokens_from(Path::new(&name), String::from_utf8(bytes).map_err(|e| e.to_string()))
            }
            Pick::Dictionary => {
                let text = |ext: &str| {
                    files.iter().find(|(n, _)| n.to_ascii_lowercase().ends_with(ext)).map(|(n, b)| (n.clone(), String::from_utf8_lossy(b).into_owned()))
                };
                let (Some((name, dic)), Some((_, aff))) = (text(".dic"), text(".aff")) else {
                    self.error_dialog("Pick both files of the dictionary: its .dic and its .aff.".into());
                    return false;
                };
                let dict = spellbook::Dictionary::new(&aff, &dic).map_err(|e| format!("{name}: {e}"));
                self.use_dictionary(dict, Some(PathBuf::from(name)))
            }
        }
    }

    /// File > Export PNG: the current page at 2×, downloaded once the GPU has drawn it.
    pub(crate) fn export_png(&mut self) {
        let page = self.input.editor.current_page();
        let scene = export::export_scene(self.input.editor.doc(), page, export::SCALE);
        let (scene, width, height, scale) = match scene {
            Ok(s) => s,
            Err(e) => return files::show_info(self.dialog_parent().as_deref(), &e.to_string()),
        };
        let name = files::default_file_name(self.path.as_deref(), "png");
        let w = self.dialog_parent();
        let Some(path) = files::pick_png(w.as_deref(), &name) else { return };
        let Some(r) = self.renderer.as_mut() else { return };
        let name = files::display_name(Some(&path));
        r.render_offscreen_then(&scene, width, height, export::CLEAR, move |rgba| {
            let saved = rgba.map_err(|e| e.to_string()).and_then(|rgba| {
                let img = export::Export { width, height, scale, rgba };
                let png = rf_io::encode_png(width, height, &img.rgba).map_err(|e| e.to_string())?;
                download(&name, &png).map(|()| img.describe()).map_err(|e| e.to_string())
            });
            post(Done::Notice(match saved {
                Ok(size) => format!("Exported {size} as {name}"),
                Err(e) => format!("Could not export {name}: {e}"),
            }));
        });
    }

    /// Export settings of `ids`, each file downloaded (PNG and JPG once the GPU has drawn them).
    pub(crate) fn export_to_folder(&mut self, ids: &[NodeId]) {
        let Some(r) = self.renderer.as_mut() else { return };
        let doc = self.input.editor.doc();
        let mut notes = Vec::new();
        for (id, setting, name) in export::planned_files(doc, ids) {
            if !matches!(setting.format, rf_model::ExportFormat::Png | rf_model::ExportFormat::Jpg) {
                let saved = export::encode_node(doc, id, &setting, self.backend).and_then(|(bytes, warnings)| download(&name, &bytes).map(|()| warnings).map_err(|e| e.to_string()));
                match saved {
                    Ok(w) => notes.extend(w.into_iter().map(|w| format!("{name}: {w}"))),
                    Err(e) => notes.push(format!("{name}: {e}")),
                }
                continue;
            }
            let scene = export::isolate(doc, &[id]).ok_or(export::ExportError::Nothing).and_then(|clip| export::export_scene(&clip, clip.first_page(), setting.scale));
            let (scene, width, height, _) = match scene {
                Ok(s) => s,
                Err(e) => {
                    notes.push(format!("{name}: {e}"));
                    continue;
                }
            };
            let jpg = setting.format == rf_model::ExportFormat::Jpg;
            r.render_offscreen_then(&scene, width, height, export::CLEAR, move |rgba| {
                let saved = rgba.map_err(|e| e.to_string()).and_then(|px| {
                    let bytes = if jpg { rf_io::encode_jpeg(width, height, &px, 90) } else { rf_io::encode_png(width, height, &px) };
                    bytes.map_err(|e| e.to_string())
                });
                if let Err(e) = saved.and_then(|b| download(&name, &b).map_err(|e| e.to_string())) {
                    post(Done::Notice(format!("Could not export {name}: {e}")));
                }
            });
        }
        self.input.notice = Some(if notes.is_empty() { "Exported: see your downloads".into() } else { format!("Exported; {}", notes.join("; ")) });
    }

    /// File > Print: the PDF opens in a new tab, to print from the browser's viewer.
    pub(crate) fn print(&mut self) -> bool {
        let ed = &self.input.editor;
        let pdf = if ed.selection().is_empty() { rf_io::export_pdf_page(ed.doc(), ed.current_page()) } else { rf_io::export_pdf(ed.doc(), ed.selection()) };
        match pdf.map_err(|e| e.to_string()).and_then(|p| open_pdf(&p.bytes).map_err(|e| e.to_string())) {
            Ok(()) => self.input.notice = Some("Print: the PDF opened in a new tab; print it from there".into()),
            Err(e) => self.error_dialog(format!("Could not print:\n\n{e}")),
        }
        true
    }

    /// Writes nothing in the browser: libraries link files on disk (see `files::desktop_only`).
    pub(crate) fn web_refuses(&mut self, cmd: &IoCmd) -> bool {
        match cmd {
            IoCmd::CopyAsPng | IoCmd::RecordGif(_) => {
                self.input.notice = Some(files::desktop_only(if *cmd == IoCmd::CopyAsPng { "Copy as PNG" } else { "Recording a GIF" }));
                true
            }
            _ => false,
        }
    }
}
