//! `engine_list` and `engine_analyze` (spec M10-1 6.5; M10-3 section 11).
//!
//! The tools are asynchronous and need a [`ToolContext`]: the allowed
//! engines, the ceilings and the pool of processes. Every limit is checked
//! **before** an engine starts (D5002). Scores are from White's point of view,
//! as `mychess-engine` delivers them, with a second text from the side to move
//! so a model does not have to flip signs (D4722).

use std::fmt::Write as _;
use std::time::Duration;

use mychess_core::{Color, Move, Position};
use mychess_engine::{
    Score as EngineScore, SearchInfo, SearchLimits, SearchPosition, SearchRequest,
};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use tokio::time::Instant;

use super::catalog::clip_summary;
use super::chapter;
use super::context::{AllowedEngine, ToolContext};
use super::error::{ErrorCode, ToolError};
use super::node::{self, NodeRef};
use super::pool::{RawSearch, SearchJob};
use super::position::{self, MAX_FEN_CHARS, Resolved, Status};

/// Name of `engine_list`.
pub const LIST_NAME: &str = "engine_list";
/// Name of `engine_analyze`.
pub const ANALYZE_NAME: &str = "engine_analyze";

/// Description of `engine_list` (at most 600 characters).
pub const LIST_DESCRIPTION: &str = "List the chess engines this tool can use, by name: protocol, which one is the default, whether it is running now, whether its program was found, and its threads and hash. Also returns the limits of engine_analyze (seconds, depth, multipv). Engines are only chosen by name; no tool starts an arbitrary program.";

/// Description of `engine_analyze` (at most 600 characters).
pub const ANALYZE_DESCRIPTION: &str = "Analyze a position with a chess engine. Give a FEN, moves from the start position, or node for a line already in a study. Returns up to multipv lines (default 3), each with a score, the PV in SAN and UCI, and win/draw/loss when the engine gives it. Scores are in pawns from WHITE's point of view; score.side_to_move is the same value from the side to move. Default search 3 s; ask for more only when needed. candidates restricts the search to those moves. insert writes the best lines into that node as variations, with the evaluation and the engine's name. Quote the engine and depth.";

/// The shortest search a call may ask for, in seconds (D5045).
const MIN_SECONDS: f64 = 0.001;

/// Seconds of a search when the call gives neither seconds, depth nor nodes.
pub const DEFAULT_SECONDS: f64 = 3.0;
/// Lines of a search when the call does not say.
pub const DEFAULT_MULTIPV: u8 = 3;
/// Most candidate moves of one call.
pub const MAX_CANDIDATES: usize = 64;
/// The margin added to the time of a search before it is stopped (D5002).
pub const DEADLINE_MARGIN: Duration = Duration::from_secs(2);

/// Arguments of `engine_list` (none).
#[derive(Debug, Clone, Default, PartialEq, Eq, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
// An explicit empty `properties`, which some clients expect of every object schema.
#[schemars(extend("properties" = {}))]
pub struct EngineListParams {}

/// Arguments of `engine_analyze`.
#[derive(Debug, Clone, Default, PartialEq, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct EngineAnalyzeParams {
    /// FEN of the position. Default: the standard start position. `moves` are
    /// played from it.
    pub fen: Option<String>,
    /// Moves (SAN or UCI) played from `fen` or from the start position.
    pub moves: Option<Vec<String>>,
    /// A node of a study chapter, instead of `fen` and `moves`: the position
    /// its line reaches. Excludes `fen` and `moves`, and is the only way to
    /// use `insert`.
    #[serde(default)]
    pub node: Option<NodeRef>,
    /// Write the best lines into that node of the study, as variations.
    /// Only with `node`.
    #[serde(default)]
    pub insert: Option<InsertParams>,
    /// Engine name, as `engine_list` shows it. Default: the default engine.
    pub engine: Option<String>,
    /// Search time in seconds (default 3, at most the limit of
    /// `engine_list`).
    pub seconds: Option<f64>,
    /// Search depth in plies (at most 40).
    pub depth: Option<u64>,
    /// Search this many nodes (at most 1000000000).
    pub nodes: Option<u64>,
    /// Number of lines, 1 to 5 (default 3).
    pub multipv: Option<u64>,
    /// Restrict the search to these moves (SAN or UCI).
    pub candidates: Option<Vec<String>>,
}

/// Lines `insert` writes when the call does not say.
pub const DEFAULT_INSERT_LINES: u32 = 1;
/// Plies of a line `insert` writes when the call does not say.
pub const DEFAULT_INSERT_PLIES: u32 = 12;
/// Longest line `insert` writes (D4723).
pub const MAX_INSERT_PLIES: u32 = 40;

/// Arguments of `engine_analyze.insert` (D4723).
#[derive(Debug, Clone, Default, PartialEq, Eq, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct InsertParams {
    /// How many of the best lines to write, from 1 to `multipv`
    /// (default 1).
    #[serde(default)]
    pub lines: Option<u32>,
    /// Where to cut each line, in plies, 1 to 40 (default 12).
    #[serde(default)]
    pub max_plies: Option<u32>,
    /// The revision the study had when it was read.
    #[serde(default)]
    pub expected_revision: Option<String>,
}

/// What `insert` wrote.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct Inserted {
    /// The path of the last move of each line written, in canonical SAN.
    pub paths: Vec<Vec<String>>,
    /// The revision of the study after the write.
    pub revision: String,
    /// How many nodes the call created.
    pub created: u32,
}

/// One engine of `engine_list`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct EngineInfo {
    /// The name to give to `engine_analyze`.
    pub name: String,
    /// `"uci"` or `"xboard"`.
    pub protocol: String,
    /// Whether it is the engine used when none is named.
    pub default: bool,
    /// Whether its process is running now.
    pub running: bool,
    /// Whether its program was found on disk.
    pub available: bool,
    /// Threads it will use (the saved setting, limited by the ceiling).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub threads: Option<u32>,
    /// Hash in MiB (the saved setting, limited by the ceiling).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub hash_mb: Option<u32>,
}

/// The limits of `engine_analyze`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[allow(clippy::struct_field_names)] // the `max_` prefix is the meaning
pub struct AnalyzeLimits {
    /// Longest search in seconds.
    pub max_seconds: u32,
    /// Deepest search in plies.
    pub max_depth: u32,
    /// Most lines.
    pub max_multipv: u32,
}

/// Result of `engine_list`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct EngineListing {
    /// The engines, in the order of the configuration.
    pub engines: Vec<EngineInfo>,
    /// The limits of `engine_analyze`.
    pub limits: AnalyzeLimits,
}

/// An evaluation.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct Score {
    /// Centipawns, from White's point of view.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cp: Option<i32>,
    /// Mate in this many moves; positive: White mates, negative: Black mates.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub mate: Option<i32>,
    /// `+0.35`, `-1.20`, `#3`, `#-2`: from White's point of view.
    pub text: String,
    /// The same value from the point of view of the side to move.
    pub side_to_move: String,
}

/// Win/draw/loss expectation in per mille, from White's point of view.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct Wdl {
    /// White wins.
    pub win: u16,
    /// Draw.
    pub draw: u16,
    /// Black wins.
    pub loss: u16,
}

/// One line of the analysis.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct AnalysisLine {
    /// 1 is the best line.
    pub rank: u32,
    /// The evaluation.
    pub score: Score,
    /// Win/draw/loss, when the engine gives it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub wdl: Option<Wdl>,
    /// The principal variation in SAN (validated).
    pub pv_san: Vec<String>,
    /// The same moves in UCI.
    pub pv_uci: Vec<String>,
}

/// Which engine answered.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct EngineRef {
    /// The name the engine announced.
    pub name: String,
    /// The name in the list (what `engine` takes).
    pub id: String,
}

/// Result of `engine_analyze`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct EngineAnalysis {
    /// The engine.
    pub engine: EngineRef,
    /// The position searched.
    pub fen: String,
    /// How the position stands; a finished game is not searched.
    pub status: Status,
    /// Depth of the lines.
    pub depth: u32,
    /// Selective depth, when reported.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub seldepth: Option<u32>,
    /// Nodes searched.
    pub nodes: u64,
    /// Time spent in milliseconds.
    pub time_ms: u64,
    /// The search was stopped by the deadline before it ended by itself.
    pub partial: bool,
    /// The lines, best first; empty for a finished game.
    pub lines: Vec<AnalysisLine>,
    /// What `insert` wrote, when it was asked for.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub inserted: Option<Inserted>,
}

fn limit(message: String, hint: &str) -> ToolError {
    ToolError::new(ErrorCode::LimitExceeded, message).with_hint(hint.to_owned())
}

fn invalid(message: &str) -> ToolError {
    ToolError::new(ErrorCode::InvalidArguments, message)
}

/// The text of a score from White's point of view: `+0.35`, `-1.20`, `#3`.
fn score_text(score: EngineScore) -> String {
    match score {
        EngineScore::Cp(cp) => {
            let abs = i64::from(cp).abs();
            let sign = if cp < 0 { '-' } else { '+' };
            format!("{sign}{}.{:02}", abs / 100, abs % 100)
        }
        EngineScore::Mate(n) => format!("#{n}"),
    }
}

fn negated(score: EngineScore) -> EngineScore {
    match score {
        EngineScore::Cp(cp) => EngineScore::Cp(cp.saturating_neg()),
        EngineScore::Mate(n) => EngineScore::Mate(n.saturating_neg()),
    }
}

pub(super) fn view_of(score: EngineScore, side: Color) -> Score {
    let (cp, mate) = match score {
        EngineScore::Mate(n) => (None, Some(n)),
        EngineScore::Cp(cp) => (Some(cp), None),
    };
    let own = if side == Color::Black {
        negated(score)
    } else {
        score
    };
    Score {
        cp,
        mate,
        text: score_text(score),
        side_to_move: score_text(own),
    }
}

/// Validated numbers of a call.
struct Plan {
    seconds: Option<f64>,
    depth: Option<u32>,
    nodes: Option<u64>,
    multipv: u8,
    /// The most time the call may take, for the deadline.
    cap_seconds: f64,
}

fn plan(params: &EngineAnalyzeParams, ctx: &ToolContext) -> Result<Plan, ToolError> {
    let limits = ctx.limits();
    let max_seconds = f64::from(limits.max_seconds);
    if let Some(s) = params.seconds
        && (!s.is_finite() || s <= 0.0)
    {
        return Err(invalid("`seconds` must be a positive number."));
    }
    // Below a millisecond the search would be `movetime 0` (D5045).
    if let Some(s) = params.seconds
        && s < MIN_SECONDS
    {
        return Err(invalid(&format!(
            "`seconds` must be at least {MIN_SECONDS} (one millisecond)."
        )));
    }
    if let Some(s) = params.seconds
        && s > max_seconds
    {
        return Err(limit(
            format!("`seconds` {s} is above the limit of {max_seconds} s per search"),
            "Ask for a shorter search, or run several short ones.",
        ));
    }
    let depth = match params.depth {
        None => None,
        Some(0) => return Err(invalid("`depth` must be at least 1.")),
        Some(d) if d > u64::from(limits.max_depth) => {
            return Err(limit(
                format!("`depth` {d} is above the limit of {}", limits.max_depth),
                "Use a smaller depth or give `seconds` instead.",
            ));
        }
        Some(d) => u32::try_from(d).ok(),
    };
    let nodes = match params.nodes {
        None => None,
        Some(0) => return Err(invalid("`nodes` must be at least 1.")),
        Some(n) if n > limits.max_nodes => {
            return Err(limit(
                format!("`nodes` {n} is above the limit of {}", limits.max_nodes),
                "Use fewer nodes or give `seconds` instead.",
            ));
        }
        Some(n) => Some(n),
    };
    let multipv = match params.multipv {
        None => DEFAULT_MULTIPV.min(limits.max_multipv),
        Some(0) => return Err(invalid("`multipv` must be at least 1.")),
        Some(n) if n > u64::from(limits.max_multipv) => {
            return Err(limit(
                format!("`multipv` {n} is above the limit of {}", limits.max_multipv),
                "Ask for fewer lines.",
            ));
        }
        Some(n) => u8::try_from(n).unwrap_or(limits.max_multipv),
    };
    // Depth or nodes without seconds search until they end, within the
    // ceiling; with nothing at all the search is the default 3 s.
    let seconds = match (params.seconds, depth, nodes) {
        (Some(s), _, _) => Some(s),
        (None, None, None) => Some(DEFAULT_SECONDS.min(max_seconds)),
        _ => None,
    };
    Ok(Plan {
        seconds,
        depth,
        nodes,
        multipv,
        cap_seconds: seconds.unwrap_or(max_seconds),
    })
}

/// The candidate moves of a call, checked against the ceiling (D4721).
fn read_candidates(pos: &Position, candidates: Option<&[String]>) -> Result<Vec<Move>, ToolError> {
    match candidates {
        None => Ok(Vec::new()),
        Some([]) => Err(invalid(
            "`candidates` is empty; leave it out to search every move.",
        )),
        Some(list) if list.len() > MAX_CANDIDATES => Err(limit(
            format!(
                "{} candidates given; the limit is {MAX_CANDIDATES}",
                list.len()
            ),
            "Name fewer moves.",
        )),
        Some(list) => position::read_candidates(pos, list),
    }
}

/// The answer of a position the rules already decided: no engine is started
/// and `lines` is empty.
fn finished_game(allowed: &AllowedEngine, resolved: &Resolved) -> Option<EngineAnalysis> {
    if !matches!(
        resolved.status,
        Status::Checkmate | Status::Stalemate | Status::InsufficientMaterial
    ) {
        return None;
    }
    Some(EngineAnalysis {
        engine: EngineRef {
            name: allowed.name().to_owned(),
            id: allowed.name().to_owned(),
        },
        fen: resolved.pos.fen(),
        status: resolved.status,
        depth: 0,
        seldepth: None,
        nodes: 0,
        time_ms: 0,
        partial: false,
        lines: Vec::new(),
        inserted: None,
    })
}

/// The validated `insert` of a call: where to write and how much.
struct InsertPlan {
    node: NodeRef,
    lines: u32,
    max_plies: u32,
    expected_revision: Option<String>,
}

/// Checks `insert` before the engine starts (D5002): a write that cannot
/// happen must not cost a search.
fn insert_plan(
    ctx: &ToolContext,
    params: &EngineAnalyzeParams,
    plan: &Plan,
) -> Result<Option<InsertPlan>, ToolError> {
    let Some(insert) = &params.insert else {
        return Ok(None);
    };
    if ctx.read_only() {
        return Err(ToolError::new(
            ErrorCode::ReadOnly,
            "This server is read-only, so `insert` cannot write into a study.",
        )
        .with_hint("Drop insert to read the lines, or start the server without --read-only."));
    }
    let Some(node) = &params.node else {
        return Err(
            invalid("`insert` writes into a study, so it needs `node` to say where.").with_hint(
                "Give node with study_id, chapter and path, or drop insert to only read the lines."
                    .to_owned(),
            ),
        );
    };
    let lines = match insert.lines {
        None => DEFAULT_INSERT_LINES.min(u32::from(plan.multipv)),
        Some(0) => return Err(invalid("`insert.lines` must be at least 1.")),
        Some(n) if n > u32::from(plan.multipv) => {
            return Err(invalid(&format!(
                "`insert.lines` {n} is more than the {} line(s) the search returns.",
                plan.multipv
            ))
            .with_hint("Raise multipv, or write fewer lines.".to_owned()));
        }
        Some(n) => n,
    };
    let max_plies = match insert.max_plies {
        None => DEFAULT_INSERT_PLIES,
        Some(0) => return Err(invalid("`insert.max_plies` must be at least 1.")),
        Some(n) if n > MAX_INSERT_PLIES => {
            return Err(limit(
                format!("`insert.max_plies` {n} is above the limit of {MAX_INSERT_PLIES}"),
                "Cut the line shorter.",
            ));
        }
        Some(n) => n,
    };
    Ok(Some(InsertPlan {
        node: node.clone(),
        lines,
        max_plies,
        expected_revision: insert.expected_revision.clone(),
    }))
}

/// The lines of an analysis, cut and dressed for the study (D4723).
fn engine_lines(analysis: &EngineAnalysis, plan: &InsertPlan) -> Vec<chapter::EngineLine> {
    // The format document writes provenance as "Stockfish 18, depth 24."
    let provenance = format!("{}, depth {}.", analysis.engine.name, analysis.depth);
    analysis
        .lines
        .iter()
        .take(plan.lines as usize)
        .filter(|line| !line.pv_san.is_empty())
        .map(|line| chapter::EngineLine {
            moves: line
                .pv_san
                .iter()
                .take(plan.max_plies as usize)
                .cloned()
                .collect(),
            eval: format!("[%eval {}]", eval_value(&line.score)),
            provenance: provenance.clone(),
        })
        .collect()
}

/// The value of an `[%eval ...]` command: pawns, or `#n` for a mate, as
/// `mychess-core` reads it back.
fn eval_value(score: &Score) -> String {
    match (score.mate, score.cp) {
        (Some(mate), _) => format!("#{mate}"),
        (None, Some(cp)) => {
            let sign = if cp < 0 { "-" } else { "" };
            let abs = i64::from(cp).abs();
            format!("{sign}{}.{:02}", abs / 100, abs % 100)
        }
        (None, None) => "0.00".to_owned(),
    }
}

/// The SAN and UCI of a line, played from `pos`.
fn convert_pv(pos: &Position, pv: &[Move]) -> (Vec<String>, Vec<String>) {
    let mut pos = pos.clone();
    let mut san = Vec::with_capacity(pv.len());
    let mut uci = Vec::with_capacity(pv.len());
    for &mv in pv {
        let Ok(text) = pos.san(mv) else { break };
        let coordinate = pos.uci(mv);
        if pos.play(mv).is_err() {
            break;
        }
        san.push(text);
        uci.push(coordinate);
    }
    (san, uci)
}

fn analysis_of(
    allowed: &AllowedEngine,
    pos: &Position,
    status: Status,
    raw: &RawSearch,
) -> EngineAnalysis {
    let side = pos.turn();
    let mut lines = Vec::new();
    let mut ordered: Vec<&SearchInfo> = raw.infos.iter().collect();
    ordered.sort_by_key(|info| info.multipv);
    for (index, info) in ordered.into_iter().enumerate() {
        let Some((score, _)) = info.score else {
            continue;
        };
        let (pv_san, pv_uci) = convert_pv(pos, &info.pv);
        lines.push(AnalysisLine {
            rank: u32::try_from(index + 1).unwrap_or(u32::MAX),
            score: view_of(score, side),
            wdl: info.wdl.map(|w| Wdl {
                win: w.win,
                draw: w.draw,
                loss: w.loss,
            }),
            pv_san,
            pv_uci,
        });
    }
    let depth = raw.infos.iter().filter_map(|i| i.depth).min().unwrap_or(0);
    let name = if raw.engine_name.trim().is_empty() {
        allowed.name().to_owned()
    } else {
        raw.engine_name.clone()
    };
    EngineAnalysis {
        engine: EngineRef {
            name,
            id: allowed.name().to_owned(),
        },
        fen: pos.fen(),
        status,
        depth,
        seldepth: raw.infos.iter().filter_map(|i| i.seldepth).max(),
        nodes: raw.infos.iter().filter_map(|i| i.nodes).max().unwrap_or(0),
        time_ms: raw
            .infos
            .iter()
            .filter_map(|i| i.time_ms)
            .max()
            .unwrap_or(0),
        partial: raw.partial,
        lines,
        inserted: None,
    }
}

/// `engine_list`.
#[must_use]
pub fn list(ctx: &ToolContext) -> EngineListing {
    let limits = ctx.limits();
    let default = ctx.default_name();
    let engines = ctx
        .engines()
        .iter()
        .map(|engine| EngineInfo {
            name: engine.name().to_owned(),
            protocol: engine.protocol_name().to_owned(),
            default: default.is_some_and(|d| d == engine.name()),
            running: ctx.pool().is_running(engine.name()),
            available: engine.available(),
            threads: engine.effective_option("Threads", limits.max_threads),
            hash_mb: engine.effective_option("Hash", limits.max_hash_mb),
        })
        .collect();
    EngineListing {
        engines,
        limits: AnalyzeLimits {
            max_seconds: limits.max_seconds,
            max_depth: limits.max_depth,
            max_multipv: u32::from(limits.max_multipv),
        },
    }
}

/// `engine_analyze`.
///
/// Dropping the returned future stops the search and leaves the pool usable
/// (D5004).
///
/// # Errors
///
/// `invalid_arguments`, `limit_exceeded`, `invalid_position`, `illegal_move`
/// before anything starts; `engine_unavailable` for an unknown or broken
/// engine; `engine_failed` when it dies or reports nothing; `busy` when the
/// queue or the limit of running engines does not let the call in time.
pub async fn analyze(
    ctx: &ToolContext,
    params: &EngineAnalyzeParams,
) -> Result<EngineAnalysis, ToolError> {
    let started = Instant::now();
    let plan = plan(params, ctx)?;
    if params
        .fen
        .as_deref()
        .is_some_and(|f| f.chars().count() > MAX_FEN_CHARS)
    {
        return Err(ToolError::new(
            ErrorCode::LimitExceeded,
            format!("the FEN is longer than {MAX_FEN_CHARS} characters"),
        ));
    }
    // The whole write is checked before the engine is even picked (D5002):
    // a read-only server or a malformed `insert` is the real problem, and
    // the model has to hear that instead of "no engine is configured".
    let insert = insert_plan(ctx, params, &plan)?;
    let allowed = ctx.pick(params.engine.as_deref())?;
    let resolved = node::resolve_ref(
        ctx,
        params.fen.as_deref(),
        params.moves.as_deref().unwrap_or(&[]),
        params.node.as_ref(),
    )
    .await?;
    let candidates = read_candidates(&resolved.pos, params.candidates.as_deref())?;
    if let Some(finished) = finished_game(allowed, &resolved) {
        // Nothing to search: answered without starting an engine.
        return Ok(finished);
    }
    if !allowed.available() {
        return Err(ToolError::new(
            ErrorCode::EngineUnavailable,
            format!(
                "The program of the engine `{}` was not found.",
                allowed.name()
            ),
        )
        .with_hint(format!("Use another engine: {}.", ctx.names().join(", "))));
    }
    let root_moves = if candidates.is_empty() {
        resolved.pos.legal_moves().len()
    } else {
        candidates.len()
    };
    let request = SearchRequest {
        position: SearchPosition {
            start: resolved.start.clone(),
            moves: resolved.moves.clone(),
        },
        limits: SearchLimits {
            depth: plan.depth,
            nodes: plan.nodes,
            movetime: plan.seconds.map(Duration::from_secs_f64),
            ..SearchLimits::default()
        },
        search_moves: candidates,
        ponder: false,
        tag: 0,
    };
    let job = SearchJob {
        request,
        multipv: plan.multipv,
        expected_lines: root_moves.min(usize::from(plan.multipv)),
        deadline: started + Duration::from_secs_f64(plan.cap_seconds) + DEADLINE_MARGIN,
    };
    let config = allowed.effective_config(ctx.limits());
    let raw = ctx.pool().search(allowed.name(), &config, job).await?;
    let mut analysis = analysis_of(allowed, &resolved.pos, resolved.status, &raw);
    if let Some(insert) = insert {
        analysis.inserted = Some(write_lines(ctx, &analysis, &insert).await?);
    }
    Ok(analysis)
}

/// Writes the lines of an analysis into the study node `insert` names.
async fn write_lines(
    ctx: &ToolContext,
    analysis: &EngineAnalysis,
    insert: &InsertPlan,
) -> Result<Inserted, ToolError> {
    let lines = engine_lines(analysis, insert);
    let store = ctx.studies().ok_or_else(|| {
        ToolError::new(
            ErrorCode::NotConfigured,
            "This host has no studies folder, so insert cannot write.",
        )
        .with_hint("Drop insert, or set the MyChess folder.")
    })?;
    let node = insert.node.clone();
    let expected = insert.expected_revision.clone();
    let written = chapter::blocking(move || {
        chapter::insert_engine_lines(
            &store,
            &node.study_id,
            node.chapter,
            &node.path,
            &lines,
            expected.as_deref(),
        )
    })
    .await?;
    Ok(Inserted {
        paths: written.paths,
        revision: written.revision,
        created: written.created,
    })
}

impl EngineListing {
    /// A text summary for clients that ignore `structuredContent`.
    #[must_use]
    pub fn summary(&self) -> String {
        if self.engines.is_empty() {
            return "No engine is configured. The user can add one in MyChess.".to_owned();
        }
        let mut out = String::from("Engines:");
        for e in &self.engines {
            let _ = write!(
                out,
                " {}{} [{}{}{}];",
                e.name,
                if e.default { " (default)" } else { "" },
                e.protocol,
                if e.running { ", running" } else { "" },
                if e.available { "" } else { ", NOT FOUND" },
            );
        }
        let _ = write!(
            out,
            " limits: {} s, depth {}, multipv {}.",
            self.limits.max_seconds, self.limits.max_depth, self.limits.max_multipv
        );
        clip_summary(out)
    }
}

impl EngineAnalysis {
    /// A text summary (at most 2 KiB) for clients that ignore
    /// `structuredContent`.
    #[must_use]
    pub fn summary(&self) -> String {
        let mut out = String::new();
        if self.lines.is_empty() {
            let _ = write!(
                out,
                "{}: no analysis; status {}.",
                self.engine.name,
                self.status.text()
            );
            return out;
        }
        let _ = write!(
            out,
            "{} depth {}, {} ms{}. Scores are from White's point of view.",
            self.engine.name,
            self.depth,
            self.time_ms,
            if self.partial {
                " (stopped at the deadline)"
            } else {
                ""
            },
        );
        for line in &self.lines {
            let _ = write!(
                out,
                "\n{}. {} (side to move {}): {}",
                line.rank,
                line.score.text,
                line.score.side_to_move,
                line.pv_san.join(" ")
            );
        }
        clip_summary(out)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn score_texts_follow_the_spec() {
        assert_eq!(score_text(EngineScore::Cp(35)), "+0.35");
        assert_eq!(score_text(EngineScore::Cp(-120)), "-1.20");
        assert_eq!(score_text(EngineScore::Cp(0)), "+0.00");
        assert_eq!(score_text(EngineScore::Mate(3)), "#3");
        assert_eq!(score_text(EngineScore::Mate(-2)), "#-2");
    }

    #[test]
    fn the_side_to_move_text_flips_for_black() {
        let white = view_of(EngineScore::Cp(50), Color::White);
        assert_eq!(
            (white.text.as_str(), white.side_to_move.as_str()),
            ("+0.50", "+0.50")
        );
        let black = view_of(EngineScore::Cp(50), Color::Black);
        assert_eq!(
            (black.text.as_str(), black.side_to_move.as_str()),
            ("+0.50", "-0.50")
        );
        let mate = view_of(EngineScore::Mate(2), Color::Black);
        assert_eq!(
            (
                mate.mate,
                mate.cp,
                mate.text.as_str(),
                mate.side_to_move.as_str()
            ),
            (Some(2), None, "#2", "#-2")
        );
    }

    #[test]
    fn descriptions_fit_the_limit() {
        for text in [LIST_DESCRIPTION, ANALYZE_DESCRIPTION] {
            assert!(text.chars().count() <= super::super::MAX_DESCRIPTION_CHARS);
        }
    }
}
