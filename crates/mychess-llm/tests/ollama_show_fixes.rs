//! M10-3g review fixes (D5046): the `/api/show` query is bounded and only
//! definitive answers are remembered; `tool_name` follows the position.

#![allow(clippy::unwrap_used, clippy::needless_pass_by_value)]

mod common;

use std::time::Duration;

use common::{fake, request, user};
use mychess_llm::testing::{FakeLlm, Reply};
use mychess_llm::{
    AssistantTurn, Client, ClientOptions, Endpoint, ProviderKind, ToolCall, ToolResult, Turn,
};
use serde_json::json;
use tokio::time::Instant;

const CHAT: &str = "/api/chat";
const SHOW: &str = "/api/show";

fn client(fake: &FakeLlm) -> Client {
    Client::new(
        Endpoint::new(ProviderKind::Ollama, fake.base_url(), "gemma:latest", None),
        ClientOptions::default(),
    )
    .expect("client")
}

#[test]
fn show_timeout_defaults_to_ten_seconds() {
    assert_eq!(
        ClientOptions::default().show_timeout,
        Duration::from_secs(10)
    );
}

#[tokio::test(start_paused = true)]
async fn slow_show_does_not_delay_the_chat_beyond_the_show_timeout() {
    let fake = fake().await;
    fake.enqueue(
        "POST",
        SHOW,
        Reply::ollama_show("gemma3", 8192).delay(Duration::from_secs(300)),
    );
    fake.fallback("POST", CHAT, Reply::ollama_text("x"));
    let client = client(&fake);
    let turns = [user("Hi")];
    let mut req = request(&turns, &[]);
    req.options.ollama_num_ctx = Some(32_768);
    let started = Instant::now();
    client.chat(&req).await.unwrap();
    let waited = started.elapsed();
    assert!(waited < Duration::from_secs(12), "waited {waited:?}");
    let sent = fake.requests_for("POST", CHAT);
    assert_eq!(sent[0].json()["options"]["num_ctx"], 32_768);
}

#[tokio::test]
async fn transient_show_failure_is_retried_on_the_next_chat() {
    let fake = fake().await;
    fake.enqueue("POST", SHOW, Reply::ollama_error(503, "busy"));
    fake.enqueue("POST", SHOW, Reply::ollama_show("gemma3", 8192));
    fake.fallback("POST", CHAT, Reply::ollama_text("x"));
    let client = client(&fake);
    let turns = [user("Hi")];
    let mut req = request(&turns, &[]);
    req.options.ollama_num_ctx = Some(32_768);
    client.chat(&req).await.unwrap();
    client.chat(&req).await.unwrap();
    client.chat(&req).await.unwrap();
    let sent = fake.requests_for("POST", CHAT);
    assert_eq!(sent[0].json()["options"]["num_ctx"], 32_768);
    assert_eq!(sent[1].json()["options"]["num_ctx"], 8192);
    assert_eq!(sent[2].json()["options"]["num_ctx"], 8192);
    // The answer was stored after the second query.
    assert_eq!(fake.requests_for("POST", SHOW).len(), 2);
}

#[tokio::test]
async fn show_without_context_length_is_remembered_as_unknown() {
    let fake = fake().await;
    fake.enqueue("POST", SHOW, Reply::json(200, &json!({"model_info": {}})));
    fake.fallback("POST", CHAT, Reply::ollama_text("x"));
    let client = client(&fake);
    let turns = [user("Hi")];
    let mut req = request(&turns, &[]);
    req.options.ollama_num_ctx = Some(32_768);
    client.chat(&req).await.unwrap();
    client.chat(&req).await.unwrap();
    assert_eq!(fake.requests_for("POST", SHOW).len(), 1);
    let sent = fake.requests_for("POST", CHAT);
    assert_eq!(sent[1].json()["options"]["num_ctx"], 32_768);
}

#[tokio::test]
async fn duplicate_call_ids_get_the_tool_name_by_position() {
    let fake = fake().await;
    fake.fallback("POST", CHAT, Reply::ollama_text("ok"));
    let client = client(&fake);
    let assistant = AssistantTurn {
        text: String::new(),
        tool_calls: vec![
            ToolCall::new("dup", "alpha", json!({})),
            ToolCall::new("dup", "beta", json!({})),
        ],
        native: json!({"role": "assistant", "content": "", "tool_calls": [
            {"id": "dup", "function": {"name": "alpha", "arguments": {}}},
            {"id": "dup", "function": {"name": "beta", "arguments": {}}},
        ]}),
    };
    let result = |content: &str| ToolResult {
        call_id: "dup".to_owned(),
        content: content.to_owned(),
        is_error: false,
    };
    let turns = vec![
        user("go"),
        Turn::Assistant(assistant),
        Turn::ToolResults(vec![result("ra"), result("rb")]),
    ];
    client.chat(&request(&turns, &[])).await.unwrap();
    let body = fake.requests_for("POST", CHAT)[0].json();
    let m = body["messages"].as_array().unwrap();
    assert_eq!(
        (m[3]["tool_name"].as_str(), m[3]["content"].as_str()),
        (Some("alpha"), Some("ra"))
    );
    assert_eq!(
        (m[4]["tool_name"].as_str(), m[4]["content"].as_str()),
        (Some("beta"), Some("rb"))
    );
}
