//! Provider-neutral conversation, request and response types (D4920, D4922).
//!
//! Every type that may travel inside an app `Effect` is `Debug + Clone +
//! PartialEq`.

use serde_json::Value;

/// Default `max_tokens` of a request (spec 4.2).
pub const DEFAULT_MAX_TOKENS: u32 = 16_000;

/// A tool call asked for by the model.
#[derive(Debug, Clone, PartialEq)]
pub struct ToolCall {
    /// Provider id, echoed back in the matching [`ToolResult::call_id`]. When
    /// an OpenAI-compatible server sends none, the adapter generates
    /// `call_<n>` (`n` counts from 1 inside the message) and also writes it
    /// into [`AssistantTurn::native`].
    pub id: String,
    /// Tool name.
    pub name: String,
    /// Arguments as a JSON object. `{}` when [`ToolCall::invalid_arguments`]
    /// is set.
    pub arguments: Value,
    /// `Some(reason)` when the model's `arguments` text was not a JSON object
    /// (OpenAI-compatible servers send text; small local models break it).
    /// The call must **not** run: the app answers it with an
    /// `invalid_arguments` error result that carries this reason. Always
    /// `None` for Anthropic.
    pub invalid_arguments: Option<String>,
}

impl ToolCall {
    /// A call with valid arguments.
    #[must_use]
    pub fn new(id: impl Into<String>, name: impl Into<String>, arguments: Value) -> Self {
        Self {
            id: id.into(),
            name: name.into(),
            arguments,
            invalid_arguments: None,
        }
    }
}

/// The assistant's message.
///
/// A turn can come back empty (Anthropic `content: []`, OpenAI with no text and
/// no calls). Sending it again is a 400, so the app must **not** append an
/// [`AssistantTurn::is_empty`] turn to the conversation (D4985).
#[derive(Debug, Clone, PartialEq)]
pub struct AssistantTurn {
    /// Visible text (the text blocks concatenated), for display.
    pub text: String,
    /// Tool calls to run, in the order the model made them.
    pub tool_calls: Vec<ToolCall>,
    /// The provider's message exactly as returned (Anthropic:
    /// `{"role":"assistant","content":[...]}`; OpenAI: the `message` object).
    /// It is what is sent back on the next request, unknown blocks
    /// (`thinking`, `fallback`, ...) included (D4903). `text` and
    /// `tool_calls` are derived from it, never the other way around.
    pub native: Value,
}

impl AssistantTurn {
    /// Whether the turn has nothing to show, run or resend: no non-blank text,
    /// no tool calls and no block in `native` (a turn with only `thinking` is
    /// not empty, it must be kept). Such a turn must not be appended to the
    /// conversation (D4985).
    #[must_use]
    pub fn is_empty(&self) -> bool {
        if !self.text.trim().is_empty() || !self.tool_calls.is_empty() {
            return false;
        }
        let blocks = match self.native.get("content") {
            Some(Value::Array(blocks)) => !blocks.is_empty(),
            Some(Value::String(text)) => !text.trim().is_empty(),
            _ => false,
        };
        let calls = self
            .native
            .get("tool_calls")
            .and_then(Value::as_array)
            .is_some_and(|c| !c.is_empty());
        !(blocks || calls)
    }
}

/// The result of one tool call.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ToolResult {
    /// The [`ToolCall::id`] this answers.
    pub call_id: String,
    /// Text given to the model.
    pub content: String,
    /// Whether the call failed (the OpenAI format has no flag: the error text
    /// is simply the content).
    pub is_error: bool,
}

/// One turn of the conversation. The list only ever grows (D4903).
#[derive(Debug, Clone, PartialEq)]
pub enum Turn {
    /// The user's message.
    User {
        /// Text.
        text: String,
    },
    /// The model's message.
    Assistant(AssistantTurn),
    /// The results of **all** the calls of the previous assistant turn, in the
    /// order of the calls. A `User` turn right after it is sent in the same
    /// Anthropic message (D4948).
    ToolResults(Vec<ToolResult>),
}

/// A tool offered to the model (the app converts from its own catalog).
#[derive(Debug, Clone, PartialEq)]
pub struct ToolDef {
    /// Tool name.
    pub name: String,
    /// What it does.
    pub description: String,
    /// JSON Schema of the arguments object.
    pub input_schema: Value,
}

/// Anthropic `output_config.effort`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Effort {
    /// `low`.
    Low,
    /// `medium`.
    Medium,
    /// `high`.
    High,
}

impl Effort {
    /// The API value.
    #[must_use]
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Low => "low",
            Self::Medium => "medium",
            Self::High => "high",
        }
    }
}

/// Which field carries the output limit in the OpenAI-compatible adapter
/// (D4980).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum OpenAiTokenField {
    /// `max_tokens` (works with local servers and most gateways).
    #[default]
    MaxTokens,
    /// `max_completion_tokens` (the current OpenAI models).
    MaxCompletionTokens,
}

/// Provider-specific knobs (ignored by the adapters they do not concern).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ProviderOptions {
    /// Anthropic: `output_config.effort`; `None` sends nothing.
    pub effort: Option<Effort>,
    /// Anthropic: server-side fallback for the models that support it
    /// (D4924).
    pub server_fallback: bool,
    /// OpenAI-compatible: the field of the output limit (D4980). Anthropic
    /// ignores it.
    pub openai_token_field: OpenAiTokenField,
    /// Ollama: the context window sent as `options.num_ctx` (D5061), capped at
    /// the model's own maximum when the server reports it. `None` leaves the
    /// server's default. Other adapters ignore it.
    pub ollama_num_ctx: Option<u32>,
}

impl Default for ProviderOptions {
    /// No effort, fallback on. (The app's own default effort is `medium`,
    /// D4943; it sets it from the preferences.)
    fn default() -> Self {
        Self {
            effort: None,
            server_fallback: true,
            openai_token_field: OpenAiTokenField::MaxTokens,
            ollama_num_ctx: None,
        }
    }
}

/// One call to the model.
#[derive(Debug, Clone)]
pub struct ChatRequest<'a> {
    /// System prompt (may be empty).
    pub system: String,
    /// The conversation so far; ends with a `User` or `ToolResults` turn.
    pub turns: &'a [Turn],
    /// Tools offered (may be empty).
    pub tools: &'a [ToolDef],
    /// Output limit, see [`DEFAULT_MAX_TOKENS`].
    pub max_tokens: u32,
    /// Provider-specific options.
    pub options: ProviderOptions,
}

impl<'a> ChatRequest<'a> {
    /// A request with [`DEFAULT_MAX_TOKENS`] and the default options.
    #[must_use]
    pub fn new(system: impl Into<String>, turns: &'a [Turn], tools: &'a [ToolDef]) -> Self {
        Self {
            system: system.into(),
            turns,
            tools,
            max_tokens: DEFAULT_MAX_TOKENS,
            options: ProviderOptions::default(),
        }
    }
}

/// Why the model stopped.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum StopReason {
    /// Finished its answer.
    EndTurn,
    /// Wants tool results.
    ToolUse,
    /// Hit `max_tokens` (the answer, or the tool arguments, may be cut).
    MaxTokens,
    /// The model (or its safety filter) refused.
    Refusal {
        /// Provider category, when given.
        category: Option<String>,
        /// Provider explanation, when given.
        explanation: Option<String>,
    },
    /// Anything else, verbatim (`pause_turn`, unknown values).
    Other(String),
}

/// Token counters; zeros when the provider does not report them.
#[allow(clippy::struct_field_names)]
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Usage {
    /// Input tokens (not counting cache reads on Anthropic).
    pub input_tokens: u64,
    /// Output tokens.
    pub output_tokens: u64,
    /// Input tokens served from the prompt cache.
    pub cache_read_tokens: u64,
}

/// The model's answer.
#[derive(Debug, Clone, PartialEq)]
pub struct ChatResponse {
    /// The assistant turn to append to the conversation, unless it
    /// [`is_empty`](AssistantTurn::is_empty) (D4985).
    pub turn: AssistantTurn,
    /// Why it stopped.
    pub stop: StopReason,
    /// Token counters.
    pub usage: Usage,
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    fn turn(text: &str, native: Value) -> AssistantTurn {
        AssistantTurn {
            text: text.to_owned(),
            tool_calls: Vec::new(),
            native,
        }
    }

    #[test]
    fn empty_turn_has_no_text_calls_or_blocks() {
        assert!(turn("", json!({"role":"assistant","content":[]})).is_empty());
        assert!(turn(" \n", json!({"role":"assistant","content":null})).is_empty());
        assert!(turn("", json!({"role":"assistant","content":" "})).is_empty());
    }

    #[test]
    fn ollama_turn_with_only_thinking_is_empty() {
        let only_thinking = json!({"role":"assistant","content":"","thinking":"hmm"});
        assert!(turn("", only_thinking).is_empty());
    }

    #[test]
    fn turn_with_only_thinking_or_calls_is_not_empty() {
        let thinking = json!({"role":"assistant","content":[{"type":"thinking","thinking":"hm"}]});
        assert!(!turn("", thinking).is_empty());
        assert!(!turn("hi", json!({"role":"assistant","content":[]})).is_empty());
        let calls = json!({"role":"assistant","content":null,"tool_calls":[{"id":"a"}]});
        assert!(!turn("", calls).is_empty());
        let mut with_call = turn("", json!({}));
        with_call
            .tool_calls
            .push(ToolCall::new("a", "t", json!({})));
        assert!(!with_call.is_empty());
    }
}
