//! Gaps of the native Ollama adapter (spec 13, D5060-D5063, D5066-D5069):
//! the real wire format, odd `done_reason`s, `/api/show` variants, other
//! providers never getting the context, and hostile bodies.

#![allow(
    clippy::needless_pass_by_value,
    clippy::assert_is_empty,
    clippy::unwrap_used
)]

mod common;

use common::{anthropic_client, fake, openai_client, request, tool_defs, user};
use mychess_llm::testing::{FakeLlm, Reply};
use mychess_llm::{
    AssistantTurn, Client, ClientOptions, Endpoint, Error, ProviderKind, StopReason, ToolResult,
    Turn,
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

fn result(id: &str, content: &str) -> ToolResult {
    ToolResult {
        call_id: id.to_owned(),
        content: content.to_owned(),
        is_error: false,
    }
}

/// The body a real Ollama returned (verified by the orchestrator).
fn real_reply() -> Value {
    json!({
        "model": "qwen3", "created_at": "2026-01-01T00:00:00Z",
        "done": true, "done_reason": "stop",
        "message": {"role": "assistant", "content": "", "thinking": "I should validate e4",
            "tool_calls": [{"id": "call_vrj85rse",
                "function": {"index": 0, "name": "moves_validate", "arguments": {"moves": ["e4"]}}}]},
        "prompt_eval_count": 78, "eval_count": 226
    })
}

#[tokio::test]
async fn real_wire_format_is_a_tool_use_and_resends_cleanly() {
    let fake = fake().await;
    fake.enqueue("POST", CHAT, Reply::json(200, &real_reply()));
    fake.enqueue("POST", CHAT, Reply::ollama_text("The move e4 is valid."));
    let client = client(&fake);
    let turns = [user("is e4 valid?")];
    let r = client.chat(&request(&turns, &[])).await.unwrap();
    assert_eq!(r.stop, StopReason::ToolUse);
    assert_eq!(r.turn.text, "");
    assert_eq!(r.turn.tool_calls.len(), 1);
    let c = &r.turn.tool_calls[0];
    assert_eq!(
        (c.id.as_str(), c.name.as_str()),
        ("call_vrj85rse", "moves_validate")
    );
    assert_eq!(c.arguments, json!({"moves": ["e4"]}));
    assert!(c.invalid_arguments.is_none());
    assert_eq!((r.usage.input_tokens, r.usage.output_tokens), (78, 226));

    let again = vec![
        user("is e4 valid?"),
        Turn::Assistant(r.turn),
        Turn::ToolResults(vec![result("call_vrj85rse", "valid")]),
    ];
    let r2 = client.chat(&request(&again, &[])).await.unwrap();
    assert_eq!(r2.turn.text, "The move e4 is valid.");
    let body = fake.requests_for("POST", CHAT)[1].json();
    let m = body["messages"].as_array().unwrap();
    assert_eq!(m.len(), 4);
    assert!(m[2].get("thinking").is_none());
    assert_eq!(
        m[2]["tool_calls"][0]["function"]["arguments"],
        json!({"moves": ["e4"]})
    );
    assert_eq!(m[2]["tool_calls"][0]["id"], "call_vrj85rse");
    assert_eq!(
        m[3],
        json!({"role": "tool", "content": "valid", "tool_name": "moves_validate"})
    );
}

#[tokio::test]
async fn several_calls_mixed_ids_and_duplicates_keep_order_and_tool_names() {
    let fake = fake().await;
    let message = json!({"role": "assistant", "content": "", "tool_calls": [
        {"id": "dup", "function": {"name": "alpha", "arguments": {}}},
        {"function": {"name": "beta", "arguments": {"a": 1}}},
        {"id": "dup", "function": {"name": "gamma", "arguments": {}}},
        {"id": "", "function": {"name": "delta", "arguments": {}}},
    ]});
    fake.enqueue(
        "POST",
        CHAT,
        Reply::ollama_message(&message, "stop", (1, 1)),
    );
    fake.enqueue("POST", CHAT, Reply::ollama_text("ok"));
    let client = client(&fake);
    let turns = [user("go")];
    let r = client.chat(&request(&turns, &[])).await.unwrap();
    let names: Vec<&str> = r.turn.tool_calls.iter().map(|c| c.name.as_str()).collect();
    assert_eq!(names, ["alpha", "beta", "gamma", "delta"]);
    // Every call that has a result needs an id to answer to; the generated
    // ones must be non-empty and distinct from the server ones.
    for c in &r.turn.tool_calls {
        assert!(!c.id.is_empty());
    }
    let generated: Vec<&str> = r.turn.tool_calls.iter().map(|c| c.id.as_str()).collect();
    assert_ne!(generated[1], "dup");
    assert_ne!(generated[1], generated[3]);

    // Results for the calls whose ids are unique, in order.
    let results = vec![result(generated[1], "rb"), result(generated[3], "rd")];
    let again = vec![
        user("go"),
        Turn::Assistant(r.turn),
        Turn::ToolResults(results),
    ];
    client.chat(&request(&again, &[])).await.unwrap();
    let body = fake.requests_for("POST", CHAT)[1].json();
    let m = body["messages"].as_array().unwrap();
    assert_eq!(m[3]["tool_name"], "beta");
    assert_eq!(m[3]["content"], "rb");
    assert_eq!(m[4]["tool_name"], "delta");
    assert_eq!(m[4]["content"], "rd");
}

#[tokio::test]
async fn missing_done_reason_defaults_by_presence_of_calls() {
    for (with_calls, expected) in [(false, StopReason::EndTurn), (true, StopReason::ToolUse)] {
        let fake = fake().await;
        let mut message = json!({"role": "assistant", "content": "x"});
        if with_calls {
            message["tool_calls"] = json!([{"function": {"name": "t", "arguments": {}}}]);
        }
        fake.enqueue("POST", CHAT, Reply::json(200, &json!({"message": message})));
        let turns = [user("Hi")];
        let r = client(&fake).chat(&request(&turns, &[])).await.unwrap();
        assert_eq!(r.stop, expected);
        assert_eq!(
            (r.usage.input_tokens, r.usage.output_tokens),
            (0, 0),
            "missing counts are zero"
        );
    }
}

#[tokio::test]
async fn length_and_unknown_reasons_with_and_without_calls() {
    let call = json!([{"function": {"name": "t", "arguments": {}}}]);
    let cases = [
        ("length", false, StopReason::MaxTokens),
        ("load", false, StopReason::Other("load".to_owned())),
        ("whatever", false, StopReason::Other("whatever".to_owned())),
        ("load", true, StopReason::ToolUse),
        ("stop", true, StopReason::ToolUse),
    ];
    for (reason, calls, expected) in cases {
        let fake = fake().await;
        let mut message = json!({"role": "assistant", "content": "x"});
        if calls {
            message["tool_calls"] = call.clone();
        }
        fake.enqueue(
            "POST",
            CHAT,
            Reply::ollama_message(&message, reason, (1, 2)),
        );
        let turns = [user("Hi")];
        let r = client(&fake).chat(&request(&turns, &[])).await.unwrap();
        assert_eq!(r.stop, expected, "{reason} calls={calls}");
    }
}

#[tokio::test]
async fn non_string_done_reason_and_negative_counts_do_not_break() {
    let fake = fake().await;
    fake.enqueue(
        "POST",
        CHAT,
        Reply::json(
            200,
            &json!({"message": {"role": "assistant", "content": "x"},
                "done_reason": 7, "eval_count": -3, "prompt_eval_count": "9"}),
        ),
    );
    let turns = [user("Hi")];
    let r = client(&fake).chat(&request(&turns, &[])).await.unwrap();
    assert_eq!(r.stop, StopReason::EndTurn);
    assert_eq!((r.usage.input_tokens, r.usage.output_tokens), (0, 0));
}

#[tokio::test]
async fn message_absent_null_or_not_an_object_is_invalid_response() {
    for body in [
        json!({"done": true}),
        json!({"message": null}),
        json!({"message": "text"}),
        json!({"message": []}),
        json!([1, 2]),
        json!(null),
    ] {
        let fake = fake().await;
        fake.enqueue("POST", CHAT, Reply::json(200, &body));
        let turns = [user("Hi")];
        let e = client(&fake).chat(&request(&turns, &[])).await.unwrap_err();
        assert!(matches!(e, Error::InvalidResponse { .. }), "{body}: {e:?}");
    }
}

async fn sent_num_ctx(show: Option<Reply>, requested: u32) -> Value {
    let fake = fake().await;
    if let Some(show) = show {
        fake.enqueue("POST", SHOW, show);
    }
    fake.enqueue("POST", CHAT, Reply::ollama_text("x"));
    let turns = [user("Hi")];
    let mut req = request(&turns, &[]);
    req.options.ollama_num_ctx = Some(requested);
    client(&fake).chat(&req).await.unwrap();
    fake.requests_for("POST", CHAT)[0].json()["options"]["num_ctx"].clone()
}

#[tokio::test]
async fn show_variants_decide_the_context_sent() {
    // No context_length key: the requested value stands.
    let none = Reply::json(200, &json!({"model_info": {"general.architecture": "x"}}));
    assert_eq!(sent_num_ctx(Some(none), 20_000).await, 20_000);
    // Several keys: the largest is the limit.
    let many = Reply::json(
        200,
        &json!({"model_info": {"a.context_length": 4096, "b.context_length": 16_384}}),
    );
    assert_eq!(sent_num_ctx(Some(many), 100_000).await, 16_384);
    // Non-numeric value ignored.
    let text = Reply::json(200, &json!({"model_info": {"a.context_length": "big"}}));
    assert_eq!(sent_num_ctx(Some(text), 20_000).await, 20_000);
    // Zero, negative and float values are no limit.
    let odd = Reply::json(
        200,
        &json!({"model_info": {"a.context_length": 0, "b.context_length": -5, "c.context_length": 1.5}}),
    );
    assert_eq!(sent_num_ctx(Some(odd), 20_000).await, 20_000);
    // model_info of the wrong type, or the body not JSON.
    let wrong = Reply::json(200, &json!({"model_info": [1]}));
    assert_eq!(sent_num_ctx(Some(wrong), 20_000).await, 20_000);
    let junk = Reply::text(200, "not json at all");
    assert_eq!(sent_num_ctx(Some(junk), 20_000).await, 20_000);
    // HTTP errors.
    assert_eq!(
        sent_num_ctx(Some(Reply::ollama_error(404, "no such model")), 20_000).await,
        20_000
    );
    // Equal to the limit and a huge limit.
    assert_eq!(
        sent_num_ctx(Some(Reply::ollama_show("g", 8192)), 8192).await,
        8192
    );
    let huge = Reply::json(200, &json!({"model_info": {"a.context_length": u64::MAX}}));
    assert_eq!(sent_num_ctx(Some(huge), 20_000).await, 20_000);
}

#[tokio::test]
async fn show_failure_does_not_block_the_chat_even_when_the_answer_is_cut() {
    let fake = fake().await;
    let cut = Reply::bytes(200, br#"{"model_info":{"a.context_len"#.to_vec());
    fake.enqueue("POST", SHOW, cut);
    fake.enqueue("POST", CHAT, Reply::ollama_text("x"));
    let turns = [user("Hi")];
    let mut req = request(&turns, &[]);
    req.options.ollama_num_ctx = Some(4096);
    assert!(client(&fake).chat(&req).await.is_ok());
}

#[tokio::test]
async fn context_is_not_sent_to_other_providers() {
    // Anthropic.
    let fake1 = fake().await;
    fake1.enqueue("POST", "/v1/messages", Reply::anthropic_text("x"));
    let turns = [user("Hi")];
    let mut req = request(&turns, &[]);
    req.options.ollama_num_ctx = Some(32_768);
    anthropic_client(&fake1, "claude-opus-5-5")
        .chat(&req)
        .await
        .unwrap();
    let body = fake1.requests_for("POST", "/v1/messages")[0].json();
    assert!(!body.to_string().contains("num_ctx"), "{body}");
    assert!(body.get("options").is_none());
    // OpenAI-compatible.
    let fake2 = fake().await;
    fake2.enqueue("POST", "/v1/chat/completions", Reply::openai_text("x"));
    openai_client(&fake2, None).chat(&req).await.unwrap();
    let body = fake2.requests_for("POST", "/v1/chat/completions")[0].json();
    assert!(!body.to_string().contains("num_ctx"), "{body}");
    assert!(body.get("options").is_none());
    // And neither asked /api/show.
    assert!(fake1.requests_for("POST", SHOW).is_empty());
    assert!(fake2.requests_for("POST", SHOW).is_empty());
}

#[tokio::test]
async fn tool_results_without_a_matching_call_have_no_tool_name() {
    let fake = fake().await;
    fake.enqueue("POST", CHAT, Reply::ollama_text("x"));
    let native = json!({"role": "assistant", "content": "hi"});
    let turns = vec![
        user("Hi"),
        Turn::Assistant(AssistantTurn {
            text: "hi".to_owned(),
            tool_calls: vec![],
            native,
        }),
        Turn::ToolResults(vec![result("ghost", "r")]),
    ];
    let tools = tool_defs();
    client(&fake).chat(&request(&turns, &tools)).await.unwrap();
    let body = fake.requests_for("POST", CHAT)[0].json();
    let last = body["messages"].as_array().unwrap().last().unwrap().clone();
    assert_eq!(last["role"], "tool");
    assert_eq!(last["content"], "r");
}

// ---- robustness ------------------------------------------------------

fn ollama_valid() -> Value {
    real_reply()
}

async fn check(client: &Client, fake: &FakeLlm, reply: Reply, label: &str) {
    fake.enqueue("POST", CHAT, reply);
    let turns = [user("x")];
    match client.chat(&request(&turns, &[])).await {
        Err(Error::InvalidResponse { .. }) => {}
        Err(other) => panic!("{label}: unexpected error {other:?}"),
        Ok(response) => {
            fake.enqueue("POST", CHAT, Reply::ollama_text("ok"));
            let again = [user("x"), Turn::Assistant(response.turn), user("y")];
            let sent = client.chat(&request(&again, &[])).await;
            assert!(
                !matches!(sent, Err(Error::InvalidRequest { .. })),
                "{label}: cannot be sent back: {sent:?}"
            );
        }
    }
}

fn walk(value: &Value, here: &mut Vec<String>, out: &mut Vec<Vec<String>>) {
    out.push(here.clone());
    match value {
        Value::Object(map) => {
            for (k, v) in map {
                here.push(k.clone());
                walk(v, here, out);
                here.pop();
            }
        }
        Value::Array(items) => {
            for (i, v) in items.iter().enumerate() {
                here.push(i.to_string());
                walk(v, here, out);
                here.pop();
            }
        }
        _ => {}
    }
}

fn edit(root: &Value, path: &[String], new: Option<&Value>) -> Value {
    let Some((head, rest)) = path.split_first() else {
        return new.cloned().unwrap_or(Value::Null);
    };
    let mut root = root.clone();
    match &mut root {
        Value::Object(map) => {
            if rest.is_empty() && new.is_none() {
                map.remove(head);
            } else if let Some(slot) = map.get_mut(head) {
                *slot = edit(slot, rest, new);
            }
        }
        Value::Array(items) => {
            if let Some(i) = head.parse::<usize>().ok().filter(|i| *i < items.len()) {
                if rest.is_empty() && new.is_none() {
                    items.remove(i);
                } else {
                    items[i] = edit(&items[i], rest, new);
                }
            }
        }
        _ => {}
    }
    root
}

#[tokio::test]
async fn hostile_ollama_answers_never_panic() {
    let fake = fake().await;
    let client = client(&fake);
    let valid = ollama_valid();
    let odd = [
        Value::Null,
        json!(true),
        json!(-1),
        json!(1.5e300),
        json!(u64::MAX),
        json!(""),
        json!("{\"a\":"),
        json!([]),
        json!({}),
        json!([null]),
        json!({"a": [1]}),
    ];
    let mut paths = Vec::new();
    walk(&valid, &mut Vec::new(), &mut paths);
    for path in &paths {
        for o in &odd {
            let body = edit(&valid, path, Some(o));
            check(
                &client,
                &fake,
                Reply::json(200, &body),
                &format!("{path:?} -> {o}"),
            )
            .await;
        }
        let body = edit(&valid, path, None);
        check(
            &client,
            &fake,
            Reply::json(200, &body),
            &format!("{path:?} deleted"),
        )
        .await;
    }
}

#[tokio::test]
async fn truncated_and_random_ollama_bodies_are_invalid_responses() {
    let fake = fake().await;
    let client = client(&fake);
    let bytes = serde_json::to_vec(&ollama_valid()).unwrap();
    for cut in 0..bytes.len() {
        fake.enqueue("POST", CHAT, Reply::bytes(200, bytes[..cut].to_vec()));
        let turns = [user("x")];
        let e = client.chat(&request(&turns, &[])).await.unwrap_err();
        assert!(
            matches!(e, Error::InvalidResponse { .. }),
            "cut {cut}: {e:?}"
        );
    }
    // Seeded pseudo-random bytes (xorshift).
    let mut s: u64 = 0x9E37_79B9_7F4A_7C15;
    for _ in 0..64 {
        let mut buf = Vec::new();
        for _ in 0..48 {
            s ^= s << 13;
            s ^= s >> 7;
            s ^= s << 17;
            buf.push(s.to_le_bytes()[0]);
        }
        fake.enqueue("POST", CHAT, Reply::bytes(200, buf));
        let turns = [user("x")];
        let e = client.chat(&request(&turns, &[])).await.unwrap_err();
        assert!(matches!(e, Error::InvalidResponse { .. }), "{e:?}");
    }
}
