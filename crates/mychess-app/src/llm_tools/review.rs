//! `game_review` (spec M10-1 section 6.9, D4724): the engine goes through a
//! game, every move gets a class and each side an accuracy.
//!
//! The evaluation loop is this module's own (one MultiPV 2 search per
//! position) because the loop of the app, `AnnotationRun`, is `pub(crate)`
//! and tied to `AppState`. Everything after the searches is the core of the
//! game report of M4-10: [`inputs_from_game_with_book`], [`build_report`],
//! [`key_moments`] and [`write_plan`], with `ReportThresholds::default()`.
//!
//! The work takes minutes, so the tool answers a `job_id` at once and the
//! client collects the outcome with `job_status` (D4725). Writing is only
//! possible into a chapter of a study: to review a game of a database the
//! model first copies it with `chapter_create` (`from.base`).

use std::collections::HashSet;
use std::fmt::Write as _;
use std::time::Duration;

use mychess_core::{Color, Game, Move, NodeId, Position};
use mychess_engine::{
    Score as EngineScore, SearchInfo, SearchLimits, SearchPosition, SearchRequest,
};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use tokio::time::Instant;

use super::catalog::clip_summary;
use super::chapter;
use super::context::ToolContext;
use super::engine::{self, DEADLINE_MARGIN, Score};
use super::error::{ErrorCode, ToolError};
use super::jobs::JobHandle;
use super::pool::SearchJob;
use super::position::Side;
use crate::annotate::{Action, PositionEval, apply_actions};
use crate::report::{
    GameReport, MoveClass, MoveReport, ReportThresholds, SideFilter, build_report,
    inputs_from_game_with_book, key_moments, write_plan,
};
use crate::study::Study;

/// Name of `game_review`.
pub const NAME: &str = "game_review";

/// Description of `game_review` (at most 600 characters).
pub const DESCRIPTION: &str = "Review a whole game with an engine: every move of the main line gets a class (best, inaccuracy, mistake, blunder...) and each side an accuracy from 0 to 100. The game is a chapter of a study, a game of a database, or a PGN. Answers a job_id at once; collect the result with job_status, and stop it with job_cancel. Takes about a second per position, so a long game takes minutes. write stores the evaluations, the NAGs and the engine lines in the chapter, which only works for a study chapter.";

/// Seconds per position when the call gives neither time nor depth.
pub const DEFAULT_SECONDS_PER_MOVE: f64 = 1.0;
/// Longest search per position, in seconds (spec 6.9).
pub const MAX_SECONDS_PER_MOVE: f64 = 10.0;
/// Shortest search per position, in seconds.
const MIN_SECONDS_PER_MOVE: f64 = 0.001;
/// Shallowest `depth` a review may ask for.
pub const MIN_DEPTH: u32 = 8;
/// Deepest `depth` a review may ask for.
pub const MAX_DEPTH: u32 = 30;
/// Most positions one review evaluates.
pub const MAX_POSITIONS: u32 = 400;
/// Lines of every search: the second one tells an only move from a free
/// choice (D4724).
const MULTIPV: u8 = 2;
/// Seconds a position of a search by depth is estimated to take.
const DEPTH_SECONDS_GUESS: f64 = 1.0;
/// Which game to review (spec 6.9): a chapter of a study, a game of a
/// database or a PGN, one of the three.
#[derive(Debug, Clone, Default, PartialEq, Eq, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct GameRef {
    /// The id of the study (`study_list`). Goes together with `chapter`, and
    /// is the only form `write` accepts.
    #[serde(default)]
    pub study_id: Option<String>,
    /// The number of the chapter in `study_id`, from 1.
    #[serde(default)]
    pub chapter: Option<u32>,
    /// The `base_id` of a database (`db_list`). Goes together with `number`.
    #[serde(default)]
    pub base: Option<String>,
    /// The number of the game in `base`, from 1.
    #[serde(default)]
    pub number: Option<u32>,
    /// One PGN game (at most 256 KiB). Only the first game of the text is
    /// read.
    #[serde(default)]
    pub pgn: Option<String>,
}

/// What `write` stores in the chapter (D4724).
#[derive(Debug, Clone, Default, PartialEq, Eq, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ReviewWriteParams {
    /// Write the NAG of the class of every fault (default true).
    #[serde(default)]
    pub nags: Option<bool>,
    /// Write the evaluation after every move as `[%eval ...]` (default
    /// true).
    #[serde(default)]
    pub evals: Option<bool>,
    /// Write the engine's line as a variation on every fault (default true).
    #[serde(default)]
    pub variations: Option<bool>,
    /// The revision the study had when it was read; the write is refused
    /// with `revision_conflict` when the file changed meanwhile.
    #[serde(default)]
    pub expected_revision: Option<String>,
}

/// Whose moves the key moments are about.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum ReviewSide {
    /// White's moves.
    White,
    /// Black's moves.
    Black,
    /// Both sides.
    #[default]
    Both,
}

impl ReviewSide {
    fn filter(self) -> SideFilter {
        match self {
            ReviewSide::White => SideFilter::White,
            ReviewSide::Black => SideFilter::Black,
            ReviewSide::Both => SideFilter::Both,
        }
    }
}

/// Arguments of `game_review`.
#[derive(Debug, Clone, Default, PartialEq, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct GameReviewParams {
    /// The game to review.
    pub game: GameRef,
    /// Engine name, as `engine_list` shows it. Default: the default engine.
    #[serde(default)]
    pub engine: Option<String>,
    /// Search time per position in seconds, 0.001 to 10 (default 1).
    #[serde(default)]
    pub seconds_per_move: Option<f64>,
    /// Search depth per position in plies, 8 to 30, instead of a time.
    #[serde(default)]
    pub depth: Option<u32>,
    /// Whose moves `key_moments` lists (default both). Both sides always get
    /// an accuracy.
    #[serde(default)]
    pub side: Option<ReviewSide>,
    /// First ply to review, from 1 (default 1).
    #[serde(default)]
    pub from_ply: Option<u32>,
    /// Last ply to review (default the last move of the main line).
    #[serde(default)]
    pub to_ply: Option<u32>,
    /// Count the moves of a known opening line as `book`, which keeps them
    /// out of the accuracy (default true; needs the ECO book).
    #[serde(default)]
    pub use_book: Option<bool>,
    /// Write the result into the chapter. Only for a game named by
    /// `study_id` and `chapter`.
    #[serde(default)]
    pub write: Option<ReviewWriteParams>,
}

/// What `game_review` answers: the job is running, the result comes from
/// `job_status`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct ReviewStarted {
    /// The id to give to `job_status` and `job_cancel`.
    pub job_id: String,
    /// How many positions the engine will search.
    pub positions: u32,
    /// Roughly how long that takes, in seconds.
    pub estimated_seconds: u32,
}

impl ReviewStarted {
    /// A short text for clients that ignore `structuredContent`.
    #[must_use]
    pub fn summary(&self) -> String {
        clip_summary(format!(
            "Review started as job {}: {} positions, about {} s. Call job_status with job_id `{}` and wait_seconds to collect it.",
            self.job_id, self.positions, self.estimated_seconds, self.job_id
        ))
    }
}

/// The class of a move (D1424), as the tool names it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum ReviewClass {
    /// A sound sacrifice that keeps the position good.
    Brilliant,
    /// The best move where the second best loses a lot.
    Great,
    /// The engine's move.
    Best,
    /// A small loss.
    Excellent,
    /// A modest loss.
    Good,
    /// A move inside a known opening line.
    Book,
    /// A loss between the good and the mistake limits.
    Inaccuracy,
    /// A clear loss.
    Mistake,
    /// A chance the opponent gave and this move wasted.
    Miss,
    /// A decisive loss.
    Blunder,
}

impl From<MoveClass> for ReviewClass {
    fn from(class: MoveClass) -> ReviewClass {
        match class {
            MoveClass::Brilliant => ReviewClass::Brilliant,
            MoveClass::Great => ReviewClass::Great,
            MoveClass::Best => ReviewClass::Best,
            MoveClass::Excellent => ReviewClass::Excellent,
            MoveClass::Good => ReviewClass::Good,
            MoveClass::Book => ReviewClass::Book,
            MoveClass::Inaccuracy => ReviewClass::Inaccuracy,
            MoveClass::Mistake => ReviewClass::Mistake,
            MoveClass::Miss => ReviewClass::Miss,
            MoveClass::Blunder => ReviewClass::Blunder,
        }
    }
}

/// How many moves of each class one side played.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct ClassCounts {
    /// Sound sacrifices.
    pub brilliant: u32,
    /// Only moves.
    pub great: u32,
    /// The engine's move.
    pub best: u32,
    /// Small losses.
    pub excellent: u32,
    /// Modest losses.
    pub good: u32,
    /// Moves of a known opening line.
    pub book: u32,
    /// Inaccuracies.
    pub inaccuracy: u32,
    /// Mistakes.
    pub mistake: u32,
    /// Wasted chances.
    pub miss: u32,
    /// Blunders.
    pub blunder: u32,
}

impl ClassCounts {
    fn of(report: &GameReport, color: Color) -> ClassCounts {
        let side = report.side(color);
        ClassCounts {
            brilliant: side.count(MoveClass::Brilliant),
            great: side.count(MoveClass::Great),
            best: side.count(MoveClass::Best),
            excellent: side.count(MoveClass::Excellent),
            good: side.count(MoveClass::Good),
            book: side.count(MoveClass::Book),
            inaccuracy: side.count(MoveClass::Inaccuracy),
            mistake: side.count(MoveClass::Mistake),
            miss: side.count(MoveClass::Miss),
            blunder: side.count(MoveClass::Blunder),
        }
    }
}

/// A number per side.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct SideAccuracy {
    /// White's accuracy, 0 to 100; absent when every move of White was a
    /// book move.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub white: Option<f32>,
    /// Black's accuracy, 0 to 100.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub black: Option<f32>,
}

/// The verdict on one move.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct ReviewMove {
    /// The ply, from 1 for White's first move of the game.
    pub ply: u32,
    /// The move in SAN.
    pub san: String,
    /// Who played it.
    pub side: Side,
    /// Its class.
    pub class: ReviewClass,
    /// The evaluation of the position before the move.
    pub eval_before: Score,
    /// The evaluation of the position after it.
    pub eval_after: Score,
    /// What the move cost, in percentage points of win probability.
    pub win_loss: f32,
    /// The engine's move in that position, when it differs from the one
    /// played.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub best_san: Option<String>,
    /// The engine's line from that position, in SAN.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub best_pv: Option<Vec<String>>,
}

/// Which engine answered, and how it was asked.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct ReviewEngine {
    /// The name the engine announced.
    pub name: String,
    /// The time per position, when the search was by time.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub seconds_per_move: Option<f64>,
    /// The depth per position, when the search was by depth.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub depth: Option<u32>,
}

/// What `write` stored in the chapter.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct ReviewWritten {
    /// The revision of the study after the write.
    pub revision: String,
    /// NAGs added.
    pub nags: u32,
    /// Evaluations written.
    pub evals: u32,
    /// Variations created.
    pub variations: u32,
}

/// The result of a review, which `job_status` returns when the job is done.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct GameReviewResult {
    /// The accuracy of each side, 0 to 100.
    pub accuracy: SideAccuracy,
    /// How many moves of each class each side played.
    pub counts: SideCounts,
    /// One entry per move reviewed, in game order.
    pub moves: Vec<ReviewMove>,
    /// The plies worth looking at again (`side` chooses whose).
    pub key_moments: Vec<u32>,
    /// The engine and its settings.
    pub engine: ReviewEngine,
    /// What `write` stored, when it was asked for.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub written: Option<ReviewWritten>,
}

/// The class counts of both sides.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct SideCounts {
    /// White's.
    pub white: ClassCounts,
    /// Black's.
    pub black: ClassCounts,
}

impl GameReviewResult {
    /// A short text for clients that ignore `structuredContent`.
    #[must_use]
    pub fn summary(&self) -> String {
        let percent = |value: Option<f32>| match value {
            Some(v) => format!("{v:.1}"),
            None => "-".to_owned(),
        };
        let mut out = format!(
            "Review of {} moves by {}. Accuracy: White {}, Black {}.",
            self.moves.len(),
            self.engine.name,
            percent(self.accuracy.white),
            percent(self.accuracy.black),
        );
        let _ = write!(
            out,
            " Blunders: {} / {}; mistakes: {} / {}; inaccuracies: {} / {} (White / Black).",
            self.counts.white.blunder,
            self.counts.black.blunder,
            self.counts.white.mistake,
            self.counts.black.mistake,
            self.counts.white.inaccuracy,
            self.counts.black.inaccuracy,
        );
        if !self.key_moments.is_empty() {
            let plies: Vec<String> = self.key_moments.iter().map(ToString::to_string).collect();
            let _ = write!(out, " Key plies: {}.", plies.join(", "));
        }
        if let Some(written) = &self.written {
            let _ = write!(
                out,
                " Written into the chapter: {} evaluations, {} NAGs, {} variations (revision {}).",
                written.evals, written.nags, written.variations, written.revision
            );
        }
        clip_summary(out)
    }
}

fn invalid(message: impl Into<String>, hint: impl Into<String>) -> ToolError {
    ToolError::new(ErrorCode::InvalidArguments, message).with_hint(hint.into())
}

/// Where the game comes from, once the reference is checked.
#[derive(Debug, Clone, PartialEq, Eq)]
enum Source {
    /// A chapter of a study: the only one `write` accepts.
    Chapter { study_id: String, chapter: u32 },
    /// A game of a database.
    Base { base: String, number: u32 },
    /// A PGN text.
    Pgn(String),
}

impl Source {
    fn of(game: &GameRef) -> Result<Source, ToolError> {
        let study = game.study_id.is_some() || game.chapter.is_some();
        let base = game.base.is_some() || game.number.is_some();
        let pgn = game.pgn.is_some();
        if usize::from(study) + usize::from(base) + usize::from(pgn) != 1 {
            return Err(invalid(
                "`game` names one game: a study chapter, a game of a database, or a PGN.",
                "Give study_id with chapter, or base with number, or pgn.",
            ));
        }
        if study {
            let (Some(id), Some(chapter)) = (game.study_id.as_deref(), game.chapter) else {
                return Err(invalid(
                    "A chapter of a study needs both study_id and chapter.",
                    "study_get lists the chapters of a study.",
                ));
            };
            return Ok(Source::Chapter {
                study_id: id.to_owned(),
                chapter,
            });
        }
        if base {
            let (Some(id), Some(number)) = (game.base.as_deref(), game.number) else {
                return Err(invalid(
                    "A game of a database needs both base and number.",
                    "db_search_header finds the number of a game.",
                ));
            };
            return Ok(Source::Base {
                base: id.to_owned(),
                number,
            });
        }
        Ok(Source::Pgn(game.pgn.clone().unwrap_or_default()))
    }
}

/// The validated numbers and targets of one call, all checked before an
/// engine starts (D5002).
struct Plan {
    source: Source,
    engine: String,
    seconds_per_move: Option<f64>,
    depth: Option<u32>,
    side: ReviewSide,
    from_ply: u32,
    to_ply: Option<u32>,
    use_book: bool,
    write: Option<ReviewWriteParams>,
}

fn plan_of(ctx: &ToolContext, params: &GameReviewParams) -> Result<Plan, ToolError> {
    let source = Source::of(&params.game)?;
    if params.write.is_some() {
        if ctx.read_only() {
            return Err(ToolError::new(
                ErrorCode::ReadOnly,
                "This server is read-only, so a review cannot be written into a study.",
            )
            .with_hint("Drop write to only read the review."));
        }
        if !matches!(source, Source::Chapter { .. }) {
            return Err(invalid(
                "`write` stores the review in a study chapter, so `game` has to name one.",
                "Copy the game with chapter_create (from.base or from.pgn) and review the chapter.",
            ));
        }
    }
    if let Some(seconds) = params.seconds_per_move
        && (!seconds.is_finite() || seconds < MIN_SECONDS_PER_MOVE)
    {
        return Err(invalid(
            format!("`seconds_per_move` must be at least {MIN_SECONDS_PER_MOVE}."),
            "Leave it out for one second per position.",
        ));
    }
    if let Some(seconds) = params.seconds_per_move
        && seconds > MAX_SECONDS_PER_MOVE
    {
        return Err(ToolError::new(
            ErrorCode::LimitExceeded,
            format!(
                "`seconds_per_move` {seconds} is above the limit of {MAX_SECONDS_PER_MOVE} s per position"
            ),
        )
        .with_hint("A review searches every position: ask for less time, or give depth."));
    }
    if let Some(depth) = params.depth
        && !(MIN_DEPTH..=MAX_DEPTH).contains(&depth)
    {
        return Err(ToolError::new(
            ErrorCode::LimitExceeded,
            format!("`depth` {depth} is outside {MIN_DEPTH} to {MAX_DEPTH}"),
        )
        .with_hint("Give a depth in that range, or seconds_per_move instead."));
    }
    if params.seconds_per_move.is_some() && params.depth.is_some() {
        return Err(invalid(
            "`seconds_per_move` and `depth` are two ways of asking: give one.",
            "Time per position is the usual one.",
        ));
    }
    let from_ply = params.from_ply.unwrap_or(1).max(1);
    if let Some(to) = params.to_ply
        && to < from_ply
    {
        return Err(invalid(
            format!("`to_ply` {to} is before `from_ply` {from_ply}."),
            "Plies count from 1, White's first move.",
        ));
    }
    // The engine is picked here so an unknown name is an error of the call,
    // not of a job that already started.
    let engine = ctx.pick(params.engine.as_deref())?;
    if !engine.available() {
        return Err(ToolError::new(
            ErrorCode::EngineUnavailable,
            format!(
                "The program of the engine `{}` was not found.",
                engine.name()
            ),
        )
        .with_hint(format!("Use another engine: {}.", ctx.names().join(", "))));
    }
    let seconds_per_move = match (params.seconds_per_move, params.depth) {
        (Some(seconds), _) => Some(seconds),
        (None, Some(_)) => None,
        (None, None) => Some(DEFAULT_SECONDS_PER_MOVE),
    };
    Ok(Plan {
        source,
        engine: engine.name().to_owned(),
        seconds_per_move,
        depth: params.depth,
        side: params.side.unwrap_or_default(),
        from_ply,
        to_ply: params.to_ply,
        use_book: params.use_book.unwrap_or(true),
        write: params.write.clone(),
    })
}

/// The game of a review and the positions of its main line.
struct Loaded {
    game: Game,
    /// `positions[i]` is the position after `i` moves of the main line.
    positions: Vec<Position>,
    /// The moves of the main line.
    moves: Vec<Move>,
}

fn load_game(
    ctx: &ToolContext,
    source: &Source,
    warnings: &mut Vec<String>,
) -> Result<Loaded, ToolError> {
    let game = match source {
        Source::Chapter { study_id, chapter } => {
            let store = chapter::studies_of(ctx)?;
            let study = chapter::load_study(&store, study_id)?;
            let index = chapter::chapter_index(&study, *chapter)?;
            study.chapters[index].clone()
        }
        Source::Base { base, number } => chapter::game_of_base(ctx.bases(), base, *number)?,
        Source::Pgn(text) => chapter::game_of_pgn(text, warnings)?,
    };
    mainline_of(game)
}

fn mainline_of(game: Game) -> Result<Loaded, ToolError> {
    let mut positions = vec![game.start_position().clone()];
    let mut moves = Vec::new();
    for node in game.mainline() {
        let mv = game.mv(node).map_err(|error| chapter::broken(&error))?;
        let position = game
            .position_at(node)
            .map_err(|error| chapter::broken(&error))?
            .clone();
        positions.push(position);
        moves.push(mv);
    }
    Ok(Loaded {
        game,
        positions,
        moves,
    })
}

/// Which positions of the main line the review searches.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Range {
    /// The index of the first position to evaluate (`from_ply - 1`).
    first: usize,
    /// The index of the last one (`to_ply`).
    last: usize,
}

impl Range {
    /// How many positions it holds.
    fn len(self) -> usize {
        self.last - self.first + 1
    }
}

fn range_of(plies: usize, plan: &Plan) -> Result<Range, ToolError> {
    if plies == 0 {
        return Err(invalid(
            "That game has no move to review.",
            "Give a game with moves, or add them with chapter_add_moves.",
        ));
    }
    let from = usize::try_from(plan.from_ply).unwrap_or(usize::MAX);
    if from > plies {
        return Err(invalid(
            format!("`from_ply` {from} is past the last move, ply {plies}."),
            format!("The main line of that game has {plies} plies."),
        ));
    }
    let to = plan
        .to_ply
        .and_then(|to| usize::try_from(to).ok())
        .unwrap_or(plies)
        .min(plies);
    let range = Range {
        first: from - 1,
        last: to,
    };
    let count = u32::try_from(range.len()).unwrap_or(u32::MAX);
    if count > MAX_POSITIONS {
        return Err(ToolError::new(
            ErrorCode::LimitExceeded,
            format!(
                "That review would search {count} positions, over the limit of {MAX_POSITIONS}"
            ),
        )
        .with_hint("Use from_ply and to_ply to review part of the game."));
    }
    Ok(range)
}

/// Roughly how long a review of `positions` positions takes.
fn estimate(positions: usize, plan: &Plan) -> u32 {
    #[allow(clippy::cast_precision_loss)] // at most MAX_POSITIONS
    let count = positions as f64;
    let each = plan.seconds_per_move.unwrap_or(DEPTH_SECONDS_GUESS);
    #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
    let seconds = (count * each).ceil().clamp(1.0, f64::from(u32::MAX)) as u32;
    seconds
}

/// `game_review`: checks everything, then starts the job (D4725).
///
/// # Errors
///
/// `invalid_arguments` or `limit_exceeded` for the arguments, `read_only`
/// for a `write` this host refuses, `unknown_study`, `unknown_chapter`,
/// `unknown_base` or `corrupt_file` for a game that cannot be read, and
/// `engine_unavailable` for an engine that is not there. Whatever happens
/// during the review itself is reported by `job_status`.
pub async fn review(
    ctx: &ToolContext,
    params: &GameReviewParams,
) -> Result<ReviewStarted, ToolError> {
    let plan = plan_of(ctx, params)?;
    let loaded = {
        let (ctx, source) = (ctx.clone(), plan.source.clone());
        chapter::blocking(move || {
            let mut warnings = Vec::new();
            load_game(&ctx, &source, &mut warnings)
        })
        .await?
    };
    let range = range_of(loaded.moves.len(), &plan)?;
    let positions = u32::try_from(range.len()).unwrap_or(u32::MAX);
    let estimated_seconds = estimate(range.len(), &plan);
    let ctx = ctx.clone();
    let job_id = ctx.clone().jobs().start(NAME, positions, move |handle| {
        run(ctx, plan, loaded, range, handle)
    });
    Ok(ReviewStarted {
        job_id,
        positions,
        estimated_seconds,
    })
}

/// The job itself: the searches, the report and the write.
async fn run(
    ctx: ToolContext,
    plan: Plan,
    loaded: Loaded,
    range: Range,
    handle: JobHandle,
) -> Result<Value, ToolError> {
    let evals = search_all(&ctx, &plan, &loaded, range, &handle).await?;
    let result = {
        let (ctx, loaded) = (ctx.clone(), loaded);
        chapter::blocking(move || report_of(&ctx, &plan, &loaded, range, &evals)).await?
    };
    serde_json::to_value(&result)
        .map_err(|_| ToolError::new(ErrorCode::Io, "the review cannot be serialized"))
}

/// One search per position of the range; a position without a legal move is
/// not searched (D1586).
async fn search_all(
    ctx: &ToolContext,
    plan: &Plan,
    loaded: &Loaded,
    range: Range,
    handle: &JobHandle,
) -> Result<Vec<PositionEval>, ToolError> {
    let allowed = ctx.pick(Some(&plan.engine))?;
    let config = allowed.effective_config(ctx.limits());
    // The evaluations are indexed from the start of the game, as the report
    // core expects; the ones before the range are never read (`report_of`
    // drops the moves they would describe).
    let mut evals: Vec<PositionEval> = (0..range.first)
        .map(|index| placeholder(&loaded.positions, index))
        .collect();
    for index in range.first..=range.last {
        if handle.is_cancelled() {
            return Err(cancelled());
        }
        let Some(position) = loaded.positions.get(index) else {
            break;
        };
        if position.legal_moves().is_empty() {
            evals.push(PositionEval::no_moves(position));
            handle.report(progress(range, index));
            continue;
        }
        let started = Instant::now();
        let cap = plan
            .seconds_per_move
            .unwrap_or(f64::from(ctx.limits().max_seconds));
        let request = SearchRequest {
            position: SearchPosition {
                start: loaded.positions[0].clone(),
                moves: loaded.moves[..index].to_vec(),
            },
            limits: SearchLimits {
                depth: plan.depth,
                movetime: plan.seconds_per_move.map(Duration::from_secs_f64),
                ..SearchLimits::default()
            },
            search_moves: Vec::new(),
            ponder: false,
            tag: 0,
        };
        let job = SearchJob {
            request,
            multipv: MULTIPV,
            expected_lines: position.legal_moves().len().min(usize::from(MULTIPV)),
            deadline: started + Duration::from_secs_f64(cap) + DEADLINE_MARGIN,
        };
        let raw = ctx.pool().search(&plan.engine, &config, job).await?;
        evals.push(eval_of(&raw, position)?);
        handle.report(progress(range, index));
    }
    Ok(evals)
}

fn progress(range: Range, index: usize) -> u32 {
    u32::try_from(index - range.first + 1).unwrap_or(u32::MAX)
}

fn cancelled() -> ToolError {
    ToolError::new(ErrorCode::Cancelled, "The review was cancelled.")
}

/// The evaluation of a position the review does not search: it stands in for
/// the index so the report core keeps its alignment, and the moves it
/// describes are dropped from the answer.
fn placeholder(positions: &[Position], index: usize) -> PositionEval {
    match positions.get(index) {
        Some(position) if position.legal_moves().is_empty() => PositionEval::no_moves(position),
        _ => PositionEval {
            score: 0.0,
            mate: None,
            pv: Vec::new(),
            depth: 0,
            second: None,
        },
    }
}

/// The evaluation the engine gave: the best line, and the score of the
/// second one when it answered with two (D4724).
fn eval_of(raw: &super::pool::RawSearch, position: &Position) -> Result<PositionEval, ToolError> {
    let mut lines: Vec<&SearchInfo> = raw.infos.iter().collect();
    lines.sort_by_key(|info| info.multipv);
    let first = lines.first().and_then(|info| {
        let (score, _) = info.score?;
        Some((score, info.pv.clone(), info.depth.unwrap_or(0)))
    });
    let Some((score, pv, depth)) = first else {
        if position.legal_moves().is_empty() {
            return Ok(PositionEval::no_moves(position));
        }
        return Err(ToolError::new(
            ErrorCode::EngineFailed,
            "The engine gave no score for a position of the game.",
        )
        .with_hint("Try again with more time per position."));
    };
    let mut eval = PositionEval::from_score(score, pv, depth);
    eval.second = lines
        .get(1)
        .and_then(|info| info.score)
        .map(|(score, _)| score.pawns());
    Ok(eval)
}

/// The report and, when asked for, the write; everything here is pure or
/// file I/O, so it runs off the async threads.
fn report_of(
    ctx: &ToolContext,
    plan: &Plan,
    loaded: &Loaded,
    range: Range,
    evals: &[PositionEval],
) -> Result<GameReviewResult, ToolError> {
    let eco = plan.use_book.then(|| ctx.eco()).flatten();
    let inputs = inputs_from_game_with_book(&loaded.game, evals, eco.as_deref(), None);
    let thresholds = ReportThresholds::default();
    // The moves before the range were never searched: only the ones from
    // `range.first` on are classified, and the answer is about those.
    let ranged = build_report(
        inputs.moves.get(range.first..).unwrap_or_default(),
        &thresholds,
    );
    let moves = review_moves(loaded, &inputs.sans, &ranged, range, evals);
    let key_moments = key_moments(&ranged, plan.side.filter(), false)
        .into_iter()
        .filter_map(|moment| u32::try_from(moment.ply + range.first).ok())
        .collect();
    let written = match &plan.write {
        Some(write) => Some(store(ctx, plan, loaded, range, evals, &ranged, write)?),
        None => None,
    };
    Ok(GameReviewResult {
        accuracy: SideAccuracy {
            white: ranged.white.accuracy,
            black: ranged.black.accuracy,
        },
        counts: SideCounts {
            white: ClassCounts::of(&ranged, Color::White),
            black: ClassCounts::of(&ranged, Color::Black),
        },
        moves,
        key_moments,
        engine: ReviewEngine {
            name: plan.engine.clone(),
            seconds_per_move: plan.seconds_per_move,
            depth: plan.depth,
        },
        written,
    })
}

/// The answer's move list: the verdicts of the report with the SAN of the
/// game and the evaluations as the model reads them elsewhere.
fn review_moves(
    loaded: &Loaded,
    sans: &[String],
    report: &GameReport,
    range: Range,
    evals: &[PositionEval],
) -> Vec<ReviewMove> {
    report
        .moves
        .iter()
        .enumerate()
        .filter_map(|(offset, verdict)| {
            let index = range.first + offset;
            let (before_pos, after_pos) = (
                loaded.positions.get(index)?,
                loaded.positions.get(index + 1)?,
            );
            let (before, after) = (evals.get(index)?, evals.get(index + 1)?);
            let best = verdict.best.filter(|best| *best != verdict.played);
            Some(ReviewMove {
                ply: u32::try_from(index + 1).unwrap_or(u32::MAX),
                san: sans.get(index).cloned().unwrap_or_default(),
                side: Side::from(verdict.mover),
                class: ReviewClass::from(verdict.class),
                eval_before: score_of(before, before_pos.turn()),
                eval_after: score_of(after, after_pos.turn()),
                win_loss: verdict.loss,
                best_san: best.and_then(|best| before_pos.san(best).ok()),
                best_pv: (!before.pv.is_empty()).then(|| pv_san(before_pos, &before.pv)),
            })
        })
        .collect()
}

/// The engine's line from `position`, in SAN, cut at the first move that
/// does not play (an engine may report a line the position does not allow).
fn pv_san(position: &Position, pv: &[Move]) -> Vec<String> {
    let mut position = position.clone();
    let mut out = Vec::with_capacity(pv.len());
    for mv in pv {
        let Ok(text) = position.san(*mv) else { break };
        if position.play(*mv).is_err() {
            break;
        }
        out.push(text);
    }
    out
}

/// Pawns to centipawns, clamped to what an engine score holds.
fn centipawns(pawns: f32) -> i32 {
    #[allow(clippy::cast_possible_truncation)] // clamped to the range of an i32
    let cp = (f64::from(pawns) * 100.0)
        .clamp(f64::from(i32::MIN), f64::from(i32::MAX))
        .round() as i32;
    cp
}

/// The score of a position as `engine_analyze` writes one, so the two tools
/// agree: pawns from White's point of view, with the same value from the
/// side to move.
fn score_of(eval: &PositionEval, side: Color) -> Score {
    let score = match eval.mate {
        Some(mate) => EngineScore::Mate(mate),
        None => EngineScore::Cp(centipawns(eval.score)),
    };
    engine::view_of(score, side)
}

/// Everything `write` stores, with the study read again so a file that
/// changed under the job is noticed (D4715).
#[allow(clippy::too_many_arguments)] // one write, with everything it needs
fn store(
    ctx: &ToolContext,
    plan: &Plan,
    loaded: &Loaded,
    range: Range,
    evals: &[PositionEval],
    ranged: &GameReport,
    write: &ReviewWriteParams,
) -> Result<ReviewWritten, ToolError> {
    let Source::Chapter { study_id, chapter } = &plan.source else {
        return Err(invalid(
            "`write` stores the review in a study chapter.",
            "Review a chapter of a study to write into it.",
        ));
    };
    let store = chapter::studies_of(ctx)?;
    let mut study: Study = chapter::load_study(&store, study_id)?;
    let index = chapter::chapter_index(&study, *chapter)?;
    let aligned = aligned_report(loaded, ranged, range);
    let game = &mut study.chapters[index];
    let keep = in_range_nodes(game, range);
    let (actions, _) = write_plan(game, &aligned, evals);
    let actions: Vec<Action> = actions
        .into_iter()
        .filter(|action| wanted(action, write, &keep))
        .collect();
    let nags = count(&actions, |action| matches!(action, Action::Nag { .. }));
    let scores = count(&actions, |action| matches!(action, Action::Score { .. }));
    let stats = apply_actions(game, &actions).map_err(|error| chapter::broken(&error))?;
    let revision = chapter::save_study(&store, &mut study, write.expected_revision.as_deref())?;
    Ok(ReviewWritten {
        revision,
        nags,
        evals: scores,
        variations: stats.variations,
    })
}

fn count(actions: &[Action], is: impl Fn(&Action) -> bool) -> u32 {
    u32::try_from(actions.iter().filter(|action| is(action)).count()).unwrap_or(u32::MAX)
}

/// Whether an edit is one the call asked for and about a move of the range.
fn wanted(action: &Action, write: &ReviewWriteParams, keep: &Keep) -> bool {
    match action {
        Action::Score { node, .. } => write.evals.unwrap_or(true) && keep.moves.contains(node),
        Action::Nag { node, .. } => write.nags.unwrap_or(true) && keep.moves.contains(node),
        Action::Variation { parent, .. } => {
            write.variations.unwrap_or(true) && keep.parents.contains(parent)
        }
        _ => false,
    }
}

/// The nodes a write may touch.
struct Keep {
    /// The move nodes of the range.
    moves: HashSet<NodeId>,
    /// Their parents, where a variation of theirs hangs.
    parents: HashSet<NodeId>,
}

fn in_range_nodes(game: &Game, range: Range) -> Keep {
    let mut moves = HashSet::new();
    let mut parents = HashSet::new();
    for (index, node) in game.mainline().enumerate() {
        if index < range.first {
            continue;
        }
        moves.insert(node);
        if let Ok(Some(parent)) = game.parent(node) {
            parents.insert(parent);
        }
    }
    Keep { moves, parents }
}

/// A report aligned with the whole main line, so [`write_plan`] matches its
/// verdicts to the moves: the verdicts of the range are the real ones, the
/// ones before it only hold the move played and are filtered out afterwards.
fn aligned_report(loaded: &Loaded, ranged: &GameReport, range: Range) -> GameReport {
    if range.first == 0 {
        return ranged.clone();
    }
    let mut moves = Vec::with_capacity(range.first + ranged.moves.len());
    for (index, played) in loaded.moves.iter().take(range.first).enumerate() {
        moves.push(MoveReport {
            ply: index + 1,
            mover: loaded.positions[index].turn(),
            class: MoveClass::Book,
            loss: 0.0,
            accuracy: 100.0,
            played: *played,
            best: None,
        });
    }
    moves.extend(ranged.moves.iter().cloned());
    GameReport {
        moves,
        white: ranged.white.clone(),
        black: ranged.black.clone(),
    }
}
