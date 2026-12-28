#![allow(
    clippy::assert_is_empty,
    clippy::large_futures, // the online rig owns the whole `AppState` across awaits
    clippy::unwrap_used,
    clippy::expect_used
)]
//! The assistant and the engine tools (spec M10-3 section 11.3, D5008-D5012),
//! gaps of the first suite: the online lock during a search, and the
//! `[assistant] engine` preference choosing (or not) the engine of the tools.

use crate::m8_3_common;
use std::collections::VecDeque;
use std::sync::{Arc, Mutex, PoisonError};
use std::time::Duration;

use m8_3_common::Rig as Online;
use mychess_app::assistant::{
    AssistantHandle, AssistantMessage as A, AssistantPrefs, AssistantPreset, AssistantWarning,
    ChatItem,
};
use mychess_app::engines::EngineDraft;
use mychess_app::llm_tools::{EnginePool, ErrorCode};
use mychess_app::{AppState, Effect, Message, perform, update};
use mychess_engine::EngineConfig;
use mychess_engine::testing::ScriptedEngine;
use mychess_llm::ClientOptions;
use mychess_llm::testing::{FakeLlm, Reply};
use mychess_online::MemoryStore;
use serde_json::{Value, json};

const CHAT: &str = "/v1/chat/completions";

fn tool_reply(arguments: &Value) -> Reply {
    let call = json!({"id": "c1", "type": "function",
        "function": {"name": "engine_analyze", "arguments": arguments.to_string()}});
    Reply::openai_message(
        &json!({"role": "assistant", "content": null, "tool_calls": [call]}),
        "tool_calls",
        (20, 7),
    )
}

fn items_of(app: &AppState) -> Vec<ChatItem> {
    app.assistant_view()
        .items
        .iter()
        .map(|e| e.item.clone())
        .collect()
}

fn first_assistant(effects: Vec<Effect>) -> Effect {
    effects
        .into_iter()
        .find(|e| matches!(e, Effect::Assistant(_)))
        .expect("an assistant effect")
}

fn pool_of(scripted: &ScriptedEngine, launched: &Arc<Mutex<Vec<String>>>) -> EnginePool {
    let engine = scripted.clone();
    let names = Arc::clone(launched);
    EnginePool::with_launcher(Arc::new(move |config: EngineConfig| {
        names
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .push(config.name.clone());
        let engine = engine.clone();
        Box::pin(async move { engine.start(config).await })
    }))
}

fn point_at(app: &mut AppState, fake: &FakeLlm, engine: &str) {
    let mut prefs = AssistantPrefs::for_preset(AssistantPreset::Custom);
    prefs.base_url = fake.base_url_v1();
    "test-model".clone_into(&mut prefs.model);
    engine.clone_into(&mut prefs.engine);
    drop(update(app, A::SetPrefs(Box::new(prefs)).into()));
}

#[tokio::test]
async fn an_online_game_during_an_engine_search_ends_the_pool_and_keeps_the_conversation() {
    let fake = FakeLlm::start().await.expect("fake llm");
    let scripted = ScriptedEngine::builder().name("FakeFish").build();
    let launched = Arc::default();
    let pool = pool_of(&scripted, &launched);
    let handle = AssistantHandle::with_stores_and_pool(
        Arc::new(MemoryStore::new()),
        None,
        ClientOptions::default(),
        pool.clone(),
    );
    let mut online = Online::new(1).await;
    online.state.set_assistant_handle(handle.clone());
    let program = std::env::current_exe().expect("test executable");
    online
        .state
        .engines
        .add(EngineDraft::new("Fake", program))
        .expect("engine");
    point_at(&mut online.state, &fake, "");

    fake.enqueue("POST", CHAT, tool_reply(&json!({"seconds": 25})));
    let chat = first_assistant(update(&mut online.state, A::Send("deep".to_owned()).into()));
    let answer = perform(chat).await;
    let tools = first_assistant(update(&mut online.state, answer));
    let task = tokio::spawn(perform(tools));
    for _ in 0..300 {
        if scripted.received().iter().any(|l| l.starts_with("go")) {
            break;
        }
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    assert!(scripted.received().iter().any(|l| l.starts_with("go")));
    assert_eq!(pool.alive_count(), 1);

    // The game starts: the lock cancels the search and ends the pool.
    online.start_game().await;
    assert!(online.lock());
    let answer = tokio::time::timeout(Duration::from_secs(5), task)
        .await
        .expect("the search was aborted")
        .expect("no panic");
    drop(update(&mut online.state, answer));
    for _ in 0..300 {
        if pool.alive_count() == 0 && scripted.received().iter().any(|l| l == "quit") {
            break;
        }
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    assert_eq!(pool.alive_count(), 0, "the engine of the assistant ended");
    assert!(
        scripted
            .received()
            .iter()
            .any(|l| l == "quit" || l == "stop"),
        "{:?}",
        scripted.received()
    );
    let items = items_of(&online.state);
    assert!(items.contains(&ChatItem::User("deep".to_owned())));
    assert!(
        items
            .iter()
            .any(|i| matches!(i, ChatItem::Warning(AssistantWarning::Cancelled)))
            || items.iter().any(|i| matches!(
                i,
                ChatItem::Tool(t) if t.code == Some(ErrorCode::Cancelled)
            )),
        "the cancellation is shown: {items:?}"
    );
    assert!(!handle.request_in_flight());
}

struct Pref {
    app: AppState,
    fake: FakeLlm,
    launched: Arc<Mutex<Vec<String>>>,
}

impl Pref {
    async fn new(engine_pref: &str) -> Pref {
        let fake = FakeLlm::start().await.expect("fake llm");
        let scripted = ScriptedEngine::builder().name("FakeFish").build();
        let launched = Arc::default();
        let handle = AssistantHandle::with_stores_and_pool(
            Arc::new(MemoryStore::new()),
            None,
            ClientOptions::default(),
            pool_of(&scripted, &launched),
        );
        let mut app = AppState::default();
        app.set_assistant_handle(handle);
        let program = std::env::current_exe().expect("test executable");
        for name in ["Alpha", "Beta"] {
            app.engines
                .add(EngineDraft::new(name, program.clone()))
                .expect("engine");
        }
        point_at(&mut app, &fake, engine_pref);
        Pref {
            app,
            fake,
            launched,
        }
    }

    async fn analyze(&mut self, arguments: &Value) {
        self.fake.enqueue("POST", CHAT, tool_reply(arguments));
        self.fake.enqueue("POST", CHAT, Reply::openai_text("done"));
        let mut queue: VecDeque<Effect> =
            update(&mut self.app, A::Send("go".to_owned()).into()).into();
        while let Some(effect) = queue.pop_front() {
            if !matches!(effect, Effect::Assistant(_)) {
                continue;
            }
            let answer: Message = perform(effect).await;
            queue.extend(update(&mut self.app, answer));
        }
    }

    fn launched(&self) -> Vec<String> {
        self.launched
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .clone()
    }
}

#[tokio::test]
async fn the_preference_names_the_engine_used_when_the_model_names_none() {
    let mut rig = Pref::new("beta").await;
    rig.analyze(&json!({"depth": 1, "multipv": 1})).await;
    assert_eq!(rig.launched(), vec!["Beta".to_owned()]);
}

#[tokio::test]
async fn an_unknown_engine_in_the_preference_falls_back_to_a_listed_one() {
    let mut rig = Pref::new("No Such Engine").await;
    rig.analyze(&json!({"depth": 1, "multipv": 1})).await;
    let launched = rig.launched();
    assert_eq!(launched.len(), 1, "{launched:?}");
    assert!(launched[0] == "Alpha" || launched[0] == "Beta");
    let requests = rig.fake.requests_for("POST", CHAT);
    let second = requests[1].json();
    let tool = second["messages"]
        .as_array()
        .expect("messages")
        .iter()
        .find(|m| m["role"] == "tool")
        .expect("tool result")
        .clone();
    let result: Value =
        serde_json::from_str(tool["content"].as_str().expect("text")).expect("json");
    assert!(result.get("lines").is_some(), "{result}");
}

#[tokio::test]
async fn the_model_cannot_name_an_engine_outside_the_list_even_with_a_preference() {
    let mut rig = Pref::new("Alpha").await;
    rig.analyze(&json!({"engine": "/bin/sh", "depth": 1})).await;
    assert!(rig.launched().is_empty());
    let requests = rig.fake.requests_for("POST", CHAT);
    let second = requests[1].json();
    let tool = second["messages"]
        .as_array()
        .expect("messages")
        .iter()
        .find(|m| m["role"] == "tool")
        .expect("tool result")
        .clone();
    let text = tool["content"].as_str().expect("text");
    assert!(text.contains("engine_unavailable"), "{text}");
    assert!(text.contains("Alpha") && text.contains("Beta"), "{text}");
}

#[tokio::test]
async fn invalid_engine_values_in_the_preferences_fall_back_with_an_issue() {
    for bad in [
        "[assistant]\nengine = 5\n",
        "[assistant]\nengine = true\n",
        "[assistant]\nengine = [\"a\", \"b\"]\n",
        "[assistant]\nengine = { name = \"x\" }\n",
    ] {
        let loaded = mychess_app::load_preferences(bad);
        assert_eq!(loaded.prefs.assistant.engine, "", "{bad}");
        assert!(!loaded.issues.is_empty(), "{bad}");
    }
    // A long name is kept or clipped, never a crash, and renders back.
    let long = format!("[assistant]\nengine = \"{}\"\n", "x".repeat(10_000));
    let loaded = mychess_app::load_preferences(&long);
    assert!(loaded.prefs.assistant.engine.len() <= 10_000);
    drop(mychess_app::render_preferences(&loaded.prefs));
}
