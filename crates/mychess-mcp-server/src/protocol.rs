//! The adapter to the MCP SDK (D4702). Everything of this crate that touches
//! `rmcp` lives here: the tool router and the answers. The rest of the crate
//! only sees plain Rust types. The transport belongs to the host (the
//! `mychess-mcp` binary serves [`MyChessServer`] on stdio).

pub mod prompts;
mod resources;
mod result;
mod server;

pub use server::{MyChessServer, ServeError};
