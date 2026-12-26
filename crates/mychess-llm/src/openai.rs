//! Adapter for OpenAI-style chat completions (spec 4.3, D4926). Tolerant with
//! the local servers (Ollama, LM Studio) that deviate from the original.
//!
//! Pure functions; the transport lives in `client`.

use std::collections::HashSet;

use serde_json::{Map, Value, json};

use crate::conversation::{
    AssistantTurn, ChatRequest, ChatResponse, OpenAiTokenField, StopReason, ToolCall, Turn, Usage,
};
use crate::error::{Result, clip, invalid_request, invalid_response};

/// Longest slice of the model's bad `arguments` text echoed in
/// [`ToolCall::invalid_arguments`].
const MAX_ECHO_CHARS: usize = 200;

/// The JSON body of `POST /chat/completions`.
pub(crate) fn build_body(model: &str, req: &ChatRequest<'_>) -> Result<Value> {
    let mut messages = Vec::with_capacity(req.turns.len() + 1);
    if !req.system.is_empty() {
        messages.push(json!({"role": "system", "content": req.system}));
    }
    for turn in req.turns {
        match turn {
            Turn::User { text } => messages.push(json!({"role": "user", "content": text})),
            Turn::Assistant(a) => {
                let ok = a.native.is_object()
                    && a.native.get("role").and_then(Value::as_str) == Some("assistant");
                if !ok {
                    return Err(invalid_request(
                        "an assistant turn does not hold a native assistant message",
                    ));
                }
                messages.push(a.native.clone());
            }
            Turn::ToolResults(results) => {
                // The format has no `is_error`: an error is just its text.
                for r in results {
                    messages.push(json!({
                        "role": "tool",
                        "tool_call_id": r.call_id,
                        "content": r.content,
                    }));
                }
            }
        }
    }
    if messages.iter().all(|m| m["role"] == "system") {
        return Err(invalid_request("the conversation is empty"));
    }
    let mut body = Map::new();
    body.insert("model".into(), json!(model));
    body.insert("messages".into(), Value::Array(messages));
    if !req.tools.is_empty() {
        let tools: Vec<Value> = req
            .tools
            .iter()
            .map(|t| {
                json!({
                    "type": "function",
                    "function": {
                        "name": t.name,
                        "description": t.description,
                        "parameters": t.input_schema,
                    },
                })
            })
            .collect();
        body.insert("tools".into(), Value::Array(tools));
    }
    let field = match req.options.openai_token_field {
        OpenAiTokenField::MaxTokens => "max_tokens",
        OpenAiTokenField::MaxCompletionTokens => "max_completion_tokens",
    };
    body.insert(field.into(), json!(req.max_tokens));
    body.insert("stream".into(), json!(false));
    Ok(Value::Object(body))
}

/// Text of a `content` that is a string, a list of parts or null.
pub(crate) fn content_text(content: Option<&Value>) -> String {
    match content {
        Some(Value::String(s)) => s.clone(),
        Some(Value::Array(parts)) => parts
            .iter()
            .filter_map(|p| match p {
                Value::String(s) => Some(s.as_str()),
                _ => p.get("text").and_then(Value::as_str),
            })
            .collect(),
        _ => String::new(),
    }
}

/// Arguments as an object, or `Err(reason)` for the app to report.
pub(crate) fn decode_arguments(raw: Option<&Value>) -> (Value, Option<String>) {
    let bad = |what: &str, echo: &str| {
        (
            json!({}),
            Some(format!("{what}: {}", clip(echo, MAX_ECHO_CHARS))),
        )
    };
    match raw {
        None | Some(Value::Null) => (json!({}), None),
        Some(v @ Value::Object(_)) => (v.clone(), None),
        Some(Value::String(s)) if s.trim().is_empty() => (json!({}), None),
        Some(Value::String(s)) => match serde_json::from_str::<Value>(s) {
            Ok(v @ Value::Object(_)) => (v, None),
            Ok(Value::Null) => (json!({}), None),
            Ok(_) => bad("the arguments are not a JSON object", s),
            Err(_) => bad("the arguments are not valid JSON", s),
        },
        Some(other) => bad("the arguments are not a JSON object", &other.to_string()),
    }
}

/// Ids the server sent in a message, so a generated one never collides
/// (D4982).
pub(crate) fn server_ids(native: &Value) -> HashSet<String> {
    native
        .get("tool_calls")
        .and_then(Value::as_array)
        .map(|calls| {
            calls
                .iter()
                .filter_map(|c| c.get("id").and_then(Value::as_str))
                .filter(|id| !id.is_empty())
                .map(str::to_owned)
                .collect()
        })
        .unwrap_or_default()
}

/// `call_<n>` or the next free `call_<k>`; the id is marked as taken.
pub(crate) fn fresh_id(taken: &mut HashSet<String>, start: usize) -> String {
    let mut k = start;
    loop {
        let id = format!("call_{k}");
        if taken.insert(id.clone()) {
            return id;
        }
        k += 1;
    }
}

/// Decodes a `/chat/completions` answer.
pub(crate) fn parse_response(value: &Value) -> Result<ChatResponse> {
    let choice = value
        .get("choices")
        .and_then(Value::as_array)
        .and_then(|c| c.first())
        .ok_or_else(|| invalid_response("the answer has no choices"))?;
    let mut native = choice
        .get("message")
        .filter(|m| m.is_object())
        .cloned()
        .ok_or_else(|| invalid_response("the first choice has no `message`"))?;
    // D4983: the resent message must carry a valid role.
    if native.get("role").and_then(Value::as_str) != Some("assistant") {
        native["role"] = json!("assistant");
    }
    let text = content_text(native.get("content"));

    let mut tool_calls = Vec::new();
    let mut taken = server_ids(&native);
    if let Some(raw_calls) = native.get_mut("tool_calls").and_then(Value::as_array_mut) {
        for (index, raw) in raw_calls.iter_mut().enumerate() {
            let n = index + 1;
            if !raw.is_object() {
                return Err(invalid_response("a tool call is not an object"));
            }
            let id = match raw.get("id").and_then(Value::as_str) {
                Some(id) if !id.is_empty() => id.to_owned(),
                _ => {
                    // The generated id is also written into `native`, so the
                    // resent message and the tool result agree.
                    let id = fresh_id(&mut taken, n);
                    raw["id"] = json!(id);
                    id
                }
            };
            let function = raw
                .get("function")
                .filter(|f| f.is_object())
                .ok_or_else(|| invalid_response("a tool call has no `function`"))?;
            let name = function
                .get("name")
                .and_then(Value::as_str)
                .filter(|n| !n.is_empty())
                .ok_or_else(|| invalid_response("a tool call has no function name"))?
                .to_owned();
            let (arguments, invalid_arguments) = decode_arguments(function.get("arguments"));
            tool_calls.push(ToolCall {
                id,
                name,
                arguments,
                invalid_arguments,
            });
        }
    }

    let refusal = native
        .get("refusal")
        .and_then(Value::as_str)
        .filter(|r| !r.is_empty())
        .map(str::to_owned);
    let stop = match choice.get("finish_reason").and_then(Value::as_str) {
        Some("length") => StopReason::MaxTokens,
        Some("content_filter") => StopReason::Refusal {
            category: Some("content_filter".to_owned()),
            explanation: refusal,
        },
        // Local models report `stop` with tool calls: the calls win.
        Some("stop" | "tool_calls" | "function_call") | None if !tool_calls.is_empty() => {
            StopReason::ToolUse
        }
        // `tool_calls` with no call to run is just the end of the turn (D4988).
        Some("stop" | "tool_calls" | "function_call") | None => match refusal {
            Some(explanation) => StopReason::Refusal {
                category: None,
                explanation: Some(explanation),
            },
            None => StopReason::EndTurn,
        },
        Some(other) => StopReason::Other(other.to_owned()),
    };

    let count = |v: Option<&Value>, key: &str| {
        v.and_then(|u| u.get(key))
            .and_then(Value::as_u64)
            .unwrap_or(0)
    };
    let usage_value = value.get("usage");
    let usage = Usage {
        input_tokens: count(usage_value, "prompt_tokens"),
        output_tokens: count(usage_value, "completion_tokens"),
        cache_read_tokens: count(
            usage_value.and_then(|u| u.get("prompt_tokens_details")),
            "cached_tokens",
        ),
    };
    Ok(ChatResponse {
        turn: AssistantTurn {
            text,
            tool_calls,
            native,
        },
        stop,
        usage,
    })
}

/// Ids of a `/models` answer (`data[].id`; a bare array is accepted too).
pub(crate) fn parse_models(value: &Value) -> Result<Vec<String>> {
    let list = value
        .get("data")
        .and_then(Value::as_array)
        .or_else(|| value.as_array())
        .ok_or_else(|| invalid_response("the model list has no `data` array"))?;
    Ok(list
        .iter()
        .filter_map(|m| m.get("id").and_then(Value::as_str))
        .map(str::to_owned)
        .collect())
}

/// Extracts the provider message of an error body (`error.message`, or a
/// plain `error` string, or `message`).
pub(crate) fn error_message(value: &Value) -> Option<String> {
    let error = value.get("error");
    error
        .and_then(|e| e.get("message"))
        .or(error)
        .or_else(|| value.get("message"))
        .and_then(Value::as_str)
        .map(str::to_owned)
}
