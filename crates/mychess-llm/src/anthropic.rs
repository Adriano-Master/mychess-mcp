//! Adapter for the Anthropic Messages API (spec 4.2, D4923, D4924).
//!
//! Pure functions: request body, response decoding and model-list paging. The
//! transport lives in `client`.
//!
//! Never sent (400 in version `2026-10-21`): `temperature`, `top_p`, `top_k`,
//! `thinking`, `tool_choice` other than `auto`.

use serde_json::{Map, Value, json};

use crate::conversation::{
    AssistantTurn, ChatRequest, ChatResponse, StopReason, ToolCall, Turn, Usage,
};
use crate::error::{Result, invalid_request, invalid_response};

/// `anthropic-version` header.
pub(crate) const VERSION: &str = "2026-10-21";
/// `anthropic-beta` header value of the server-side fallback.
pub(crate) const FALLBACK_BETA: &str = "server-side-fallback-2026-07-01";
/// Models that accept the server-side fallback.
pub(crate) const FALLBACK_MODELS: [&str; 4] = [
    "claude-opus-5-5",
    "claude-opus-5",
    "claude-sonnet-5-5",
    "claude-fable-5-1",
];
/// Page size asked from `/v1/models`.
pub(crate) const MODELS_PAGE_LIMIT: u32 = 1000;

/// Whether the fallback header and field go out for this model and option.
pub(crate) fn use_fallback(model: &str, enabled: bool) -> bool {
    enabled && FALLBACK_MODELS.contains(&model)
}

/// The JSON body of `POST /v1/messages`.
pub(crate) fn build_body(model: &str, req: &ChatRequest<'_>) -> Result<Value> {
    let mut body = Map::new();
    body.insert("model".into(), json!(model));
    body.insert("max_tokens".into(), json!(req.max_tokens));
    if !req.system.is_empty() {
        body.insert("system".into(), json!(req.system));
    }
    body.insert("messages".into(), Value::Array(messages(req.turns)?));
    if !req.tools.is_empty() {
        let tools: Vec<Value> = req
            .tools
            .iter()
            .map(|t| {
                json!({
                    "name": t.name,
                    "description": t.description,
                    "input_schema": t.input_schema,
                })
            })
            .collect();
        body.insert("tools".into(), Value::Array(tools));
    }
    body.insert("cache_control".into(), json!({"type": "ephemeral"}));
    if let Some(effort) = req.options.effort {
        body.insert("output_config".into(), json!({"effort": effort.as_str()}));
    }
    if use_fallback(model, req.options.server_fallback) {
        body.insert("fallbacks".into(), json!("default"));
    }
    Ok(Value::Object(body))
}

fn messages(turns: &[Turn]) -> Result<Vec<Value>> {
    let mut out = Vec::with_capacity(turns.len());
    let mut iter = turns.iter().peekable();
    while let Some(turn) = iter.next() {
        match turn {
            Turn::User { text } => out.push(json!({"role": "user", "content": text})),
            Turn::Assistant(a) => {
                let ok = a.native.get("role").and_then(Value::as_str) == Some("assistant")
                    && a.native.get("content").is_some();
                if !ok {
                    return Err(invalid_request(
                        "an assistant turn does not hold a native assistant message",
                    ));
                }
                out.push(a.native.clone());
            }
            Turn::ToolResults(results) => {
                let mut blocks: Vec<Value> = results
                    .iter()
                    .map(|r| {
                        json!({
                            "type": "tool_result",
                            "tool_use_id": r.call_id,
                            "content": r.content,
                            "is_error": r.is_error,
                        })
                    })
                    .collect();
                // D4948: a user message right after the results shares their
                // message (two consecutive user messages are not needed).
                if let Some(Turn::User { text }) = iter.peek() {
                    blocks.push(json!({"type": "text", "text": text}));
                    iter.next();
                }
                if blocks.is_empty() {
                    return Err(invalid_request("a tool results turn is empty"));
                }
                out.push(json!({"role": "user", "content": blocks}));
            }
        }
    }
    if out.is_empty() {
        return Err(invalid_request("the conversation is empty"));
    }
    Ok(out)
}

fn string_field(value: &Value, key: &str) -> Option<String> {
    value.get(key).and_then(Value::as_str).map(str::to_owned)
}

/// Decodes a `/v1/messages` answer.
pub(crate) fn parse_response(value: &Value) -> Result<ChatResponse> {
    let content = value
        .get("content")
        .and_then(Value::as_array)
        .ok_or_else(|| invalid_response("the answer has no `content` array"))?;
    let mut text = String::new();
    let mut tool_calls = Vec::new();
    for block in content {
        match block.get("type").and_then(Value::as_str) {
            Some("text") => {
                if let Some(t) = block.get("text").and_then(Value::as_str) {
                    text.push_str(t);
                }
            }
            Some("tool_use") => {
                let id = string_field(block, "id")
                    .ok_or_else(|| invalid_response("a `tool_use` block has no `id`"))?;
                let name = string_field(block, "name")
                    .ok_or_else(|| invalid_response("a `tool_use` block has no `name`"))?;
                let input = match block.get("input") {
                    Some(v @ Value::Object(_)) => v.clone(),
                    None | Some(Value::Null) => json!({}),
                    Some(_) => {
                        return Err(invalid_response("a `tool_use` input is not an object"));
                    }
                };
                tool_calls.push(ToolCall::new(id, name, input));
            }
            // `thinking`, `fallback`, unknown types: kept only in `native`.
            _ => {}
        }
    }
    let stop = match value.get("stop_reason").and_then(Value::as_str) {
        Some("end_turn" | "stop_sequence") => StopReason::EndTurn,
        Some("tool_use") => StopReason::ToolUse,
        Some("max_tokens") => StopReason::MaxTokens,
        Some("refusal") => {
            let details = value.get("stop_details");
            StopReason::Refusal {
                category: details.and_then(|d| string_field(d, "category")),
                explanation: details.and_then(|d| string_field(d, "explanation")),
            }
        }
        Some(other) => StopReason::Other(other.to_owned()),
        None => StopReason::Other("missing".to_owned()),
    };
    let usage = value.get("usage").map_or_else(Usage::default, |u| Usage {
        input_tokens: u.get("input_tokens").and_then(Value::as_u64).unwrap_or(0),
        output_tokens: u.get("output_tokens").and_then(Value::as_u64).unwrap_or(0),
        cache_read_tokens: u
            .get("cache_read_input_tokens")
            .and_then(Value::as_u64)
            .unwrap_or(0),
    });
    Ok(ChatResponse {
        turn: AssistantTurn {
            text,
            tool_calls,
            native: json!({"role": "assistant", "content": content}),
        },
        stop,
        usage,
    })
}

/// One page of `/v1/models`.
#[derive(Debug, PartialEq, Eq)]
pub(crate) struct ModelsPage {
    pub(crate) ids: Vec<String>,
    /// The `after_id` of the next page, when there is one.
    pub(crate) next: Option<String>,
}

pub(crate) fn parse_models_page(value: &Value) -> Result<ModelsPage> {
    let data = value
        .get("data")
        .and_then(Value::as_array)
        .ok_or_else(|| invalid_response("the model list has no `data` array"))?;
    let ids = data
        .iter()
        .filter_map(|m| m.get("id").and_then(Value::as_str))
        .map(str::to_owned)
        .collect();
    let has_more = value
        .get("has_more")
        .and_then(Value::as_bool)
        .unwrap_or(false);
    let next = if has_more {
        string_field(value, "last_id")
    } else {
        None
    };
    Ok(ModelsPage { ids, next })
}

/// Extracts `error.message` from an error body.
pub(crate) fn error_message(value: &Value) -> Option<String> {
    value
        .get("error")?
        .get("message")?
        .as_str()
        .map(str::to_owned)
}
