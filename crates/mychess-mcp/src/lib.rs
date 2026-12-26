//! MCP server of MyChess (`mychess-mcp`, milestone M10, spec
//! `docs/specs/m10-1-servidor-mcp.md`, ADR 0020).
//!
//! The binary speaks the Model Context Protocol over stdio so that an LLM
//! client (Claude Code, Claude Desktop...) can use MyChess: describe positions,
//! validate moves and, in later slices, author studies, run engines and search
//! databases. It is a shell, a peer of `mychess-gui` and `mychess-cli`: it
//! uses the domain crates and the pure modules of `mychess-app`, never the MVU
//! machinery (`AppState`, `update`, `Message`, `Effect`, `perform`).
//!
//! Slice a (this one) contains the foundation: [`config`] (command line and
//! the MyChess folder), [`check`] (`--check`), [`sandbox`] (file access),
//! [`runtime::guard`] (the online-game lock marker) and the `rmcp` adapter in
//! [`protocol`]. The tools themselves (catalog, errors, `position_describe`,
//! `moves_validate`) live in `mychess_app::llm_tools`, shared with the in-app
//! assistant (ADR 0021).
//!
//! `stdout` belongs to the protocol: nothing in this crate writes to it except
//! `--check` (see [`check`]). Log with `tracing`.

pub mod check;
pub mod config;
pub mod logging;
pub mod protocol;
pub mod runtime;
pub mod sandbox;
pub mod text;

pub use config::{Cli, Config};
pub use protocol::{MyChessServer, ServeError, serve_stdio};
