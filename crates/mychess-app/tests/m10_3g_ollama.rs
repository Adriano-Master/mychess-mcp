#![allow(clippy::assert_is_empty)]
//! The Ollama preset of the assistant (spec M10-3 section 13, fatia g): the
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

#[test]
fn the_ollama_preset_uses_the_native_address_and_a_16k_context() {
    let d = AssistantPrefs::default();
    assert_eq!(d.preset, AssistantPreset::Ollama);
    assert_eq!(d.base_url, "http://localhost:11434");
    assert_eq!(d.context_tokens, 16_384);
    assert_eq!(d.preset.kind(), mychess_llm::ProviderKind::Ollama);
    assert_eq!(
        AssistantPreset::LmStudio.kind(),
        mychess_llm::ProviderKind::OpenAiCompatible
    );
}

#[tokio::test]
async fn a_tool_loop_runs_on_the_native_api_with_the_context_sent() {
    let mut rig = Rig::new().await;
    rig.fake.enqueue(
        "POST",
        CHAT,
        Reply::ollama_message(
            &json!({"role": "assistant", "content": "", "thinking": "let me look",
                "tool_calls": [{"function": {"name": "position_describe",
                    "arguments": {"fen": "rnbqkbnr/pppppppp/8/8/8/8/PPPPPPPP/RNBQKBNR w KQkq - 0 1"}}}]}),
            "stop",
            (30, 8),
        ),
    );
    rig.fake.enqueue(
        "POST",
        CHAT,
        Reply::ollama_text("It is the start position."),
    );
    rig.send("describe it").await;
    let view = rig.app.assistant_view();
    assert_eq!(view.status, AssistantStatus::Idle);
    assert_eq!((view.tokens.input, view.tokens.output), (40, 13));
    assert!(rig.warnings().is_empty());

    let requests = rig.requests();
    assert_eq!(requests.len(), 2);
    let first = &requests[0];
    assert_eq!(first["model"], "gemma:latest");
    assert_eq!(first["stream"], false);
    assert_eq!(
        first["options"],
        json!({"num_ctx": 16_384, "num_predict": 16_000})
    );
    assert!(first.get("max_tokens").is_none() && first.get("temperature").is_none());
    assert_eq!(first["tools"][0]["type"], "function");

    // The second request resends the call (id generated, no thinking) and the
    // result with the tool name.
    let messages = requests[1]["messages"].as_array().expect("messages");
    let roles: Vec<&str> = messages
        .iter()
        .map(|m| m["role"].as_str().unwrap_or(""))
        .collect();
    assert_eq!(roles, ["system", "user", "assistant", "tool"]);
    assert!(messages[2].get("thinking").is_none());
    assert_eq!(messages[2]["tool_calls"][0]["id"], "call_1");
    assert_eq!(messages[3]["tool_name"], "position_describe");
}

#[tokio::test]
async fn the_configured_context_is_what_is_sent() {
    let mut rig = Rig::new().await;
    rig.prefs(|p| p.context_tokens = 32_768);
    rig.fake.enqueue("POST", CHAT, Reply::ollama_text("ok"));
    rig.send("hi").await;
    assert_eq!(rig.requests()[0]["options"]["num_ctx"], 32_768);
}

#[tokio::test]
async fn the_model_maximum_limits_the_context_sent() {
    let mut rig = Rig::new().await;
    rig.prefs(|p| p.context_tokens = 65_536);
    rig.fake
        .enqueue("POST", "/api/show", Reply::ollama_show("gemma3", 8192));
    rig.fake.enqueue("POST", CHAT, Reply::ollama_text("ok"));
    rig.send("hi").await;
    assert_eq!(rig.requests()[0]["options"]["num_ctx"], 8192);
}

#[tokio::test]
async fn a_cut_far_below_the_limit_on_a_local_server_warns_about_the_context() {
    let mut rig = Rig::new().await;
    rig.fake.enqueue(
        "POST",
        CHAT,
        Reply::ollama_message(
            &json!({"role": "assistant", "content": "cut"}),
            "length",
            (4000, 600),
        ),
    );
    rig.send("a").await;
    // At least half of the limit: the ordinary "cut" remark.
    rig.prefs(|p| p.max_tokens = 1000);
    rig.fake.enqueue(
        "POST",
        CHAT,
        Reply::ollama_message(
            &json!({"role": "assistant", "content": "cut"}),
            "length",
            (100, 600),
        ),
    );
    rig.send("b").await;
    assert_eq!(
        rig.warnings(),
        vec![AssistantWarning::ContextFull, AssistantWarning::Truncated]
    );
}

#[tokio::test]
async fn an_empty_cut_answer_also_warns_about_the_context() {
    let mut rig = Rig::new().await;
    rig.fake.enqueue(
        "POST",
        CHAT,
        Reply::ollama_message(
            &json!({"role": "assistant", "content": "", "thinking": "..."}),
            "length",
            (4000, 50),
        ),
    );
    rig.send("a").await;
    assert_eq!(rig.warnings(), vec![AssistantWarning::ContextFull]);
}

#[test]
fn the_context_preference_is_read_clamped_and_written() {
    let loaded = mychess_app::load_preferences("[assistant]\ncontext_tokens = 100\n");
    assert_eq!(loaded.prefs.assistant.context_tokens, 2048);
    assert!(
        loaded
            .issues
            .iter()
            .any(|i| matches!(i, PrefsIssue::Clamped { .. }))
    );
    let loaded = mychess_app::load_preferences("[assistant]\ncontext_tokens = \"big\"\n");
    assert_eq!(loaded.prefs.assistant.context_tokens, 16_384);
    assert!(
        loaded
            .issues
            .iter()
            .any(|i| matches!(i, PrefsIssue::InvalidValue { .. }))
    );
    let loaded = mychess_app::load_preferences("[assistant]\ncontext_tokens = 262144\n");
    assert_eq!(loaded.prefs.assistant.context_tokens, 262_144);
    let text = mychess_app::render_preferences(&loaded.prefs);
    assert!(text.contains("context_tokens = 262144"), "{text}");
}

#[test]
fn an_old_ollama_address_with_v1_is_migrated_with_a_remark() {
    for old in ["http://localhost:11434/v1", "http://localhost:11434/v1/"] {
        let loaded = mychess_app::load_preferences(&format!(
            "[assistant]\npreset = \"ollama\"\nbase_url = \"{old}\"\nmodel = \"llama3\"\n"
        ));
        assert_eq!(
            loaded.prefs.assistant.base_url, "http://localhost:11434",
            "{old}"
        );
        assert_eq!(loaded.prefs.assistant.model, "llama3");
        assert!(
            loaded.issues.contains(&PrefsIssue::Migrated {
                key: "assistant.base_url".to_owned()
            }),
            "{old}: {:?}",
            loaded.issues
        );
    }
}

#[test]
fn only_the_ollama_preset_is_migrated() {
    let loaded = mychess_app::load_preferences(
        "[assistant]\npreset = \"custom\"\nbase_url = \"http://localhost:11434/v1\"\n",
    );
    assert_eq!(loaded.prefs.assistant.base_url, "http://localhost:11434/v1");
    assert!(loaded.issues.is_empty());
    let loaded = mychess_app::load_preferences(
        "[assistant]\npreset = \"ollama\"\nbase_url = \"http://192.168.0.5:11434\"\n",
    );
    assert_eq!(loaded.prefs.assistant.base_url, "http://192.168.0.5:11434");
    assert!(loaded.issues.is_empty());
}

#[tokio::test]
async fn list_models_uses_the_tags_route() {
    let mut rig = Rig::new().await;
    rig.fake.enqueue(
        "GET",
        "/api/tags",
        Reply::ollama_tags(&["gemma:latest", "llama3:8b"]),
    );
    rig.run(A::ListModels).await;
    assert_eq!(
        rig.app.assistant_view().models,
        ["gemma:latest", "llama3:8b"]
    );
}
