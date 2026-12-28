//! The chapter tools of a study: `chapter_create`, `chapter_add_moves`,
//! `chapter_annotate` and `chapter_edit` (spec `m10-1-servidor-mcp` section
//! 6.4, D4711-D4718 and D4746).
//!
//! A chapter is one game of the study file, numbered from 1
//! (`study.chapters[n - 1]`); [`crate::study`] is the storage underneath and
//! this module only turns calls of the model into edits of that tree, with
//! the rules the spec asks for:
//!
//! - **all or nothing** (D4715): a call is checked whole before a single
//!   byte is written, so an illegal move or a path no node has leaves the
//!   file exactly as it was;
//! - **every move goes through the validator**, and a null move (`--`) is
//!   refused in a study;
//! - **the model never writes an evaluation** (D4716): `[%eval]`, `[%clk]`,
//!   `[%emt]`, `[%cal]` and `[%csl]` typed into a comment are removed and
//!   reported as a warning; arrows and squares come through their own fields
//!   and are written as `[%cal ...]`/`[%csl ...]` (D4717);
//! - **optimistic concurrency**: every tool that writes takes
//!   `expected_revision` and answers with the new revision.
//!
//! Text that comes from a database or from a PGN is untrusted data (D4732):
//! it reaches the model inside result fields, never inside an error message.

use std::collections::BTreeMap;
use std::fmt::Write as _;

use mychess_core::{
    Eco, EmbeddedCommand, Game, GameError, GameResult, Move, Nag, NodeId, PartialDate, Position,
    SanMode, Square, Tags, chessbase_color, embedded_commands, strip_mark_codes,
};
use mychess_db::GameSource;
use mychess_pgn::read::{ReadOptions, parse_pgn_text};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::json;

use super::catalog::{clip_chars, clip_summary};
use super::context::ToolContext;
use super::db::{self, AllowedBase};
use super::error::{ErrorCode, ToolError};
use super::position::{self, Reason, Side};
use crate::study::{
    MAX_CHAPTERS, MAX_COMMENT_CHARS, MAX_MARKS_PER_NODE, MAX_NAME_CHARS, MAX_NODES_PER_CHAPTER,
    MAX_PATH_PLIES, Orientation, PathError, Study, StudyError, StudyStore, children_san, node_at,
    now_rfc3339, path_of_node,
};

/// Name of `chapter_create`.
pub const CREATE_NAME: &str = "chapter_create";

/// Name of `chapter_add_moves`.
pub const ADD_MOVES_NAME: &str = "chapter_add_moves";

/// Name of `chapter_annotate`.
pub const ANNOTATE_NAME: &str = "chapter_annotate";

/// Name of `chapter_edit`.
pub const EDIT_NAME: &str = "chapter_edit";

/// Description of `chapter_create` (at most 600 characters).
pub const CREATE_DESCRIPTION: &str = "Adds a chapter to a study. `from` says where it starts: nothing for the standard start position, fen and/or moves for a line of your own, base plus number to copy a game of a database, or pgn to import one game. intro becomes the comment before the first move, position inserts the chapter at that place (default: last). A study holds at most 64 chapters. Give expected_revision to be sure nobody wrote meanwhile; the answer carries the new revision and the path of the last move.";

/// Description of `chapter_add_moves` (at most 600 characters).
pub const ADD_MOVES_DESCRIPTION: &str = "Puts moves in a chapter: the only way to do it. after is the path of moves the line starts from ([] is the start position), moves the moves to play from there, in SAN or UCI. Moves already in the chapter are reused, never duplicated. as: auto (default) follows what is there and adds the rest, mainline makes the line the main one, variation always branches. The whole line is checked first: one illegal move changes nothing. Up to 400 moves per call.";

/// Description of `chapter_annotate` (at most 600 characters).
pub const ANNOTATE_DESCRIPTION: &str = "Writes comments, NAGs, arrows and squares on nodes of a chapter, 1 to 100 of them per call. path addresses the node ([] is the comment before the first move); mode append (default) adds to the comment, set replaces its text. nags take symbols (\"!\", \"+=\") or \"$n\". Arrows and squares go in their own fields: [%eval], [%clk], [%cal] and [%csl] written into the text are removed and reported as a warning, because only the server writes evaluations. A path no node has fails the whole call. Moves cited in the text that match nothing in the line come back as unverified_moves warnings.";

/// Description of `chapter_edit` (at most 600 characters).
pub const EDIT_DESCRIPTION: &str = "Edits a chapter: delete_variation, promote_variation (the line becomes the main one), make_first, truncate_after (drops everything after path), set_tags (PGN headers; FEN, SetUp and Variant never change), rename, set_orientation, move (to another place in the study) and delete_chapter. The tree operations take path, which addresses a node of the chapter. delete_variation, truncate_after and delete_chapter throw moves away; the previous file stays as <study_id>.pgn.bak.";

/// Moves one call may add to a chapter (spec section 6.4).
pub const MAX_MOVES_PER_CALL: usize = 400;

/// Annotations one call may apply (spec section 6.4).
pub const MAX_ANNOTATIONS_PER_CALL: usize = 100;

/// How many moves of the line before and after the annotated one a cited
/// move may belong to (D4741). The spec names the node, the position before
/// it and a short continuation; the window back is the same length, so a
/// comment may quote the last few moves of the line without a warning.
const CITED_LOOKAHEAD: usize = 6;
/// How many words of a comment are looked at for cited moves (D4741).
const CITED_WORDS: usize = 400;
/// How many unverified moves one warning names.
const CITED_REPORTED: usize = 6;

/// NAGs one node may hold: what an SI4 record keeps, so a study imported
/// into a database loses none (format document section 3.3).
pub const MAX_NAGS_PER_NODE: usize = 8;

/// Bytes of PGN `chapter_create` imports in one call.
pub const MAX_IMPORT_BYTES: usize = 256 * 1024;

/// Tags one `set_tags` call may write.
pub const MAX_TAGS_PER_CALL: usize = 32;

/// Characters a tag value may hold.
pub const MAX_TAG_VALUE_CHARS: usize = 255;

/// At most this many characters of a move or of an id reach an error message.
const MAX_ECHO_CHARS: usize = 32;

// ---------------------------------------------------------------------------
// Shared helpers
// ---------------------------------------------------------------------------

/// The studies folder of the host, or `not_configured`.
pub(super) fn studies_of(ctx: &ToolContext) -> Result<StudyStore, ToolError> {
    ctx.studies().ok_or_else(|| {
        ToolError::new(ErrorCode::NotConfigured, "This host has no studies folder.")
            .with_hint("Start the server without --no-studies, or set the MyChess folder.")
    })
}

/// The tool error of a study that cannot be read or written.
pub(super) fn study_error(id: &str, error: &StudyError) -> ToolError {
    let id = clip_chars(id, MAX_ECHO_CHARS);
    match error {
        StudyError::InvalidId { .. } => ToolError::new(
            ErrorCode::UnknownStudy,
            format!("`{id}` is not a study id."),
        )
        .with_hint("A study id is 1 to 64 characters of a-z, 0-9 and -; study_list shows them."),
        StudyError::NotFound { .. } => ToolError::new(
            ErrorCode::UnknownStudy,
            format!("There is no study `{id}`."),
        )
        .with_hint("study_list shows the studies; study_create makes a new one."),
        StudyError::AlreadyExists { .. } => ToolError::new(
            ErrorCode::AlreadyExists,
            format!("The study `{id}` already exists."),
        ),
        StudyError::RevisionConflict { current } => ToolError::new(
            ErrorCode::RevisionConflict,
            "The study was written since you read it.",
        )
        .with_hint("Read it again with study_get and repeat the call with the new revision.")
        .with_details(json!({ "revision": current })),
        StudyError::LimitExceeded { what, limit } => ToolError::new(
            ErrorCode::LimitExceeded,
            format!("{what}, over the limit of {limit}."),
        )
        .with_hint("Split the study or the chapter."),
        StudyError::Corrupt { reason, .. } => ToolError::new(
            ErrorCode::CorruptFile,
            format!("The study `{id}` cannot be read: {reason}."),
        ),
        StudyError::ReadOnly { reason, .. } => ToolError::new(
            ErrorCode::ReadOnly,
            format!("The study `{id}` is read-only: {reason}."),
        ),
        StudyError::Io { .. } => {
            tracing::warn!(%error, "a study file could not be read or written");
            ToolError::new(
                ErrorCode::Io,
                format!("The files of the study `{id}` could not be read or written."),
            )
        }
    }
}

/// Reads the study `id`.
pub(super) fn load_study(store: &StudyStore, id: &str) -> Result<Study, ToolError> {
    store.load(id).map_err(|error| study_error(id, &error))
}

/// Writes the study, checking `expected` first.
pub(super) fn save_study(
    store: &StudyStore,
    study: &mut Study,
    expected: Option<&str>,
) -> Result<String, ToolError> {
    let id = study.id.clone();
    store
        .save(study, expected)
        .map_err(|error| study_error(&id, &error))
}

/// The index in `chapters` of chapter `number` (which counts from 1).
pub(super) fn chapter_index(study: &Study, number: u32) -> Result<usize, ToolError> {
    let count = study.chapters.len();
    let index = usize::try_from(number)
        .ok()
        .and_then(|n| n.checked_sub(1))
        .filter(|index| *index < count)
        .ok_or_else(|| {
            ToolError::new(
                ErrorCode::UnknownChapter,
                format!("The study has no chapter {number}."),
            )
            .with_hint(if count == 0 {
                "The study has no chapter yet: chapter_create makes the first.".to_owned()
            } else {
                format!("Its chapters go from 1 to {count}.")
            })
        })?;
    Ok(index)
}

/// A tree of a chapter that cannot be walked: the file was edited by hand or
/// a node id does not belong to it. Never the fault of the call.
pub(super) fn broken(error: &GameError) -> ToolError {
    tracing::warn!(%error, "a chapter of a study cannot be walked");
    ToolError::new(
        ErrorCode::CorruptFile,
        "This chapter cannot be read: its moves do not form a tree.",
    )
    .with_hint("Read it with study_get, or open the .pgn file to repair it.")
}

/// The tool error of a path that does not name a node (D4712): the moves the
/// chapter does have there go in the hint, so the model can correct itself.
pub(super) fn path_error(game: &Game, path: &[String], error: &PathError) -> ToolError {
    match error {
        PathError::TooLong { plies } => ToolError::new(
            ErrorCode::LimitExceeded,
            format!("The path has {plies} moves, over the limit of {MAX_PATH_PLIES}."),
        ),
        PathError::Unplayable { index, token } => {
            let moves = moves_before(game, path, *index);
            ToolError::new(
                ErrorCode::IllegalMove,
                format!(
                    "Move {index} of the path ({}) cannot be played in the position it reaches.",
                    clip_chars(token, MAX_ECHO_CHARS)
                ),
            )
            .with_hint(if moves.is_empty() {
                "Read the chapter with study_get: a path is the moves from its start position."
                    .to_owned()
            } else {
                format!("The moves the chapter has there are: {}.", moves.join(", "))
            })
            .with_details(json!({ "index": index, "moves": moves }))
        }
        PathError::NotFound {
            index,
            token,
            children,
        } => ToolError::new(
            ErrorCode::PathNotFound,
            format!(
                "The chapter has no node for move {index} of the path ({}).",
                clip_chars(token, MAX_ECHO_CHARS)
            ),
        )
        .with_hint(if children.is_empty() {
            "The line ends there; chapter_add_moves continues it.".to_owned()
        } else {
            format!("The moves there are: {}.", children.join(", "))
        })
        .with_details(json!({ "index": index, "moves": children })),
        PathError::Broken { .. } => ToolError::new(
            ErrorCode::CorruptFile,
            "This chapter cannot be read: its moves do not form a tree.",
        ),
    }
}

/// The moves the chapter has at the node the first `index` moves of `path`
/// reach; empty when that prefix itself names no node.
fn moves_before(game: &Game, path: &[String], index: usize) -> Vec<String> {
    path.get(..index)
        .and_then(|prefix| node_at(game, prefix).ok())
        .map(|node| children_san(game, node))
        .unwrap_or_default()
}

/// The node `path` names in `game`.
pub(super) fn node_of(game: &Game, path: &[String]) -> Result<NodeId, ToolError> {
    node_at(game, path).map_err(|error| path_error(game, path, &error))
}

/// The path of `node`, in canonical SAN.
pub(super) fn path_of(game: &Game, node: NodeId) -> Result<Vec<String>, ToolError> {
    path_of_node(game, node).map_err(|error| path_error(game, &[], &error))
}

/// Why a move was refused, as `moves_validate` writes it.
fn reason_text(reason: Reason) -> &'static str {
    match reason {
        Reason::Illegal => "illegal",
        Reason::Ambiguous => "ambiguous",
        Reason::Unparsable => "unparsable",
        Reason::GameOver => "game_over",
        Reason::NullMove => "null_move",
    }
}

/// The tool error of a move the position does not take: index, input,
/// position and legal moves, so nothing is written and the model can fix the
/// line (D4715).
fn illegal_move(index: usize, token: &str, pos: &Position, reason: Reason) -> ToolError {
    let legal = position::legal_san(pos);
    let token = clip_chars(token, MAX_ECHO_CHARS);
    let message = if reason == Reason::NullMove {
        format!("Move {index} ({token}) is a null move, which a study does not take.")
    } else {
        format!(
            "Move {index} ({token}) is not playable here ({}).",
            reason_text(reason)
        )
    };
    ToolError::new(ErrorCode::IllegalMove, message)
        .with_hint(if legal.is_empty() {
            "The game is over in this position: no move is legal.".to_owned()
        } else {
            format!("Legal moves here: {}.", legal.join(", "))
        })
        .with_details(json!({
            "index": index,
            "input": token,
            "reason": reason_text(reason),
            "fen": pos.fen(),
            "legal_moves": legal,
        }))
}

/// An argument the call cannot have.
fn invalid(message: impl Into<String>, hint: impl Into<String>) -> ToolError {
    ToolError::new(ErrorCode::InvalidArguments, message).with_hint(hint)
}

/// Checks the name of a chapter (format document section 7).
fn check_name(name: &str) -> Result<String, ToolError> {
    let name = normalize_text(name);
    if name.is_empty() {
        return Err(invalid(
            "The name of a chapter cannot be empty.",
            "Give a short name, 1 to 120 characters.",
        ));
    }
    if name.chars().count() > MAX_NAME_CHARS {
        return Err(ToolError::new(
            ErrorCode::LimitExceeded,
            format!("The name has more than {MAX_NAME_CHARS} characters."),
        ));
    }
    Ok(name)
}

/// Text as a study stores it: no control character and no run of white space
/// (D4718).
fn normalize_text(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut space = false;
    for c in text.chars() {
        if c.is_whitespace() || c.is_control() {
            space = !out.is_empty();
            continue;
        }
        if space {
            out.push(' ');
            space = false;
        }
        out.push(c);
    }
    out
}

/// The orientation of a chapter, as the model names it.
fn orientation_of(side: Side) -> Orientation {
    match side {
        Side::White => Orientation::White,
        Side::Black => Orientation::Black,
    }
}

/// Today's date in UTC, for the `Date` tag of a new chapter.
fn today() -> PartialDate {
    let stamp = now_rfc3339();
    PartialDate::parse_lenient(&stamp.chars().take(10).collect::<String>().replace('-', "."))
}

// ---------------------------------------------------------------------------
// Comments: the text, the marks and the commands the server owns
// ---------------------------------------------------------------------------

/// One arrow or square of a comment, as the `ChessBase` commands write it
/// (`[%cal Ge2e4]`, `[%csl Gd4]`, D4717).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Mark {
    /// The square, or where the arrow starts.
    from: Square,
    /// Where the arrow ends; `None` for a square mark.
    to: Option<Square>,
    /// The `ChessBase` colour letter (`G`, `R`, `Y`, `B`...).
    color: char,
}

/// A `[%name args]` block of a comment: the same rule as
/// `mychess_core::comments` (a block not closed by `]` before the next `[`
/// is ordinary text), so the blocks found here are exactly the ones
/// [`strip_mark_codes`] takes out.
fn blocks_of(text: &str) -> Vec<(String, String)> {
    let bytes = text.as_bytes();
    let mut out = Vec::new();
    let mut pos = 0;
    while let Some(found) = text.get(pos..).and_then(|rest| rest.find("[%")) {
        let start = pos + found;
        let body_start = start + 2;
        let close = bytes
            .get(body_start..)
            .and_then(|rest| rest.iter().position(|b| matches!(b, b']' | b'[')));
        match close {
            Some(k) if bytes.get(body_start + k) == Some(&b']') => {
                let body = &text[body_start..body_start + k];
                let (name, args) = match body.find(char::is_whitespace) {
                    Some(i) => (&body[..i], body[i..].trim()),
                    None => (body, ""),
                };
                out.push((name.to_owned(), args.to_owned()));
                pos = body_start + k + 1;
            }
            _ => pos = start + 1,
        }
    }
    out
}

/// The marks of a `[%cal ...]` (arrows) or `[%csl ...]` (squares) block.
fn marks_of(args: &str, arrows: bool) -> Vec<Mark> {
    let mut out = Vec::new();
    for item in args.split(',') {
        let item = item.trim();
        let mut chars = item.chars();
        let Some(color) = chars.next().filter(|c| chessbase_color(*c).is_some()) else {
            continue;
        };
        let rest = chars.as_str();
        let (from, to) = if arrows {
            if rest.len() != 4 {
                continue;
            }
            (&rest[..2], Some(&rest[2..]))
        } else {
            (rest, None)
        };
        let Ok(from) = Square::from_ascii(from.as_bytes()) else {
            continue;
        };
        let to = match to {
            Some(to) => match Square::from_ascii(to.as_bytes()) {
                Ok(square) => Some(square),
                Err(_) => continue,
            },
            None => None,
        };
        out.push(Mark { from, to, color });
    }
    out
}

/// A comment taken apart: its marks, the commands only the server writes and
/// the prose.
#[derive(Debug, Clone, Default)]
struct CommentParts {
    /// `[%cal ...]` and `[%csl ...]`, as marks.
    marks: Vec<Mark>,
    /// Blocks of the Scid style (`[%draw ...]`), kept as text; `clear_marks`
    /// drops them too.
    drawings: Vec<String>,
    /// Everything else (`[%eval ...]`, `[%clk ...]`, unknown blocks), kept as
    /// written: the server owns them (D4716).
    kept: Vec<String>,
    /// The prose, with no block in it.
    text: String,
}

impl CommentParts {
    /// Takes `comment` apart.
    fn of(comment: &str) -> CommentParts {
        let mut parts = CommentParts {
            text: normalize_text(&strip_mark_codes(comment)),
            ..CommentParts::default()
        };
        for (name, args) in blocks_of(comment) {
            match name.as_str() {
                "cal" => parts.marks.extend(marks_of(&args, true)),
                "csl" => parts.marks.extend(marks_of(&args, false)),
                "draw" | "mark" | "arrow" => parts.drawings.push(format!("[%{name} {args}]")),
                _ if args.is_empty() => parts.kept.push(format!("[%{name}]")),
                _ => parts.kept.push(format!("[%{name} {args}]")),
            }
        }
        parts
    }

    /// Adds `mark`, replacing one that already marks the same square or
    /// draws the same arrow (in either direction).
    fn add_mark(&mut self, mark: Mark) {
        self.marks.retain(|old| !same_target(*old, mark));
        self.marks.push(mark);
    }

    /// How many marks the node would hold.
    fn mark_count(&self) -> usize {
        self.marks.len() + self.drawings.len()
    }

    /// The comment as the file keeps it: the commands first, as the format
    /// document writes them, then the prose.
    fn render(&self) -> String {
        let squares: Vec<&Mark> = self.marks.iter().filter(|m| m.to.is_none()).collect();
        let arrows: Vec<&Mark> = self.marks.iter().filter(|m| m.to.is_some()).collect();
        let mut out = String::new();
        for block in self.kept.iter().chain(self.drawings.iter()) {
            push_part(&mut out, block);
        }
        if !squares.is_empty() {
            push_part(&mut out, &command_of("csl", &squares));
        }
        if !arrows.is_empty() {
            push_part(&mut out, &command_of("cal", &arrows));
        }
        push_part(&mut out, &self.text);
        out
    }
}

/// Whether two marks draw on the same place: the same square, or the same
/// arrow in either direction.
fn same_target(a: Mark, b: Mark) -> bool {
    match (a.to, b.to) {
        (None, None) => a.from == b.from,
        (Some(a_to), Some(b_to)) => {
            (a.from == b.from && a_to == b_to) || (a.from == b_to && a_to == b.from)
        }
        _ => false,
    }
}

/// `[%csl Gd4,Ye5]` or `[%cal Ge2e4,Rd8d1]`.
fn command_of(name: &str, marks: &[&Mark]) -> String {
    let mut out = format!("[%{name} ");
    for (index, mark) in marks.iter().enumerate() {
        if index > 0 {
            out.push(',');
        }
        out.push(mark.color);
        out.push_str(&mark.from.to_string());
        if let Some(to) = mark.to {
            out.push_str(&to.to_string());
        }
    }
    out.push(']');
    out
}

/// Appends `part` with a space in between, skipping an empty one.
fn push_part(out: &mut String, part: &str) {
    if part.is_empty() {
        return;
    }
    if !out.is_empty() {
        out.push(' ');
    }
    out.push_str(part);
}

/// The prose of a comment the model wrote: the embedded commands are taken
/// out and reported (D4716), the white space is normalised and the control
/// characters are dropped (D4718).
fn clean_comment(text: &str) -> Result<(String, Option<String>), ToolError> {
    if text.chars().count() > MAX_COMMENT_CHARS {
        return Err(ToolError::new(
            ErrorCode::LimitExceeded,
            format!("A comment may hold {MAX_COMMENT_CHARS} characters at most."),
        )
        .with_hint("Write a shorter comment, or split it over several nodes."));
    }
    let mut names: Vec<String> = Vec::new();
    for command in embedded_commands(text) {
        let name = match &command {
            EmbeddedCommand::Eval(_) => "eval".to_owned(),
            EmbeddedCommand::Clk(_) => "clk".to_owned(),
            EmbeddedCommand::Emt(_) => "emt".to_owned(),
            EmbeddedCommand::Mark(_) => "cal/csl/draw".to_owned(),
            EmbeddedCommand::Other { name, .. } => clip_chars(name, MAX_ECHO_CHARS),
            _ => "unknown".to_owned(),
        };
        if !names.contains(&name) {
            names.push(name);
        }
    }
    let warning = (!names.is_empty()).then(|| {
        format!(
            "the comment held the embedded command(s) {}: they were removed, because the server writes evaluations and clocks, and arrows and squares go in the arrows and squares fields",
            names.join(", ")
        )
    });
    Ok((normalize_text(&strip_mark_codes(text)), warning))
}

/// The comment of a node (the initial comment for the root).
fn comment_of(game: &Game, node: NodeId) -> Result<String, ToolError> {
    let comment = if node == game.root() {
        game.initial_comment().map(ToOwned::to_owned)
    } else {
        game.comment(node)
            .map_err(|error| broken(&error))?
            .map(ToOwned::to_owned)
    };
    Ok(comment.unwrap_or_default())
}

/// Writes the comment of a node (the initial comment for the root).
fn put_comment(game: &mut Game, node: NodeId, text: &str) -> Result<(), ToolError> {
    if node == game.root() {
        game.set_initial_comment(text);
        return Ok(());
    }
    game.set_comment(node, text).map_err(|error| broken(&error))
}

// ---------------------------------------------------------------------------
// chapter_create
// ---------------------------------------------------------------------------

/// Where a new chapter starts (spec section 6.4). At most one of the three
/// groups: `fen`/`moves`, `base`+`number`, `pgn`.
#[derive(Debug, Clone, Default, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ChapterFrom {
    /// FEN of the start position (X-FEN and Shredder-FEN accepted). Default:
    /// the standard start position.
    #[serde(default)]
    pub fen: Option<String>,
    /// Moves (SAN or UCI) played from `fen` or from the start position, as
    /// the main line of the chapter; up to 400.
    #[serde(default)]
    pub moves: Option<Vec<String>>,
    /// The `base_id` of a database (`db_list`), to copy a game from it. Goes
    /// together with `number`.
    #[serde(default)]
    pub base: Option<String>,
    /// The number of the game in `base`, from 1.
    #[serde(default)]
    pub number: Option<u32>,
    /// One PGN game to import (at most 256 KiB). Only the first game of the
    /// text is read.
    #[serde(default)]
    pub pgn: Option<String>,
    /// Keep only the first half moves of the main line, up to this many.
    /// Variations below the cut go with it.
    #[serde(default)]
    pub up_to_ply: Option<u32>,
    /// Drop the comments that came with the game (default false).
    #[serde(default)]
    pub strip_comments: Option<bool>,
}

/// Arguments of `chapter_create`.
#[derive(Debug, Clone, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ChapterCreateParams {
    /// The id of the study (`study_list`).
    pub study_id: String,
    /// The name of the chapter, 1 to 120 characters.
    pub name: String,
    /// The revision the study had when it was read; the call is refused with
    /// `revision_conflict` when the file changed meanwhile.
    #[serde(default)]
    pub expected_revision: Option<String>,
    /// Where the chapter starts. Absent: the standard start position.
    #[serde(default)]
    pub from: Option<ChapterFrom>,
    /// Which side the board shows at the bottom. Default: what the study
    /// says.
    #[serde(default)]
    pub orientation: Option<Side>,
    /// The comment before the first move (the introduction of the chapter).
    #[serde(default)]
    pub intro: Option<String>,
    /// Where to insert the chapter, from 1. Default: after the last one.
    #[serde(default)]
    pub position: Option<u32>,
}

/// Answer of `chapter_create`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, JsonSchema)]
pub struct ChapterCreated {
    /// The number of the new chapter, from 1.
    pub chapter: u32,
    /// The revision of the study after the write.
    pub revision: String,
    /// The path of the last move of the main line (empty when the chapter
    /// has no move yet).
    pub mainline_end: Vec<String>,
    /// What the call had to say about the content it took in: a PGN with
    /// reading problems, an embedded command removed from `intro`.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub warnings: Vec<String>,
}

impl ChapterCreated {
    /// A short text for the model.
    #[must_use]
    pub fn summary(&self) -> String {
        let mut text = format!(
            "Chapter {} created (revision {}); main line ends at {}.",
            self.chapter,
            self.revision,
            if self.mainline_end.is_empty() {
                "the start position".to_owned()
            } else {
                self.mainline_end.join(" ")
            }
        );
        for warning in &self.warnings {
            let _ = write!(text, " Warning: {warning}.");
        }
        clip_summary(text)
    }
}

/// Runs `chapter_create` (spec section 6.4, D4746).
///
/// # Errors
///
/// `unknown_study`, `revision_conflict`, `limit_exceeded` (64 chapters, the
/// name, the PGN), `invalid_arguments`, `invalid_position`, `illegal_move`,
/// `unknown_base`, `corrupt_file`, `read_only` and `io`.
pub fn create(
    store: &StudyStore,
    bases: &[AllowedBase],
    annotator: &str,
    params: &ChapterCreateParams,
) -> Result<ChapterCreated, ToolError> {
    let name = check_name(&params.name)?;
    let mut study = load_study(store, &params.study_id)?;
    if study.chapters.len() >= MAX_CHAPTERS {
        return Err(ToolError::new(
            ErrorCode::LimitExceeded,
            format!("The study already holds {MAX_CHAPTERS} chapters."),
        )
        .with_hint("Make another study, or delete a chapter with chapter_edit delete_chapter."));
    }
    let slot = insert_slot(study.chapters.len(), params.position)?;
    let mut warnings: Vec<String> = Vec::new();
    let empty = ChapterFrom::default();
    let from = params.from.as_ref().unwrap_or(&empty);
    let mut start = start_of(bases, from, &mut warnings)?;
    let game = &mut start.game;
    shape_game(game, from)?;
    if game.node_count() > MAX_NODES_PER_CHAPTER {
        return Err(ToolError::new(
            ErrorCode::LimitExceeded,
            format!("A chapter holds at most {MAX_NODES_PER_CHAPTER} nodes."),
        )
        .with_hint("Use from.up_to_ply to keep only the start of the game."));
    }
    let orientation = params
        .orientation
        .map_or(study.meta.orientation, orientation_of);
    write_tags(
        game,
        &ChapterTags {
            study_name: &study.meta.name,
            name: &name,
            orientation,
            annotator,
            source: start.source.as_deref(),
            copied: start.copied,
        },
    )?;
    if let Some(intro) = &params.intro {
        let (text, warning) = clean_comment(intro)?;
        warnings.extend(warning);
        game.set_initial_comment(&text);
    }
    let mainline_end = last_of_mainline(game)?;
    study.chapters.insert(slot, start.game);
    let revision = save_study(store, &mut study, params.expected_revision.as_deref())?;
    let chapter = u32::try_from(slot + 1).unwrap_or(u32::MAX);
    Ok(ChapterCreated {
        chapter,
        revision,
        mainline_end,
        warnings,
    })
}

/// [`create`] off the async threads: it reads and writes files.
///
/// # Errors
///
/// As [`create`], plus `not_configured` without a studies folder and `io`
/// when the work cannot be run.
pub async fn create_async(
    ctx: &ToolContext,
    params: &ChapterCreateParams,
) -> Result<ChapterCreated, ToolError> {
    let store = studies_of(ctx)?;
    let (bases, annotator, params) = (
        ctx.bases_shared(),
        ctx.annotator().to_owned(),
        params.clone(),
    );
    blocking(move || create(&store, &bases, &annotator, &params)).await
}

/// Where a new chapter goes in the study: `position` counts from 1, and
/// nothing means after the last chapter.
fn insert_slot(count: usize, position: Option<u32>) -> Result<usize, ToolError> {
    let Some(position) = position else {
        return Ok(count);
    };
    usize::try_from(position)
        .ok()
        .and_then(|p| p.checked_sub(1))
        .filter(|slot| *slot <= count)
        .ok_or_else(|| {
            invalid(
                format!("A chapter cannot be inserted at {position}."),
                format!(
                    "The study has {count} chapter(s): position goes from 1 to {}.",
                    count + 1
                ),
            )
        })
}

/// The tags of a new chapter (format document section 3.2).
struct ChapterTags<'a> {
    study_name: &'a str,
    name: &'a str,
    orientation: Orientation,
    annotator: &'a str,
    /// `<base_id>#<number>` for a chapter copied from a database (D4746).
    source: Option<&'a str>,
    /// The game came from a database or from a PGN: its own headers stay.
    copied: bool,
}

/// Writes the tags of a new chapter. The player names, the site, the date
/// and the result of a copied game stay as they came; `Event` always names
/// the study and the chapter.
fn write_tags(game: &mut Game, chapter: &ChapterTags<'_>) -> Result<(), ToolError> {
    let tags = game.tags_mut();
    tags.event = format!("{}: {}", chapter.study_name, chapter.name);
    if !chapter.copied {
        "MyChess".clone_into(&mut tags.site);
        tags.date = today();
        tags.result = GameResult::Unknown;
    }
    let extras: [(&str, &str); 3] = [
        ("StudyName", chapter.study_name),
        ("ChapterName", chapter.name),
        ("Orientation", chapter.orientation.as_str()),
    ];
    for (key, value) in extras {
        set_tag(tags, key, value)?;
    }
    set_tag(tags, "Annotator", chapter.annotator)?;
    if let Some(source) = chapter.source {
        set_tag(tags, "MyChessSource", source)?;
    }
    Ok(())
}

/// Writes one extra tag, turning a refusal into an internal error: every
/// name written here is a PGN symbol by construction.
fn set_tag(tags: &mut Tags, name: &str, value: &str) -> Result<(), ToolError> {
    let value = clip_chars(&normalize_text(value), MAX_TAG_VALUE_CHARS);
    tags.set_extra(name, &value).map_err(|error| {
        tracing::warn!(%error, name, "a chapter tag was refused");
        ToolError::new(ErrorCode::Io, "A tag of the chapter could not be written.")
    })
}

/// Where a new chapter starts: the game, where it was copied from and
/// whether its own headers must be kept.
struct ChapterStart {
    game: Game,
    /// `<base_id>#<number>` for a chapter copied from a database (D4746).
    source: Option<String>,
    copied: bool,
}

/// The game a chapter starts from, and the `MyChessSource` of a copy.
fn start_of(
    bases: &[AllowedBase],
    from: &ChapterFrom,
    warnings: &mut Vec<String>,
) -> Result<ChapterStart, ToolError> {
    let board = from.fen.is_some() || from.moves.is_some();
    let base = from.base.is_some() || from.number.is_some();
    let pgn = from.pgn.is_some();
    if usize::from(board) + usize::from(base) + usize::from(pgn) > 1 {
        return Err(invalid(
            "from mixes ways of starting a chapter.",
            "Use fen and/or moves, or base with number, or pgn: one of the three.",
        ));
    }
    if pgn {
        let text = from.pgn.as_deref().unwrap_or_default();
        return Ok(ChapterStart {
            game: game_of_pgn(text, warnings)?,
            source: None,
            copied: true,
        });
    }
    if base {
        let (Some(id), Some(number)) = (from.base.as_deref(), from.number) else {
            return Err(invalid(
                "A game of a database needs both base and number.",
                "db_search_header finds the number of a game.",
            ));
        };
        return Ok(ChapterStart {
            game: game_of_base(bases, id, number)?,
            source: Some(format!("{id}#{number}")),
            copied: true,
        });
    }
    let start = position::start_position(from.fen.as_deref())?;
    let moves = from.moves.as_deref().unwrap_or_default();
    Ok(ChapterStart {
        game: game_of_moves(start, moves)?,
        source: None,
        copied: false,
    })
}

/// A game built by playing `moves` from `start`.
fn game_of_moves(start: Position, moves: &[String]) -> Result<Game, ToolError> {
    check_move_count(moves.len())?;
    let mut game = Game::from_position(start);
    let mut node = game.root();
    for (index, token) in moves.iter().enumerate() {
        let pos = game
            .position_at(node)
            .map_err(|error| broken(&error))?
            .clone();
        let (mv, _) = position::read_move(&pos, token, false)
            .map_err(|reason| illegal_move(index, token, &pos, reason))?;
        node = game.add_move(node, mv).map_err(|error| broken(&error))?;
    }
    Ok(game)
}

/// The first game of a PGN text.
pub(super) fn game_of_pgn(text: &str, warnings: &mut Vec<String>) -> Result<Game, ToolError> {
    if text.len() > MAX_IMPORT_BYTES {
        return Err(ToolError::new(
            ErrorCode::LimitExceeded,
            format!("The PGN has more than {MAX_IMPORT_BYTES} bytes."),
        )
        .with_hint("Import one game at a time."));
    }
    let mut games = parse_pgn_text(text, &ReadOptions::default());
    if games.len() > 1 {
        warnings.push(format!(
            "the PGN held {} games: only the first became a chapter",
            games.len()
        ));
    }
    let first = games.drain(..).next().ok_or_else(|| {
        invalid(
            "That PGN holds no game.",
            "Give one game, with its tags and its moves.",
        )
    })?;
    if !first.diagnostics.is_empty() {
        warnings.push(format!(
            "the PGN had {} reading problem(s); it was read as well as possible",
            first.diagnostics.len()
        ));
    }
    Ok(first.game)
}

/// A game copied from a database (D4746), read through the same path
/// `db_get_game` uses.
pub(super) fn game_of_base(
    bases: &[AllowedBase],
    id: &str,
    number: u32,
) -> Result<Game, ToolError> {
    let base = db::base_of(bases, id)?;
    let source = base.source()?;
    let mut guard = source.lock();
    let total = GameSource::len(&*guard);
    if number == 0 || number > total {
        return Err(invalid(
            format!("That database has no game number {number}."),
            format!("Its games go from 1 to {total}."),
        ));
    }
    let game = GameSource::game(&mut *guard, number).map_err(|error| {
        tracing::warn!(%error, "cannot decode a game for a chapter");
        ToolError::new(ErrorCode::CorruptFile, "That game cannot be decoded.")
    })?;
    drop(guard);
    Ok(game)
}

/// Applies `up_to_ply` and `strip_comments` to the game of a new chapter.
fn shape_game(game: &mut Game, from: &ChapterFrom) -> Result<(), ToolError> {
    if from.strip_comments.unwrap_or(false) {
        game.strip_comments();
    }
    let Some(limit) = from.up_to_ply else {
        return Ok(());
    };
    let mut cut = game.root();
    let mut left = limit;
    for node in game.mainline().collect::<Vec<NodeId>>() {
        if left == 0 {
            break;
        }
        cut = node;
        left -= 1;
    }
    game.truncate_after(cut).map_err(|error| broken(&error))
}

/// The path of the last move of the main line.
fn last_of_mainline(game: &Game) -> Result<Vec<String>, ToolError> {
    match game.mainline().last() {
        Some(node) => path_of(game, node),
        None => Ok(Vec::new()),
    }
}

/// Refuses a line over the ceiling of one call (spec section 6.4).
fn check_move_count(count: usize) -> Result<(), ToolError> {
    if count > MAX_MOVES_PER_CALL {
        return Err(ToolError::new(
            ErrorCode::LimitExceeded,
            format!("{count} moves given; one call takes {MAX_MOVES_PER_CALL}."),
        )
        .with_hint("Split the line over several calls, each starting where the last ended."));
    }
    Ok(())
}

// ---------------------------------------------------------------------------
// chapter_add_moves
// ---------------------------------------------------------------------------

/// What a new line becomes in the chapter.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum AddMode {
    /// Follow the moves the chapter has and add the rest: a continuation
    /// when the node ends the line, a variation when it already goes on.
    #[default]
    Auto,
    /// The line becomes the main line from `after` on.
    Mainline,
    /// The line always branches; refused when the node has no main line yet.
    Variation,
}

/// Arguments of `chapter_add_moves`.
#[derive(Debug, Clone, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ChapterAddMovesParams {
    /// The id of the study (`study_list`).
    pub study_id: String,
    /// The number of the chapter, from 1.
    pub chapter: u32,
    /// The path of the node the line starts from: the moves from the start
    /// of the chapter, in SAN or UCI. `[]` is the start position.
    pub after: Vec<String>,
    /// The moves to play from there, in SAN or UCI; 1 to 400. A null move
    /// (`--`) is refused.
    pub moves: Vec<String>,
    /// What the new moves become (default `auto`).
    #[serde(default, rename = "as")]
    pub mode: Option<AddMode>,
    /// The revision the study had when it was read.
    #[serde(default)]
    pub expected_revision: Option<String>,
}

/// Answer of `chapter_add_moves`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, JsonSchema)]
pub struct MovesAdded {
    /// The revision of the study after the write.
    pub revision: String,
    /// The path of the last move of the line, in canonical SAN.
    pub end: Vec<String>,
    /// How many nodes the call created.
    pub created: u32,
    /// How many moves of the line were already there and were reused.
    pub existing: u32,
    /// The FEN after the last move.
    pub fen_end: String,
}

impl MovesAdded {
    /// A short text for the model.
    #[must_use]
    pub fn summary(&self) -> String {
        clip_summary(format!(
            "{} move(s) added, {} already there (revision {}); the line ends at {} ({}).",
            self.created,
            self.existing,
            self.revision,
            if self.end.is_empty() {
                "the start position".to_owned()
            } else {
                self.end.join(" ")
            },
            self.fen_end
        ))
    }
}

/// What the dry run of a line found: the moves to play and where the first
/// new one attaches.
struct Plan {
    moves: Vec<Move>,
    created: usize,
    existing: usize,
    /// The node the first new move hangs from, when there is one.
    attach: Option<NodeId>,
}

/// Runs `chapter_add_moves` (spec section 6.4, D4715).
///
/// The whole line is validated before anything is written: an illegal move,
/// a null move or a line over the ceilings leaves the file untouched.
///
/// # Errors
///
/// `unknown_study`, `unknown_chapter`, `path_not_found`, `illegal_move`,
/// `limit_exceeded`, `invalid_arguments`, `revision_conflict`, `read_only`,
/// `corrupt_file` and `io`.
pub fn add_moves(
    store: &StudyStore,
    params: &ChapterAddMovesParams,
) -> Result<MovesAdded, ToolError> {
    if params.moves.is_empty() {
        return Err(invalid(
            "No move was given.",
            "moves holds the moves to play from after, in SAN or UCI.",
        ));
    }
    check_move_count(params.moves.len())?;
    let mut study = load_study(store, &params.study_id)?;
    let index = chapter_index(&study, params.chapter)?;
    let mode = params.mode.unwrap_or_default();
    let (plan, after) = {
        let game = &study.chapters[index];
        let after = node_of(game, &params.after)?;
        let plan = plan_line(game, after, &params.moves)?;
        check_plan(game, &plan, mode)?;
        (plan, after)
    };
    let game = &mut study.chapters[index];
    let mut node = after;
    for mv in plan.moves {
        let parent = node;
        let (child, _) = game
            .add_move_new(parent, mv)
            .map_err(|error| broken(&error))?;
        if mode == AddMode::Mainline && game.is_variation(child).map_err(|e| broken(&e))? {
            game.promote_variation(child).map_err(|e| broken(&e))?;
        }
        node = child;
    }
    let end = path_of(game, node)?;
    let fen_end = game
        .position_at(node)
        .map_err(|error| broken(&error))?
        .fen();
    let revision = save_study(store, &mut study, params.expected_revision.as_deref())?;
    Ok(MovesAdded {
        revision,
        end,
        created: u32::try_from(plan.created).unwrap_or(u32::MAX),
        existing: u32::try_from(plan.existing).unwrap_or(u32::MAX),
        fen_end,
    })
}

/// [`add_moves`] off the async threads.
///
/// # Errors
///
/// As [`add_moves`], plus `not_configured` without a studies folder.
pub async fn add_moves_async(
    ctx: &ToolContext,
    params: &ChapterAddMovesParams,
) -> Result<MovesAdded, ToolError> {
    let (store, params) = (studies_of(ctx)?, params.clone());
    blocking(move || add_moves(&store, &params)).await
}

/// Reads the whole line without touching the chapter: every move is parsed
/// in its position and the moves the chapter already has are counted as
/// reused (D4715).
fn plan_line(game: &Game, after: NodeId, moves: &[String]) -> Result<Plan, ToolError> {
    let mut pos = game
        .position_at(after)
        .map_err(|error| broken(&error))?
        .clone();
    let mut plan = Plan {
        moves: Vec::with_capacity(moves.len()),
        created: 0,
        existing: 0,
        attach: None,
    };
    // `None` once the line has left what the chapter holds: from there on
    // every move is a new node.
    let mut node = Some(after);
    for (index, token) in moves.iter().enumerate() {
        let (mv, _) = position::read_move(&pos, token, false)
            .map_err(|reason| illegal_move(index, token, &pos, reason))?;
        match node {
            Some(current) => {
                if let Some(child) = game.find_child(current, mv).map_err(|e| broken(&e))? {
                    plan.existing += 1;
                    node = Some(child);
                } else {
                    plan.created += 1;
                    plan.attach = Some(current);
                    node = None;
                }
            }
            None => plan.created += 1,
        }
        pos = pos.after(mv).map_err(|error| {
            tracing::warn!(%error, "a move validated in a position was refused by it");
            ToolError::new(ErrorCode::Io, "The line could not be played.")
        })?;
        plan.moves.push(mv);
    }
    Ok(plan)
}

/// The ceilings and the mode, checked before anything is written.
fn check_plan(game: &Game, plan: &Plan, mode: AddMode) -> Result<(), ToolError> {
    if game.node_count() + plan.created > MAX_NODES_PER_CHAPTER {
        return Err(ToolError::new(
            ErrorCode::LimitExceeded,
            format!(
                "The chapter would hold {} nodes, over the limit of {MAX_NODES_PER_CHAPTER}.",
                game.node_count() + plan.created
            ),
        )
        .with_hint("Put the line in a chapter of its own."));
    }
    if mode != AddMode::Variation {
        return Ok(());
    }
    let Some(attach) = plan.attach else {
        return Ok(());
    };
    if game.children(attach).map_err(|e| broken(&e))?.is_empty() {
        return Err(invalid(
            "The line cannot be a variation: the node it leaves has no main line yet.",
            "Use as: auto or as: mainline to start the line there.",
        ));
    }
    Ok(())
}

// ---------------------------------------------------------------------------
// engine lines (engine_analyze.insert, D4723)
// ---------------------------------------------------------------------------

/// One line of an engine, ready to be written into a chapter.
pub(super) struct EngineLine {
    /// The moves of the line, in SAN, already cut at `max_plies`.
    pub moves: Vec<String>,
    /// The `[%eval ...]` command of the line, as the format writes it.
    pub eval: String,
    /// Where the line comes from: `"Stockfish 17, depth 24"` (D4723).
    pub provenance: String,
}

/// What [`insert_engine_lines`] wrote.
pub(super) struct LinesWritten {
    /// The path of the last move of each line, in canonical SAN.
    pub paths: Vec<Vec<String>>,
    /// The revision of the study after the write.
    pub revision: String,
    /// How many nodes were created.
    pub created: u32,
}

/// Writes the comment of the first move of an engine line: the evaluation
/// and the provenance are the server's (D4716), so a `[%eval]` that was
/// there is replaced, while the prose a model wrote is kept.
fn put_engine_comment(
    game: &mut Game,
    node: NodeId,
    eval: &str,
    provenance: &str,
) -> Result<(), ToolError> {
    let mut parts = CommentParts::of(&comment_of(game, node)?);
    parts.kept.retain(|block| !block.starts_with("[%eval"));
    parts.kept.insert(0, eval.to_owned());
    // The provenance replaces the one of an earlier search on the same node,
    // so repeated analyses do not pile sentences up.
    let kept_text: Vec<&str> = parts
        .text
        .split(". ")
        .filter(|sentence| !is_provenance(sentence))
        .collect();
    let mut text = kept_text.join(". ");
    if !text.is_empty() && !text.ends_with('.') {
        text.push('.');
    }
    if !text.is_empty() {
        text.push(' ');
    }
    text.push_str(provenance);
    parts.text = normalize_text(&text);
    let rendered = parts.render();
    put_comment(game, node, &rendered)
}

/// Whether a sentence is a provenance line this tool wrote before:
/// `<engine>, depth <n>`, with a name before the comma and a number after
/// `depth`.
fn is_provenance(sentence: &str) -> bool {
    let trimmed = sentence.trim().trim_end_matches('.');
    let Some((name, depth)) = trimmed.rsplit_once(", depth ") else {
        return false;
    };
    !name.is_empty() && !depth.is_empty() && depth.chars().all(|c| c.is_ascii_digit())
}

/// Writes engine lines into a chapter as variations of `node` (D4723).
///
/// Nothing is promoted to the main line: a line whose first move is already
/// the main continuation simply follows it, and a new move becomes a
/// variation. The whole write is checked before anything is saved.
///
/// # Errors
///
/// `unknown_study`, `unknown_chapter`, `path_not_found`, `limit_exceeded`,
/// `revision_conflict`, `read_only`, `corrupt_file` and `io`.
pub(super) fn insert_engine_lines(
    store: &StudyStore,
    study_id: &str,
    chapter: u32,
    path: &[String],
    lines: &[EngineLine],
    expected: Option<&str>,
) -> Result<LinesWritten, ToolError> {
    let mut study = load_study(store, study_id)?;
    let index = chapter_index(&study, chapter)?;
    let anchor = {
        let game = &study.chapters[index];
        node_of(game, path)?
    };
    // Every line is planned first, so the ceiling of the chapter is known
    // before a single node is created.
    let mut planned = 0;
    {
        let game = &study.chapters[index];
        for line in lines {
            let plan = plan_line(game, anchor, &line.moves)?;
            planned += plan.created;
        }
    }
    let game = &mut study.chapters[index];
    if game.node_count() + planned > MAX_NODES_PER_CHAPTER {
        return Err(ToolError::new(
            ErrorCode::LimitExceeded,
            format!(
                "The chapter would hold {} nodes, over the limit of {MAX_NODES_PER_CHAPTER}.",
                game.node_count() + planned
            ),
        )
        .with_hint("Ask for fewer lines, a smaller max_plies, or use another chapter."));
    }
    let mut paths = Vec::with_capacity(lines.len());
    let mut created = 0_u32;
    for line in lines {
        let mut node = anchor;
        let mut first = None;
        for san in &line.moves {
            let position = game.position_at(node).map_err(|e| broken(&e))?.clone();
            let Ok((mv, _)) = position::read_move(&position, san, false) else {
                // The engine's own PV: unreachable unless the tree is broken.
                break;
            };
            let found = game.find_child(node, mv).map_err(|e| broken(&e))?;
            let child = if let Some(existing) = found {
                existing
            } else {
                created = created.saturating_add(1);
                game.add_move_new(node, mv).map_err(|e| broken(&e))?.0
            };
            first.get_or_insert(child);
            node = child;
        }
        if let Some(head) = first {
            put_engine_comment(game, head, &line.eval, &line.provenance)?;
        }
        paths.push(path_of(game, node)?);
    }
    let revision = save_study(store, &mut study, expected)?;
    Ok(LinesWritten {
        paths,
        revision,
        created,
    })
}

// ---------------------------------------------------------------------------
// chapter_annotate
// ---------------------------------------------------------------------------

/// How a comment meets the one already there.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum CommentMode {
    /// Add the text to the comment (default).
    #[default]
    Append,
    /// Replace the text of the comment. The marks and the commands the
    /// server owns (`[%eval]`) stay.
    Set,
}

/// A colour of an arrow or of a square (D4717).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum MarkColor {
    /// Green (`G`), the default.
    #[default]
    Green,
    /// Red (`R`).
    Red,
    /// Yellow (`Y`).
    Yellow,
    /// Blue (`B`).
    Blue,
}

impl MarkColor {
    /// The `ChessBase` letter.
    fn letter(self) -> char {
        match self {
            MarkColor::Green => 'G',
            MarkColor::Red => 'R',
            MarkColor::Yellow => 'Y',
            MarkColor::Blue => 'B',
        }
    }
}

/// An arrow to draw on the board.
#[derive(Debug, Clone, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ArrowParam {
    /// Where it starts (`e2`).
    pub from: String,
    /// Where it points (`e4`).
    pub to: String,
    /// Its colour (default green).
    #[serde(default)]
    pub color: Option<MarkColor>,
}

/// A square to mark on the board.
#[derive(Debug, Clone, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct SquareParam {
    /// The square (`d4`).
    pub square: String,
    /// Its colour (default green).
    #[serde(default)]
    pub color: Option<MarkColor>,
}

/// What to write on one node.
#[derive(Debug, Clone, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct Annotation {
    /// The node: the moves from the start of the chapter, in SAN or UCI.
    /// `[]` is the comment before the first move.
    pub path: Vec<String>,
    /// The comment after the move, at most 4000 characters. Embedded
    /// commands in it are removed and reported.
    #[serde(default)]
    pub comment: Option<String>,
    /// How `comment` and `comment_before` meet what is there (default
    /// `append`).
    #[serde(default)]
    pub mode: Option<CommentMode>,
    /// The comment before the move. Not for `path: []`.
    #[serde(default)]
    pub comment_before: Option<String>,
    /// NAGs as symbols (`"!"`, `"?"`, `"!!"`, `"!?"`, `"="`, `"+="`, `"+-"`)
    /// or as `"$n"`; at most 8 per node. Not for `path: []`.
    #[serde(default)]
    pub nags: Option<Vec<String>>,
    /// Drop the NAGs the node has before adding `nags` (default false).
    #[serde(default)]
    pub remove_nags: Option<bool>,
    /// Arrows, written as `[%cal ...]`.
    #[serde(default)]
    pub arrows: Option<Vec<ArrowParam>>,
    /// Squares, written as `[%csl ...]`.
    #[serde(default)]
    pub squares: Option<Vec<SquareParam>>,
    /// Drop the arrows and squares the node has before adding the new ones
    /// (default false).
    #[serde(default)]
    pub clear_marks: Option<bool>,
}

/// Arguments of `chapter_annotate`.
#[derive(Debug, Clone, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ChapterAnnotateParams {
    /// The id of the study (`study_list`).
    pub study_id: String,
    /// The number of the chapter, from 1.
    pub chapter: u32,
    /// The revision the study had when it was read.
    #[serde(default)]
    pub expected_revision: Option<String>,
    /// What to write, 1 to 100 nodes. Two annotations may not address the
    /// same node.
    pub annotations: Vec<Annotation>,
}

/// Something the call had to say about one node.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, JsonSchema)]
pub struct AnnotationWarning {
    /// The node, in canonical SAN.
    pub path: Vec<String>,
    /// What happened.
    pub message: String,
}

/// Answer of `chapter_annotate`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, JsonSchema)]
pub struct AnnotationsApplied {
    /// The revision of the study after the write.
    pub revision: String,
    /// How many annotations were written (all of them, or none).
    pub applied: u32,
    /// What was changed about the text that came in.
    pub warnings: Vec<AnnotationWarning>,
}

impl AnnotationsApplied {
    /// A short text for the model.
    #[must_use]
    pub fn summary(&self) -> String {
        let mut text = format!(
            "{} annotation(s) written (revision {}).",
            self.applied, self.revision
        );
        for warning in &self.warnings {
            let _ = write!(
                text,
                " At {}: {}.",
                if warning.path.is_empty() {
                    "the start of the chapter".to_owned()
                } else {
                    warning.path.join(" ")
                },
                warning.message
            );
        }
        clip_summary(text)
    }
}

/// One annotation, read and ready to be written.
struct Prepared {
    node: NodeId,
    comment: String,
    comment_before: Option<String>,
    nags: Vec<Nag>,
    remove_nags: bool,
}

/// Runs `chapter_annotate` (spec section 6.4, D4716-D4718).
///
/// Every annotation is read before the first one is written: a path no node
/// has, a NAG that does not parse or a comment over the ceiling fails the
/// whole call and changes nothing.
///
/// # Errors
///
/// `unknown_study`, `unknown_chapter`, `path_not_found`, `illegal_move`,
/// `invalid_arguments`, `limit_exceeded`, `revision_conflict`, `read_only`,
/// `corrupt_file` and `io`.
pub fn annotate(
    store: &StudyStore,
    params: &ChapterAnnotateParams,
) -> Result<AnnotationsApplied, ToolError> {
    check_annotation_count(params.annotations.len())?;
    let mut study = load_study(store, &params.study_id)?;
    let index = chapter_index(&study, params.chapter)?;
    let mut warnings: Vec<AnnotationWarning> = Vec::new();
    let prepared = {
        let game = &study.chapters[index];
        let mut prepared: Vec<Prepared> = Vec::with_capacity(params.annotations.len());
        for annotation in &params.annotations {
            let one = prepare(game, annotation, &mut warnings)?;
            if prepared.iter().any(|other| other.node == one.node) {
                return Err(invalid(
                    "Two annotations address the same node.",
                    "Put everything about one node in a single annotation.",
                ));
            }
            prepared.push(one);
        }
        prepared
    };
    let game = &mut study.chapters[index];
    for one in &prepared {
        apply(game, one)?;
    }
    let revision = save_study(store, &mut study, params.expected_revision.as_deref())?;
    Ok(AnnotationsApplied {
        revision,
        applied: u32::try_from(prepared.len()).unwrap_or(u32::MAX),
        warnings,
    })
}

/// [`annotate`] off the async threads.
///
/// # Errors
///
/// As [`annotate`], plus `not_configured` without a studies folder.
pub async fn annotate_async(
    ctx: &ToolContext,
    params: &ChapterAnnotateParams,
) -> Result<AnnotationsApplied, ToolError> {
    let (store, params) = (studies_of(ctx)?, params.clone());
    blocking(move || annotate(&store, &params)).await
}

fn check_annotation_count(count: usize) -> Result<(), ToolError> {
    if count == 0 {
        return Err(invalid(
            "No annotation was given.",
            "annotations holds 1 to 100 entries, each with a path.",
        ));
    }
    if count > MAX_ANNOTATIONS_PER_CALL {
        return Err(ToolError::new(
            ErrorCode::LimitExceeded,
            format!("{count} annotations given; one call takes {MAX_ANNOTATIONS_PER_CALL}."),
        )
        .with_hint("Split them over several calls."));
    }
    Ok(())
}

/// Reads one annotation against the chapter, without changing it.
fn prepare(
    game: &Game,
    annotation: &Annotation,
    warnings: &mut Vec<AnnotationWarning>,
) -> Result<Prepared, ToolError> {
    let node = node_of(game, &annotation.path)?;
    let is_root = node == game.root();
    let path = path_of(game, node)?;
    let mut warn = |message: String| {
        warnings.push(AnnotationWarning {
            path: path.clone(),
            message,
        });
    };
    let mode = annotation.mode.unwrap_or_default();
    let mut parts = CommentParts::of(&comment_of(game, node)?);
    if annotation.clear_marks.unwrap_or(false) {
        parts.marks.clear();
        parts.drawings.clear();
    }
    if let Some(comment) = &annotation.comment {
        let (text, warning) = clean_comment(comment)?;
        if let Some(warning) = warning {
            warn(warning);
        }
        parts.text = match mode {
            CommentMode::Set => text,
            CommentMode::Append => {
                let mut joined = parts.text.clone();
                push_part(&mut joined, &text);
                joined
            }
        };
    }
    add_marks(&mut parts, annotation)?;
    let comment = parts.render();
    if comment.chars().count() > MAX_COMMENT_CHARS {
        return Err(ToolError::new(
            ErrorCode::LimitExceeded,
            format!("The comment of that node would pass {MAX_COMMENT_CHARS} characters."),
        )
        .with_hint("Use mode: set, or write a shorter comment."));
    }
    let comment_before = prepare_comment_before(game, annotation, node, is_root, mode)?;
    // D4741: the moves the text cites are checked against the line. A move
    // that matches nothing is a warning, never a refusal: the comment may be
    // about a position the chapter does not hold.
    let cited: String = [
        annotation.comment.as_deref(),
        annotation.comment_before.as_deref(),
    ]
    .into_iter()
    .flatten()
    .collect::<Vec<&str>>()
    .join(" ");
    if !cited.is_empty() {
        let unverified = unverified_moves(game, node, &cited);
        if !unverified.is_empty() {
            warn(format!(
                "unverified_moves: {} is not legal in this position, nor in the {CITED_LOOKAHEAD} moves of the line before or after it",
                unverified.join(", ")
            ));
        }
    }
    let nags = prepare_nags(game, annotation, node, is_root)?;
    Ok(Prepared {
        node,
        comment,
        comment_before,
        nags,
        remove_nags: annotation.remove_nags.unwrap_or(false),
    })
}

/// The SAN inside a word of a comment, if the word looks like a move
/// (D4741): the optional move number of PGN is dropped (`17.Nf3`,
/// `17...Nxe4`), and so is the punctuation around it. Only the shape is
/// checked here; whether the move is legal is another question.
///
/// The filter is deliberately narrow: a word that is not shaped like SAN is
/// never reported, so ordinary prose cannot produce warnings. SAN is always
/// written with the English letters (D4740).
fn cited_san(word: &str) -> Option<String> {
    let trimmed = word.trim_matches(|c: char| {
        c.is_whitespace()
            || matches!(
                c,
                '(' | ')'
                    | '['
                    | ']'
                    | '{'
                    | '}'
                    | '"'
                    | '\''
                    | '“'
                    | '”'
                    | '‘'
                    | '’'
                    | ','
                    | ';'
                    | ':'
                    | '—'
                    | '–'
            )
    });
    // The move number, when there is one: digits and at least one dot.
    let body = match trimmed.find(['.', '…']) {
        Some(at) if at > 0 && trimmed[..at].chars().all(|c| c.is_ascii_digit()) && at <= 4 => {
            trimmed[at..].trim_start_matches(['.', '…'])
        }
        _ => trimmed,
    };
    // The marks of an annotator and the punctuation of the sentence.
    let body = body.trim_end_matches(['!', '?', '.', ',']);
    is_san_shaped(body).then(|| body.to_owned())
}

/// Whether `text` is shaped like a move in SAN: castling, or an optional
/// piece letter, an optional disambiguation, an optional capture, the square
/// of arrival, an optional promotion and an optional check or mate sign.
fn is_san_shaped(text: &str) -> bool {
    let plain = text.trim_end_matches(['+', '#']);
    if plain == "O-O" || plain == "O-O-O" {
        return true;
    }
    let chars: Vec<char> = plain.chars().collect();
    let piece = usize::from(
        chars
            .first()
            .is_some_and(|c| matches!(c, 'K' | 'Q' | 'R' | 'B' | 'N')),
    );
    // The promotion, when there is one, closes the move: `=Q`.
    let mut end = chars.len();
    if let Some(at) = chars.iter().rposition(|c| *c == '=') {
        if at + 2 != chars.len() || !matches!(chars[at + 1], 'Q' | 'R' | 'B' | 'N') {
            return false;
        }
        end = at;
    }
    // The square of arrival is the last file and rank.
    let Some(square) = end.checked_sub(2).filter(|start| *start >= piece) else {
        return false;
    };
    if !chars
        .get(square)
        .is_some_and(|file| ('a'..='h').contains(file))
        || !chars
            .get(square + 1)
            .is_some_and(|rank| ('1'..='8').contains(rank))
    {
        return false;
    }
    // What is between the piece letter and the square: a file, a rank and an
    // `x`, each at most once and in that order.
    let front = &chars[piece..square];
    let mut index = 0;
    if front.first().is_some_and(|c| ('a'..='h').contains(c)) {
        index += 1;
    }
    if front.get(index).is_some_and(|c| ('1'..='8').contains(c)) {
        index += 1;
    }
    if front.get(index) == Some(&'x') {
        index += 1;
    }
    index == front.len()
}

/// The positions a move cited in the comment of `node` may belong to
/// (D4741): the one the node reaches, and up to [`CITED_LOOKAHEAD`] moves of
/// the line on either side of it.
fn nearby_positions(game: &Game, node: NodeId) -> Vec<Position> {
    let mut positions = Vec::with_capacity(2 * CITED_LOOKAHEAD + 1);
    let mut push = |id: NodeId| {
        if let Ok(position) = game.position_at(id) {
            positions.push(position.clone());
        }
    };
    push(node);
    let mut current = node;
    for _ in 0..CITED_LOOKAHEAD {
        let Ok(Some(parent)) = game.parent(current) else {
            break;
        };
        push(parent);
        current = parent;
    }
    let mut current = node;
    for _ in 0..CITED_LOOKAHEAD {
        let Some(next) = game
            .children(current)
            .ok()
            .and_then(|children| children.first().copied())
        else {
            break;
        };
        push(next);
        current = next;
    }
    positions
}

/// The moves `text` cites that are legal in none of the positions around
/// `node` (D4741). Only a warning: nothing is ever refused for this.
fn unverified_moves(game: &Game, node: NodeId, text: &str) -> Vec<String> {
    let positions = nearby_positions(game, node);
    if positions.is_empty() {
        return Vec::new();
    }
    let mut out: Vec<String> = Vec::new();
    for word in text.split_whitespace().take(CITED_WORDS) {
        let Some(san) = cited_san(word) else { continue };
        if positions
            .iter()
            .any(|position| position.parse_san(&san, SanMode::Tolerant).is_ok())
        {
            continue;
        }
        if !out.contains(&san) {
            out.push(san);
        }
        if out.len() >= CITED_REPORTED {
            break;
        }
    }
    out
}

/// The comment before the move, when the annotation writes one.
fn prepare_comment_before(
    game: &Game,
    annotation: &Annotation,
    node: NodeId,
    is_root: bool,
    mode: CommentMode,
) -> Result<Option<String>, ToolError> {
    let Some(text) = &annotation.comment_before else {
        return Ok(None);
    };
    if is_root {
        return Err(invalid(
            "The start of a chapter has no comment before a move.",
            "Use comment with path: [] for the introduction of the chapter.",
        ));
    }
    let (text, _) = clean_comment(text)?;
    let joined = match mode {
        CommentMode::Set => text,
        CommentMode::Append => {
            let mut joined = game
                .comment_before(node)
                .map_err(|error| broken(&error))?
                .map(normalize_text)
                .unwrap_or_default();
            push_part(&mut joined, &text);
            joined
        }
    };
    if joined.chars().count() > MAX_COMMENT_CHARS {
        return Err(ToolError::new(
            ErrorCode::LimitExceeded,
            format!("A comment may hold {MAX_COMMENT_CHARS} characters at most."),
        ));
    }
    Ok(Some(joined))
}

/// The NAGs the annotation adds, parsed.
fn prepare_nags(
    game: &Game,
    annotation: &Annotation,
    node: NodeId,
    is_root: bool,
) -> Result<Vec<Nag>, ToolError> {
    let Some(tokens) = annotation.nags.as_deref() else {
        return Ok(Vec::new());
    };
    if tokens.is_empty() {
        return Ok(Vec::new());
    }
    if is_root {
        return Err(invalid(
            "The start of a chapter has no move to mark with a NAG.",
            "Give the path of a move, or use comment with path: [].",
        ));
    }
    let mut nags: Vec<Nag> = Vec::with_capacity(tokens.len());
    for token in tokens {
        let nag = Nag::parse(token.trim()).ok_or_else(|| {
            invalid(
                format!("`{}` is not a NAG.", clip_chars(token, MAX_ECHO_CHARS)),
                "A NAG is a symbol such as !, ?, !!, !?, =, +=, +- or the text $n.",
            )
        })?;
        if !nags.contains(&nag) {
            nags.push(nag);
        }
    }
    let kept = if annotation.remove_nags.unwrap_or(false) {
        0
    } else {
        game.nags(node).map_err(|error| broken(&error))?.len()
    };
    if kept + nags.len() > MAX_NAGS_PER_NODE {
        return Err(ToolError::new(
            ErrorCode::LimitExceeded,
            format!("A move holds at most {MAX_NAGS_PER_NODE} NAGs."),
        )
        .with_hint("Use remove_nags: true to replace the ones that are there."));
    }
    Ok(nags)
}

/// Adds the arrows and the squares of the annotation to the comment parts.
fn add_marks(parts: &mut CommentParts, annotation: &Annotation) -> Result<(), ToolError> {
    for arrow in annotation.arrows.as_deref().unwrap_or_default() {
        let from = square_of(&arrow.from)?;
        let to = square_of(&arrow.to)?;
        if from == to {
            return Err(invalid(
                format!("An arrow cannot start and end on {from}."),
                "Use squares to mark one square.",
            ));
        }
        parts.add_mark(Mark {
            from,
            to: Some(to),
            color: arrow.color.unwrap_or_default().letter(),
        });
    }
    for square in annotation.squares.as_deref().unwrap_or_default() {
        parts.add_mark(Mark {
            from: square_of(&square.square)?,
            to: None,
            color: square.color.unwrap_or_default().letter(),
        });
    }
    if parts.mark_count() > MAX_MARKS_PER_NODE {
        return Err(ToolError::new(
            ErrorCode::LimitExceeded,
            format!("A node holds at most {MAX_MARKS_PER_NODE} marks."),
        )
        .with_hint("Use clear_marks: true to replace the ones that are there."));
    }
    Ok(())
}

/// A square of the board, as the model writes it (`e4`).
fn square_of(text: &str) -> Result<Square, ToolError> {
    Square::from_ascii(text.trim().as_bytes()).map_err(|_| {
        invalid(
            format!("`{}` is not a square.", clip_chars(text, MAX_ECHO_CHARS)),
            "A square is a file and a rank, from a1 to h8.",
        )
    })
}

/// Writes one prepared annotation.
fn apply(game: &mut Game, one: &Prepared) -> Result<(), ToolError> {
    put_comment(game, one.node, &one.comment)?;
    if let Some(before) = &one.comment_before {
        game.set_comment_before(one.node, before)
            .map_err(|error| broken(&error))?;
    }
    if one.remove_nags {
        game.clear_nags(one.node).map_err(|error| broken(&error))?;
    }
    for nag in &one.nags {
        game.add_nag(one.node, *nag)
            .map_err(|error| broken(&error))?;
    }
    Ok(())
}

// ---------------------------------------------------------------------------
// chapter_edit
// ---------------------------------------------------------------------------

/// What `chapter_edit` does.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum EditOp {
    /// Deletes the variation at `path` and everything below it.
    DeleteVariation,
    /// Makes the variation at `path` the main line of its node.
    PromoteVariation,
    /// Moves the variation at `path` to the first variation slot.
    MakeFirst,
    /// Deletes everything after the node at `path`.
    TruncateAfter,
    /// Writes PGN headers. `FEN`, `SetUp` and `Variant` never change.
    SetTags,
    /// Renames the chapter.
    Rename,
    /// Sets which side the board shows at the bottom.
    SetOrientation,
    /// Moves the chapter to another place in the study.
    Move,
    /// Deletes the chapter.
    DeleteChapter,
}

/// Arguments of `chapter_edit`.
#[derive(Debug, Clone, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ChapterEditParams {
    /// The id of the study (`study_list`).
    pub study_id: String,
    /// The number of the chapter, from 1.
    pub chapter: u32,
    /// The revision the study had when it was read.
    #[serde(default)]
    pub expected_revision: Option<String>,
    /// What to do.
    pub op: EditOp,
    /// The node the tree operations work on: the moves from the start of the
    /// chapter, in SAN or UCI.
    #[serde(default)]
    pub path: Option<Vec<String>>,
    /// The headers of `set_tags`, at most 32; an empty value removes the tag.
    #[serde(default)]
    pub tags: Option<BTreeMap<String, String>>,
    /// The new name, for `rename`; 1 to 120 characters.
    #[serde(default)]
    pub name: Option<String>,
    /// The side at the bottom, for `set_orientation`.
    #[serde(default)]
    pub orientation: Option<Side>,
    /// Where the chapter goes, from 1, for `move`.
    #[serde(default)]
    pub to: Option<u32>,
}

/// Answer of `chapter_edit`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, JsonSchema)]
pub struct ChapterEdited {
    /// The revision of the study after the write.
    pub revision: String,
    /// How many chapters the study holds now.
    pub chapters: u32,
}

impl ChapterEdited {
    /// A short text for the model.
    #[must_use]
    pub fn summary(&self) -> String {
        clip_summary(format!(
            "Done (revision {}); the study holds {} chapter(s).",
            self.revision, self.chapters
        ))
    }
}

/// Runs `chapter_edit` (spec section 6.4).
///
/// # Errors
///
/// `unknown_study`, `unknown_chapter`, `path_not_found`, `illegal_move`,
/// `invalid_arguments`, `limit_exceeded`, `revision_conflict`, `read_only`,
/// `corrupt_file` and `io`.
pub fn edit(store: &StudyStore, params: &ChapterEditParams) -> Result<ChapterEdited, ToolError> {
    let mut study = load_study(store, &params.study_id)?;
    let index = chapter_index(&study, params.chapter)?;
    match params.op {
        EditOp::DeleteChapter => {
            study.chapters.remove(index);
        }
        EditOp::Move => move_chapter(&mut study, index, params.to)?,
        _ => edit_chapter(&mut study, index, params)?,
    }
    let revision = save_study(store, &mut study, params.expected_revision.as_deref())?;
    Ok(ChapterEdited {
        revision,
        chapters: u32::try_from(study.chapters.len()).unwrap_or(u32::MAX),
    })
}

/// [`edit`] off the async threads.
///
/// # Errors
///
/// As [`edit`], plus `not_configured` without a studies folder.
pub async fn edit_async(
    ctx: &ToolContext,
    params: &ChapterEditParams,
) -> Result<ChapterEdited, ToolError> {
    let (store, params) = (studies_of(ctx)?, params.clone());
    blocking(move || edit(&store, &params)).await
}

/// Moves the chapter to the place `to` names (from 1).
fn move_chapter(study: &mut Study, index: usize, to: Option<u32>) -> Result<(), ToolError> {
    let count = study.chapters.len();
    let slot = to
        .and_then(|to| usize::try_from(to).ok())
        .and_then(|to| to.checked_sub(1))
        .filter(|slot| *slot < count)
        .ok_or_else(|| {
            invalid(
                "move needs to, the place the chapter goes to.",
                format!("to goes from 1 to {count}."),
            )
        })?;
    let game = study.chapters.remove(index);
    study.chapters.insert(slot, game);
    Ok(())
}

/// The operations that work inside one chapter.
fn edit_chapter(
    study: &mut Study,
    index: usize,
    params: &ChapterEditParams,
) -> Result<(), ToolError> {
    let study_name = study.meta.name.clone();
    let game = &mut study.chapters[index];
    match params.op {
        EditOp::DeleteVariation | EditOp::PromoteVariation | EditOp::MakeFirst => {
            let node = node_of(game, &path_param(params)?)?;
            let result = match params.op {
                EditOp::DeleteVariation => game.delete_variation(node),
                EditOp::PromoteVariation => game.promote_variation(node),
                _ => game.make_first(node),
            };
            result.map_err(|error| variation_error(&error))
        }
        EditOp::TruncateAfter => {
            let node = node_of(game, &path_param(params)?)?;
            game.truncate_after(node).map_err(|error| broken(&error))
        }
        EditOp::SetTags => write_given_tags(game, params.tags.as_ref()),
        EditOp::Rename => rename_chapter(game, &study_name, params.name.as_deref()),
        EditOp::SetOrientation => {
            let side = params.orientation.ok_or_else(|| {
                invalid(
                    "set_orientation needs orientation.",
                    "Give orientation: white or orientation: black.",
                )
            })?;
            set_tag(
                game.tags_mut(),
                "Orientation",
                orientation_of(side).as_str(),
            )
        }
        EditOp::Move | EditOp::DeleteChapter => Ok(()),
    }
}

/// The `path` an operation on the tree needs.
fn path_param(params: &ChapterEditParams) -> Result<Vec<String>, ToolError> {
    params.path.clone().ok_or_else(|| {
        invalid(
            "This operation needs path, the node it works on.",
            "A path is the moves from the start of the chapter; [] is the start position.",
        )
    })
}

/// The error of a node that is not a variation, which no file problem
/// causes: the model asked for the main line.
fn variation_error(error: &GameError) -> ToolError {
    match error {
        GameError::NotVariation(_) => invalid(
            "That node is the main line of its position, not a variation.",
            "promote_variation, make_first and delete_variation work on a variation; truncate_after cuts a main line.",
        ),
        GameError::IsRoot => invalid(
            "The start position of the chapter is not a variation.",
            "Give the path of a move.",
        ),
        other => broken(other),
    }
}

/// Renames the chapter: the `ChapterName` tag and the `Event` that carries
/// the study and the chapter (format document section 3.2).
fn rename_chapter(game: &mut Game, study_name: &str, name: Option<&str>) -> Result<(), ToolError> {
    let name = check_name(name.ok_or_else(|| {
        invalid(
            "rename needs name.",
            "Give the new name of the chapter, 1 to 120 characters.",
        )
    })?)?;
    game.tags_mut().event = format!("{study_name}: {name}");
    set_tag(game.tags_mut(), "ChapterName", &name)
}

/// Names the chapter tools never change: they come from the start position
/// of the chapter (format document section 3.2).
const DERIVED_TAGS: [&str; 3] = ["FEN", "SetUp", "Variant"];

/// Writes the PGN headers of `set_tags`.
fn write_given_tags(
    game: &mut Game,
    tags: Option<&BTreeMap<String, String>>,
) -> Result<(), ToolError> {
    let given = tags.ok_or_else(|| {
        invalid(
            "set_tags needs tags.",
            "Give tags as an object of header names and values.",
        )
    })?;
    if given.is_empty() {
        return Err(invalid(
            "set_tags was given no tag.",
            "Name at least one header, for example {\"Opening\": \"Sicilian\"}.",
        ));
    }
    if given.len() > MAX_TAGS_PER_CALL {
        return Err(ToolError::new(
            ErrorCode::LimitExceeded,
            format!(
                "{} tags given; one call takes {MAX_TAGS_PER_CALL}.",
                given.len()
            ),
        ));
    }
    for (name, value) in given {
        write_one_tag(game, name, value)?;
    }
    Ok(())
}

/// Writes one header, in its own field when it has one.
fn write_one_tag(game: &mut Game, name: &str, value: &str) -> Result<(), ToolError> {
    if DERIVED_TAGS.contains(&name) {
        return Err(invalid(
            format!("The tag `{name}` comes from the start position of the chapter."),
            "Make another chapter with the position you want (chapter_create from.fen).",
        ));
    }
    if value.chars().count() > MAX_TAG_VALUE_CHARS {
        return Err(ToolError::new(
            ErrorCode::LimitExceeded,
            format!(
                "The value of `{}` passes {MAX_TAG_VALUE_CHARS} characters.",
                clip_chars(name, MAX_ECHO_CHARS)
            ),
        ));
    }
    let value = normalize_text(value);
    // A standard header with no value goes back to Scid's `?`, not to an
    // empty tag.
    let unknown = || {
        if value.is_empty() {
            "?".to_owned()
        } else {
            value.clone()
        }
    };
    let tags = game.tags_mut();
    match name {
        "Event" => tags.event = unknown(),
        "Site" => tags.site = unknown(),
        "White" => tags.white = unknown(),
        "Black" => tags.black = unknown(),
        "Round" => tags.round = unknown(),
        "Result" => tags.result = GameResult::from_str_lenient(&value),
        "Date" | "EventDate" => {
            let date = read_date(name, &value)?;
            if name == "Date" {
                tags.date = date;
            } else {
                tags.event_date = date;
            }
        }
        "ECO" => tags.eco = read_eco(&value)?,
        _ if value.is_empty() => {
            tags.remove_extra(name);
        }
        _ => tags.set_extra(name, &value).map_err(|error| {
            invalid(
                format!(
                    "`{}` is not a PGN header name.",
                    clip_chars(name, MAX_ECHO_CHARS)
                ),
                format!("A name holds only letters, digits and _ ({error})."),
            )
        })?,
    }
    Ok(())
}

/// A `Date` or `EventDate` value.
fn read_date(name: &str, value: &str) -> Result<PartialDate, ToolError> {
    if value.is_empty() {
        return Ok(PartialDate::UNKNOWN);
    }
    if !PartialDate::is_valid_str(value) {
        return Err(invalid(
            format!("`{name}` is not a PGN date."),
            "A date is yyyy.mm.dd, with ?? for what is not known (2024.05.??).",
        ));
    }
    Ok(PartialDate::parse_lenient(value))
}

/// An `ECO` value.
fn read_eco(value: &str) -> Result<Option<Eco>, ToolError> {
    if value.is_empty() {
        return Ok(None);
    }
    value.parse::<Eco>().map(Some).map_err(|_| {
        invalid(
            "That is not an ECO code.",
            "An ECO code is a letter from A to E and two digits (B90), with an extended part (B90c3).",
        )
    })
}

// ---------------------------------------------------------------------------
// Off the async threads
// ---------------------------------------------------------------------------

/// Runs `work` on a blocking thread: these tools read and write the study
/// files, which must never happen on an async worker
/// (`.claude/rules/mcp.md`). A panic inside becomes `io`.
pub(super) async fn blocking<T, F>(work: F) -> Result<T, ToolError>
where
    T: Send + 'static,
    F: FnOnce() -> Result<T, ToolError> + Send + 'static,
{
    match tokio::task::spawn_blocking(work).await {
        Ok(result) => result,
        Err(error) => {
            tracing::warn!(%error, "a chapter tool crashed");
            Err(ToolError::new(ErrorCode::Io, "The tool could not be run."))
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::llm_tools::MAX_DESCRIPTION_CHARS;

    #[test]
    fn every_description_fits_the_catalog() {
        for description in [
            CREATE_DESCRIPTION,
            ADD_MOVES_DESCRIPTION,
            ANNOTATE_DESCRIPTION,
            EDIT_DESCRIPTION,
        ] {
            assert!(
                description.chars().count() <= MAX_DESCRIPTION_CHARS,
                "{} characters: {description}",
                description.chars().count()
            );
        }
    }

    #[test]
    fn text_loses_control_characters_and_runs_of_space() {
        assert_eq!(normalize_text("  a\n\tb \u{7} c  "), "a b c");
        assert_eq!(normalize_text(""), "");
        assert_eq!(normalize_text("\n\n"), "");
    }

    #[test]
    fn a_comment_keeps_the_commands_of_the_server_apart_from_its_text() {
        let parts = CommentParts::of("{} [%eval +0.35] Stockfish, depth 24. [%csl Gd4,Ye5]");
        assert_eq!(parts.text, "{} Stockfish, depth 24.");
        assert_eq!(parts.kept, vec!["[%eval +0.35]".to_owned()]);
        assert_eq!(parts.marks.len(), 2);
        assert_eq!(
            parts.render(),
            "[%eval +0.35] [%csl Gd4,Ye5] {} Stockfish, depth 24."
        );
    }

    #[test]
    fn a_mark_replaces_the_one_on_the_same_square_or_arrow() {
        let mut parts = CommentParts::of("[%csl Gd4] [%cal Ge2e4]");
        parts.add_mark(Mark {
            from: Square::D4,
            to: None,
            color: 'R',
        });
        parts.add_mark(Mark {
            from: Square::E4,
            to: Some(Square::E2),
            color: 'Y',
        });
        assert_eq!(parts.render(), "[%csl Rd4] [%cal Ye4e2]");
        assert_eq!(parts.mark_count(), 2);
    }

    #[test]
    fn a_block_that_is_not_closed_stays_in_the_text() {
        let parts = CommentParts::of("a [%eval b c");
        assert!(parts.kept.is_empty(), "{:?}", parts.kept);
        assert_eq!(parts.text, "a [%eval b c");
    }

    #[test]
    fn an_embedded_command_of_the_model_is_removed_and_reported() {
        let (text, warning) = clean_comment("White is better [%eval +1.20] here").expect("clean");
        assert_eq!(text, "White is better here");
        assert!(
            warning.expect("warning").contains("eval"),
            "no command named"
        );
        let (text, warning) = clean_comment("plain text").expect("clean");
        assert_eq!(text, "plain text");
        assert!(warning.is_none());
    }

    #[test]
    fn a_comment_over_the_ceiling_is_refused() {
        let long = "a".repeat(MAX_COMMENT_CHARS + 1);
        let error = clean_comment(&long).expect_err("limit");
        assert_eq!(error.code(), ErrorCode::LimitExceeded);
    }

    #[test]
    fn a_chapter_name_is_trimmed_and_bounded() {
        assert_eq!(check_name("  Main  line \n"), Ok("Main line".to_owned()));
        assert_eq!(
            check_name("").expect_err("empty").code(),
            ErrorCode::InvalidArguments
        );
        assert_eq!(
            check_name(&"x".repeat(MAX_NAME_CHARS + 1))
                .expect_err("long")
                .code(),
            ErrorCode::LimitExceeded
        );
    }

    #[test]
    fn the_insert_slot_counts_from_one_and_may_be_the_end() {
        assert_eq!(insert_slot(3, None), Ok(3));
        assert_eq!(insert_slot(3, Some(1)), Ok(0));
        assert_eq!(insert_slot(3, Some(4)), Ok(3));
        assert!(insert_slot(3, Some(0)).is_err());
        assert!(insert_slot(3, Some(5)).is_err());
    }

    #[test]
    fn a_move_number_and_the_marks_around_a_cited_move_are_dropped() {
        for (word, san) in [
            ("e4", "e4"),
            ("e4,", "e4"),
            ("(Nf3)", "Nf3"),
            ("14.Nf3", "Nf3"),
            ("17...Nxe4", "Nxe4"),
            ("Qxe4+", "Qxe4+"),
            ("e8=Q", "e8=Q"),
            ("O-O-O", "O-O-O"),
            ("Nbd7!?", "Nbd7"),
            ("\u{201c}exd5\u{201d}", "exd5"),
        ] {
            assert_eq!(cited_san(word).as_deref(), Some(san), "{word}");
        }
    }

    #[test]
    fn ordinary_prose_is_never_taken_for_a_move() {
        for word in [
            "Bad", "Nice", "No.", "e.p.", "1-0", "0-0", "the", "17", "a", "B", "d4-d5", "Black",
            "King", "best", "e9", "i4", "Ze4",
        ] {
            assert_eq!(cited_san(word), None, "{word}");
        }
    }

    #[test]
    fn a_cited_move_is_verified_against_the_line_and_its_neighbours() {
        // 1.e4 e5 2.Nf3 Nc6, annotating 1...e5.
        let mut game = Game::new();
        let mut position = Position::new();
        let mut node = game.root();
        let mut second = None;
        for (index, san) in ["e4", "e5", "Nf3", "Nc6"].iter().enumerate() {
            let mv = position
                .parse_san(san, SanMode::Strict)
                .expect("legal san")
                .mv;
            position.play(mv).expect("play");
            node = game.add_move(node, mv).expect("add");
            if index == 1 {
                second = Some(node);
            }
        }
        let at = second.expect("the node of 1...e5");
        // `Nf3` is the next move of the line, `exd5` belongs nowhere here.
        assert_eq!(
            unverified_moves(&game, at, "Better is 2.Nf3 than 2.exd5 or Qh9"),
            vec!["exd5".to_owned()],
            "only the move that matches nothing is reported"
        );
        // The moves already played in the line are verified too.
        assert!(unverified_moves(&game, at, "after 1.e4 e5 and 2.Nf3 Nc6").is_empty());
        // The same move is only reported once.
        assert_eq!(unverified_moves(&game, at, "exd5 exd5 exd5").len(), 1);
    }

    #[test]
    fn today_is_a_full_date() {
        let date = today();
        assert!(date.year().is_some() && date.month().is_some() && date.day().is_some());
    }
}
