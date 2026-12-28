//! M10-3d (GUI, spec 6.1-6.4, D4960-D4962): the menu entry, the panel drawn
//! from the view of the application, the flow against the fake LLM server,
//! the key field and the settings. No real network and no real key store.
#![allow(
    clippy::assert_is_empty,
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::too_many_lines,
    clippy::large_futures
)]

use std::collections::VecDeque;
use std::sync::Arc;

use iced::widget::Id;
use mychess_app::assistant::{
    AssistantError, AssistantHandle, AssistantMessage as A, AssistantPreset, AssistantStatus,
    AssistantWarning, ChatItem, ConnectionStatus, EffortPref, KeyState, ToolActivity,
};
use mychess_app::online::MarkerInfo;
use mychess_app::{Action, Effect, Message as AppMessage, PaneKind, perform, update};
use mychess_gui::i18n::{I18n, Language};
use mychess_gui::windows::assistant_config::{
    ASSISTANT_APPLY_ID, ASSISTANT_CONTEXT_ID, ASSISTANT_EFFORT_ID, ASSISTANT_ENGINE_ID,
    ASSISTANT_FALLBACK_ID, ASSISTANT_KEY_ID, ASSISTANT_KEY_REMOVE_ID, ASSISTANT_KEY_SAVE_ID,
    ASSISTANT_MAX_TOKENS_ID, ASSISTANT_MODELS_ID, ASSISTANT_PRIVACY_ID, ASSISTANT_TEST_ID,
};
use mychess_gui::windows::assistant_panel::{
    ASSISTANT_BLOCKED_ID, ASSISTANT_CANCEL_ID, ASSISTANT_CONFIG_TOGGLE_ID, ASSISTANT_ERROR_ID,
    ASSISTANT_INPUT_ID, ASSISTANT_INVITE_ID, ASSISTANT_PANE_ID, ASSISTANT_RETRY_ID,
    ASSISTANT_SEND_ID, ASSISTANT_THINKING_ID, AssistantUiMessage as U, assistant_item_id,
};
use mychess_gui::windows::assistant_text::{
    effort_text, error_text, preset_text, tool_line, warning_text,
};
use mychess_gui::windows::menu_bar::{Label, MenuEntry, menu_specs};
use mychess_gui::windows::online_ui::Secret;
use mychess_gui::{Message, Shell, UiMessage, ViewOptions};
use mychess_llm::ClientOptions;
use mychess_llm::testing::{FakeLlm, Reply};
use mychess_online::MemoryStore;
use serde_json::json;

const CHAT: &str = "/v1/chat/completions";

fn render(shell: &Shell) -> iced_test::Simulator<'_, Message> {
    let element = mychess_gui::windows::main_window::view(shell);
    iced_test::Simulator::with_size(
        iced::Settings::default(),
        iced::Size::new(1300.0, 900.0),
        element,
    )
}

fn id(name: &'static str) -> Id {
    Id::new(name)
}

/// A shell with the panel and a fake server; the effects of the assistant are
/// run here, never with the real key store.
struct Rig {
    shell: Shell,
    fake: FakeLlm,
}

impl Rig {
    async fn new() -> Rig {
        let fake = FakeLlm::start().await.expect("fake server");
        let handle = AssistantHandle::with_stores(
            Arc::new(MemoryStore::new()),
            None,
            ClientOptions::default(),
        );
        let mut shell = Shell::new(None);
        shell.app.set_assistant_handle(handle);
        let mut rig = Rig { shell, fake };
        let url = rig.fake.base_url_v1();
        rig.prefs(|p| {
            p.preset = AssistantPreset::Custom;
            p.base_url = url;
            "test-model".clone_into(&mut p.model);
        });
        rig
    }

    fn prefs(&mut self, change: impl FnOnce(&mut mychess_app::assistant::AssistantPrefs)) {
        let mut prefs = (*self.shell.app.prefs.assistant).clone();
        change(&mut prefs);
        drop(update(
            &mut self.shell.app,
            A::SetPrefs(Box::new(prefs)).into(),
        ));
    }

    /// Adds an engine to the list of the app.
    fn app_engine(&mut self, name: &str) {
        self.shell
            .app
            .engines
            .add(mychess_app::engines::EngineDraft::new(name, name))
            .expect("engine");
    }

    /// Lets the shell catch up with the application (cache of the answers).
    fn settle(&mut self) {
        drop(self.shell.update(Message::AssistantUi(U::LinkIgnored)));
    }

    /// Sends a message to the application and runs the effects of the
    /// assistant until the queue is empty.
    async fn run(&mut self, message: impl Into<AppMessage>) {
        let mut queue: VecDeque<Effect> = update(&mut self.shell.app, message.into()).into();
        while let Some(effect) = queue.pop_front() {
            if !matches!(effect, Effect::Assistant(_)) {
                continue;
            }
            let answer = perform(effect).await;
            queue.extend(update(&mut self.shell.app, answer));
        }
        self.settle();
    }

    /// Opens the panel the way the shell does, with the key looked up.
    async fn open(&mut self) {
        self.run(A::SetOpen(true)).await;
        self.shell.ui.open_pane(PaneKind::Assistant);
        self.settle();
    }

    fn items(&self) -> Vec<ChatItem> {
        self.shell
            .app
            .assistant_view()
            .items
            .iter()
            .map(|e| e.item.clone())
            .collect()
    }

    /// Feeds the messages the simulator produced back into the shell.
    fn feed(&mut self, messages: Vec<Message>) {
        for message in messages {
            drop(self.shell.update(message));
        }
    }
}

fn calls_reply(calls: &[serde_json::Value]) -> Reply {
    Reply::openai_message(
        &json!({"role": "assistant", "content": null, "tool_calls": calls}),
        "tool_calls",
        (20, 7),
    )
}

fn tool_call(id: &str, name: &str, arguments: &str) -> serde_json::Value {
    json!({"id": id, "type": "function", "function": {"name": name, "arguments": arguments}})
}

// ---- menu, action and pane ----

#[test]
fn the_tools_menu_offers_the_assistant_after_the_tablebases_without_a_key() {
    let mut shell = Shell::new(None);
    let find = |shell: &Shell| {
        for spec in menu_specs(&shell.app, &shell.ui, ViewOptions::default()) {
            if spec.label_key != "menu-tools" {
                continue;
            }
            let mut keys = Vec::new();
            for entry in &spec.entries {
                if let MenuEntry::Item {
                    label: Label::Key(key),
                    shortcut,
                    checked,
                    ..
                } = entry
                {
                    keys.push((*key, shortcut.is_some(), checked.unwrap_or(false)));
                }
            }
            return keys;
        }
        panic!("no Tools menu");
    };
    let items = find(&shell);
    let at = |items: &[(&str, bool, bool)], key: &str| {
        items
            .iter()
            .position(|(k, ..)| *k == key)
            .unwrap_or_else(|| panic!("{key}"))
    };
    assert_eq!(
        at(&items, "menu-tools-assistant"),
        at(&items, "menu-tools-tablebase") + 1
    );
    let entry = items[at(&items, "menu-tools-assistant")];
    assert!(!entry.1, "no default key");
    assert!(!entry.2);
    assert!(
        shell
            .app
            .shortcuts
            .bindings(Action::ToggleAssistantPane)
            .is_empty()
    );
    shell.ui.open_pane(PaneKind::Assistant);
    let items = find(&shell);
    assert!(items[at(&items, "menu-tools-assistant")].2, "checked");
}

#[test]
fn the_action_and_the_menu_toggle_the_pane_and_the_app_follows() {
    let mut shell = Shell::new(None);
    drop(shell.update(Message::Ui(UiMessage::Action(Action::ToggleAssistantPane))));
    assert!(shell.ui.is_open(PaneKind::Assistant));
    assert!(shell.app.assistant_open());
    drop(shell.update(Message::Ui(UiMessage::Action(Action::ToggleAssistantPane))));
    assert!(!shell.ui.is_open(PaneKind::Assistant));
    assert!(!shell.app.assistant_open());
    drop(shell.update(Message::Ui(UiMessage::TogglePane(PaneKind::Assistant))));
    assert!(shell.app.assistant_open());
}

#[tokio::test]
async fn closing_the_pane_cancels_the_reply_in_progress() {
    let mut rig = Rig::new().await;
    rig.open().await;
    // The request is made but not performed: the assistant is waiting.
    drop(update(
        &mut rig.shell.app,
        A::Send("hello".to_owned()).into(),
    ));
    assert_eq!(
        rig.shell.app.assistant_view().status,
        AssistantStatus::WaitingModel
    );
    drop(
        rig.shell
            .update(Message::Ui(UiMessage::TogglePane(PaneKind::Assistant))),
    );
    assert!(!rig.shell.app.assistant_open());
    assert_eq!(rig.shell.app.assistant_view().status, AssistantStatus::Idle);
    assert!(
        rig.items()
            .contains(&ChatItem::Warning(AssistantWarning::Cancelled))
    );
}

#[tokio::test]
async fn opening_the_panel_tells_the_language_of_the_interface() {
    let mut rig = Rig::new().await;
    rig.shell.i18n = I18n::new(Language::PtBr);
    rig.open().await;
    rig.fake.enqueue("POST", CHAT, Reply::openai_text("Olá"));
    rig.run(A::Send("oi".to_owned())).await;
    let body = rig.fake.requests_for("POST", CHAT)[0].json();
    let system = body["messages"][0]["content"].as_str().expect("system");
    assert!(system.ends_with("interface language is pt-BR."), "{system}");
}

// ---- invitation ----

#[tokio::test]
async fn without_a_model_the_panel_invites_to_configure() {
    let mut shell = Shell::new(None);
    drop(update(&mut shell.app, A::SetOpen(true).into()));
    shell.ui.open_pane(PaneKind::Assistant);
    let mut sim = render(&shell);
    let i18n = &shell.i18n;
    assert!(sim.find(id(ASSISTANT_PANE_ID)).is_ok());
    assert!(sim.find(id(ASSISTANT_INVITE_ID)).is_ok());
    assert!(sim.find(id(ASSISTANT_INPUT_ID)).is_err());
    assert!(
        sim.find(i18n.tr("assistant-invite-no-model").as_str())
            .is_ok()
    );
    sim.click(id(ASSISTANT_CONFIG_TOGGLE_ID)).expect("button");
    let messages: Vec<Message> = sim.into_messages().collect();
    assert!(
        messages
            .iter()
            .any(|m| matches!(m, Message::AssistantUi(U::ToggleConfig)))
    );
    for message in messages {
        drop(shell.update(message));
    }
    assert!(shell.ui.dialogs.assistant.config_open);
    let mut sim = render(&shell);
    assert!(
        sim.find(shell.i18n.tr("assistant-config-title").as_str())
            .is_ok()
    );
}

#[tokio::test]
async fn a_missing_required_key_is_the_reason_of_the_invite() {
    let mut rig = Rig::new().await;
    rig.prefs(|p| {
        *p = mychess_app::assistant::AssistantPrefs::for_preset(AssistantPreset::Anthropic);
    });
    rig.open().await;
    assert_eq!(rig.shell.app.assistant_view().key, KeyState::Absent);
    let mut sim = render(&rig.shell);
    let i18n = &rig.shell.i18n;
    let mut args = fluent_bundle::FluentArgs::new();
    args.set("provider", preset_text(i18n, AssistantPreset::Anthropic));
    assert!(
        sim.find(i18n.tr_args("assistant-invite-no-key", &args).as_str())
            .is_ok()
    );
}

// ---- conversation ----

#[tokio::test]
async fn sending_shows_the_message_the_thinking_line_and_cancel() {
    let mut rig = Rig::new().await;
    rig.open().await;
    rig.shell.ui.dialogs.assistant.input = "What is the plan?".to_owned();
    let mut sim = render(&rig.shell);
    assert!(sim.find(id(ASSISTANT_INPUT_ID)).is_ok());
    sim.click(id(ASSISTANT_SEND_ID)).expect("send");
    let messages: Vec<Message> = sim.into_messages().collect();
    assert!(
        messages
            .iter()
            .any(|m| matches!(m, Message::AssistantUi(U::Submit)))
    );
    rig.feed(messages);
    // The application took the message: the input is empty.
    assert!(rig.shell.ui.dialogs.assistant.input.is_empty());
    assert_eq!(
        rig.shell.app.assistant_view().status,
        AssistantStatus::WaitingModel
    );
    let mut sim = render(&rig.shell);
    assert!(sim.find("What is the plan?").is_ok());
    assert!(sim.find(id(ASSISTANT_THINKING_ID)).is_ok());
    assert!(sim.find(id(ASSISTANT_CANCEL_ID)).is_ok());
    // Send does nothing while a reply is on its way.
    drop(sim);
    rig.shell.ui.dialogs.assistant.input = "more".to_owned();
    let mut sim = render(&rig.shell);
    sim.click(id(ASSISTANT_SEND_ID)).expect("send");
    assert_eq!(sim.into_messages().count(), 0);
    // Cancel returns to idle with the line of the cancellation.
    let mut sim = render(&rig.shell);
    sim.click(id(ASSISTANT_CANCEL_ID)).expect("cancel");
    let messages: Vec<Message> = sim.into_messages().collect();
    rig.feed(messages);
    assert_eq!(rig.shell.app.assistant_view().status, AssistantStatus::Idle);
    let mut sim = render(&rig.shell);
    let line = warning_text(&rig.shell.i18n, &AssistantWarning::Cancelled);
    assert!(sim.find(line.as_str()).is_ok());
    assert!(sim.find(id(ASSISTANT_THINKING_ID)).is_err());
}

#[tokio::test]
async fn too_long_text_stays_in_the_input() {
    let mut rig = Rig::new().await;
    rig.open().await;
    rig.shell.ui.dialogs.assistant.input = "x".repeat(8001);
    drop(rig.shell.update(Message::AssistantUi(U::Submit)));
    assert_eq!(rig.shell.ui.dialogs.assistant.input.len(), 8001);
    assert!(
        rig.items()
            .contains(&ChatItem::Warning(AssistantWarning::TextTooLong))
    );
}

#[tokio::test]
async fn an_answer_in_markdown_is_parsed_once_and_links_do_nothing() {
    let mut rig = Rig::new().await;
    rig.open().await;
    rig.fake.enqueue(
        "POST",
        CHAT,
        Reply::openai_text("**Plan**: [see](https://x.example) the centre"),
    );
    rig.run(A::Send("hi".to_owned())).await;
    assert_eq!(rig.shell.ui.dialogs.assistant.parses(), 1);
    let answer = rig
        .shell
        .app
        .assistant_view()
        .items
        .iter()
        .find(|e| matches!(e.item, ChatItem::Assistant(_)))
        .expect("answer")
        .id;
    for _ in 0..3 {
        rig.settle();
        // The Markdown is rich text (not findable by its words): the item is.
        let mut sim = render(&rig.shell);
        assert!(sim.find(Id::from(assistant_item_id(answer))).is_ok());
    }
    assert_eq!(rig.shell.ui.dialogs.assistant.parses(), 1);
    assert_eq!(rig.shell.ui.dialogs.assistant.rendered_ids(), vec![answer]);
    // A new conversation drops the cache.
    rig.run(A::NewConversation).await;
    assert!(rig.shell.ui.dialogs.assistant.rendered_ids().is_empty());
}

#[tokio::test]
async fn tool_activity_shows_one_line_per_call_without_the_data() {
    let mut rig = Rig::new().await;
    rig.open().await;
    rig.fake.enqueue(
        "POST",
        CHAT,
        calls_reply(&[
            tool_call("a", "position_describe", "{}"),
            tool_call("b", "no_such_tool", "{}"),
        ]),
    );
    rig.fake.enqueue("POST", CHAT, Reply::openai_text("done"));
    rig.run(A::Send("look".to_owned())).await;
    let activities: Vec<ToolActivity> = rig
        .items()
        .into_iter()
        .filter_map(|i| match i {
            ChatItem::Tool(a) => Some(a),
            _ => None,
        })
        .collect();
    assert_eq!(activities.len(), 2);
    assert!(activities[0].ok && !activities[1].ok);
    let mut sim = render(&rig.shell);
    let i18n = &rig.shell.i18n;
    for activity in &activities {
        let line = tool_line(i18n, activity);
        assert!(sim.find(line.as_str()).is_ok(), "{line}");
    }
    assert!(
        sim.find(i18n.tr("assistant-tool-position-describe").as_str())
            .is_ok()
    );
    // The JSON of the result is not text of the panel.
    assert!(sim.find("\"fen\"").is_err());
}

#[tokio::test]
async fn a_game_edit_appears_and_one_undo_removes_it() {
    let mut rig = Rig::new().await;
    rig.open().await;
    rig.fake.enqueue(
        "POST",
        CHAT,
        calls_reply(&[tool_call("a", "game_add_moves", r#"{"moves":["e4","e5"]}"#)]),
    );
    rig.fake.enqueue("POST", CHAT, Reply::openai_text("added"));
    rig.run(A::Send("add e4 e5".to_owned())).await;
    let count = |rig: &Rig| rig.shell.app.session.game().node_count();
    let after = count(&rig);
    drop(
        rig.shell
            .update(Message::Ui(UiMessage::Action(Action::Undo))),
    );
    assert!(count(&rig) < after, "one undo takes the added moves out");
}

#[tokio::test]
async fn an_http_error_is_translated_and_try_again_resends() {
    let mut rig = Rig::new().await;
    rig.open().await;
    rig.fake
        .enqueue("POST", CHAT, Reply::openai_error(401, "bad key sk-xyz"));
    rig.run(A::Send("hi".to_owned())).await;
    let mut sim = render(&rig.shell);
    let i18n = &rig.shell.i18n;
    assert!(sim.find(id(ASSISTANT_ERROR_ID)).is_ok());
    let error = rig
        .shell
        .app
        .assistant_view()
        .error
        .cloned()
        .expect("error");
    assert!(matches!(error, AssistantError::Auth { .. }));
    assert!(sim.find(error_text(i18n, &error).as_str()).is_ok());
    assert!(sim.find(id(ASSISTANT_RETRY_ID)).is_ok());
    // Try again sends the request once more.
    rig.fake.enqueue("POST", CHAT, Reply::openai_text("ok now"));
    sim.click(id(ASSISTANT_RETRY_ID)).expect("retry");
    let messages: Vec<Message> = sim.into_messages().collect();
    assert!(
        messages
            .iter()
            .any(|m| matches!(m, Message::App(AppMessage::Assistant(A::Retry))))
    );
    for message in messages {
        if let Message::App(app) = message {
            rig.run(app).await;
        }
    }
    assert_eq!(rig.fake.requests_for("POST", CHAT).len(), 2);
    assert!(rig.shell.app.assistant_view().error.is_none());
}

#[tokio::test]
async fn a_rate_limit_with_seconds_names_them() {
    let error = AssistantError::RateLimited {
        retry_after_secs: Some(45),
        message: String::new(),
    };
    let text = error_text(&I18n::new(Language::EnUs), &error);
    assert!(text.contains("45"), "{text}");
    let text = error_text(&I18n::new(Language::PtBr), &error);
    assert!(text.contains("45"), "{text}");
}

#[tokio::test]
async fn the_online_lock_shows_the_strip_and_disables_the_input() {
    let mut rig = Rig::new().await;
    rig.open().await;
    rig.shell.app.online.marker = Some(MarkerInfo {
        game_id: "g".to_owned(),
        date: "2026-10-30".to_owned(),
    });
    rig.settle();
    assert_eq!(
        rig.shell.app.assistant_view().status,
        AssistantStatus::Blocked
    );
    assert!(rig.shell.ui.is_open(PaneKind::Assistant), "the pane stays");
    rig.shell.ui.dialogs.assistant.input = "hi".to_owned();
    let mut sim = render(&rig.shell);
    assert!(sim.find(id(ASSISTANT_BLOCKED_ID)).is_ok());
    assert!(sim.find(id(ASSISTANT_INPUT_ID)).is_err());
    // Opening during the lock closes the pane again.
    let mut shell = Shell::new(None);
    shell.app.online.marker = Some(MarkerInfo {
        game_id: "g".to_owned(),
        date: "2026-10-30".to_owned(),
    });
    drop(shell.update(Message::Ui(UiMessage::TogglePane(PaneKind::Assistant))));
    assert!(!shell.app.assistant_open());
    assert!(!shell.ui.is_open(PaneKind::Assistant));
}

#[tokio::test]
async fn changing_the_model_with_a_conversation_shows_the_restart_line() {
    let mut rig = Rig::new().await;
    rig.open().await;
    rig.fake.enqueue("POST", CHAT, Reply::openai_text("hello"));
    rig.run(A::Send("hi".to_owned())).await;
    rig.shell.ui.dialogs.assistant.config_open = true;
    rig.shell.ui.dialogs.assistant.drafts.model = "other-model".to_owned();
    drop(rig.shell.update(Message::AssistantUi(U::ApplyDrafts)));
    assert_eq!(rig.shell.app.prefs.assistant.model, "other-model");
    rig.shell.ui.dialogs.assistant.config_open = false;
    let mut sim = render(&rig.shell);
    let line = warning_text(&rig.shell.i18n, &AssistantWarning::ConversationRestarted);
    assert!(sim.find(line.as_str()).is_ok());
    assert!(sim.find("hi").is_err(), "the old conversation is gone");
}

#[tokio::test]
async fn typing_in_the_input_does_not_undo_the_game() {
    let mut rig = Rig::new().await;
    rig.open().await;
    rig.shell.ui.dialogs.assistant.focused = Some(ASSISTANT_INPUT_ID);
    // A move to undo.
    let mv = rig.shell.app.session.position().parse_uci("e2e4").unwrap();
    drop(rig.shell.update(Message::App(AppMessage::Game(
        mychess_app::GameMessage::PlayMove {
            mv,
            options: mychess_app::PlayOptions::default(),
        },
    ))));
    let before = rig.shell.app.session.game().node_count();
    drop(rig.shell.update(Message::Dialog(
        mychess_gui::windows::dialog_ui::DialogMessage::Key {
            input: mychess_app::KeyInput {
                key: mychess_app::Key::Char('z'),
                modifiers: mychess_app::Modifiers {
                    command: true,
                    ..mychess_app::Modifiers::NONE
                },
            },
            text_focused: false,
            typed: None,
        },
    )));
    assert_eq!(rig.shell.app.session.game().node_count(), before);
    // Control: without the focus in the field, the same key undoes.
    rig.shell.ui.dialogs.assistant.focused = None;
    drop(rig.shell.update(Message::Dialog(
        mychess_gui::windows::dialog_ui::DialogMessage::Key {
            input: mychess_app::KeyInput {
                key: mychess_app::Key::Char('z'),
                modifiers: mychess_app::Modifiers {
                    command: true,
                    ..mychess_app::Modifiers::NONE
                },
            },
            text_focused: false,
            typed: None,
        },
    )));
    assert!(rig.shell.app.session.game().node_count() < before);
}

// ---- settings ----

#[tokio::test]
async fn the_preset_fills_url_and_model_and_the_effort_shows_only_for_anthropic() {
    let mut rig = Rig::new().await;
    rig.open().await;
    rig.shell.ui.dialogs.assistant.config_open = true;
    let mut sim = render(&rig.shell);
    assert!(sim.find(id(ASSISTANT_EFFORT_ID)).is_err());
    assert!(sim.find(id(ASSISTANT_FALLBACK_ID)).is_err());
    drop(sim);
    drop(rig.shell.update(Message::AssistantUi(U::PickPreset(
        AssistantPreset::Anthropic,
    ))));
    let prefs = &rig.shell.app.prefs.assistant;
    assert_eq!(prefs.preset, AssistantPreset::Anthropic);
    assert_eq!(
        prefs.base_url,
        AssistantPreset::Anthropic.default_base_url()
    );
    assert_eq!(prefs.model, AssistantPreset::Anthropic.default_model());
    assert_eq!(
        rig.shell.ui.dialogs.assistant.drafts.model,
        AssistantPreset::Anthropic.default_model()
    );
    let mut sim = render(&rig.shell);
    assert!(sim.find(id(ASSISTANT_EFFORT_ID)).is_ok());
    assert!(sim.find(id(ASSISTANT_FALLBACK_ID)).is_ok());
    drop(sim);
    drop(
        rig.shell
            .update(Message::AssistantUi(U::Effort(EffortPref::High))),
    );
    assert_eq!(rig.shell.app.prefs.assistant.effort, EffortPref::High);
}

#[tokio::test]
async fn text_fields_apply_on_enter_or_apply_and_bad_numbers_are_refused() {
    let mut rig = Rig::new().await;
    rig.open().await;
    drop(rig.shell.update(Message::AssistantUi(U::ToggleConfig)));
    let old = rig.shell.app.prefs.assistant.base_url.clone();
    drop(rig.shell.update(Message::AssistantUi(U::UrlEdit(
        "http://localhost:1/v1".to_owned(),
    ))));
    assert_eq!(
        rig.shell.app.prefs.assistant.base_url, old,
        "not applied yet"
    );
    drop(rig.shell.update(Message::AssistantUi(U::ApplyDrafts)));
    assert_eq!(
        rig.shell.app.prefs.assistant.base_url,
        "http://localhost:1/v1"
    );
    // A number out of range: nothing applies and the line is shown.
    drop(
        rig.shell
            .update(Message::AssistantUi(U::MaxTokensEdit("12".to_owned()))),
    );
    drop(
        rig.shell
            .update(Message::AssistantUi(U::ModelEdit("zzz".to_owned()))),
    );
    drop(rig.shell.update(Message::AssistantUi(U::ApplyDrafts)));
    assert_eq!(rig.shell.app.prefs.assistant.model, "test-model");
    let mut sim = render(&rig.shell);
    assert!(sim.find(id(ASSISTANT_MAX_TOKENS_ID)).is_ok());
    let min = *mychess_app::assistant::MAX_TOKENS_RANGE.start();
    let max = *mychess_app::assistant::MAX_TOKENS_RANGE.end();
    let line = mychess_gui::windows::assistant_text::number_invalid_text(&rig.shell.i18n, min, max);
    assert!(sim.find(line.as_str()).is_ok());
    assert!(sim.find(id(ASSISTANT_APPLY_ID)).is_ok());
}

#[tokio::test]
async fn the_context_field_shows_only_for_ollama_and_is_validated_in_its_range() {
    let mut rig = Rig::new().await;
    rig.open().await;
    rig.shell.ui.dialogs.assistant.config_open = true;
    let mut sim = render(&rig.shell);
    assert!(sim.find(id(ASSISTANT_CONTEXT_ID)).is_err(), "custom preset");
    drop(sim);
    drop(
        rig.shell
            .update(Message::AssistantUi(U::PickPreset(AssistantPreset::Ollama))),
    );
    assert_eq!(
        rig.shell.ui.dialogs.assistant.drafts.context_tokens,
        "16384"
    );
    let mut sim = render(&rig.shell);
    assert!(sim.find(id(ASSISTANT_CONTEXT_ID)).is_ok());
    drop(sim);
    // Out of range: nothing applies and the existing invalid-number line shows.
    drop(
        rig.shell
            .update(Message::AssistantUi(U::ContextEdit("100".to_owned()))),
    );
    drop(rig.shell.update(Message::AssistantUi(U::ApplyDrafts)));
    assert_eq!(rig.shell.app.prefs.assistant.context_tokens, 16_384);
    let mut sim = render(&rig.shell);
    let min = *mychess_app::assistant::CONTEXT_TOKENS_RANGE.start();
    let max = *mychess_app::assistant::CONTEXT_TOKENS_RANGE.end();
    let line = mychess_gui::windows::assistant_text::number_invalid_text(&rig.shell.i18n, min, max);
    assert!(sim.find(line.as_str()).is_ok());
    drop(sim);
    // Typing is only a draft until Enter or Apply.
    drop(
        rig.shell
            .update(Message::AssistantUi(U::ContextEdit("32768".to_owned()))),
    );
    assert_eq!(rig.shell.app.prefs.assistant.context_tokens, 16_384);
    drop(rig.shell.update(Message::AssistantUi(U::ApplyDrafts)));
    assert_eq!(rig.shell.app.prefs.assistant.context_tokens, 32_768);
}

#[tokio::test]
async fn the_key_field_is_masked_and_cleared_after_saving() {
    let mut rig = Rig::new().await;
    rig.prefs(|p| {
        *p = mychess_app::assistant::AssistantPrefs::for_preset(AssistantPreset::Anthropic);
    });
    let url = rig.fake.base_url();
    rig.prefs(|p| p.base_url = url);
    rig.open().await;
    drop(rig.shell.update(Message::AssistantUi(U::ToggleConfig)));
    let secret = "sk-test-SECRET";
    drop(
        rig.shell
            .update(Message::AssistantUi(U::KeyEdit(Secret::new(secret)))),
    );
    let mut sim = render(&rig.shell);
    assert!(sim.find(id(ASSISTANT_KEY_ID)).is_ok());
    assert!(sim.find(secret).is_err(), "the field is masked");
    let message = Message::AssistantUi(U::KeyEdit(Secret::new(secret)));
    assert!(!format!("{message:?}").contains("SECRET"));
    assert!(!format!("{:?}", rig.shell.ui.dialogs.assistant).contains("SECRET"));
    // Save: the field is empty at once and the app keeps the key.
    sim.click(id(ASSISTANT_KEY_SAVE_ID)).expect("save");
    let messages: Vec<Message> = sim.into_messages().collect();
    assert!(
        messages
            .iter()
            .any(|m| matches!(m, Message::AssistantUi(U::SaveKey)))
    );
    // The save goes to the memory store through `perform`.
    drop(rig.shell.update(Message::AssistantUi(U::SaveKey)));
    assert!(rig.shell.ui.dialogs.assistant.key_is_empty());
    rig.run(A::SetOpen(true)).await;
    // The key is not looked up again: ask for it through a removal check.
    rig.run(A::RemoveKey).await;
    assert_eq!(rig.shell.app.assistant_view().key, KeyState::Absent);
    let mut sim = render(&rig.shell);
    assert!(sim.find(id(ASSISTANT_KEY_REMOVE_ID)).is_ok());
}

#[tokio::test]
async fn closing_the_pane_forgets_the_typed_key() {
    let mut rig = Rig::new().await;
    rig.prefs(|p| {
        *p = mychess_app::assistant::AssistantPrefs::for_preset(AssistantPreset::Anthropic);
    });
    rig.open().await;
    drop(
        rig.shell
            .update(Message::AssistantUi(U::KeyEdit(Secret::new("sk-1")))),
    );
    assert!(!rig.shell.ui.dialogs.assistant.key_is_empty());
    drop(
        rig.shell
            .update(Message::Ui(UiMessage::TogglePane(PaneKind::Assistant))),
    );
    assert!(rig.shell.ui.dialogs.assistant.key_is_empty());
}

#[tokio::test]
async fn list_models_fills_the_choice_and_picking_one_applies_it() {
    let mut rig = Rig::new().await;
    rig.fake.fallback(
        "GET",
        "/v1/models",
        Reply::json(200, &json!({"data": [{"id": "m-one"}, {"id": "m-two"}]})),
    );
    rig.open().await;
    drop(rig.shell.update(Message::AssistantUi(U::ToggleConfig)));
    rig.run(A::ListModels).await;
    assert_eq!(rig.shell.app.assistant_view().models.len(), 2);
    let mut sim = render(&rig.shell);
    assert!(sim.find(id(ASSISTANT_MODELS_ID)).is_ok());
    drop(sim);
    drop(
        rig.shell
            .update(Message::AssistantUi(U::PickModel("m-two".to_owned()))),
    );
    assert_eq!(rig.shell.app.prefs.assistant.model, "m-two");
}

#[tokio::test]
async fn test_connection_shows_success_or_the_translated_error() {
    let mut rig = Rig::new().await;
    rig.fake.enqueue(
        "GET",
        "/v1/models",
        Reply::json(200, &json!({"data": [{"id": "a"}]})),
    );
    rig.open().await;
    drop(rig.shell.update(Message::AssistantUi(U::ToggleConfig)));
    rig.run(A::TestConnection).await;
    assert_eq!(
        *rig.shell.app.assistant_view().connection,
        ConnectionStatus::Ok { models: 1 }
    );
    let mut sim = render(&rig.shell);
    let ok = mychess_gui::windows::assistant_text::test_ok_text(&rig.shell.i18n, 1);
    assert!(sim.find(ok.as_str()).is_ok());
    assert!(sim.find(id(ASSISTANT_TEST_ID)).is_ok());
    rig.fake
        .enqueue("GET", "/v1/models", Reply::openai_error(401, "no"));
    drop(sim);
    rig.run(A::TestConnection).await;
    let ConnectionStatus::Failed(error) = rig.shell.app.assistant_view().connection.clone() else {
        panic!("failed");
    };
    let mut sim = render(&rig.shell);
    assert!(
        sim.find(error_text(&rig.shell.i18n, &error).as_str())
            .is_ok()
    );
}

#[tokio::test]
async fn the_privacy_line_names_the_destination_and_local_presets_need_no_key() {
    let mut rig = Rig::new().await;
    rig.open().await;
    drop(rig.shell.update(Message::AssistantUi(U::ToggleConfig)));
    let mut sim = render(&rig.shell);
    assert!(sim.find(id(ASSISTANT_PRIVACY_ID)).is_ok());
    let host = mychess_app::assistant::Destination::of(&rig.shell.app.prefs.assistant.base_url);
    let text = mychess_gui::windows::assistant_text::privacy_text(&rig.shell.i18n, &host);
    assert!(sim.find(text.as_str()).is_ok());
    assert!(text.contains("127.0.0.1"), "{text}");
    drop(sim);
    drop(
        rig.shell
            .update(Message::AssistantUi(U::PickPreset(AssistantPreset::Ollama))),
    );
    let mut sim = render(&rig.shell);
    assert!(sim.find(id(ASSISTANT_KEY_ID)).is_err());
    assert!(
        sim.find(rig.shell.i18n.tr("assistant-key-not-needed").as_str())
            .is_ok()
    );
    drop(sim);
    drop(
        rig.shell
            .update(Message::AssistantUi(U::PickPreset(AssistantPreset::OpenAi))),
    );
    let host = mychess_app::assistant::Destination::of(&rig.shell.app.prefs.assistant.base_url);
    assert!(matches!(
        host,
        mychess_app::assistant::Destination::Remote(_)
    ));
}

// ---- texts ----

fn ftl(language: &str) -> std::collections::BTreeMap<String, String> {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../assets/i18n")
        .join(language)
        .join("assistant.ftl");
    let text = std::fs::read_to_string(&path).unwrap();
    text.lines()
        .filter(|l| !l.starts_with('#') && !l.starts_with(' '))
        .filter_map(|l| l.split_once(" = "))
        .map(|(k, v)| (k.trim().to_owned(), v.to_owned()))
        .collect()
}

#[test]
fn both_languages_have_the_same_keys_and_variables() {
    let (en, pt) = (ftl("en-US"), ftl("pt-BR"));
    assert!(en.len() > 120, "{}", en.len());
    assert_eq!(en.keys().collect::<Vec<_>>(), pt.keys().collect::<Vec<_>>());
    let vars = |t: &str| -> std::collections::BTreeSet<String> {
        t.split("{ $")
            .skip(1)
            .filter_map(|r| r.split([' ', '}']).next())
            .map(str::to_owned)
            .collect()
    };
    for (key, text) in &en {
        assert_eq!(vars(text), vars(&pt[key]), "{key}");
    }
}

#[test]
fn every_error_warning_preset_and_effort_has_text_in_both_languages() {
    let errors = vec![
        AssistantError::Auth {
            message: String::new(),
        },
        AssistantError::Permission {
            message: String::new(),
        },
        AssistantError::NotFound {
            message: String::new(),
        },
        AssistantError::RateLimited {
            retry_after_secs: None,
            message: String::new(),
        },
        AssistantError::RateLimited {
            retry_after_secs: Some(3),
            message: String::new(),
        },
        AssistantError::Overloaded {
            message: String::new(),
        },
        AssistantError::BadRequest {
            message: String::new(),
        },
        AssistantError::Server {
            message: String::new(),
        },
        AssistantError::Http {
            status: 418,
            message: String::new(),
        },
        AssistantError::Connect,
        AssistantError::Timeout,
        AssistantError::InvalidResponse,
        AssistantError::ResponseTooLarge,
        AssistantError::InvalidEndpoint,
        AssistantError::InsecureKeyTransport,
        AssistantError::InvalidRequest,
        AssistantError::KeyStore,
        AssistantError::InvalidKey,
        AssistantError::Internal,
    ];
    let warnings = vec![
        AssistantWarning::Truncated,
        AssistantWarning::ContextFull,
        AssistantWarning::Refused { category: None },
        AssistantWarning::Refused {
            category: Some("cyber".to_owned()),
        },
        AssistantWarning::Stopped {
            reason: "x".to_owned(),
        },
        AssistantWarning::RoundLimit,
        AssistantWarning::EmptyReply,
        AssistantWarning::Cancelled,
        AssistantWarning::ConversationFull,
        AssistantWarning::TextTooLong,
        AssistantWarning::NotConfigured,
        AssistantWarning::ConversationRestarted,
    ];
    let en = I18n::new(Language::EnUs);
    let pt = I18n::new(Language::PtBr);
    let mut differs = 0;
    for i18n in [&en, &pt] {
        for error in &errors {
            let text = error_text(i18n, error);
            assert!(!text.starts_with("assistant-"), "{error:?}: {text}");
        }
        for warning in &warnings {
            let text = warning_text(i18n, warning);
            assert!(!text.starts_with("assistant-"), "{warning:?}: {text}");
        }
        for preset in AssistantPreset::ALL {
            assert!(!preset_text(i18n, preset).starts_with("assistant-"));
        }
        for effort in EffortPref::ALL {
            assert!(!effort_text(i18n, effort).starts_with("assistant-"));
        }
    }
    for error in &errors {
        differs += usize::from(error_text(&en, error) != error_text(&pt, error));
    }
    assert!(differs > 10, "pt-BR is translated: {differs}");
}

#[test]
fn every_key_of_the_application_has_an_id_in_both_files() {
    let (en, pt) = (ftl("en-US"), ftl("pt-BR"));
    for key in [
        "assistant-error-auth",
        "assistant-error-internal",
        "assistant-warning-restarted",
        "assistant-warning-text-too-long",
        "menu-tools-assistant",
        "pane-assistant",
        "pane-close-assistant",
        "action-toggle-assistant-pane",
    ] {
        assert!(en.contains_key(key) && pt.contains_key(key), "{key}");
    }
}

#[test]
fn f1_with_the_assistant_open_opens_its_section() {
    let mut shell = Shell::new(None);
    shell.ui.open_pane(PaneKind::Assistant);
    drop(shell.update(Message::Ui(UiMessage::Action(Action::Help))));
    let place = shell.app.manual().place();
    assert_eq!(place.chapter, 6);
    // The anchor comes from the manual of the language in use (D4083): the
    // section is named by position, so its slug differs per language. This
    // shell reads the pt-BR manual.
    assert_eq!(place.anchor.as_deref(), Some("assistente-de-ia"));
}

#[tokio::test]
async fn other_changes_keep_the_typed_drafts_but_a_new_preset_resets_them() {
    let mut rig = Rig::new().await;
    rig.open().await;
    drop(rig.shell.update(Message::AssistantUi(U::ToggleConfig)));
    drop(rig.shell.update(Message::AssistantUi(U::UrlEdit(
        "http://localhost:9/v1".to_owned(),
    ))));
    drop(
        rig.shell
            .update(Message::AssistantUi(U::Effort(EffortPref::High))),
    );
    drop(
        rig.shell
            .update(Message::AssistantUi(U::PickModel("m-two".to_owned()))),
    );
    let ui = &rig.shell.ui.dialogs.assistant;
    assert_eq!(ui.drafts.base_url, "http://localhost:9/v1");
    assert_eq!(ui.drafts.model, "m-two");
    drop(rig.shell.update(Message::AssistantUi(U::PickPreset(
        AssistantPreset::Anthropic,
    ))));
    assert_eq!(
        rig.shell.ui.dialogs.assistant.drafts.base_url,
        AssistantPreset::Anthropic.default_base_url()
    );
}

#[tokio::test]
async fn the_engine_of_the_assistant_is_picked_from_the_list_of_the_app() {
    let mut rig = Rig::new().await;
    rig.app_engine("Alpha");
    rig.open().await;
    rig.shell.ui.dialogs.assistant.config_open = true;
    assert_eq!(rig.shell.app.assistant_view().engines, ["Alpha"]);
    let mut sim = render(&rig.shell);
    assert!(sim.find(id(ASSISTANT_ENGINE_ID)).is_ok());
    drop(sim);
    assert_eq!(rig.shell.app.prefs.assistant.engine, "");
    drop(
        rig.shell
            .update(Message::AssistantUi(U::PickEngine("Alpha".to_owned()))),
    );
    assert_eq!(rig.shell.app.prefs.assistant.engine, "Alpha");
    // Picking "default" clears it.
    drop(
        rig.shell
            .update(Message::AssistantUi(U::PickEngine(String::new()))),
    );
    assert_eq!(rig.shell.app.prefs.assistant.engine, "");
}

#[test]
fn the_engine_tools_have_names_in_both_languages() {
    for language in [Language::EnUs, Language::PtBr] {
        let i18n = I18n::new(language);
        for tool in ["engine_list", "engine_analyze"] {
            let label = mychess_gui::windows::assistant_text::tool_label(&i18n, tool);
            assert_ne!(label, tool, "{tool} has no translation");
        }
    }
}
