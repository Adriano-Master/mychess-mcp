//! Anthropic adapter against the fake server (spec 4.2 and 4.5).

#![allow(clippy::needless_pass_by_value, clippy::assert_is_empty)]

mod common;

use common::{KEY, anthropic_client, fake, request, tool_defs, user};
use mychess_llm::testing::Reply;
use mychess_llm::{
    AssistantTurn, ChatRequest, Effort, Error, HttpErrorKind, ProviderOptions, StopReason,
    ToolCall, ToolResult, Turn,
};
use pretty_assertions::assert_eq;
use serde_json::{Value, json};

const MESSAGES: &str = "/v1/messages";

#[tokio::test]
async fn headers_and_body_follow_the_api() {
    let fake = fake().await;
    fake.enqueue("POST", MESSAGES, Reply::anthropic_text("hi"));
    let client = anthropic_client(&fake, "claude-haiku-4-5");
    let turns = [user("Hello")];
    let tools = tool_defs();
    let response = client.chat(&request(&turns, &tools)).await.unwrap();
    assert_eq!(response.turn.text, "hi");
    assert_eq!(response.stop, StopReason::EndTurn);

    let sent = &fake.requests_for("POST", MESSAGES)[0];
    assert_eq!(sent.header("x-api-key"), Some(KEY));
    assert_eq!(sent.header("anthropic-version"), Some("2026-10-21"));
    assert_eq!(sent.header("content-type"), Some("application/json"));
    assert!(sent.header("user-agent").unwrap().starts_with("MyChess/"));
    assert_eq!(sent.header("anthropic-beta"), None);
    let body = sent.json();
    assert_eq!(
        body,
        json!({
            "model": "claude-haiku-4-5",
            "max_tokens": 16000,
            "system": "You are a chess assistant.",
            "messages": [{"role": "user", "content": "Hello"}],
            "tools": [{
                "name": "position_describe",
                "description": "Describes a position.",
                "input_schema": tools[0].input_schema,
            }],
            "cache_control": {"type": "ephemeral"},
        })
    );
    for forbidden in [
        "temperature",
        "top_p",
        "top_k",
        "thinking",
        "tool_choice",
        "fallbacks",
        "output_config",
    ] {
        assert!(
            body.get(forbidden).is_none(),
            "{forbidden} must not be sent"
        );
    }
}

#[tokio::test]
async fn effort_goes_in_output_config_only() {
    let fake = fake().await;
    fake.enqueue("POST", MESSAGES, Reply::anthropic_text("ok"));
    let client = anthropic_client(&fake, "claude-opus-5-5");
    let turns = [user("x")];
    let mut req = request(&turns, &[]);
    req.options = ProviderOptions {
        effort: Some(Effort::High),
        server_fallback: false,
        ..ProviderOptions::default()
    };
    client.chat(&req).await.unwrap();
    let body = fake.requests_for("POST", MESSAGES)[0].json();
    assert_eq!(body["output_config"], json!({"effort": "high"}));
    assert!(body.get("thinking").is_none());
    assert!(body.get("tools").is_none(), "empty tools are omitted");
}

#[tokio::test]
async fn fallback_only_for_listed_models_and_when_enabled() {
    let listed = [
        "claude-opus-5-5",
        "claude-opus-5",
        "claude-sonnet-5-5",
        "claude-fable-5-1",
    ];
    for model in listed
        .into_iter()
        .chain(["claude-haiku-4-5", "claude-opus-5-5-20260101"])
    {
        for enabled in [true, false] {
            let fake = fake().await;
            fake.enqueue("POST", MESSAGES, Reply::anthropic_text("ok"));
            let client = anthropic_client(&fake, model);
            let turns = [user("x")];
            let mut req = request(&turns, &[]);
            req.options.server_fallback = enabled;
            client.chat(&req).await.unwrap();
            let sent = &fake.requests_for("POST", MESSAGES)[0];
            let expect = enabled && listed.contains(&model);
            assert_eq!(
                sent.header("anthropic-beta"),
                expect.then_some("server-side-fallback-2026-07-01"),
                "{model} {enabled}"
            );
            let sent_body = sent.json();
            assert_eq!(
                sent_body.get("fallbacks"),
                expect.then_some(&json!("default")),
                "{model} {enabled}"
            );
        }
    }
}

fn thinking_content() -> Value {
    json!([
        {"type": "thinking", "thinking": "Let me think", "signature": "sig-abc=="},
        {"type": "fallback", "from": "claude-opus-5-5", "to": "claude-opus-5"},
        {"type": "future_block", "payload": {"a": [1, 2]}},
        {"type": "text", "text": "I will look. "},
        {"type": "text", "text": "Checking."},
        {"type": "tool_use", "id": "toolu_1", "name": "position_describe", "input": {"fen": "start"}},
        {"type": "tool_use", "id": "toolu_2", "name": "moves_validate", "input": {}}
    ])
}

#[tokio::test]
async fn assistant_message_is_resent_literally() {
    let fake = fake().await;
    let content = thinking_content();
    fake.enqueue(
        "POST",
        MESSAGES,
        Reply::anthropic_message(&content, "tool_use", (100, 40, 60)),
    );
    fake.enqueue("POST", MESSAGES, Reply::anthropic_text("done"));
    let client = anthropic_client(&fake, "claude-opus-5-5");
    let tools = tool_defs();
    let mut turns = vec![user("Analyze")];
    let first = client.chat(&request(&turns, &tools)).await.unwrap();
    assert_eq!(first.stop, StopReason::ToolUse);
    assert_eq!(first.turn.text, "I will look. Checking.");
    assert_eq!(first.usage.input_tokens, 100);
    assert_eq!(first.usage.output_tokens, 40);
    assert_eq!(first.usage.cache_read_tokens, 60);
    assert_eq!(
        first.turn.tool_calls,
        vec![
            ToolCall::new("toolu_1", "position_describe", json!({"fen": "start"})),
            ToolCall::new("toolu_2", "moves_validate", json!({})),
        ]
    );
    assert_eq!(
        first.turn.native,
        json!({"role": "assistant", "content": content})
    );

    turns.push(Turn::Assistant(first.turn.clone()));
    turns.push(Turn::ToolResults(vec![
        ToolResult {
            call_id: "toolu_1".into(),
            content: "start position".into(),
            is_error: false,
        },
        ToolResult {
            call_id: "toolu_2".into(),
            content: "bad".into(),
            is_error: true,
        },
    ]));
    client.chat(&request(&turns, &tools)).await.unwrap();

    let body = fake.requests_for("POST", MESSAGES)[1].json();
    let messages = body["messages"].as_array().unwrap();
    assert_eq!(messages.len(), 3);
    assert_eq!(
        messages[1], first.turn.native,
        "the native message goes back untouched"
    );
    assert_eq!(
        messages[2],
        json!({"role": "user", "content": [
            {"type": "tool_result", "tool_use_id": "toolu_1", "content": "start position", "is_error": false},
            {"type": "tool_result", "tool_use_id": "toolu_2", "content": "bad", "is_error": true},
        ]}),
        "all results in one user message, in order"
    );
}

#[tokio::test]
async fn user_turn_after_results_shares_their_message() {
    let fake = fake().await;
    fake.enqueue("POST", MESSAGES, Reply::anthropic_text("ok"));
    let client = anthropic_client(&fake, "claude-opus-5-5");
    let turns = vec![
        user("a"),
        Turn::Assistant(AssistantTurn {
            text: String::new(),
            tool_calls: vec![],
            native: json!({"role": "assistant", "content": [
                {"type": "tool_use", "id": "t1", "name": "x", "input": {}}]}),
        }),
        Turn::ToolResults(vec![ToolResult {
            call_id: "t1".into(),
            content: "r".into(),
            is_error: false,
        }]),
        user("and now?"),
    ];
    client.chat(&request(&turns, &[])).await.unwrap();
    let messages = fake.requests_for("POST", MESSAGES)[0].json()["messages"].clone();
    assert_eq!(messages.as_array().unwrap().len(), 3);
    assert_eq!(
        messages[2]["content"],
        json!([
            {"type": "tool_result", "tool_use_id": "t1", "content": "r", "is_error": false},
            {"type": "text", "text": "and now?"},
        ])
    );
}

#[tokio::test]
async fn bad_native_message_is_an_invalid_request() {
    let fake = fake().await;
    let client = anthropic_client(&fake, "claude-opus-5-5");
    let turns = vec![
        user("a"),
        Turn::Assistant(AssistantTurn {
            text: "x".into(),
            tool_calls: vec![],
            native: json!("nope"),
        }),
    ];
    let error = client.chat(&request(&turns, &[])).await.unwrap_err();
    assert!(matches!(error, Error::InvalidRequest { .. }), "{error:?}");
    assert!(fake.requests().is_empty());
    let empty = client
        .chat(&ChatRequest::new("", &[], &[]))
        .await
        .unwrap_err();
    assert!(matches!(empty, Error::InvalidRequest { .. }));
}

#[tokio::test]
async fn stop_reasons() {
    let cases: [(Value, &str, StopReason); 5] = [
        (
            json!([{"type":"text","text":"a"}]),
            "stop_sequence",
            StopReason::EndTurn,
        ),
        (
            json!([{"type":"text","text":"a"}]),
            "max_tokens",
            StopReason::MaxTokens,
        ),
        (
            json!([]),
            "pause_turn",
            StopReason::Other("pause_turn".into()),
        ),
        (
            json!([]),
            "something_new",
            StopReason::Other("something_new".into()),
        ),
        (json!([]), "end_turn", StopReason::EndTurn),
    ];
    for (content, reason, expected) in cases {
        let fake = fake().await;
        fake.enqueue(
            "POST",
            MESSAGES,
            Reply::anthropic_message(&content, reason, (1, 2, 0)),
        );
        let client = anthropic_client(&fake, "claude-opus-5-5");
        let turns = [user("x")];
        assert_eq!(
            client.chat(&request(&turns, &[])).await.unwrap().stop,
            expected,
            "{reason}"
        );
    }
}

#[tokio::test]
async fn refusal_carries_the_details() {
    let fake = fake().await;
    fake.enqueue(
        "POST",
        MESSAGES,
        Reply::json(
            200,
            &json!({
                "type": "message", "role": "assistant",
                "content": [{"type": "text", "text": "I can't."}],
                "stop_reason": "refusal",
                "stop_details": {"category": "cyber", "explanation": "Declined."},
                "usage": {"input_tokens": 3, "output_tokens": 1},
            }),
        ),
    );
    let client = anthropic_client(&fake, "claude-opus-5-5");
    let turns = [user("x")];
    let response = client.chat(&request(&turns, &[])).await.unwrap();
    assert_eq!(
        response.stop,
        StopReason::Refusal {
            category: Some("cyber".into()),
            explanation: Some("Declined.".into())
        }
    );
    assert_eq!(response.usage.cache_read_tokens, 0);
}

#[tokio::test]
async fn malformed_answers_are_invalid_responses() {
    let bodies = [
        json!({"stop_reason": "end_turn"}),
        json!({"content": "text", "stop_reason": "end_turn"}),
        json!({"content": [{"type": "tool_use", "name": "x", "input": {}}], "stop_reason": "tool_use"}),
        json!({"content": [{"type": "tool_use", "id": "a", "name": "x", "input": [1]}], "stop_reason": "tool_use"}),
        json!([1, 2]),
    ];
    for body in bodies {
        let fake = fake().await;
        fake.enqueue("POST", MESSAGES, Reply::json(200, &body));
        let client = anthropic_client(&fake, "claude-opus-5-5");
        let turns = [user("x")];
        let error = client.chat(&request(&turns, &[])).await.unwrap_err();
        assert!(
            matches!(error, Error::InvalidResponse { .. }),
            "{body}: {error:?}"
        );
    }
}

#[tokio::test]
async fn error_bodies_become_http_errors() {
    for (status, kind) in [
        (401, HttpErrorKind::Auth),
        (403, HttpErrorKind::Permission),
        (404, HttpErrorKind::NotFound),
        (400, HttpErrorKind::BadRequest),
        (413, HttpErrorKind::BadRequest),
        (422, HttpErrorKind::BadRequest),
    ] {
        let fake = fake().await;
        fake.enqueue(
            "POST",
            MESSAGES,
            Reply::anthropic_error(status, "some_error", "the provider says no"),
        );
        let client = anthropic_client(&fake, "claude-opus-5-5");
        let turns = [user("x")];
        let error = client.chat(&request(&turns, &[])).await.unwrap_err();
        assert_eq!(
            error,
            Error::Http {
                status,
                kind,
                message: "the provider says no".into()
            }
        );
        assert_eq!(fake.requests().len(), 1, "{status} is not retried");
    }
}

#[tokio::test]
async fn list_models_follows_pages_sorted_and_deduplicated() {
    let fake = fake().await;
    fake.enqueue(
        "GET",
        "/v1/models",
        Reply::json(
            200,
            &json!({
        "data": [{"id": "claude-b"}, {"id": "claude-a"}], "has_more": true, "last_id": "claude-a"}),
        ),
    );
    fake.enqueue("GET", "/v1/models", Reply::json(200, &json!({
        "data": [{"id": "claude-c"}, {"id": "claude-a"}], "has_more": false, "last_id": "claude-c"})));
    let client = anthropic_client(&fake, "");
    assert_eq!(
        client.list_models().await.unwrap(),
        ["claude-a", "claude-b", "claude-c"]
    );
    let sent = fake.requests_for("GET", "/v1/models");
    assert_eq!(sent.len(), 2);
    assert_eq!(sent[0].header("x-api-key"), Some(KEY));
    assert_eq!(sent[0].header("anthropic-version"), Some("2026-10-21"));
    assert_eq!(sent[0].query_param("after_id"), None);
    assert_eq!(sent[1].query_param("after_id"), Some("claude-a"));
}

#[tokio::test]
async fn list_models_stops_after_five_pages() {
    let fake = fake().await;
    fake.fallback(
        "GET",
        "/v1/models",
        Reply::json(
            200,
            &json!({
        "data": [{"id": "m"}], "has_more": true, "last_id": "m"}),
        ),
    );
    let client = anthropic_client(&fake, "");
    assert_eq!(client.list_models().await.unwrap(), ["m"]);
    assert_eq!(fake.requests_for("GET", "/v1/models").len(), 5);
}

#[tokio::test]
async fn chat_without_a_model_fails_before_connecting() {
    let fake = fake().await;
    let client = anthropic_client(&fake, "  ");
    let turns = [user("x")];
    let error = client.chat(&request(&turns, &[])).await.unwrap_err();
    assert!(matches!(error, Error::InvalidRequest { .. }));
    assert!(fake.requests().is_empty());
}
