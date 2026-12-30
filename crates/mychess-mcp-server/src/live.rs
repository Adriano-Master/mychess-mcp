//! The live mode: the MyChess window as a local MCP server (spec
//! `docs/specs/m10-2-modo-ao-vivo.md`, ADR 0022).
//!
//! The window serves the very same [`MyChessServer`](crate::MyChessServer) the
//! `mychess-mcp` binary serves on stdio, over the Streamable HTTP transport,
//! on the loopback address, with a token made for that one session. The user
//! turns it on; it is off by default, and closing the window takes it down.
//!
//! - [`serve`]: the sockets, `hyper` and the stop signal.
//! - `screen` (private): the edge defences every request passes first.
//! - [`token`]: the bearer token, which never reaches a log or a file but the
//!   presentation one.
//! - [`presentation`]: `mcp-live.toml`, how a client finds URL and token.
//!
//! The whole module is behind the `http` feature, which only `mychess-gui`
//! turns on: the stdio binary does not pay for an HTTP stack it never uses
//! (D5154).

mod screen;

pub mod presentation;
pub mod serve;
pub mod token;

pub use presentation::{
    PRESENTATION_FILE, Presentation, endpoint_url, presentation_path, read_presentation,
    remove_presentation, write_presentation,
};
pub use screen::ENDPOINT_PATH;
pub use serve::{LiveError, LiveOptions, LiveServer, MAX_REQUEST_BODY_BYTES};
pub use token::{LiveToken, RandomFailed};
