//! Texts the server sends to the LLM (English, D4740).

/// The server instructions (spec section 9, D4739).
pub const INSTRUCTIONS: &str = include_str!("text/instructions.md");
