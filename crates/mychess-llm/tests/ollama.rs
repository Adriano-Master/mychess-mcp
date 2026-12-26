//! Native Ollama adapter against the fake server (spec 13, D5060-D5063).

#![allow(clippy::needless_pass_by_value, clippy::assert_is_empty)]

mod common;

use common::{fake, request, tool_defs, user};
use mychess_llm::testing::{FakeLlm, Reply};
use mychess_llm::{
    AssistantTurn, Client, ClientOptions, Endpoint, Error, HttpErrorKind, ProviderKind, StopReason,
    ToolCall, ToolResult, Turn,
};
use pretty_assertions::assert_eq;
use serde_json::{Value, json};

const CHAT: &str = "/api/chat";
const SHOW: &str = "/api/show";

fn client(fake: &FakeLlm) -> Client {
    Client::new(
        Endpoint::new(ProviderKind::Ollama, fake.base_url(), "gemma:latest", None),
        ClientOptions::default(),
    )
    .expect("client")
}

fn call(id: Option<&str>, name: &str, arguments: Value) -> Value {
    let mut c = json!({"function": {"name": name, "arguments": arguments}});
    if let Some(id) = id {
        c["id"] = json!(id);
    }
    c
}

fn with_calls(calls: Vec<Value>) -> Value {
    json!({"role": "assistant", "content": "", "tool_calls": calls})
}

#[tokio::test]
async fn sends_options_without_sampling_fields() {
    let fake = fake().await;
    fake.enqueue("POST", CHAT, Reply::ollama_text("hello"));
    let client = client(&fake);
    let turns = [user("Hi")];
    let tools = tool_defs();
    let mut req = request(&turns, &tools);
    req.max_tokens = 777;
    req.options.ollama_num_ctx = Some(8192);
    let response = client.chat(&req).await.unwrap();
    assert_eq!(response.turn.text, "hello");
    assert_eq!(response.stop, StopReason::EndTurn);
    assert_eq!(
        (response.usage.input_tokens, response.usage.output_tokens),
        (10, 5)
    );
    let sent = &fake.requests_for("POST", CHAT)[0];
    assert_eq!(
        sent.json(),
        json!({
            "model": "gemma:latest",
            "messages": [
                {"role": "system", "content": "You are a chess assistant."},
                {"role": "user", "content": "Hi"},
            ],
            "tools": [{"type": "function", "function": {
                "name": "position_describe",
                "description": "Describes a position.",
                "parameters": tools[0].input_schema,
            }}],
            "stream": false,
            "options": {"num_ctx": 8192, "num_predict": 777},
        })
    );
    assert!(sent.header("authorization").is_none());
}

#[tokio::test]
async fn omits_num_ctx_when_not_configured() {
    let fake = fake().await;
    fake.enqueue("POST", CHAT, Reply::ollama_text("x"));
    let turns = [user("Hi")];
    client(&fake).chat(&request(&turns, &[])).await.unwrap();
    let sent = fake.requests_for("POST", CHAT)[0].json();
    assert_eq!(sent["options"], json!({"num_predict": 16_000}));
    assert!(sent.get("tools").is_none());
    assert!(fake.requests_for("POST", SHOW).is_empty());
}

#[tokio::test]
async fn maps_done_reason() {
    for (reason, expected) in [
        ("stop", StopReason::EndTurn),
        ("length", StopReason::MaxTokens),
        ("load", StopReason::Other("load".to_owned())),
    ] {
        let fake = fake().await;
        let message = json!({"role": "assistant", "content": "x"});
        fake.enqueue(
            "POST",
            CHAT,
            Reply::ollama_message(&message, reason, (3, 4)),
        );
        let turns = [user("Hi")];
        let r = client(&fake).chat(&request(&turns, &[])).await.unwrap();
        assert_eq!(r.stop, expected, "{reason}");
    }
}

#[tokio::test]
async fn tool_calls_with_object_text_and_invalid_arguments() {
    let fake = fake().await;
    let message = with_calls(vec![
        call(None, "a", json!({"fen": "x"})),
        call(None, "b", json!("{\"n\": 2}")),
        call(None, "c", json!("not json")),
        call(None, "d", json!("[1]")),
        call(None, "e", Value::Null),
    ]);
    fake.enqueue(
        "POST",
        CHAT,
        Reply::ollama_message(&message, "stop", (1, 1)),
    );
    let turns = [user("Hi")];
    let r = client(&fake).chat(&request(&turns, &[])).await.unwrap();
    assert_eq!(r.stop, StopReason::ToolUse);
    let calls = &r.turn.tool_calls;
    assert_eq!(calls.len(), 5);
    assert_eq!(calls[0].arguments, json!({"fen": "x"}));
    assert_eq!(calls[1].arguments, json!({"n": 2}));
    assert!(calls[1].invalid_arguments.is_none());
    assert!(calls[2].invalid_arguments.is_some());
    assert!(calls[3].invalid_arguments.is_some());
    assert_eq!(calls[4].arguments, json!({}));
    assert!(calls[4].invalid_arguments.is_none());
    // The resent message only holds objects.
    for c in r.turn.native["tool_calls"].as_array().unwrap() {
        assert!(c["function"]["arguments"].is_object());
    }
}

#[tokio::test]
async fn generated_ids_skip_server_ids_and_are_written_to_native() {
    let fake = fake().await;
    let message = with_calls(vec![
        call(None, "a", json!({})),
        call(Some("call_1"), "b", json!({})),
        call(None, "c", json!({})),
    ]);
    fake.enqueue(
        "POST",
        CHAT,
        Reply::ollama_message(&message, "stop", (1, 1)),
    );
    let turns = [user("Hi")];
    let r = client(&fake).chat(&request(&turns, &[])).await.unwrap();
    let ids: Vec<&str> = r.turn.tool_calls.iter().map(|c| c.id.as_str()).collect();
    assert_eq!(ids, ["call_2", "call_1", "call_3"]);
    let native: Vec<&str> = r.turn.native["tool_calls"]
        .as_array()
        .unwrap()
        .iter()
        .map(|c| c["id"].as_str().unwrap())
        .collect();
    assert_eq!(native, ids);
}

#[tokio::test]
async fn resends_native_with_tool_results_in_order_and_without_thinking() {
    let fake = fake().await;
    fake.enqueue("POST", CHAT, Reply::ollama_text("done"));
    let native = json!({
        "role": "assistant", "content": "", "thinking": "SECRET REASONING",
        "tool_calls": [
            {"id": "call_1", "function": {"name": "first", "arguments": {}}},
            {"id": "call_2", "function": {"name": "second", "arguments": {"a": 1}}},
        ],
    });
    let turns = vec![
        user("Hi"),
        Turn::Assistant(AssistantTurn {
            text: String::new(),
            tool_calls: vec![
                ToolCall::new("call_1", "first", json!({})),
                ToolCall::new("call_2", "second", json!({"a": 1})),
            ],
            native,
        }),
        Turn::ToolResults(vec![
            ToolResult {
                call_id: "call_1".to_owned(),
                content: "r1".to_owned(),
                is_error: false,
            },
            ToolResult {
                call_id: "call_2".to_owned(),
                content: "r2".to_owned(),
                is_error: true,
            },
        ]),
    ];
    client(&fake).chat(&request(&turns, &[])).await.unwrap();
    let body = fake.requests_for("POST", CHAT)[0].json();
    let messages = body["messages"].as_array().unwrap();
    assert_eq!(messages.len(), 5);
    assert!(messages[2].get("thinking").is_none());
    assert_eq!(
        messages[2]["tool_calls"][1]["function"]["arguments"],
        json!({"a": 1})
    );
    assert_eq!(
        messages[3],
        json!({"role": "tool", "content": "r1", "tool_name": "first"})
    );
    assert_eq!(
        messages[4],
        json!({"role": "tool", "content": "r2", "tool_name": "second"})
    );
    assert!(!body.to_string().contains("SECRET REASONING"));
}

#[tokio::test]
async fn thinking_only_answer_is_an_empty_turn() {
    let fake = fake().await;
    let message = json!({"role": "assistant", "content": "", "thinking": "hmm"});
    fake.enqueue(
        "POST",
        CHAT,
        Reply::ollama_message(&message, "stop", (1, 1)),
    );
    let turns = [user("Hi")];
    let r = client(&fake).chat(&request(&turns, &[])).await.unwrap();
    assert!(r.turn.is_empty());
}

#[tokio::test]
async fn context_is_capped_at_the_model_maximum() {
    let fake = fake().await;
    fake.enqueue("POST", SHOW, Reply::ollama_show("gemma3", 8192));
    fake.fallback("POST", CHAT, Reply::ollama_text("x"));
    let client = client(&fake);
    let turns = [user("Hi")];
    let mut req = request(&turns, &[]);
    req.options.ollama_num_ctx = Some(32_768);
    client.chat(&req).await.unwrap();
    req.options.ollama_num_ctx = Some(4096);
    client.chat(&req).await.unwrap();
    let sent = fake.requests_for("POST", CHAT);
    assert_eq!(sent[0].json()["options"]["num_ctx"], 8192);
    assert_eq!(sent[1].json()["options"]["num_ctx"], 4096);
    // Asked once per client.
    let shows = fake.requests_for("POST", SHOW);
    assert_eq!(shows.len(), 1);
    assert_eq!(shows[0].json(), json!({"model": "gemma:latest"}));
}

#[tokio::test]
async fn failed_show_does_not_stop_the_chat() {
    let fake = fake().await;
    fake.enqueue("POST", SHOW, Reply::ollama_error(500, "boom"));
    fake.fallback("POST", CHAT, Reply::ollama_text("x"));
    let client = client(&fake);
    let turns = [user("Hi")];
    let mut req = request(&turns, &[]);
    req.options.ollama_num_ctx = Some(32_768);
    assert!(client.chat(&req).await.is_ok());
    assert!(client.chat(&req).await.is_ok());
    let sent = fake.requests_for("POST", CHAT);
    assert_eq!(sent[0].json()["options"]["num_ctx"], 32_768);
    // A 5xx is not definitive: the second chat asks again (D5046).
    assert_eq!(fake.requests_for("POST", SHOW).len(), 2);
}

#[tokio::test]
async fn error_object_message_is_reported() {
    let fake = fake().await;
    fake.enqueue(
        "POST",
        CHAT,
        Reply::ollama_error(404, "model 'x' not found"),
    );
    let turns = [user("Hi")];
    let e = client(&fake).chat(&request(&turns, &[])).await.unwrap_err();
    assert_eq!(
        e,
        Error::Http {
            status: 404,
            kind: HttpErrorKind::NotFound,
            message: "model 'x' not found".to_owned(),
        }
    );
}

#[tokio::test]
async fn lists_models_from_tags() {
    let fake = fake().await;
    fake.enqueue(
        "GET",
        "/api/tags",
        Reply::ollama_tags(&["b:latest", "a:7b", "a:7b"]),
    );
    let models = client(&fake).list_models().await.unwrap();
    assert_eq!(models, ["a:7b", "b:latest"]);
}

#[tokio::test]
async fn answer_without_message_is_invalid() {
    let fake = fake().await;
    fake.enqueue("POST", CHAT, Reply::json(200, &json!({"done": true})));
    let turns = [user("Hi")];
    let e = client(&fake).chat(&request(&turns, &[])).await.unwrap_err();
    assert!(matches!(e, Error::InvalidResponse { .. }), "{e:?}");
}
