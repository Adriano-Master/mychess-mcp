//! `position_describe` and `moves_validate` (spec 6.3).

use std::fmt::Write as _;

use mychess_core::tactics::{self, GamePhase};
use mychess_core::{
    Color, FenError, File, GameEnd, Move, Piece, Position, Rank, Role, SanError, SanMode,
    SanWarning, Square, UciError, ZobristHash,
};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::json;

use super::error::{CallError, ErrorCode, ToolError};
use super::movetext::{MAX_MOVETEXT_CHARS, read_main_line};
use super::{clip_chars, clip_summary};

/// Name of `position_describe`.
pub const DESCRIBE_NAME: &str = "position_describe";
/// Name of `moves_validate`.
pub const VALIDATE_NAME: &str = "moves_validate";

/// Description of `position_describe` (at most 600 characters, D4735).
pub const DESCRIBE_DESCRIPTION: &str = "Describe a chess position with verifiable facts: side to move, status (mate, stalemate, draw rules), all legal moves in SAN, an ASCII board, material balance in pawns (P1 N3 B3 R5 Q9) and game phase. Give a FEN, moves from the start position, or node for a line already in a study. detail=\"full\" adds pawn structure and tactical motifs (pins, skewers, forks, discovered attacks, hanging pieces); it counts as evaluation help and is locked during an online game. Use it before making claims about a position.";

/// Description of `moves_validate` (at most 600 characters, D4735).
pub const VALIDATE_DESCRIPTION: &str = "Check chess moves before using them. Give a list of moves (SAN or UCI) or PGN movetext like \"1.e4 e5 2.Nf3\", optionally from a FEN (default: the start position). Returns each move in canonical SAN and UCI with the FEN after it. An invalid move is not an error: valid=false, with its index, the reason and all legal moves at that point. Tolerant by default (0-0, e8Q, Nbd7); strict=true requires canonical SAN. At most 1000 moves; null moves are refused.";

/// Most moves read in one call (D4715).
pub const MAX_MOVES: usize = 1000;

/// Most characters of one move token echoed back.
const MAX_ECHO_CHARS: usize = 64;

/// How much `position_describe` reports.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum Detail {
    /// Facts only (default). Free of the online-game lock.
    #[default]
    Basic,
    /// Adds pawn structure and tactical motifs (counts as evaluation help).
    Full,
}

/// Arguments of `position_describe`.
#[derive(Debug, Clone, Default, PartialEq, Eq, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct PositionDescribeParams {
    /// FEN of the position (X-FEN and Shredder-FEN accepted). Default: the
    /// standard start position. `moves` are played from it.
    pub fen: Option<String>,
    /// Moves (SAN or UCI, tolerant) played from `fen` or from the start
    /// position, up to 1000. Needed for repetition detection.
    pub moves: Option<Vec<String>>,
    /// A node of a study chapter, instead of `fen` and `moves`: the position
    /// its line reaches. Excludes `fen` and `moves`.
    #[serde(default)]
    pub node: Option<super::node::NodeRef>,
    /// "basic" (default) or "full" (structure and tactical motifs).
    pub detail: Option<Detail>,
}

/// Arguments of `moves_validate`.
#[derive(Debug, Clone, Default, PartialEq, Eq, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct MovesValidateParams {
    /// FEN to start from. Default: the standard start position.
    pub fen: Option<String>,
    /// Moves in SAN or UCI (up to 1000). Give exactly one of `moves` and
    /// `movetext`.
    pub moves: Option<Vec<String>>,
    /// PGN movetext such as "1.e4 e5 2.Nf3". Only the main line is read;
    /// comments, NAGs and variations are ignored with a warning.
    pub movetext: Option<String>,
    /// Require canonical SAN (default false: tolerant, accepts 0-0, e8Q, UCI).
    pub strict: Option<bool>,
}

/// A side of the board.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum Side {
    /// White.
    White,
    /// Black.
    Black,
}

impl From<Color> for Side {
    fn from(color: Color) -> Self {
        match color {
            Color::White => Side::White,
            Color::Black => Side::Black,
        }
    }
}

/// How the position stands by the rules.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum Status {
    /// The game goes on.
    Ongoing,
    /// The side to move is mated.
    Checkmate,
    /// The side to move has no move and is not in check.
    Stalemate,
    /// Neither side can mate.
    InsufficientMaterial,
    /// 100 halfmoves without a capture or pawn move.
    FiftyMoves,
    /// Threefold repetition (only detected with `moves`).
    Repetition,
}

impl Phase {
    fn text(self) -> &'static str {
        match self {
            Phase::Opening => "opening",
            Phase::Middlegame => "middlegame",
            Phase::Endgame => "endgame",
        }
    }
}

impl Status {
    pub(super) fn text(self) -> &'static str {
        match self {
            Status::Ongoing => "ongoing",
            Status::Checkmate => "checkmate",
            Status::Stalemate => "stalemate",
            Status::InsufficientMaterial => "insufficient_material",
            Status::FiftyMoves => "fifty_moves",
            Status::Repetition => "repetition",
        }
    }
}

/// The phase of the game (`tactics::phase`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum Phase {
    /// Nearly all the pieces are on the board.
    Opening,
    /// In between.
    Middlegame,
    /// Little material is left.
    Endgame,
}

/// Piece counts of one side (the king is not counted).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize, JsonSchema)]
pub struct Counts {
    /// Pawns.
    pub pawns: u8,
    /// Knights.
    pub knights: u8,
    /// Bishops.
    pub bishops: u8,
    /// Rooks.
    pub rooks: u8,
    /// Queens.
    pub queens: u8,
}

/// Material of both sides.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct Material {
    /// White's pieces.
    pub white: Counts,
    /// Black's pieces.
    pub black: Counts,
    /// White minus Black in pawns (P1 N3 B3 R5 Q9); positive favours White.
    pub balance: i32,
}

/// One value per side.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct Sides<T> {
    /// White's value.
    pub white: T,
    /// Black's value.
    pub black: T,
}

/// Pawn structure and king safety (static, `mychess_core::tactics`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct Structure {
    /// Squares of the passed pawns.
    pub passed_pawns: Sides<Vec<String>>,
    /// Squares of the isolated pawns.
    pub isolated_pawns: Sides<Vec<String>>,
    /// Squares of the doubled pawns.
    pub doubled_pawns: Sides<Vec<String>>,
    /// Whether the side owns two or more bishops of opposite square colour.
    pub bishop_pair: Sides<bool>,
    /// Whether the king has lost its pawn cover.
    pub exposed_king: Sides<bool>,
    /// Number of pawns shielding the king.
    pub king_shield: Sides<u8>,
}

/// The kind of a tactical motif.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum MotifKind {
    /// A piece cannot move without exposing a more valuable one.
    Pin,
    /// A valuable piece must move and exposes the piece behind it.
    Skewer,
    /// One piece attacks two or more worthwhile targets.
    Fork,
    /// The last move opened a line of a slider on an enemy piece.
    DiscoveredAttack,
    /// A piece that a capture wins material from (static exchange).
    Hanging,
}

/// A piece that takes part in a motif.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct Involved {
    /// Its part: pin (`pinner`, `pinned`, `behind`), skewer (`attacker`,
    /// `front`, `back`), fork (`forker`, `victim`), discovered attack
    /// (`slider`, `target`, `moved`), hanging (`attacker`, `target`).
    pub role: String,
    /// The piece as a FEN letter: uppercase is White, lowercase Black.
    pub piece: String,
    /// Its square, such as "e4".
    pub square: String,
}

/// A tactical motif found by a static detector (D4750).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct Motif {
    /// The kind.
    pub kind: MotifKind,
    /// The side that exerts the motif (the pinner, the forker, the capturer).
    pub side: Side,
    /// The pieces involved, the active one first.
    pub involved: Vec<Involved>,
}

/// The motifs of both sides.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct Motifs {
    /// Pins.
    pub pins: Vec<Motif>,
    /// Skewers.
    pub skewers: Vec<Motif>,
    /// Forks.
    pub forks: Vec<Motif>,
    /// Discovered attacks created by the last move of `moves` (empty when no
    /// moves were given).
    pub discovered_attacks: Vec<Motif>,
    /// Pieces that a capture wins material from (static exchange evaluation).
    pub hanging: Vec<Motif>,
}

/// Result of `position_describe`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct PositionDescription {
    /// The position as FEN.
    pub fen: String,
    /// Who moves.
    pub side_to_move: Side,
    /// The move number.
    pub fullmove: u32,
    /// How the position stands by the rules.
    pub status: Status,
    /// Whether the side to move is in check.
    pub in_check: bool,
    /// Every legal move in SAN.
    pub legal_moves: Vec<String>,
    /// ASCII diagram from White's side with coordinates.
    pub board: String,
    /// Piece counts and balance.
    pub material: Material,
    /// The phase of the game.
    pub phase: Phase,
    /// Pawn structure and king safety (`detail: "full"` only).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub structure: Option<Structure>,
    /// Tactical motifs of both sides (`detail: "full"` only).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub motifs: Option<Motifs>,
}

/// Why a move was refused.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum Reason {
    /// Not legal in the position.
    Illegal,
    /// More than one legal move matches.
    Ambiguous,
    /// Not move-shaped (or not canonical, with `strict`).
    Unparsable,
    /// The game is over: there is no legal move.
    GameOver,
    /// Null moves are refused.
    NullMove,
}

impl Reason {
    fn text(self) -> &'static str {
        match self {
            Reason::Illegal => "illegal",
            Reason::Ambiguous => "ambiguous",
            Reason::Unparsable => "unparsable",
            Reason::GameOver => "game_over",
            Reason::NullMove => "null_move",
        }
    }
}

/// A move accepted by `moves_validate`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct ValidatedMove {
    /// The move as given (for movetext: the token without its number).
    pub input: String,
    /// Canonical SAN.
    pub san: String,
    /// UCI notation.
    pub uci: String,
    /// Halfmoves played in the game after this move (0 = start position).
    pub ply: u32,
    /// The position after the move.
    pub fen_after: String,
    /// Tolerated irregularities.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub warnings: Vec<String>,
}

/// The first move that was refused.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct MoveProblem {
    /// Zero-based index in the list.
    pub index: usize,
    /// The text as given.
    pub input: String,
    /// Why it was refused.
    pub reason: Reason,
    /// Every legal move in SAN at that point.
    pub legal_moves: Vec<String>,
    /// The position where the move was tried.
    pub fen: String,
}

/// Result of `moves_validate`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct MovesValidation {
    /// Whether every move was accepted.
    pub valid: bool,
    /// The accepted moves (those before `error`, if any).
    pub moves: Vec<ValidatedMove>,
    /// The first refused move.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub error: Option<MoveProblem>,
    /// The position after the accepted moves.
    pub final_fen: String,
    /// The status of `final_fen`, as in `position_describe`.
    pub status: Status,
    /// What the movetext reader ignored.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub warnings: Vec<String>,
}

// ---------------------------------------------------------------------------
// Shared helpers
// ---------------------------------------------------------------------------

fn invalid_fen(error: &FenError) -> ToolError {
    ToolError::new(ErrorCode::InvalidPosition, error.to_string()).with_hint(
        "Check the FEN: six space-separated fields (placement, side, castling, en passant, \
         halfmove clock, move number) and exactly one king per side.",
    )
}

/// A position with the hashes of the ones before it.
pub(super) struct Played {
    pub pos: Position,
    pub history: Vec<ZobristHash>,
    /// The moves played from the start position.
    pub moves: Vec<Move>,
}

pub(super) fn start_position(fen: Option<&str>) -> Result<Position, ToolError> {
    match fen {
        Some(fen) if fen.trim().is_empty() => Err(ToolError::new(
            ErrorCode::InvalidPosition,
            "the FEN is empty",
        )
        .with_hint("omit fen for the standard starting position")),
        Some(fen) if fen.chars().count() > MAX_FEN_CHARS => Err(ToolError::new(
            ErrorCode::LimitExceeded,
            format!("the FEN is longer than {MAX_FEN_CHARS} characters"),
        )),
        Some(fen) => Position::from_fen(fen.trim()).map_err(|e| invalid_fen(&e)),
        None => Ok(Position::new()),
    }
}

pub(super) fn legal_san(pos: &Position) -> Vec<String> {
    pos.legal_moves()
        .into_iter()
        .map(|m| pos.san(m).unwrap_or_else(|_| pos.uci(m)))
        .collect()
}

pub(super) fn status_of(pos: &Position, history: &[ZobristHash]) -> Status {
    match pos.game_end(history) {
        Some(GameEnd::Checkmate { .. }) => Status::Checkmate,
        Some(GameEnd::Stalemate) => Status::Stalemate,
        Some(GameEnd::InsufficientMaterial) => Status::InsufficientMaterial,
        Some(GameEnd::FiftyMoves) => Status::FiftyMoves,
        Some(GameEnd::ThreefoldRepetition) => Status::Repetition,
        _ => Status::Ongoing,
    }
}

/// Reads one move (SAN, and UCI when tolerant) in `pos`.
pub(super) fn read_move(
    pos: &Position,
    token: &str,
    strict: bool,
) -> Result<(Move, Vec<SanWarning>), Reason> {
    let mode = if strict {
        SanMode::Strict
    } else {
        SanMode::Tolerant
    };
    let outcome = match pos.parse_san(token, mode) {
        Ok(parsed) => Ok((parsed.mv, parsed.warnings)),
        Err(error) => {
            let reason = match &error {
                SanError::Illegal { .. } | SanError::IllegalCastling { .. } => Reason::Illegal,
                SanError::NullMoveInCheck { .. } => Reason::NullMove,
                SanError::Ambiguous { .. } => Reason::Ambiguous,
                _ => Reason::Unparsable,
            };
            if !strict && reason == Reason::Unparsable {
                match pos.parse_uci(token) {
                    Ok(mv) => Ok((mv, Vec::new())),
                    Err(UciError::Illegal { .. }) => Err(Reason::Illegal),
                    Err(UciError::NullMoveInCheck { .. }) => Err(Reason::NullMove),
                    Err(_) => Err(reason),
                }
            } else {
                Err(reason)
            }
        }
    };
    match outcome {
        Ok((mv, _)) if mv.is_null() => Err(Reason::NullMove),
        other => other,
    }
}

fn warning_text(warning: SanWarning) -> &'static str {
    match warning {
        SanWarning::IllegalCastling => "castling accepted although the right was lost",
        SanWarning::CastlingReinterpreted => "short castling was impossible; read as long castling",
        _ => "tolerated irregular notation",
    }
}

/// Most characters of a FEN (D4800).
pub const MAX_FEN_CHARS: usize = 256;
/// Most characters of one move token (D4800).
pub const MAX_MOVE_CHARS: usize = 32;

fn check_tokens(tokens: &[String]) -> Result<(), ToolError> {
    check_move_count(tokens.len())?;
    if let Some((index, _)) = tokens
        .iter()
        .enumerate()
        .find(|(_, t)| t.chars().count() > MAX_MOVE_CHARS)
    {
        return Err(ToolError::new(
            ErrorCode::LimitExceeded,
            format!("move {index} is longer than {MAX_MOVE_CHARS} characters"),
        )
        .with_hint("A move is SAN or UCI text such as Nf3 or g1f3."));
    }
    Ok(())
}

pub(super) fn check_move_count(count: usize) -> Result<(), ToolError> {
    if count > MAX_MOVES {
        return Err(ToolError::new(
            ErrorCode::LimitExceeded,
            format!("{count} moves given; the limit is {MAX_MOVES} per call"),
        )
        .with_hint("Split the line, or start from a FEN closer to the position."));
    }
    Ok(())
}

// ---------------------------------------------------------------------------
// position_describe
// ---------------------------------------------------------------------------

/// Plays `moves` from `start`, refusing the first bad one with `illegal_move`.
fn play_all(
    start: Position,
    moves: &[String],
) -> Result<(Played, Option<(Position, Move)>), ToolError> {
    check_tokens(moves)?;
    let mut pos = start;
    let mut history = Vec::with_capacity(moves.len());
    let mut played_moves = Vec::with_capacity(moves.len());
    let mut last = None;
    for (index, token) in moves.iter().enumerate() {
        let (mv, warnings) = read_move(&pos, token, false).map_err(|reason| {
            ToolError::new(
                ErrorCode::IllegalMove,
                format!(
                    "move {index} ({}) is not playable: {}",
                    clip_chars(token, MAX_ECHO_CHARS),
                    reason.text()
                ),
            )
            .with_hint(format!("Legal moves here: {}", legal_san(&pos).join(", ")))
            .with_details(json!({
                "index": index,
                "reason": reason.text(),
                "fen": pos.fen(),
            }))
        })?;
        let before = pos.clone();
        history.push(pos.zobrist());
        let played = if warnings.contains(&SanWarning::IllegalCastling) {
            pos.play_lenient(mv)
        } else {
            pos.play(mv)
        };
        played.map_err(|e| ToolError::new(ErrorCode::IllegalMove, e.to_string()))?;
        played_moves.push(mv);
        last = Some((before, mv));
    }
    Ok((
        Played {
            pos,
            history,
            moves: played_moves,
        },
        last,
    ))
}

/// A position named by `fen` and `moves`, ready to hand to a tool that needs
/// more than the final board (the engine tools).
pub(super) struct Resolved {
    /// The position the moves start from.
    pub start: Position,
    /// The moves played from `start`.
    pub moves: Vec<Move>,
    /// The position after the moves.
    pub pos: Position,
    /// How the final position stands by the rules.
    pub status: Status,
}

/// Reads `fen` and plays `moves` from it (the `PositionRef` of the tools).
///
/// # Errors
///
/// `invalid_position`, `illegal_move` or `limit_exceeded`, as
/// [`describe`] gives.
pub(super) fn resolve(fen: Option<&str>, moves: &[String]) -> Result<Resolved, ToolError> {
    let start = start_position(fen)?;
    let (played, _) = play_all(start.clone(), moves)?;
    Ok(Resolved {
        status: status_of(&played.pos, &played.history),
        start,
        moves: played.moves,
        pos: played.pos,
    })
}

/// Plays moves that are already parsed, as a study tree holds them, and
/// gives the position they reach with its status. The repetition history is
/// collected on the way, so a line that repeats is reported as such.
///
/// # Errors
///
/// `corrupt_file` when a move of the line is refused by the position it sits
/// in, which only a hand-edited file can cause.
pub(super) fn play_validated(
    start: Position,
    moves: &[Move],
) -> Result<(Played, Option<(Position, Move)>), ToolError> {
    let mut pos = start;
    let mut history = Vec::with_capacity(moves.len());
    let mut last = None;
    for mv in moves {
        history.push(pos.zobrist());
        let before = pos.clone();
        pos.play(*mv).map_err(|error| {
            tracing::warn!(%error, "a move of a study chapter is not playable in its position");
            ToolError::new(
                ErrorCode::CorruptFile,
                "This chapter cannot be read: a move of the line is not playable.",
            )
            .with_hint("Read it with study_get, or open the .pgn file to repair it.")
        })?;
        last = Some((before, *mv));
    }
    Ok((
        Played {
            pos,
            history,
            moves: moves.to_vec(),
        },
        last,
    ))
}

/// Reads the candidate moves of a search (SAN or UCI, tolerant) in `pos`,
/// refusing the first bad one with `illegal_move`. Duplicates are dropped.
///
/// # Errors
///
/// `illegal_move` (with the legal moves in the hint) or `limit_exceeded`.
pub(super) fn read_candidates(pos: &Position, tokens: &[String]) -> Result<Vec<Move>, ToolError> {
    check_tokens(tokens)?;
    let mut out: Vec<Move> = Vec::with_capacity(tokens.len());
    for (index, token) in tokens.iter().enumerate() {
        let (mv, _) = read_move(pos, token, false).map_err(|reason| {
            ToolError::new(
                ErrorCode::IllegalMove,
                format!(
                    "candidate {index} ({}) is not playable: {}",
                    clip_chars(token, MAX_ECHO_CHARS),
                    reason.text()
                ),
            )
            .with_hint(format!("Legal moves here: {}", legal_san(pos).join(", ")))
            .with_details(json!({ "index": index, "reason": reason.text(), "fen": pos.fen() }))
        })?;
        if !out.contains(&mv) {
            out.push(mv);
        }
    }
    Ok(out)
}

fn board_text(pos: &Position) -> String {
    let mut out = String::with_capacity(8 * 20 + 20);
    for rank in Rank::ALL.into_iter().rev() {
        out.push(char::from(b'1' + u8::from(rank)));
        for file in File::ALL {
            out.push(' ');
            let square = Square::from_coords(file, rank);
            out.push(pos.piece_at(square).map_or('.', |p: Piece| p.char()));
        }
        out.push('\n');
    }
    out.push_str("  a b c d e f g h");
    out
}

fn counts(pos: &Position, color: Color) -> Counts {
    let mut counts = Counts::default();
    for (_, piece) in pos.pieces().filter(|(_, p)| p.color == color) {
        let slot = match piece.role {
            Role::Pawn => &mut counts.pawns,
            Role::Knight => &mut counts.knights,
            Role::Bishop => &mut counts.bishops,
            Role::Rook => &mut counts.rooks,
            Role::Queen => &mut counts.queens,
            Role::King => continue,
        };
        *slot = slot.saturating_add(1);
    }
    counts
}

fn squares(list: Vec<Square>) -> Vec<String> {
    list.into_iter().map(|s| s.to_string()).collect()
}

fn sides<T>(f: impl Fn(Color) -> T) -> Sides<T> {
    Sides {
        white: f(Color::White),
        black: f(Color::Black),
    }
}

fn involved(pos: &Position, role: &str, square: Square) -> Involved {
    Involved {
        role: role.to_owned(),
        piece: pos
            .piece_at(square)
            .map_or_else(String::new, |p| p.char().to_string()),
        square: square.to_string(),
    }
}

fn structure(pos: &Position) -> Structure {
    Structure {
        passed_pawns: sides(|c| squares(tactics::passed_pawns(pos, c))),
        isolated_pawns: sides(|c| squares(tactics::isolated_pawns(pos, c))),
        doubled_pawns: sides(|c| squares(tactics::doubled_pawns(pos, c))),
        bishop_pair: sides(|c| tactics::bishop_pair(pos, c)),
        exposed_king: sides(|c| tactics::exposed_king(pos, c)),
        king_shield: sides(|c| tactics::king_shield(pos, c)),
    }
}

/// Pieces (not kings) that some legal capture wins material from.
fn hanging(pos: &Position, by: Color) -> Vec<Motif> {
    let mut found = Vec::new();
    for (target, victim) in pos.pieces() {
        if victim.color == by || victim.role == Role::King {
            continue;
        }
        let best = pos
            .pieces()
            .filter(|(from, p)| {
                p.color == by
                    && tactics::attacks(pos, *from, target)
                    && tactics::legal_attack(pos, *from, target)
            })
            .map(|(from, _)| (tactics::see(pos, from, target), from))
            .filter(|(gain, _)| *gain > 0)
            .max_by_key(|(gain, from)| (*gain, std::cmp::Reverse(u32::from(*from))));
        if let Some((_, from)) = best {
            found.push(Motif {
                kind: MotifKind::Hanging,
                side: by.into(),
                involved: vec![
                    involved(pos, "attacker", from),
                    involved(pos, "target", target),
                ],
            });
        }
    }
    found
}

fn motifs(pos: &Position, last: Option<&(Position, Move)>) -> Motifs {
    let mut out = Motifs {
        pins: Vec::new(),
        skewers: Vec::new(),
        forks: Vec::new(),
        discovered_attacks: Vec::new(),
        hanging: Vec::new(),
    };
    for by in [Color::White, Color::Black] {
        for pin in tactics::pins(pos, by) {
            out.pins.push(Motif {
                kind: MotifKind::Pin,
                side: by.into(),
                involved: vec![
                    involved(pos, "pinner", pin.pinner),
                    involved(pos, "pinned", pin.pinned),
                    involved(pos, "behind", pin.behind),
                ],
            });
        }
        for skewer in tactics::skewers(pos, by) {
            out.skewers.push(Motif {
                kind: MotifKind::Skewer,
                side: by.into(),
                involved: vec![
                    involved(pos, "attacker", skewer.attacker),
                    involved(pos, "front", skewer.front),
                    involved(pos, "back", skewer.back),
                ],
            });
        }
        for fork in tactics::forks(pos, by) {
            let mut list = vec![involved(pos, "forker", fork.forker)];
            list.extend(fork.victims.iter().map(|v| involved(pos, "victim", *v)));
            out.forks.push(Motif {
                kind: MotifKind::Fork,
                side: by.into(),
                involved: list,
            });
        }
        out.hanging.extend(hanging(pos, by));
    }
    if let Some((before, mv)) = last {
        let mover = before.turn();
        for attack in tactics::discovered_attacks(before, *mv, pos) {
            let mut list = vec![
                involved(pos, "slider", attack.slider),
                involved(pos, "target", attack.target),
            ];
            if let Some(to) = mv.to() {
                list.push(involved(pos, "moved", to));
            }
            out.discovered_attacks.push(Motif {
                kind: MotifKind::DiscoveredAttack,
                side: mover.into(),
                involved: list,
            });
        }
    }
    out
}

/// Implements `position_describe`.
///
/// # Errors
///
/// `invalid_position` for a bad FEN, `illegal_move` when `moves` cannot be
/// played, `limit_exceeded` above 1000 moves.
pub fn describe(params: &PositionDescribeParams) -> Result<PositionDescription, CallError> {
    if params.node.is_some() {
        return Err(ToolError::new(
            ErrorCode::NotConfigured,
            "`node` names a position inside a study, which this call cannot reach.",
        )
        .with_hint("Give fen and/or moves, or call the tool through a host with a studies folder.")
        .into());
    }
    let start = start_position(params.fen.as_deref())?;
    let moves = params.moves.as_deref().unwrap_or(&[]);
    let (played, last) = play_all(start, moves)?;
    Ok(description_of(&played, last.as_ref(), params.detail))
}

/// `position_describe` with the host's studies folder, so a position can be
/// a study `node` (D4752). Without a `node` it is [`describe`] itself.
///
/// # Errors
///
/// As [`describe`], plus `unknown_study`, `unknown_chapter`,
/// `path_not_found`, `invalid_arguments` when the position is named twice,
/// and `not_configured` without a studies folder.
pub async fn describe_async(
    ctx: &super::context::ToolContext,
    params: &PositionDescribeParams,
) -> Result<PositionDescription, CallError> {
    super::node::describe(ctx, params).await
}

/// Builds the answer of `position_describe` from a line already played, so
/// a `fen`/`moves` call and a `node` call describe a position the same way.
pub(super) fn description_of(
    played: &Played,
    last: Option<&(Position, Move)>,
    detail: Option<Detail>,
) -> PositionDescription {
    let pos = &played.pos;
    let full = detail == Some(Detail::Full);
    PositionDescription {
        fen: pos.fen(),
        side_to_move: pos.turn().into(),
        fullmove: pos.fullmove_number(),
        status: status_of(pos, &played.history),
        in_check: pos.is_check(),
        legal_moves: legal_san(pos),
        board: board_text(pos),
        material: Material {
            white: counts(pos, Color::White),
            black: counts(pos, Color::Black),
            balance: tactics::material_balance(pos),
        },
        phase: match tactics::phase(pos) {
            GamePhase::Opening => Phase::Opening,
            GamePhase::Middlegame => Phase::Middlegame,
            GamePhase::Endgame => Phase::Endgame,
        },
        structure: full.then(|| structure(pos)),
        motifs: full.then(|| motifs(pos, last)),
    }
}

impl PositionDescription {
    /// A text summary (at most 2 KiB) for clients that ignore `structuredContent`.
    #[must_use]
    pub fn summary(&self) -> String {
        let side = match self.side_to_move {
            Side::White => "White",
            Side::Black => "Black",
        };
        let mut text = format!(
            "{}\n{side} to move (move {}), status {}{}.\n{} legal moves: {}\nMaterial balance {:+} (White minus Black), phase {}.\n{}",
            self.fen,
            self.fullmove,
            self.status.text(),
            if self.in_check { ", in check" } else { "" },
            self.legal_moves.len(),
            self.legal_moves.join(" "),
            self.material.balance,
            self.phase.text(),
            self.board,
        );
        if let Some(motifs) = &self.motifs {
            let _ = write!(
                text,
                "\nMotifs: {} pins, {} skewers, {} forks, {} discovered attacks, {} hanging.",
                motifs.pins.len(),
                motifs.skewers.len(),
                motifs.forks.len(),
                motifs.discovered_attacks.len(),
                motifs.hanging.len()
            );
        }
        clip_summary(text)
    }
}

// ---------------------------------------------------------------------------
// moves_validate
// ---------------------------------------------------------------------------

/// Implements `moves_validate`.
///
/// # Errors
///
/// `invalid_position` for a bad FEN, `limit_exceeded` above 1000 moves, and a
/// `invalid_arguments` unless exactly one of `moves` and `movetext` is given. A refused move is a normal result, not an error.
pub fn validate(params: &MovesValidateParams) -> Result<MovesValidation, CallError> {
    let (tokens, warnings): (Vec<String>, Vec<String>) = match (&params.moves, &params.movetext) {
        (Some(moves), None) => {
            check_move_count(moves.len())?;
            (moves.clone(), Vec::new())
        }
        (None, Some(text)) => {
            if text.chars().count() > MAX_MOVETEXT_CHARS {
                return Err(ToolError::new(
                    ErrorCode::LimitExceeded,
                    format!("movetext is longer than {MAX_MOVETEXT_CHARS} characters"),
                )
                .into());
            }
            let line = read_main_line(text);
            (line.moves, line.warnings)
        }
        _ => {
            return Err(ToolError::new(
                ErrorCode::InvalidArguments,
                "give exactly one of `moves` and `movetext`",
            )
            .with_hint("Use `moves` for a list of SAN/UCI moves or `movetext` for PGN text like \"1.e4 e5\", not both and not neither.")
            .into());
        }
    };
    check_tokens(&tokens)?;
    let strict = params.strict == Some(true);
    let mut pos = start_position(params.fen.as_deref())?;
    let mut history = Vec::with_capacity(tokens.len());
    let mut accepted = Vec::with_capacity(tokens.len());
    let mut error = None;
    for (index, token) in tokens.iter().enumerate() {
        let attempt = if pos.legal_moves().is_empty() {
            Err(Reason::GameOver)
        } else {
            read_move(&pos, token, strict)
        };
        let (mv, san_warnings) = match attempt {
            Ok(read) => read,
            Err(reason) => {
                error = Some(MoveProblem {
                    index,
                    input: clip_chars(token, MAX_ECHO_CHARS),
                    reason,
                    legal_moves: legal_san(&pos),
                    fen: pos.fen(),
                });
                break;
            }
        };
        let san = pos.san(mv).unwrap_or_else(|_| token.clone());
        let uci = pos.uci(mv);
        history.push(pos.zobrist());
        let played = if san_warnings.contains(&SanWarning::IllegalCastling) {
            pos.play_lenient(mv)
        } else {
            pos.play(mv)
        };
        if played.is_err() {
            // Cannot happen for a move the parser just produced; refuse it
            // instead of panicking.
            history.pop();
            error = Some(MoveProblem {
                index,
                input: clip_chars(token, MAX_ECHO_CHARS),
                reason: Reason::Illegal,
                legal_moves: legal_san(&pos),
                fen: pos.fen(),
            });
            break;
        }
        accepted.push(ValidatedMove {
            input: clip_chars(token, MAX_ECHO_CHARS),
            san,
            uci,
            ply: pos.ply(),
            fen_after: pos.fen(),
            warnings: san_warnings
                .into_iter()
                .map(|w| warning_text(w).to_owned())
                .collect(),
        });
    }
    Ok(MovesValidation {
        valid: error.is_none(),
        moves: accepted,
        error,
        final_fen: pos.fen(),
        status: status_of(&pos, &history),
        warnings,
    })
}

impl MovesValidation {
    /// A text summary (at most 2 KiB) for clients that ignore `structuredContent`.
    #[must_use]
    pub fn summary(&self) -> String {
        let line: Vec<&str> = self.moves.iter().map(|m| m.san.as_str()).collect();
        let mut text = if let Some(problem) = &self.error {
            format!(
                "INVALID at index {} ({:?}): {}. Accepted before it: {}.\nPosition: {}\nLegal moves: {}",
                problem.index,
                problem.input,
                problem.reason.text(),
                if line.is_empty() {
                    "none".to_owned()
                } else {
                    line.join(" ")
                },
                problem.fen,
                problem.legal_moves.join(" "),
            )
        } else {
            format!(
                "Valid: {} moves ({}). Final position: {} (status {}).",
                self.moves.len(),
                line.join(" "),
                self.final_fen,
                self.status.text(),
            )
        };
        for warning in &self.warnings {
            text.push_str("\nNote: ");
            text.push_str(warning);
        }
        clip_summary(text)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const FORK_FEN: &str = "r3k3/2N5/8/8/8/8/8/4K3 b - - 1 1";

    fn describe_fen(fen: &str, detail: Detail) -> PositionDescription {
        describe(&PositionDescribeParams {
            fen: Some(fen.to_owned()),
            detail: Some(detail),
            ..PositionDescribeParams::default()
        })
        .expect("describe")
    }

    fn validate_moves(fen: Option<&str>, moves: &[&str], strict: bool) -> MovesValidation {
        validate(&MovesValidateParams {
            fen: fen.map(str::to_owned),
            moves: Some(moves.iter().map(|m| (*m).to_owned()).collect()),
            strict: Some(strict),
            ..MovesValidateParams::default()
        })
        .expect("validate")
    }

    #[test]
    fn descriptions_fit_the_limit() {
        assert!(DESCRIBE_DESCRIPTION.chars().count() <= super::super::MAX_DESCRIPTION_CHARS);
        assert!(VALIDATE_DESCRIPTION.chars().count() <= super::super::MAX_DESCRIPTION_CHARS);
    }

    #[test]
    fn start_position_facts() {
        let d = describe(&PositionDescribeParams::default()).expect("describe");
        assert_eq!(d.side_to_move, Side::White);
        assert_eq!(d.fullmove, 1);
        assert_eq!(d.status, Status::Ongoing);
        assert!(!d.in_check);
        assert_eq!(d.legal_moves.len(), 20);
        assert_eq!(d.material.balance, 0);
        assert_eq!(d.material.white.pawns, 8);
        assert_eq!(d.phase, Phase::Opening);
        assert!(d.structure.is_none() && d.motifs.is_none());
        assert!(d.board.starts_with("8 r n b q k b n r\n"));
        assert!(d.board.ends_with("  a b c d e f g h"));
        assert_eq!(d.board.lines().count(), 9);
    }

    #[test]
    fn moves_are_played_from_the_start_and_tolerantly() {
        let d = describe(&PositionDescribeParams {
            moves: Some(vec!["e4".into(), "e7e5".into(), "Nf3".into()]),
            ..PositionDescribeParams::default()
        })
        .expect("describe");
        assert_eq!(
            d.fen,
            "rnbqkbnr/pppp1ppp/8/4p3/4P3/5N2/PPPP1PPP/RNBQKB1R b KQkq - 1 2"
        );
    }

    #[test]
    fn an_illegal_move_in_the_list_is_a_tool_error_with_legal_moves() {
        let err = describe(&PositionDescribeParams {
            moves: Some(vec!["e4".into(), "e4".into()]),
            ..PositionDescribeParams::default()
        })
        .expect_err("illegal");
        let CallError::Tool(err) = err;
        assert_eq!(err.code(), ErrorCode::IllegalMove);
        assert!(
            err.hint()
                .is_some_and(|h| h.starts_with("Legal moves here: "))
        );
        assert_eq!(err.body().details.as_ref().expect("details")["index"], 1);
    }

    #[test]
    fn a_bad_fen_is_invalid_position() {
        for fen in ["not a fen", "8/8/8/8/8/8/8/8 w - - 0 1"] {
            let err = describe(&PositionDescribeParams {
                fen: Some(fen.into()),
                ..PositionDescribeParams::default()
            })
            .expect_err("invalid");
            assert!(
                matches!(err, CallError::Tool(ref e) if e.code() == ErrorCode::InvalidPosition),
                "{fen}: {err:?}"
            );
        }
    }

    #[test]
    fn an_empty_fen_is_invalid_position_with_a_hint() {
        for fen in ["", "   "] {
            let err = describe(&PositionDescribeParams {
                fen: Some(fen.into()),
                ..PositionDescribeParams::default()
            })
            .expect_err("empty");
            let CallError::Tool(err) = err;
            assert_eq!(err.code(), ErrorCode::InvalidPosition);
            assert_eq!(
                err.hint(),
                Some("omit fen for the standard starting position")
            );
            let err = validate(&MovesValidateParams {
                fen: Some(fen.into()),
                moves: Some(vec![]),
                ..MovesValidateParams::default()
            })
            .expect_err("empty");
            assert!(
                matches!(err, CallError::Tool(ref e) if e.code() == ErrorCode::InvalidPosition)
            );
        }
    }

    #[test]
    fn long_fens_and_long_tokens_exceed_the_limits() {
        let err = describe(&PositionDescribeParams {
            fen: Some("x".repeat(MAX_FEN_CHARS + 1)),
            ..PositionDescribeParams::default()
        })
        .expect_err("fen");
        assert!(matches!(err, CallError::Tool(ref e) if e.code() == ErrorCode::LimitExceeded));
        let err = validate(&MovesValidateParams {
            moves: Some(vec!["N".repeat(MAX_MOVE_CHARS + 1)]),
            ..MovesValidateParams::default()
        })
        .expect_err("token");
        assert!(
            matches!(err, CallError::Tool(ref e) if e.code() == ErrorCode::LimitExceeded && e.body().message.contains("32"))
        );
    }

    #[test]
    fn the_summary_names_the_phase_in_lower_case() {
        let d = describe(&PositionDescribeParams::default()).expect("describe");
        assert!(d.summary().contains("phase opening."), "{}", d.summary());
    }

    #[test]
    fn too_many_moves_exceed_the_limit() {
        let moves = vec!["Nf3".to_owned(); MAX_MOVES + 1];
        let err = describe(&PositionDescribeParams {
            moves: Some(moves),
            ..PositionDescribeParams::default()
        })
        .expect_err("limit");
        assert!(matches!(err, CallError::Tool(ref e) if e.code() == ErrorCode::LimitExceeded));
    }

    #[test]
    fn statuses() {
        let mate = describe_fen(
            "rnb1kbnr/pppp1ppp/8/4p3/6Pq/5P2/PPPPP2P/RNBQKBNR w KQkq - 1 3",
            Detail::Basic,
        );
        assert_eq!(mate.status, Status::Checkmate);
        assert!(mate.in_check);
        assert_eq!(mate.legal_moves, Vec::<String>::new());
        let stale = describe_fen("7k/5Q2/6K1/8/8/8/8/8 b - - 0 1", Detail::Basic);
        assert_eq!(stale.status, Status::Stalemate);
        let bare = describe_fen("8/8/4k3/8/8/4K3/8/8 w - - 0 1", Detail::Basic);
        assert_eq!(bare.status, Status::InsufficientMaterial);
        assert_eq!(bare.phase, Phase::Endgame);
        let fifty = describe_fen("8/8/4k3/8/8/4K3/7R/8 w - - 100 80", Detail::Basic);
        assert_eq!(fifty.status, Status::FiftyMoves);
    }

    #[test]
    fn repetition_needs_the_move_history() {
        let moves: Vec<String> = ["Nf3", "Nf6", "Ng1", "Ng8", "Nf3", "Nf6", "Ng1", "Ng8"]
            .iter()
            .map(|m| (*m).to_owned())
            .collect();
        let d = describe(&PositionDescribeParams {
            moves: Some(moves),
            ..PositionDescribeParams::default()
        })
        .expect("describe");
        assert_eq!(d.status, Status::Repetition);
        let no_history = describe_fen(&d.fen, Detail::Basic);
        assert_eq!(no_history.status, Status::Ongoing);
    }

    #[test]
    fn full_detail_lists_the_fork_of_the_documented_example() {
        let d = describe_fen(FORK_FEN, Detail::Full);
        let motifs = d.motifs.expect("motifs");
        assert_eq!(motifs.forks.len(), 1);
        let fork = &motifs.forks[0];
        assert_eq!(fork.side, Side::White);
        assert_eq!(fork.involved[0].square, "c7");
        assert_eq!(fork.involved[0].piece, "N");
        let victims: Vec<&str> = fork.involved[1..]
            .iter()
            .map(|i| i.square.as_str())
            .collect();
        assert_eq!(victims, ["a8", "e8"]);
    }

    #[test]
    fn full_detail_lists_passed_pawns() {
        let d = describe_fen("4k3/8/8/3P4/8/8/6p1/4K3 w - - 0 1", Detail::Full);
        let structure = d.structure.expect("structure");
        assert_eq!(structure.passed_pawns.white, ["d5"]);
        assert_eq!(structure.passed_pawns.black, ["g2"]);
        assert_eq!(structure.isolated_pawns.white, ["d5"]);
    }

    #[test]
    fn full_detail_lists_pins_and_hanging_pieces() {
        // The bishop pins the knight to the king; the black queen is attacked
        // by the pawn and nothing protects it.
        let pin = describe_fen("4k3/4r3/8/8/8/4N3/8/4RK2 w - - 0 1", Detail::Full)
            .motifs
            .expect("motifs");
        assert_eq!(pin.pins.len(), 1);
        assert_eq!(pin.pins[0].side, Side::Black);
        assert_eq!(pin.pins[0].involved[1].square, "e3");
        let hang = describe_fen("4k3/8/3q4/4P3/8/8/8/4K3 b - - 0 1", Detail::Full)
            .motifs
            .expect("motifs");
        assert!(
            hang.hanging
                .iter()
                .any(|m| m.side == Side::White && m.involved[1].square == "d6"),
            "{:?}",
            hang.hanging
        );
    }

    #[test]
    fn discovered_attacks_come_from_the_last_move() {
        // The rook on e1 attacks the queen on e8 once the knight leaves e4.
        let d = describe(&PositionDescribeParams {
            fen: Some("4q1k1/8/8/8/4N3/8/8/4R1K1 w - - 0 1".to_owned()),
            moves: Some(vec!["Nc5".into()]),
            node: None,
            detail: Some(Detail::Full),
        })
        .expect("describe");
        let motifs = d.motifs.expect("motifs");
        assert_eq!(motifs.discovered_attacks.len(), 1, "{motifs:?}");
        assert_eq!(motifs.discovered_attacks[0].side, Side::White);
    }

    #[test]
    fn summary_is_short_and_mentions_the_status() {
        let d = describe_fen(FORK_FEN, Detail::Full);
        let text = d.summary();
        assert!(text.len() <= super::super::MAX_SUMMARY_BYTES);
        assert!(text.contains("status ongoing"));
        assert!(text.contains("1 forks"));
    }

    #[test]
    fn validate_accepts_tolerant_notations_and_returns_canonical_san() {
        let v = validate_moves(
            None,
            &[
                "e4", "e7e5", "Nf3", "Nc6", "Bb5", "a6", "Bxc6", "dxc6", "0-0",
            ],
            false,
        );
        assert!(v.valid, "{v:?}");
        assert_eq!(v.moves[1].san, "e5");
        assert_eq!(v.moves[1].uci, "e7e5");
        assert_eq!(v.moves[8].san, "O-O");
        assert_eq!(v.moves[8].ply, 9);
        assert_eq!(v.moves.len(), 9);
    }

    #[test]
    fn validate_accepts_promotion_without_the_equals_sign_and_extra_disambiguation() {
        let v = validate_moves(Some("8/4P1k1/8/8/8/8/8/4K3 w - - 0 1"), &["e8Q"], false);
        assert!(v.valid, "{v:?}");
        assert_eq!(v.moves[0].san, "e8=Q");
        let v = validate_moves(None, &["Nbd2"], false);
        assert!(!v.valid);
        let v = validate_moves(None, &["d3", "d6", "Nbd2"], false);
        assert!(v.valid, "{v:?}");
        assert_eq!(v.moves[2].san, "Nd2");
    }

    #[test]
    fn validate_reports_the_first_bad_move_with_all_legal_moves() {
        let v = validate_moves(None, &["e4", "e5", "Nf6", "Nc6"], false);
        assert!(!v.valid);
        assert_eq!(v.moves.len(), 2);
        let problem = v.error.expect("error");
        assert_eq!(problem.index, 2);
        assert_eq!(problem.input, "Nf6");
        assert_eq!(problem.reason, Reason::Illegal);
        assert_eq!(problem.legal_moves.len(), 29);
        assert!(problem.legal_moves.contains(&"Nf3".to_owned()));
        assert_eq!(v.final_fen, problem.fen);
    }

    #[test]
    fn validate_reasons() {
        let reason = |fen: Option<&str>, mv: &str, strict: bool| {
            validate_moves(fen, &[mv], strict)
                .error
                .expect("error")
                .reason
        };
        assert_eq!(reason(None, "Qh5", false), Reason::Illegal);
        assert_eq!(reason(None, "banana", false), Reason::Unparsable);
        assert_eq!(reason(None, "--", false), Reason::NullMove);
        assert_eq!(reason(None, "0000", false), Reason::NullMove);
        assert_eq!(reason(None, "--", true), Reason::NullMove);
        let castling = Some("r3k2r/8/8/8/8/8/8/R3K2R w KQkq - 0 1");
        assert_eq!(reason(castling, "0-0", true), Reason::Unparsable);
        assert!(validate_moves(castling, &["0-0"], false).valid);
        assert_eq!(reason(None, "Rd2", false), Reason::Illegal);
        assert_eq!(
            reason(Some("4k3/8/8/8/8/8/R6R/4K3 w - - 0 1"), "Rd2", false),
            Reason::Ambiguous
        );
        assert_eq!(
            reason(
                Some("rnb1kbnr/pppp1ppp/8/4p3/6Pq/5P2/PPPPP2P/RNBQKBNR w KQkq - 1 3"),
                "e4",
                false
            ),
            Reason::GameOver
        );
    }

    #[test]
    fn strict_mode_rejects_non_canonical_san() {
        assert!(validate_moves(None, &["Nf3"], true).valid);
        assert!(!validate_moves(None, &["g1f3"], true).valid);
        assert!(!validate_moves(None, &["Pe4"], true).valid);
    }

    #[test]
    fn validate_reads_movetext_and_warns_about_ignored_parts() {
        let v = validate(&MovesValidateParams {
            movetext: Some("1.e4 {best by test} e5 2.Nf3 (2.f4) Nc6 1-0".to_owned()),
            ..MovesValidateParams::default()
        })
        .expect("validate");
        assert!(v.valid, "{v:?}");
        assert_eq!(v.moves.len(), 4);
        assert_eq!(v.warnings.len(), 2);
    }

    #[test]
    fn validate_movetext_error_names_the_token() {
        let v = validate(&MovesValidateParams {
            movetext: Some("1.e4 e5 2.Ke3??".to_owned()),
            ..MovesValidateParams::default()
        })
        .expect("validate");
        let problem = v.error.expect("error");
        assert_eq!(problem.index, 2);
        assert_eq!(problem.input, "Ke3??");
    }

    #[test]
    fn validate_needs_exactly_one_source() {
        for params in [
            MovesValidateParams::default(),
            MovesValidateParams {
                moves: Some(vec![]),
                movetext: Some(String::new()),
                ..MovesValidateParams::default()
            },
        ] {
            assert!(matches!(
                validate(&params),
                Err(CallError::Tool(ref e)) if e.code() == ErrorCode::InvalidArguments
            ));
        }
    }

    #[test]
    fn validate_enforces_the_limits_and_a_bad_fen() {
        let moves = vec!["Nf3".to_owned(); MAX_MOVES + 1];
        let err = validate(&MovesValidateParams {
            moves: Some(moves),
            ..MovesValidateParams::default()
        })
        .expect_err("limit");
        assert!(matches!(err, CallError::Tool(ref e) if e.code() == ErrorCode::LimitExceeded));
        let err = validate(&MovesValidateParams {
            fen: Some("garbage".into()),
            moves: Some(vec![]),
            ..MovesValidateParams::default()
        })
        .expect_err("fen");
        assert!(matches!(err, CallError::Tool(ref e) if e.code() == ErrorCode::InvalidPosition));
    }

    #[test]
    fn an_empty_move_list_is_valid_and_keeps_the_start() {
        let v = validate_moves(None, &[], false);
        assert!(v.valid);
        assert_eq!(v.final_fen, Position::new().fen());
        assert_eq!(v.status, Status::Ongoing);
    }

    #[test]
    fn validate_summary_lists_the_legal_moves_on_error() {
        let v = validate_moves(None, &["e5"], false);
        let text = v.summary();
        assert!(text.starts_with("INVALID at index 0"));
        assert!(text.contains("Nf3"));
        assert!(text.len() <= super::super::MAX_SUMMARY_BYTES);
    }
}
