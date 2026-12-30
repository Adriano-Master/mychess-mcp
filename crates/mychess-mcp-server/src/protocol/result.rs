//! Turning tool outcomes into MCP tool results.

use rmcp::ErrorData;
use rmcp::model::{CallToolResult, ContentBlock};
use serde::Serialize;

use mychess_app::llm_tools::{CallError, ErrorCode, ToolError, ToolOutput};

/// The result of a failed tool: `isError: true`, a short text and the
/// [`ToolErrorBody`](mychess_app::llm_tools::ToolErrorBody) as `structuredContent`.
pub(super) fn error_result(error: &ToolError) -> CallToolResult {
    let mut result = CallToolResult::error(vec![ContentBlock::text(error.summary())]);
    result.structured_content = serde_json::to_value(error.body()).ok();
    result
}

/// Answers a tool call: `structuredContent` plus a text summary (D4733), a
/// tool error as an error result, and malformed arguments as a protocol error.
pub(super) fn respond<T: Serialize>(
    outcome: Result<T, CallError>,
    summary: impl FnOnce(&T) -> String,
) -> Result<CallToolResult, ErrorData> {
    match outcome {
        Ok(value) => {
            let structured = serde_json::to_value(&value).map_err(|e| {
                ErrorData::internal_error(format!("cannot serialize the result: {e}"), None)
            })?;
            let mut result = CallToolResult::success(vec![ContentBlock::text(summary(&value))]);
            result.structured_content = Some(structured);
            Ok(result)
        }
        Err(CallError::Tool(error)) => Ok(error_result(&error)),
        // `CallError` is non-exhaustive: an unknown kind is still a tool error.
        Err(_) => Ok(error_result(&ToolError::new(
            ErrorCode::Io,
            "the tool failed for an unknown reason",
        ))),
    }
}

/// Answers a window call of the live mode, whose result the window already
/// built: its summary becomes the text and its JSON the `structuredContent`
/// (spec M10-2, D5170).
// The `Result` matches `respond` and the signature every `#[tool]` has: a
// window answer cannot fail at the protocol level, but the routes return one.
#[allow(clippy::unnecessary_wraps)]
pub(super) fn respond_output(
    outcome: Result<ToolOutput, CallError>,
) -> Result<CallToolResult, ErrorData> {
    match outcome {
        Ok(output) => {
            let mut result = CallToolResult::success(vec![ContentBlock::text(output.summary)]);
            result.structured_content = Some(output.structured);
            Ok(result)
        }
        Err(CallError::Tool(error)) => Ok(error_result(&error)),
        Err(_) => Ok(error_result(&ToolError::new(
            ErrorCode::Io,
            "the tool failed for an unknown reason",
        ))),
    }
}

/// The error code of a finished call, for the log line.
pub(super) fn outcome_label(result: &CallToolResult) -> String {
    if result.is_error == Some(true) {
        result
            .structured_content
            .as_ref()
            .and_then(|v| v.get("code"))
            .and_then(serde_json::Value::as_str)
            .unwrap_or("error")
            .to_owned()
    } else {
        "ok".to_owned()
    }
}
