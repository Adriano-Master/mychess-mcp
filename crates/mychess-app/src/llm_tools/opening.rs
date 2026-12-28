//! The opening tools: `opening_explore`, the tree of a database at a
//! position (spec `m10-1-servidor-mcp` section 6.7, D4727), and
//! `opening_novelty`, the first move of a game that the games of a database
//! never played (D4801).
//!
//! The engines of M5-1 and M5-7 do the work; this module only turns their
//! numbers into the shape the model reads, with the score of every move
//! from the point of view of whoever is to move.

use std::fmt::Write as _;
use std::time::Instant;

use mychess_core::{ClassifyOptions, EcoBook, Game, Position};
use mychess_db::si4::GameFlags;
use mychess_db::tree::{
    BestOptions, FastMode, MAX_TREE_NODES, NoCache, Sort, TreeError, TreeOptions, TreeQuery,
    TreeState, best_games, search,
};
use mychess_db::{
    BoardMatch, BoardSearch, Filter, FilterOp, GameSource, NoProgress, NoveltyError,
    NoveltyOptions, PlayerStats, find_novelty, search_board,
};
use mychess_pgn::read::{ReadOptions, parse_movetext, parse_pgn_text};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use super::catalog::clip_summary;
use super::context::ToolContext;
use super::db::{AllowedBase, GameRow};
use super::error::{ErrorCode, ToolError};
use super::node::NodeRef;
use super::position::Side;
use crate::study::StudyStore;

/// Name of `opening_explore`.
pub const EXPLORE_NAME: &str = "opening_explore";

/// Description of `opening_explore` (at most 600 characters).
pub const EXPLORE_DESCRIPTION: &str = "The opening tree of a database at one position: every move played from it, with how many games took it, its share, the score from the point of view of whoever is to move, the draw rate, the average rating, the performance and the average year. Give the position as a FEN, as moves, or as a study node, as position_describe takes it. best_games names the highest-rated games that reached it. Use db_search_position to list the games of one move instead.";

/// How many moves a tree answers with when the call names no limit.
pub const DEFAULT_TREE_MOVES: u32 = 12;

/// Most moves a tree answers with (the engine itself stops at 60 distinct
/// moves).
pub const MAX_TREE_MOVES: u32 = 40;

/// Most games the best-games list carries (D4727).
pub const MAX_BEST: u32 = 10;

/// How many best games a call with no limit asks for.
pub const DEFAULT_BEST: u32 = 5;

/// Arguments of `opening_explore`.
#[derive(Debug, Clone, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct OpeningExploreParams {
    /// The `base_id` of `db_list`.
    pub base: String,
    /// FEN of the position (X-FEN and Shredder-FEN accepted). Default: the
    /// standard start position. `moves` are played from it.
    #[serde(default)]
    pub fen: Option<String>,
    /// Moves (SAN or UCI) played from `fen` or from the start position, up
    /// to 1000.
    #[serde(default)]
    pub moves: Option<Vec<String>>,
    /// A node of a study chapter, instead of `fen` and `moves`: the position
    /// its line reaches. Excludes `fen` and `moves`.
    #[serde(default)]
    pub node: Option<NodeRef>,
    /// How many moves to list, 1 to 40 (default 12), most played first.
    #[serde(default)]
    pub max_moves: Option<u32>,
    /// How many of the highest-rated games that reached the position to
    /// name, 0 to 10 (default 5).
    #[serde(default)]
    pub best_games: Option<u32>,
}

/// The games that reached the position, all moves together.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, JsonSchema)]
pub struct TreeTotals {
    /// Games that reached it.
    pub games: u32,
    /// White wins, in per cent with one decimal.
    pub white_win: f64,
    /// Draws, in per cent.
    pub draw: f64,
    /// Black wins, in per cent.
    pub black_win: f64,
    /// Games with no result, in per cent.
    pub unknown: f64,
    /// The average rating of the side to move, when at least ten games
    /// carry one.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub avg_elo: Option<u32>,
}

/// One move of the tree.
#[derive(Debug, Clone, PartialEq, Serialize, JsonSchema)]
pub struct TreeMove {
    /// The move in SAN, or `[end]` for the games that end at the position.
    pub san: String,
    /// Games that played it.
    pub games: u32,
    /// Its share of the games, in per cent with one decimal.
    pub share: f64,
    /// The expected score of **whoever is to move**, in per cent.
    pub score: f64,
    /// Drawn games, in per cent.
    pub draw: f64,
    /// The average rating of the side that played it, with at least ten
    /// rated games.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub avg_elo: Option<u32>,
    /// The performance rating of the side that played it, with at least ten
    /// rated opponents.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub performance: Option<u32>,
    /// The average year of the games, when any has a date.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub avg_year: Option<u32>,
    /// The ECO code of the position after the move, when the ECO file is
    /// loaded.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub eco: Option<String>,
}

/// What `opening_explore` answers.
#[derive(Debug, Clone, PartialEq, Serialize, JsonSchema)]
pub struct OpeningTree {
    /// The games that reached the position; absent when none did.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub total: Option<TreeTotals>,
    /// The moves played from it, most played first.
    pub moves: Vec<TreeMove>,
    /// The highest-rated games that reached it, with the ply where they
    /// did.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub best_games: Vec<GameRow>,
    /// How long the search took.
    pub elapsed_ms: u64,
    /// The tree has more moves than the answer carries.
    pub truncated: bool,
}

impl OpeningTree {
    /// A short text for the model.
    #[must_use]
    pub fn summary(&self) -> String {
        let Some(total) = self.total else {
            return "No game of this database reaches that position.".to_owned();
        };
        let mut text = format!(
            "{} games ({:.1}% White, {:.1}% draw, {:.1}% Black).",
            total.games, total.white_win, total.draw, total.black_win
        );
        for row in &self.moves {
            let _ = write!(
                text,
                " {} {} games, {:.1}% for the side to move.",
                row.san, row.games, row.score
            );
        }
        clip_summary(text)
    }
}

/// A count of `total` as a percentage with one decimal.
fn share(count: u32, total: u32) -> f64 {
    if total == 0 {
        return 0.0;
    }
    f64::from(u64_permille(count, total)) / 10.0
}

/// `1000 * count / total`, saturating.
fn u64_permille(count: u32, total: u32) -> u32 {
    if total == 0 {
        return 0;
    }
    u32::try_from(u64::from(count) * 1000 / u64::from(total)).unwrap_or(1000)
}

/// A score in per thousand for White, seen by the side to move.
fn score_of(permille: u32, black_to_move: bool) -> f64 {
    let seen = if black_to_move {
        1000_u32.saturating_sub(permille)
    } else {
        permille
    };
    f64::from(seen) / 10.0
}

/// The tool error of a tree that could not be searched.
fn tree_error(error: &TreeError) -> ToolError {
    match error {
        TreeError::UnsupportedPosition => ToolError::new(
            ErrorCode::NotAvailable,
            "that position cannot be searched in a database",
        )
        .with_hint("The database format stores at most 16 pieces a side; check the FEN."),
        TreeError::TooManyMoves => ToolError::new(
            ErrorCode::LimitExceeded,
            format!("the position has more than {MAX_TREE_NODES} different moves"),
        ),
        TreeError::Cancelled => ToolError::new(ErrorCode::Cancelled, "the tree was cancelled"),
        other => {
            tracing::warn!(error = %other, "the tree of a tool failed");
            ToolError::new(ErrorCode::Io, "the tree could not be built")
        }
    }
}

/// How many moves and best games the call asked for, within the ceilings.
fn limits(params: &OpeningExploreParams) -> (usize, u32) {
    let moves = params
        .max_moves
        .unwrap_or(DEFAULT_TREE_MOVES)
        .clamp(1, MAX_TREE_MOVES);
    let best = params.best_games.unwrap_or(DEFAULT_BEST).min(MAX_BEST);
    (moves as usize, best)
}

/// Runs `opening_explore` (spec section 6.7).
///
/// # Errors
///
/// `invalid_position` or `illegal_move` for the position itself,
/// `unknown_base` for a base that is not in the list, `not_available` when
/// the position does not fit the format, `limit_exceeded` for a position
/// with too many different moves, and `io` when the tree fails.
pub fn explore(
    bases: &[AllowedBase],
    eco: Option<&EcoBook>,
    studies: Option<&StudyStore>,
    params: &OpeningExploreParams,
) -> Result<OpeningTree, ToolError> {
    let base = super::db::base_of(bases, &params.base)?;
    let moves = params.moves.as_deref().unwrap_or(&[]);
    let resolved = super::node::resolve_ref_blocking(
        studies,
        params.fen.as_deref(),
        moves,
        params.node.as_ref(),
    )?;
    let (wanted, best) = limits(params);
    let started = Instant::now();
    let source = base.source()?;
    let mut guard = source.lock();
    let total_games = GameSource::len(&*guard);
    let main = Filter::new(total_games);
    let mut state = TreeState::default();
    let mut cache = NoCache;
    let mut progress = NoProgress;
    let cancel = mychess_db::CancelToken::default();
    let result = search(
        &mut *guard,
        &TreeQuery {
            position: &resolved.pos,
            ply: 0,
            main_filter: &main,
        },
        &TreeOptions {
            sort: Sort::Frequency,
            hide_moves: false,
            adjust: false,
            fast: FastMode::Slow,
            // With no ECO file configured the `eco` of a row stays empty
            // (D4729).
            eco_book: eco,
        },
        &mut state,
        &mut cache,
        &cancel,
        &mut progress,
    )
    .map_err(|error| tree_error(&error))?;

    let black_to_move = result.turn == mychess_core::Color::Black;
    let reached = result.total.as_ref().map_or(0, |total| total.total);
    let rows: Vec<TreeMove> = result
        .rows
        .iter()
        .take(wanted)
        .map(|row| TreeMove {
            san: row.san.clone(),
            games: row.total,
            share: share(row.total, reached),
            score: score_of(row.score_permille, black_to_move),
            draw: share(row.freq[2], row.total),
            avg_elo: row.avg_elo,
            performance: row.perf,
            avg_year: row.avg_year,
            eco: row.eco.map(mychess_core::Eco::basic_string),
        })
        .collect();
    let truncated = result.rows.len() > rows.len();
    let games = best_games_of(&mut *guard, &state, best);
    Ok(OpeningTree {
        total: result.total.as_ref().map(|total| TreeTotals {
            games: total.total,
            white_win: share(total.freq[0], total.total),
            draw: share(total.freq[2], total.total),
            black_win: share(total.freq[1], total.total),
            unknown: share(total.freq[3], total.total),
            avg_elo: total.avg_elo,
        }),
        moves: rows,
        best_games: games,
        elapsed_ms: u64::try_from(started.elapsed().as_millis()).unwrap_or(u64::MAX),
        truncated,
    })
}

/// The best games of the tree that was just searched, as rows.
fn best_games_of<S: GameSource + ?Sized>(
    source: &mut S,
    state: &TreeState,
    max: u32,
) -> Vec<GameRow> {
    if max == 0 {
        return Vec::new();
    }
    let stats = PlayerStats::from_database(&*source);
    let found = best_games(
        source,
        state,
        &stats,
        &BestOptions {
            max,
            ..BestOptions::default()
        },
    );
    let Ok(found) = found else {
        return Vec::new();
    };
    found
        .iter()
        .filter_map(|best| {
            let mut row = super::db::row_at(source, best.game)?;
            row.ply = Some(u16::from(best.ply));
            Some(row)
        })
        .collect()
}

/// [`explore`] off the async threads: the tree reads every game of the base.
///
/// # Errors
///
/// As [`explore`], plus `io` when the work cannot be run.
pub async fn explore_async(
    ctx: &ToolContext,
    params: &OpeningExploreParams,
) -> Result<OpeningTree, ToolError> {
    // `ctx.eco()` reads the ECO file on the first call: it belongs in the
    // blocking task, not on a worker of the runtime.
    let (bases, ctx, params) = (ctx.bases_shared(), ctx.clone(), params.clone());
    match tokio::task::spawn_blocking(move || {
        explore(
            &bases,
            ctx.eco().as_deref(),
            ctx.studies().as_ref(),
            &params,
        )
    })
    .await
    {
        Ok(result) => result,
        Err(error) => {
            tracing::warn!(%error, "the opening tree crashed");
            Err(ToolError::new(ErrorCode::Io, "the tool could not be run"))
        }
    }
}

/// Name of `opening_novelty`.
pub const NOVELTY_NAME: &str = "opening_novelty";

/// Description of `opening_novelty` (at most 600 characters).
pub const NOVELTY_DESCRIPTION: &str = "The novelty of a game against a reference database: the first move of its main line that leads to a position no other game of the base ever reached. Give the base to scan and the game, either by number (of that base, or of game_base) or as pgn text. The answer carries the move with the position before it, how many positions of the game the base also reaches and the most recent game that reached the last of them. older_only keeps only reference games older than this one. No novelty is an answer, not an error.";

/// Largest PGN text one game may be given as, in bytes (spec section 6.7).
pub const MAX_PGN_BYTES: usize = 256 * 1024;

/// Arguments of `opening_novelty`.
#[derive(Debug, Clone, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct OpeningNoveltyParams {
    /// The `base_id` of `db_list` of the reference database, the one that is
    /// scanned.
    pub base: String,
    /// The number of the game, from 1, in `game_base` (by default in
    /// `base`). Give this or `pgn`, not both.
    #[serde(default)]
    pub number: Option<u32>,
    /// The `base_id` the game itself comes from, when it is not in `base`.
    /// Only with `number`.
    #[serde(default)]
    pub game_base: Option<String>,
    /// The game as PGN text (one game, at most 256 KiB). Give this or
    /// `number`, not both.
    #[serde(default)]
    pub pgn: Option<String>,
    /// Ignore the reference games that are not older than this game
    /// (default false). A game with no date is never older.
    #[serde(default)]
    pub older_only: Option<bool>,
}

/// The novel move.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, JsonSchema)]
pub struct NoveltyMove {
    /// Half moves up to and including it (1 = White's first move).
    pub ply: u32,
    /// The move in SAN.
    pub san: String,
    /// The move number as it is written (`12` for `12...Nf6`).
    pub move_number: u32,
    /// Who played it.
    pub color: Side,
    /// FEN of the position right before it, the last one the base knows.
    pub fen_before: String,
}

/// What `opening_novelty` answers.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, JsonSchema)]
pub struct NoveltyAnswer {
    /// The novel move; absent when every position of the game occurs in the
    /// base.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub novelty: Option<NoveltyMove>,
    /// How many positions of the game, after the starting one, the base also
    /// reaches: the half moves before the novelty, or the whole game when
    /// there is none.
    pub known_positions: u32,
    /// Half moves in the main line of the game.
    pub plies: u32,
    /// A game of the base that reached the last known position: the most
    /// recent one by date (ties by the highest number), with the half move
    /// where it got there. Absent when the base knows no position of the
    /// game.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub last_known_game: Option<GameRow>,
    /// How long the two scans of the base took.
    pub elapsed_ms: u64,
}

impl NoveltyAnswer {
    /// A short text for the model.
    #[must_use]
    pub fn summary(&self) -> String {
        let text = match &self.novelty {
            Some(novel) => {
                let dots = match novel.color {
                    Side::White => ".",
                    Side::Black => "...",
                };
                let mut text = format!(
                    "Novelty at move {}{}{} (ply {} of {}); the database knows the game up to ply {}.",
                    novel.move_number, dots, novel.san, novel.ply, self.plies, self.known_positions
                );
                if let Some(last) = &self.last_known_game {
                    let _ = write!(
                        text,
                        " Last game to reach that position: #{} {} - {} {}, {}.",
                        last.number, last.white, last.black, last.result, last.date
                    );
                }
                text
            }
            None => format!(
                "No novelty: the database reaches every position of this game ({} plies).",
                self.plies
            ),
        };
        clip_summary(text)
    }
}

/// The tool error of a novelty that could not be searched. `NoNovelty` never
/// gets here: it is an answer (spec section 6.7).
fn novelty_error(error: &NoveltyError) -> ToolError {
    match error {
        NoveltyError::NonStandardStart => ToolError::new(
            ErrorCode::NotAvailable,
            "the game does not start from the standard position",
        )
        .with_hint("A novelty is only searched for a game played from the initial position."),
        NoveltyError::UnsupportedPosition { ply } => ToolError::new(
            ErrorCode::NotAvailable,
            format!("the position at ply {ply} cannot be searched in a database"),
        )
        .with_hint("The database format stores at most 16 pieces a side."),
        NoveltyError::Interrupted => {
            ToolError::new(ErrorCode::Cancelled, "the novelty search was cancelled")
        }
        NoveltyError::Read { game, .. } => ToolError::new(
            ErrorCode::CorruptFile,
            format!("reference game {game} cannot be read"),
        ),
        other => {
            tracing::warn!(error = %other, "the novelty search of a tool failed");
            ToolError::new(ErrorCode::Io, "the novelty could not be searched")
        }
    }
}

/// The position after `ply` half moves of the main line.
fn position_at_ply(game: &Game, ply: u32) -> Option<Position> {
    if ply == 0 {
        return Some(game.start_position().clone());
    }
    let index = usize::try_from(ply).ok()?.checked_sub(1)?;
    let node = game.mainline().nth(index)?;
    game.position_at(node).ok().cloned()
}

/// The game the call names and, when it comes from the reference base
/// itself, its number there (which the search then leaves out).
///
/// # Errors
///
/// `invalid_arguments` when the call names no game or two of them, when the
/// number is out of range or when the PGN holds no game with moves,
/// `limit_exceeded` for a PGN above [`MAX_PGN_BYTES`], `unknown_base` for a
/// base that is not in the list, `corrupt_file` when the game cannot be
/// decoded.
fn game_of(
    bases: &[AllowedBase],
    reference: &AllowedBase,
    params: &OpeningNoveltyParams,
) -> Result<(Game, Option<u32>), ToolError> {
    match (params.number, params.pgn.as_deref()) {
        (Some(_), Some(_)) => Err(ToolError::new(
            ErrorCode::InvalidArguments,
            "Give the game either as number or as pgn, not both.",
        )),
        (None, None) => Err(
            ToolError::new(ErrorCode::InvalidArguments, "No game was given.").with_hint(
                "Give number (with game_base when the game is in another database) or pgn.",
            ),
        ),
        (None, Some(pgn)) => {
            if params.game_base.is_some() {
                return Err(ToolError::new(
                    ErrorCode::InvalidArguments,
                    "game_base only names where number is.",
                )
                .with_hint("Leave game_base out when the game comes as pgn."));
            }
            Ok((game_from_pgn(pgn)?, None))
        }
        (Some(number), None) => {
            let home = match params.game_base.as_deref() {
                Some(id) => super::db::base_of(bases, id)?,
                None => reference,
            };
            let game = game_from_base(home, number)?;
            let current = (home.id() == reference.id()).then_some(number);
            Ok((game, current))
        }
    }
}

/// Game `number` of `base`, decoded.
fn game_from_base(base: &AllowedBase, number: u32) -> Result<Game, ToolError> {
    let source = base.source()?;
    let mut guard = source.lock();
    let total = GameSource::len(&*guard);
    if number == 0 || number > total {
        return Err(ToolError::new(
            ErrorCode::InvalidArguments,
            format!("That database has no game number {number}."),
        )
        .with_hint(format!("The numbers go from 1 to {total}.")));
    }
    GameSource::game(&mut *guard, number).map_err(|error| {
        tracing::warn!(%error, "cannot decode a game for a tool");
        ToolError::new(ErrorCode::CorruptFile, "the game cannot be decoded")
    })
}

/// The first game of a PGN text. Text with no header at all is read as bare
/// movetext from the initial position (a model often sends only the moves);
/// such a game carries no date, so `older_only` then keeps no reference
/// game.
fn game_from_pgn(text: &str) -> Result<Game, ToolError> {
    if text.len() > MAX_PGN_BYTES {
        return Err(ToolError::new(
            ErrorCode::LimitExceeded,
            format!(
                "The PGN is {} bytes; at most {MAX_PGN_BYTES} are read.",
                text.len()
            ),
        ));
    }
    let mut games = parse_pgn_text(text, &ReadOptions::default());
    if games.len() > 1 {
        return Err(ToolError::new(
            ErrorCode::InvalidArguments,
            "The PGN holds more than one game.",
        )
        .with_hint("Send one game at a time."));
    }
    if let Some(parsed) = games.pop() {
        return Ok(parsed.game);
    }
    // No header: the chunker has nothing to cut, so the text is movetext.
    let parsed = parse_movetext(text, &Position::new(), &ReadOptions::default());
    if parsed.game.mainline().next().is_none() {
        return Err(
            ToolError::new(ErrorCode::InvalidArguments, "The PGN holds no game.")
                .with_hint("Send the moves of one game, with or without its headers."),
        );
    }
    Ok(parsed.game)
}

/// A game of the base that reaches `position`, the last one the reference
/// knows: the most recent by date, ties by the highest number. Only the
/// games the novelty scan itself read count (`novelty::eligible`): an empty
/// record, a game played from its own start position, the game itself and,
/// with `older_than`, a game that is not older are all left out. A search
/// that fails answers `None`: the novelty itself is already found.
fn last_known_game<S: GameSource + ?Sized>(
    source: &mut S,
    position: Position,
    current: Option<u32>,
    older_than: Option<u32>,
) -> Option<GameRow> {
    let total = GameSource::len(&*source);
    let mut filter = Filter::new(total);
    let query = BoardSearch {
        position,
        kind: BoardMatch::Exact,
        in_variations: false,
        ignore_colors: false,
        op: FilterOp::Reset,
        shortcuts: true,
    };
    let mut progress = NoProgress;
    let cancel = mychess_db::CancelToken::default();
    search_board(source, &query, &mut filter, &mut progress, &cancel).ok()?;
    let mut best: Option<(u32, u32)> = None;
    for number in filter.iter_games() {
        if current == Some(number) {
            continue;
        }
        let Ok(entry) = source.entry(number) else {
            continue;
        };
        // The same games the novelty scan leaves out.
        if entry.length == 0 || entry.flags.contains(GameFlags::START) {
            continue;
        }
        let date = entry.date.to_scid_u32();
        if older_than.is_some_and(|limit| date >= limit) {
            continue;
        }
        if best.is_none_or(|(seen, _)| date >= seen) {
            best = Some((date, number));
        }
    }
    let (_, number) = best?;
    let mut row = super::db::row_at(&*source, number)?;
    row.ply = Some(u16::from(filter.ply(number)));
    Some(row)
}

/// Runs `opening_novelty` (spec section 6.7, D4801).
///
/// # Errors
///
/// `unknown_base` for a base that is not in the list, `invalid_arguments`
/// when the call names no game or two of them, when the number is out of
/// range or when the PGN holds no game, `limit_exceeded` for a PGN above
/// [`MAX_PGN_BYTES`], `not_available` for a game that does not start from
/// the standard position or a position the format cannot hold, `cancelled`,
/// `corrupt_file` and `io`.
pub fn novelty(
    bases: &[AllowedBase],
    params: &OpeningNoveltyParams,
) -> Result<NoveltyAnswer, ToolError> {
    let reference = super::db::base_of(bases, &params.base)?;
    let (game, current) = game_of(bases, reference, params)?;
    let plies = u32::try_from(game.mainline().count()).unwrap_or(u32::MAX);
    if plies == 0 {
        return Err(
            ToolError::new(ErrorCode::InvalidArguments, "The game has no moves.")
                .with_hint("A novelty is the first move no other game played."),
        );
    }
    let older_only = params.older_only.unwrap_or(false);
    let older_than = older_only.then(|| game.tags().date.to_scid_u32());
    let started = Instant::now();
    let source = reference.source()?;
    let mut guard = source.lock();
    let found = {
        let cancel = mychess_db::CancelToken::default();
        let mut progress = NoProgress;
        let reference: &mut dyn GameSource = &mut *guard;
        find_novelty(
            reference,
            &game,
            // The ECO file belongs to the host, which does not hand it to
            // the tools yet: the scan starts at the initial position.
            None,
            NoveltyOptions {
                older_only,
                current_game: current,
                cancel: &cancel,
                progress: &mut progress,
            },
        )
    };
    let (novel, known) = match found {
        Ok(found) => {
            let known = found.ply.saturating_sub(1);
            (Some(found), known)
        }
        Err(NoveltyError::NoNovelty) => (None, plies),
        Err(error) => return Err(novelty_error(&error)),
    };
    let last_position = position_at_ply(&game, known).ok_or_else(|| {
        ToolError::new(ErrorCode::Io, "the game of the novelty cannot be replayed")
    })?;
    let novelty = novel
        .map(|found| {
            let before = position_at_ply(&game, found.ply.saturating_sub(1)).ok_or_else(|| {
                ToolError::new(ErrorCode::Io, "the game of the novelty cannot be replayed")
            })?;
            Ok::<NoveltyMove, ToolError>(NoveltyMove {
                ply: found.ply,
                san: found.san,
                move_number: found.move_number,
                color: found.color.into(),
                fen_before: before.fen(),
            })
        })
        .transpose()?;
    // The starting position is reached by every game from it: only a
    // position of the game itself is worth naming.
    let last_known_game = (known > 0)
        .then(|| last_known_game(&mut *guard, last_position, current, older_than))
        .flatten();
    drop(guard);
    Ok(NoveltyAnswer {
        novelty,
        known_positions: known,
        plies,
        last_known_game,
        elapsed_ms: u64::try_from(started.elapsed().as_millis()).unwrap_or(u64::MAX),
    })
}

/// [`novelty`] off the async threads: both scans read every game of the
/// base.
///
/// # Errors
///
/// As [`novelty`], plus `io` when the work cannot be run.
pub async fn novelty_async(
    ctx: &ToolContext,
    params: &OpeningNoveltyParams,
) -> Result<NoveltyAnswer, ToolError> {
    let (bases, params) = (ctx.bases_shared(), params.clone());
    match tokio::task::spawn_blocking(move || novelty(&bases, &params)).await {
        Ok(result) => result,
        Err(error) => {
            tracing::warn!(%error, "the novelty search crashed");
            Err(ToolError::new(ErrorCode::Io, "the tool could not be run"))
        }
    }
}

/// Name of `opening_identify`.
pub const IDENTIFY_NAME: &str = "opening_identify";

/// Description of `opening_identify` (at most 600 characters).
pub const IDENTIFY_DESCRIPTION: &str = "Name the opening of a position or of a line, from the ECO file the user configured: the code, the name, the moves of the ECO line and the half move where the line was matched. The line of an entry ends at the position it matches, so deviation is the move with which the given line goes past the book. Give the position as a FEN, as moves, or as a study node, as position_describe takes it; the deepest line of the book that the moves reach wins, transpositions included. A position no entry covers is an answer with no opening, not an error.";

/// What `opening_identify` found.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, JsonSchema)]
pub struct IdentifiedOpening {
    /// The ECO code, with the sub-code of the file when it has one
    /// (`B22`, `B22b`).
    pub code: String,
    /// The name of the opening, as the file writes it.
    pub name: String,
    /// The moves of the entry of the book, in SAN.
    pub line: Vec<String>,
    /// The half move of the given line that matched the entry (0 = the
    /// starting position).
    pub matched_ply: u32,
}

/// Where the given line goes past the line of the book.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, JsonSchema)]
pub struct Deviation {
    /// Half moves up to and including the move that leaves the book.
    pub ply: u32,
    /// That move, in SAN.
    pub san: String,
}

/// What `opening_identify` answers.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, JsonSchema)]
pub struct OpeningIdentification {
    /// The opening; absent when no entry of the book covers the position.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub opening: Option<IdentifiedOpening>,
    /// The first move of the given line past the matched position, which no
    /// entry of the book covers; absent when the line ends there.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub deviation: Option<Deviation>,
}

impl OpeningIdentification {
    /// A short text for the model.
    #[must_use]
    pub fn summary(&self) -> String {
        let Some(found) = &self.opening else {
            return "No opening of the ECO file covers this position.".to_owned();
        };
        let mut text = format!(
            "{} {} (matched at ply {}): {}.",
            found.code,
            found.name,
            found.matched_ply,
            found.line.join(" ")
        );
        if let Some(out) = &self.deviation {
            let _ = write!(
                text,
                " The line leaves the book with {} at ply {}.",
                out.san, out.ply
            );
        }
        clip_summary(text)
    }
}

/// Arguments of `opening_identify`.
#[derive(Debug, Clone, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct OpeningIdentifyParams {
    /// FEN of the position (X-FEN and Shredder-FEN accepted). Default: the
    /// standard start position. `moves` are played from it.
    #[serde(default)]
    pub fen: Option<String>,
    /// Moves (SAN or UCI) played from `fen` or from the start position, up
    /// to 1000. The deepest entry of the book they reach is the answer.
    #[serde(default)]
    pub moves: Option<Vec<String>>,
    /// A node of a study chapter, instead of `fen` and `moves`: the position
    /// its line reaches. Excludes `fen` and `moves`.
    #[serde(default)]
    pub node: Option<NodeRef>,
}

/// The game of a resolved position, to classify.
fn game_of_line(resolved: &super::position::Resolved) -> Game {
    let mut game = Game::from_position(resolved.start.clone());
    let mut node = game.root();
    for mv in &resolved.moves {
        match game.add_move(node, *mv) {
            Ok(next) => node = next,
            // The moves were just played on this very position by
            // `resolve`, so this cannot happen; a broken tree only means a
            // shorter line to classify.
            Err(error) => {
                tracing::warn!(%error, "a resolved line cannot be replayed into a game");
                break;
            }
        }
    }
    game
}

/// The moves of a line in SAN, read from the movetext of the book entry.
fn book_line(moves: &str) -> Vec<String> {
    let parsed = parse_movetext(moves, &Position::new(), &ReadOptions::default());
    let game = parsed.game;
    let mut line: Vec<String> = Vec::new();
    let mut previous = game.root();
    for node in game.mainline() {
        let (Ok(mv), Ok(position)) = (game.mv(node), game.position_at(previous)) else {
            break;
        };
        line.push(position.san(mv).unwrap_or_else(|_| position.uci(mv)));
        previous = node;
    }
    line
}

/// The SAN moves of the given line, from the start of the game.
fn line_sans(game: &Game) -> Vec<String> {
    let mut sans: Vec<String> = Vec::new();
    let mut previous = game.root();
    for node in game.mainline() {
        let (Ok(mv), Ok(position)) = (game.mv(node), game.position_at(previous)) else {
            break;
        };
        sans.push(position.san(mv).unwrap_or_else(|_| position.uci(mv)));
        previous = node;
    }
    sans
}

/// The move with which `played` leaves the book: the one right after the
/// position the entry matched. The line of an entry ends exactly at that
/// position, so anything deeper is already outside the book, whatever order
/// the line reached it in; comparing the two move lists ply by ply would
/// call a transposition a deviation (D4803).
fn deviation_of(played: &[String], matched_ply: u32) -> Option<Deviation> {
    let index = usize::try_from(matched_ply).ok()?;
    let san = played.get(index)?;
    Some(Deviation {
        ply: matched_ply.saturating_add(1),
        san: san.clone(),
    })
}

/// Runs `opening_identify` (spec section 6.7, D4729).
///
/// # Errors
///
/// `invalid_position`, `illegal_move` or `limit_exceeded` for the position
/// itself, and `not_configured` when no ECO file is configured.
pub fn identify(
    eco: Option<&EcoBook>,
    studies: Option<&StudyStore>,
    params: &OpeningIdentifyParams,
) -> Result<OpeningIdentification, ToolError> {
    // The arguments are checked before the ECO file: a call that names the
    // position twice is wrong whether or not a book is configured.
    super::node::check_sources(
        params.fen.as_deref(),
        params.moves.as_deref().unwrap_or(&[]),
        params.node.as_ref(),
    )?;
    let Some(book) = eco else {
        return Err(ToolError::new(
            ErrorCode::NotConfigured,
            "no ECO file is configured",
        )
        .with_hint(
            "The names of the openings come from a Scid `.eco` file: set it in the preferences of MyChess (Files > ECO file).",
        ));
    };
    let moves = params.moves.as_deref().unwrap_or(&[]);
    let resolved = super::node::resolve_ref_blocking(
        studies,
        params.fen.as_deref(),
        moves,
        params.node.as_ref(),
    )?;
    let game = game_of_line(&resolved);
    // `classify` is what `identify_opening` (M5-7) calls; the entry itself
    // is needed here, for the moves of the line.
    let Some(found) = book.classify(&game, ClassifyOptions::game()) else {
        return Ok(OpeningIdentification {
            opening: None,
            deviation: None,
        });
    };
    let entry = found.entry();
    let line = book_line(entry.moves());
    let deviation = deviation_of(&line_sans(&game), found.ply);
    Ok(OpeningIdentification {
        opening: Some(IdentifiedOpening {
            code: found.eco(true).to_string(),
            name: entry.name().to_owned(),
            line,
            matched_ply: found.ply,
        }),
        deviation,
    })
}

/// [`identify`] with the book of the host, loaded on the first call that
/// needs it (D4729).
///
/// # Errors
///
/// As [`identify`], plus `io` when the work cannot be run.
pub async fn identify_async(
    ctx: &ToolContext,
    params: &OpeningIdentifyParams,
) -> Result<OpeningIdentification, ToolError> {
    let (ctx, params) = (ctx.clone(), params.clone());
    match tokio::task::spawn_blocking(move || {
        identify(ctx.eco().as_deref(), ctx.studies().as_ref(), &params)
    })
    .await
    {
        Ok(result) => result,
        Err(error) => {
            tracing::warn!(%error, "the opening identification crashed");
            Err(ToolError::new(ErrorCode::Io, "the tool could not be run"))
        }
    }
}
