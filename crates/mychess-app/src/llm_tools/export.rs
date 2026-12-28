//! Getting PGN out of MyChess: the `study_export` tool (spec
//! `m10-1-servidor-mcp` section 6.4, D4706, D4707) and the PGN the MCP
//! resources of section 8 serve (D4738).
//!
//! Writing is the only thing a tool does outside the studies folder, so the
//! host decides where: it hands the context a [`WriteTarget`], which turns the
//! text the client wrote into a file the user allowed and shows that file
//! with a root alias instead of an absolute path. Without one the tool
//! answers `not_configured`; the sandbox of the MCP server is the
//! implementation it gets there.
//!
//! The PGN itself comes from [`crate::study`] (studies) and from the
//! databases the host resolved; nothing here reads a path the model chose.

use std::fmt::Write as _;
use std::path::{Path, PathBuf};

use mychess_db::GameSource;
use mychess_pgn::write::{WriteOptions, game_to_string};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use super::catalog::{clip_chars, clip_summary};
use super::context::ToolContext;
use super::db::AllowedBase;
use super::error::{ErrorCode, ToolError};
use crate::fsutil::write_atomic;
use crate::study::{MAX_CHAPTERS, StudyError, StudyStore};

/// Name of `study_export`.
pub const NAME: &str = "study_export";

/// Description of `study_export` (at most 600 characters).
pub const DESCRIPTION: &str = "Write the PGN of a study to a file outside the studies folder, for the user to open elsewhere. to is a path with a root alias (write1:lines/najdorf.pgn, home:Studies/copy.pgn), never an absolute path, and must end in .pgn; only folders the user allowed may be written. chapters lists chapter numbers, in the order they should appear; leaving it out writes the whole study. A file that is already there is only replaced with overwrite: true. The study itself is not changed.";

/// Where a tool may write, as the host allows it. The MCP server implements
/// it over its file sandbox (`--write-dir` and the studies folder); a host
/// with no place to write hands over none, and `study_export` then answers
/// `not_configured`.
pub trait WriteTarget: Send + Sync + std::fmt::Debug {
    /// Resolves `input` (as the client wrote it) to a file the host allows
    /// writing, or a [`ToolError`] (`outside_sandbox`).
    ///
    /// The file need not exist yet; neither need its folder, which the
    /// caller creates. Resolving creates nothing.
    ///
    /// # Errors
    ///
    /// `outside_sandbox` when the path leaves the folders the host allows,
    /// is not a file name every platform accepts, or is not a PGN file.
    fn resolve(&self, input: &str) -> Result<PathBuf, ToolError>;

    /// How the path is shown to the model: a root alias, never absolute
    /// (D4707).
    fn display(&self, path: &Path) -> String;
}

/// Arguments of `study_export`.
#[derive(Debug, Clone, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct StudyExportParams {
    /// The `study_id` of `study_list`.
    pub study_id: String,
    /// Where to write, as a path with a root alias (`write1:out/lines.pgn`);
    /// it must end in `.pgn`.
    pub to: String,
    /// Chapter numbers to write, from 1, in the order they should appear in
    /// the file. Default: every chapter of the study.
    #[serde(default)]
    pub chapters: Option<Vec<u32>>,
    /// Replace a file that is already there (default false).
    #[serde(default)]
    pub overwrite: Option<bool>,
}

/// What `study_export` answers.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, JsonSchema)]
pub struct StudyExport {
    /// The file that was written, with its root alias (D4707).
    pub file: String,
    /// How many chapters it holds.
    pub chapters: u32,
    /// How many bytes were written.
    pub bytes: u64,
}

impl StudyExport {
    /// A short text for the model.
    #[must_use]
    pub fn summary(&self) -> String {
        let mut text = format!(
            "Wrote {} chapter{} ({} bytes) to {}.",
            self.chapters,
            if self.chapters == 1 { "" } else { "s" },
            self.bytes,
            self.file
        );
        if self.chapters == 0 {
            let _ = write!(text, " The study has no chapter yet.");
        }
        clip_summary(text)
    }
}

/// The error of a host that offers no place to write.
fn no_write_target() -> ToolError {
    ToolError::new(
        ErrorCode::NotConfigured,
        "This server has no folder it may write to.",
    )
    .with_hint("The user starts the server with --write-dir <folder>, or with --home so that home:Studies can be written.")
}

/// The error of a host with no studies folder (D4705).
fn no_studies() -> ToolError {
    ToolError::new(ErrorCode::NotConfigured, "No studies folder is configured.").with_hint(
        "The user starts the server with --home <folder>, which makes MyChess/Studies the place studies live in.",
    )
}

/// A storage failure as the model sees it. The path of a file never reaches
/// the model (D4707), so an I/O failure only says what happened.
fn study_error(error: StudyError, id: &str) -> ToolError {
    match error {
        StudyError::InvalidId { .. } | StudyError::NotFound { .. } => ToolError::new(
            ErrorCode::UnknownStudy,
            format!("There is no study `{}`.", clip_chars(id, 64)),
        )
        .with_hint("study_list names the studies."),
        StudyError::AlreadyExists { .. } => ToolError::new(
            ErrorCode::AlreadyExists,
            "A study of that id is already there.",
        ),
        StudyError::RevisionConflict { current } => ToolError::new(
            ErrorCode::RevisionConflict,
            format!("The study changed since it was read; its revision is now {current}."),
        )
        .with_hint("Read it again with study_get and redo the change."),
        StudyError::LimitExceeded { what, limit } => ToolError::new(
            ErrorCode::LimitExceeded,
            format!("{what} is over the limit of {limit}."),
        ),
        StudyError::ReadOnly { reason, .. } => ToolError::new(
            ErrorCode::ReadOnly,
            format!("The study may only be read: {reason}."),
        ),
        StudyError::Corrupt { reason, .. } => ToolError::new(
            ErrorCode::CorruptFile,
            format!("The study cannot be read: {reason}."),
        ),
        StudyError::Io { .. } => {
            ToolError::new(ErrorCode::Io, "The studies folder cannot be read.")
        }
    }
}

/// The 0-based chapter indexes `wanted` names (chapter *n* is index *n* - 1)
/// in a study of `total` chapters; `None` means every chapter, in order.
///
/// # Errors
///
/// `invalid_arguments` for an empty list, `limit_exceeded` for a list longer
/// than [`MAX_CHAPTERS`] and `unknown_chapter` for a number the study does
/// not have.
fn indexes_of(wanted: Option<&[u32]>, total: usize) -> Result<Vec<usize>, ToolError> {
    let Some(wanted) = wanted else {
        return Ok((0..total).collect());
    };
    if wanted.is_empty() {
        return Err(
            ToolError::new(ErrorCode::InvalidArguments, "chapters is empty.").with_hint(
                "Name at least one chapter number, or leave chapters out to write them all.",
            ),
        );
    }
    if wanted.len() > MAX_CHAPTERS {
        return Err(ToolError::new(
            ErrorCode::LimitExceeded,
            format!(
                "chapters names {} chapters, more than the {MAX_CHAPTERS} a study may hold.",
                wanted.len()
            ),
        ));
    }
    let mut indexes = Vec::with_capacity(wanted.len());
    for number in wanted {
        let index = usize::try_from(*number)
            .ok()
            .filter(|n| *n >= 1 && *n <= total)
            .ok_or_else(|| {
                let message = format!("This study has no chapter {number}.");
                ToolError::new(ErrorCode::UnknownChapter, message).with_hint(if total == 0 {
                    "The study has no chapter yet: create one with chapter_create.".to_owned()
                } else {
                    format!("Its chapters go from 1 to {total}.")
                })
            })?;
        indexes.push(index - 1);
    }
    Ok(indexes)
}

/// The bytes of an exported PGN: UTF-8 without a byte-order mark and with
/// `\n` line endings on every platform
/// (`.claude/rules/multiplataforma.md`).
fn pgn_bytes(text: &str) -> Vec<u8> {
    let text = text.strip_prefix('\u{feff}').unwrap_or(text);
    if !text.contains('\r') {
        return text.as_bytes().to_vec();
    }
    text.replace("\r\n", "\n").replace('\r', "\n").into_bytes()
}

/// Runs `study_export` (spec section 6.4).
///
/// The file is written through a temporary file in the same folder and a
/// rename, so a failure never leaves half a PGN behind.
///
/// # Errors
///
/// `not_configured` with no studies folder or no write target,
/// `unknown_study`, `unknown_chapter`, `invalid_arguments`,
/// `outside_sandbox` for a path the host refuses, `already_exists` for a
/// file that is there without `overwrite`, `corrupt_file` and `io`.
pub fn export(ctx: &ToolContext, params: &StudyExportParams) -> Result<StudyExport, ToolError> {
    let target = ctx.write_target().ok_or_else(no_write_target)?;
    let store = ctx.studies().ok_or_else(no_studies)?;
    let study = store
        .load(&params.study_id)
        .map_err(|error| study_error(error, &params.study_id))?;
    let indexes = indexes_of(params.chapters.as_deref(), study.chapters.len())?;
    let path = target.resolve(&params.to)?;
    if params.overwrite != Some(true) && path.exists() {
        return Err(ToolError::new(
            ErrorCode::AlreadyExists,
            format!("{} is already there.", target.display(&path)),
        )
        .with_hint("Call again with overwrite: true, or write to another name."));
    }
    let text = study
        .pgn_of(&indexes)
        .map_err(|error| study_error(error, &params.study_id))?;
    let bytes = pgn_bytes(&text);
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent).map_err(|error| io_error(&error))?;
    }
    write_atomic(&path, |file| {
        use std::io::Write as _;
        file.write_all(&bytes)
    })
    .map_err(|error| io_error(&error))?;
    Ok(StudyExport {
        file: target.display(&path),
        chapters: u32::try_from(indexes.len()).unwrap_or(u32::MAX),
        bytes: u64::try_from(bytes.len()).unwrap_or(u64::MAX),
    })
}

/// An I/O failure of the export, without the absolute path (D4707).
fn io_error(error: &std::io::Error) -> ToolError {
    ToolError::new(
        ErrorCode::Io,
        format!("The file could not be written: {}.", error.kind()),
    )
}

/// [`export`] off the async threads: it reads the study and writes a file.
///
/// # Errors
///
/// As [`export`], plus `io` when the work cannot be run.
pub async fn export_async(
    ctx: &ToolContext,
    params: &StudyExportParams,
) -> Result<StudyExport, ToolError> {
    let (ctx, params) = (ctx.clone(), params.clone());
    blocking(move || export(&ctx, &params)).await
}

/// The PGN of a whole study or of one of its chapters, as the resources
/// `mychess://studies/{study_id}` and
/// `mychess://studies/{study_id}/chapters/{chapter}` serve it (D4738).
/// `chapter` counts from 1.
///
/// # Errors
///
/// `unknown_study`, `unknown_chapter`, `corrupt_file` and `io`.
pub fn study_pgn(
    store: &StudyStore,
    study_id: &str,
    chapter: Option<u32>,
) -> Result<String, ToolError> {
    let study = store
        .load(study_id)
        .map_err(|error| study_error(error, study_id))?;
    let wanted = chapter.map(|number| vec![number]);
    let indexes = indexes_of(wanted.as_deref(), study.chapters.len())?;
    study
        .pgn_of(&indexes)
        .map_err(|error| study_error(error, study_id))
}

/// [`study_pgn`] off the async threads, over the studies folder of `ctx`.
///
/// # Errors
///
/// As [`study_pgn`], plus `not_configured` when the host offers no studies
/// folder and `io` when the work cannot be run.
pub async fn study_pgn_async(
    ctx: &ToolContext,
    study_id: &str,
    chapter: Option<u32>,
) -> Result<String, ToolError> {
    let store = ctx.studies().ok_or_else(no_studies)?;
    let study_id = study_id.to_owned();
    blocking(move || study_pgn(&store, &study_id, chapter)).await
}

/// The PGN of one game of a database, as the resource
/// `mychess://bases/{base_id}/games/{number}` serves it (D4738). `number`
/// counts from 1, as `db_get_game` takes it.
///
/// # Errors
///
/// `unknown_base` for an id no database has, `invalid_arguments` for a
/// number the database does not hold, `corrupt_file` when the record cannot
/// be decoded or written, and the errors of opening the file.
pub fn game_pgn(bases: &[AllowedBase], base_id: &str, number: u32) -> Result<String, ToolError> {
    let base = bases
        .iter()
        .find(|base| base.id() == base_id)
        .ok_or_else(|| {
            let names: Vec<&str> = bases.iter().map(AllowedBase::id).collect();
            ToolError::new(
                ErrorCode::UnknownBase,
                format!("There is no database `{}`.", clip_chars(base_id, 64)),
            )
            .with_hint(format!(
                "Databases: {}.",
                if names.is_empty() {
                    "none configured".to_owned()
                } else {
                    names.join(", ")
                }
            ))
        })?;
    let source = base.source()?;
    let mut guard = source.lock();
    let total = GameSource::len(&*guard);
    if number == 0 || number > total {
        return Err(ToolError::new(
            ErrorCode::InvalidArguments,
            format!("This database has no game number {number}."),
        )
        .with_hint(format!("The numbers go from 1 to {total}.")));
    }
    let game = GameSource::game(&mut *guard, number).map_err(|error| {
        tracing::warn!(%error, "cannot decode a game for a resource");
        ToolError::new(ErrorCode::CorruptFile, "The game cannot be decoded.")
    })?;
    drop(guard);
    game_to_string(&game, &WriteOptions::default()).map_err(|error| {
        tracing::warn!(%error, "cannot write a game as PGN for a resource");
        ToolError::new(ErrorCode::CorruptFile, "The game cannot be written as PGN.")
    })
}

/// [`game_pgn`] off the async threads, over the databases of `ctx`.
///
/// # Errors
///
/// As [`game_pgn`], plus `io` when the work cannot be run.
pub async fn game_pgn_async(
    ctx: &ToolContext,
    base_id: &str,
    number: u32,
) -> Result<String, ToolError> {
    let bases = ctx.bases_shared();
    let base_id = base_id.to_owned();
    blocking(move || game_pgn(&bases, &base_id, number)).await
}

/// Runs `work` on a blocking thread: this module reads study files and
/// database records and writes a PGN, which must never hold an async worker
/// (`.claude/rules/mcp.md`). A panic inside becomes `io`.
async fn blocking<T, F>(work: F) -> Result<T, ToolError>
where
    T: Send + 'static,
    F: FnOnce() -> Result<T, ToolError> + Send + 'static,
{
    match tokio::task::spawn_blocking(work).await {
        Ok(result) => result,
        Err(error) => {
            tracing::warn!(%error, "an export tool crashed");
            Err(ToolError::new(ErrorCode::Io, "The tool could not be run."))
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn no_chapter_list_means_every_chapter_in_order() {
        assert_eq!(indexes_of(None, 3).expect("all"), vec![0, 1, 2]);
        assert_eq!(indexes_of(None, 0).expect("none"), Vec::<usize>::new());
    }

    #[test]
    fn chapter_numbers_count_from_one_and_keep_their_order() {
        assert_eq!(indexes_of(Some(&[3, 1]), 3).expect("picked"), vec![2, 0]);
        assert_eq!(
            indexes_of(Some(&[2, 2]), 2).expect("repeated"),
            vec![1, 1],
            "a repeated chapter is written twice, as asked"
        );
    }

    #[test]
    fn a_chapter_the_study_does_not_have_is_unknown_chapter() {
        let error = indexes_of(Some(&[4]), 3).expect_err("over");
        assert_eq!(error.code(), ErrorCode::UnknownChapter);
        assert!(
            error.hint().is_some_and(|h| h.contains("1 to 3")),
            "{error:?}"
        );
        let error = indexes_of(Some(&[0]), 3).expect_err("zero");
        assert_eq!(error.code(), ErrorCode::UnknownChapter);
        let error = indexes_of(Some(&[1]), 0).expect_err("empty study");
        assert_eq!(error.code(), ErrorCode::UnknownChapter);
        assert!(error.hint().is_some_and(|h| h.contains("chapter_create")));
    }

    #[test]
    fn an_empty_or_oversized_chapter_list_is_refused() {
        assert_eq!(
            indexes_of(Some(&[]), 3).expect_err("empty").code(),
            ErrorCode::InvalidArguments
        );
        let many: Vec<u32> = (1..=u32::try_from(MAX_CHAPTERS).unwrap_or(64) + 1).collect();
        assert_eq!(
            indexes_of(Some(&many), 64).expect_err("too many").code(),
            ErrorCode::LimitExceeded
        );
    }

    #[test]
    fn exported_pgn_has_no_bom_and_only_newlines() {
        assert_eq!(pgn_bytes("1. e4\n"), b"1. e4\n");
        assert_eq!(pgn_bytes("\u{feff}1. e4\r\ne5\r"), b"1. e4\ne5\n");
        assert_eq!(pgn_bytes(""), b"");
    }

    #[test]
    fn the_summary_counts_the_chapters_and_names_the_file() {
        let one = StudyExport {
            file: "write1:out/lines.pgn".to_owned(),
            chapters: 1,
            bytes: 42,
        };
        assert_eq!(
            one.summary(),
            "Wrote 1 chapter (42 bytes) to write1:out/lines.pgn."
        );
        let none = StudyExport {
            file: "write1:empty.pgn".to_owned(),
            chapters: 0,
            bytes: 0,
        };
        assert!(none.summary().contains("no chapter yet"), "{none:?}");
    }

    #[test]
    fn the_description_fits_the_ceiling() {
        assert!(
            DESCRIPTION.chars().count() <= crate::llm_tools::MAX_DESCRIPTION_CHARS,
            "{} characters",
            DESCRIPTION.chars().count()
        );
    }
}
