//! MCP server of MyChess as a library (milestone M10, specs
//! `docs/specs/m10-1-servidor-mcp.md` and `docs/specs/m10-2-modo-ao-vivo.md`,
//! ADRs 0020 and 0022).
//!
//! This crate is the whole server except the transport and the command line:
//! [`config`] (the options a host asks for and the MyChess folder), [`check`]
//! (the `--check` report), [`sandbox`] (file access), [`runtime::guard`] (the
//! online-game lock marker), [`text`] (what the server tells the model) and
//! the `rmcp` adapter in [`protocol`]. The tools themselves (catalog, errors,
//! parameters and results) live in `mychess_app::llm_tools`, shared with the
//! in-app assistant (ADR 0021).
//!
//! Two hosts serve a [`MyChessServer`]:
//!
//! - the `mychess-mcp` binary, over stdio, which also owns the command line;
//! - the MyChess window, over local HTTP, when the user turns the live mode on
//!   (M10-2, feature `http`).
//!
//! It uses the domain crates and the pure modules of `mychess-app`, never the
//! MVU machinery (`AppState`, `update`, `Message`, `Effect`, `perform`): a
//! host that needs the window builds the [`ToolContext`] itself and passes it
//! to [`MyChessServer::with_tool_context`].
//!
//! Nothing here writes to `stdout`: on stdio every line of it is a JSON-RPC
//! message. Log with `tracing`.
//!
//! [`ToolContext`]: mychess_app::llm_tools::ToolContext

pub mod check;
pub mod config;
#[cfg(feature = "http")]
pub mod live;
pub mod protocol;
pub mod runtime;
pub mod sandbox;
pub mod text;

pub use config::{Config, Options};
pub use protocol::{MyChessServer, ServeError};
