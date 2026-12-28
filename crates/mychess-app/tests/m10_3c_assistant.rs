#![allow(clippy::assert_is_empty)]
//! The assistant of the app (spec M10-3 section 5, fatia c): the loop of the
//! agent against the fake LLM server of `mychess-llm`, no real network.

use std::collections::VecDeque;
use std::sync::Arc;

use mychess_app::assistant::{
    AssistantError, AssistantHandle, AssistantKey, AssistantMessage as A, AssistantPrefs,
    AssistantPreset, AssistantStatus, AssistantWarning, ChatItem, ChatOutcome, ConnectionStatus,
    KeyState,
};
use mychess_app::online::MarkerInfo;
use mychess_app::{
    AppState, Effect, GameMessage, Message, PrefChange, PrefsMessage, perform, update,
};
use mychess_llm::ClientOptions;
use mychess_llm::testing::{FakeLlm, Reply};
use mychess_online::MemoryStore;
use serde_json::{Value, json};

const CHAT: &str = "/v1/chat/completions";

struct Rig {
    app: AppState,
    fake: FakeLlm,
    handle: AssistantHandle,
}

impl Rig {
    /// An app whose assistant talks to the fake server as a custom
    /// OpenAI-compatible endpoint.
    async fn new() -> Rig {
        let fake = FakeLlm::start().await.expect("fake server");
        let handle = AssistantHandle::with_stores(
            Arc::new(MemoryStore::new()),
            None,
            ClientOptions::default(),
        );
        let mut app = AppState::default();
        app.set_assistant_handle(handle.clone());
        let mut rig = Rig { app, fake, handle };
        let url = rig.fake.base_url_v1();
        rig.prefs(|p| {
            p.preset = AssistantPreset::Custom;
            p.base_url = url;
            "test-model".clone_into(&mut p.model);
        });
        rig
    }

    fn prefs(&mut self, change: impl FnOnce(&mut AssistantPrefs)) {
        let mut prefs = (*self.app.prefs.assistant).clone();
        change(&mut prefs);
        drop(update(&mut self.app, A::SetPrefs(Box::new(prefs)).into()));
    }

    /// Sends a message and runs the effects of the assistant until the queue
    /// is empty (other slices' effects, such as saving preferences, are not
    /// run).
    async fn run(&mut self, message: impl Into<Message>) {
        let mut queue: VecDeque<Effect> = update(&mut self.app, message.into()).into();
        while let Some(effect) = queue.pop_front() {
            if !matches!(effect, Effect::Assistant(_)) {
                continue;
            }
            let answer = perform(effect).await;
            queue.extend(update(&mut self.app, answer));
        }
    }

    async fn send(&mut self, text: &str) {
        self.run(A::Send(text.to_owned())).await;
    }

    fn requests(&self) -> Vec<Value> {
        self.fake
            .requests_for("POST", CHAT)
            .iter()
            .map(mychess_llm::testing::RecordedRequest::json)
            .collect()
    }

    fn items(&self) -> Vec<ChatItem> {
        self.app
            .assistant_view()
            .items
            .iter()
            .map(|e| e.item.clone())
            .collect()
    }

    fn warnings(&self) -> Vec<AssistantWarning> {
        self.items()
            .into_iter()
            .filter_map(|i| match i {
                ChatItem::Warning(w) => Some(w),
                _ => None,
            })
            .collect()
    }
}

fn tool_call(id: &str, name: &str, arguments: &str) -> Value {
    json!({"id": id, "type": "function", "function": {"name": name, "arguments": arguments}})
}

fn calls_reply(calls: &[Value]) -> Reply {
    Reply::openai_message(
        &json!({"role": "assistant", "content": null, "tool_calls": calls}),
        "tool_calls",
        (20, 7),
    )
}

fn tool_messages(request: &Value) -> Vec<Value> {
    request["messages"]
        .as_array()
        .expect("messages")
        .iter()
        .filter(|m| m["role"] == "tool")
        .cloned()
        .collect()
}

fn tool_codes(request: &Value) -> Vec<String> {
    tool_messages(request)
        .iter()
        .map(|m| {
            let content: Value =
                serde_json::from_str(m["content"].as_str().expect("text")).unwrap_or(Value::Null);
            content["code"].as_str().unwrap_or("").to_owned()
        })
        .collect()
}

#[tokio::test]
async fn an_answer_without_tools_is_one_round() {
    let mut rig = Rig::new().await;
    rig.fake
        .enqueue("POST", CHAT, Reply::openai_text("Hello **there**"));
    rig.send("hi").await;
    let view = rig.app.assistant_view();
    assert_eq!(view.status, AssistantStatus::Idle);
    assert_eq!(view.tokens.input, 10);
    assert_eq!(view.tokens.output, 5);
    assert_eq!(
        rig.items(),
        vec![
            ChatItem::User("hi".to_owned()),
            ChatItem::Assistant("Hello **there**".to_owned())
        ]
    );
    let requests = rig.requests();
    assert_eq!(requests.len(), 1);
    let body = &requests[0];
    assert_eq!(body["model"], "test-model");
    assert_eq!(body["max_tokens"], 16_000);
    let system = body["messages"][0]["content"].as_str().expect("system");
    assert!(system.ends_with("The user's interface language is en-US."));
    let names: Vec<&str> = body["tools"]
        .as_array()
        .expect("tools")
        .iter()
        .map(|t| t["function"]["name"].as_str().expect("name"))
        .collect();
    assert_eq!(
        names,
        [
            "position_describe",
            "moves_validate",
            "engine_list",
            "engine_analyze",
            "study_create",
            "study_list",
            "study_get",
            "chapter_create",
            "chapter_add_moves",
            "chapter_annotate",
            "chapter_edit",
            "study_export",
            "opening_identify",
            "opening_explore",
            "opening_novelty",
            "endgame_probe",
            "db_list",
            "db_info",
            "db_search_header",
            "db_search_position",
            "db_search_moves",
            "db_search_pattern",
            "db_results",
            "db_get_game",
            "player_profile",
            "game_review",
            "job_status",
            "job_cancel",
            "game_current",
            "game_add_moves",
            "game_annotate",
            "game_set_headers",
            "game_new",
            "game_save_clipbase"
        ]
    );
}

#[tokio::test]
async fn blank_and_oversized_messages_are_not_sent() {
    let mut rig = Rig::new().await;
    rig.send("   \n ").await;
    assert!(rig.items().is_empty());
    rig.send(&"x".repeat(8001)).await;
    assert_eq!(rig.warnings(), vec![AssistantWarning::TextTooLong]);
    assert!(rig.requests().is_empty());
}

#[tokio::test]
async fn parallel_calls_are_answered_in_order_in_one_turn() {
    let mut rig = Rig::new().await;
    rig.fake.enqueue(
        "POST",
        CHAT,
        calls_reply(&[
            tool_call("a", "position_describe", "{}"),
            tool_call("b", "game_current", "{}"),
            tool_call("c", "moves_validate", r#"{"moves":["e4","e5"]}"#),
        ]),
    );
    rig.fake.enqueue("POST", CHAT, Reply::openai_text("Done."));
    rig.send("look").await;
    let requests = rig.requests();
    assert_eq!(requests.len(), 2);
    let results = tool_messages(&requests[1]);
    let ids: Vec<&str> = results
        .iter()
        .map(|m| m["tool_call_id"].as_str().expect("id"))
        .collect();
    assert_eq!(ids, ["a", "b", "c"]);
    // The assistant message is sent back literally.
    let sent = requests[1]["messages"].as_array().expect("messages");
    assert_eq!(sent[2]["role"], "assistant");
    assert_eq!(sent[2]["tool_calls"][0]["id"], "a");
    let activities: Vec<(String, bool)> = rig
        .items()
        .into_iter()
        .filter_map(|i| match i {
            ChatItem::Tool(t) => Some((t.name, t.ok)),
            _ => None,
        })
        .collect();
    assert_eq!(
        activities,
        vec![
            ("position_describe".to_owned(), true),
            ("game_current".to_owned(), true),
            ("moves_validate".to_owned(), true)
        ]
    );
    assert_eq!(rig.app.assistant_view().status, AssistantStatus::Idle);
    assert_eq!(rig.app.assistant_view().tokens.input, 20 + 10);
}

#[tokio::test]
async fn the_round_limit_stops_the_loop_without_running_the_calls() {
    let mut rig = Rig::new().await;
    rig.prefs(|p| p.max_tool_rounds = 1);
    rig.fake.fallback(
        "POST",
        CHAT,
        calls_reply(&[tool_call("x", "position_describe", "{}")]),
    );
    rig.send("go").await;
    let requests = rig.requests();
    // Round 1 ran; the second request of the model is answered with
    // `limit_exceeded` and the loop stops: no third request.
    assert_eq!(requests.len(), 2);
    assert_eq!(rig.warnings(), vec![AssistantWarning::RoundLimit]);
    assert_eq!(rig.app.assistant_view().status, AssistantStatus::Idle);
    // The next message of the user is an ordinary turn after the results.
    rig.fake.fallback("POST", CHAT, Reply::openai_text("ok"));
    rig.send("again").await;
    let last = rig.requests().pop().expect("request");
    let messages = last["messages"].as_array().expect("messages");
    let roles: Vec<&str> = messages
        .iter()
        .map(|m| m["role"].as_str().expect("role"))
        .collect();
    assert_eq!(
        roles,
        [
            "system",
            "user",
            "assistant",
            "tool",
            "assistant",
            "tool",
            "user"
        ]
    );
    assert_eq!(tool_codes(&last), ["", "limit_exceeded"]);
}

#[tokio::test]
async fn more_than_sixteen_calls_run_only_the_first_sixteen() {
    let mut rig = Rig::new().await;
    let calls: Vec<Value> = (0..18)
        .map(|i| tool_call(&format!("c{i}"), "position_describe", "{}"))
        .collect();
    rig.fake.enqueue("POST", CHAT, calls_reply(&calls));
    rig.fake.enqueue("POST", CHAT, Reply::openai_text("ok"));
    rig.send("many").await;
    let second = &rig.requests()[1];
    let codes = tool_codes(second);
    assert_eq!(codes.len(), 18);
    assert!(codes[..16].iter().all(String::is_empty));
    assert_eq!(&codes[16..], ["limit_exceeded", "limit_exceeded"]);
}

#[tokio::test]
async fn bad_arguments_and_unknown_tools_get_error_results() {
    let mut rig = Rig::new().await;
    rig.fake.enqueue(
        "POST",
        CHAT,
        calls_reply(&[
            tool_call("a", "position_describe", "this is not json"),
            tool_call("b", "no_such_tool", "{}"),
            tool_call("c", "game_annotate", r#"{"path":[],"nope":1}"#),
        ]),
    );
    rig.fake.enqueue("POST", CHAT, Reply::openai_text("ok"));
    rig.send("x").await;
    let codes = tool_codes(&rig.requests()[1]);
    assert_eq!(codes, ["invalid_arguments"; 3]);
}

#[tokio::test]
async fn a_game_tool_inserts_a_variation_and_one_undo_reverts_it() {
    let mut rig = Rig::new().await;
    let add = |id: &str, moves: Value| {
        tool_call(
            id,
            "game_add_moves",
            &json!({"moves": moves, "comment": "idea"}).to_string(),
        )
    };
    rig.fake.enqueue(
        "POST",
        CHAT,
        calls_reply(&[
            add("a", json!(["e4", "e5", "Nf3"])),
            add("b", json!(["Ke2"])),
        ]),
    );
    rig.fake
        .enqueue("POST", CHAT, Reply::openai_text("Inserted."));
    rig.send("add e4 e5 Nf3").await;
    // The second call continues from the cursor (after Nf3): Ke2 is illegal
    // there... Nf3 was black to move, so Ke2 is illegal for Black.
    let second = &rig.requests()[1];
    assert_eq!(tool_codes(second), ["", "illegal_move"]);
    assert_eq!(rig.app.session.game().node_count(), 4);
    let revision = rig.app.session.revision();
    drop(update(&mut rig.app, GameMessage::Undo.into()));
    assert_ne!(rig.app.session.revision(), revision);
    assert_eq!(rig.app.session.game().node_count(), 1);
}

#[tokio::test]
async fn game_writes_are_refused_when_the_preference_is_off() {
    let mut rig = Rig::new().await;
    rig.prefs(|p| p.allow_game_edits = false);
    rig.fake.enqueue(
        "POST",
        CHAT,
        calls_reply(&[
            tool_call("a", "game_add_moves", r#"{"moves":["e4"]}"#),
            tool_call("b", "game_current", "{}"),
        ]),
    );
    rig.fake.enqueue("POST", CHAT, Reply::openai_text("ok"));
    rig.send("x").await;
    assert_eq!(tool_codes(&rig.requests()[1])[0], "read_only");
    assert_eq!(rig.app.session.game().node_count(), 1);
}

#[tokio::test]
async fn an_http_error_adds_nothing_and_retry_sends_the_same_conversation() {
    let mut rig = Rig::new().await;
    rig.fake
        .enqueue("POST", CHAT, Reply::openai_error(401, "bad key"));
    rig.send("hello").await;
    {
        let view = rig.app.assistant_view();
        assert!(matches!(view.error, Some(AssistantError::Auth { .. })));
        assert!(view.can_retry);
        assert_eq!(view.status, AssistantStatus::Idle);
    }
    assert_eq!(rig.items(), vec![ChatItem::User("hello".to_owned())]);
    rig.fake.enqueue("POST", CHAT, Reply::openai_text("now ok"));
    rig.run(A::Retry).await;
    let requests = rig.requests();
    assert_eq!(requests.len(), 2);
    assert_eq!(requests[0], requests[1]);
    assert!(rig.app.assistant_view().error.is_none());
    assert_eq!(
        rig.items().last(),
        Some(&ChatItem::Assistant("now ok".to_owned()))
    );
}

#[tokio::test]
async fn cancel_aborts_the_request_and_the_conversation_goes_on() {
    let mut rig = Rig::new().await;
    rig.fake.enqueue(
        "POST",
        CHAT,
        Reply::openai_text("late").delay(std::time::Duration::from_secs(30)),
    );
    let effects = update(&mut rig.app, A::Send("slow".to_owned()).into());
    let effect = effects
        .into_iter()
        .find(|e| matches!(e, Effect::Assistant(_)))
        .expect("chat effect");
    let task = tokio::spawn(perform(effect));
    assert!(rig.fake.wait_requests("POST", CHAT, 1).await);
    assert!(rig.handle.request_in_flight());
    assert_eq!(
        rig.app.assistant_view().status,
        AssistantStatus::WaitingModel
    );
    drop(update(&mut rig.app, A::Cancel.into()));
    let answer = tokio::time::timeout(std::time::Duration::from_secs(5), task)
        .await
        .expect("the task ends at once")
        .expect("no panic");
    assert!(matches!(
        &answer,
        Message::Assistant(A::Answered { outcome, .. }) if **outcome == ChatOutcome::Cancelled
    ));
    drop(update(&mut rig.app, answer));
    assert!(!rig.handle.request_in_flight());
    assert_eq!(rig.app.assistant_view().status, AssistantStatus::Idle);
    assert_eq!(rig.warnings(), vec![AssistantWarning::Cancelled]);
    // A new message works.
    rig.fake.enqueue("POST", CHAT, Reply::openai_text("fine"));
    rig.send("again").await;
    assert_eq!(
        rig.items().last(),
        Some(&ChatItem::Assistant("fine".to_owned()))
    );
}

#[tokio::test]
async fn cancel_during_tools_answers_the_pending_calls_with_cancelled() {
    let mut rig = Rig::new().await;
    rig.fake.enqueue(
        "POST",
        CHAT,
        calls_reply(&[
            tool_call("a", "game_add_moves", r#"{"moves":["e4"]}"#),
            tool_call("b", "position_describe", "{}"),
        ]),
    );
    // Run the chat, but keep the domain tools from running.
    let effects = update(&mut rig.app, A::Send("go".to_owned()).into());
    let chat = effects
        .into_iter()
        .find(|e| matches!(e, Effect::Assistant(_)))
        .expect("chat");
    let answer = perform(chat).await;
    let effects = update(&mut rig.app, answer);
    assert!(effects.iter().any(|e| matches!(e, Effect::Assistant(_))));
    assert_eq!(
        rig.app.assistant_view().status,
        AssistantStatus::RunningTools
    );
    drop(update(&mut rig.app, A::Cancel.into()));
    assert_eq!(rig.app.assistant_view().status, AssistantStatus::Idle);
    rig.fake.enqueue("POST", CHAT, Reply::openai_text("ok"));
    rig.send("next").await;
    let last = rig.requests().pop().expect("request");
    // The game tool had already run; the domain one is `cancelled`.
    assert_eq!(tool_codes(&last), ["", "cancelled"]);
    let roles: Vec<&str> = last["messages"]
        .as_array()
        .expect("messages")
        .iter()
        .map(|m| m["role"].as_str().expect("role"))
        .collect();
    assert_eq!(
        roles,
        ["system", "user", "assistant", "tool", "tool", "user"]
    );
}

#[tokio::test]
async fn an_answer_of_an_old_generation_is_dropped() {
    let mut rig = Rig::new().await;
    let effects = update(&mut rig.app, A::Send("one".to_owned()).into());
    let chat = effects
        .into_iter()
        .find(|e| matches!(e, Effect::Assistant(_)))
        .expect("chat");
    drop(update(&mut rig.app, A::Cancel.into()));
    rig.fake.enqueue("POST", CHAT, Reply::openai_text("stale"));
    let answer = perform(chat).await;
    // The generation moved on, so the effect was not even sent.
    assert!(rig.requests().is_empty());
    drop(update(&mut rig.app, answer));
    let forged = Message::Assistant(A::Answered {
        generation: 1,
        outcome: Box::new(ChatOutcome::Failed(AssistantError::Timeout)),
    });
    drop(update(&mut rig.app, forged));
    assert!(rig.app.assistant_view().error.is_none());
}

#[tokio::test]
async fn an_empty_reply_is_not_kept() {
    let mut rig = Rig::new().await;
    rig.fake.enqueue(
        "POST",
        CHAT,
        Reply::openai_message(&json!({"role": "assistant", "content": ""}), "stop", (1, 0)),
    );
    rig.send("hi").await;
    assert_eq!(rig.warnings(), vec![AssistantWarning::EmptyReply]);
    rig.fake.enqueue("POST", CHAT, Reply::openai_text("ok"));
    rig.send("hello?").await;
    let last = rig.requests().pop().expect("request");
    let roles: Vec<&str> = last["messages"]
        .as_array()
        .expect("messages")
        .iter()
        .map(|m| m["role"].as_str().expect("role"))
        .collect();
    assert_eq!(roles, ["system", "user", "user"]);
}

#[tokio::test]
async fn max_tokens_and_refusals_warn() {
    let mut rig = Rig::new().await;
    rig.fake.enqueue(
        "POST",
        CHAT,
        Reply::openai_message(
            &json!({"role": "assistant", "content": "cut"}),
            "length",
            // At least half of `max_tokens`: not the context remark (D5064).
            (1, 9000),
        ),
    );
    rig.send("a").await;
    rig.fake.enqueue(
        "POST",
        CHAT,
        Reply::openai_message(
            &json!({"role": "assistant", "content": "no"}),
            "content_filter",
            (1, 1),
        ),
    );
    rig.send("b").await;
    assert_eq!(
        rig.warnings(),
        vec![
            AssistantWarning::Truncated,
            AssistantWarning::Refused {
                category: Some("content_filter".to_owned())
            }
        ]
    );
}

#[tokio::test]
async fn changing_the_model_starts_a_new_conversation_with_a_warning() {
    let mut rig = Rig::new().await;
    rig.fake.enqueue("POST", CHAT, Reply::openai_text("hi"));
    rig.send("a").await;
    assert!(!rig.app.assistant_view().conversation_empty);
    // Other knobs keep the conversation.
    rig.prefs(|p| p.max_tokens = 1000);
    assert!(!rig.app.assistant_view().conversation_empty);
    rig.prefs(|p| p.model = "other".to_owned());
    assert!(rig.app.assistant_view().conversation_empty);
    assert_eq!(
        rig.warnings(),
        vec![AssistantWarning::ConversationRestarted]
    );
    drop(update(&mut rig.app, A::NewConversation.into()));
    assert!(rig.items().is_empty());
}

#[tokio::test]
async fn an_unconfigured_assistant_does_not_send() {
    let mut rig = Rig::new().await;
    rig.prefs(|p| p.model.clear());
    assert!(!rig.app.assistant_view().configured);
    rig.send("hi").await;
    assert_eq!(rig.warnings(), vec![AssistantWarning::NotConfigured]);
    assert!(rig.requests().is_empty());
}

#[tokio::test]
async fn an_online_game_blocks_the_assistant_and_cancels_what_runs() {
    let mut rig = Rig::new().await;
    rig.fake.enqueue(
        "POST",
        CHAT,
        Reply::openai_text("late").delay(std::time::Duration::from_secs(30)),
    );
    let effects = update(&mut rig.app, A::Send("slow".to_owned()).into());
    let chat = effects
        .into_iter()
        .find(|e| matches!(e, Effect::Assistant(_)))
        .expect("chat");
    let task = tokio::spawn(perform(chat));
    assert!(rig.fake.wait_requests("POST", CHAT, 1).await);
    // The lock turns on through the marker of an online game.
    rig.app.online.marker = Some(MarkerInfo {
        game_id: "g".to_owned(),
        date: "2026-10-30".to_owned(),
    });
    assert_eq!(rig.app.assistant_view().status, AssistantStatus::Blocked);
    // New work is dropped by `update`.
    let before = rig.items().len();
    let effects = update(&mut rig.app, A::Send("more".to_owned()).into());
    assert!(effects.is_empty());
    assert_eq!(rig.items().len(), before);
    // Free messages still work (the settings, cancel).
    drop(update(&mut rig.app, A::Cancel.into()));
    let answer = tokio::time::timeout(std::time::Duration::from_secs(5), task)
        .await
        .expect("aborted")
        .expect("no panic");
    drop(update(&mut rig.app, answer));
    assert!(!rig.handle.request_in_flight());
}

#[tokio::test]
async fn keys_are_kept_by_preset_and_never_shown() {
    let mut rig = Rig::new().await;
    rig.prefs(|p| *p = AssistantPrefs::for_preset(AssistantPreset::Anthropic));
    let url = rig.fake.base_url();
    rig.prefs(|p| p.base_url = url);
    rig.run(A::SetOpen(true)).await;
    assert_eq!(rig.app.assistant_view().key, KeyState::Absent);
    assert!(!rig.app.assistant_view().configured);
    let message = A::SaveKey(AssistantKey::new("sk-ant-SECRETVALUE"));
    assert!(!format!("{message:?}").contains("SECRET"));
    rig.run(message).await;
    assert_eq!(rig.app.assistant_view().key, KeyState::Present);
    assert!(rig.app.assistant_view().configured);
    // The key is not in the preferences, nor in the state.
    let text = mychess_app::render_preferences(&rig.app.prefs);
    assert!(!text.contains("SECRET"));
    assert!(text.contains("[assistant]"));
    // It is used as the header of the Anthropic request, with the defaults.
    rig.fake
        .enqueue("POST", "/v1/messages", Reply::anthropic_text("hello"));
    rig.send("hi").await;
    let sent = rig.fake.requests_for("POST", "/v1/messages");
    assert_eq!(sent[0].header("x-api-key"), Some("sk-ant-SECRETVALUE"));
    let body = sent[0].json();
    assert_eq!(body["output_config"]["effort"], "medium");
    assert!(body.get("temperature").is_none() && body.get("thinking").is_none());
    assert!(sent[0].header("anthropic-beta").is_some());
    rig.run(A::RemoveKey).await;
    assert_eq!(rig.app.assistant_view().key, KeyState::Absent);
}

#[tokio::test]
async fn openai_uses_max_completion_tokens() {
    let mut rig = Rig::new().await;
    rig.prefs(|p| *p = AssistantPrefs::for_preset(AssistantPreset::OpenAi));
    let url = rig.fake.base_url_v1();
    rig.prefs(|p| {
        p.base_url = url;
        p.model = "gpt".to_owned();
    });
    rig.run(A::SaveKey(AssistantKey::new("sk-openai"))).await;
    rig.fake.enqueue("POST", CHAT, Reply::openai_text("ok"));
    rig.send("hi").await;
    let body = &rig.requests()[0];
    assert_eq!(body["max_completion_tokens"], 16_000);
    assert!(body.get("max_tokens").is_none());
}

#[tokio::test]
async fn list_models_and_test_connection_fill_the_view() {
    let mut rig = Rig::new().await;
    rig.fake.enqueue(
        "GET",
        "/v1/models",
        Reply::json(200, &json!({"data": [{"id": "b"}, {"id": "a"}]})),
    );
    rig.run(A::ListModels).await;
    {
        let view = rig.app.assistant_view();
        assert_eq!(view.models, ["a", "b"]);
        assert!(!view.listing_models);
        assert_eq!(*view.connection, ConnectionStatus::Ok { models: 2 });
    }
    rig.fake
        .enqueue("GET", "/v1/models", Reply::openai_error(401, "no"));
    rig.run(A::TestConnection).await;
    assert!(matches!(
        rig.app.assistant_view().connection,
        ConnectionStatus::Failed(AssistantError::Auth { .. })
    ));
}

#[test]
fn the_preferences_are_read_tolerantly_and_written_without_a_key() {
    let loaded = mychess_app::load_preferences(
        "[assistant]\npreset = \"anthropic\"\nmax_tokens = 10\nmax_tool_rounds = 99\n\
         effort = \"extreme\"\nserver_fallback = \"yes\"\n",
    );
    let p = &loaded.prefs.assistant;
    assert_eq!(p.preset, AssistantPreset::Anthropic);
    assert_eq!(p.base_url, "https://api.anthropic.com");
    assert_eq!(p.model, "claude-opus-5-5");
    assert_eq!(p.max_tokens, 256);
    assert_eq!(p.max_tool_rounds, 25);
    assert_eq!(p.effort, mychess_app::assistant::EffortPref::Medium);
    assert!(p.server_fallback);
    assert!(!loaded.issues.is_empty());
    // Absent table: the defaults.
    let loaded = mychess_app::load_preferences("");
    assert_eq!(*loaded.prefs.assistant, AssistantPrefs::default());
    // Round trip.
    let mut prefs = loaded.prefs;
    prefs.assistant.model = "llama3.2".to_owned();
    prefs.assistant.preset = AssistantPreset::LmStudio;
    let text = mychess_app::render_preferences(&prefs);
    assert!(text.contains("preset = \"lm_studio\""), "{text}");
    let again = mychess_app::load_preferences(&text);
    assert_eq!(again.prefs.assistant, prefs.assistant);
}

#[test]
fn the_pref_change_message_carries_the_whole_table() {
    let mut app = AppState::default();
    let p = AssistantPrefs {
        model: "m".to_owned(),
        ..AssistantPrefs::default()
    };
    drop(update(
        &mut app,
        Message::Prefs(PrefsMessage::Set(PrefChange::Assistant(Box::new(p)))),
    ));
    assert_eq!(app.prefs.assistant.model, "m");
}

#[tokio::test]
async fn an_empty_refusal_or_cut_warns_by_the_stop_reason_and_is_not_kept() {
    let mut rig = Rig::new().await;
    rig.fake.enqueue(
        "POST",
        CHAT,
        Reply::openai_message(
            &json!({"role": "assistant", "content": null}),
            "content_filter",
            (1, 0),
        ),
    );
    rig.send("a").await;
    rig.fake.enqueue(
        "POST",
        CHAT,
        Reply::openai_message(
            &json!({"role": "assistant", "content": ""}),
            "length",
            (1, 0),
        ),
    );
    rig.send("b").await;
    assert_eq!(
        rig.warnings(),
        vec![
            AssistantWarning::Refused {
                category: Some("content_filter".to_owned())
            },
            AssistantWarning::Truncated
        ]
    );
    assert!(
        !rig.items()
            .iter()
            .any(|i| matches!(i, ChatItem::Assistant(_)))
    );
}

#[tokio::test]
async fn an_empty_anthropic_refusal_warns_as_refused_and_is_not_kept() {
    let mut rig = Rig::new().await;
    rig.prefs(|p| *p = AssistantPrefs::for_preset(AssistantPreset::Anthropic));
    let url = rig.fake.base_url();
    rig.prefs(|p| p.base_url = url);
    rig.run(A::SaveKey(AssistantKey::new("sk-ant-test"))).await;
    rig.fake.enqueue(
        "POST",
        "/v1/messages",
        Reply::anthropic_message(&json!([]), "refusal", (1, 0, 0)),
    );
    rig.send("hi").await;
    assert!(matches!(
        rig.warnings().as_slice(),
        [AssistantWarning::Refused { .. }]
    ));
    assert!(
        !rig.items()
            .iter()
            .any(|i| matches!(i, ChatItem::Assistant(_)))
    );
}
