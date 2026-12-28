//! The adapter to the MCP SDK (D4702). Everything that touches `rmcp` lives
//! here: the tool router, the answers and the transport. `tools/` and the rest
//! of the crate only see plain Rust types.

pub mod prompts;
mod resources;
mod result;
mod server;

pub use server::{MyChessServer, ServeError, serve_stdio};
