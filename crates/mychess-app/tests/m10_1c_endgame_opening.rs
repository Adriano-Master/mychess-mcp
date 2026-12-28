//! `endgame_probe` and `opening_identify` of `llm_tools` (spec M10-1
//! sections 6.6 and 6.7, D4729, D4730, D4803). The tables are the stub of
//! `mychess-tablebase` and the book is parsed from text: no Syzygy file and
//! no network.
#![allow(clippy::expect_used, clippy::unwrap_used)]

use std::sync::Arc;

use mychess_app::SharedEco;
use mychess_app::llm_tools::{
    CallError, EcoHandle, EngineLimits, EnginePool, ErrorCode, OnlineTables, TablebaseHandle,
    ToolContext, ToolOutput, call_async,
};
use mychess_core::{EcoBook, Position};
use mychess_tablebase::testing::{StubProbe, report};
use mychess_tablebase::{Category, Evaluation, OnlineProbe, PositionProbe, Source};
use serde_json::{Value, json};

/// A book with two lines that transpose into each other, so that a line in
/// another order still finds the deeper entry.
const ECO: &str = "B20 \"Sicilian Defence\" 1.e4 c5 *\n\
    B22 \"Sicilian Defence: Alapin Variation\" 1.e4 c5 2.c3 *\n\
    C20 \"King's Pawn Game\" 1.e4 e5 *\n";

fn eco_book() -> EcoHandle {
    EcoHandle::ready(SharedEco::new(EcoBook::parse(ECO).expect("eco")))
}

/// A context with no tables, no book and no engine.
fn bare() -> ToolContext {
    ToolContext::new(
        Vec::new(),
        None,
        EngineLimits::new(5, 1, 32),
        EnginePool::new(),
    )
}

/// Two kings and the white queen, white to move: the three pieces the stub
/// of the tables answers for.
const KQK: &str = "8/8/8/8/4k3/8/8/Q3K3 w - - 0 1";

fn position(fen: &str) -> Position {
    Position::from_fen(fen).expect("fen")
}

/// A stub that answers `KQK` with one fast win, one slow win and one draw,
/// and knows nothing else. `source` is the one the report carries, which the
/// tool repeats.
fn tables_of(source: Source) -> Arc<StubProbe> {
    let stub = Arc::new(StubProbe::new(5));
    let pos = position(KQK);
    stub.answer(
        &pos,
        Ok(report(
            &pos,
            source,
            Evaluation {
                category: Category::Win,
                dtz: Some(12),
                dtz_rounded: false,
                dtm: None,
            },
            &[
                // Every move is scored for the side that plays it, as
                // `compare_moves` orders them: the fastest win first.
                ("a1a4", Category::Win, Some(8)),
                ("a1e5", Category::Win, Some(20)),
                ("e1e2", Category::Draw, None),
            ],
        )),
    );
    stub
}

async fn probe(ctx: &ToolContext, arguments: &Value) -> ToolOutput {
    call_async(ctx, "endgame_probe", arguments)
        .await
        .expect("answer")
}

async fn failure(ctx: &ToolContext, tool: &'static str, arguments: &Value) -> ErrorCode {
    let CallError::Tool(error) = call_async(ctx, tool, arguments)
        .await
        .expect_err("the call must fail")
    else {
        unreachable!("every refusal of these tools is a tool error")
    };
    assert!(error.hint().is_some(), "every refusal carries a hint");
    error.code()
}

#[tokio::test]
async fn the_local_tables_answer_with_the_moves_in_the_order_of_compare_moves() {
    let stub = tables_of(Source::Local);
    let ctx = bare().with_tablebase(
        Some(TablebaseHandle::ready(
            Arc::clone(&stub) as Arc<dyn PositionProbe>
        )),
        None,
    );
    let answer = probe(&ctx, &json!({ "fen": KQK })).await;
    let body = &answer.structured;
    assert_eq!(body["source"], "local");
    assert_eq!(body["pieces"], 3);
    assert_eq!(body["result"]["category"], "win");
    assert_eq!(body["result"]["dtz"], 12);
    assert_eq!(body["complete"], true);
    let moves = body["moves"].as_array().expect("moves");
    // The stub answers for every legal move, so the ordering is the one of
    // `compare_moves`: the fastest loss for the opponent first, the slower
    // one next, then the draw, then the moves with no result.
    let listed: Vec<&str> = moves
        .iter()
        .take(3)
        .map(|m| m["san"].as_str().expect("san"))
        .collect();
    assert_eq!(listed, ["Qa4+", "Qe5+", "Ke2"]);
    assert_eq!(moves[0]["result"]["category"], "win");
    assert_eq!(moves[0]["result"]["dtz"], 8);
    assert_eq!(stub.calls(), 1);
}

#[tokio::test]
async fn the_summary_names_the_result_and_the_best_move() {
    let ctx = bare().with_tablebase(
        Some(TablebaseHandle::ready(
            tables_of(Source::Local) as Arc<dyn PositionProbe>
        )),
        None,
    );
    let summary = probe(&ctx, &json!({ "fen": KQK })).await.summary;
    assert!(summary.contains("win"), "{summary}");
    assert!(summary.contains("Qa4+"), "{summary}");
    assert!(
        summary.len() <= 2048,
        "the summary fits the ceiling: {}",
        summary.len()
    );
}

#[tokio::test]
async fn the_moves_may_be_given_instead_of_the_fen() {
    let stub = Arc::new(StubProbe::new(5));
    let after = position("8/8/8/8/4k3/8/4K3/Q7 b - - 1 1");
    stub.answer(
        &after,
        Ok(report(
            &after,
            Source::Local,
            Evaluation {
                category: Category::Loss,
                dtz: Some(-10),
                dtz_rounded: true,
                dtm: None,
            },
            &[],
        )),
    );
    let ctx = bare().with_tablebase(
        Some(TablebaseHandle::ready(stub as Arc<dyn PositionProbe>)),
        None,
    );
    let answer = probe(&ctx, &json!({ "fen": KQK, "moves": ["Ke2"] })).await;
    assert_eq!(answer.structured["result"]["category"], "loss");
    assert_eq!(answer.structured["result"]["dtz_rounded"], true);
    assert_eq!(
        answer.structured["fen"], "8/8/8/8/4k3/8/4K3/Q7 b - - 1 1",
        "the answer names the position it looked up"
    );
}

#[tokio::test]
async fn a_host_with_no_tables_answers_not_configured() {
    let code = failure(&bare(), "endgame_probe", &json!({ "fen": KQK })).await;
    assert_eq!(code, ErrorCode::NotConfigured);
}

#[tokio::test]
async fn a_position_the_tables_do_not_cover_is_not_available() {
    let ctx = bare().with_tablebase(
        Some(TablebaseHandle::ready(
            Arc::new(StubProbe::new(3)) as Arc<dyn PositionProbe>
        )),
        None,
    );
    // The start position has 32 pieces; the stub covers 3.
    let code = failure(&ctx, "endgame_probe", &json!({})).await;
    assert_eq!(code, ErrorCode::NotAvailable);
}

#[tokio::test]
async fn a_position_the_tables_cover_but_do_not_hold_is_not_available() {
    let ctx = bare().with_tablebase(
        Some(TablebaseHandle::ready(
            Arc::new(StubProbe::new(5)) as Arc<dyn PositionProbe>
        )),
        None,
    );
    // The stub knows no position: the table of this material is missing.
    let code = failure(&ctx, "endgame_probe", &json!({ "fen": KQK })).await;
    assert_eq!(code, ErrorCode::NotAvailable);
}

#[tokio::test]
async fn an_online_lookup_the_host_did_not_allow_is_refused() {
    let ctx = bare().with_tablebase(
        Some(TablebaseHandle::ready(
            tables_of(Source::Local) as Arc<dyn PositionProbe>
        )),
        None,
    );
    let code = failure(
        &ctx,
        "endgame_probe",
        &json!({ "fen": KQK, "online": true }),
    )
    .await;
    assert_eq!(
        code,
        ErrorCode::NotAvailable,
        "the local tables do not answer an online call"
    );
}

#[tokio::test]
async fn the_online_source_answers_with_its_own_label() {
    let stub = tables_of(Source::Online);
    let ctx = bare().with_tablebase(None, Some(OnlineTables::new(stub as Arc<dyn OnlineProbe>)));
    let answer = probe(&ctx, &json!({ "fen": KQK, "online": true })).await;
    assert_eq!(answer.structured["source"], "online");
    assert_eq!(answer.structured["result"]["category"], "win");
}

#[tokio::test]
async fn an_illegal_move_is_refused_before_the_tables_are_asked() {
    let stub = tables_of(Source::Local);
    let ctx = bare().with_tablebase(
        Some(TablebaseHandle::ready(
            Arc::clone(&stub) as Arc<dyn PositionProbe>
        )),
        None,
    );
    let code = failure(
        &ctx,
        "endgame_probe",
        &json!({ "fen": KQK, "moves": ["Rd4"] }),
    )
    .await;
    assert_eq!(code, ErrorCode::IllegalMove);
    assert_eq!(stub.calls(), 0, "the tables were not read");
}

#[tokio::test]
async fn the_opening_of_a_line_comes_with_its_code_name_and_deviation() {
    let ctx = bare().with_eco(eco_book());
    let answer = call_async(
        &ctx,
        "opening_identify",
        &json!({ "moves": ["e4", "c5", "c3", "Nf6"] }),
    )
    .await
    .expect("answer");
    let opening = &answer.structured["opening"];
    assert_eq!(opening["code"], "B22");
    assert_eq!(opening["name"], "Sicilian Defence: Alapin Variation");
    assert_eq!(opening["line"], json!(["e4", "c5", "c3"]));
    assert_eq!(opening["matched_ply"], 3);
    // The entry ends at the position it matched, so the fourth half move is
    // already past the book.
    let deviation = &answer.structured["deviation"];
    assert_eq!(deviation["ply"], 4);
    assert_eq!(deviation["san"], "Nf6");
    assert!(answer.summary.contains("B22"), "{}", answer.summary);
}

#[tokio::test]
async fn a_line_that_stops_at_the_entry_has_no_deviation() {
    let ctx = bare().with_eco(eco_book());
    let answer = call_async(&ctx, "opening_identify", &json!({ "moves": ["e4", "e5"] }))
        .await
        .expect("answer");
    assert_eq!(answer.structured["opening"]["code"], "C20");
    assert!(
        answer.structured["deviation"].is_null(),
        "the line ends where C20 ends: {}",
        answer.structured
    );
}

#[tokio::test]
async fn a_line_given_from_a_fen_of_the_book_has_no_deviation() {
    let ctx = bare().with_eco(eco_book());
    // The position after 1.e4 c5, given as a FEN instead of the moves.
    let answer = call_async(
        &ctx,
        "opening_identify",
        &json!({ "fen": "rnbqkbnr/pp1ppppp/8/2p5/4P3/8/PPPP1PPP/RNBQKBNR w KQkq - 0 2" }),
    )
    .await
    .expect("answer");
    assert_eq!(answer.structured["opening"]["code"], "B20");
    assert!(
        answer.structured["deviation"].is_null(),
        "nothing was played past the book: {}",
        answer.structured
    );
}

#[tokio::test]
async fn a_transposition_finds_the_deepest_entry_without_a_deviation() {
    let ctx = bare().with_eco(eco_book());
    // 1.c3 c5 2.e4 reaches the position of 1.e4 c5 2.c3 in another order:
    // the line transposed **into** the book, it did not leave it.
    let answer = call_async(
        &ctx,
        "opening_identify",
        &json!({ "moves": ["c3", "c5", "e4"] }),
    )
    .await
    .expect("answer");
    assert_eq!(answer.structured["opening"]["code"], "B22");
    assert_eq!(answer.structured["opening"]["matched_ply"], 3);
    assert!(
        answer.structured["deviation"].is_null(),
        "a transposition is not a deviation: {}",
        answer.structured
    );
    assert!(
        !answer.summary.contains("leaves the book"),
        "the summary must not contradict the match: {}",
        answer.summary
    );
}

#[tokio::test]
async fn a_position_no_entry_covers_is_an_answer_with_no_opening() {
    let ctx = bare().with_eco(eco_book());
    let answer = call_async(&ctx, "opening_identify", &json!({ "moves": ["a3", "h6"] }))
        .await
        .expect("an uncovered position is not an error");
    assert!(answer.structured["opening"].is_null());
    assert!(answer.structured["deviation"].is_null());
    assert!(
        !answer.summary.is_empty(),
        "the answer still carries a summary"
    );
}

#[tokio::test]
async fn a_host_with_no_eco_file_answers_not_configured() {
    let code = failure(&bare(), "opening_identify", &json!({ "moves": ["e4"] })).await;
    assert_eq!(code, ErrorCode::NotConfigured);
}

#[tokio::test]
async fn an_illegal_move_of_a_line_is_refused_before_the_book_is_read() {
    let ctx = bare().with_eco(eco_book());
    let code = failure(
        &ctx,
        "opening_identify",
        &json!({ "moves": ["e4", "e5", "Qd8"] }),
    )
    .await;
    assert_eq!(code, ErrorCode::IllegalMove);
}
