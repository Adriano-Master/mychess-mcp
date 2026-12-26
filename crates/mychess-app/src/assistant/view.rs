//! The snapshot of the assistant that the front-end draws (spec M10-3,
//! D4960). The front-end formats everything with Fluent; the Markdown of an
//! answer comes as text and should be parsed once per [`ChatEntry::id`].

use super::error::AssistantError;
use super::prefs::{AssistantPrefs, AssistantPreset};
use crate::llm_tools::ErrorCode;

/// What the tool line of the panel shows (never the whole data).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ToolActivity {
    /// The tool name, such as `game_add_moves`.
    pub name: String,
    /// Whether the call worked.
    pub ok: bool,
    /// The error code (`illegal_move`...), when it failed.
    pub code: Option<ErrorCode>,
    /// A short line: what was done, or the error message (at most 160
    /// characters).
    pub summary: String,
}

/// A remark in the conversation.
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub enum AssistantWarning {
    /// The answer hit the output limit and was cut.
    Truncated,
    /// The model (or its safety filter) refused.
    Refused {
        /// The provider's category, when given.
        category: Option<String>,
    },
    /// The model stopped for another reason.
    Stopped {
        /// The reason as the provider wrote it (at most 80 characters).
        reason: String,
    },
    /// The limit of rounds of tool calls was reached.
    RoundLimit,
    /// The model answered with nothing (D4985).
    EmptyReply,
    /// A local server cut the answer far below the output limit: the context
    /// window of the model is probably full (D5064).
    ContextFull,
    /// The user cancelled.
    Cancelled,
    /// The conversation is too long to go on.
    ConversationFull,
    /// The text of the user is longer than 8000 characters.
    TextTooLong,
    /// Nothing usable is configured (no model, or a missing key).
    NotConfigured,
    /// A new conversation started because the provider, the address or the
    /// model changed (D4903).
    ConversationRestarted,
}

impl AssistantWarning {
    /// The Fluent key of the line (`assistant-warning-...`).
    #[must_use]
    pub fn message_key(&self) -> &'static str {
        match self {
            AssistantWarning::Truncated => "assistant-warning-truncated",
            AssistantWarning::Refused { .. } => "assistant-warning-refused",
            AssistantWarning::Stopped { .. } => "assistant-warning-stopped",
            AssistantWarning::RoundLimit => "assistant-warning-round-limit",
            AssistantWarning::EmptyReply => "assistant-warning-empty-reply",
            AssistantWarning::ContextFull => "assistant-warning-context-full",
            AssistantWarning::Cancelled => "assistant-warning-cancelled",
            AssistantWarning::ConversationFull => "assistant-warning-conversation-full",
            AssistantWarning::TextTooLong => "assistant-warning-text-too-long",
            AssistantWarning::NotConfigured => "assistant-warning-not-configured",
            AssistantWarning::ConversationRestarted => "assistant-warning-restarted",
        }
    }
}

/// One thing in the scrollable conversation.
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub enum ChatItem {
    /// A message of the user (plain text).
    User(String),
    /// An answer of the model, in Markdown. Links must not be opened.
    Assistant(String),
    /// A tool call and how it went.
    Tool(ToolActivity),
    /// A remark.
    Warning(AssistantWarning),
}

/// A [`ChatItem`] with a number that never repeats inside the conversation
/// (the cache key of the parsed Markdown).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ChatEntry {
    /// Grows with every item, across conversations.
    pub id: u64,
    /// What to draw.
    pub item: ChatItem,
}

/// What the assistant is doing.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub enum AssistantStatus {
    /// Ready for a message.
    Idle,
    /// Waiting for the model ("thinking...", with Cancel).
    WaitingModel,
    /// Running the tool calls of the model.
    RunningTools,
    /// An online game is on: the assistance is locked.
    Blocked,
}

/// Whether a key is kept for the chosen preset.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub enum KeyState {
    /// Not looked up yet (or the look-up failed, see
    /// [`AssistantView::key_error`]).
    Unknown,
    /// No key is kept.
    Absent,
    /// A key is kept.
    Present,
}

/// Where the messages go, for the privacy line of the panel.
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub enum Destination {
    /// A server on this computer (`localhost:11434`).
    Local(String),
    /// Any other host (`api.anthropic.com`, or a machine of the network).
    Remote(String),
    /// No usable address.
    Unset,
}

impl Destination {
    /// Reads the host (and the port, if any) of a base URL.
    #[must_use]
    pub fn of(base_url: &str) -> Destination {
        let text = base_url.trim();
        let Some((scheme, rest)) = text.split_once("://") else {
            return Destination::Unset;
        };
        if !matches!(scheme.to_ascii_lowercase().as_str(), "http" | "https") {
            return Destination::Unset;
        }
        let authority = rest.split(['/', '?', '#']).next().unwrap_or_default();
        let host_port = authority.rsplit('@').next().unwrap_or_default();
        if host_port.is_empty() {
            return Destination::Unset;
        }
        let host = if let Some(inner) = host_port.strip_prefix('[') {
            inner.split(']').next().unwrap_or_default()
        } else {
            host_port.split(':').next().unwrap_or_default()
        };
        let local = host.eq_ignore_ascii_case("localhost")
            || host == "::1"
            || host
                .parse::<std::net::Ipv4Addr>()
                .is_ok_and(|ip| ip.is_loopback());
        if local {
            Destination::Local(host_port.to_owned())
        } else {
            Destination::Remote(host_port.to_owned())
        }
    }
}

/// Token counters of the conversation.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct TokenTotals {
    /// Input tokens.
    pub input: u64,
    /// Output tokens.
    pub output: u64,
    /// Input tokens served from the prompt cache.
    pub cached: u64,
}

/// The state of "Test connection" and "List models".
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub enum ConnectionStatus {
    /// Nothing asked yet.
    Unknown,
    /// A request is on its way.
    Testing,
    /// The server answered.
    Ok {
        /// How many models it lists.
        models: usize,
    },
    /// The server did not answer well.
    Failed(AssistantError),
}

/// Everything the front-end needs to draw the assistant.
#[derive(Debug, Clone)]
pub struct AssistantView<'a> {
    /// Whether the panel is open.
    pub open: bool,
    /// What the assistant is doing.
    pub status: AssistantStatus,
    /// The conversation as drawn.
    pub items: &'a [ChatEntry],
    /// The last failure of a request, with "Try again" when
    /// [`AssistantView::can_retry`].
    pub error: Option<&'a AssistantError>,
    /// Whether "Try again" does something.
    pub can_retry: bool,
    /// The preferences in effect.
    pub prefs: &'a AssistantPrefs,
    /// The preset (the same as `prefs.preset`).
    pub preset: AssistantPreset,
    /// Where the messages go.
    pub destination: Destination,
    /// Tokens used by the conversation.
    pub tokens: TokenTotals,
    /// Whether a message can be sent: a model is chosen, the address is
    /// usable and a key is not known to be missing.
    pub configured: bool,
    /// Whether the preset takes a key at all.
    pub has_key_slot: bool,
    /// Whether the provider refuses requests without a key.
    pub key_required: bool,
    /// Whether a key is kept.
    pub key: KeyState,
    /// A key operation is running.
    pub key_busy: bool,
    /// The last failure of a key operation.
    pub key_error: Option<&'a AssistantError>,
    /// Whether an online game locks the assistant.
    pub blocked: bool,
    /// Whether the conversation is too long to send more.
    pub conversation_full: bool,
    /// Whether the conversation has anything.
    pub conversation_empty: bool,
    /// The models last listed.
    pub models: &'a [String],
    /// "List models" is running.
    pub listing_models: bool,
    /// The result of "Test connection".
    pub connection: &'a ConnectionStatus,
    /// The names of the engines of the app, for the choice of the engine of
    /// `engine_analyze` (`prefs.engine`).
    pub engines: Vec<&'a str>,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn destinations_split_local_and_remote() {
        assert_eq!(
            Destination::of("http://localhost:11434/v1"),
            Destination::Local("localhost:11434".to_owned())
        );
        assert_eq!(
            Destination::of("http://127.0.0.1:1234"),
            Destination::Local("127.0.0.1:1234".to_owned())
        );
        assert_eq!(
            Destination::of("http://[::1]:8080/x"),
            Destination::Local("[::1]:8080".to_owned())
        );
        assert_eq!(
            Destination::of("https://api.anthropic.com"),
            Destination::Remote("api.anthropic.com".to_owned())
        );
        assert_eq!(
            Destination::of("http://192.168.0.5:11434/v1"),
            Destination::Remote("192.168.0.5:11434".to_owned())
        );
        assert_eq!(Destination::of(""), Destination::Unset);
        assert_eq!(Destination::of("ftp://x"), Destination::Unset);
        assert_eq!(
            Destination::of("https://user:pw@host.io/v1"),
            Destination::Remote("host.io".to_owned())
        );
    }
}
