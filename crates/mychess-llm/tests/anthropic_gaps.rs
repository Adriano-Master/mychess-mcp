//! Anthropic adapter: contract gaps (spec 4.2, D4923, D4924, D4948, D4938).

#![allow(clippy::needless_pass_by_value, clippy::assert_is_empty)]

mod common;

use common::{KEY, anthropic_client, fake, request, tool_defs, user};
use mychess_llm::testing::Reply;
use mychess_llm::{
    AssistantTurn, ChatRequest, Client, ClientOptions, Effort, Endpoint, Error, HttpErrorKind,
    ProviderKind, StopReason, ToolResult, Turn,
};
use pretty_assertions::assert_eq;
use serde_json::{Value, json};

const MESSAGES: &str = "/v1/messages";
const FORBIDDEN: [&str; 5] = [
    "\"temperature\"",
    "\"top_p\"",
    "\"top_k\"",
    "\"thinking\"",
    "\"tool_choice\"",
];

fn assistant_with_tool_use(ids: &[&str]) -> Turn {
    let content: Vec<Value> = ids
        .iter()
        .map(|id| json!({"type": "tool_use", "id": id, "name": "position_describe", "input": {}}))
        .collect();
    Turn::Assistant(AssistantTurn {
        text: String::new(),
        tool_calls: vec![],
        native: json!({"role": "assistant", "content": content}),
    })
}

fn result(id: &str, content: &str, is_error: bool) -> ToolResult {
    ToolResult {
        call_id: id.into(),
        content: content.into(),
        is_error,
    }
}

#[tokio::test]
async fn m10_3b_forbidden_fields_never_appear_in_any_request_shape() {
    let fake = fake().await;
    fake.fallback("POST", MESSAGES, Reply::anthropic_text("ok"));
    let tools = tool_defs();
    let mut expected_requests = 0;
    for model in ["claude-haiku-4-5", "claude-opus-5-5", "claude-sonnet-5-5"] {
        let client = anthropic_client(&fake, model);
        for with_tools in [false, true] {
            for effort in [
                None,
                Some(Effort::Low),
                Some(Effort::Medium),
                Some(Effort::High),
            ] {
                for fallback in [false, true] {
                    let turns = vec![
                        user("go"),
                        assistant_with_tool_use(&["t1"]),
                        Turn::ToolResults(vec![result("t1", "r", false)]),
                    ];
                    let tools_slice: &[_] = if with_tools { &tools } else { &[] };
                    let mut req = request(&turns, tools_slice);
                    req.options.effort = effort;
                    req.options.server_fallback = fallback;
                    client.chat(&req).await.unwrap();
                    expected_requests += 1;
                }
            }
        }
    }
    let sent = fake.requests_for("POST", MESSAGES);
    assert_eq!(sent.len(), expected_requests);
    for request in &sent {
        for word in FORBIDDEN {
            assert!(!request.body.contains(word), "{word} in {}", request.body);
        }
        let body = request.json();
        // Only these top-level keys exist; sampling/thinking are not among them.
        for key in body.as_object().unwrap().keys() {
            assert!(
                [
                    "model",
                    "max_tokens",
                    "system",
                    "messages",
                    "tools",
                    "cache_control",
                    "output_config",
                    "fallbacks"
                ]
                .contains(&key.as_str()),
                "unexpected top-level key {key}"
            );
        }
        // Automatic caching is top level, not on a message or block.
        assert_eq!(body["cache_control"], json!({"type": "ephemeral"}));
        assert_eq!(body.to_string().matches("cache_control").count(), 1);
        // Effort lives only inside output_config.
        if let Some(config) = body.get("output_config") {
            assert_eq!(config.as_object().unwrap().len(), 1);
            assert!(["low", "medium", "high"].contains(&config["effort"].as_str().unwrap()));
        }
        assert_eq!(request.header("authorization"), None);
        assert_eq!(request.header("x-api-key"), Some(KEY));
    }
}

#[tokio::test]
async fn m10_3b_effort_values_map_to_low_medium_high_and_none_sends_nothing() {
    let fake = fake().await;
    fake.fallback("POST", MESSAGES, Reply::anthropic_text("ok"));
    let client = anthropic_client(&fake, "claude-haiku-4-5");
    let turns = [user("x")];
    for effort in [
        None,
        Some(Effort::Low),
        Some(Effort::Medium),
        Some(Effort::High),
    ] {
        let mut req = request(&turns, &[]);
        req.options.effort = effort;
        client.chat(&req).await.unwrap();
    }
    let sent = fake.requests_for("POST", MESSAGES);
    assert_eq!(sent[0].json().get("output_config"), None);
    assert_eq!(sent[1].json()["output_config"], json!({"effort": "low"}));
    assert_eq!(sent[2].json()["output_config"], json!({"effort": "medium"}));
    assert_eq!(sent[3].json()["output_config"], json!({"effort": "high"}));
}

#[tokio::test]
async fn m10_3b_fallback_and_effort_combine_without_touching_other_fields() {
    let fake = fake().await;
    fake.enqueue("POST", MESSAGES, Reply::anthropic_text("ok"));
    let client = anthropic_client(&fake, "claude-fable-5-1");
    let turns = [user("x")];
    let mut req = request(&turns, &[]);
    req.options.effort = Some(Effort::Medium);
    req.max_tokens = 1234;
    client.chat(&req).await.unwrap();
    let sent = &fake.requests_for("POST", MESSAGES)[0];
    assert_eq!(
        sent.header("anthropic-beta"),
        Some("server-side-fallback-2026-07-01")
    );
    let body = sent.json();
    assert_eq!(body["fallbacks"], "default");
    assert_eq!(body["output_config"], json!({"effort": "medium"}));
    assert_eq!(body["max_tokens"], 1234);
}

#[tokio::test]
async fn m10_3b_native_message_goes_back_byte_equivalent() {
    let fake = fake().await;
    let content = json!([
        {"type": "thinking", "thinking": "Hm \u{e9}\u{2028}\"quoted\"\n", "signature": "sig/+=="},
        {"type": "fallback", "from": "claude-opus-5-5", "to": "claude-opus-5", "n": 1.5},
        {"type": "invented_by_the_tester", "nested": {"z": [1, 2, {"a": null}], "a": 10_000_000_000_u64}},
        {"type": "text", "text": "Looking"},
        {"type": "tool_use", "id": "toolu_x", "name": "position_describe", "input": {"fen": "start", "k": [true, false]}}
    ]);
    fake.enqueue(
        "POST",
        MESSAGES,
        Reply::anthropic_message(&content, "tool_use", (5, 6, 0)),
    );
    fake.enqueue("POST", MESSAGES, Reply::anthropic_text("done"));
    let client = anthropic_client(&fake, "claude-opus-5-5");
    let tools = tool_defs();
    let mut turns = vec![user("go")];
    let first = client.chat(&request(&turns, &tools)).await.unwrap();
    turns.push(Turn::Assistant(first.turn.clone()));
    turns.push(Turn::ToolResults(vec![result("toolu_x", "ok", false)]));
    client.chat(&request(&turns, &tools)).await.unwrap();

    let second = &fake.requests_for("POST", MESSAGES)[1];
    let canonical =
        serde_json::to_string(&json!({"role": "assistant", "content": content})).unwrap();
    assert!(
        second.body.contains(&canonical),
        "native not resent as returned:\n{canonical}\nin\n{}",
        second.body
    );
    // Block order is preserved.
    let sent_blocks = second.json()["messages"][1]["content"].clone();
    let types: Vec<&str> = sent_blocks
        .as_array()
        .unwrap()
        .iter()
        .map(|b| b["type"].as_str().unwrap())
        .collect();
    assert_eq!(
        types,
        [
            "thinking",
            "fallback",
            "invented_by_the_tester",
            "text",
            "tool_use"
        ]
    );
    assert_eq!(sent_blocks[0]["signature"], "sig/+==");
}

#[tokio::test]
async fn m10_3b_results_of_each_round_are_one_user_message_in_order() {
    let fake = fake().await;
    fake.enqueue("POST", MESSAGES, Reply::anthropic_text("ok"));
    let client = anthropic_client(&fake, "claude-haiku-4-5");
    let turns = vec![
        user("a"),
        assistant_with_tool_use(&["t1", "t2", "t3"]),
        Turn::ToolResults(vec![
            result("t1", "one", false),
            result("t2", "two", true),
            result("t3", "three", false),
        ]),
        assistant_with_tool_use(&["t4"]),
        Turn::ToolResults(vec![result("t4", "four", false)]),
    ];
    client.chat(&request(&turns, &[])).await.unwrap();
    let messages = fake.requests_for("POST", MESSAGES)[0].json()["messages"].clone();
    let roles: Vec<&str> = messages
        .as_array()
        .unwrap()
        .iter()
        .map(|m| m["role"].as_str().unwrap())
        .collect();
    assert_eq!(roles, ["user", "assistant", "user", "assistant", "user"]);
    let ids: Vec<&str> = messages[2]["content"]
        .as_array()
        .unwrap()
        .iter()
        .map(|b| b["tool_use_id"].as_str().unwrap())
        .collect();
    assert_eq!(ids, ["t1", "t2", "t3"]);
    assert_eq!(messages[2]["content"][1]["is_error"], true);
    assert_eq!(messages[2]["content"][0]["is_error"], false);
    assert_eq!(messages[4]["content"].as_array().unwrap().len(), 1);
}

#[tokio::test]
async fn m10_3b_a_user_turn_that_does_not_follow_results_stays_a_plain_message() {
    let fake = fake().await;
    fake.enqueue("POST", MESSAGES, Reply::anthropic_text("ok"));
    let client = anthropic_client(&fake, "claude-haiku-4-5");
    let turns = vec![
        user("a"),
        Turn::Assistant(AssistantTurn {
            text: "hi".into(),
            tool_calls: vec![],
            native: json!({"role": "assistant", "content": [{"type": "text", "text": "hi"}]}),
        }),
        user("b"),
    ];
    client.chat(&request(&turns, &[])).await.unwrap();
    let messages = fake.requests_for("POST", MESSAGES)[0].json()["messages"].clone();
    assert_eq!(messages[2], json!({"role": "user", "content": "b"}));
}

#[tokio::test]
async fn m10_3b_text_with_special_characters_survives_the_json_encoding() {
    let fake = fake().await;
    fake.enqueue("POST", MESSAGES, Reply::anthropic_text("ok"));
    let client = anthropic_client(&fake, "claude-haiku-4-5");
    let nasty = "line1\r\nline2\t\"q\" \\ \u{0}\u{1f}\u{2028} \u{1f40d} </script> {\"a\":1}";
    let turns = vec![
        user(nasty),
        assistant_with_tool_use(&["t"]),
        Turn::ToolResults(vec![result("t", nasty, true)]),
    ];
    let req = ChatRequest::new(nasty, &turns, &[]);
    client.chat(&req).await.unwrap();
    let body = fake.requests_for("POST", MESSAGES)[0].json();
    assert_eq!(body["system"], nasty);
    assert_eq!(body["messages"][0]["content"], nasty);
    assert_eq!(body["messages"][2]["content"][0]["content"], nasty);
}

#[tokio::test]
async fn m10_3b_stop_reasons_tool_use_and_refusal_variants() {
    let cases: Vec<(Value, StopReason)> = vec![
        (
            json!({"content": [], "stop_reason": "tool_use"}),
            StopReason::ToolUse,
        ),
        (
            json!({"content": [], "stop_reason": "refusal"}),
            StopReason::Refusal {
                category: None,
                explanation: None,
            },
        ),
        (
            json!({"content": [], "stop_reason": "refusal", "stop_details": null}),
            StopReason::Refusal {
                category: None,
                explanation: None,
            },
        ),
        (
            json!({"content": [], "stop_reason": "refusal", "stop_details": {"category": "x"}}),
            StopReason::Refusal {
                category: Some("x".into()),
                explanation: None,
            },
        ),
        (
            json!({"content": [], "stop_reason": "refusal", "stop_details": {"explanation": "why"}}),
            StopReason::Refusal {
                category: None,
                explanation: Some("why".into()),
            },
        ),
    ];
    for (body, expected) in cases {
        let fake = fake().await;
        fake.enqueue("POST", MESSAGES, Reply::json(200, &body));
        let client = anthropic_client(&fake, "claude-opus-5-5");
        let turns = [user("x")];
        let response = client.chat(&request(&turns, &[])).await.unwrap();
        assert_eq!(response.stop, expected, "{body}");
    }
}

#[tokio::test]
async fn m10_3b_usage_with_and_without_cache_reads_or_missing_entirely() {
    let cases: Vec<(Value, (u64, u64, u64))> = vec![
        (
            json!({"content": [], "stop_reason": "end_turn",
                   "usage": {"input_tokens": 7, "output_tokens": 3, "cache_read_input_tokens": 90}}),
            (7, 3, 90),
        ),
        (
            json!({"content": [], "stop_reason": "end_turn",
                   "usage": {"input_tokens": 7, "output_tokens": 3}}),
            (7, 3, 0),
        ),
        (json!({"content": [], "stop_reason": "end_turn"}), (0, 0, 0)),
        (
            json!({"content": [], "stop_reason": "end_turn",
                   "usage": {"input_tokens": -1, "output_tokens": 1.5, "cache_read_input_tokens": "x"}}),
            (0, 0, 0),
        ),
    ];
    for (body, (i, o, c)) in cases {
        let fake = fake().await;
        fake.enqueue("POST", MESSAGES, Reply::json(200, &body));
        let client = anthropic_client(&fake, "claude-opus-5-5");
        let turns = [user("x")];
        let usage = client.chat(&request(&turns, &[])).await.unwrap().usage;
        assert_eq!(
            (
                usage.input_tokens,
                usage.output_tokens,
                usage.cache_read_tokens
            ),
            (i, o, c),
            "{body}"
        );
    }
}

#[tokio::test]
async fn m10_3b_no_key_means_no_key_header() {
    let fake = fake().await;
    fake.enqueue("POST", MESSAGES, Reply::anthropic_text("ok"));
    let client = Client::new(
        Endpoint::new(
            ProviderKind::Anthropic,
            fake.base_url(),
            "claude-haiku-4-5",
            None,
        ),
        ClientOptions::default(),
    )
    .unwrap();
    let turns = [user("x")];
    client.chat(&request(&turns, &[])).await.unwrap();
    let sent = &fake.requests_for("POST", MESSAGES)[0];
    assert_eq!(sent.header("x-api-key"), None);
    assert_eq!(sent.header("anthropic-version"), Some("2026-10-21"));
}

#[tokio::test]
async fn m10_3b_list_models_paging_limit_and_odd_pages() {
    // limit=1000 on every page, after_id only after the first.
    let fake = fake().await;
    fake.enqueue(
        "GET",
        "/v1/models",
        Reply::json(
            200,
            &json!({"data": [{"id": "b"}, {"id": 5}, {"nope": 1}, {"id": "B"}], "has_more": true, "last_id": "B"}),
        ),
    );
    fake.enqueue(
        "GET",
        "/v1/models",
        Reply::json(200, &json!({"data": [], "has_more": true, "last_id": "z"})),
    );
    fake.enqueue(
        "GET",
        "/v1/models",
        Reply::json(200, &json!({"data": [{"id": "a"}], "has_more": false})),
    );
    let client = anthropic_client(&fake, "");
    // Sorted by code point (uppercase first), non-string and id-less entries skipped.
    assert_eq!(client.list_models().await.unwrap(), ["B", "a", "b"]);
    let sent = fake.requests_for("GET", "/v1/models");
    assert_eq!(sent.len(), 3);
    for request in &sent {
        assert_eq!(request.query_param("limit"), Some("1000"));
    }
    assert_eq!(sent[1].query_param("after_id"), Some("B"));
    assert_eq!(sent[2].query_param("after_id"), Some("z"));
}

#[tokio::test]
async fn m10_3b_list_models_edge_pages() {
    // Empty list.
    let srv = fake().await;
    srv.enqueue("GET", "/v1/models", Reply::json(200, &json!({"data": []})));
    let client = anthropic_client(&srv, "");
    assert_eq!(client.list_models().await.unwrap(), Vec::<String>::new());

    // has_more without last_id must not loop forever.
    let srv = fake().await;
    srv.fallback(
        "GET",
        "/v1/models",
        Reply::json(200, &json!({"data": [{"id": "m"}], "has_more": true})),
    );
    let client = anthropic_client(&srv, "");
    assert_eq!(client.list_models().await.unwrap(), ["m"]);
    assert_eq!(srv.requests_for("GET", "/v1/models").len(), 1);

    // No `data`: invalid response.
    let srv = fake().await;
    srv.enqueue(
        "GET",
        "/v1/models",
        Reply::json(200, &json!({"models": []})),
    );
    let client = anthropic_client(&srv, "");
    assert!(matches!(
        client.list_models().await,
        Err(Error::InvalidResponse { .. })
    ));

    // An error on the second page fails the whole call.
    let srv = fake().await;
    srv.enqueue(
        "GET",
        "/v1/models",
        Reply::json(
            200,
            &json!({"data": [{"id": "a"}], "has_more": true, "last_id": "a"}),
        ),
    );
    srv.enqueue(
        "GET",
        "/v1/models",
        Reply::anthropic_error(401, "authentication_error", "nope"),
    );
    let client = anthropic_client(&srv, "");
    let error = client.list_models().await.unwrap_err();
    assert!(matches!(
        error,
        Error::Http {
            status: 401,
            kind: HttpErrorKind::Auth,
            ..
        }
    ));
}
