//! Adapter for the native Ollama API (`POST /api/chat`, `stream: false`;
//! spec 13, D5060-D5063). The OpenAI-compatible `/v1` endpoint of Ollama
//! cannot set the context window; this one can (`options.num_ctx`).
//!
//! Pure functions; the transport lives in `client`.

use serde_json::{Map, Value, json};

use crate::conversation::{
    AssistantTurn, ChatRequest, ChatResponse, StopReason, ToolCall, Turn, Usage,
};
use crate::error::{Result, invalid_request, invalid_response};
use crate::openai::{content_text, decode_arguments, fresh_id, server_ids};

/// Name of the tool that produced the result at `position` (of `count`
/// results), found in the assistant turn right before the results. With the
/// same number of results as calls and ids matching in order, the position
/// decides (the server may repeat ids, D5046); otherwise the id does.
fn tool_name<'a>(
    previous: Option<&'a Turn>,
    results: &[crate::conversation::ToolResult],
    position: usize,
) -> Option<&'a str> {
    let Some(Turn::Assistant(a)) = previous else {
        return None;
    };
    let call_id = results.get(position)?.call_id.as_str();
    let in_order = a.tool_calls.len() == results.len()
        && a.tool_calls
            .iter()
            .zip(results)
            .all(|(c, r)| c.id == r.call_id);
    if in_order {
        return a.tool_calls.get(position).map(|c| c.name.as_str());
    }
    a.tool_calls
        .iter()
        .find(|c| c.id == call_id)
        .map(|c| c.name.as_str())
}

/// The JSON body of `POST /api/chat`. `num_ctx` is the context already capped
/// at the model's maximum (D5061).
pub(crate) fn build_body(
    model: &str,
    req: &ChatRequest<'_>,
    num_ctx: Option<u32>,
) -> Result<Value> {
    let mut messages = Vec::with_capacity(req.turns.len() + 1);
    if !req.system.is_empty() {
        messages.push(json!({"role": "system", "content": req.system}));
    }
    for (index, turn) in req.turns.iter().enumerate() {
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
                let mut message = a.native.clone();
                // D5063: the reasoning is not resent (it only costs context).
                if let Some(object) = message.as_object_mut() {
                    object.remove("thinking");
                }
                messages.push(message);
            }
            Turn::ToolResults(results) => {
                let previous = index.checked_sub(1).and_then(|i| req.turns.get(i));
                for (position, r) in results.iter().enumerate() {
                    let mut message = json!({"role": "tool", "content": r.content});
                    if let Some(name) = tool_name(previous, results, position) {
                        message["tool_name"] = json!(name);
                    }
                    messages.push(message);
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
    body.insert("stream".into(), json!(false));
    let mut options = Map::new();
    if let Some(n) = num_ctx {
        options.insert("num_ctx".into(), json!(n));
    }
    options.insert("num_predict".into(), json!(req.max_tokens));
    body.insert("options".into(), Value::Object(options));
    Ok(Value::Object(body))
}

/// Decodes a `/api/chat` answer.
pub(crate) fn parse_response(value: &Value) -> Result<ChatResponse> {
    let mut native = value
        .get("message")
        .filter(|m| m.is_object())
        .cloned()
        .ok_or_else(|| invalid_response("the answer has no `message`"))?;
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
            // The resent message must carry an object: Ollama refuses text.
            raw["function"]["arguments"] = arguments.clone();
            tool_calls.push(ToolCall {
                id,
                name,
                arguments,
                invalid_arguments,
            });
        }
    }

    let stop = match value.get("done_reason").and_then(Value::as_str) {
        Some("length") => StopReason::MaxTokens,
        Some("stop") | None if !tool_calls.is_empty() => StopReason::ToolUse,
        Some("stop") | None => StopReason::EndTurn,
        // Other reasons (`load`, ...) with calls: the calls win.
        Some(_) if !tool_calls.is_empty() => StopReason::ToolUse,
        Some(other) => StopReason::Other(other.to_owned()),
    };

    let count = |key: &str| value.get(key).and_then(Value::as_u64).unwrap_or(0);
    Ok(ChatResponse {
        turn: AssistantTurn {
            text,
            tool_calls,
            native,
        },
        stop,
        usage: Usage {
            input_tokens: count("prompt_eval_count"),
            output_tokens: count("eval_count"),
            cache_read_tokens: 0,
        },
    })
}

/// Names of a `/api/tags` answer (`models[].name`).
pub(crate) fn parse_models(value: &Value) -> Result<Vec<String>> {
    let list = value
        .get("models")
        .and_then(Value::as_array)
        .ok_or_else(|| invalid_response("the model list has no `models` array"))?;
    Ok(list
        .iter()
        .filter_map(|m| m.get("name").or_else(|| m.get("model")))
        .filter_map(Value::as_str)
        .map(str::to_owned)
        .collect())
}

/// The model's own context limit from a `/api/show` answer: the value of the
/// `model_info` key that ends in `.context_length` (the family prefix varies).
pub(crate) fn parse_context_length(value: &Value) -> Option<u32> {
    value
        .get("model_info")?
        .as_object()?
        .iter()
        .filter(|(k, _)| k.ends_with(".context_length"))
        .filter_map(|(_, v)| v.as_u64())
        .filter(|n| *n > 0)
        .map(|n| u32::try_from(n).unwrap_or(u32::MAX))
        .max()
}

/// The context to send: the request capped at the model maximum, if known.
pub(crate) fn effective_context(requested: Option<u32>, model_max: Option<u32>) -> Option<u32> {
    match (requested, model_max) {
        (Some(r), Some(m)) => Some(r.min(m)),
        (r, _) => r,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn context_length_is_read_from_any_family_key() {
        let v = json!({"model_info": {"general.architecture": "gemma3",
            "gemma3.context_length": 131_072, "gemma3.block_count": 34}});
        assert_eq!(parse_context_length(&v), Some(131_072));
        assert_eq!(parse_context_length(&json!({"model_info": {}})), None);
        assert_eq!(parse_context_length(&json!({})), None);
        let text = json!({"model_info": {"x.context_length": "big"}});
        assert_eq!(parse_context_length(&text), None);
    }

    #[test]
    fn context_is_capped_at_the_model_maximum() {
        assert_eq!(effective_context(Some(16_384), Some(8192)), Some(8192));
        assert_eq!(effective_context(Some(4096), Some(8192)), Some(4096));
        assert_eq!(effective_context(Some(4096), None), Some(4096));
        assert_eq!(effective_context(None, Some(8192)), None);
    }

    #[test]
    fn text_arguments_are_normalised_in_native() {
        let v = json!({"message": {"role": "assistant", "content": "",
            "tool_calls": [{"function": {"name": "t", "arguments": "{\"a\":1}"}}]},
            "done": true, "done_reason": "stop"});
        let r = parse_response(&v).expect("parse");
        assert_eq!(r.stop, StopReason::ToolUse);
        assert_eq!(
            r.turn.native["tool_calls"][0]["function"]["arguments"],
            json!({"a": 1})
        );
        assert_eq!(r.turn.tool_calls[0].id, "call_1");
    }
}
