//! The AI assistant panel (spec M10-3d, D4960-D4962): the conversation, the
//! input and, in place of the conversation, the settings
//! ([`assistant_config`]).
//!
//! Everything is drawn from the [`AssistantView`] of the application. What
//! this window keeps on its own: the text of the input, the section that is
//! open, the drafts of the text fields of the settings (applied only on
//! Enter or "Apply", D4958), the key being typed and the parsed Markdown of
//! the answers (one parse per answer, keyed by [`ChatEntry::id`]).

use std::fmt;

use iced::font::Weight;
use iced::widget::markdown::{self, Settings, Style, Viewer};
use iced::widget::{button, column, container, row, scrollable, space, text, text_input, tooltip};
use iced::{Alignment, Element, Font, Length, Theme};
use mychess_app::Message as AppMessage;
use mychess_app::assistant::{
    AssistantMessage, AssistantPrefs, AssistantPreset, AssistantStatus, AssistantView, ChatEntry,
    ChatItem, EffortPref,
};

use crate::i18n::{I18n, Language};
use crate::shell::{Message, Shell};
use crate::theme::{self, Tokens, book_styles};
use crate::widgets::glyph::GLYPH_FONT;
use crate::windows::assistant_config;
use crate::windows::assistant_text::{
    destination_text, error_detail, error_text, header_text, invite_reason, tokens_text,
    tokens_tip, tool_line, warning_text,
};
use crate::windows::online_ui::Secret;
use crate::windows::panes;

/// Id of the body of the panel.
pub const ASSISTANT_PANE_ID: &str = "assistant-pane";
/// Id of the scrollable conversation.
pub const ASSISTANT_SCROLL_ID: &str = "assistant-conversation";
/// Id of the input of the conversation.
pub const ASSISTANT_INPUT_ID: &str = "assistant-input";
/// Id of the "Send" button.
pub const ASSISTANT_SEND_ID: &str = "assistant-send";
/// Id of the "Cancel" button.
pub const ASSISTANT_CANCEL_ID: &str = "assistant-cancel";
/// Id of the "Thinking..." line.
pub const ASSISTANT_THINKING_ID: &str = "assistant-thinking";
/// Id of the "Try again" button.
pub const ASSISTANT_RETRY_ID: &str = "assistant-retry";
/// Id of the "New conversation" button.
pub const ASSISTANT_NEW_ID: &str = "assistant-new";
/// Id of the button that opens and closes the settings.
pub const ASSISTANT_CONFIG_TOGGLE_ID: &str = "assistant-config-toggle";
/// Id of the invitation to configure.
pub const ASSISTANT_INVITE_ID: &str = "assistant-invite";
/// Id of the strip of the online lock.
pub const ASSISTANT_BLOCKED_ID: &str = "assistant-blocked";
/// Id of the strip of a failure.
pub const ASSISTANT_ERROR_ID: &str = "assistant-error";

/// Id of the container of one item of the conversation.
#[must_use]
pub fn assistant_item_id(id: u64) -> String {
    format!("assistant-item-{id}")
}

/// The text fields of the settings, applied on Enter or "Apply" (D4958).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ConfigDrafts {
    /// The server address.
    pub base_url: String,
    /// The model.
    pub model: String,
    /// The longest answer, as typed.
    pub max_tokens: String,
    /// The most tool rounds, as typed.
    pub max_rounds: String,
    /// The context window (Ollama), as typed.
    pub context_tokens: String,
}

impl ConfigDrafts {
    /// The drafts that show `prefs`.
    #[must_use]
    pub fn of(prefs: &AssistantPrefs) -> ConfigDrafts {
        ConfigDrafts {
            base_url: prefs.base_url.clone(),
            model: prefs.model.clone(),
            max_tokens: prefs.max_tokens.to_string(),
            max_rounds: prefs.max_tool_rounds.to_string(),
            context_tokens: prefs.context_tokens.to_string(),
        }
    }

    /// Refreshes only the drafts whose preference changed from `old` to
    /// `new`, keeping what the user is typing in the others. A change of
    /// preset restarts all of them (D4958).
    pub fn follow(&mut self, old: &AssistantPrefs, new: &AssistantPrefs) {
        if old.preset != new.preset {
            *self = ConfigDrafts::of(new);
            return;
        }
        if old.base_url != new.base_url {
            self.base_url.clone_from(&new.base_url);
        }
        if old.model != new.model {
            self.model.clone_from(&new.model);
        }
        if old.max_tokens != new.max_tokens {
            self.max_tokens = new.max_tokens.to_string();
        }
        if old.max_tool_rounds != new.max_tool_rounds {
            self.max_rounds = new.max_tool_rounds.to_string();
        }
        if old.context_tokens != new.context_tokens {
            self.context_tokens = new.context_tokens.to_string();
        }
    }

    /// `prefs` with the drafts applied, or `None` when a number is not valid
    /// or outside its range.
    #[must_use]
    pub fn applied(&self, prefs: &AssistantPrefs) -> Option<AssistantPrefs> {
        let max_tokens: u32 = self.max_tokens.trim().parse().ok()?;
        let max_rounds: u32 = self.max_rounds.trim().parse().ok()?;
        let context: u32 = self.context_tokens.trim().parse().ok()?;
        if !mychess_app::assistant::CONTEXT_TOKENS_RANGE.contains(&context)
            || !mychess_app::assistant::MAX_TOKENS_RANGE.contains(&max_tokens)
            || !mychess_app::assistant::MAX_TOOL_ROUNDS_RANGE.contains(&max_rounds)
        {
            return None;
        }
        let mut next = prefs.clone();
        self.base_url.trim().clone_into(&mut next.base_url);
        self.model.trim().clone_into(&mut next.model);
        next.max_tokens = max_tokens;
        next.max_tool_rounds = max_rounds;
        next.context_tokens = context;
        Some(next)
    }
}

/// What the assistant panel keeps on its own. The conversation, the
/// preferences and the key state live in the application.
#[derive(Default)]
pub struct AssistantUi {
    /// Text of the input of the conversation (kept while a reply is on its
    /// way and when the panel closes).
    pub input: String,
    /// The settings replace the conversation.
    pub config_open: bool,
    /// The text fields of the settings.
    pub drafts: ConfigDrafts,
    /// The preferences the drafts were copied from.
    pub(crate) drafts_of: Option<AssistantPrefs>,
    /// The API key being typed (`Debug` redacted, zeroized).
    pub key: Secret,
    /// The text field of the panel that has the focus, if any.
    pub focused: Option<&'static str>,
    /// Parsed Markdown of the answers, sorted by [`ChatEntry::id`].
    pub(crate) answers: Vec<(u64, markdown::Content)>,
    /// `(first id, last id)` of the items already looked at.
    pub(crate) seen: Option<(u64, u64)>,
    /// The language last sent to the application.
    pub(crate) language_sent: Option<Language>,
    /// The panel was open at the last sync.
    pub(crate) was_open: bool,
    /// How many answers were parsed (tests: "parsed once").
    pub(crate) parses: usize,
}

impl fmt::Debug for AssistantUi {
    /// Only counts: neither the conversation nor the key is written.
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("AssistantUi")
            .field("input_chars", &self.input.chars().count())
            .field("config_open", &self.config_open)
            .field("answers", &self.answers.len())
            .finish_non_exhaustive()
    }
}

impl AssistantUi {
    /// How many answers were parsed as Markdown so far.
    #[must_use]
    pub fn parses(&self) -> usize {
        self.parses
    }

    /// The ids of the answers kept parsed.
    #[must_use]
    pub fn rendered_ids(&self) -> Vec<u64> {
        self.answers.iter().map(|(id, _)| *id).collect()
    }

    /// Whether the field of the key is empty.
    #[must_use]
    pub fn key_is_empty(&self) -> bool {
        self.key.expose().is_empty()
    }

    /// Brings the drafts of the settings up to date with `prefs`, field by
    /// field (see [`ConfigDrafts::follow`]).
    pub(crate) fn sync_drafts(&mut self, prefs: &AssistantPrefs) {
        match self.drafts_of.as_ref() {
            Some(old) if old == prefs => return,
            Some(old) => self.drafts.follow(old, prefs),
            None => self.drafts = ConfigDrafts::of(prefs),
        }
        self.drafts_of = Some(prefs.clone());
    }

    /// Parses the answers that arrived since the last call (the ids only
    /// grow); a new conversation drops the old ones. Cheap when nothing
    /// changed.
    pub fn sync_items(&mut self, items: &[ChatEntry]) {
        let now = items.first().zip(items.last()).map(|(a, b)| (a.id, b.id));
        if now == self.seen {
            return;
        }
        let restarted = match (now, self.seen) {
            (None, _) => true,
            (Some((first, _)), Some((old_first, _))) => first != old_first,
            (Some(_), None) => false,
        };
        let after = if restarted {
            self.answers.clear();
            None
        } else {
            self.seen.map(|(_, last)| last)
        };
        for entry in items {
            if after.is_some_and(|last| entry.id <= last) {
                continue;
            }
            if let ChatItem::Assistant(markdown_text) = &entry.item {
                self.answers
                    .push((entry.id, markdown::Content::parse(markdown_text)));
                self.parses += 1;
            }
        }
        self.seen = now;
    }

    fn answer(&self, id: u64) -> Option<&markdown::Content> {
        self.answers
            .binary_search_by_key(&id, |(key, _)| *key)
            .ok()
            .and_then(|at| self.answers.get(at))
            .map(|(_, content)| content)
    }
}

/// An event of this window (the rest goes straight to the application).
#[derive(Debug, Clone, PartialEq)]
#[non_exhaustive]
pub enum AssistantUiMessage {
    /// The text of the input changed.
    Input(String),
    /// Enter or "Send".
    Submit,
    /// Opens or closes the settings.
    ToggleConfig,
    /// The draft of the address changed.
    UrlEdit(String),
    /// The draft of the model changed.
    ModelEdit(String),
    /// The draft of the longest answer changed.
    MaxTokensEdit(String),
    /// The draft of the most tool rounds changed.
    MaxRoundsEdit(String),
    /// The draft of the context window changed.
    ContextEdit(String),
    /// Enter in a text field of the settings, or "Apply".
    ApplyDrafts,
    /// Another provider was chosen.
    PickPreset(AssistantPreset),
    /// A model of the list was chosen.
    PickModel(String),
    /// Another effort was chosen.
    Effort(EffortPref),
    /// The fallback model was switched.
    Fallback(bool),
    /// The permission to change the game was switched.
    AllowEdits(bool),
    /// An engine was picked for `engine_analyze` (empty: the default).
    PickEngine(String),
    /// The key field changed (`Debug` is redacted).
    KeyEdit(Secret),
    /// Enter in the key field, or "Save key".
    SaveKey,
    /// The answer of a probe of the focus of a text field.
    FieldFocus(&'static str, bool),
    /// A link of an answer was clicked: nothing is opened (spec 6.1).
    LinkIgnored,
}

fn ui(message: AssistantUiMessage) -> Message {
    Message::AssistantUi(message)
}

fn send(message: AssistantMessage) -> Message {
    Message::App(AppMessage::Assistant(message))
}

pub(super) fn bold() -> Font {
    Font {
        weight: Weight::Bold,
        ..Font::DEFAULT
    }
}

/// A button with a tooltip.
pub(super) fn tipped<'a>(
    id: &'static str,
    label: String,
    tip: Option<String>,
    message: Option<Message>,
    primary: bool,
) -> Element<'a, Message> {
    let b = button(text(label).size(13))
        .padding([4, 10])
        .on_press_maybe(message);
    let b = if primary {
        b.style(button::primary)
    } else {
        b.style(button::secondary)
    };
    let b = container(b).id(id);
    match tip {
        Some(tip) => tooltip(b, text(tip).size(12), tooltip::Position::Bottom)
            .style(theme::tooltip_box)
            .into(),
        None => b.into(),
    }
}

fn header<'a>(
    view: &AssistantView<'_>,
    ui_state: &AssistantUi,
    i18n: &I18n,
) -> Element<'a, Message> {
    let top = row![
        text(header_text(i18n, view)).size(14).font(bold()),
        space::horizontal(),
        tipped(
            ASSISTANT_NEW_ID,
            i18n.tr("assistant-new-conversation"),
            Some(i18n.tr("assistant-new-conversation-tip")),
            (!view.conversation_empty || view.status != AssistantStatus::Idle)
                .then(|| send(AssistantMessage::NewConversation)),
            false,
        ),
        tipped(
            ASSISTANT_CONFIG_TOGGLE_ID,
            i18n.tr(if ui_state.config_open {
                "assistant-configure-close"
            } else {
                "assistant-configure"
            }),
            Some(i18n.tr("assistant-configure-tip")),
            Some(ui(AssistantUiMessage::ToggleConfig)),
            ui_state.config_open,
        ),
    ]
    .spacing(6)
    .align_y(Alignment::Center);
    let (badge, badge_tip) = destination_text(i18n, &view.destination);
    let remote = matches!(
        view.destination,
        mychess_app::assistant::Destination::Remote(_)
    );
    let badge = text(badge).size(12);
    let badge = if remote {
        badge.style(theme::accent_text)
    } else {
        badge.style(theme::muted_text)
    };
    let badge: Element<'a, Message> = match badge_tip {
        Some(tip) => tooltip(badge, text(tip).size(12), tooltip::Position::Bottom)
            .style(theme::tooltip_box)
            .into(),
        None => badge.into(),
    };
    let mut second = row![badge].spacing(12).align_y(Alignment::Center);
    let t = view.tokens;
    if t.input != 0 || t.output != 0 || t.cached != 0 {
        second = second.push(
            tooltip(
                text(tokens_text(i18n, view))
                    .size(12)
                    .style(theme::muted_text),
                text(tokens_tip(i18n, view)).size(12),
                tooltip::Position::Bottom,
            )
            .style(theme::tooltip_box),
        );
    }
    column![top, second].spacing(4).into()
}

fn bubble(user: bool) -> impl Fn(&Theme) -> container::Style {
    move |theme| {
        let t = Tokens::of(theme);
        container::Style {
            text_color: Some(t.text),
            background: Some(if user { t.raised } else { t.panel }.into()),
            border: iced::Border {
                color: t.border,
                width: 1.0,
                radius: t.radius.card.into(),
            },
            ..container::Style::default()
        }
    }
}

/// The settings of the Markdown of an answer: a link looks like the text,
/// since nothing is opened (spec 6.1).
fn answer_settings(theme: &Theme) -> Settings {
    let palette = theme.extended_palette();
    let mut style = Style::from_palette(theme.palette());
    style.inline_code_highlight.background = palette.background.weak.color.into();
    style.inline_code_color = palette.background.weak.text;
    style.link_color = palette.background.base.text;
    style.inline_code_font = Font::MONOSPACE;
    style.code_block_font = Font::MONOSPACE;
    Settings::with_text_size(13.0, style)
}

/// Shows a link as plain text and never opens it; an image shows only its
/// alternative text (the default viewer loads nothing).
struct AnswerViewer;

impl Viewer<'_, Message> for AnswerViewer {
    fn on_link_click(_: markdown::Uri) -> Message {
        ui(AssistantUiMessage::LinkIgnored)
    }
}

fn item<'a>(
    entry: &ChatEntry,
    ui_state: &'a AssistantUi,
    i18n: &I18n,
    theme: &Theme,
) -> Element<'a, Message> {
    let id = assistant_item_id(entry.id);
    match &entry.item {
        ChatItem::User(body) => container(
            column![
                text(i18n.tr("assistant-you"))
                    .size(12)
                    .font(bold())
                    .style(theme::muted_text),
                text(body.clone()).size(13),
            ]
            .spacing(2),
        )
        .id(id)
        .padding(8)
        .width(Length::Fill)
        .style(bubble(true))
        .into(),
        ChatItem::Assistant(raw) => {
            let body: Element<'a, Message> = match ui_state.answer(entry.id) {
                Some(content) => {
                    markdown::view_with(content.items(), answer_settings(theme), &AnswerViewer)
                }
                None => text(raw.clone()).size(13).into(),
            };
            container(
                column![
                    text(i18n.tr("assistant-name"))
                        .size(12)
                        .font(bold())
                        .style(theme::muted_text),
                    body,
                ]
                .spacing(2),
            )
            .id(id)
            .padding(8)
            .width(Length::Fill)
            .style(bubble(false))
            .into()
        }
        ChatItem::Tool(activity) => {
            let mark = text(if activity.ok { "\u{2713}" } else { "\u{2717}" })
                .size(12)
                .font(GLYPH_FONT);
            let mark = if activity.ok {
                mark.style(theme::muted_text)
            } else {
                mark.style(book_styles::danger_text)
            };
            let line = row![
                mark,
                text(tool_line(i18n, activity))
                    .size(12)
                    .style(theme::muted_text)
            ]
            .spacing(6);
            let line: Element<'a, Message> = if activity.summary.is_empty() {
                line.into()
            } else {
                tooltip(
                    line,
                    text(activity.summary.clone()).size(12),
                    tooltip::Position::Top,
                )
                .style(theme::tooltip_box)
                .into()
            };
            container(line).id(id).padding([0, 8]).into()
        }
        ChatItem::Warning(warning) => container(text(warning_text(i18n, warning)).size(12))
            .id(id)
            .padding(6)
            .width(Length::Fill)
            .style(book_styles::notice(false))
            .into(),
        _ => space::vertical().height(0).into(),
    }
}

fn conversation<'a>(
    view: &AssistantView<'_>,
    ui_state: &'a AssistantUi,
    i18n: &I18n,
    theme: &Theme,
) -> Element<'a, Message> {
    if view.items.is_empty() {
        return container(
            text(i18n.tr("assistant-empty"))
                .size(13)
                .style(theme::muted_text),
        )
        .padding(8)
        .height(Length::Fill)
        .into();
    }
    let mut list = column![].spacing(8).padding([4, 8]);
    for entry in view.items {
        list = list.push(item(entry, ui_state, i18n, theme));
    }
    scrollable(list)
        .anchor_bottom()
        .id(ASSISTANT_SCROLL_ID)
        .height(Length::Fill)
        .width(Length::Fill)
        .into()
}

/// Whether the input may send now.
#[must_use]
pub fn can_send(view: &AssistantView<'_>, input: &str) -> bool {
    view.status == AssistantStatus::Idle
        && view.configured
        && !view.blocked
        && !view.conversation_full
        && !input.trim().is_empty()
}

fn error_strip<'a>(view: &AssistantView<'_>, i18n: &I18n) -> Option<Element<'a, Message>> {
    let error = view.error?;
    let mut lines = column![text(error_text(i18n, error)).size(13)].spacing(2);
    if let Some(detail) = error_detail(i18n, error) {
        lines = lines.push(text(detail).size(12).style(theme::muted_text));
    }
    let mut strip = row![lines.width(Length::Fill)]
        .spacing(8)
        .align_y(Alignment::Center);
    if view.can_retry {
        strip = strip.push(tipped(
            ASSISTANT_RETRY_ID,
            i18n.tr("assistant-retry"),
            None,
            Some(send(AssistantMessage::Retry)),
            false,
        ));
    }
    Some(
        container(strip)
            .id(ASSISTANT_ERROR_ID)
            .padding(6)
            .width(Length::Fill)
            .style(book_styles::notice(true))
            .into(),
    )
}

fn footer<'a>(
    view: &AssistantView<'_>,
    ui_state: &AssistantUi,
    i18n: &I18n,
) -> Element<'a, Message> {
    if view.blocked {
        return space::vertical().height(0).into();
    }
    if !view.configured {
        return container(
            column![
                text(i18n.tr("assistant-invite-title"))
                    .size(13)
                    .font(bold()),
                text(invite_reason(i18n, view)).size(12),
                tipped(
                    ASSISTANT_CONFIG_TOGGLE_ID,
                    i18n.tr("assistant-configure"),
                    None,
                    Some(ui(AssistantUiMessage::ToggleConfig)),
                    true,
                ),
            ]
            .spacing(6),
        )
        .id(ASSISTANT_INVITE_ID)
        .padding(8)
        .width(Length::Fill)
        .style(book_styles::notice(false))
        .into();
    }
    let working = matches!(
        view.status,
        AssistantStatus::WaitingModel | AssistantStatus::RunningTools
    );
    let mut page = column![].spacing(6);
    if working {
        let key = if view.status == AssistantStatus::WaitingModel {
            "assistant-thinking"
        } else {
            "assistant-running-tools"
        };
        page = page.push(
            row![
                container(text(i18n.tr(key)).size(12).style(theme::muted_text))
                    .id(ASSISTANT_THINKING_ID),
                space::horizontal(),
                tipped(
                    ASSISTANT_CANCEL_ID,
                    i18n.tr("assistant-cancel"),
                    None,
                    Some(send(AssistantMessage::Cancel)),
                    false,
                ),
            ]
            .align_y(Alignment::Center),
        );
    }
    let editable = !view.conversation_full;
    let field = text_input(&i18n.tr("assistant-input-placeholder"), &ui_state.input)
        .id(ASSISTANT_INPUT_ID)
        .on_input_maybe(editable.then_some(|t| ui(AssistantUiMessage::Input(t))))
        .on_submit(ui(AssistantUiMessage::Submit))
        .size(13)
        .padding([4, 6]);
    page = page.push(
        row![
            field,
            tipped(
                ASSISTANT_SEND_ID,
                i18n.tr("assistant-send"),
                None,
                can_send(view, &ui_state.input).then(|| ui(AssistantUiMessage::Submit)),
                true,
            ),
        ]
        .spacing(6)
        .align_y(Alignment::Center),
    );
    page.into()
}

/// The content of the panel for `view`.
pub fn content<'a>(
    view: &AssistantView<'_>,
    ui_state: &'a AssistantUi,
    i18n: &I18n,
    theme: &Theme,
    undo_label: &str,
    store: mychess_app::online::TokenStorePref,
) -> Element<'a, Message> {
    let mut page = column![header(view, ui_state, i18n)]
        .spacing(8)
        .padding(8)
        .height(Length::Fill);
    if view.blocked {
        page = page.push(
            container(text(i18n.tr("assistant-blocked")).size(13))
                .id(ASSISTANT_BLOCKED_ID)
                .padding(6)
                .width(Length::Fill)
                .style(book_styles::notice(true)),
        );
    }
    if ui_state.config_open {
        page = page.push(assistant_config::view(
            view, ui_state, i18n, undo_label, store,
        ));
    } else {
        page = page.push(conversation(view, ui_state, i18n, theme));
        if let Some(strip) = error_strip(view, i18n) {
            page = page.push(strip);
        }
    }
    if !ui_state.config_open {
        page = page.push(footer(view, ui_state, i18n));
    }
    page.into()
}

/// The panel.
pub fn view(shell: &Shell) -> Element<'_, Message> {
    let view = shell.app.assistant_view();
    let undo = shell
        .app
        .shortcuts
        .bindings(mychess_app::Action::Undo)
        .first()
        .map_or_else(
            || shell.i18n.tr("menu-edit-undo"),
            |b| crate::keymap::binding_label(b, crate::keymap::Platform::current()),
        );
    let body = content(
        &view,
        &shell.ui.dialogs.assistant,
        &shell.i18n,
        &shell.theme(),
        &undo,
        shell.app.prefs.online.token_store,
    );
    panes::body(body, ASSISTANT_PANE_ID)
}
