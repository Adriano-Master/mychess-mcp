//! Texts the server sends to the LLM (English, D4740).

/// The server instructions (spec section 9, D4739).
pub const INSTRUCTIONS: &str = include_str!("text/instructions.md");

/// The annotation guide served at `mychess://guides/annotation` (spec
/// section 8, D4738, D4740).
pub const ANNOTATION_GUIDE: &str = include_str!("text/annotation-guide.md");
