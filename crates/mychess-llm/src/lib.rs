//! LLM client for MyChess (spec `docs/specs/m10-3-assistente.md`, section 4,
//! ADR 0021; milestone M10-3b).
//!
//! Layer: Model. The crate depends on no other MyChess crate; `mychess-app`
//! wraps it in effects (the GUI never sees it). It talks to two kinds of
//! providers behind one neutral API:
//!
//! * [`ProviderKind::Anthropic`]: the Messages API
//!   (`POST {base}/v1/messages`, version `2026-10-21`);
//! * [`ProviderKind::OpenAiCompatible`]: chat completions
//!   (`POST {base}/chat/completions`): OpenAI, LM Studio, OpenRouter...;
//! * [`ProviderKind::Ollama`]: the native Ollama API (`POST {base}/api/chat`),
//!   which, unlike `/v1`, lets the request set the context window (D5060).
//!
//! Contents:
//! * [`Endpoint`], [`ApiKey`] and the [`PRESETS`];
//! * the neutral conversation: [`Turn`], [`AssistantTurn`], [`ToolCall`],
//!   [`ToolResult`], [`ToolDef`], [`ChatRequest`], [`ChatResponse`];
//! * [`Client`] with [`Client::chat`] and [`Client::list_models`], retries and
//!   limits ([`ClientOptions`]), errors in [`Error`];
//! * `testing` (feature `testing`): a local fake server for tests.
//!
//! Rules:
//! * The conversation is append-only. [`AssistantTurn::native`] is the
//!   provider's own message and is sent back **unchanged** (unknown blocks such
//!   as `thinking` and `fallback` included); `text` and `tool_calls` are
//!   derived from it for display and execution (D4903).
//! * The API key lives in [`ApiKey`] (wiped on drop, `Debug`/`Display` hide
//!   it), is sent only over `https` or to a loopback host (D4925), is never
//!   logged, and is redacted from provider messages. Redirects are not
//!   followed.
//! * Logs (`tracing`) carry provider, model, status, duration and token
//!   counts only: never the request body, the conversation text or tool
//!   results.
//! * A malformed answer is [`Error::InvalidResponse`], never a panic.
//!
//! TLS: `rustls` with the `ring` provider (installed on first use), as in
//! `mychess-online`, because `aws-lc-rs` carries the OpenSSL license.

mod anthropic;
mod client;
mod conversation;
mod endpoint;
mod error;
mod ollama;
mod openai;
#[cfg(feature = "testing")]
pub mod testing;

pub use client::{Client, ClientOptions};
pub use conversation::{
    AssistantTurn, ChatRequest, ChatResponse, DEFAULT_MAX_TOKENS, Effort, OpenAiTokenField,
    ProviderOptions, StopReason, ToolCall, ToolDef, ToolResult, Turn, Usage,
};
pub use endpoint::{ApiKey, Endpoint, KeyPolicy, PRESETS, Preset, ProviderKind, preset};
pub use error::{Error, HttpErrorKind, MAX_MESSAGE_CHARS, Result};
