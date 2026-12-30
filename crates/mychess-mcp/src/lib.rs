//! Shell of the MyChess MCP server (`mychess-mcp`, milestone M10, spec
//! `docs/specs/m10-1-servidor-mcp.md`, ADRs 0020 and 0022).
//!
//! The binary speaks the Model Context Protocol over stdio so that an LLM
//! client (Claude Code, Claude Desktop...) can use MyChess: describe
//! positions, validate moves, author studies, run engines and search
//! databases. It is a shell, a peer of `mychess-gui` and `mychess-cli`:
//! nothing depends on it.
//!
//! The server itself is `mychess-mcp-server`, shared with the live mode of the
//! window (ADR 0022). What is left here is the host's own job: the command
//! line ([`cli`]), the log ([`logging`]) and the stdio transport ([`serve`]).
//!
//! `stdout` belongs to the protocol: nothing writes to it except `--check`
//! (see `main.rs`). Log with `tracing`.

pub mod cli;
pub mod logging;
pub mod serve;

pub use cli::{Cli, GroupArg};
pub use serve::serve_stdio;

// The server's own surface, re-exported so the binary and the contract tests
// name one crate.
pub use mychess_mcp_server::{
    Config, MyChessServer, Options, ServeError, check, config, protocol, runtime, sandbox, text,
};
