//! OpenAI-compatible adapter against the fake server (spec 4.3 and 4.5).

#![allow(clippy::needless_pass_by_value, clippy::assert_is_empty)]

mod common;

use common::{KEY, fake, openai_client, request, tool_defs, user};
use mychess_llm::testing::Reply;
use mychess_llm::{Error, HttpErrorKind, StopReason, ToolCall, ToolResult, Turn};
use pretty_assertions::assert_eq;
use serde_json::{Value, json};

const CHAT: &str = "/v1/chat/completions";

fn tool_call(id: Value, name: &str, arguments: Value) -> Value {
    let mut call = json!({"type": "function", "function": {"name": name, "arguments": arguments}});
    if !id.is_null() {
        call["id"] = id;
    }
    call
}

fn message_with(calls: Vec<Value>) -> Value {
    json!({"role": "assistant", "content": null, "tool_calls": calls})
}

#[tokio::test]
async fn request_shape_and_bearer_key() {
    let fake = fake().await;
    fake.enqueue("POST", CHAT, Reply::openai_text("hello"));
    let client = openai_client(&fake, Some(KEY));
    let turns = [user("Hi")];
    let tools = tool_defs();
    let response = client.chat(&request(&turns, &tools)).await.unwrap();
    assert_eq!(response.turn.text, "hello");
    assert_eq!(response.stop, StopReason::EndTurn);
    assert_eq!(
        (response.usage.input_tokens, response.usage.output_tokens),
        (10, 5)
    );

    let sent = &fake.requests_for("POST", CHAT)[0];
    assert_eq!(
        sent.header("authorization"),
        Some("Bearer sk-test-secret-key")
    );
    assert_eq!(sent.header("content-type"), Some("application/json"));
    assert_eq!(
        sent.json(),
        json!({
            "model": "local-model",
            "messages": [
                {"role": "system", "content": "You are a chess assistant."},
                {"role": "user", "content": "Hi"},
            ],
            "tools": [{"type": "function", "function": {
                "name": "position_describe",
                "description": "Describes a position.",
                "parameters": tools[0].input_schema,
            }}],
            "max_tokens": 16000,
            "stream": false,
        })
    );
    for forbidden in ["temperature", "top_p", "top_k", "thinking"] {
        assert!(sent.json().get(forbidden).is_none());
    }
}

#[tokio::test]
async fn no_authorization_without_a_key() {
    let fake = fake().await;
    fake.enqueue("POST", CHAT, Reply::openai_text("x"));
    let client = openai_client(&fake, None);
    let turns = [user("Hi")];
    client.chat(&request(&turns, &[])).await.unwrap();
    let sent = &fake.requests_for("POST", CHAT)[0];
    assert_eq!(sent.header("authorization"), None);
    assert!(sent.json().get("tools").is_none());
}

#[tokio::test]
async fn arguments_as_text_and_as_object() {
    let fake = fake().await;
    let message = message_with(vec![
        tool_call(
            json!("c1"),
            "position_describe",
            json!("{\"fen\":\"start\"}"),
        ),
        tool_call(json!("c2"), "position_describe", json!({"fen": "other"})),
        tool_call(json!("c3"), "moves_validate", json!("")),
    ]);
    fake.enqueue(
        "POST",
        CHAT,
        Reply::openai_message(&message, "tool_calls", (1, 1)),
    );
    let client = openai_client(&fake, None);
    let turns = [user("x")];
    let response = client.chat(&request(&turns, &tool_defs())).await.unwrap();
    assert_eq!(response.stop, StopReason::ToolUse);
    assert_eq!(
        response.turn.tool_calls,
        vec![
            ToolCall::new("c1", "position_describe", json!({"fen": "start"})),
            ToolCall::new("c2", "position_describe", json!({"fen": "other"})),
            ToolCall::new("c3", "moves_validate", json!({})),
        ]
    );
    assert_eq!(
        response.turn.native, message,
        "native is the message untouched"
    );
    assert_eq!(response.turn.text, "");
}

#[tokio::test]
async fn invalid_argument_text_is_flagged_not_fatal() {
    let fake = fake().await;
    let message = message_with(vec![
        tool_call(json!("c1"), "position_describe", json!("{not json")),
        tool_call(json!("c2"), "position_describe", json!("[1,2]")),
        tool_call(json!("c3"), "position_describe", json!(42)),
    ]);
    fake.enqueue(
        "POST",
        CHAT,
        Reply::openai_message(&message, "tool_calls", (1, 1)),
    );
    let client = openai_client(&fake, None);
    let turns = [user("x")];
    let calls = client
        .chat(&request(&turns, &[]))
        .await
        .unwrap()
        .turn
        .tool_calls;
    assert_eq!(calls.len(), 3);
    for call in &calls {
        assert_eq!(call.arguments, json!({}));
        assert!(call.invalid_arguments.is_some(), "{call:?}");
    }
    assert!(
        calls[0]
            .invalid_arguments
            .as_deref()
            .unwrap()
            .contains("{not json")
    );
}

#[tokio::test]
async fn missing_ids_are_generated_and_written_into_native() {
    let fake = fake().await;
    let message = message_with(vec![
        tool_call(Value::Null, "a", json!("{}")),
        tool_call(json!(""), "b", json!("{}")),
        tool_call(json!("real"), "c", json!("{}")),
    ]);
    fake.enqueue(
        "POST",
        CHAT,
        Reply::openai_message(&message, "tool_calls", (1, 1)),
    );
    fake.enqueue("POST", CHAT, Reply::openai_text("done"));
    let client = openai_client(&fake, None);
    let mut turns = vec![user("x")];
    let first = client.chat(&request(&turns, &[])).await.unwrap();
    let ids: Vec<&str> = first
        .turn
        .tool_calls
        .iter()
        .map(|c| c.id.as_str())
        .collect();
    assert_eq!(ids, ["call_1", "call_2", "real"]);
    assert_eq!(first.turn.native["tool_calls"][0]["id"], "call_1");
    assert_eq!(first.turn.native["tool_calls"][1]["id"], "call_2");

    turns.push(Turn::Assistant(first.turn.clone()));
    turns.push(Turn::ToolResults(
        ids.iter()
            .map(|id| ToolResult {
                call_id: (*id).into(),
                content: format!("r-{id}"),
                is_error: *id == "call_2",
            })
            .collect(),
    ));
    client.chat(&request(&turns, &[])).await.unwrap();
    let messages = fake.requests_for("POST", CHAT)[1].json()["messages"].clone();
    let messages = messages.as_array().unwrap();
    // system, user, assistant, 3 tool messages (one per result, in order)
    assert_eq!(messages.len(), 6);
    assert_eq!(messages[2], first.turn.native);
    assert_eq!(
        messages[3],
        json!({"role": "tool", "tool_call_id": "call_1", "content": "r-call_1"})
    );
    assert_eq!(
        messages[4],
        json!({"role": "tool", "tool_call_id": "call_2", "content": "r-call_2"})
    );
    assert_eq!(
        messages[5],
        json!({"role": "tool", "tool_call_id": "real", "content": "r-real"})
    );
}

#[tokio::test]
async fn tool_calls_with_finish_reason_stop_mean_tool_use() {
    let fake = fake().await;
    let message = message_with(vec![tool_call(json!("c"), "a", json!("{}"))]);
    fake.enqueue(
        "POST",
        CHAT,
        Reply::openai_message(&message, "stop", (1, 1)),
    );
    let client = openai_client(&fake, None);
    let turns = [user("x")];
    assert_eq!(
        client.chat(&request(&turns, &[])).await.unwrap().stop,
        StopReason::ToolUse
    );
}

#[tokio::test]
async fn finish_reasons() {
    let plain = json!({"role": "assistant", "content": "t"});
    let cases = [
        ("stop", StopReason::EndTurn),
        ("length", StopReason::MaxTokens),
        (
            "content_filter",
            StopReason::Refusal {
                category: Some("content_filter".into()),
                explanation: None,
            },
        ),
        ("weird", StopReason::Other("weird".into())),
    ];
    for (reason, expected) in cases {
        let fake = fake().await;
        fake.enqueue("POST", CHAT, Reply::openai_message(&plain, reason, (0, 0)));
        let client = openai_client(&fake, None);
        let turns = [user("x")];
        assert_eq!(
            client.chat(&request(&turns, &[])).await.unwrap().stop,
            expected,
            "{reason}"
        );
    }
}

#[tokio::test]
async fn refusal_field_and_content_parts() {
    let fake = fake().await;
    let message = json!({"role": "assistant", "content": null, "refusal": "No."});
    fake.enqueue(
        "POST",
        CHAT,
        Reply::openai_message(&message, "stop", (1, 1)),
    );
    let parts = json!({"content": [{"type": "text", "text": "a"}, {"type": "text", "text": "b"}]});
    fake.enqueue("POST", CHAT, Reply::openai_message(&parts, "stop", (1, 1)));
    let client = openai_client(&fake, None);
    let turns = [user("x")];
    let first = client.chat(&request(&turns, &[])).await.unwrap();
    assert_eq!(
        first.stop,
        StopReason::Refusal {
            category: None,
            explanation: Some("No.".into())
        }
    );
    let second = client.chat(&request(&turns, &[])).await.unwrap();
    assert_eq!(second.turn.text, "ab");
    assert_eq!(
        second.turn.native["role"], "assistant",
        "a missing role is filled in"
    );
}

#[tokio::test]
async fn malformed_answers_are_invalid_responses() {
    let bodies = [
        json!({}),
        json!({"choices": []}),
        json!({"choices": [{"finish_reason": "stop"}]}),
        json!({"choices": [{"message": {"role": "assistant", "tool_calls": [{"id": "a", "function": {}}]}}]}),
        json!({"choices": [{"message": {"role": "assistant", "tool_calls": ["x"]}}]}),
    ];
    for body in bodies {
        let fake = fake().await;
        fake.enqueue("POST", CHAT, Reply::json(200, &body));
        let client = openai_client(&fake, None);
        let turns = [user("x")];
        let error = client.chat(&request(&turns, &[])).await.unwrap_err();
        assert!(
            matches!(error, Error::InvalidResponse { .. }),
            "{body}: {error:?}"
        );
    }
}

#[tokio::test]
async fn http_errors_use_the_provider_message() {
    let fake = fake().await;
    fake.enqueue(
        "POST",
        CHAT,
        Reply::openai_error(404, "model 'x' not found"),
    );
    fake.enqueue(
        "POST",
        CHAT,
        Reply::json(401, &json!({"error": "plain string error"})),
    );
    let client = openai_client(&fake, None);
    let turns = [user("x")];
    assert_eq!(
        client.chat(&request(&turns, &[])).await.unwrap_err(),
        Error::Http {
            status: 404,
            kind: HttpErrorKind::NotFound,
            message: "model 'x' not found".into()
        }
    );
    assert_eq!(
        client.chat(&request(&turns, &[])).await.unwrap_err(),
        Error::Http {
            status: 401,
            kind: HttpErrorKind::Auth,
            message: "plain string error".into()
        }
    );
}

#[tokio::test]
async fn list_models_reads_data_ids() {
    let fake = fake().await;
    fake.enqueue(
        "GET",
        "/v1/models",
        Reply::json(
            200,
            &json!({
        "object": "list", "data": [{"id": "qwen3"}, {"id": "llama3"}, {"id": "qwen3"}]}),
        ),
    );
    let client = openai_client(&fake, Some(KEY));
    assert_eq!(client.list_models().await.unwrap(), ["llama3", "qwen3"]);
    assert_eq!(
        fake.requests_for("GET", "/v1/models")[0].header("authorization"),
        Some("Bearer sk-test-secret-key")
    );
}
