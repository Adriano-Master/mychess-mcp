//! Texts the server sends to the LLM (English, D4740).

/// The server instructions (spec section 9, D4739).
pub const INSTRUCTIONS: &str = include_str!("text/instructions.md");

/// The server instructions of the live mode: the text above plus one section
/// about the open window (spec M10-2 section 9, D5121). The stdio text is
/// **not** touched, which is what keeps its snapshot intact; the ceiling of
/// 2 KiB is the base text's, and the section adds about 600 bytes more.
pub const LIVE_INSTRUCTIONS: &str = concat!(
    include_str!("text/instructions.md"),
    include_str!("text/live-instructions.md")
);

/// The annotation guide served at `mychess://guides/annotation` (spec
/// section 8, D4738, D4740).
pub const ANNOTATION_GUIDE: &str = include_str!("text/annotation-guide.md");
