//! The chapter tools of `llm_tools` over real study files (spec M10-1
//! section 6.4, D4711-D4718 and D4746): `chapter_create`,
//! `chapter_add_moves`, `chapter_annotate` and `chapter_edit`.
//!
//! Every test works on a study in a temporary folder, through the public
//! functions of the module, with the arguments as JSON — exactly the shape
//! the model sends. What the tests check is the contract of the spec: the
//! tags of a new chapter, the reuse of moves already in the tree, the
//! all-or-nothing rule (a refused call leaves the file byte for byte as it
//! was) and the revision of every write.
#![allow(clippy::expect_used, clippy::unwrap_used)]

use std::path::{Path, PathBuf};

use mychess_app::llm_tools::chapter::{
    ChapterAddMovesParams, ChapterAnnotateParams, ChapterCreateParams, ChapterEditParams,
    add_moves_async, annotate_async, create_async, edit_async,
};
use mychess_app::llm_tools::{
    AllowedBase, BaseFormat, EngineLimits, EnginePool, ErrorCode, ToolContext, ToolError,
};
use mychess_app::study::{MAX_CHAPTERS, StudyMeta, StudyStore};
use serde_json::{Value, json};

/// The study every test works on.
const STUDY: &str = "lines";

/// Two games, so a chapter can be copied from a database (D4746).
const GAMES: &str = "[Event \"Candidates\"]\n[Site \"London\"]\n[Date \"2024.04.10\"]\n\
    [Round \"7\"]\n[White \"Alpha, A\"]\n[Black \"Beta, B\"]\n[Result \"1-0\"]\n[ECO \"B50\"]\n\n\
    1. e4 c5 2. Nf3 d6 3. d4 cxd4 1-0\n\n\
    [Event \"Open\"]\n[Site \"Lisbon\"]\n[Date \"2023.09.01\"]\n[Round \"1\"]\n\
    [White \"Gamma, G\"]\n[Black \"Delta, D\"]\n[Result \"0-1\"]\n\n1. d4 d5 0-1\n";

/// A studies folder with one empty study, a database with [`GAMES`] and the
/// context the tools run in.
fn study() -> (tempfile::TempDir, ToolContext, StudyStore) {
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
    .with_studies(Some(store.clone()))
    .with_annotator("MyChess MCP (claude-code)")
    .with_databases(vec![AllowedBase::from_file(
        "twic",
        "twic",
        BaseFormat::Si4,
        "home:Databases/twic.si4",
        base,
    )]);
    (dir, ctx, store)
}

/// Writes `pgn` into a new SI4 database and gives the path of its `.si4`.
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

// ---------------------------------------------------------------------------
// Calling the tools as the model does: typed parameters out of JSON
// ---------------------------------------------------------------------------

async fn create(ctx: &ToolContext, args: Value) -> Result<Value, ToolError> {
    let params: ChapterCreateParams = serde_json::from_value(args).expect("arguments");
    create_async(ctx, &params)
        .await
        .map(|out| serde_json::to_value(out).expect("json"))
}

async fn add_moves(ctx: &ToolContext, args: Value) -> Result<Value, ToolError> {
    let params: ChapterAddMovesParams = serde_json::from_value(args).expect("arguments");
    add_moves_async(ctx, &params)
        .await
        .map(|out| serde_json::to_value(out).expect("json"))
}

async fn annotate(ctx: &ToolContext, args: Value) -> Result<Value, ToolError> {
    let params: ChapterAnnotateParams = serde_json::from_value(args).expect("arguments");
    annotate_async(ctx, &params)
        .await
        .map(|out| serde_json::to_value(out).expect("json"))
}

async fn edit(ctx: &ToolContext, args: Value) -> Result<Value, ToolError> {
    let params: ChapterEditParams = serde_json::from_value(args).expect("arguments");
    edit_async(ctx, &params)
        .await
        .map(|out| serde_json::to_value(out).expect("json"))
}

fn ok(result: Result<Value, ToolError>) -> Value {
    result.unwrap_or_else(|error| panic!("the call failed: {error}"))
}

fn err(result: Result<Value, ToolError>) -> ToolError {
    match result {
        Ok(value) => panic!("the call should have failed: {value}"),
        Err(error) => error,
    }
}

/// The PGN of the study as it is on disk.
fn pgn(store: &StudyStore) -> String {
    std::fs::read_to_string(store.path_of(STUDY)).expect("read the pgn")
}

/// The revision of the study as it is on disk.
fn revision(store: &StudyStore) -> String {
    store.load(STUDY).expect("load").revision
}

/// A chapter with the main line `moves`, and its number.
async fn with_moves(ctx: &ToolContext, name: &str, moves: &[&str]) -> u32 {
    let answer = ok(create(
        ctx,
        json!({ "study_id": STUDY, "name": name, "from": { "moves": moves } }),
    )
    .await);
    u32::try_from(answer["chapter"].as_u64().expect("chapter")).expect("a chapter number")
}

// ---------------------------------------------------------------------------
// chapter_create
// ---------------------------------------------------------------------------

#[tokio::test]
async fn creates_a_chapter_from_the_start_position() {
    let (_dir, ctx, store) = study();
    let answer = ok(create(&ctx, json!({ "study_id": STUDY, "name": "Introduction" })).await);

    assert_eq!(answer["chapter"], json!(1));
    assert_eq!(answer["mainline_end"], json!([]));
    assert_eq!(answer["revision"], json!(revision(&store)));

    let text = pgn(&store);
    assert!(text.contains("[Event \"Lines: Introduction\"]"), "{text}");
    assert!(text.contains("[Site \"MyChess\"]"), "{text}");
    assert!(text.contains("[StudyName \"Lines\"]"), "{text}");
    assert!(text.contains("[ChapterName \"Introduction\"]"), "{text}");
    assert!(text.contains("[Orientation \"white\"]"), "{text}");
    assert!(
        text.contains("[Annotator \"MyChess MCP (claude-code)\"]"),
        "{text}"
    );
    assert!(
        !text.contains("[FEN"),
        "a chapter of the start position has no FEN tag: {text}"
    );
}

#[tokio::test]
async fn creates_a_chapter_from_a_fen_with_the_setup_tags() {
    let (_dir, ctx, store) = study();
    let lucena = "1K1k4/1P6/8/8/8/8/r7/2R5 w - - 0 1";
    ok(create(
        &ctx,
        json!({
            "study_id": STUDY,
            "name": "Lucena",
            "from": { "fen": lucena },
            "orientation": "black",
            "intro": "The rook on the seventh builds the bridge."
        }),
    )
    .await);

    let text = pgn(&store);
    assert!(text.contains("[SetUp \"1\"]"), "{text}");
    assert!(text.contains(&format!("[FEN \"{lucena}\"]")), "{text}");
    assert!(text.contains("[Orientation \"black\"]"), "{text}");
    assert!(
        text.contains("{The rook on the seventh builds the bridge.}"),
        "the introduction is the comment before the first move: {text}"
    );
}

#[tokio::test]
async fn creates_a_chapter_from_moves() {
    let (_dir, ctx, store) = study();
    let answer = ok(create(
        &ctx,
        json!({
            "study_id": STUDY,
            "name": "Najdorf",
            "from": { "moves": ["e4", "c5", "Ng1f3", "d6"] }
        }),
    )
    .await);

    assert_eq!(
        answer["mainline_end"],
        json!(["e4", "c5", "Nf3", "d6"]),
        "the answer gives the canonical SAN of the path"
    );
    assert!(
        pgn(&store).contains("1. e4 c5 2. Nf3 d6"),
        "{}",
        pgn(&store)
    );
}

#[tokio::test]
async fn creates_a_chapter_from_a_game_of_a_database() {
    let (_dir, ctx, store) = study();
    let answer = ok(create(
        &ctx,
        json!({
            "study_id": STUDY,
            "name": "Model game",
            "from": { "base": "twic", "number": 1 }
        }),
    )
    .await);

    assert_eq!(
        answer["mainline_end"],
        json!(["e4", "c5", "Nf3", "d6", "d4", "cxd4"])
    );
    let text = pgn(&store);
    assert!(text.contains("[MyChessSource \"twic#1\"]"), "{text}");
    assert!(
        text.contains("[White \"Alpha, A\"]"),
        "the players of the game stay: {text}"
    );
    assert!(
        text.contains("[Site \"London\"]"),
        "the site of the game stays: {text}"
    );
    assert!(
        text.contains("[Result \"1-0\"]"),
        "the result of the game stays: {text}"
    );
    assert!(text.contains("[Event \"Lines: Model game\"]"), "{text}");
}

#[tokio::test]
async fn a_game_the_database_does_not_have_is_refused() {
    let (_dir, ctx, _store) = study();
    let error = err(create(
        &ctx,
        json!({ "study_id": STUDY, "name": "x", "from": { "base": "twic", "number": 99 } }),
    )
    .await);
    assert_eq!(error.code(), ErrorCode::InvalidArguments);

    let error = err(create(
        &ctx,
        json!({ "study_id": STUDY, "name": "x", "from": { "base": "nope", "number": 1 } }),
    )
    .await);
    assert_eq!(error.code(), ErrorCode::UnknownBase);
}

#[tokio::test]
async fn a_chapter_may_be_inserted_before_the_others() {
    let (_dir, ctx, store) = study();
    with_moves(&ctx, "Second", &["d4"]).await;
    let answer = ok(create(
        &ctx,
        json!({ "study_id": STUDY, "name": "First", "position": 1 }),
    )
    .await);

    assert_eq!(answer["chapter"], json!(1));
    let study = store.load(STUDY).expect("load");
    assert_eq!(
        study.chapters[0].tags().get_extra("ChapterName"),
        Some("First")
    );
    assert_eq!(
        study.chapters[1].tags().get_extra("ChapterName"),
        Some("Second")
    );
}

#[tokio::test]
async fn a_study_holds_no_more_than_sixty_four_chapters() {
    let (_dir, ctx, store) = study();
    for index in 0..u64::try_from(MAX_CHAPTERS).expect("a count") {
        let name = format!("Chapter {index}");
        let answer = ok(create(&ctx, json!({ "study_id": STUDY, "name": name })).await);
        assert_eq!(answer["chapter"].as_u64(), Some(index + 1));
    }
    let before = revision(&store);
    let error = err(create(&ctx, json!({ "study_id": STUDY, "name": "One too many" })).await);
    assert_eq!(error.code(), ErrorCode::LimitExceeded);
    assert_eq!(revision(&store), before, "nothing was written");
}

#[tokio::test]
async fn a_chapter_of_a_study_that_is_not_there_is_refused() {
    let (_dir, ctx, _store) = study();
    let error = err(create(&ctx, json!({ "study_id": "gone", "name": "x" })).await);
    assert_eq!(error.code(), ErrorCode::UnknownStudy);
}

#[tokio::test]
async fn from_may_not_mix_the_ways_of_starting_a_chapter() {
    let (_dir, ctx, _store) = study();
    let error = err(create(
        &ctx,
        json!({
            "study_id": STUDY,
            "name": "x",
            "from": { "moves": ["e4"], "base": "twic", "number": 1 }
        }),
    )
    .await);
    assert_eq!(error.code(), ErrorCode::InvalidArguments);
}

// ---------------------------------------------------------------------------
// chapter_add_moves
// ---------------------------------------------------------------------------

#[tokio::test]
async fn add_moves_starts_a_new_line_at_the_end_of_the_chapter() {
    let (_dir, ctx, store) = study();
    with_moves(&ctx, "Main", &["e4", "c5"]).await;

    let answer = ok(add_moves(
        &ctx,
        json!({
            "study_id": STUDY,
            "chapter": 1,
            "after": ["e4", "c5"],
            "moves": ["Nf3", "d6", "d4"]
        }),
    )
    .await);

    assert_eq!(answer["created"], json!(3));
    assert_eq!(answer["existing"], json!(0));
    assert_eq!(answer["end"], json!(["e4", "c5", "Nf3", "d6", "d4"]));
    assert_eq!(
        answer["fen_end"],
        json!("rnbqkbnr/pp2pppp/3p4/2p5/3PP3/5N2/PPP2PPP/RNBQKB1R b KQkq - 0 3")
    );
    assert_eq!(answer["revision"], json!(revision(&store)));
    assert!(
        pgn(&store).contains("1. e4 c5 2. Nf3 d6 3. d4"),
        "{}",
        pgn(&store)
    );
}

#[tokio::test]
async fn add_moves_reuses_the_moves_that_are_already_there() {
    let (_dir, ctx, store) = study();
    with_moves(&ctx, "Main", &["e4", "c5", "Nf3"]).await;
    let nodes_before = store.load(STUDY).expect("load").chapters[0].node_count();

    let answer = ok(add_moves(
        &ctx,
        json!({
            "study_id": STUDY,
            "chapter": 1,
            "after": [],
            "moves": ["e4", "c5", "Nf3", "d6"]
        }),
    )
    .await);

    assert_eq!(answer["existing"], json!(3), "no node was duplicated");
    assert_eq!(answer["created"], json!(1));
    let study = store.load(STUDY).expect("load");
    assert_eq!(study.chapters[0].node_count(), nodes_before + 1);
}

#[tokio::test]
async fn add_moves_puts_a_second_answer_in_a_variation() {
    let (_dir, ctx, store) = study();
    with_moves(&ctx, "Main", &["e4", "c5"]).await;

    let answer = ok(add_moves(
        &ctx,
        json!({ "study_id": STUDY, "chapter": 1, "after": ["e4"], "moves": ["e5", "Nf3"] }),
    )
    .await);

    assert_eq!(answer["created"], json!(2));
    assert_eq!(answer["end"], json!(["e4", "e5", "Nf3"]));
    let text = pgn(&store);
    assert!(
        text.contains("1. e4 c5"),
        "the main line is untouched: {text}"
    );
    assert!(
        text.contains("(1... e5 2. Nf3)"),
        "the new line is a variation: {text}"
    );
}

#[tokio::test]
async fn add_moves_as_a_variation_needs_a_main_line_to_branch_from() {
    let (_dir, ctx, store) = study();
    with_moves(&ctx, "Main", &["e4"]).await;
    let before = revision(&store);

    let error = err(add_moves(
        &ctx,
        json!({
            "study_id": STUDY,
            "chapter": 1,
            "after": ["e4"],
            "moves": ["c5"],
            "as": "variation"
        }),
    )
    .await);

    assert_eq!(error.code(), ErrorCode::InvalidArguments);
    assert_eq!(revision(&store), before, "nothing was written");
}

#[tokio::test]
async fn add_moves_as_mainline_makes_the_new_line_the_main_one() {
    let (_dir, ctx, store) = study();
    with_moves(&ctx, "Main", &["e4", "c5", "Nf3"]).await;

    ok(add_moves(
        &ctx,
        json!({
            "study_id": STUDY,
            "chapter": 1,
            "after": ["e4"],
            "moves": ["e5", "Nf3", "Nc6"],
            "as": "mainline"
        }),
    )
    .await);

    let study = store.load(STUDY).expect("load");
    let game = &study.chapters[0];
    let mainline: Vec<String> =
        mychess_app::study::path_of_node(game, game.mainline().last().expect("a move"))
            .expect("path");
    assert_eq!(mainline, vec!["e4", "e5", "Nf3", "Nc6"]);
    assert!(
        pgn(&store).contains("(1... c5 2. Nf3)"),
        "the old main line became a variation: {}",
        pgn(&store)
    );
}

#[tokio::test]
async fn an_illegal_move_in_the_middle_of_a_line_writes_nothing() {
    let (_dir, ctx, store) = study();
    with_moves(&ctx, "Main", &["e4", "c5"]).await;
    let before_revision = revision(&store);
    let before_text = pgn(&store);

    let error = err(add_moves(
        &ctx,
        json!({
            "study_id": STUDY,
            "chapter": 1,
            "after": ["e4", "c5"],
            "moves": ["Nf3", "Qh4", "d4"]
        }),
    )
    .await);

    assert_eq!(error.code(), ErrorCode::IllegalMove);
    let details = error.body().details.clone().expect("details");
    assert_eq!(details["index"], json!(1), "the index of the bad move");
    assert_eq!(details["input"], json!("Qh4"));
    assert_eq!(
        details["fen"],
        json!("rnbqkbnr/pp1ppppp/8/2p5/4P3/5N2/PPPP1PPP/RNBQKB1R b KQkq - 1 2")
    );
    assert!(
        details["legal_moves"]
            .as_array()
            .expect("legal moves")
            .contains(&json!("d6")),
        "the legal moves are in the error: {details}"
    );
    assert!(
        error.hint().expect("hint").contains("Legal moves here"),
        "{:?}",
        error.hint()
    );
    assert_eq!(
        revision(&store),
        before_revision,
        "the revision did not move"
    );
    assert_eq!(
        pgn(&store),
        before_text,
        "the file is byte for byte the same"
    );
}

#[tokio::test]
async fn a_null_move_is_refused_in_a_study() {
    let (_dir, ctx, _store) = study();
    with_moves(&ctx, "Main", &["e4"]).await;
    let error = err(add_moves(
        &ctx,
        json!({ "study_id": STUDY, "chapter": 1, "after": ["e4"], "moves": ["--"] }),
    )
    .await);
    assert_eq!(error.code(), ErrorCode::IllegalMove);
    assert_eq!(
        error.body().details.clone().expect("details")["reason"],
        json!("null_move")
    );
}

#[tokio::test]
async fn a_line_over_four_hundred_moves_is_refused() {
    let (_dir, ctx, _store) = study();
    with_moves(&ctx, "Main", &[]).await;
    let moves: Vec<&str> = std::iter::repeat_n("e4", 401).collect();
    let error = err(add_moves(
        &ctx,
        json!({ "study_id": STUDY, "chapter": 1, "after": [], "moves": moves }),
    )
    .await);
    assert_eq!(error.code(), ErrorCode::LimitExceeded);
}

#[tokio::test]
async fn a_chapter_the_study_does_not_have_is_refused() {
    let (_dir, ctx, _store) = study();
    with_moves(&ctx, "Main", &["e4"]).await;
    let error = err(add_moves(
        &ctx,
        json!({ "study_id": STUDY, "chapter": 7, "after": [], "moves": ["e4"] }),
    )
    .await);
    assert_eq!(error.code(), ErrorCode::UnknownChapter);
    assert!(
        error.hint().expect("hint").contains("1 to 1"),
        "{:?}",
        error.hint()
    );
}

// ---------------------------------------------------------------------------
// chapter_annotate
// ---------------------------------------------------------------------------

#[tokio::test]
async fn annotate_appends_to_a_comment_and_set_replaces_it() {
    let (_dir, ctx, store) = study();
    with_moves(&ctx, "Main", &["e4", "c5"]).await;

    let answer = ok(annotate(
        &ctx,
        json!({
            "study_id": STUDY,
            "chapter": 1,
            "annotations": [{ "path": ["e4"], "comment": "The king's pawn." }]
        }),
    )
    .await);
    assert_eq!(answer["applied"], json!(1));
    assert_eq!(answer["warnings"], json!([]));

    ok(annotate(
        &ctx,
        json!({
            "study_id": STUDY,
            "chapter": 1,
            "annotations": [{ "path": ["e4"], "comment": "Black answers 1...c5." }]
        }),
    )
    .await);
    assert!(
        pgn(&store).contains("{The king's pawn. Black answers 1...c5.}"),
        "append is the default: {}",
        pgn(&store)
    );

    ok(annotate(
        &ctx,
        json!({
            "study_id": STUDY,
            "chapter": 1,
            "annotations": [{ "path": ["e4"], "comment": "Only this.", "mode": "set" }]
        }),
    )
    .await);
    assert!(pgn(&store).contains("{Only this.}"), "{}", pgn(&store));
    assert!(!pgn(&store).contains("king's pawn"), "{}", pgn(&store));
}

#[tokio::test]
async fn annotate_warns_about_a_move_the_line_cannot_verify() {
    let (_dir, ctx, store) = study();
    with_moves(&ctx, "Main", &["e4", "c5", "Nf3", "d6"]).await;

    let answer = ok(annotate(
        &ctx,
        json!({
            "study_id": STUDY,
            "chapter": 1,
            "annotations": [{
                "path": ["e4"],
                "comment": "Black answers 1...c5 and after 2.Nf3 d6 White may try 3.Rxh8 or Qxd8.",
            }]
        }),
    )
    .await);
    // The moves of the line are verified; the two inventions are not, and
    // the comment is written all the same (D4741).
    assert_eq!(answer["applied"], json!(1));
    let warnings = answer["warnings"].as_array().expect("warnings");
    assert_eq!(warnings.len(), 1, "{answer}");
    let message = warnings[0]["message"].as_str().expect("message");
    assert!(message.starts_with("unverified_moves:"), "{message}");
    assert!(
        message.contains("Rxh8") && message.contains("Qxd8"),
        "{message}"
    );
    assert!(
        pgn(&store).contains("White may try 3.Rxh8 or Qxd8."),
        "the text is written anyway: {}",
        pgn(&store)
    );
}

#[tokio::test]
async fn annotate_writes_nags_arrows_and_squares() {
    let (_dir, ctx, store) = study();
    with_moves(&ctx, "Main", &["e4", "c5", "Nf3"]).await;

    ok(annotate(
        &ctx,
        json!({
            "study_id": STUDY,
            "chapter": 1,
            "annotations": [{
                "path": ["e4", "c5", "Nf3"],
                "comment": "White prepares d4.",
                "nags": ["!", "$14"],
                "arrows": [{ "from": "f3", "to": "d4", "color": "green" }],
                "squares": [{ "square": "d4", "color": "red" }]
            }]
        }),
    )
    .await);

    let text = pgn(&store);
    assert!(text.contains("[%csl Rd4]"), "{text}");
    assert!(text.contains("[%cal Gf3d4]"), "{text}");
    assert!(text.contains("White prepares d4."), "{text}");
    assert!(
        text.contains("$1") && text.contains("$14"),
        "the NAGs are numeric: {text}"
    );
}

#[tokio::test]
async fn a_mark_the_model_typed_in_the_text_is_removed_and_reported() {
    let (_dir, ctx, store) = study();
    with_moves(&ctx, "Main", &["e4"]).await;

    let answer = ok(annotate(
        &ctx,
        json!({
            "study_id": STUDY,
            "chapter": 1,
            "annotations": [{
                "path": ["e4"],
                "comment": "White is better [%eval +1.20] already [%csl Ge4]"
            }]
        }),
    )
    .await);

    let warnings = answer["warnings"].as_array().expect("warnings");
    assert_eq!(warnings.len(), 1, "{warnings:?}");
    assert_eq!(warnings[0]["path"], json!(["e4"]));
    let message = warnings[0]["message"].as_str().expect("message");
    assert!(message.contains("eval"), "{message}");

    let text = pgn(&store);
    assert!(
        !text.contains("[%eval"),
        "the server owns the evaluation: {text}"
    );
    assert!(
        !text.contains("[%csl"),
        "a mark in the text is not a mark: {text}"
    );
    assert!(text.contains("{White is better already}"), "{text}");
}

#[tokio::test]
async fn an_evaluation_of_the_server_survives_a_new_comment() {
    let (_dir, ctx, store) = study();
    with_moves(&ctx, "Main", &["e4"]).await;
    // What the engine tools write (D4716, D4723).
    {
        let mut study = store.load(STUDY).expect("load");
        let game = &mut study.chapters[0];
        let node = game.mainline().next().expect("a move");
        game.set_comment(node, "[%eval +0.35] Stockfish 18, depth 24.")
            .expect("comment");
        store.save(&mut study, None).expect("save");
    }

    ok(annotate(
        &ctx,
        json!({
            "study_id": STUDY,
            "chapter": 1,
            "annotations": [{ "path": ["e4"], "comment": "A quiet start.", "mode": "set" }]
        }),
    )
    .await);

    let text = pgn(&store);
    assert!(
        text.contains("[%eval +0.35]"),
        "set keeps the evaluation: {text}"
    );
    assert!(text.contains("A quiet start."), "{text}");
    assert!(
        !text.contains("Stockfish"),
        "set replaces the prose: {text}"
    );
}

#[tokio::test]
async fn clear_marks_drops_the_arrows_and_squares_of_a_node() {
    let (_dir, ctx, store) = study();
    with_moves(&ctx, "Main", &["e4"]).await;
    ok(annotate(
        &ctx,
        json!({
            "study_id": STUDY,
            "chapter": 1,
            "annotations": [{ "path": ["e4"], "squares": [{ "square": "e4" }] }]
        }),
    )
    .await);
    assert!(pgn(&store).contains("[%csl Ge4]"), "{}", pgn(&store));

    ok(annotate(
        &ctx,
        json!({
            "study_id": STUDY,
            "chapter": 1,
            "annotations": [{ "path": ["e4"], "clear_marks": true }]
        }),
    )
    .await);
    assert!(!pgn(&store).contains("[%csl"), "{}", pgn(&store));
}

#[tokio::test]
async fn an_empty_path_writes_the_introduction_of_the_chapter() {
    let (_dir, ctx, store) = study();
    with_moves(&ctx, "Main", &["e4"]).await;

    ok(annotate(
        &ctx,
        json!({
            "study_id": STUDY,
            "chapter": 1,
            "annotations": [{ "path": [], "comment": "What this chapter is about." }]
        }),
    )
    .await);

    let study = store.load(STUDY).expect("load");
    assert_eq!(
        study.chapters[0].initial_comment(),
        Some("What this chapter is about.")
    );
}

#[tokio::test]
async fn a_nag_on_the_start_of_a_chapter_is_refused() {
    let (_dir, ctx, _store) = study();
    with_moves(&ctx, "Main", &["e4"]).await;
    let error = err(annotate(
        &ctx,
        json!({
            "study_id": STUDY,
            "chapter": 1,
            "annotations": [{ "path": [], "nags": ["!"] }]
        }),
    )
    .await);
    assert_eq!(error.code(), ErrorCode::InvalidArguments);
}

#[tokio::test]
async fn a_path_no_node_has_fails_the_whole_call() {
    let (_dir, ctx, store) = study();
    with_moves(&ctx, "Main", &["e4", "c5"]).await;
    let before = pgn(&store);

    let error = err(annotate(
        &ctx,
        json!({
            "study_id": STUDY,
            "chapter": 1,
            "annotations": [
                { "path": ["e4"], "comment": "This one is fine." },
                { "path": ["e4", "e5"], "comment": "This node is not there." }
            ]
        }),
    )
    .await);

    assert_eq!(error.code(), ErrorCode::PathNotFound);
    assert!(
        error.hint().expect("hint").contains("c5"),
        "the hint names the moves the chapter has: {:?}",
        error.hint()
    );
    assert_eq!(
        pgn(&store),
        before,
        "not even the first annotation was written"
    );
}

#[tokio::test]
async fn a_nag_that_does_not_parse_fails_the_whole_call() {
    let (_dir, ctx, store) = study();
    with_moves(&ctx, "Main", &["e4"]).await;
    let before = pgn(&store);

    let error = err(annotate(
        &ctx,
        json!({
            "study_id": STUDY,
            "chapter": 1,
            "annotations": [{ "path": ["e4"], "comment": "ok", "nags": ["$0"] }]
        }),
    )
    .await);

    assert_eq!(error.code(), ErrorCode::InvalidArguments);
    assert_eq!(pgn(&store), before);
}

#[tokio::test]
async fn two_annotations_may_not_address_the_same_node() {
    let (_dir, ctx, _store) = study();
    with_moves(&ctx, "Main", &["e4"]).await;
    let error = err(annotate(
        &ctx,
        json!({
            "study_id": STUDY,
            "chapter": 1,
            "annotations": [
                { "path": ["e4"], "comment": "one" },
                { "path": ["e2e4"], "comment": "two" }
            ]
        }),
    )
    .await);
    assert_eq!(error.code(), ErrorCode::InvalidArguments);
}

#[tokio::test]
async fn a_comment_over_four_thousand_characters_is_refused() {
    let (_dir, ctx, _store) = study();
    with_moves(&ctx, "Main", &["e4"]).await;
    let long = "a".repeat(4_001);
    let error = err(annotate(
        &ctx,
        json!({
            "study_id": STUDY,
            "chapter": 1,
            "annotations": [{ "path": ["e4"], "comment": long }]
        }),
    )
    .await);
    assert_eq!(error.code(), ErrorCode::LimitExceeded);
}

// ---------------------------------------------------------------------------
// chapter_edit
// ---------------------------------------------------------------------------

/// A chapter with `1. e4 c5 (1... e5 2. Nf3) 2. Nf3`, where the variation is
/// the second child of the first move.
async fn with_a_variation(ctx: &ToolContext) {
    with_moves(ctx, "Main", &["e4", "c5", "Nf3"]).await;
    ok(add_moves(
        ctx,
        json!({ "study_id": STUDY, "chapter": 1, "after": ["e4"], "moves": ["e5", "Nf3"] }),
    )
    .await);
}

#[tokio::test]
async fn edit_deletes_a_variation() {
    let (_dir, ctx, store) = study();
    with_a_variation(&ctx).await;

    let answer = ok(edit(
        &ctx,
        json!({
            "study_id": STUDY,
            "chapter": 1,
            "op": "delete_variation",
            "path": ["e4", "e5"]
        }),
    )
    .await);

    assert_eq!(answer["chapters"], json!(1));
    let text = pgn(&store);
    assert!(!text.contains("e5"), "the variation is gone: {text}");
    assert!(text.contains("1. e4 c5 2. Nf3"), "{text}");
}

#[tokio::test]
async fn edit_will_not_delete_the_main_line_as_a_variation() {
    let (_dir, ctx, _store) = study();
    with_a_variation(&ctx).await;
    let error = err(edit(
        &ctx,
        json!({ "study_id": STUDY, "chapter": 1, "op": "delete_variation", "path": ["e4", "c5"] }),
    )
    .await);
    assert_eq!(error.code(), ErrorCode::InvalidArguments);
}

#[tokio::test]
async fn edit_promotes_a_variation_to_the_main_line() {
    let (_dir, ctx, store) = study();
    with_a_variation(&ctx).await;

    ok(edit(
        &ctx,
        json!({
            "study_id": STUDY,
            "chapter": 1,
            "op": "promote_variation",
            "path": ["e4", "e5"]
        }),
    )
    .await);

    assert!(
        pgn(&store).contains("1. e4 e5 (1... c5 2. Nf3) 2. Nf3"),
        "{}",
        pgn(&store)
    );
}

#[tokio::test]
async fn edit_makes_a_variation_the_first_one() {
    let (_dir, ctx, store) = study();
    with_moves(&ctx, "Main", &["e4", "c5"]).await;
    for reply in [["e5", "Nf3"], ["e6", "d4"]] {
        ok(add_moves(
            &ctx,
            json!({ "study_id": STUDY, "chapter": 1, "after": ["e4"], "moves": reply }),
        )
        .await);
    }

    ok(edit(
        &ctx,
        json!({ "study_id": STUDY, "chapter": 1, "op": "make_first", "path": ["e4", "e6"] }),
    )
    .await);

    let study = store.load(STUDY).expect("load");
    let game = &study.chapters[0];
    let first_move = game.mainline().next().expect("a move");
    let children = game.children(first_move).expect("children");
    let san: Vec<String> = children
        .iter()
        .map(|child| {
            let position = game.position_at(first_move).expect("position");
            position.san(game.mv(*child).expect("move")).expect("san")
        })
        .collect();
    assert_eq!(san, vec!["c5", "e6", "e5"], "the main line did not move");
}

#[tokio::test]
async fn edit_truncates_everything_after_a_node() {
    let (_dir, ctx, store) = study();
    with_a_variation(&ctx).await;

    ok(edit(
        &ctx,
        json!({ "study_id": STUDY, "chapter": 1, "op": "truncate_after", "path": ["e4"] }),
    )
    .await);

    let text = pgn(&store);
    assert!(text.contains("1. e4"), "{text}");
    assert!(
        !text.contains("c5") && !text.contains("e5"),
        "everything after 1.e4 is gone: {text}"
    );
}

#[tokio::test]
async fn edit_writes_tags_but_never_the_derived_ones() {
    let (_dir, ctx, store) = study();
    ok(create(
        &ctx,
        json!({
            "study_id": STUDY,
            "name": "Lucena",
            "from": { "fen": "1K1k4/1P6/8/8/8/8/r7/2R5 w - - 0 1" }
        }),
    )
    .await);

    ok(edit(
        &ctx,
        json!({
            "study_id": STUDY,
            "chapter": 1,
            "op": "set_tags",
            "tags": { "White": "Lucena, L", "Opening": "Rook ending", "ECO": "B90", "Date": "2026.12.27" }
        }),
    )
    .await);

    let text = pgn(&store);
    assert!(text.contains("[White \"Lucena, L\"]"), "{text}");
    assert!(text.contains("[Opening \"Rook ending\"]"), "{text}");
    assert!(text.contains("[ECO \"B90\"]"), "{text}");
    assert!(text.contains("[Date \"2026.12.27\"]"), "{text}");

    for name in ["FEN", "SetUp", "Variant"] {
        let error = err(edit(
            &ctx,
            json!({
                "study_id": STUDY,
                "chapter": 1,
                "op": "set_tags",
                "tags": { name: "8/8/8/8/8/8/8/8 w - - 0 1" }
            }),
        )
        .await);
        assert_eq!(
            error.code(),
            ErrorCode::InvalidArguments,
            "{name} was accepted"
        );
    }
    assert!(
        pgn(&store).contains("[FEN \"1K1k4/1P6/8/8/8/8/r7/2R5 w - - 0 1\"]"),
        "{}",
        pgn(&store)
    );
}

#[tokio::test]
async fn edit_refuses_a_tag_name_that_is_not_a_pgn_symbol() {
    let (_dir, ctx, _store) = study();
    with_moves(&ctx, "Main", &["e4"]).await;
    let error = err(edit(
        &ctx,
        json!({
            "study_id": STUDY,
            "chapter": 1,
            "op": "set_tags",
            "tags": { "Not a name": "x" }
        }),
    )
    .await);
    assert_eq!(error.code(), ErrorCode::InvalidArguments);
}

#[tokio::test]
async fn edit_renames_a_chapter_and_its_event() {
    let (_dir, ctx, store) = study();
    with_moves(&ctx, "Old name", &["e4"]).await;

    ok(edit(
        &ctx,
        json!({ "study_id": STUDY, "chapter": 1, "op": "rename", "name": "New name" }),
    )
    .await);

    let text = pgn(&store);
    assert!(text.contains("[ChapterName \"New name\"]"), "{text}");
    assert!(text.contains("[Event \"Lines: New name\"]"), "{text}");
}

#[tokio::test]
async fn edit_sets_the_orientation() {
    let (_dir, ctx, store) = study();
    with_moves(&ctx, "Main", &["e4"]).await;

    ok(edit(
        &ctx,
        json!({ "study_id": STUDY, "chapter": 1, "op": "set_orientation", "orientation": "black" }),
    )
    .await);

    assert!(
        pgn(&store).contains("[Orientation \"black\"]"),
        "{}",
        pgn(&store)
    );
}

#[tokio::test]
async fn edit_moves_a_chapter_inside_the_study() {
    let (_dir, ctx, store) = study();
    with_moves(&ctx, "First", &["e4"]).await;
    with_moves(&ctx, "Second", &["d4"]).await;
    with_moves(&ctx, "Third", &["c4"]).await;

    let answer = ok(edit(
        &ctx,
        json!({ "study_id": STUDY, "chapter": 3, "op": "move", "to": 1 }),
    )
    .await);
    assert_eq!(answer["chapters"], json!(3));

    let names: Vec<String> = store
        .load(STUDY)
        .expect("load")
        .chapters
        .iter()
        .map(|game| {
            game.tags()
                .get_extra("ChapterName")
                .unwrap_or("?")
                .to_owned()
        })
        .collect();
    assert_eq!(names, vec!["Third", "First", "Second"]);
}

#[tokio::test]
async fn edit_deletes_a_chapter() {
    let (_dir, ctx, store) = study();
    with_moves(&ctx, "First", &["e4"]).await;
    with_moves(&ctx, "Second", &["d4"]).await;

    let answer = ok(edit(
        &ctx,
        json!({ "study_id": STUDY, "chapter": 1, "op": "delete_chapter" }),
    )
    .await);

    assert_eq!(answer["chapters"], json!(1));
    let study = store.load(STUDY).expect("load");
    assert_eq!(study.chapters.len(), 1);
    assert_eq!(
        study.chapters[0].tags().get_extra("ChapterName"),
        Some("Second")
    );
    assert!(
        store.dir().join(format!("{STUDY}.pgn.bak")).is_file(),
        "the version from before the delete is kept"
    );
}

#[tokio::test]
async fn edit_needs_the_argument_of_its_operation() {
    let (_dir, ctx, _store) = study();
    with_moves(&ctx, "Main", &["e4"]).await;
    for args in [
        json!({ "study_id": STUDY, "chapter": 1, "op": "rename" }),
        json!({ "study_id": STUDY, "chapter": 1, "op": "set_tags" }),
        json!({ "study_id": STUDY, "chapter": 1, "op": "set_orientation" }),
        json!({ "study_id": STUDY, "chapter": 1, "op": "move" }),
        json!({ "study_id": STUDY, "chapter": 1, "op": "promote_variation" }),
    ] {
        let error = err(edit(&ctx, args.clone()).await);
        assert_eq!(error.code(), ErrorCode::InvalidArguments, "{args}");
    }
}

// ---------------------------------------------------------------------------
// The revision every write checks
// ---------------------------------------------------------------------------

#[tokio::test]
async fn a_revision_that_does_not_match_stops_every_tool_that_writes() {
    let (_dir, ctx, store) = study();
    with_moves(&ctx, "Main", &["e4"]).await;
    let stale = "0000000000000000";
    let before = pgn(&store);

    let calls: Vec<Result<Value, ToolError>> = vec![
        create(
            &ctx,
            json!({ "study_id": STUDY, "name": "x", "expected_revision": stale }),
        )
        .await,
        add_moves(
            &ctx,
            json!({
                "study_id": STUDY,
                "chapter": 1,
                "after": ["e4"],
                "moves": ["c5"],
                "expected_revision": stale
            }),
        )
        .await,
        annotate(
            &ctx,
            json!({
                "study_id": STUDY,
                "chapter": 1,
                "expected_revision": stale,
                "annotations": [{ "path": ["e4"], "comment": "x" }]
            }),
        )
        .await,
        edit(
            &ctx,
            json!({
                "study_id": STUDY,
                "chapter": 1,
                "op": "rename",
                "name": "x",
                "expected_revision": stale
            }),
        )
        .await,
    ];

    for call in calls {
        let error = err(call);
        assert_eq!(error.code(), ErrorCode::RevisionConflict);
        assert_eq!(
            error.body().details.clone().expect("details")["revision"],
            json!(revision(&store)),
            "the error names the revision the file has now"
        );
    }
    assert_eq!(pgn(&store), before, "no call wrote anything");
}

#[tokio::test]
async fn the_revision_of_the_answer_lets_the_next_call_through() {
    let (_dir, ctx, store) = study();
    let answer = ok(create(&ctx, json!({ "study_id": STUDY, "name": "Main" })).await);
    let revision = answer["revision"].as_str().expect("revision").to_owned();

    ok(add_moves(
        &ctx,
        json!({
            "study_id": STUDY,
            "chapter": 1,
            "after": [],
            "moves": ["e4"],
            "expected_revision": revision
        }),
    )
    .await);
    assert!(pgn(&store).contains("1. e4"), "{}", pgn(&store));
}

#[tokio::test]
async fn without_a_studies_folder_the_tools_are_not_configured() {
    let ctx = ToolContext::new(
        Vec::new(),
        None,
        EngineLimits::new(1, 1, 16),
        EnginePool::new(),
    );
    let error = err(create(&ctx, json!({ "study_id": STUDY, "name": "x" })).await);
    assert_eq!(error.code(), ErrorCode::NotConfigured);
    assert!(error.hint().is_some(), "the error says what to do");
}

/// Spec M10-1, fatia b: a path is a line of moves, not the number of a node,
/// so promoting a variation must leave every path of the chapter addressing
/// the same position — the one that was promoted and the one it displaced.
#[tokio::test]
async fn promoting_a_variation_keeps_the_paths_of_both_lines_valid() {
    let (_dir, ctx, store) = study();
    with_a_variation(&ctx).await;

    ok(edit(
        &ctx,
        json!({
            "study_id": STUDY,
            "chapter": 1,
            "op": "promote_variation",
            "path": ["e4", "e5"]
        }),
    )
    .await);

    // Both lines still answer to the moves that lead to them.
    for (path, comment) in [
        (json!(["e4", "e5", "Nf3"]), "now the main line"),
        (json!(["e4", "c5", "Nf3"]), "now the variation"),
    ] {
        ok(annotate(
            &ctx,
            json!({
                "study_id": STUDY,
                "chapter": 1,
                "annotations": [{"path": path, "comment": comment}],
            }),
        )
        .await);
    }
    let text = pgn(&store);
    assert!(
        text.contains("now the main line") && text.contains("now the variation"),
        "{text}"
    );
}

/// Spec M10-1, fatia b: the GUI or the user may edit the file between two
/// calls. The next call reads what is on disk, so its revision changes and
/// the model is told to read the chapter again instead of writing over work
/// it never saw.
#[tokio::test]
async fn a_study_changed_by_another_process_is_read_again_with_a_new_revision() {
    let (_dir, ctx, store) = study();
    with_moves(&ctx, "Main", &["e4", "c5"]).await;
    let before = revision(&store);

    // Somebody else writes the file: a comment the server never put there.
    let path = store.path_of(STUDY);
    let text = pgn(&store).replace("1. e4 c5", "1. e4 {written elsewhere} c5");
    std::fs::write(&path, &text).expect("write");

    let after = revision(&store);
    assert_ne!(before, after, "the revision did not follow the file");
    let stale = err(annotate(
        &ctx,
        json!({
            "study_id": STUDY,
            "chapter": 1,
            "expected_revision": before,
            "annotations": [{"path": ["e4"], "comment": "late"}],
        }),
    )
    .await);
    assert_eq!(stale.code(), ErrorCode::RevisionConflict);
    assert!(
        pgn(&store).contains("written elsewhere"),
        "the other process lost its edit: {}",
        pgn(&store)
    );
}
