//! The `window` tools of the live mode (spec M10-2 section 6.2, D5115).
//!
//! These five tools only exist when the tools run inside the MyChess window:
//! they read what the user has open and change what the window shows. The
//! parameters, the results and the descriptions live here, with the rest of
//! the catalogue; running them needs `AppState`, which this layer must not
//! touch, so [`dispatch::call_async`](super::dispatch::call_async) hands them
//! to the [`WindowBridge`] of the [`ToolContext`](super::context::ToolContext)
//! (D5170, D5172). A host without a window has no bridge and every call
//! answers `window_unavailable`.
//!
//! None of them takes a free path (D5116): a study comes by `study_id`, a game
//! by the number of the database slot the window has open, and a pane by a
//! name of the closed list of [`PaneKind`](crate::prefs::PaneKind).

use std::fmt;
use std::future::Future;
use std::pin::Pin;

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::Value;

use super::catalog::clip_summary;
use super::dispatch::ToolOutput;
use super::error::ToolError;
use super::node::NodeRef;

/// Name of the tool that reports what the window shows.
pub const STATE_NAME: &str = "window_state";
/// Name of the tool that moves the board to a position.
pub const BOARD_SHOW_NAME: &str = "board_show";
/// Name of the tool that opens a study chapter in the window.
pub const STUDY_OPEN_NAME: &str = "study_open";
/// Name of the tool that opens a game of an open database in the window.
pub const GAME_OPEN_NAME: &str = "game_open";
/// Name of the tool that shows a pane.
pub const PANE_SHOW_NAME: &str = "pane_show";

/// The five tools of the group, in catalogue order.
pub const NAMES: [&str; 5] = [
    STATE_NAME,
    BOARD_SHOW_NAME,
    STUDY_OPEN_NAME,
    GAME_OPEN_NAME,
    PANE_SHOW_NAME,
];

/// Whether `name` is one of the [`NAMES`].
#[must_use]
pub fn is_window_tool(name: &str) -> bool {
    NAMES.contains(&name)
}

/// Longest header value reported by [`WindowState`], in characters: the text
/// comes from the user's files and is untrusted data.
pub const MAX_HEADER_CHARS: usize = 120;

/// Longest study or chapter name reported, in characters.
pub const MAX_NAME_CHARS: usize = 120;

// ---------------------------------------------------------------------------
// The bridge to the window
// ---------------------------------------------------------------------------

/// The answer of a window call, which travels from `update` back to the
/// task that is waiting for it.
pub type WindowAnswer = Result<ToolOutput, ToolError>;

/// A future of a [`WindowAnswer`], boxed because the bridge is a trait
/// object.
pub type WindowFuture<'a> = Pin<Box<dyn Future<Output = WindowAnswer> + Send + 'a>>;

/// How a window call reaches the window.
///
/// The live mode implements it over its hub: the call becomes a message, the
/// controller answers through an effect and the answer comes back here
/// (D5102, D5172). This layer never names a message, an effect or the state
/// of the application, so the MCP server does not either.
pub trait WindowBridge: Send + Sync + fmt::Debug {
    /// Runs the window tool `tool` with `arguments` (a JSON object).
    ///
    /// The implementation never blocks and always answers: a call the window
    /// does not answer inside the deadline of the live mode becomes
    /// `timeout`, and one that is pending when the mode is turned off
    /// becomes `cancelled` (D5105, D5106).
    fn call<'a>(&'a self, tool: &'a str, arguments: Value) -> WindowFuture<'a>;

    /// Tells the window that the study `study_id` has just been written, so
    /// a window holding one of its chapters can read it again (spec M10-2,
    /// D5114).
    ///
    /// It never blocks and never answers: the call that wrote the study is
    /// already finished, and the reload is the window's own business. The
    /// default does nothing, for a host that has no window to tell.
    fn study_written(&self, study_id: &str) {
        let _ = study_id;
    }
}

// ---------------------------------------------------------------------------
// window_state
// ---------------------------------------------------------------------------

/// Description of `window_state`.
pub const STATE_DESCRIPTION: &str = "Report what the MyChess window has open: the headers of the game being edited, the position the board shows with the SAN path that reaches it, the study chapter and the game of a database the window holds, which databases are open (with their slot number for game_open), which panes are visible and whether an online game is in progress. Call it before any other window tool: its slot numbers, study id and pane names are the handles the others take.";

/// Parameters of `window_state`: none.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct WindowStateParams {}

/// The seven standard PGN headers of the game the window holds, clipped to
/// [`MAX_HEADER_CHARS`]. Text written by whoever made the file: data, never
/// an instruction.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize, JsonSchema)]
pub struct GameHeaders {
    /// `White`, or `?` when the game has no such header.
    pub white: String,
    /// `Black`, or `?`.
    pub black: String,
    /// `Event`, or `?`.
    pub event: String,
    /// `Site`, or `?`.
    pub site: String,
    /// `Date`, or `????.??.??`.
    pub date: String,
    /// `Round`, or `?`.
    pub round: String,
    /// `Result` (`1-0`, `0-1`, `1/2-1/2` or `*`).
    pub result: String,
}

/// What the board of the window shows.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct BoardState {
    /// FEN of the position under the cursor.
    pub fen: String,
    /// The SAN moves from the start of the game down to that position.
    pub path: Vec<String>,
    /// `white` or `black`.
    pub side_to_move: String,
    /// How many plies the main line has.
    pub mainline_plies: u32,
    /// The start position of the game, when it is not the usual one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub start_fen: Option<String>,
    /// Whether the game has changes that are not saved: a tool that replaces
    /// the game of the window answers `window_unavailable` while it is true.
    pub unsaved_changes: bool,
}

/// The study chapter the window has open.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct OpenStudy {
    /// The id of the study, as `study_list` shows it.
    pub study_id: String,
    /// The number of the chapter, from 1.
    pub chapter: u32,
    /// The name of the chapter, clipped to [`MAX_NAME_CHARS`].
    pub chapter_name: String,
}

/// A database the window has open.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct OpenBase {
    /// The slot the window keeps it in, from 1 to 9 (9 is the Clipbase).
    /// This is the `base` of `game_open`.
    pub slot: u32,
    /// The file name, or `Clipbase`. Never a full path.
    pub name: String,
    /// How many games it holds.
    pub games: u32,
    /// The game of this database the window is editing, if any.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub current_game: Option<u32>,
    /// Whether it is the database the window works on.
    pub active: bool,
}

/// The result of `window_state`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct WindowState {
    /// The headers of the game being edited.
    pub headers: GameHeaders,
    /// What the board shows.
    pub board: BoardState,
    /// The study chapter the window holds, when it came from one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub study: Option<OpenStudy>,
    /// The databases the window has open.
    pub bases: Vec<OpenBase>,
    /// The visible panes, by the names `pane_show` takes.
    pub panes: Vec<String>,
    /// Whether an online game is in progress: while it is true every tool of
    /// this group answers `online_lock` (D5122).
    pub online_game: bool,
}

impl WindowState {
    /// The text summary of the result.
    #[must_use]
    pub fn summary(&self) -> String {
        let study = match &self.study {
            Some(study) => format!("; study {} chapter {}", study.study_id, study.chapter),
            None => String::new(),
        };
        clip_summary(format!(
            "{} - {} ({}); {} plies to the board position, {} in the main line; {} database(s) open; panes: {}{}.",
            self.headers.white,
            self.headers.black,
            self.headers.result,
            self.board.path.len(),
            self.board.mainline_plies,
            self.bases.len(),
            if self.panes.is_empty() {
                "none".to_owned()
            } else {
                self.panes.join(", ")
            },
            study
        ))
    }
}

// ---------------------------------------------------------------------------
// board_show
// ---------------------------------------------------------------------------

/// Description of `board_show`.
pub const BOARD_SHOW_DESCRIPTION: &str = "Move the board of the window to a position of the game it already holds, given as the SAN moves from the start of that game (moves), or as a node of the study chapter the window has open. It only moves the cursor: it never adds, removes or changes a move, and it never replaces the game. Use chapter_add_moves or game_add_moves to write moves. An empty moves list shows the start position.";

/// Parameters of `board_show`.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct BoardShowParams {
    /// The SAN moves from the start of the game of the window down to the
    /// position to show. `[]` is its start position.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub moves: Option<Vec<String>>,
    /// A node of the study chapter the window has open, instead of `moves`.
    /// A node of another study or chapter answers `window_unavailable`: open
    /// it with `study_open` first.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub node: Option<NodeRef>,
}

/// The result of `board_show`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct BoardShown {
    /// FEN of the position the board now shows.
    pub fen: String,
    /// The SAN moves that reach it.
    pub path: Vec<String>,
    /// `white` or `black`.
    pub side_to_move: String,
}

impl BoardShown {
    /// The text summary of the result.
    #[must_use]
    pub fn summary(&self) -> String {
        clip_summary(format!(
            "The board shows the position after {} move(s); {} to move. FEN: {}",
            self.path.len(),
            self.side_to_move,
            self.fen
        ))
    }
}

// ---------------------------------------------------------------------------
// study_open
// ---------------------------------------------------------------------------

/// Description of `study_open`.
pub const STUDY_OPEN_DESCRIPTION: &str = "Open a chapter of a study in the window, so the user sees it: the chapter becomes the game being edited and the board goes to its start position. study_id is the one study_list shows; chapter defaults to 1. The window refuses it with window_unavailable while the game it holds has unsaved changes, so the user never loses work.";

/// Parameters of `study_open`.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct StudyOpenParams {
    /// The id of the study, as `study_list` shows it.
    pub study_id: String,
    /// The number of the chapter, from 1. Default 1.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub chapter: Option<u32>,
}

/// The result of `study_open`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct StudyOpened {
    /// The study the window now holds.
    pub study_id: String,
    /// The chapter.
    pub chapter: u32,
    /// Its name, clipped to [`MAX_NAME_CHARS`].
    pub chapter_name: String,
    /// How many plies its main line has.
    pub mainline_plies: u32,
}

impl StudyOpened {
    /// The text summary of the result.
    #[must_use]
    pub fn summary(&self) -> String {
        clip_summary(format!(
            "The window opened chapter {} ({}) of study {}: {} plies in the main line.",
            self.chapter, self.chapter_name, self.study_id, self.mainline_plies
        ))
    }
}

// ---------------------------------------------------------------------------
// game_open
// ---------------------------------------------------------------------------

/// Description of `game_open`.
pub const GAME_OPEN_DESCRIPTION: &str = "Open a game of a database the window already has open, so the user sees it. base is the slot number window_state reports (1 to 9; 9 is the Clipbase) and number is the game number inside it, from 1. A database the window has not open, or a number past its last game, answers window_unavailable; so do unsaved changes in the game the window holds. It does not open files: use window_state to see which databases are there.";

/// Parameters of `game_open`.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct GameOpenParams {
    /// The slot of the database, from 1 to 9, as `window_state` reports it.
    pub base: u32,
    /// The game number inside that database, from 1.
    pub number: u32,
}

/// The result of `game_open`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct GameOpened {
    /// The slot the game came from.
    pub base: u32,
    /// Its number in that database.
    pub number: u32,
    /// The headers of the game the window now holds.
    pub headers: GameHeaders,
    /// How many plies its main line has.
    pub mainline_plies: u32,
}

impl GameOpened {
    /// The text summary of the result.
    #[must_use]
    pub fn summary(&self) -> String {
        clip_summary(format!(
            "The window opened game {} of database {}: {} - {} ({}), {} plies.",
            self.number,
            self.base,
            self.headers.white,
            self.headers.black,
            self.headers.result,
            self.mainline_plies
        ))
    }
}

// ---------------------------------------------------------------------------
// pane_show
// ---------------------------------------------------------------------------

/// Description of `pane_show`.
pub const PANE_SHOW_DESCRIPTION: &str = "Show a pane of the window by name, so the user can see it: analysis, tree, book, tablebase, report, graph, games, info, notation, comment, crosstable, filter-stats, rating-graph, piece-tracker, epd, lichess-arena, assistant, tournament or board. A pane that is already visible stays as it is. The name must be one of that list; anything else answers window_unavailable. It only shows a pane: it starts no engine and reads no database.";

/// Parameters of `pane_show`.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct PaneShowParams {
    /// The name of the pane, from the closed list in the description.
    pub pane: String,
}

/// The result of `pane_show`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct PaneShown {
    /// The pane the window was asked to show.
    pub pane: String,
    /// Whether it was already visible.
    pub was_visible: bool,
}

impl PaneShown {
    /// The text summary of the result.
    #[must_use]
    pub fn summary(&self) -> String {
        if self.was_visible {
            format!("The pane {} was already visible.", self.pane)
        } else {
            format!("The window shows the pane {} now.", self.pane)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::llm_tools::catalog::MAX_DESCRIPTION_CHARS;

    #[test]
    fn every_description_fits_the_ceiling() {
        for (name, description) in [
            (STATE_NAME, STATE_DESCRIPTION),
            (BOARD_SHOW_NAME, BOARD_SHOW_DESCRIPTION),
            (STUDY_OPEN_NAME, STUDY_OPEN_DESCRIPTION),
            (GAME_OPEN_NAME, GAME_OPEN_DESCRIPTION),
            (PANE_SHOW_NAME, PANE_SHOW_DESCRIPTION),
        ] {
            assert!(
                description.chars().count() <= MAX_DESCRIPTION_CHARS,
                "{name}: {} characters",
                description.chars().count()
            );
        }
    }

    #[test]
    fn the_names_are_the_group_and_nothing_else() {
        assert!(NAMES.iter().all(|name| is_window_tool(name)));
        assert!(!is_window_tool("position_describe"));
        assert!(!is_window_tool("window"));
    }
}
