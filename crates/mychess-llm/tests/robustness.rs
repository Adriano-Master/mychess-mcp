//! Hostile and truncated server answers: never a panic, always `Err` or a
//! response that can be sent back (spec 4.3, D4936).
//!
//! Deterministic stand-in for property tests (the crate has no `proptest`
//! dev-dependency): every prefix of valid answers, every node of a valid
//! answer replaced by odd JSON values, and seeded random bytes.

#![allow(clippy::needless_pass_by_value)]

mod common;

use common::{anthropic_client, fake, openai_client, request, user};
use mychess_llm::testing::{FakeLlm, Reply};
use mychess_llm::{Client, Error, Turn};
use serde_json::{Value, json};

fn anthropic_valid() -> Value {
    json!({
        "id": "msg_1", "type": "message", "role": "assistant", "model": "m",
        "content": [
            {"type": "thinking", "thinking": "t", "signature": "s"},
            {"type": "text", "text": "hello"},
            {"type": "tool_use", "id": "tu1", "name": "position_describe", "input": {"fen": "x"}}
        ],
        "stop_reason": "tool_use",
        "stop_details": {"category": "c", "explanation": "e"},
        "usage": {"input_tokens": 3, "output_tokens": 4, "cache_read_input_tokens": 5}
    })
}

fn openai_valid() -> Value {
    json!({
        "id": "x", "object": "chat.completion",
        "choices": [{
            "index": 0,
            "message": {"role": "assistant", "content": "hello", "refusal": null,
                "tool_calls": [{"id": "c1", "type": "function",
                    "function": {"name": "position_describe", "arguments": "{\"fen\":\"x\"}"}}]},
            "finish_reason": "tool_calls"
        }],
        "usage": {"prompt_tokens": 3, "completion_tokens": 4,
                  "prompt_tokens_details": {"cached_tokens": 1}}
    })
}

fn odd_values() -> Vec<Value> {
    vec![
        Value::Null,
        json!(true),
        json!(0),
        json!(-1),
        json!(1.5e300),
        json!(u64::MAX),
        json!(""),
        json!("x"),
        json!("{\"a\":"),
        json!([]),
        json!({}),
        json!([null]),
        json!({"a": [1]}),
    ]
}

/// Every position of the tree: the path to replace.
fn paths(value: &Value, here: &mut Vec<String>, out: &mut Vec<Vec<String>>) {
    out.push(here.clone());
    match value {
        Value::Object(map) => {
            for (k, v) in map {
                here.push(k.clone());
                paths(v, here, out);
                here.pop();
            }
        }
        Value::Array(items) => {
            for (i, v) in items.iter().enumerate() {
                here.push(i.to_string());
                paths(v, here, out);
                here.pop();
            }
        }
        _ => {}
    }
}

fn replace_at(root: &Value, path: &[String], new: Value) -> Value {
    let Some((head, rest)) = path.split_first() else {
        return new;
    };
    let mut root = root.clone();
    match &mut root {
        Value::Object(map) => {
            if let Some(slot) = map.get_mut(head) {
                *slot = replace_at(slot, rest, new);
            }
        }
        Value::Array(items) => {
            if let Some(slot) = head.parse::<usize>().ok().and_then(|i| items.get_mut(i)) {
                *slot = replace_at(slot, rest, new);
            }
        }
        _ => {}
    }
    root
}

fn delete_at(root: &Value, path: &[String]) -> Value {
    let Some((last, parent)) = path.split_last() else {
        return Value::Null;
    };
    let mut root = root.clone();
    let mut node = &mut root;
    for key in parent {
        node = match node {
            Value::Object(map) => match map.get_mut(key) {
                Some(n) => n,
                None => return root,
            },
            Value::Array(items) => match key.parse::<usize>().ok().and_then(|i| items.get_mut(i)) {
                Some(n) => n,
                None => return root,
            },
            _ => return root,
        };
    }
    if let Value::Object(map) = node {
        map.remove(last);
    }
    root
}

/// The answer must be `Err(InvalidResponse)` or `Ok` and sendable back.
async fn check(client: &Client, fake: &FakeLlm, reply: Reply, label: &str) {
    let path = match client.kind() {
        mychess_llm::ProviderKind::Anthropic => "/v1/messages",
        mychess_llm::ProviderKind::OpenAiCompatible => "/v1/chat/completions",
        mychess_llm::ProviderKind::Ollama => "/api/chat",
    };
    fake.enqueue("POST", path, reply);
    let turns = [user("x")];
    match client.chat(&request(&turns, &[])).await {
        Err(Error::InvalidResponse { .. }) => {}
        Err(other) => panic!("{label}: unexpected error {other:?}"),
        Ok(response) => {
            // The conversation must stay usable: the turn can be resent.
            fake.enqueue("POST", path, Reply::json(200, &json!({"content": [], "stop_reason": "end_turn", "choices": [{"message": {"role": "assistant", "content": ""}, "finish_reason": "stop"}]})));
            let again = [user("x"), Turn::Assistant(response.turn), user("y")];
            let sent = client.chat(&request(&again, &[])).await;
            assert!(
                !matches!(sent, Err(Error::InvalidRequest { .. })),
                "{label}: the accepted answer cannot be sent back: {sent:?}"
            );
        }
    }
}

async fn mutations(valid: Value, client: &Client, fake: &FakeLlm, skip_role: bool) {
    let mut all = Vec::new();
    paths(&valid, &mut Vec::new(), &mut all);
    for path in &all {
        if skip_role && path.last().is_some_and(|k| k == "role") {
            continue;
        }
        for odd in odd_values() {
            let body = replace_at(&valid, path, odd.clone());
            check(
                client,
                fake,
                Reply::json(200, &body),
                &format!("{path:?} -> {odd}"),
            )
            .await;
        }
        let body = delete_at(&valid, path);
        check(
            client,
            fake,
            Reply::json(200, &body),
            &format!("{path:?} deleted"),
        )
        .await;
    }
}

#[tokio::test]
async fn m10_3b_truncated_anthropic_answers_are_invalid_responses() {
    let fake = fake().await;
    let client = anthropic_client(&fake, "claude-opus-5-5");
    // A strict prefix of a JSON object is never valid JSON.
    let bytes = serde_json::to_vec(&anthropic_valid()).unwrap();
    for cut in 0..bytes.len() {
        fake.enqueue(
            "POST",
            "/v1/messages",
            Reply::bytes(200, bytes[..cut].to_vec()),
        );
        let turns = [user("x")];
        let error = client.chat(&request(&turns, &[])).await.unwrap_err();
        assert!(
            matches!(error, Error::InvalidResponse { .. }),
            "{cut}: {error:?}"
        );
    }
}

#[tokio::test]
async fn m10_3b_truncated_openai_answers_are_invalid_responses() {
    let fake = fake().await;
    let client = openai_client(&fake, None);
    let bytes = serde_json::to_vec(&openai_valid()).unwrap();
    for cut in 0..bytes.len() {
        fake.enqueue(
            "POST",
            "/v1/chat/completions",
            Reply::bytes(200, bytes[..cut].to_vec()),
        );
        let turns = [user("x")];
        let error = client.chat(&request(&turns, &[])).await.unwrap_err();
        assert!(
            matches!(error, Error::InvalidResponse { .. }),
            "{cut}: {error:?}"
        );
    }
}

#[tokio::test]
async fn m10_3b_mutated_anthropic_answers_never_panic_and_stay_resendable() {
    let fake = fake().await;
    let client = anthropic_client(&fake, "claude-opus-5-5");
    mutations(anthropic_valid(), &client, &fake, false).await;
}

#[tokio::test]
async fn m10_3b_mutated_openai_answers_never_panic_and_stay_resendable() {
    let fake = fake().await;
    let client = openai_client(&fake, None);
    mutations(openai_valid(), &client, &fake, true).await;
}

#[tokio::test]
async fn m10_3b_random_bytes_are_invalid_responses() {
    // xorshift64, fixed seed.
    let mut state: u64 = 0x9E37_79B9_7F4A_7C15;
    let mut next = move || {
        state ^= state << 13;
        state ^= state >> 7;
        state ^= state << 17;
        state
    };
    for kind_openai in [false, true] {
        let fake = fake().await;
        let client = if kind_openai {
            openai_client(&fake, None)
        } else {
            anthropic_client(&fake, "claude-opus-5-5")
        };
        let path = if kind_openai {
            "/v1/chat/completions"
        } else {
            "/v1/messages"
        };
        for round in 0..150 {
            let len = usize::try_from(next() % 300).unwrap();
            let bytes: Vec<u8> = (0..len)
                .map(|_| u8::try_from(next() & 0xff).unwrap())
                .collect();
            fake.enqueue("POST", path, Reply::bytes(200, bytes));
            let turns = [user("x")];
            let error = client.chat(&request(&turns, &[])).await.unwrap_err();
            assert!(
                matches!(error, Error::InvalidResponse { .. }),
                "{round}: {error:?}"
            );
        }
    }
}

#[tokio::test]
async fn m10_3b_mutated_model_lists_never_panic() {
    let valid = json!({"data": [{"id": "a"}, {"id": "b"}], "has_more": true, "last_id": "b"});
    let mut all = Vec::new();
    paths(&valid, &mut Vec::new(), &mut all);
    for (openai, base) in [(false, "/v1/models"), (true, "/v1/models")] {
        let fake = fake().await;
        let client = if openai {
            openai_client(&fake, None)
        } else {
            anthropic_client(&fake, "")
        };
        for path in &all {
            for odd in odd_values() {
                fake.fallback(
                    "GET",
                    base,
                    Reply::json(200, &replace_at(&valid, path, odd.clone())),
                );
                match client.list_models().await {
                    Ok(ids) => {
                        let mut sorted = ids.clone();
                        sorted.sort();
                        sorted.dedup();
                        assert_eq!(ids, sorted, "{path:?} -> {odd}");
                    }
                    Err(Error::InvalidResponse { .. }) => {}
                    Err(other) => panic!("{path:?} -> {odd}: {other:?}"),
                }
            }
        }
    }
}

#[tokio::test]
async fn m10_3b_openai_message_with_a_null_role_can_be_sent_back() {
    // `role: null` is kept as is in `native`; the next request is then refused
    // locally as InvalidRequest and the conversation is stuck.
    let fake = fake().await;
    let client = openai_client(&fake, None);
    let mut body = openai_valid();
    body["choices"][0]["message"]["role"] = Value::Null;
    check(&client, &fake, Reply::json(200, &body), "null role").await;
}
