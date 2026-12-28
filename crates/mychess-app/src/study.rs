//! Studies: an ordered set of chapters kept as one PGN file plus a
//! `.study.toml` of metadata (`docs/formatos/estudo-mychess.md`, spec M10-1
//! section 5, D4711-D4718).
//!
//! The PGN is the truth: each chapter is one game of the file, in order, and
//! the TOML only holds what PGN keeps badly (name, description, language,
//! orientation, dates). A `.pgn` the user drops in the folder is a valid
//! study, with defaults for everything the TOML would say.
//!
//! This module is the storage: ids, metadata, the node address of the spec
//! (a path of moves) and reading and writing the folder. The tools of
//! [`crate::llm_tools`] sit on top of it, and so may the app one day; nothing
//! here knows about MCP.

mod id;
mod meta;
mod path;
mod store;

pub use id::{MAX_STUDY_ID_CHARS, study_id_of, unique_study_id, valid_study_id};
pub use meta::{Orientation, StudyMeta, now_rfc3339, rfc3339_of_unix};
pub use path::{PathError, children_san, node_at, path_of_node};
pub use store::{Study, StudyError, StudyStore, revision_of};

/// The folder of the studies inside the MyChess folder (D4705). It is
/// created by the first write, not by the start-up (it is not in
/// [`crate::start::SUBFOLDERS`]).
pub const STUDIES_DIR: &str = "Studies";

/// Chapters one study may hold (D4718).
pub const MAX_CHAPTERS: usize = 64;

/// Nodes one chapter may hold (D4718).
pub const MAX_NODES_PER_CHAPTER: usize = 20_000;

/// Bytes the PGN of a study may take (D4718). A larger file is refused on
/// reading as well, as a corrupt study.
pub const MAX_PGN_BYTES: usize = 4 * 1024 * 1024;

/// Bytes the `.study.toml` may take; a larger one counts as missing.
pub const MAX_META_BYTES: usize = 16 * 1024;

/// Characters one comment may hold (D4718).
pub const MAX_COMMENT_CHARS: usize = 4_000;

/// Characters the name of a study or of a chapter may hold (D4718).
pub const MAX_NAME_CHARS: usize = 120;

/// Characters the description of a study may hold.
pub const MAX_DESCRIPTION_CHARS: usize = 2_000;

/// Characters a language tag may hold (BCP 47, `pt-BR`).
pub const MAX_LANGUAGE_CHARS: usize = 35;

/// Marks (arrows and squares) one node may hold (D4717).
pub const MAX_MARKS_PER_NODE: usize = 32;

/// Moves one node path may hold (D4712).
pub const MAX_PATH_PLIES: usize = 1_000;
