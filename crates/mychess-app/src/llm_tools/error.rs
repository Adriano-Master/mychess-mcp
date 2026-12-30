//! Tool errors (spec section 11, D4734).
//!
//! A [`ToolError`] is the answer of a tool that ran but could not do what was
//! asked: the protocol layer turns it into a result with `isError: true` and a
//! `structuredContent` holding the [`ToolErrorBody`]. Protocol-level errors
//! (JSON-RPC) are reserved for malformed requests and never come from here.

use std::fmt;

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::Value;

/// Stable error codes (spec section 11). The set is closed: a new code needs
/// a decision in the spec.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
#[non_exhaustive]
pub enum ErrorCode {
    /// The FEN or the move list does not describe a legal position.
    InvalidPosition,
    /// A move is not legal in its position.
    IllegalMove,
    /// A move path does not name a node of the chapter.
    PathNotFound,
    /// The study id is unknown.
    UnknownStudy,
    /// The chapter number is unknown.
    UnknownChapter,
    /// The database id is unknown.
    UnknownBase,
    /// A `result_id` or `job_id` is unknown or expired.
    UnknownHandle,
    /// `expected_revision` does not match the stored one.
    RevisionConflict,
    /// A path is outside the folders the server may read or write.
    OutsideSandbox,
    /// The target already exists.
    AlreadyExists,
    /// The engine cannot be used.
    EngineUnavailable,
    /// The engine failed during the search.
    EngineFailed,
    /// A needed setting (for example the ECO file) is missing.
    NotConfigured,
    /// The feature cannot answer for this input (for example too many pieces).
    NotAvailable,
    /// An input is above a documented limit.
    LimitExceeded,
    /// A combination of arguments is not allowed (for example two exclusive fields).
    InvalidArguments,
    /// The server is busy with other work.
    Busy,
    /// An online game is in progress in MyChess: assistance is locked.
    OnlineLock,
    /// The server runs with `--read-only`.
    ReadOnly,
    /// An I/O error.
    Io,
    /// A file exists but cannot be read as what it should be.
    CorruptFile,
    /// The request was cancelled.
    Cancelled,
    // The two codes of the live mode (spec M10-2, D5124). The text of these
    // comments reaches the model in the schema of the error body: it says
    // what the code means, not where it was decided.
    /// The MyChess window has not what the tool asks for: no study open, a
    /// database that is not open, a pane that does not exist, or no window
    /// at all.
    WindowUnavailable,
    /// The window did not answer within the time the live mode allows.
    Timeout,
}

impl ErrorCode {
    /// The code as it appears on the wire.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::InvalidPosition => "invalid_position",
            Self::IllegalMove => "illegal_move",
            Self::PathNotFound => "path_not_found",
            Self::UnknownStudy => "unknown_study",
            Self::UnknownChapter => "unknown_chapter",
            Self::UnknownBase => "unknown_base",
            Self::UnknownHandle => "unknown_handle",
            Self::RevisionConflict => "revision_conflict",
            Self::OutsideSandbox => "outside_sandbox",
            Self::AlreadyExists => "already_exists",
            Self::EngineUnavailable => "engine_unavailable",
            Self::EngineFailed => "engine_failed",
            Self::NotConfigured => "not_configured",
            Self::NotAvailable => "not_available",
            Self::LimitExceeded => "limit_exceeded",
            Self::InvalidArguments => "invalid_arguments",
            Self::Busy => "busy",
            Self::OnlineLock => "online_lock",
            Self::ReadOnly => "read_only",
            Self::Io => "io",
            Self::CorruptFile => "corrupt_file",
            Self::Cancelled => "cancelled",
            Self::WindowUnavailable => "window_unavailable",
            Self::Timeout => "timeout",
        }
    }
}

impl fmt::Display for ErrorCode {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

/// The `structuredContent` of an error result.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct ToolErrorBody {
    /// Stable machine-readable code.
    pub code: ErrorCode,
    /// What was wrong.
    pub message: String,
    /// How to fix it, when there is a way.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub hint: Option<String>,
    /// Extra structured facts (for example the legal moves).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub details: Option<Value>,
}

/// An error a tool reports to the LLM (`isError: true`).
#[derive(Debug, Clone, PartialEq, thiserror::Error)]
#[error("{}: {}", .0.code, .0.message)]
pub struct ToolError(ToolErrorBody);

impl ToolError {
    /// A new error with a code and a message.
    pub fn new(code: ErrorCode, message: impl Into<String>) -> Self {
        Self(ToolErrorBody {
            code,
            message: message.into(),
            hint: None,
            details: None,
        })
    }

    /// Adds the hint that tells the LLM how to correct the call.
    #[must_use]
    pub fn with_hint(mut self, hint: impl Into<String>) -> Self {
        self.0.hint = Some(hint.into());
        self
    }

    /// Adds structured details.
    #[must_use]
    pub fn with_details(mut self, details: Value) -> Self {
        self.0.details = Some(details);
        self
    }

    /// The code.
    #[must_use]
    pub fn code(&self) -> ErrorCode {
        self.0.code
    }

    /// The hint, if any.
    #[must_use]
    pub fn hint(&self) -> Option<&str> {
        self.0.hint.as_deref()
    }

    /// The body that goes into `structuredContent`.
    #[must_use]
    pub fn body(&self) -> &ToolErrorBody {
        &self.0
    }

    /// A short text for clients that only read text content.
    #[must_use]
    pub fn summary(&self) -> String {
        let mut text = format!("Error {}: {}", self.0.code, self.0.message);
        if let Some(hint) = &self.0.hint {
            text.push_str(" Hint: ");
            text.push_str(hint);
        }
        super::clip_summary(text)
    }
}

/// Why a tool function did not produce its result: always a tool error the
/// LLM can read and fix (`isError: true`, D4800).
#[derive(Debug, Clone, PartialEq, thiserror::Error)]
#[non_exhaustive]
pub enum CallError {
    /// The tool ran and reports a problem to the LLM.
    #[error(transparent)]
    Tool(#[from] ToolError),
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn code_names_match_serde() {
        for code in [
            ErrorCode::InvalidPosition,
            ErrorCode::OnlineLock,
            ErrorCode::OutsideSandbox,
            ErrorCode::Cancelled,
        ] {
            let json = serde_json::to_value(code).expect("serializable");
            assert_eq!(json, Value::String(code.as_str().to_owned()));
        }
    }

    #[test]
    fn summary_includes_code_message_and_hint() {
        let err = ToolError::new(ErrorCode::IllegalMove, "no such move").with_hint("try Nf3");
        assert_eq!(
            err.summary(),
            "Error illegal_move: no such move Hint: try Nf3"
        );
        assert_eq!(err.to_string(), "illegal_move: no such move");
    }

    #[test]
    fn body_omits_empty_fields() {
        let err = ToolError::new(ErrorCode::Io, "disk");
        let json = serde_json::to_value(err.body()).expect("serializable");
        assert_eq!(json, serde_json::json!({"code": "io", "message": "disk"}));
    }
}
