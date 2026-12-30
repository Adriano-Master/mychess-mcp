//! The live mode of the MCP server: what the user configured (spec
//! `docs/specs/m10-2-modo-ao-vivo.md`, section 4.1, D5108 and D5160).
//!
//! The window can serve the MCP tools over local HTTP, so that an LLM client
//! works on the very study and the very position the user is looking at. It
//! is **off by default**: with `[live] enabled = false`, which is what a fresh
//! `preferences.toml` says, no port is ever opened.
//!
//! - `prefs`: the `[live]` settings ([`LivePrefs`]);
//! - `hub`: the [`LiveHub`], which carries a window call across the MVU
//!   ([`LiveMessage`], [`LiveEffect`]) and keeps the ceilings of section 6.3;
//! - `pending`: the [`LiveState`] the controller keeps, with the calls that
//!   wait for work it started.
//!
//! The socket, the token and the presentation file are the
//! `mychess-mcp-server` crate's (`live::serve`), and the window is what turns
//! the mode on (slice d).

mod hub;
mod pending;
mod prefs;

pub(crate) use hub::perform;
pub use hub::{
    LiveEffect, LiveHub, LiveMessage, LiveRequestId, LiveRequests, LoadedChapter,
    MAX_CALLS_PER_MINUTE, MAX_PENDING_CALLS, WINDOW_DEADLINE, WindowCall,
};
pub use pending::{LiveLogEntry, LiveNotice, LiveState, LiveStatus, MAX_LOG_ENTRIES};
pub(crate) use pending::{Wait, log_target};
pub use prefs::{LivePrefs, MAX_ALLOWED_ORIGINS, MAX_ORIGIN_CHARS};
