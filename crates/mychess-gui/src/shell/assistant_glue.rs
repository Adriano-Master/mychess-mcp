//! The part of the shell that serves the assistant panel (spec M10-3d): the
//! pane that follows the application, the language, the cache of the parsed
//! answers and the drafts of the settings (applied on Enter, D4958).

use iced::Task;
use mychess_app::Message as AppMessage;
use mychess_app::assistant::{AssistantKey, AssistantMessage, AssistantPrefs, ChatItem};

use super::{Message, Shell};
use crate::windows::assistant_config::FIELD_IDS;
use crate::windows::assistant_panel::{
    ASSISTANT_INPUT_ID, ASSISTANT_SCROLL_ID, AssistantUiMessage, ConfigDrafts, can_send,
};
use crate::windows::layout::PaneKind;

impl Shell {
    fn assistant_send(&mut self, message: AssistantMessage) -> Task<Message> {
        self.dispatch(AppMessage::Assistant(message))
    }

    fn assistant_prefs(&self) -> AssistantPrefs {
        self.app.assistant_view().prefs.clone()
    }

    fn assistant_set_prefs(&mut self, prefs: AssistantPrefs) -> Task<Message> {
        self.assistant_send(AssistantMessage::SetPrefs(Box::new(prefs)))
    }

    /// Asks the widgets which text field of the panel has the focus. Run
    /// after every click (`text_input` has no "focus lost" event).
    pub(super) fn probe_assistant_focus() -> Task<Message> {
        Task::batch(FIELD_IDS.into_iter().map(|id| {
            iced::widget::operation::is_focused(id)
                .map(move |on| Message::AssistantUi(AssistantUiMessage::FieldFocus(id, on)))
        }))
    }

    /// Whether a text field of the visible assistant panel has the focus:
    /// its keys are text (and `Ctrl+Z` must not undo the game).
    pub(super) fn assistant_field_focused(&self) -> bool {
        self.ui.dialogs.assistant.focused.is_some() && self.ui.is_visible(PaneKind::Assistant)
    }

    /// An event of the window of the assistant panel.
    pub(super) fn update_assistant(&mut self, message: AssistantUiMessage) -> Task<Message> {
        match message {
            AssistantUiMessage::Input(text) => {
                self.ui.dialogs.assistant.input = text;
                Task::none()
            }
            AssistantUiMessage::Submit => self.assistant_submit(),
            AssistantUiMessage::ToggleConfig => {
                let prefs = self.assistant_prefs();
                let ui = &mut self.ui.dialogs.assistant;
                ui.config_open = !ui.config_open;
                if ui.config_open {
                    ui.drafts = ConfigDrafts::of(&prefs);
                    ui.drafts_of = Some(prefs);
                }
                Task::none()
            }
            AssistantUiMessage::UrlEdit(text) => {
                self.ui.dialogs.assistant.drafts.base_url = text;
                Task::none()
            }
            AssistantUiMessage::ModelEdit(text) => {
                self.ui.dialogs.assistant.drafts.model = text;
                Task::none()
            }
            AssistantUiMessage::MaxTokensEdit(text) => {
                self.ui.dialogs.assistant.drafts.max_tokens = text;
                Task::none()
            }
            AssistantUiMessage::ContextEdit(text) => {
                self.ui.dialogs.assistant.drafts.context_tokens = text;
                Task::none()
            }
            AssistantUiMessage::MaxRoundsEdit(text) => {
                self.ui.dialogs.assistant.drafts.max_rounds = text;
                Task::none()
            }
            AssistantUiMessage::ApplyDrafts => {
                let current = self.assistant_prefs();
                match self.ui.dialogs.assistant.drafts.applied(&current) {
                    Some(next) if next != current => self.assistant_set_prefs(next),
                    _ => Task::none(),
                }
            }
            AssistantUiMessage::PickPreset(preset) => {
                self.ui.dialogs.assistant.key.clear();
                let next = self.assistant_prefs().with_preset(preset);
                self.assistant_set_prefs(next)
            }
            AssistantUiMessage::PickModel(model) => {
                self.ui.dialogs.assistant.drafts.model.clone_from(&model);
                let mut next = self.assistant_prefs();
                next.model = model;
                self.assistant_set_prefs(next)
            }
            AssistantUiMessage::Effort(effort) => {
                let mut next = self.assistant_prefs();
                next.effort = effort;
                self.assistant_set_prefs(next)
            }
            AssistantUiMessage::Fallback(on) => {
                let mut next = self.assistant_prefs();
                next.server_fallback = on;
                self.assistant_set_prefs(next)
            }
            AssistantUiMessage::AllowEdits(on) => {
                let mut next = self.assistant_prefs();
                next.allow_game_edits = on;
                self.assistant_set_prefs(next)
            }
            AssistantUiMessage::PickEngine(name) => {
                let mut next = self.assistant_prefs();
                next.engine = name;
                self.assistant_set_prefs(next)
            }
            AssistantUiMessage::KeyEdit(secret) => {
                self.ui.dialogs.assistant.key = secret;
                Task::none()
            }
            AssistantUiMessage::SaveKey => {
                let ui = &mut self.ui.dialogs.assistant;
                if ui.key.is_blank() {
                    return Task::none();
                }
                let key = AssistantKey::new(ui.key.expose().trim());
                ui.key.clear();
                self.assistant_send(AssistantMessage::SaveKey(key))
            }
            AssistantUiMessage::FieldFocus(id, on) => {
                let ui = &mut self.ui.dialogs.assistant;
                if on {
                    ui.focused = Some(id);
                } else if ui.focused == Some(id) {
                    ui.focused = None;
                }
                Task::none()
            }
            // Nothing is opened from an answer (spec 6.1).
            _ => Task::none(),
        }
    }

    /// Sends the text of the input; the input is emptied only when the
    /// application took the message (a text that is too long stays, for the
    /// user to cut).
    fn assistant_submit(&mut self) -> Task<Message> {
        let text = self.ui.dialogs.assistant.input.clone();
        let (allowed, last) = {
            let view = self.app.assistant_view();
            (can_send(&view, &text), view.items.last().map(|e| e.id))
        };
        if !allowed {
            return Task::none();
        }
        let task = self.assistant_send(AssistantMessage::Send(text.trim().to_owned()));
        let taken = self
            .app
            .assistant_view()
            .items
            .last()
            .is_some_and(|e| Some(e.id) != last && matches!(e.item, ChatItem::User(_)));
        if !taken {
            return task;
        }
        self.ui.dialogs.assistant.input.clear();
        Task::batch([
            task,
            iced::widget::operation::snap_to_end(ASSISTANT_SCROLL_ID),
        ])
    }

    /// Brings the panel and the application together: opening and closing
    /// (closing cancels what runs, D4951), the language (D4957), the cache of
    /// the parsed answers and the drafts of the settings.
    pub(super) fn sync_assistant(&mut self) -> Task<Message> {
        let mut tasks = Vec::new();
        let mut wanted = self.ui.is_open(PaneKind::Assistant);
        // Locked by an online game: the application ignores the opening, so
        // the panel closes instead of asking again at every update. A lock
        // that arrives with the panel open leaves it open with the strip.
        if wanted && self.app.assist_locked() && !self.app.assistant_open() {
            tasks.push(self.change_panes(|ui| ui.close_pane(PaneKind::Assistant)));
            wanted = false;
        }
        let language = self.i18n.language();
        if self.ui.dialogs.assistant.language_sent != Some(language) {
            self.ui.dialogs.assistant.language_sent = Some(language);
            tasks.push(
                self.dispatch(AppMessage::Assistant(AssistantMessage::SetLanguage(
                    language.tag().to_owned(),
                ))),
            );
        }
        if self.app.assistant_open() != wanted {
            tasks.push(self.dispatch(AppMessage::Assistant(AssistantMessage::SetOpen(wanted))));
        }
        let opened_now = wanted && !self.ui.dialogs.assistant.was_open;
        self.ui.dialogs.assistant.was_open = wanted;
        if !wanted {
            let ui = &mut self.ui.dialogs.assistant;
            ui.key.clear();
            ui.config_open = false;
            ui.focused = None;
        } else if opened_now {
            self.ui.dialogs.assistant.focused = Some(ASSISTANT_INPUT_ID);
            tasks.push(iced::widget::operation::focus(ASSISTANT_INPUT_ID));
        }
        let view = self.app.assistant_view();
        let ui = &mut self.ui.dialogs.assistant;
        ui.sync_items(view.items);
        ui.sync_drafts(view.prefs);
        Task::batch(tasks)
    }
}
