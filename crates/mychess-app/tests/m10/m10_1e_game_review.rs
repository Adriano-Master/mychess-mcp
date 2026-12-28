//! `game_review`, `job_status` and `job_cancel` (spec M10-1 section 6.9,
//! D4724, D4725).
//!
//! The engine is the scripted one of `mychess-engine`, so the evaluations are
//! whatever it answers; what the tests pin is the contract: the tool answers a
//! job at once, the job reports one verdict per move of the range, the
//! accuracies and the counts come with it, and `write` only touches a study
//! chapter, only what it was asked for and only the plies of the range.
#![allow(clippy::expect_used, clippy::unwrap_used)]

use std::sync::Arc;

use mychess_app::llm_tools::chapter::{
    ChapterAddMovesParams, ChapterCreateParams, add_moves_async, create_async,
};
use mychess_app::llm_tools::{
    AllowedEngine, CallError, EngineLimits, EnginePool, ErrorCode, ToolContext, ToolOutput,
    call_async,
};
use mychess_app::study::{StudyMeta, StudyStore};
use mychess_engine::EngineConfig;
use mychess_engine::testing::ScriptedEngine;
use serde_json::{Value, json};

/// The study every test works on.
const STUDY: &str = "games";

/// A search short enough to keep the tests quick; the clock is paused, so it
/// costs no real time, and the fake engine answers at once.
const FAST: f64 = 0.01;

struct Rig {
    ctx: ToolContext,
    store: StudyStore,
    _dir: tempfile::TempDir,
}

/// A studies folder with one study and a scripted engine called `Fake`.
fn rig_with(read_only: bool) -> Rig {
    let dir = tempfile::tempdir().expect("tempdir");
    let store = StudyStore::new(dir.path().join("Studies"));
    drop(
        store
            .create(STUDY, StudyMeta::new("Games"))
            .expect("create study"),
    );
    let scripted: ScriptedEngine = ScriptedEngine::builder().name("Fake").build();
    let engine = scripted.clone();
    let pool = EnginePool::with_launcher(Arc::new(move |config: EngineConfig| {
        let engine = engine.clone();
        Box::pin(async move { engine.start(config).await })
    }));
    let allowed = vec![
        AllowedEngine::new("Fake", EngineConfig::new("Fake").with_name("Fake"))
            .with_available(true),
    ];
    let ctx = ToolContext::new(allowed, None, EngineLimits::new(30, 2, 64), pool)
        .with_studies(Some(store.clone()))
        .with_annotator("MyChess MCP (test)")
        .with_read_only(read_only);
    Rig {
        ctx,
        store,
        _dir: dir,
    }
}

fn rig() -> Rig {
    rig_with(false)
}

async fn run(ctx: &ToolContext, tool: &str, args: Value) -> Result<ToolOutput, CallError> {
    call_async(ctx, tool, &args).await
}

async fn ok(ctx: &ToolContext, tool: &str, args: Value) -> Value {
    run(ctx, tool, args)
        .await
        .unwrap_or_else(|e| panic!("{tool} failed: {e}"))
        .structured
}

async fn code(ctx: &ToolContext, tool: &str, args: Value) -> ErrorCode {
    match run(ctx, tool, args).await {
        Err(CallError::Tool(error)) => error.code(),
        Err(other) => panic!("unexpected error: {other}"),
        Ok(value) => panic!("the call should have failed: {value:?}"),
    }
}

/// A chapter whose main line is `moves`, and its number.
async fn chapter_with(ctx: &ToolContext, moves: &[&str]) -> u32 {
    let params: ChapterCreateParams =
        serde_json::from_value(json!({"study_id": STUDY, "name": "Game"})).expect("arguments");
    let created = create_async(ctx, &params).await.expect("create chapter");
    let number = created.chapter;
    if !moves.is_empty() {
        let params: ChapterAddMovesParams = serde_json::from_value(json!({
            "study_id": STUDY, "chapter": number, "after": [], "moves": moves,
        }))
        .expect("arguments");
        add_moves_async(ctx, &params).await.expect("add moves");
    }
    number
}

/// Starts a review and waits for its outcome.
async fn review(ctx: &ToolContext, mut args: Value) -> (Value, Value) {
    if args.get("seconds_per_move").is_none() && args.get("depth").is_none() {
        args["seconds_per_move"] = json!(FAST);
    }
    let started = ok(ctx, "game_review", args).await;
    let job_id = started["job_id"].as_str().expect("job_id").to_owned();
    let report = ok(
        ctx,
        "job_status",
        json!({ "job_id": job_id, "wait_seconds": 20 }),
    )
    .await;
    (started, report)
}

/// The movetext of a one-game PGN: everything after the blank line.
fn movetext(text: &str) -> String {
    text.split_once("\n\n")
        .map_or_else(|| text.to_owned(), |(_, moves)| moves.to_owned())
}

/// The same game as a PGN text: the reader wants a header.
const PGN_GAME: &str =
    "[Event \"Test\"]\n[White \"A\"]\n[Black \"B\"]\n[Result \"*\"]\n\n1. e4 e5 2. Nf3 *\n";

/// The PGN of the study as it is on disk.
fn pgn(rig: &Rig) -> String {
    std::fs::read_to_string(rig.store.path_of(STUDY)).expect("read the pgn")
}

// ---------------------------------------------------------------------------
// The review itself
// ---------------------------------------------------------------------------

#[tokio::test(start_paused = true)]
async fn a_review_answers_a_job_and_the_job_answers_the_report() {
    let rig = rig();
    let chapter = chapter_with(&rig.ctx, &["e4", "e5", "Nf3", "Nc6"]).await;
    let (started, report) = review(
        &rig.ctx,
        json!({"game": {"study_id": STUDY, "chapter": chapter}}),
    )
    .await;
    // Five positions: the start and the one after each of the four moves.
    assert_eq!(started["positions"], 5);
    assert!(started["estimated_seconds"].as_u64().expect("seconds") >= 1);
    assert_eq!(report["kind"], "game_review");
    assert_eq!(report["state"], "done", "{report}");
    assert_eq!(report["progress"]["total"], 5);
    let result = &report["result"];
    let moves = result["moves"].as_array().expect("moves");
    assert_eq!(moves.len(), 4, "{result}");
    assert_eq!(moves[0]["ply"], 1);
    assert_eq!(moves[0]["san"], "e4");
    assert_eq!(moves[0]["side"], "white");
    assert_eq!(moves[1]["side"], "black");
    assert!(moves[0]["class"].is_string(), "{result}");
    assert!(moves[0]["eval_before"]["text"].is_string(), "{result}");
    assert!(moves[0]["win_loss"].is_number(), "{result}");
    assert_eq!(result["engine"]["name"], "Fake");
    assert_eq!(result["engine"]["seconds_per_move"], FAST);
    // Every class of a side adds up to the moves it played.
    let white: u64 = result["counts"]["white"]
        .as_object()
        .expect("counts")
        .values()
        .map(|v| v.as_u64().unwrap_or_default())
        .sum();
    assert_eq!(white, 2, "{result}");
}

#[tokio::test(start_paused = true)]
async fn a_pgn_and_a_chapter_give_the_same_verdicts() {
    let rig = rig();
    let chapter = chapter_with(&rig.ctx, &["e4", "e5", "Nf3"]).await;
    let (_, from_chapter) = review(
        &rig.ctx,
        json!({"game": {"study_id": STUDY, "chapter": chapter}}),
    )
    .await;
    let (_, from_pgn) = review(&rig.ctx, json!({"game": {"pgn": PGN_GAME}})).await;
    // The depth the fake engine reaches in a fixed time is not pinned, so
    // the lines may differ in length; the verdicts may not.
    assert_eq!(
        verdicts(&from_chapter),
        verdicts(&from_pgn),
        "the same game reviewed two ways"
    );
}

/// The ply, SAN, side and class of every move of a report.
fn verdicts(report: &Value) -> Vec<Value> {
    report["result"]["moves"]
        .as_array()
        .expect("moves")
        .iter()
        .map(|m| json!([m["ply"], m["san"], m["side"], m["class"]]))
        .collect()
}

#[tokio::test(start_paused = true)]
async fn a_range_reviews_only_its_plies() {
    let rig = rig();
    let chapter = chapter_with(&rig.ctx, &["e4", "e5", "Nf3", "Nc6", "Bb5"]).await;
    let (started, report) = review(
        &rig.ctx,
        json!({
            "game": {"study_id": STUDY, "chapter": chapter},
            "from_ply": 3, "to_ply": 4,
        }),
    )
    .await;
    // Positions 2, 3 and 4: the one before ply 3 and the ones after each move.
    assert_eq!(started["positions"], 3);
    let moves = report["result"]["moves"].as_array().expect("moves");
    assert_eq!(moves.len(), 2, "{report}");
    assert_eq!(moves[0]["ply"], 3);
    assert_eq!(moves[0]["san"], "Nf3");
    assert_eq!(moves[1]["ply"], 4);
    assert_eq!(moves[1]["san"], "Nc6");
}

#[tokio::test(start_paused = true)]
async fn side_chooses_whose_key_moments_are_listed() {
    let rig = rig();
    let chapter = chapter_with(&rig.ctx, &["e4", "e5", "Qh5", "Nf6", "Qxe5+"]).await;
    let (_, white) = review(
        &rig.ctx,
        json!({
            "game": {"study_id": STUDY, "chapter": chapter}, "side": "white",
        }),
    )
    .await;
    let (_, black) = review(
        &rig.ctx,
        json!({
            "game": {"study_id": STUDY, "chapter": chapter}, "side": "black",
        }),
    )
    .await;
    let plies = |report: &Value| -> Vec<u64> {
        report["result"]["key_moments"]
            .as_array()
            .expect("key_moments")
            .iter()
            .filter_map(Value::as_u64)
            .collect()
    };
    assert!(plies(&white).iter().all(|ply| ply % 2 == 1), "{white}");
    assert!(plies(&black).iter().all(|ply| ply % 2 == 0), "{black}");
    // Both sides always get an accuracy, whatever `side` says.
    assert!(white["result"]["accuracy"].is_object(), "{white}");
}

// ---------------------------------------------------------------------------
// Writing into the chapter
// ---------------------------------------------------------------------------

#[tokio::test(start_paused = true)]
async fn write_stores_the_evaluations_in_the_chapter() {
    let rig = rig();
    let chapter = chapter_with(&rig.ctx, &["e4", "e5", "Nf3", "Nc6"]).await;
    let before = pgn(&rig);
    assert!(!before.contains("[%eval"), "{before}");
    let (_, report) = review(
        &rig.ctx,
        json!({
            "game": {"study_id": STUDY, "chapter": chapter},
            "write": {},
        }),
    )
    .await;
    let written = &report["result"]["written"];
    assert_eq!(written["evals"], 4, "{report}");
    assert_eq!(written["revision"].as_str().expect("revision").len(), 16);
    let after = pgn(&rig);
    assert_eq!(
        after.matches("[%eval").count(),
        4,
        "one evaluation per move: {after}"
    );
}

#[tokio::test(start_paused = true)]
async fn write_only_does_what_it_was_asked_for() {
    let rig = rig();
    let chapter = chapter_with(&rig.ctx, &["e4", "e5", "Qh5", "Nf6", "Qxe5+"]).await;
    let (_, report) = review(
        &rig.ctx,
        json!({
            "game": {"study_id": STUDY, "chapter": chapter},
            "write": {"evals": false, "nags": true, "variations": false},
        }),
    )
    .await;
    let written = &report["result"]["written"];
    assert_eq!(written["evals"], 0, "{report}");
    assert_eq!(written["variations"], 0, "{report}");
    let after = pgn(&rig);
    assert!(!after.contains("[%eval"), "{after}");
    // The `(test)` of the Annotator tag is not movetext: only the moves count.
    assert!(
        !movetext(&after).contains('('),
        "no variation was asked for: {after}"
    );
}

#[tokio::test(start_paused = true)]
async fn write_stays_inside_the_range() {
    let rig = rig();
    let chapter = chapter_with(&rig.ctx, &["e4", "e5", "Nf3", "Nc6"]).await;
    let (_, report) = review(
        &rig.ctx,
        json!({
            "game": {"study_id": STUDY, "chapter": chapter},
            "from_ply": 3,
            "write": {},
        }),
    )
    .await;
    assert_eq!(report["result"]["written"]["evals"], 2, "{report}");
    let after = pgn(&rig);
    assert_eq!(after.matches("[%eval").count(), 2, "{after}");
}

#[tokio::test(start_paused = true)]
async fn a_stale_revision_refuses_the_write() {
    let rig = rig();
    let chapter = chapter_with(&rig.ctx, &["e4", "e5"]).await;
    let (_, report) = review(
        &rig.ctx,
        json!({
            "game": {"study_id": STUDY, "chapter": chapter},
            "write": {"expected_revision": "0000000000000000"},
        }),
    )
    .await;
    assert_eq!(report["state"], "failed", "{report}");
    assert_eq!(report["error"]["code"], "revision_conflict", "{report}");
    let after = pgn(&rig);
    assert!(!after.contains("[%eval"), "nothing was written: {after}");
}

#[tokio::test(start_paused = true)]
async fn write_needs_a_study_chapter() {
    let rig = rig();
    assert_eq!(
        code(
            &rig.ctx,
            "game_review",
            json!({"game": {"pgn": PGN_GAME}, "write": {}}),
        )
        .await,
        ErrorCode::InvalidArguments
    );
    assert_eq!(
        code(
            &rig.ctx,
            "game_review",
            json!({"game": {"base": "nope", "number": 1}, "write": {}}),
        )
        .await,
        ErrorCode::InvalidArguments
    );
}

#[tokio::test(start_paused = true)]
async fn a_read_only_host_refuses_the_write_but_not_the_review() {
    let rig = rig_with(true);
    let chapter = chapter_with(&rig.ctx, &["e4", "e5"]).await;
    assert_eq!(
        code(
            &rig.ctx,
            "game_review",
            json!({
                "game": {"study_id": STUDY, "chapter": chapter},
                "write": {},
            }),
        )
        .await,
        ErrorCode::ReadOnly
    );
    let (_, report) = review(
        &rig.ctx,
        json!({"game": {"study_id": STUDY, "chapter": chapter}}),
    )
    .await;
    assert_eq!(report["state"], "done", "{report}");
}

// ---------------------------------------------------------------------------
// The arguments
// ---------------------------------------------------------------------------

#[tokio::test(start_paused = true)]
async fn the_limits_are_checked_before_an_engine_starts() {
    let rig = rig();
    let chapter = chapter_with(&rig.ctx, &["e4", "e5"]).await;
    let game = json!({"study_id": STUDY, "chapter": chapter});
    for (args, expected) in [
        (
            json!({"game": game, "seconds_per_move": 11}),
            ErrorCode::LimitExceeded,
        ),
        (json!({"game": game, "depth": 5}), ErrorCode::LimitExceeded),
        (json!({"game": game, "depth": 31}), ErrorCode::LimitExceeded),
        (
            json!({"game": game, "seconds_per_move": 1, "depth": 12}),
            ErrorCode::InvalidArguments,
        ),
        (
            json!({"game": game, "seconds_per_move": 0}),
            ErrorCode::InvalidArguments,
        ),
        (
            json!({"game": game, "from_ply": 3, "to_ply": 2}),
            ErrorCode::InvalidArguments,
        ),
        (
            json!({"game": game, "from_ply": 9}),
            ErrorCode::InvalidArguments,
        ),
    ] {
        assert_eq!(
            code(&rig.ctx, "game_review", args.clone()).await,
            expected,
            "{args}"
        );
    }
}

#[tokio::test(start_paused = true)]
async fn a_game_comes_from_one_place_only() {
    let rig = rig();
    let chapter = chapter_with(&rig.ctx, &["e4"]).await;
    for game in [
        json!({"study_id": STUDY, "chapter": chapter, "pgn": PGN_GAME}),
        json!({"study_id": STUDY}),
        json!({"base": "nope"}),
        json!({}),
    ] {
        assert_eq!(
            code(&rig.ctx, "game_review", json!({ "game": game.clone() })).await,
            ErrorCode::InvalidArguments,
            "{game}"
        );
    }
}

#[tokio::test(start_paused = true)]
async fn a_game_without_moves_has_nothing_to_review() {
    let rig = rig();
    let chapter = chapter_with(&rig.ctx, &[]).await;
    assert_eq!(
        code(
            &rig.ctx,
            "game_review",
            json!({"game": {"study_id": STUDY, "chapter": chapter}}),
        )
        .await,
        ErrorCode::InvalidArguments
    );
}

#[tokio::test(start_paused = true)]
async fn an_unknown_study_or_chapter_is_reported_by_the_call() {
    let rig = rig();
    assert_eq!(
        code(
            &rig.ctx,
            "game_review",
            json!({"game": {"study_id": "nope", "chapter": 1}}),
        )
        .await,
        ErrorCode::UnknownStudy
    );
    assert_eq!(
        code(
            &rig.ctx,
            "game_review",
            json!({"game": {"study_id": STUDY, "chapter": 9}}),
        )
        .await,
        ErrorCode::UnknownChapter
    );
}

#[tokio::test(start_paused = true)]
async fn an_unknown_engine_is_reported_by_the_call() {
    let rig = rig();
    let chapter = chapter_with(&rig.ctx, &["e4"]).await;
    assert_eq!(
        code(
            &rig.ctx,
            "game_review",
            json!({
                "game": {"study_id": STUDY, "chapter": chapter},
                "engine": "Nope",
            }),
        )
        .await,
        ErrorCode::EngineUnavailable
    );
}

// ---------------------------------------------------------------------------
// The jobs
// ---------------------------------------------------------------------------

#[tokio::test(start_paused = true)]
async fn an_unknown_job_is_an_unknown_handle() {
    let rig = rig();
    assert_eq!(
        code(&rig.ctx, "job_status", json!({"job_id": "job-404"})).await,
        ErrorCode::UnknownHandle
    );
    assert_eq!(
        code(&rig.ctx, "job_cancel", json!({"job_id": "job-404"})).await,
        ErrorCode::UnknownHandle
    );
}

#[tokio::test(start_paused = true)]
async fn a_wait_over_the_ceiling_is_refused() {
    let rig = rig();
    let chapter = chapter_with(&rig.ctx, &["e4"]).await;
    let started = ok(
        &rig.ctx,
        "game_review",
        json!({
            "game": {"study_id": STUDY, "chapter": chapter},
            "seconds_per_move": FAST,
        }),
    )
    .await;
    let job_id = started["job_id"].as_str().expect("job_id").to_owned();
    assert_eq!(
        code(
            &rig.ctx,
            "job_status",
            json!({"job_id": job_id, "wait_seconds": 21}),
        )
        .await,
        ErrorCode::InvalidArguments
    );
}

#[tokio::test(start_paused = true)]
async fn cancelling_a_finished_job_keeps_its_state() {
    let rig = rig();
    let chapter = chapter_with(&rig.ctx, &["e4", "e5"]).await;
    let (started, report) = review(
        &rig.ctx,
        json!({"game": {"study_id": STUDY, "chapter": chapter}}),
    )
    .await;
    assert_eq!(report["state"], "done", "{report}");
    let job_id = started["job_id"].as_str().expect("job_id");
    let cancelled = ok(&rig.ctx, "job_cancel", json!({ "job_id": job_id })).await;
    assert_eq!(cancelled["state"], "done", "{cancelled}");
}
