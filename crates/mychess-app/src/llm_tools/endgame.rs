//! The endgame tool: `endgame_probe`, the Syzygy tablebases of the host
//! (spec `m10-1-servidor-mcp` section 6.6, D4730 and D4803).
//!
//! The tables themselves are `mychess-tablebase` (M8-8); this module only
//! turns a report into the shape the model reads. Syzygy has no distance to
//! mate: the answer carries DTZ, and the description says so, because a
//! model that reads "dtz: 12" as "mate in 12" would state a falsehood.

use std::fmt::Write as _;

use mychess_core::Position;
use mychess_tablebase::{
    Evaluation, MoveEntry, PositionReport, Source, TablebaseError, check_applicable,
};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use super::catalog::clip_summary;
use super::context::ToolContext;
use super::error::{ErrorCode, ToolError};
use super::node::NodeRef;

/// Name of `endgame_probe`.
pub const PROBE_NAME: &str = "endgame_probe";

/// Description of `endgame_probe` (at most 600 characters).
pub const PROBE_DESCRIPTION: &str = "Look an endgame up in the Syzygy tablebases: the theoretical result of the position (win, draw, loss, and the cursed or blessed kinds the 50-move rule creates) and of every legal move, best first. Give the position as a FEN, as moves, or as a study node, as position_describe takes it. dtz is the distance to the next capture or pawn move in half moves, NOT a distance to mate: never call it \"mate in N\". online asks the Lichess tablebase, and only works when the user allowed the network.";

/// Where the answer came from, as the answer writes it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum ProbeSource {
    /// Syzygy files on the user's computer.
    Local,
    /// The Lichess online tablebase.
    Online,
}

impl From<Source> for ProbeSource {
    fn from(source: Source) -> ProbeSource {
        match source {
            Source::Online => ProbeSource::Online,
            // `Source` is non-exhaustive; anything else came from the files.
            _ => ProbeSource::Local,
        }
    }
}

/// Arguments of `endgame_probe`.
#[derive(Debug, Clone, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct EndgameProbeParams {
    /// FEN of the position (X-FEN and Shredder-FEN accepted). Default: the
    /// standard start position, which no tablebase covers. `moves` are
    /// played from it.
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
    /// Ask the Lichess online tablebase instead of the local files. Only
    /// works when the user allowed the network.
    #[serde(default)]
    pub online: Option<bool>,
}

/// The result of a position or of a move.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, JsonSchema)]
pub struct ProbeResult {
    /// `win`, `maybe-win`, `cursed-win`, `draw`, `blessed-loss`,
    /// `maybe-loss`, `loss` or `unknown`, for the side to move.
    pub category: &'static str,
    /// Half moves to the next capture or pawn move with best play, when the
    /// tables carry it. It is **not** a distance to mate.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub dtz: Option<i32>,
    /// Whether `dtz` may be one half move off (the Syzygy tables round it).
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub dtz_rounded: bool,
    /// Half moves to mate, only for the positions the online tablebase
    /// carries it for. Syzygy itself has no distance to mate.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub dtm: Option<i32>,
}

impl From<Evaluation> for ProbeResult {
    fn from(evaluation: Evaluation) -> ProbeResult {
        ProbeResult {
            category: evaluation.category.as_str(),
            dtz: evaluation.dtz,
            dtz_rounded: evaluation.dtz_rounded,
            dtm: evaluation.dtm,
        }
    }
}

/// One legal move of the position.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, JsonSchema)]
pub struct ProbeMove {
    /// The move in SAN.
    pub san: String,
    /// Its result, for the side that plays it.
    pub result: ProbeResult,
    /// The move captures or moves a pawn, which resets the 50-move clock
    /// and starts a new tablebase.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub zeroing: bool,
    /// The move mates.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub checkmate: bool,
    /// The move stalemates.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub stalemate: bool,
}

impl From<&MoveEntry> for ProbeMove {
    fn from(entry: &MoveEntry) -> ProbeMove {
        ProbeMove {
            san: entry.san.clone(),
            result: entry.evaluation.into(),
            zeroing: entry.zeroing,
            checkmate: entry.checkmate,
            stalemate: entry.stalemate,
        }
    }
}

/// What `endgame_probe` answers.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, JsonSchema)]
pub struct EndgameReport {
    /// The position that was looked up.
    pub fen: String,
    /// Pieces on the board, kings included.
    pub pieces: u8,
    /// Where the answer came from.
    pub source: ProbeSource,
    /// The result for the side to move.
    pub result: ProbeResult,
    /// Every legal move, best for the side to move first.
    pub moves: Vec<ProbeMove>,
    /// Whether every legal move came with a result. When it did not, no
    /// move is recommended: the best one may be among the missing.
    pub complete: bool,
}

impl EndgameReport {
    /// A short text for the model.
    #[must_use]
    pub fn summary(&self) -> String {
        let mut text = format!(
            "{} for the side to move ({} pieces, {}).",
            self.result.category,
            self.pieces,
            match self.source {
                ProbeSource::Local => "local Syzygy",
                ProbeSource::Online => "Lichess tablebase",
            }
        );
        if let Some(dtz) = self.result.dtz {
            let _ = write!(text, " DTZ {dtz} half moves (not a mate distance).");
        }
        for mv in self.moves.iter().take(5) {
            let _ = write!(text, " {}: {}", mv.san, mv.result.category);
            if let Some(dtz) = mv.result.dtz {
                let _ = write!(text, " (dtz {dtz})");
            }
            text.push('.');
        }
        if !self.complete {
            text.push_str(" The source left some moves out, so none is recommended.");
        }
        clip_summary(text)
    }
}

/// The report of a lookup, as the answer.
fn report_of(position: &Position, report: &PositionReport) -> EndgameReport {
    EndgameReport {
        fen: position.fen(),
        pieces: report.pieces,
        source: report.source.into(),
        result: report.evaluation.into(),
        moves: report.moves.iter().map(ProbeMove::from).collect(),
        complete: report.complete,
    }
}

/// The tool error of a lookup that could not be answered.
fn probe_error(error: &TablebaseError) -> ToolError {
    match error {
        TablebaseError::TooManyPieces { pieces, max } => ToolError::new(
            ErrorCode::NotAvailable,
            format!("the position has {pieces} pieces and the tables cover {max}"),
        )
        .with_hint("Analyse it with engine_analyze instead."),
        TablebaseError::Network(_)
        | TablebaseError::Timeout
        | TablebaseError::Server(_)
        | TablebaseError::Protocol(_) => ToolError::new(
            ErrorCode::NotAvailable,
            "the online tablebase could not be reached",
        )
        .with_hint("Try again, or use the local Syzygy files (online: false)."),
        TablebaseError::RateLimited { .. } => ToolError::new(
            ErrorCode::Busy,
            "the online tablebase is rate limiting the requests",
        )
        .with_hint("Wait a moment before asking again."),
        TablebaseError::NotFound
        | TablebaseError::NoTables
        | TablebaseError::MissingTable { .. } => ToolError::new(
            ErrorCode::NotAvailable,
            "this endgame is not in the tables that are available",
        )
        .with_hint("Analyse it with engine_analyze instead."),
        TablebaseError::TooFewPieces { .. } => ToolError::new(
            ErrorCode::NotAvailable,
            "the position has fewer pieces than a legal one",
        ),
        TablebaseError::Castling => ToolError::new(
            ErrorCode::NotAvailable,
            "the tables do not cover a position with castling rights",
        )
        .with_hint("Syzygy assumes no side can castle."),
        other => {
            tracing::warn!(error = %other, "a tablebase lookup of a tool failed");
            ToolError::new(ErrorCode::Io, "the tablebase could not be read")
                .with_hint("The Syzygy files may be missing or damaged.")
        }
    }
}

/// The error of a host that has no tables of the kind the call asked for.
fn not_configured(online: bool) -> ToolError {
    if online {
        ToolError::new(
            ErrorCode::NotAvailable,
            "the online tablebase is not allowed",
        )
        .with_hint("The user allows it with --allow-network on the server, or by turning the online tablebase on in MyChess (Preferences > Tablebases); the local Syzygy files work without it.")
    } else {
        ToolError::new(ErrorCode::NotConfigured, "no Syzygy tables are configured")
            .with_hint(
                "The user points MyChess at a folder of Syzygy files (Preferences > Tablebases) or starts the server with --syzygy-dir.",
            )
    }
}

/// Runs `endgame_probe` (spec section 6.6).
///
/// # Errors
///
/// `invalid_position`, `illegal_move` or `limit_exceeded` for the position
/// itself, `not_configured` when the host has no local tables,
/// `not_available` for a position with more pieces than the tables cover,
/// for an online lookup the user did not allow and for a server that cannot
/// be reached, and `io` when the tables cannot be read.
pub async fn probe(
    ctx: &ToolContext,
    params: &EndgameProbeParams,
) -> Result<EndgameReport, ToolError> {
    let moves = params.moves.as_deref().unwrap_or(&[]);
    let resolved =
        super::node::resolve_ref(ctx, params.fen.as_deref(), moves, params.node.as_ref()).await?;
    let position = resolved.pos;
    let online = params.online.unwrap_or(false);
    if online {
        let Some(source) = ctx.online_tablebase() else {
            return Err(not_configured(true));
        };
        let report = source
            .probe(&position)
            .await
            .map_err(|error| probe_error(&error))?;
        return Ok(report_of(&position, &report));
    }
    let Some(handle) = ctx.tablebase() else {
        return Err(not_configured(false));
    };
    // Opening the folders reads files, and so does the lookup: both go to a
    // blocking thread, never to a worker of the runtime.
    let moved = position.clone();
    let found = tokio::task::spawn_blocking(move || {
        let Some(tables) = handle.tables() else {
            return Err(not_configured(false));
        };
        // The ceiling is checked before any table is read, so a middlegame
        // position costs nothing.
        check_applicable(&moved, tables.max_pieces()).map_err(|error| probe_error(&error))?;
        tables.probe(&moved).map_err(|error| probe_error(&error))
    })
    .await;
    match found {
        Ok(Ok(report)) => Ok(report_of(&position, &report)),
        Ok(Err(error)) => Err(error),
        Err(error) => {
            tracing::warn!(%error, "the tablebase lookup crashed");
            Err(ToolError::new(ErrorCode::Io, "the tool could not be run"))
        }
    }
}

#[cfg(test)]
mod tests {
    use mychess_tablebase::Category;

    use super::*;

    /// The categories are what the model reads, so they go out as the
    /// tablebase crate writes them, without spaces.
    #[test]
    fn every_category_keeps_the_name_of_the_crate() {
        for category in [
            Category::Win,
            Category::MaybeWin,
            Category::CursedWin,
            Category::Draw,
            Category::BlessedLoss,
            Category::MaybeLoss,
            Category::Loss,
            Category::Unknown,
        ] {
            let result = ProbeResult::from(Evaluation::of(category));
            assert_eq!(result.category, category.as_str());
            assert!(!result.category.is_empty() && !result.category.contains(' '));
        }
    }

    /// Syzygy has no distance to mate (D2554): the description has to say
    /// that, or the model will read `dtz` as a mate distance.
    #[test]
    fn the_description_warns_that_dtz_is_not_a_mate_distance() {
        assert!(PROBE_DESCRIPTION.contains("NOT a distance to mate"));
        assert!(PROBE_DESCRIPTION.chars().count() <= super::super::catalog::MAX_DESCRIPTION_CHARS);
    }
}
