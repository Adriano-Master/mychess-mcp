//! `engine_analyze.insert` and the study `node` of a `PositionRef` (spec
//! M10-1 sections 6.1 and 6.5, D4723, D4752).
//!
//! The engine is the scripted one of `mychess-engine`, so the lines are
//! whatever it answers; the tests read them back from the analysis and then
//! check that the study holds exactly those moves. What they pin is the
//! contract: the lines land as variations of the node, the first move of
//! each carries the evaluation and the provenance, nothing is promoted to
//! the main line, and a write that cannot happen costs no search.
#![allow(clippy::expect_used, clippy::unwrap_used)]

use mychess_app::llm_tools::chapter::{ChapterAddMovesParams, ChapterCreateParams};
use mychess_app::llm_tools::chapter::{add_moves_async, create_async};
use mychess_app::llm_tools::{
    AllowedEngine, CallError, EngineLimits, EnginePool, ErrorCode, ToolContext, ToolOutput,
    call_async,
};
use mychess_app::study::{StudyMeta, StudyStore};
use mychess_engine::EngineConfig;
use mychess_engine::testing::ScriptedEngine;
use serde_json::{Value, json};
use std::sync::Arc;

/// The study every test works on.
const STUDY: &str = "lines";

struct Rig {
    ctx: ToolContext,
    store: StudyStore,
    _dir: tempfile::TempDir,
}

/// A studies folder with one study and a scripted engine called `Fake`.
fn rig_with(read_only: bool, studies: bool) -> Rig {
    let dir = tempfile::tempdir().expect("tempdir");
    let store = StudyStore::new(dir.path().join("Studies"));
    drop(
        store
            .create(STUDY, StudyMeta::new("Lines"))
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
        .with_studies(studies.then(|| store.clone()))
        .with_annotator("MyChess MCP (test)")
        .with_read_only(read_only);
    Rig {
        ctx,
        store,
        _dir: dir,
    }
}

fn rig() -> Rig {
    rig_with(false, true)
}

async fn run(ctx: &ToolContext, args: Value) -> Result<ToolOutput, CallError> {
    call_async(ctx, "engine_analyze", &args).await
}

async fn ok(ctx: &ToolContext, args: Value) -> Value {
    run(ctx, args)
        .await
        .unwrap_or_else(|e| panic!("engine_analyze failed: {e}"))
        .structured
}

async fn code(ctx: &ToolContext, args: Value) -> ErrorCode {
    match run(ctx, args).await {
        Err(CallError::Tool(error)) => error.code(),
        Err(other) => panic!("unexpected error: {other}"),
        Ok(value) => panic!("the call should have failed: {value:?}"),
    }
}

/// A chapter whose main line is `moves`, and its number.
async fn chapter_with(ctx: &ToolContext, moves: &[&str]) -> u32 {
    let params: ChapterCreateParams =
        serde_json::from_value(json!({"study_id": STUDY, "name": "Main"})).expect("arguments");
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

/// The PGN of the study as it is on disk.
fn pgn(rig: &Rig) -> String {
    std::fs::read_to_string(rig.store.path_of(STUDY)).expect("read the pgn")
}

// ---------------------------------------------------------------------------
// The position of a node
// ---------------------------------------------------------------------------

#[tokio::test(start_paused = true)]
async fn a_node_names_the_position_the_line_reaches() {
    let r = rig();
    let chapter = chapter_with(&r.ctx, &["e4", "e5", "Nf3"]).await;
    let out = ok(
        &r.ctx,
        json!({
            "node": {"study_id": STUDY, "chapter": chapter, "path": ["e4", "e5"]},
            "depth": 2, "multipv": 1,
        }),
    )
    .await;
    // The position after 1.e4 e5, which is White to move on move 2.
    assert_eq!(
        out["fen"],
        "rnbqkbnr/pppp1ppp/8/4p3/4P3/8/PPPP1PPP/RNBQKBNR w KQkq - 0 2"
    );
}

#[tokio::test(start_paused = true)]
async fn a_node_together_with_a_fen_is_refused() {
    let r = rig();
    let chapter = chapter_with(&r.ctx, &["e4"]).await;
    assert_eq!(
        code(
            &r.ctx,
            json!({
                "fen": "8/8/8/8/8/8/8/K6k w - - 0 1",
                "node": {"study_id": STUDY, "chapter": chapter, "path": []},
                "depth": 2,
            })
        )
        .await,
        ErrorCode::InvalidArguments
    );
}

#[tokio::test(start_paused = true)]
async fn a_path_no_node_has_fails_the_call() {
    let r = rig();
    let chapter = chapter_with(&r.ctx, &["e4", "e5"]).await;
    assert_eq!(
        code(
            &r.ctx,
            json!({
                "node": {"study_id": STUDY, "chapter": chapter, "path": ["d4"]},
                "depth": 2,
            })
        )
        .await,
        ErrorCode::PathNotFound
    );
}

#[tokio::test(start_paused = true)]
async fn a_node_of_a_study_that_is_not_there_is_an_unknown_study() {
    let r = rig();
    assert_eq!(
        code(
            &r.ctx,
            json!({
                "node": {"study_id": "ghost", "chapter": 1, "path": []},
                "depth": 2,
            })
        )
        .await,
        ErrorCode::UnknownStudy
    );
}

#[tokio::test(start_paused = true)]
async fn a_node_without_a_studies_folder_is_not_configured() {
    let r = rig_with(false, false);
    assert_eq!(
        code(
            &r.ctx,
            json!({
                "node": {"study_id": STUDY, "chapter": 1, "path": []},
                "depth": 2,
            })
        )
        .await,
        ErrorCode::NotConfigured
    );
}

// ---------------------------------------------------------------------------
// insert
// ---------------------------------------------------------------------------

#[tokio::test(start_paused = true)]
async fn insert_writes_the_best_line_as_a_variation_of_the_node() {
    let r = rig();
    let chapter = chapter_with(&r.ctx, &["e4", "e5"]).await;
    let out = ok(
        &r.ctx,
        json!({
            "node": {"study_id": STUDY, "chapter": chapter, "path": ["e4"]},
            "depth": 3, "multipv": 1,
            "insert": {"max_plies": 4},
        }),
    )
    .await;
    let inserted = &out["inserted"];
    assert!(!inserted.is_null(), "nothing was inserted: {out}");
    assert_eq!(inserted["paths"].as_array().expect("paths").len(), 1);
    assert!(
        inserted["revision"].as_str().is_some_and(|r| r.len() == 16),
        "the revision is not a 16 digit hash: {inserted}"
    );
    // The line the engine gave is the one the study now holds.
    let pv: Vec<String> = out["lines"][0]["pv_san"]
        .as_array()
        .expect("pv")
        .iter()
        .take(4)
        .map(|m| m.as_str().expect("san").to_owned())
        .collect();
    let path: Vec<String> = inserted["paths"][0]
        .as_array()
        .expect("path")
        .iter()
        .map(|m| m.as_str().expect("san").to_owned())
        .collect();
    assert_eq!(path.first(), Some(&"e4".to_owned()), "{path:?}");
    assert_eq!(&path[1..], &pv[..], "the line is not the engine's PV");
    let text = pgn(&r);
    assert!(text.contains("[%eval "), "no evaluation written: {text}");
    assert!(
        text.contains("Fake, depth 3"),
        "no provenance written: {text}"
    );
}

#[tokio::test(start_paused = true)]
async fn a_second_insert_replaces_the_provenance_instead_of_stacking_it() {
    let r = rig();
    let chapter = chapter_with(&r.ctx, &["e4"]).await;
    let node = json!({"study_id": STUDY, "chapter": chapter, "path": []});
    for depth in [3, 5] {
        ok(
            &r.ctx,
            json!({"node": node, "depth": depth, "multipv": 1, "insert": {"max_plies": 2}}),
        )
        .await;
    }
    let text = pgn(&r);
    assert_eq!(
        text.matches("Fake, depth").count(),
        1,
        "the provenance piled up: {text}"
    );
    assert!(text.contains("Fake, depth 5."), "{text}");
    assert_eq!(
        text.matches("[%eval").count(),
        1,
        "the evaluation piled up: {text}"
    );
}

#[tokio::test(start_paused = true)]
async fn insert_cuts_the_line_at_max_plies() {
    let r = rig();
    let chapter = chapter_with(&r.ctx, &["e4"]).await;
    let out = ok(
        &r.ctx,
        json!({
            "node": {"study_id": STUDY, "chapter": chapter, "path": []},
            "depth": 6, "multipv": 1,
            "insert": {"max_plies": 2},
        }),
    )
    .await;
    let path = out["inserted"]["paths"][0].as_array().expect("path").len();
    assert_eq!(path, 2, "the line was not cut at max_plies: {out}");
}

#[tokio::test(start_paused = true)]
async fn insert_writes_as_many_lines_as_asked() {
    let r = rig();
    let chapter = chapter_with(&r.ctx, &["e4"]).await;
    let out = ok(
        &r.ctx,
        json!({
            "node": {"study_id": STUDY, "chapter": chapter, "path": []},
            "depth": 3, "multipv": 3,
            "insert": {"lines": 2, "max_plies": 3},
        }),
    )
    .await;
    assert_eq!(out["inserted"]["paths"].as_array().expect("paths").len(), 2);
}

#[tokio::test(start_paused = true)]
async fn insert_keeps_the_main_line_first() {
    let r = rig();
    // 1.e4 is the main line; the engine's line branches from the start.
    let chapter = chapter_with(&r.ctx, &["e4", "e5"]).await;
    let before = pgn(&r);
    assert!(before.contains("1. e4 e5"), "{before}");
    ok(
        &r.ctx,
        json!({
            "node": {"study_id": STUDY, "chapter": chapter, "path": []},
            "depth": 3, "multipv": 3,
            "insert": {"lines": 3, "max_plies": 2},
        }),
    )
    .await;
    let after = pgn(&r);
    assert!(
        after.contains("1. e4"),
        "the main line no longer starts the chapter: {after}"
    );
    // Whatever the engine liked, nothing was promoted over the main line.
    let first_move = after
        .lines()
        .find(|line| line.starts_with("1. "))
        .unwrap_or_default();
    assert!(
        first_move.starts_with("1. e4"),
        "a variation was promoted: {after}"
    );
}

#[tokio::test(start_paused = true)]
async fn insert_needs_a_node() {
    let r = rig();
    assert_eq!(
        code(
            &r.ctx,
            json!({"fen": "rnbqkbnr/pppppppp/8/8/8/8/PPPPPPPP/RNBQKBNR w KQkq - 0 1",
                   "depth": 2, "insert": {}})
        )
        .await,
        ErrorCode::InvalidArguments
    );
}

#[tokio::test(start_paused = true)]
async fn insert_refuses_more_lines_than_the_search_returns() {
    let r = rig();
    let chapter = chapter_with(&r.ctx, &["e4"]).await;
    assert_eq!(
        code(
            &r.ctx,
            json!({
                "node": {"study_id": STUDY, "chapter": chapter, "path": []},
                "depth": 2, "multipv": 1,
                "insert": {"lines": 3},
            })
        )
        .await,
        ErrorCode::InvalidArguments
    );
}

#[tokio::test(start_paused = true)]
async fn insert_refuses_a_line_longer_than_the_ceiling() {
    let r = rig();
    let chapter = chapter_with(&r.ctx, &["e4"]).await;
    assert_eq!(
        code(
            &r.ctx,
            json!({
                "node": {"study_id": STUDY, "chapter": chapter, "path": []},
                "depth": 2,
                "insert": {"max_plies": 41},
            })
        )
        .await,
        ErrorCode::LimitExceeded
    );
}

#[tokio::test(start_paused = true)]
async fn insert_is_refused_on_a_read_only_server() {
    let r = rig_with(true, true);
    let chapter = chapter_with(&r.ctx, &["e4"]).await;
    assert_eq!(
        code(
            &r.ctx,
            json!({
                "node": {"study_id": STUDY, "chapter": chapter, "path": []},
                "depth": 2,
                "insert": {},
            })
        )
        .await,
        ErrorCode::ReadOnly
    );
}

#[tokio::test(start_paused = true)]
async fn a_stale_revision_stops_the_write() {
    let r = rig();
    let chapter = chapter_with(&r.ctx, &["e4"]).await;
    assert_eq!(
        code(
            &r.ctx,
            json!({
                "node": {"study_id": STUDY, "chapter": chapter, "path": []},
                "depth": 2,
                "insert": {"expected_revision": "0000000000000000"},
            })
        )
        .await,
        ErrorCode::RevisionConflict
    );
}

#[tokio::test(start_paused = true)]
async fn a_refused_insert_leaves_the_study_untouched() {
    let r = rig();
    let chapter = chapter_with(&r.ctx, &["e4", "e5"]).await;
    let before = pgn(&r);
    let refused = code(
        &r.ctx,
        json!({
            "node": {"study_id": STUDY, "chapter": chapter, "path": []},
            "depth": 2,
            "insert": {"max_plies": 99},
        }),
    )
    .await;
    assert_eq!(refused, ErrorCode::LimitExceeded);
    assert_eq!(pgn(&r), before, "the file changed on a refused call");
}

#[tokio::test(start_paused = true)]
async fn an_analysis_without_insert_writes_nothing() {
    let r = rig();
    let chapter = chapter_with(&r.ctx, &["e4"]).await;
    let before = pgn(&r);
    let out = ok(
        &r.ctx,
        json!({
            "node": {"study_id": STUDY, "chapter": chapter, "path": []},
            "depth": 2, "multipv": 1,
        }),
    )
    .await;
    assert!(out["inserted"].is_null(), "{out}");
    assert_eq!(pgn(&r), before);
}
