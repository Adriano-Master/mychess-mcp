#![allow(clippy::assert_is_empty)]
//! The assistant uses the engine tools (spec M10-3 section 11.3, D5008-D5010):
//! one round of the loop with `engine_analyze`, Cancel during the search and
//! the end of the pool on quit. Fake LLM server and scripted engine; no real
//! network or process.

use std::collections::VecDeque;
use std::sync::Arc;
use std::time::Duration;

use mychess_app::assistant::{
    AssistantHandle, AssistantMessage as A, AssistantPrefs, AssistantPreset, ChatItem,
};
use mychess_app::engines::EngineDraft;
use mychess_app::llm_tools::EnginePool;
use mychess_app::{AppState, Effect, Message, perform, update};
use mychess_engine::EngineConfig;
use mychess_engine::testing::ScriptedEngine;
use mychess_llm::ClientOptions;
use mychess_llm::testing::{FakeLlm, Reply};
use mychess_online::MemoryStore;
use serde_json::{Value, json};

const CHAT: &str = "/v1/chat/completions";

struct Rig {
    app: AppState,
    fake: FakeLlm,
    pool: EnginePool,
    scripted: ScriptedEngine,
}

impl Rig {
    async fn new() -> Rig {
        let fake = FakeLlm::start().await.expect("fake server");
        let scripted = ScriptedEngine::builder().name("FakeFish").build();
        let engine = scripted.clone();
        let pool = EnginePool::with_launcher(Arc::new(move |config: EngineConfig| {
            let engine = engine.clone();
            Box::pin(async move { engine.start(config).await })
        }));
        let handle = AssistantHandle::with_stores_and_pool(
            Arc::new(MemoryStore::new()),
            None,
            ClientOptions::default(),
            pool.clone(),
        );
        let mut app = AppState::default();
        app.set_assistant_handle(handle);
        // The program is never run (the pool starts the scripted engine) but
        // it must exist for the engine to count as available.
        let program = std::env::current_exe().expect("test executable");
        app.engines
            .add(EngineDraft::new("Fake", program))
            .expect("engine");
        let mut prefs = AssistantPrefs::for_preset(AssistantPreset::Custom);
        prefs.base_url = fake.base_url_v1();
        "test-model".clone_into(&mut prefs.model);
        drop(update(&mut app, A::SetPrefs(Box::new(prefs)).into()));
        Rig {
            app,
            fake,
            pool,
            scripted,
        }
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
}

fn tool_reply(arguments: &Value) -> Reply {
    let call = json!({"id": "c1", "type": "function",
        "function": {"name": "engine_analyze", "arguments": arguments.to_string()}});
    Reply::openai_message(
        &json!({"role": "assistant", "content": null, "tool_calls": [call]}),
        "tool_calls",
        (20, 7),
    )
}

#[tokio::test]
async fn a_round_with_engine_analyze_gives_the_lines_to_the_model() {
    let mut rig = Rig::new().await;
    rig.fake
        .enqueue("POST", CHAT, tool_reply(&json!({"depth": 2, "multipv": 1})));
    rig.fake
        .enqueue("POST", CHAT, Reply::openai_text("White is fine."));
    rig.run(A::Send("evaluate the start".to_owned())).await;
    let requests = rig.fake.requests_for("POST", CHAT);
    assert_eq!(requests.len(), 2);
    let names: Vec<String> = requests[0].json()["tools"]
        .as_array()
        .expect("tools")
        .iter()
        .map(|t| t["function"]["name"].as_str().expect("name").to_owned())
        .collect();
    assert!(
        names.contains(&"engine_analyze".to_owned()) && names.contains(&"engine_list".to_owned())
    );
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
    assert_eq!(result["engine"]["name"], "FakeFish");
    assert_eq!(result["lines"].as_array().expect("lines").len(), 1);
    let items: Vec<ChatItem> = rig
        .app
        .assistant_view()
        .items
        .iter()
        .map(|e| e.item.clone())
        .collect();
    assert!(items.contains(&ChatItem::Assistant("White is fine.".to_owned())));
    assert_eq!(rig.pool.alive_count(), 1);
}

#[tokio::test]
async fn cancel_aborts_the_search_and_the_engine_gets_a_stop() {
    let mut rig = Rig::new().await;
    rig.fake
        .enqueue("POST", CHAT, tool_reply(&json!({"seconds": 25})));
    let effects = update(&mut rig.app, A::Send("deep please".to_owned()).into());
    let chat = effects
        .into_iter()
        .find(|e| matches!(e, Effect::Assistant(_)))
        .expect("chat");
    let answer = perform(chat).await;
    let tools = update(&mut rig.app, answer)
        .into_iter()
        .find(|e| matches!(e, Effect::Assistant(_)))
        .expect("tools effect");
    let task = tokio::spawn(perform(tools));
    // Wait until the engine is searching.
    for _ in 0..200 {
        if rig.scripted.received().iter().any(|l| l.starts_with("go")) {
            break;
        }
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    assert!(rig.scripted.received().iter().any(|l| l.starts_with("go")));
    drop(update(&mut rig.app, A::Cancel.into()));
    let answer = tokio::time::timeout(Duration::from_secs(5), task)
        .await
        .expect("the search was aborted")
        .expect("no panic");
    drop(update(&mut rig.app, answer));
    for _ in 0..200 {
        if rig.scripted.received().iter().any(|l| l == "stop") {
            break;
        }
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    assert!(rig.scripted.received().iter().any(|l| l == "stop"));
}

#[tokio::test]
async fn quit_ends_the_engines_of_the_assistant() {
    let mut rig = Rig::new().await;
    rig.fake
        .enqueue("POST", CHAT, tool_reply(&json!({"depth": 1})));
    rig.fake.enqueue("POST", CHAT, Reply::openai_text("ok"));
    rig.run(A::Send("go".to_owned())).await;
    assert_eq!(rig.pool.alive_count(), 1);
    let effects = update(&mut rig.app, Message::Quit);
    let stop = effects
        .into_iter()
        .find(|e| matches!(e, Effect::Assistant(_)))
        .expect("the pool is stopped");
    drop(perform(stop).await);
    assert_eq!(rig.pool.alive_count(), 0);
}

#[tokio::test]
async fn the_engine_preference_is_read_tolerantly() {
    let text = "[assistant]\nengine = \"Fake\"\n";
    let loaded = mychess_app::load_preferences(text);
    assert_eq!(loaded.prefs.assistant.engine, "Fake");
    let bad = mychess_app::load_preferences("[assistant]\nengine = 5\n");
    assert_eq!(bad.prefs.assistant.engine, "");
    assert!(!bad.issues.is_empty());
    let rendered = mychess_app::render_preferences(&loaded.prefs);
    assert!(rendered.contains("engine = \"Fake\""));
}
