//! The assistant panel (wave 7): a chat beside the properties panel where the user asks for
//! changes in plain words and a model edits the document through rf's own tools.
//!
//! The engine is `rf-assist` (providers, agent loop, safety checks); this module is the
//! app's side: the panel, its settings (saved as `assistant.json` in rf's per-user folder;
//! the API key only in the OS credential store), and stepping the agent on the
//! UI thread whenever its worker wakes the event loop (`UserEvent::Chat`).

use std::path::PathBuf;
use std::sync::{Arc, Mutex};

use egui::{Color32, Key, Modifiers, RichText, Ui};
use rf_assist::{key, Agent, Entry, Settings, Wake, MODELS, NEEDS_KEY};
use rf_editor::Editor;

use crate::mcp_server::{AppRunner, UserEvent};
use crate::ui::Action;
use crate::App;

pub const WIDTH: f32 = 320.0;
const ERROR: Color32 = Color32::from_rgb(255, 120, 100);
const WEAK: Color32 = Color32::from_rgb(150, 150, 156);

/// Quick actions on the selection: a label and the request it sends.
pub const QUICK: [(&str, &str); 6] = [
    (
        "Rename layers",
        "Rename the selected layers and the layers inside them with short, descriptive names based on their content and role (for example \"Header\", \"Avatar\", \"Primary button\"). Change only names.",
    ),
    (
        "Auto layout",
        "Turn the selection into auto layout: give the selected frame (or a new frame around the selected layers) an auto layout that matches how its children are arranged now, with even gaps and padding.",
    ),
    (
        "Make responsive",
        "Make the selection responsive: set constraints and auto layout sizing (fill or hug) so it adapts when its frame is resized, keeping how it looks at the current size.",
    ),
    ("Placeholder copy", "Replace the text in the selected text layers with realistic placeholder copy that fits each layer's role and length."),
    (
        "Suggest a palette",
        "Suggest a colour palette for the selection: look at its current colours and propose five that work together, with hex values and where to use each. Do not change anything.",
    ),
    (
        "Check contrast",
        "Check text contrast in the selection: for each text layer compare its colour with the colour behind it, give the contrast ratio and say whether it passes WCAG AA. Do not change anything.",
    ),
];

/// What the panel asks the app to do.
#[derive(Debug, Clone, PartialEq)]
pub enum ChatCmd {
    /// Show or hide the panel.
    Toggle,
    Send(String),
    Stop,
    NewChat,
    /// Allow (true) or deny the call the agent asked about.
    Answer(bool),
    /// Open or close the settings (opening reloads the key status).
    ToggleSettings,
    Settings(Settings),
    /// Store the API key ("" removes it).
    SaveKey(String),
}

/// The panel's state, owned by the app.
pub struct Chat {
    pub open: bool,
    pub settings_open: bool,
    pub agent: Agent,
    pub settings: Settings,
    /// An API key is in the credential store (`None`: not checked yet / unknown).
    pub key_saved: Option<bool>,
    pub key_error: Option<String>,
    settings_path: Option<PathBuf>,
}

/// `assistant.json` in rf's per-user folder (beside the log and the MCP discovery file).
fn settings_path() -> Option<PathBuf> {
    let var = |k: &str| std::env::var(k).ok();
    rf_mcp::discovery::rf_dir(
        cfg!(windows),
        var("LOCALAPPDATA").as_deref(),
        var("XDG_CACHE_HOME").as_deref(),
        var("HOME").as_deref(),
    )
    .map(|d| d.join("assistant.json"))
}

impl Chat {
    /// `wake`: wakes the event loop (from the agent's worker thread).
    pub fn new(wake: Wake) -> Self {
        let settings_path = settings_path();
        let settings = settings_path
            .as_deref()
            .map(Settings::load)
            .unwrap_or_default();
        Chat {
            open: false,
            settings_open: false,
            agent: Agent::new(wake),
            settings,
            key_saved: None,
            key_error: None,
            settings_path,
        }
    }

    /// Looks in the credential store for the key.
    fn check_key(&mut self) {
        (self.key_saved, self.key_error) = match key::load() {
            Ok(k) => (Some(k.is_some()), None),
            Err(e) => (None, Some(e)),
        };
    }

    fn save_settings(&self) {
        if let Some(p) = &self.settings_path {
            if let Err(e) = self.settings.save(p) {
                rlog!("rf: could not save the assistant settings: {e}");
            }
        }
    }
}

impl App {
    /// The wake-up the assistant panel's worker threads send.
    pub(crate) fn chat_wake(proxy: Option<&winit::event_loop::EventLoopProxy<UserEvent>>) -> Wake {
        match proxy {
            Some(p) => {
                let p = Mutex::new(p.clone());
                Arc::new(move || {
                    _ = p
                        .lock()
                        .unwrap_or_else(|e| e.into_inner())
                        .send_event(UserEvent::Chat)
                })
            }
            None => Arc::new(|| {}),
        }
    }

    pub(crate) fn chat_cmd(&mut self, cmd: ChatCmd) -> bool {
        match cmd {
            ChatCmd::Toggle => {
                self.chat.open = !self.chat.open;
                if self.chat.open && self.chat.key_saved.is_none() {
                    self.chat.check_key();
                }
            }
            ChatCmd::Send(text) => {
                let key = match key::load() {
                    Ok(k) => k,
                    Err(e) => {
                        self.chat.agent.note_error(e);
                        return true;
                    }
                };
                match self.chat.settings.provider(key) {
                    Ok(p) => {
                        let mut runner = AppRunner::new(
                            &mut self.input,
                            &self.props,
                            self.backend,
                            self.canvas,
                            self.path.as_deref(),
                            &mut self.assistant.player,
                        );
                        self.chat
                            .agent
                            .send(&mut runner, p, &self.chat.settings, &text);
                    }
                    Err(e) => self.chat.agent.note_error(e),
                }
            }
            ChatCmd::Stop => self.chat.agent.stop(),
            ChatCmd::NewChat => self.chat.agent.new_chat(),
            ChatCmd::Answer(allow) => {
                let mut runner = AppRunner::new(
                    &mut self.input,
                    &self.props,
                    self.backend,
                    self.canvas,
                    self.path.as_deref(),
                    &mut self.assistant.player,
                );
                self.chat.agent.answer(&mut runner, allow);
            }
            ChatCmd::ToggleSettings => {
                self.chat.settings_open = !self.chat.settings_open;
                if self.chat.settings_open {
                    self.chat.check_key();
                }
            }
            ChatCmd::Settings(s) => {
                self.chat.settings = s;
                self.chat.save_settings();
            }
            ChatCmd::SaveKey(k) => {
                (self.chat.key_saved, self.chat.key_error) = match key::save(&k) {
                    Ok(()) => (Some(!k.trim().is_empty()), None),
                    Err(e) => (None, Some(e)),
                };
            }
        }
        true
    }

    /// Picks up the assistant's progress (model replies). True: redraw.
    pub(crate) fn step_chat(&mut self) -> bool {
        let mut changed = false;
        if self.chat.agent.is_waiting() {
            let mut runner = AppRunner::new(
                &mut self.input,
                &self.props,
                self.backend,
                self.canvas,
                self.path.as_deref(),
                &mut self.assistant.player,
            );
            changed |= self.chat.agent.step(&mut runner);
        }
        changed
    }
}

/// The panel's own text, kept in egui's memory.
#[derive(Debug, Clone, Default)]
struct Draft {
    input: String,
    key: String,
}

fn draft_id() -> egui::Id {
    egui::Id::unique("rf-chat-draft")
}

/// Draws the panel.
pub fn show(ui: &mut Ui, chat: &Chat, ed: &Editor, out: &mut Vec<Action>) {
    let mut d: Draft = ui.data(|m| m.get_temp(draft_id())).unwrap_or_default();
    let busy = chat.agent.is_busy();
    let cmd = |c: ChatCmd| Action::Chat(c);
    ui.add_space(4.0);
    ui.horizontal(|ui| {
        ui.label(RichText::new("Assistant").strong());
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            if ui
                .small_button("×")
                .on_hover_text("Close the assistant")
                .clicked()
            {
                out.push(cmd(ChatCmd::Toggle));
            }
            let r = ui
                .add(egui::Button::new("Settings").small().selected(chat.settings_open))
                .on_hover_text("Assistant settings");
            crate::ui::record_rect(ui, "chat settings", r.rect);
            if r.clicked() {
                out.push(cmd(ChatCmd::ToggleSettings));
            }
            if ui
                .small_button("New chat")
                .on_hover_text("Forget this conversation")
                .clicked()
            {
                out.push(cmd(ChatCmd::NewChat));
            }
        });
    });
    let s = &chat.settings;
    ui.label(
        RichText::new(format!("Claude · {}", s.model))
            .small()
            .color(WEAK),
    );
    let no_key = chat.key_saved == Some(false);
    if no_key {
        ui.label(RichText::new(NEEDS_KEY).color(Color32::from_rgb(255, 160, 60)));
    }
    ui.separator();
    if chat.settings_open {
        settings(ui, chat, &mut d, out);
        ui.separator();
    }

    // Input, quick actions and Allow/Deny at the bottom; the conversation fills the rest.
    egui::Panel::bottom("rf-chat-input")
        .resizable(false)
        .show(ui, |ui| {
            if let Some(reason) = chat.agent.asking() {
                egui::Frame::group(ui.style()).show(ui, |ui| {
                    ui.label(RichText::new(reason).color(Color32::from_rgb(255, 160, 60)));
                    ui.horizontal(|ui| {
                        let r = ui.button("Allow");
                        crate::ui::record_rect(ui, "chat allow", r.rect);
                        if r.clicked() {
                            out.push(cmd(ChatCmd::Answer(true)));
                        }
                        if ui.button("Deny").clicked() {
                            out.push(cmd(ChatCmd::Answer(false)));
                        }
                    });
                });
            }
            let has_selection = !ed.selection().is_empty();
            ui.horizontal_wrapped(|ui| {
                for (label, prompt) in QUICK {
                    let r = ui
                        .add_enabled(
                            has_selection && !busy && !no_key,
                            egui::Button::new(RichText::new(label).small()),
                        )
                        .on_hover_text(prompt)
                        .on_disabled_hover_text("Select layers first");
                    crate::ui::record_rect(ui, &format!("chat quick {label}"), r.rect);
                    if r.clicked() {
                        out.push(cmd(ChatCmd::Send(prompt.to_string())));
                    }
                }
            });
            let field = egui::Id::unique("rf-chat-field");
            // Enter sends, Shift+Enter makes a new line (the field's own Enter).
            let enter = ui.memory(|m| m.has_focus(field))
                && ui.input_mut(|i| i.consume_key(Modifiers::NONE, Key::Enter));
            let r = ui.add(
                egui::TextEdit::multiline(&mut d.input)
                    .id(field)
                    .desired_rows(3)
                    .desired_width(f32::INFINITY)
                    .hint_text("Ask for a change… (Enter sends, Shift+Enter: new line)"),
            );
            crate::ui::record_rect(ui, "chat input", r.rect);
            ui.horizontal(|ui| {
                if busy {
                    ui.spinner();
                    let r = ui.button("Stop");
                    crate::ui::record_rect(ui, "chat stop", r.rect);
                    if r.clicked() {
                        out.push(cmd(ChatCmd::Stop));
                    }
                } else {
                    let r = ui.add_enabled(
                        !d.input.trim().is_empty() && !no_key,
                        egui::Button::new("Send"),
                    );
                    crate::ui::record_rect(ui, "chat send", r.rect);
                    if (r.clicked() || enter) && !d.input.trim().is_empty() && !no_key {
                        out.push(cmd(ChatCmd::Send(std::mem::take(&mut d.input))));
                    }
                }
            });
            ui.add_space(4.0);
        });

    egui::ScrollArea::vertical().stick_to_bottom(true).auto_shrink([false; 2]).show(ui, |ui| {
        if chat.agent.entries().is_empty() {
            ui.label(RichText::new("Ask for a change to the document, or pick a quick action for the selection. Every request is one undo step.").color(WEAK));
        }
        for (i, e) in chat.agent.entries().iter().enumerate() {
            entry(ui, i, e);
        }
        if !chat.agent.streaming().is_empty() {
            ui.label(chat.agent.streaming());
        }
    });
    ui.data_mut(|m| m.insert_temp(draft_id(), d));
}

fn entry(ui: &mut Ui, i: usize, e: &Entry) {
    match e {
        Entry::User(t) => {
            ui.add_space(6.0);
            ui.label(RichText::new("You").small().strong());
            ui.label(t);
        }
        Entry::Text(t) => {
            ui.add_space(4.0);
            ui.label(t);
        }
        Entry::Tool {
            name,
            args,
            result,
            error,
        } => {
            let title = RichText::new(format!("{} {name}", if *error { "Failed:" } else { "Ran" }))
                .small()
                .monospace();
            egui::CollapsingHeader::new(if *error {
                title.color(ERROR)
            } else {
                title.color(WEAK)
            })
            .id_salt(("rf-chat-tool", i))
            .show(ui, |ui| {
                ui.label(RichText::new(args).small().monospace().color(WEAK));
                ui.label(RichText::new(result).small().monospace().color(if *error {
                    ERROR
                } else {
                    WEAK
                }));
            });
        }
        Entry::Error(t) => _ = ui.label(RichText::new(t).color(ERROR)),
        Entry::Notice(t) => _ = ui.label(RichText::new(t).italics().color(WEAK)),
    }
}

fn settings(ui: &mut Ui, chat: &Chat, d: &mut Draft, out: &mut Vec<Action>) {
    let mut s = chat.settings.clone();
    ui.horizontal(|ui| {
        ui.label("Model");
        egui::ComboBox::from_id_salt("rf-chat-model")
            .selected_text(if MODELS.contains(&s.model.as_str()) {
                s.model.as_str()
            } else {
                "other"
            })
            .show_ui(ui, |ui| {
                for m in MODELS {
                    ui.selectable_value(&mut s.model, m.to_string(), m);
                }
            });
    });
    ui.horizontal(|ui| {
        ui.label("Model id");
        ui.add(egui::TextEdit::singleline(&mut s.model).desired_width(f32::INFINITY))
            .on_hover_text("Any other Claude model id");
    });
    ui.horizontal(|ui| {
        ui.label("API key");
        ui.add(
            egui::TextEdit::singleline(&mut d.key)
                .password(true)
                .desired_width(140.0)
                .hint_text("paste to replace"),
        );
        if ui
            .add_enabled(!d.key.trim().is_empty(), egui::Button::new("Save"))
            .clicked()
        {
            out.push(Action::Chat(ChatCmd::SaveKey(std::mem::take(&mut d.key))));
        }
        if chat.key_saved == Some(true) && ui.small_button("Remove").clicked() {
            out.push(Action::Chat(ChatCmd::SaveKey(String::new())));
        }
    });
    let status = match (&chat.key_error, chat.key_saved) {
        (Some(e), _) => RichText::new(e).color(ERROR),
        (None, Some(true)) => {
            RichText::new("A key is saved in the system's credential store.").color(WEAK)
        }
        (None, _) => RichText::new(
            "No key saved. It is kept in the system's credential store, never in files.",
        )
        .color(WEAK),
    };
    ui.label(status.small());
    ui.checkbox(&mut s.all_tools, "All tools").on_hover_text("Offer every tool (prototype, pages, view…); file saving and export are never offered. Off: a smaller set.");
    ui.checkbox(&mut s.send_images, "Send images")
        .on_hover_text(
            "Send a picture of the selection and of renders: only for models that can see images",
        );
    ui.horizontal(|ui| {
        ui.label("Steps per request");
        ui.add(egui::DragValue::new(&mut s.max_steps).range(1..=rf_assist::MAX_STEPS));
    });
    if s != chat.settings {
        out.push(Action::Chat(ChatCmd::Settings(s)));
    }
}
