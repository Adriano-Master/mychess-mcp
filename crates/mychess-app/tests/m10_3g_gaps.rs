#![allow(clippy::assert_is_empty, clippy::large_futures)]
//! Gaps of the Ollama preset of the assistant (spec M10-3 section 13, fatia g): the
//! native adapter, the context window and the cut warning, against the fake
//! LLM server (no real network).

use std::collections::VecDeque;
use std::sync::Arc;

use mychess_app::assistant::{
    AssistantHandle, AssistantMessage as A, AssistantPrefs, AssistantPreset, AssistantStatus,
    AssistantWarning, ChatItem,
};
use mychess_app::{AppState, Effect, Message, PrefsIssue, perform, update};
use mychess_llm::ClientOptions;
use mychess_llm::testing::{FakeLlm, RecordedRequest, Reply};
use mychess_online::MemoryStore;
use serde_json::{Value, json};

const CHAT: &str = "/api/chat";

struct Rig {
    app: AppState,
    fake: FakeLlm,
}

impl Rig {
    /// An app whose Ollama preset points at the fake server.
    async fn new() -> Rig {
        let fake = FakeLlm::start().await.expect("fake server");
        let handle = AssistantHandle::with_stores(
            Arc::new(MemoryStore::new()),
            None,
            ClientOptions::default(),
        );
        let mut app = AppState::default();
        app.set_assistant_handle(handle);
        let mut rig = Rig { app, fake };
        let url = rig.fake.base_url();
        rig.prefs(|p| {
            p.preset = AssistantPreset::Ollama;
            p.base_url = url;
            "gemma:latest".clone_into(&mut p.model);
        });
        rig
    }

    fn prefs(&mut self, change: impl FnOnce(&mut AssistantPrefs)) {
        let mut prefs = (*self.app.prefs.assistant).clone();
        change(&mut prefs);
        drop(update(&mut self.app, A::SetPrefs(Box::new(prefs)).into()));
    }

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
            .map(RecordedRequest::json)
            .collect()
    }

    fn warnings(&self) -> Vec<AssistantWarning> {
        self.app
            .assistant_view()
            .items
            .iter()
            .filter_map(|e| match &e.item {
                ChatItem::Warning(w) => Some(w.clone()),
                _ => None,
            })
            .collect()
    }
}

fn ctx(toml: &str) -> (u32, Vec<PrefsIssue>) {
    let loaded = mychess_app::load_preferences(toml);
    (loaded.prefs.assistant.context_tokens, loaded.issues)
}

#[test]
fn context_preference_edges() {
    // Absent: default, no issue.
    let (n, issues) = ctx("[assistant]\nmodel = \"m\"\n");
    assert_eq!(n, 16_384);
    assert!(issues.is_empty(), "{issues:?}");
    let (n, _) = ctx("");
    assert_eq!(n, 16_384);
    // Exact limits are kept without remark.
    for v in [2048, 262_144] {
        let (n, issues) = ctx(&format!("[assistant]\ncontext_tokens = {v}\n"));
        assert_eq!(n, v);
        assert!(issues.is_empty(), "{v}: {issues:?}");
    }
    // Out of range: clamped with a remark.
    for (v, want) in [
        ("2047", 2048),
        ("0", 2048),
        ("-1", 2048),
        ("262145", 262_144),
        ("99999999999", 262_144),
    ] {
        let (n, issues) = ctx(&format!("[assistant]\ncontext_tokens = {v}\n"));
        assert_eq!(n, want, "{v}");
        assert!(
            issues
                .iter()
                .any(|i| matches!(i, PrefsIssue::Clamped { .. })),
            "{v}: {issues:?}"
        );
    }
    // Wrong types: default plus an invalid-value remark.
    for v in ["true", "\"big\"", "[1]", "{ a = 1 }", "1.5"] {
        let (n, issues) = ctx(&format!("[assistant]\ncontext_tokens = {v}\n"));
        assert_eq!(n, 16_384, "{v}");
        assert!(
            issues
                .iter()
                .any(|i| matches!(i, PrefsIssue::InvalidValue { .. })),
            "{v}: {issues:?}"
        );
    }
}

#[test]
fn v1_migration_only_touches_the_ollama_preset() {
    for preset in ["lm_studio", "openai", "openrouter", "anthropic", "custom"] {
        for url in ["http://localhost:11434/v1", "http://localhost:11434/v1/"] {
            let loaded = mychess_app::load_preferences(&format!(
                "[assistant]\npreset = \"{preset}\"\nbase_url = \"{url}\"\n"
            ));
            assert_eq!(loaded.prefs.assistant.base_url, url, "{preset}");
            assert!(
                !loaded
                    .issues
                    .iter()
                    .any(|i| matches!(i, PrefsIssue::Migrated { .. })),
                "{preset}: {:?}",
                loaded.issues
            );
        }
    }
    // A path that merely contains v1 is left alone for Ollama too.
    let loaded = mychess_app::load_preferences(
        "[assistant]\npreset = \"ollama\"\nbase_url = \"http://host/v10\"\n",
    );
    assert_eq!(loaded.prefs.assistant.base_url, "http://host/v10");
    // The migrated address is stable: a second load changes nothing.
    let first = mychess_app::load_preferences(
        "[assistant]\npreset = \"ollama\"\nbase_url = \"http://h:11434/v1\"\n",
    );
    let text = mychess_app::render_preferences(&first.prefs);
    let second = mychess_app::load_preferences(&text);
    assert_eq!(second.prefs.assistant.base_url, "http://h:11434");
    assert!(
        !second
            .issues
            .iter()
            .any(|i| matches!(i, PrefsIssue::Migrated { .. }))
    );
}

#[tokio::test]
async fn the_context_is_not_sent_to_an_openai_compatible_preset() {
    let mut rig = Rig::new().await;
    let url = rig.fake.base_url_v1();
    rig.prefs(|p| {
        p.preset = AssistantPreset::LmStudio;
        p.base_url = url;
        p.context_tokens = 65_536;
    });
    rig.fake
        .enqueue("POST", "/v1/chat/completions", Reply::openai_text("ok"));
    rig.send("hi").await;
    let sent = rig.fake.requests_for("POST", "/v1/chat/completions");
    assert_eq!(sent.len(), 1);
    assert!(!sent[0].json().to_string().contains("num_ctx"));
    assert!(rig.fake.requests_for("POST", "/api/show").is_empty());
    assert!(rig.fake.requests_for("POST", CHAT).is_empty());
}

async fn cut_with(max_tokens: u32, message: Value, tokens: (u64, u64)) -> Vec<AssistantWarning> {
    let mut rig = Rig::new().await;
    rig.prefs(|p| p.max_tokens = max_tokens);
    rig.fake.enqueue(
        "POST",
        CHAT,
        Reply::ollama_message(&message, "length", tokens),
    );
    rig.send("a").await;
    rig.warnings()
}

#[tokio::test]
async fn context_full_decision_boundaries() {
    let msg = || json!({"role": "assistant", "content": "cut"});
    // half = 500 for max_tokens 1000.
    assert_eq!(
        cut_with(1000, msg(), (10, 499)).await,
        vec![AssistantWarning::ContextFull]
    );
    assert_eq!(
        cut_with(1000, msg(), (10, 500)).await,
        vec![AssistantWarning::Truncated],
        "output == max/2 is an ordinary cut"
    );
    assert_eq!(
        cut_with(1000, msg(), (10, 501)).await,
        vec![AssistantWarning::Truncated]
    );
    assert_eq!(
        cut_with(1000, msg(), (10, 1)).await,
        vec![AssistantWarning::ContextFull]
    );
    // Output 0 (eval_count zero): no context remark.
    assert_eq!(
        cut_with(1000, msg(), (10, 0)).await,
        vec![AssistantWarning::Truncated]
    );
    // Odd max_tokens: 1001 / 2 = 500 (integer division).
    assert_eq!(
        cut_with(1001, msg(), (10, 500)).await,
        vec![AssistantWarning::Truncated]
    );
    assert_eq!(
        cut_with(1001, msg(), (10, 499)).await,
        vec![AssistantWarning::ContextFull]
    );
}

#[tokio::test]
async fn a_missing_eval_count_gives_an_ordinary_cut_and_a_normal_stop_gives_none() {
    let mut rig = Rig::new().await;
    rig.fake.enqueue(
        "POST",
        CHAT,
        Reply::json(
            200,
            &json!({"message": {"role": "assistant", "content": "cut"}, "done_reason": "length"}),
        ),
    );
    rig.send("a").await;
    assert_eq!(rig.warnings(), vec![AssistantWarning::Truncated]);
    rig.fake.enqueue("POST", CHAT, Reply::ollama_text("fine"));
    rig.send("b").await;
    assert_eq!(rig.warnings(), vec![AssistantWarning::Truncated]);
}

#[tokio::test]
async fn real_wire_format_runs_the_tool_loop_with_the_given_id() {
    let mut rig = Rig::new().await;
    rig.fake.enqueue(
        "POST",
        CHAT,
        Reply::json(
            200,
            &json!({"done_reason": "stop", "message": {"role": "assistant", "content": "",
                "thinking": "validate",
                "tool_calls": [{"id": "call_vrj85rse", "function": {"index": 0,
                    "name": "moves_validate", "arguments": {"moves": ["e4"]}}}]},
                "prompt_eval_count": 78, "eval_count": 226}),
        ),
    );
    rig.fake
        .enqueue("POST", CHAT, Reply::ollama_text("The move e4 is valid."));
    rig.send("is e4 valid?").await;
    let view = rig.app.assistant_view();
    assert_eq!(view.status, AssistantStatus::Idle);
    assert!(rig.warnings().is_empty());
    let requests = rig.requests();
    assert_eq!(requests.len(), 2);
    let m = requests[1]["messages"].as_array().expect("messages");
    let assistant = m
        .iter()
        .find(|x| x["role"] == "assistant")
        .expect("assistant");
    assert!(assistant.get("thinking").is_none());
    assert_eq!(assistant["tool_calls"][0]["id"], "call_vrj85rse");
    let tool = m.iter().find(|x| x["role"] == "tool").expect("tool");
    assert_eq!(tool["tool_name"], "moves_validate");
}
