//! OpenAI-compatible adapter: contract gaps (spec 4.3, D4928-D4931, D4933).

#![allow(
    clippy::needless_pass_by_value,
    clippy::assert_is_empty,
    clippy::unwrap_used
)]

mod common;

use common::{KEY, fake, openai_client, request, tool_defs, user};
use mychess_llm::testing::Reply;
use mychess_llm::{
    ApiKey, AssistantTurn, Client, ClientOptions, Endpoint, Error, HttpErrorKind, ProviderKind,
    StopReason, ToolResult, Turn,
};
use pretty_assertions::assert_eq;
use serde_json::{Value, json};

const CHAT: &str = "/v1/chat/completions";

fn call_with(function: Value) -> Value {
    json!({"id": "c", "type": "function", "function": function})
}

async fn first_call(function: Value) -> mychess_llm::ToolCall {
    let fake = fake().await;
    let message =
        json!({"role": "assistant", "content": null, "tool_calls": [call_with(function)]});
    fake.enqueue(
        "POST",
        CHAT,
        Reply::openai_message(&message, "tool_calls", (1, 1)),
    );
    let client = openai_client(&fake, None);
    let turns = [user("x")];
    let mut response = client.chat(&request(&turns, &[])).await.unwrap();
    assert_eq!(response.turn.tool_calls.len(), 1);
    response.turn.tool_calls.remove(0)
}

#[tokio::test]
async fn m10_3b_conversation_maps_system_first_then_turns_in_order() {
    let fake = fake().await;
    fake.enqueue("POST", CHAT, Reply::openai_text("ok"));
    let client = openai_client(&fake, None);
    let native = json!({"role": "assistant", "content": "calling", "tool_calls": [
        {"id": "a", "type": "function", "function": {"name": "n", "arguments": "{}"}},
        {"id": "b", "type": "function", "function": {"name": "n", "arguments": "{}"}}]});
    let turns = vec![
        user("first"),
        Turn::Assistant(AssistantTurn {
            text: "calling".into(),
            tool_calls: vec![],
            native: native.clone(),
        }),
        Turn::ToolResults(vec![
            ToolResult {
                call_id: "a".into(),
                content: "fine".into(),
                is_error: false,
            },
            ToolResult {
                call_id: "b".into(),
                content: "boom".into(),
                is_error: true,
            },
        ]),
        user("then?"),
    ];
    client.chat(&request(&turns, &tool_defs())).await.unwrap();
    let messages = fake.requests_for("POST", CHAT)[0].json()["messages"].clone();
    assert_eq!(
        messages,
        json!([
            {"role": "system", "content": "You are a chess assistant."},
            {"role": "user", "content": "first"},
            native,
            {"role": "tool", "tool_call_id": "a", "content": "fine"},
            {"role": "tool", "tool_call_id": "b", "content": "boom"},
            {"role": "user", "content": "then?"},
        ])
    );
}

#[tokio::test]
async fn m10_3b_arguments_matrix_valid_and_empty_forms_carry_no_mark() {
    for (raw, expected) in [
        (json!({"a": 1}), json!({"a": 1})),
        (json!("{\"a\": 1}"), json!({"a": 1})),
        (json!(""), json!({})),
        (json!("   \n\t"), json!({})),
        (Value::Null, json!({})),
        (json!({}), json!({})),
        (json!("{}"), json!({})),
    ] {
        let call = first_call(json!({"name": "t", "arguments": raw})).await;
        assert_eq!(call.arguments, expected, "{raw}");
        assert_eq!(call.invalid_arguments, None, "{raw}");
    }
    // Field absent altogether: tolerated, as an empty object.
    let call = first_call(json!({"name": "t"})).await;
    assert_eq!(call.arguments, json!({}));
    assert_eq!(call.invalid_arguments, None);
}

#[tokio::test]
async fn m10_3b_arguments_matrix_invalid_forms_are_marked_with_empty_object() {
    let long = format!("{{\"a\": \"{}", "x".repeat(500));
    for raw in [
        json!("not json"),
        json!("{\"a\":1} trailing"),
        json!("{\"a\":"),
        json!("[1,2]"),
        json!("\"just a string\""),
        json!("123"),
        json!("true"),
        json!(true),
        json!(12),
        json!([1, 2]),
        json!(long),
    ] {
        let call = first_call(json!({"name": "t", "arguments": raw})).await;
        assert_eq!(call.arguments, json!({}), "{raw}");
        let reason = call.invalid_arguments.unwrap_or_default();
        assert!(!reason.is_empty(), "{raw} was not marked");
        // The echoed excerpt is at most 200 characters (D4928).
        assert!(!reason.contains(&"x".repeat(201)), "excerpt too long");
        assert_eq!(call.name, "t");
        assert_eq!(call.id, "c");
    }
}

#[tokio::test]
async fn m10_3b_generated_ids_are_unique_and_agree_with_native() {
    let fake = fake().await;
    let message = json!({"role": "assistant", "tool_calls": [
        {"type": "function", "function": {"name": "a", "arguments": "{}"}},
        {"id": 7, "type": "function", "function": {"name": "b", "arguments": "{}"}},
        {"id": null, "type": "function", "function": {"name": "c", "arguments": "{}"}},
        {"id": "keep", "type": "function", "function": {"name": "d", "arguments": "{}"}}]});
    fake.enqueue(
        "POST",
        CHAT,
        Reply::openai_message(&message, "tool_calls", (1, 1)),
    );
    let client = openai_client(&fake, None);
    let turns = [user("x")];
    let turn = client.chat(&request(&turns, &[])).await.unwrap().turn;
    let ids: Vec<&str> = turn.tool_calls.iter().map(|c| c.id.as_str()).collect();
    assert_eq!(ids[3], "keep");
    for (i, call) in turn.tool_calls.iter().enumerate() {
        assert!(call.id.starts_with("call_") || call.id == "keep");
        assert_eq!(turn.native["tool_calls"][i]["id"], call.id.as_str());
    }
    let mut unique = ids.clone();
    unique.sort_unstable();
    unique.dedup();
    assert_eq!(unique.len(), ids.len(), "ids repeat: {ids:?}");
}

#[tokio::test]
async fn m10_3b_generated_id_does_not_collide_with_a_server_id() {
    let fake = fake().await;
    let message = json!({"role": "assistant", "tool_calls": [
        {"type": "function", "function": {"name": "a", "arguments": "{}"}},
        {"id": "call_1", "type": "function", "function": {"name": "b", "arguments": "{}"}}]});
    fake.enqueue(
        "POST",
        CHAT,
        Reply::openai_message(&message, "tool_calls", (1, 1)),
    );
    let client = openai_client(&fake, None);
    let turns = [user("x")];
    let turn = client.chat(&request(&turns, &[])).await.unwrap().turn;
    assert_ne!(
        turn.tool_calls[0].id, turn.tool_calls[1].id,
        "two calls of one message share the id {:?}",
        turn.tool_calls[0].id
    );
}

#[tokio::test]
async fn m10_3b_finish_reason_matrix() {
    let calls =
        json!([{"id": "c", "type": "function", "function": {"name": "t", "arguments": "{}"}}]);
    let cases: Vec<(Value, &str, StopReason)> = vec![
        (
            json!({"role": "assistant", "content": "x", "tool_calls": calls}),
            "stop",
            StopReason::ToolUse,
        ),
        (
            json!({"role": "assistant", "content": "x", "tool_calls": calls}),
            "tool_calls",
            StopReason::ToolUse,
        ),
        (
            json!({"role": "assistant", "content": "x", "tool_calls": []}),
            "stop",
            StopReason::EndTurn,
        ),
        (
            json!({"role": "assistant", "content": "x"}),
            "length",
            StopReason::MaxTokens,
        ),
        (
            json!({"role": "assistant", "content": "x", "refusal": ""}),
            "stop",
            StopReason::EndTurn,
        ),
        (
            json!({"role": "assistant", "content": null, "refusal": "No"}),
            "content_filter",
            StopReason::Refusal {
                category: Some("content_filter".into()),
                explanation: Some("No".into()),
            },
        ),
        (
            json!({"role": "assistant", "content": "x", "tool_calls": calls, "refusal": "No"}),
            "tool_calls",
            StopReason::ToolUse,
        ),
    ];
    for (message, finish, expected) in cases {
        let fake = fake().await;
        fake.enqueue(
            "POST",
            CHAT,
            Reply::openai_message(&message, finish, (1, 1)),
        );
        let client = openai_client(&fake, None);
        let turns = [user("x")];
        let response = client.chat(&request(&turns, &[])).await.unwrap();
        assert_eq!(response.stop, expected, "{finish} {message}");
    }
}

#[tokio::test]
async fn m10_3b_usage_missing_gives_zeros() {
    let fake = fake().await;
    fake.enqueue(
        "POST",
        CHAT,
        Reply::json(
            200,
            &json!({"choices": [{"message": {"role": "assistant", "content": "x"}, "finish_reason": "stop"}]}),
        ),
    );
    let client = openai_client(&fake, None);
    let turns = [user("x")];
    let response = client.chat(&request(&turns, &[])).await.unwrap();
    assert_eq!(response.usage, mychess_llm::Usage::default());
}

#[tokio::test]
async fn m10_3b_blank_key_sends_no_authorization_even_to_a_remote_http_host() {
    // D4933: a blank key is no key. The fake is on loopback; the check that a
    // blank key does not demand TLS is `Client::new` accepting a LAN address.
    let fake = fake().await;
    fake.enqueue("POST", CHAT, Reply::openai_text("ok"));
    let client = openai_client(&fake, Some("   "));
    let turns = [user("x")];
    client.chat(&request(&turns, &[])).await.unwrap();
    assert_eq!(
        fake.requests_for("POST", CHAT)[0].header("authorization"),
        None
    );
    let lan = Endpoint::new(
        ProviderKind::OpenAiCompatible,
        "http://192.168.1.20:11434/v1",
        "m",
        Some(ApiKey::new("")),
    );
    assert!(Client::new(lan, ClientOptions::default()).is_ok());
}

#[tokio::test]
async fn m10_3b_list_models_variants() {
    let fake = fake().await;
    fake.enqueue("GET", "/v1/models", Reply::json(200, &json!({"data": []})));
    fake.enqueue(
        "GET",
        "/v1/models",
        Reply::json(
            200,
            &json!({"data": [{"id": "b"}, {"x": 1}, {"id": 3}, {"id": "a"}, {"id": "b"}]}),
        ),
    );
    fake.enqueue(
        "GET",
        "/v1/models",
        Reply::json(200, &json!({"object": "list"})),
    );
    fake.enqueue("GET", "/v1/models", Reply::text(200, "<html>"));
    fake.enqueue("GET", "/v1/models", Reply::openai_error(401, "no key"));
    let client = openai_client(&fake, None);
    assert_eq!(client.list_models().await.unwrap(), Vec::<String>::new());
    assert_eq!(client.list_models().await.unwrap(), ["a", "b"]);
    assert!(matches!(
        client.list_models().await,
        Err(Error::InvalidResponse { .. })
    ));
    assert!(matches!(
        client.list_models().await,
        Err(Error::InvalidResponse { .. })
    ));
    assert!(matches!(
        client.list_models().await,
        Err(Error::Http {
            status: 401,
            kind: HttpErrorKind::Auth,
            ..
        })
    ));
    for request in fake.requests_for("GET", "/v1/models") {
        assert_eq!(request.header("authorization"), None);
    }
}

#[tokio::test]
async fn m10_3b_empty_conversation_is_rejected_locally() {
    let fake = fake().await;
    let client = openai_client(&fake, None);
    let error = client
        .chat(&mychess_llm::ChatRequest::new("sys", &[], &[]))
        .await
        .unwrap_err();
    assert!(matches!(error, Error::InvalidRequest { .. }), "{error:?}");
    assert!(fake.requests().is_empty());
    let _ = KEY;
}
