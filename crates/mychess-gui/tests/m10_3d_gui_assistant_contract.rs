//! M10-3d contract tests (spec 6.1-6.4, D4958, D4960-D4978, D4990): the gaps of
//! the first test file. Texts come from the Fluent files, the flows from the
//! fake LLM server and in-memory key stores; no real network or key chain.
#![allow(
    clippy::assert_is_empty,
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::too_many_lines,
    clippy::large_futures
)]

use std::collections::{BTreeMap, BTreeSet, VecDeque};
use std::path::Path;
use std::sync::Arc;

use iced::widget::Id;
use mychess_app::assistant::{
    AssistantError, AssistantHandle, AssistantKey, AssistantMessage as A, AssistantPreset,
    AssistantStatus, AssistantWarning, ChatItem, Destination, KeyState, ToolActivity,
};
use mychess_app::online::MarkerInfo;
use mychess_app::{Effect, Message as AppMessage, PaneKind, perform, update};
use mychess_gui::i18n::{I18n, Language};
use mychess_gui::windows::assistant_config::{
    ASSISTANT_EFFORT_ID, ASSISTANT_FALLBACK_ID, ASSISTANT_KEY_ID,
};
use mychess_gui::windows::assistant_panel::{
    ASSISTANT_CANCEL_ID, ASSISTANT_INPUT_ID, AssistantUiMessage as U,
};
use mychess_gui::windows::assistant_text::{
    destination_text, error_text, key_state_text, reason_text, tokens_text, tool_line, warning_text,
};
use mychess_gui::windows::online_ui::Secret;
use mychess_gui::{Message, Shell, UiMessage};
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

    fn settle(&mut self) {
        drop(self.shell.update(Message::AssistantUi(U::LinkIgnored)));
    }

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

    fn feed(&mut self, messages: Vec<Message>) {
        for message in messages {
            drop(self.shell.update(message));
        }
    }

    fn pick(&mut self, preset: AssistantPreset) {
        drop(
            self.shell
                .update(Message::AssistantUi(U::PickPreset(preset))),
        );
    }
}

// ---- Fluent files ----

/// `id -> full text` (continuation lines included).
fn ftl(language: &str) -> BTreeMap<String, String> {
    let path = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../assets/i18n")
        .join(language)
        .join("assistant.ftl");
    let text = std::fs::read_to_string(path).unwrap();
    let mut out: BTreeMap<String, String> = BTreeMap::new();
    let mut current: Option<String> = None;
    for line in text.lines() {
        if line.starts_with('#') || line.trim().is_empty() {
            continue;
        }
        if line.starts_with([' ', '\t']) || line.starts_with(['}', '[', '*', '.']) {
            if let Some(key) = &current {
                out.get_mut(key).unwrap().push_str(line);
            }
        } else if let Some((key, value)) = line.split_once('=') {
            let key = key.trim().to_owned();
            out.insert(key.clone(), value.to_owned());
            current = Some(key);
        }
    }
    out
}

fn variables(text: &str) -> BTreeSet<String> {
    let mut vars = BTreeSet::new();
    let mut rest = text;
    while let Some(at) = rest.find('$') {
        rest = &rest[at + 1..];
        let name: String = rest
            .chars()
            .take_while(|c| c.is_ascii_alphanumeric() || *c == '_' || *c == '-')
            .collect();
        if !name.is_empty() {
            vars.insert(name);
        }
    }
    vars
}

#[test]
fn both_languages_define_the_same_ids_with_the_same_variables_even_on_many_lines() {
    let (en, pt) = (ftl("en-US"), ftl("pt-BR"));
    let en_keys: BTreeSet<_> = en.keys().collect();
    let pt_keys: BTreeSet<_> = pt.keys().collect();
    assert_eq!(en_keys, pt_keys);
    for (key, text) in &en {
        assert_eq!(variables(text), variables(&pt[key]), "{key}");
        assert!(!text.trim().is_empty(), "{key} is empty in en-US");
        assert!(!pt[key].trim().is_empty(), "{key} is empty in pt-BR");
    }
}

fn all_errors() -> Vec<AssistantError> {
    let m = String::new;
    vec![
        AssistantError::Auth { message: m() },
        AssistantError::Permission { message: m() },
        AssistantError::NotFound { message: m() },
        AssistantError::RateLimited {
            retry_after_secs: None,
            message: m(),
        },
        AssistantError::Overloaded { message: m() },
        AssistantError::BadRequest { message: m() },
        AssistantError::Server { message: m() },
        AssistantError::Http {
            status: 418,
            message: m(),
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
    ]
}

fn all_warnings() -> Vec<AssistantWarning> {
    vec![
        AssistantWarning::Truncated,
        AssistantWarning::Refused { category: None },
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
    ]
}

#[test]
fn every_message_key_of_every_error_and_warning_variant_is_defined_in_both_files() {
    let (en, pt) = (ftl("en-US"), ftl("pt-BR"));
    for error in all_errors() {
        let key = error.message_key();
        assert!(en.contains_key(key) && pt.contains_key(key), "{key}");
    }
    for warning in all_warnings() {
        let key = warning.message_key();
        assert!(en.contains_key(key) && pt.contains_key(key), "{key}");
    }
    for key in [
        "assistant-error-rate-limited-seconds",
        "assistant-warning-refused-category",
    ] {
        assert!(en.contains_key(key) && pt.contains_key(key), "{key}");
    }
}

#[test]
fn every_preset_of_the_llm_crate_has_a_distinct_name_in_both_languages() {
    assert_eq!(mychess_llm::PRESETS.len(), AssistantPreset::ALL.len());
    let (en, pt) = (ftl("en-US"), ftl("pt-BR"));
    // The app presets and the library presets are the same list: the
    // addresses match (the custom one has none).
    for library in mychess_llm::PRESETS {
        let found = AssistantPreset::ALL
            .iter()
            .find(|p| p.default_base_url() == library.base_url)
            .unwrap_or_else(|| panic!("no app preset for {}", library.id));
        let key = format!("assistant-preset-{}", found.as_str().replace('_', "-"));
        assert!(en.contains_key(&key) && pt.contains_key(&key), "{key}");
    }
    for language in [Language::EnUs, Language::PtBr] {
        let i18n = I18n::new(language);
        let names: BTreeSet<String> = AssistantPreset::ALL
            .iter()
            .map(|p| mychess_gui::windows::assistant_text::preset_text(&i18n, *p))
            .collect();
        assert_eq!(names.len(), AssistantPreset::ALL.len(), "{names:?}");
    }
}

#[test]
fn every_literal_key_in_the_panel_sources_is_defined_in_both_languages() {
    let (en, pt) = (ftl("en-US"), ftl("pt-BR"));
    let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("src");
    for file in [
        "windows/assistant_panel.rs",
        "windows/assistant_config.rs",
        "windows/assistant_text.rs",
        "shell/assistant_glue.rs",
    ] {
        let source = std::fs::read_to_string(dir.join(file)).unwrap();
        for part in source.split('"').skip(1).step_by(2) {
            let is_key = part.starts_with("assistant-")
                && part
                    .chars()
                    .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-');
            // Ids of widgets share the prefix; Fluent ids are the ones defined.
            if is_key && (en.contains_key(part) || pt.contains_key(part)) {
                assert!(en.contains_key(part) && pt.contains_key(part), "{part}");
            }
        }
    }
}

// ---- preset, drafts, fields ----

#[tokio::test]
async fn changing_the_preset_with_a_conversation_clears_it_with_the_restart_line() {
    let mut rig = Rig::new().await;
    rig.open().await;
    rig.fake.enqueue("POST", CHAT, Reply::openai_text("hello"));
    rig.run(A::Send("hi".to_owned())).await;
    assert!(rig.items().len() >= 2);
    rig.pick(AssistantPreset::Ollama);
    rig.settle();
    let prefs = &rig.shell.app.prefs.assistant;
    assert_eq!(prefs.preset, AssistantPreset::Ollama);
    assert_eq!(prefs.base_url, AssistantPreset::Ollama.default_base_url());
    assert_eq!(prefs.model, AssistantPreset::Ollama.default_model());
    assert_eq!(
        rig.items(),
        vec![ChatItem::Warning(AssistantWarning::ConversationRestarted)]
    );
}

#[tokio::test]
async fn changing_the_preset_of_an_empty_conversation_adds_no_line() {
    let mut rig = Rig::new().await;
    rig.open().await;
    rig.pick(AssistantPreset::LmStudio);
    assert!(rig.items().is_empty());
}

#[tokio::test]
async fn editing_the_drafts_without_confirming_changes_nothing() {
    let mut rig = Rig::new().await;
    rig.open().await;
    rig.fake.enqueue("POST", CHAT, Reply::openai_text("hello"));
    rig.run(A::Send("hi".to_owned())).await;
    let before_prefs = (*rig.shell.app.prefs.assistant).clone();
    let before_items = rig.items();
    drop(rig.shell.update(Message::AssistantUi(U::ToggleConfig)));
    for edit in [
        U::UrlEdit("http://localhost:9/v1".to_owned()),
        U::ModelEdit("other".to_owned()),
        U::MaxTokensEdit("999".to_owned()),
        U::MaxRoundsEdit("3".to_owned()),
    ] {
        drop(rig.shell.update(Message::AssistantUi(edit)));
    }
    assert_eq!(*rig.shell.app.prefs.assistant, before_prefs);
    assert_eq!(rig.items(), before_items);
    // Confirming applies all and restarts the conversation (D4958).
    drop(rig.shell.update(Message::AssistantUi(U::ApplyDrafts)));
    assert_eq!(
        rig.shell.app.prefs.assistant.base_url,
        "http://localhost:9/v1"
    );
    assert_eq!(rig.shell.app.prefs.assistant.model, "other");
    assert_eq!(rig.shell.app.prefs.assistant.max_tokens, 999);
    assert_eq!(rig.shell.app.prefs.assistant.max_tool_rounds, 3);
    assert_eq!(
        rig.items(),
        vec![ChatItem::Warning(AssistantWarning::ConversationRestarted)]
    );
}

#[tokio::test]
async fn effort_and_fallback_exist_only_for_anthropic_and_the_key_field_only_for_keyed_presets() {
    let mut rig = Rig::new().await;
    rig.open().await;
    drop(rig.shell.update(Message::AssistantUi(U::ToggleConfig)));
    for preset in AssistantPreset::ALL {
        rig.pick(preset);
        let mut sim = render(&rig.shell);
        let anthropic = preset == AssistantPreset::Anthropic;
        assert_eq!(
            sim.find(id(ASSISTANT_EFFORT_ID)).is_ok(),
            anthropic,
            "effort for {preset:?}"
        );
        assert_eq!(
            sim.find(id(ASSISTANT_FALLBACK_ID)).is_ok(),
            anthropic,
            "fallback for {preset:?}"
        );
        let local = matches!(preset, AssistantPreset::Ollama | AssistantPreset::LmStudio);
        assert_eq!(
            sim.find(id(ASSISTANT_KEY_ID)).is_ok(),
            !local,
            "key field for {preset:?}"
        );
    }
}

// ---- key ----

#[tokio::test]
async fn the_typed_key_never_shows_in_debug_and_the_saved_state_is_shown_without_the_value() {
    let mut rig = Rig::new().await;
    rig.prefs(|p| {
        *p = mychess_app::assistant::AssistantPrefs::for_preset(AssistantPreset::Anthropic);
    });
    rig.open().await;
    drop(rig.shell.update(Message::AssistantUi(U::ToggleConfig)));
    let secret = "sk-ant-TOPSECRET99";
    drop(
        rig.shell
            .update(Message::AssistantUi(U::KeyEdit(Secret::new(secret)))),
    );
    assert!(!format!("{:?}", rig.shell).contains("TOPSECRET99"));
    assert!(!format!("{:?}", rig.shell.ui.dialogs.assistant).contains("TOPSECRET99"));
    // The app side stores it (effects run against the memory store).
    rig.run(A::SaveKey(AssistantKey::new(secret))).await;
    assert_eq!(rig.shell.app.assistant_view().key, KeyState::Present);
    assert!(!format!("{:?}", rig.shell).contains("TOPSECRET99"));
    let mut sim = render(&rig.shell);
    let view = rig.shell.app.assistant_view();
    let line = key_state_text(
        &rig.shell.i18n,
        &view,
        rig.shell.app.prefs.online.token_store,
    );
    assert!(!line.contains("TOPSECRET99"));
    assert!(sim.find(line.as_str()).is_ok(), "{line}");
    assert!(sim.find(secret).is_err());
    // Pt-BR says it too.
    let store = rig.shell.app.prefs.online.token_store;
    let en_line = key_state_text(&I18n::new(Language::EnUs), &view, store);
    let pt_line = key_state_text(&I18n::new(Language::PtBr), &view, store);
    assert_ne!(pt_line, en_line);
}

#[tokio::test]
async fn the_save_click_empties_the_field_at_once_and_leaves_no_trace_in_debug() {
    let mut rig = Rig::new().await;
    rig.open().await;
    drop(
        rig.shell
            .update(Message::AssistantUi(U::KeyEdit(Secret::new("sk-ZZTOP77")))),
    );
    drop(rig.shell.update(Message::AssistantUi(U::SaveKey)));
    assert!(rig.shell.ui.dialogs.assistant.key_is_empty());
    assert!(!format!("{:?}", rig.shell).contains("ZZTOP77"));
}

#[tokio::test]
async fn changing_the_preset_forgets_the_typed_key() {
    let mut rig = Rig::new().await;
    rig.open().await;
    drop(
        rig.shell
            .update(Message::AssistantUi(U::KeyEdit(Secret::new("sk-1")))),
    );
    rig.pick(AssistantPreset::OpenAi);
    assert!(rig.shell.ui.dialogs.assistant.key_is_empty());
}

#[tokio::test]
async fn a_remote_preset_without_a_key_state_read_yet_is_not_configured() {
    // D4990: `Unknown` counts as not configured; nothing is sent.
    let mut rig = Rig::new().await;
    rig.prefs(|p| {
        *p = mychess_app::assistant::AssistantPrefs::for_preset(AssistantPreset::Anthropic);
    });
    let url = rig.fake.base_url();
    rig.prefs(|p| p.base_url = url);
    rig.open().await;
    rig.run(A::Send("hi".to_owned())).await;
    assert!(rig.fake.requests_for("POST", "/v1/messages").is_empty());
    assert!(
        rig.items()
            .contains(&ChatItem::Warning(AssistantWarning::NotConfigured))
            || !rig.shell.app.assistant_view().configured
    );
}

// ---- header: destination and tokens ----

#[tokio::test]
async fn the_header_names_the_destination_local_remote_or_unset() {
    let mut rig = Rig::new().await;
    rig.open().await;
    for (preset, expect) in [
        (AssistantPreset::Ollama, "localhost:11434"),
        (AssistantPreset::Anthropic, "api.anthropic.com"),
    ] {
        rig.pick(preset);
        let destination = Destination::of(&rig.shell.app.prefs.assistant.base_url);
        let (badge, _) = destination_text(&rig.shell.i18n, &destination);
        assert!(badge.contains(expect), "{badge}");
        let mut sim = render(&rig.shell);
        assert!(sim.find(badge.as_str()).is_ok(), "{badge}");
        match preset {
            AssistantPreset::Ollama => assert!(matches!(destination, Destination::Local(_))),
            _ => assert!(matches!(destination, Destination::Remote(_))),
        }
    }
    rig.prefs(|p| {
        p.preset = AssistantPreset::Custom;
        p.base_url = String::new();
    });
    let destination = Destination::of("");
    assert_eq!(destination, Destination::Unset);
    let (badge, tip) = destination_text(&rig.shell.i18n, &destination);
    assert!(tip.is_none());
    let mut sim = render(&rig.shell);
    assert!(sim.find(badge.as_str()).is_ok(), "{badge}");
    // The three badges are different in both languages.
    for language in [Language::EnUs, Language::PtBr] {
        let i18n = I18n::new(language);
        let texts: BTreeSet<String> = [
            Destination::of("http://localhost:11434/v1"),
            Destination::of("https://api.anthropic.com"),
            Destination::Unset,
        ]
        .iter()
        .map(|d| destination_text(&i18n, d).0)
        .collect();
        assert_eq!(texts.len(), 3);
    }
}

#[tokio::test]
async fn the_token_counters_appear_after_an_answer_and_not_before() {
    let mut rig = Rig::new().await;
    rig.open().await;
    {
        let view = rig.shell.app.assistant_view();
        let line = tokens_text(&rig.shell.i18n, &view);
        let mut sim = render(&rig.shell);
        assert!(sim.find(line.as_str()).is_err(), "no counters yet");
    }
    rig.fake.enqueue("POST", CHAT, Reply::openai_text("ok"));
    rig.run(A::Send("hi".to_owned())).await;
    let view = rig.shell.app.assistant_view();
    assert_eq!((view.tokens.input, view.tokens.output), (10, 5));
    let line = tokens_text(&rig.shell.i18n, &view);
    assert!(line.contains("10") && line.contains('5'), "{line}");
    let mut sim = render(&rig.shell);
    assert!(sim.find(line.as_str()).is_ok(), "{line}");
}

// ---- activity, warnings, errors ----

fn tool_call(call_id: &str, name: &str, arguments: &str) -> serde_json::Value {
    json!({"id": call_id, "type": "function", "function": {"name": name, "arguments": arguments}})
}

fn calls_reply(calls: &[serde_json::Value]) -> Reply {
    Reply::openai_message(
        &json!({"role": "assistant", "content": null, "tool_calls": calls}),
        "tool_calls",
        (20, 7),
    )
}

#[tokio::test]
async fn a_failed_tool_call_shows_the_translated_reason_in_both_languages() {
    let mut rig = Rig::new().await;
    rig.open().await;
    rig.fake.enqueue(
        "POST",
        CHAT,
        calls_reply(&[tool_call("a", "game_add_moves", r#"{"moves":["e5"]}"#)]),
    );
    rig.fake.enqueue("POST", CHAT, Reply::openai_text("sorry"));
    rig.run(A::Send("play e5".to_owned())).await;
    let failed: Vec<ToolActivity> = rig
        .items()
        .into_iter()
        .filter_map(|i| match i {
            ChatItem::Tool(a) if !a.ok => Some(a),
            _ => None,
        })
        .collect();
    assert_eq!(failed.len(), 1, "{:?}", rig.items());
    let activity = &failed[0];
    assert!(activity.code.is_some());
    for language in [Language::EnUs, Language::PtBr] {
        let i18n = I18n::new(language);
        let reason = reason_text(&i18n, activity.code).expect("reason");
        assert!(!reason.starts_with("assistant-"), "{reason}");
        let line = tool_line(&i18n, activity);
        assert!(line.contains(&reason), "{line}");
        // The English summary of the tool is not the main line.
        assert!(!line.contains(&activity.summary) || activity.summary.is_empty());
    }
    let mut sim = render(&rig.shell);
    let line = tool_line(&rig.shell.i18n, activity);
    assert!(sim.find(line.as_str()).is_ok(), "{line}");
}

async fn answer_with(rig: &mut Rig, reply: Reply) {
    rig.open().await;
    rig.fake.enqueue("POST", CHAT, reply);
    rig.run(A::Send("hi".to_owned())).await;
}

fn expect_warning_line(rig: &Rig, expected: &AssistantWarning) {
    assert!(
        rig.items().contains(&ChatItem::Warning(expected.clone())),
        "{:?}",
        rig.items()
    );
    for language in [Language::EnUs, Language::PtBr] {
        let line = warning_text(&I18n::new(language), expected);
        assert!(!line.starts_with("assistant-"), "{line}");
    }
    let line = warning_text(&rig.shell.i18n, expected);
    let mut sim = render(&rig.shell);
    assert!(sim.find(line.as_str()).is_ok(), "{line}");
}

#[tokio::test]
async fn an_answer_cut_by_the_token_limit_shows_the_truncated_warning() {
    let mut rig = Rig::new().await;
    let reply = Reply::openai_message(
        &json!({"role": "assistant", "content": "partial"}),
        "length",
        // At least half of `max_tokens` (16000): not the context remark.
        (3, 9000),
    );
    answer_with(&mut rig, reply).await;
    expect_warning_line(&rig, &AssistantWarning::Truncated);
}

#[tokio::test]
async fn an_answer_cut_far_below_the_limit_on_a_local_server_shows_the_context_warning() {
    let mut rig = Rig::new().await;
    let reply = Reply::openai_message(
        &json!({"role": "assistant", "content": "partial"}),
        "length",
        (3, 3),
    );
    answer_with(&mut rig, reply).await;
    expect_warning_line(&rig, &AssistantWarning::ContextFull);
}

#[tokio::test]
async fn a_content_filter_stop_shows_the_refusal_warning() {
    let mut rig = Rig::new().await;
    let reply = Reply::openai_message(
        &json!({"role": "assistant", "content": null}),
        "content_filter",
        (3, 0),
    );
    answer_with(&mut rig, reply).await;
    // Spec 6.1 and D4931: a refusal is shown as a refusal, even when the
    // provider sent no text with it (not as an "empty reply").
    expect_warning_line(
        &rig,
        &AssistantWarning::Refused {
            category: Some("content_filter".to_owned()),
        },
    );
}

#[tokio::test]
async fn a_refusal_with_text_shows_the_refusal_warning() {
    let mut rig = Rig::new().await;
    let reply = Reply::openai_message(
        &json!({"role": "assistant", "content": "I cannot help"}),
        "content_filter",
        (3, 2),
    );
    answer_with(&mut rig, reply).await;
    expect_warning_line(
        &rig,
        &AssistantWarning::Refused {
            category: Some("content_filter".to_owned()),
        },
    );
}

#[tokio::test]
async fn an_empty_reply_shows_its_warning_and_the_next_message_goes_on() {
    let mut rig = Rig::new().await;
    answer_with(&mut rig, Reply::openai_text("")).await;
    expect_warning_line(&rig, &AssistantWarning::EmptyReply);
    assert_eq!(rig.shell.app.assistant_view().status, AssistantStatus::Idle);
    rig.fake.enqueue("POST", CHAT, Reply::openai_text("fine"));
    rig.run(A::Send("again".to_owned())).await;
    let second = rig.fake.requests_for("POST", CHAT)[1].json();
    let messages = second["messages"].as_array().unwrap();
    let roles: Vec<&str> = messages.iter().filter_map(|m| m["role"].as_str()).collect();
    // No empty assistant turn was kept in the history (D4959).
    assert!(
        !messages.iter().any(|m| m["role"] == "assistant"),
        "{roles:?}"
    );
}

#[tokio::test]
async fn the_round_limit_stops_the_loop_and_shows_its_warning() {
    let mut rig = Rig::new().await;
    rig.prefs(|p| p.max_tool_rounds = 1);
    rig.open().await;
    for n in 0..4 {
        rig.fake.enqueue(
            "POST",
            CHAT,
            calls_reply(&[tool_call(&format!("c{n}"), "position_describe", "{}")]),
        );
    }
    rig.fake.enqueue("POST", CHAT, Reply::openai_text("never"));
    rig.run(A::Send("loop".to_owned())).await;
    expect_warning_line(&rig, &AssistantWarning::RoundLimit);
    assert_eq!(rig.shell.app.assistant_view().status, AssistantStatus::Idle);
}

#[test]
fn the_refusal_line_names_the_category_only_when_there_is_one() {
    for language in [Language::EnUs, Language::PtBr] {
        let i18n = I18n::new(language);
        let with = warning_text(
            &i18n,
            &AssistantWarning::Refused {
                category: Some("cyber".to_owned()),
            },
        );
        let without = warning_text(&i18n, &AssistantWarning::Refused { category: None });
        let blank = warning_text(
            &i18n,
            &AssistantWarning::Refused {
                category: Some("  ".to_owned()),
            },
        );
        assert!(with.contains("cyber"), "{with}");
        assert!(!without.contains("cyber"));
        assert_eq!(without, blank);
    }
}

#[tokio::test]
async fn try_again_sends_the_same_conversation_and_clears_the_error() {
    let mut rig = Rig::new().await;
    rig.open().await;
    rig.fake
        .enqueue("POST", CHAT, Reply::openai_error(400, "nope"));
    rig.run(A::Send("hi".to_owned())).await;
    let error = rig
        .shell
        .app
        .assistant_view()
        .error
        .cloned()
        .expect("error");
    assert!(matches!(error, AssistantError::BadRequest { .. }));
    assert!(rig.shell.app.assistant_view().can_retry);
    rig.fake.enqueue("POST", CHAT, Reply::openai_text("ok"));
    rig.run(A::Retry).await;
    let requests = rig.fake.requests_for("POST", CHAT);
    assert_eq!(requests.len(), 2);
    assert_eq!(
        requests[0].json()["messages"],
        requests[1].json()["messages"]
    );
    assert!(rig.shell.app.assistant_view().error.is_none());
    // The error line of the first failure was translated by variant.
    let text = error_text(&rig.shell.i18n, &error);
    assert!(!text.starts_with("assistant-"));
}

// ---- cancel and online lock ----

#[tokio::test]
async fn after_cancelling_the_input_accepts_a_new_message_again() {
    let mut rig = Rig::new().await;
    rig.open().await;
    drop(update(
        &mut rig.shell.app,
        A::Send("first".to_owned()).into(),
    ));
    assert_eq!(
        rig.shell.app.assistant_view().status,
        AssistantStatus::WaitingModel
    );
    let mut sim = render(&rig.shell);
    sim.click(id(ASSISTANT_CANCEL_ID)).expect("cancel");
    let messages: Vec<Message> = sim.into_messages().collect();
    rig.feed(messages);
    assert_eq!(rig.shell.app.assistant_view().status, AssistantStatus::Idle);
    rig.shell.ui.dialogs.assistant.input = "second".to_owned();
    {
        let mut sim = render(&rig.shell);
        assert!(sim.find(id(ASSISTANT_INPUT_ID)).is_ok());
        assert!(sim.find(id(ASSISTANT_CANCEL_ID)).is_err());
    }
    assert!(mychess_gui::windows::assistant_panel::can_send(
        &rig.shell.app.assistant_view(),
        "second"
    ));
    rig.fake.enqueue("POST", CHAT, Reply::openai_text("ok"));
    rig.run(A::Send("second".to_owned())).await;
    assert!(
        rig.items()
            .iter()
            .any(|i| matches!(i, ChatItem::Assistant(t) if t == "ok"))
    );
}

#[tokio::test]
async fn leaving_the_online_lock_lets_the_panel_send_again() {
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
    assert!(!mychess_gui::windows::assistant_panel::can_send(
        &rig.shell.app.assistant_view(),
        "hi"
    ));
    rig.shell.app.online.marker = None;
    rig.settle();
    assert_eq!(rig.shell.app.assistant_view().status, AssistantStatus::Idle);
    assert!(rig.shell.ui.is_open(PaneKind::Assistant));
    let mut sim = render(&rig.shell);
    assert!(sim.find(id(ASSISTANT_INPUT_ID)).is_ok());
    drop(sim);
    rig.fake.enqueue("POST", CHAT, Reply::openai_text("back"));
    rig.run(A::Send("hi".to_owned())).await;
    assert!(
        rig.items()
            .iter()
            .any(|i| matches!(i, ChatItem::Assistant(t) if t == "back"))
    );
}

#[tokio::test]
async fn a_message_sent_during_the_online_lock_reaches_no_server() {
    let mut rig = Rig::new().await;
    rig.open().await;
    rig.shell.app.online.marker = Some(MarkerInfo {
        game_id: "g".to_owned(),
        date: "2026-10-30".to_owned(),
    });
    rig.settle();
    rig.run(A::Send("hi".to_owned())).await;
    assert!(rig.fake.requests_for("POST", CHAT).is_empty());
}

// ---- layout ----

#[test]
fn the_pane_opens_closes_and_reopens_and_its_name_survives_the_saved_layout() {
    let mut shell = Shell::new(None);
    for _ in 0..2 {
        drop(shell.update(Message::Ui(UiMessage::TogglePane(PaneKind::Assistant))));
        assert!(shell.ui.is_open(PaneKind::Assistant));
        assert!(shell.app.assistant_open());
        drop(shell.update(Message::Ui(UiMessage::TogglePane(PaneKind::Assistant))));
        assert!(!shell.ui.is_open(PaneKind::Assistant));
        assert!(!shell.app.assistant_open());
    }
    drop(shell.update(Message::Ui(UiMessage::TogglePane(PaneKind::Assistant))));
    // Save the layout as the preferences file does and read it back.
    let mut prefs = shell.app.prefs.clone();
    prefs.layout = Some(shell.ui.layout_to_save());
    let text = mychess_app::render_preferences(&prefs);
    assert!(text.contains("assistant"), "{text}");
    let loaded = mychess_app::load_preferences(&text);
    let layout = loaded.prefs.layout.expect("layout survives");
    let mut other = Shell::new(None);
    assert!(!other.ui.is_open(PaneKind::Assistant));
    other.ui.set_layout(&layout);
    assert!(other.ui.is_open(PaneKind::Assistant));
}
