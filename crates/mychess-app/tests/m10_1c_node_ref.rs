//! The study `node` of a `PositionRef` across the tools that take a
//! position (spec M10-1 section 6.1, D4712 and D4752).
//!
//! `engine_analyze` has its own file (`m10_1c_engine_insert`); this one
//! covers the rest of the surface: `position_describe`, `endgame_probe`,
//! `opening_identify`, `opening_explore` and `db_search_position` all name
//! the same position whether it is given as a FEN, as moves or as a node of
//! a chapter.
#![allow(clippy::expect_used, clippy::unwrap_used)]

use std::path::{Path, PathBuf};

use mychess_app::llm_tools::chapter::{
    ChapterAddMovesParams, ChapterCreateParams, add_moves_async, create_async,
};
use mychess_app::llm_tools::{
    AllowedBase, BaseFormat, CallError, EngineLimits, EnginePool, ErrorCode, ToolContext,
    ToolOutput, call, call_async,
};
use mychess_app::study::{StudyMeta, StudyStore};
use serde_json::{Value, json};

const STUDY: &str = "lines";

/// Two games that start with 1.e4 e5, so the tree and the searches have
/// something to find at the node the tests use.
const GAMES: &str = "[Event \"Candidates\"]\n[Site \"London\"]\n[Date \"2024.04.10\"]\n\
    [Round \"7\"]\n[White \"Alpha, A\"]\n[Black \"Beta, B\"]\n[Result \"1-0\"]\n\n\
    1. e4 e5 2. Nf3 Nc6 1-0\n\n\
    [Event \"Open\"]\n[Site \"Lisbon\"]\n[Date \"2023.09.01\"]\n[Round \"1\"]\n\
    [White \"Gamma, G\"]\n[Black \"Delta, D\"]\n[Result \"0-1\"]\n\n1. e4 e5 2. Bc4 Nf6 0-1\n";

struct Rig {
    ctx: ToolContext,
    _dir: tempfile::TempDir,
}

fn rig(studies: bool) -> Rig {
    let dir = tempfile::tempdir().expect("tempdir");
    let store = StudyStore::new(dir.path().join("Studies"));
    drop(
        store
            .create(STUDY, StudyMeta::new("Lines"))
            .expect("create study"),
    );
    let base = make_si4(dir.path(), "twic", GAMES);
    let ctx = ToolContext::new(
        Vec::new(),
        None,
        EngineLimits::new(1, 1, 16),
        EnginePool::new(),
    )
    .with_studies(studies.then(|| store.clone()))
    .with_annotator("MyChess MCP (test)")
    .with_databases(vec![AllowedBase::from_file(
        "twic",
        "twic",
        BaseFormat::Si4,
        "home:Databases/twic.si4",
        base,
    )]);
    Rig { ctx, _dir: dir }
}

fn make_si4(dir: &Path, name: &str, pgn: &str) -> PathBuf {
    use mychess_db::si4::Si4Writer;
    use mychess_db::{CancelToken, ImportOptions, NoProgress, import_pgn};

    let base = dir.join(name);
    let mut writer = Si4Writer::create(&base, 0).expect("create si4");
    import_pgn(
        pgn.as_bytes(),
        &mut writer,
        &ImportOptions::default(),
        None,
        &mut NoProgress,
        &CancelToken::new(),
    )
    .expect("import");
    drop(writer);
    base.with_extension("si4")
}

async fn run(ctx: &ToolContext, name: &str, args: Value) -> Result<ToolOutput, CallError> {
    call_async(ctx, name, &args).await
}

async fn ok(ctx: &ToolContext, name: &str, args: Value) -> Value {
    run(ctx, name, args)
        .await
        .unwrap_or_else(|e| panic!("{name} failed: {e}"))
        .structured
}

async fn code(ctx: &ToolContext, name: &str, args: Value) -> ErrorCode {
    match run(ctx, name, args).await {
        Err(CallError::Tool(error)) => error.code(),
        Err(other) => panic!("unexpected error: {other}"),
        Ok(value) => panic!("{name} should have failed: {value:?}"),
    }
}

/// A chapter whose main line is `moves`, and its number.
async fn chapter_with(ctx: &ToolContext, moves: &[&str]) -> u32 {
    let params: ChapterCreateParams =
        serde_json::from_value(json!({"study_id": STUDY, "name": "Main"})).expect("arguments");
    let created = create_async(ctx, &params).await.expect("create chapter");
    let number = created.chapter;
    let params: ChapterAddMovesParams = serde_json::from_value(json!({
        "study_id": STUDY, "chapter": number, "after": [], "moves": moves,
    }))
    .expect("arguments");
    add_moves_async(ctx, &params).await.expect("add moves");
    number
}

/// The node of the position after 1.e4 e5 in a chapter that holds it.
async fn open_game(ctx: &ToolContext) -> Value {
    let chapter = chapter_with(ctx, &["e4", "e5", "Nf3", "Nc6"]).await;
    json!({"study_id": STUDY, "chapter": chapter, "path": ["e4", "e5"]})
}

// ---------------------------------------------------------------------------
// position_describe
// ---------------------------------------------------------------------------

#[tokio::test]
async fn a_node_describes_the_same_position_as_its_moves() {
    let r = rig(true);
    let node = open_game(&r.ctx).await;
    let by_node = ok(&r.ctx, "position_describe", json!({"node": node})).await;
    let by_moves = ok(&r.ctx, "position_describe", json!({"moves": ["e4", "e5"]})).await;
    assert_eq!(by_node, by_moves);
}

#[tokio::test]
async fn a_node_describes_the_motifs_of_the_last_move_of_the_line() {
    let r = rig(true);
    let node = open_game(&r.ctx).await;
    let by_node = ok(
        &r.ctx,
        "position_describe",
        json!({"node": node, "detail": "full"}),
    )
    .await;
    let by_moves = ok(
        &r.ctx,
        "position_describe",
        json!({"moves": ["e4", "e5"], "detail": "full"}),
    )
    .await;
    // The motifs depend on the move that was just played, so the node has to
    // carry the line and not only the final board.
    assert_eq!(by_node["motifs"], by_moves["motifs"]);
    assert!(!by_node["motifs"].is_null());
}

#[tokio::test]
async fn the_root_of_a_chapter_is_its_start_position() {
    let r = rig(true);
    let chapter = chapter_with(&r.ctx, &["e4", "e5"]).await;
    let out = ok(
        &r.ctx,
        "position_describe",
        json!({"node": {"study_id": STUDY, "chapter": chapter, "path": []}}),
    )
    .await;
    assert_eq!(
        out["fen"],
        "rnbqkbnr/pppppppp/8/8/8/8/PPPPPPPP/RNBQKBNR w KQkq - 0 1"
    );
}

#[tokio::test]
async fn describing_a_node_without_the_host_says_so() {
    // The synchronous `call` has no studies folder to read.
    let error = match call(
        "position_describe",
        &json!({"node": {"study_id": STUDY, "chapter": 1, "path": []}}),
    ) {
        Err(CallError::Tool(error)) => error.code(),
        other => panic!("expected a tool error, got {other:?}"),
    };
    assert_eq!(error, ErrorCode::NotConfigured);
}

#[tokio::test]
async fn a_node_is_routed_to_the_host_even_for_a_pure_tool() {
    // `position_describe` answers without a context, unless the position is
    // a node (D4752).
    assert!(!mychess_app::llm_tools::needs_context(
        "position_describe",
        &json!({"fen": "8/8/8/8/8/8/8/K6k w - - 0 1"})
    ));
    assert!(mychess_app::llm_tools::needs_context(
        "position_describe",
        &json!({"node": {"study_id": "lines", "chapter": 1, "path": []}})
    ));
}

// ---------------------------------------------------------------------------
// the database and opening tools
// ---------------------------------------------------------------------------

#[tokio::test]
async fn a_node_finds_the_games_that_reach_the_position() {
    let r = rig(true);
    let node = open_game(&r.ctx).await;
    let by_node = ok(
        &r.ctx,
        "db_search_position",
        json!({"base": "twic", "node": node}),
    )
    .await;
    let by_moves = ok(
        &r.ctx,
        "db_search_position",
        json!({"base": "twic", "moves": ["e4", "e5"]}),
    )
    .await;
    assert_eq!(by_node["total"], by_moves["total"]);
    assert_eq!(by_node["total"], 2);
}

#[tokio::test]
async fn a_node_explores_the_tree_at_the_position() {
    let r = rig(true);
    let node = open_game(&r.ctx).await;
    let by_node = ok(
        &r.ctx,
        "opening_explore",
        json!({"base": "twic", "node": node}),
    )
    .await;
    let by_moves = ok(
        &r.ctx,
        "opening_explore",
        json!({"base": "twic", "moves": ["e4", "e5"]}),
    )
    .await;
    assert_eq!(by_node["moves"], by_moves["moves"]);
    assert_eq!(by_node["total"]["games"], 2);
}

#[tokio::test]
async fn a_node_probes_the_endgame_of_the_position() {
    let r = rig(true);
    // No tablebase is configured, so the answer is the error of the tool and
    // not one about the node: the position was resolved.
    let chapter = chapter_with(&r.ctx, &["e4", "e5"]).await;
    assert_eq!(
        code(
            &r.ctx,
            "endgame_probe",
            json!({"node": {"study_id": STUDY, "chapter": chapter, "path": ["e4"]}})
        )
        .await,
        ErrorCode::NotConfigured
    );
}

#[tokio::test]
async fn a_node_with_moves_is_refused_by_every_tool() {
    let r = rig(true);
    let node = open_game(&r.ctx).await;
    for (name, extra) in [
        ("position_describe", json!({})),
        ("db_search_position", json!({"base": "twic"})),
        ("opening_explore", json!({"base": "twic"})),
        ("endgame_probe", json!({})),
        ("opening_identify", json!({})),
    ] {
        let mut args = extra.as_object().expect("object").clone();
        args.insert("node".to_owned(), node.clone());
        args.insert("moves".to_owned(), json!(["d4"]));
        assert_eq!(
            code(&r.ctx, name, Value::Object(args)).await,
            ErrorCode::InvalidArguments,
            "{name} took a node together with moves"
        );
    }
}

#[tokio::test]
async fn a_path_over_the_ceiling_is_refused_before_the_file_is_read() {
    let r = rig(true);
    let _first = chapter_with(&r.ctx, &["e4"]).await;
    let path: Vec<String> = vec!["e4".to_owned(); 1001];
    assert_eq!(
        code(
            &r.ctx,
            "position_describe",
            json!({"node": {"study_id": STUDY, "chapter": 1, "path": path}})
        )
        .await,
        ErrorCode::LimitExceeded
    );
}

#[tokio::test]
async fn a_chapter_that_is_not_there_is_an_unknown_chapter() {
    let r = rig(true);
    let _first = chapter_with(&r.ctx, &["e4"]).await;
    assert_eq!(
        code(
            &r.ctx,
            "position_describe",
            json!({"node": {"study_id": STUDY, "chapter": 9, "path": []}})
        )
        .await,
        ErrorCode::UnknownChapter
    );
}
