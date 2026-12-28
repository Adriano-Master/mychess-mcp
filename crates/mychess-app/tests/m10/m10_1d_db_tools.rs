//! The database tools of `llm_tools` over real bases (spec M10-1 sections 6.7
//! and 6.8, D4707, D4727, D4732): `db_list`, `db_info`, the four searches,
//! `db_results`, `db_get_game`, `player_profile` and `opening_explore`.
//!
//! The bases are built in a temporary folder: an SI4 database written with
//! `Si4Writer`, a PGN file and a file that only looks like a database. The
//! host hands them over as `AllowedBase`s; no test names a path through a
//! tool.
#![allow(clippy::expect_used, clippy::unwrap_used)]

use std::path::{Path, PathBuf};

use mychess_app::llm_tools::{
    AllowedBase, BaseFormat, CallError, EngineLimits, EnginePool, ErrorCode, ResultSets,
    ToolContext, ToolOutput, call, call_async, unique_base_id,
};
use serde_json::{Value, json};

/// Three games with distinct players, events, results and dates.
const THREE: &str = "[Event \"Candidates\"]\n[Site \"London\"]\n[Date \"2024.04.10\"]\n\
    [Round \"1\"]\n[White \"Alpha, A\"]\n[Black \"Beta, B\"]\n[Result \"1-0\"]\n\
    [ECO \"B50\"]\n[WhiteElo \"2700\"]\n[BlackElo \"2600\"]\n\n1. e4 c5 2. Nf3 d6 1-0\n\n\
    [Event \"Candidates\"]\n[Site \"London\"]\n[Date \"2024.04.11\"]\n[Round \"2\"]\n\
    [White \"Beta, B\"]\n[Black \"Alpha, A\"]\n[Result \"1/2-1/2\"]\n[ECO \"D00\"]\n\n\
    1. d4 d5 1/2-1/2\n\n\
    [Event \"Open\"]\n[Site \"Lisbon\"]\n[Date \"2023.09.01\"]\n[Round \"3\"]\n\
    [White \"Gamma, G\"]\n[Black \"Alpha, A\"]\n[Result \"0-1\"]\n[ECO \"A20\"]\n\n\
    1. c4 e5 2. Nc3 Nf6 0-1\n";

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

/// Four games for the search by position: two reach the position after
/// 1.e4 e5 2.Nf3 in the main line (games 1 and 3), one only inside a
/// variation (game 2) and one never (game 4).
const BOARDS: &str = "[White \"Main, A\"]\n[Black \"Main, B\"]\n[Result \"*\"]\n\n\
    1. e4 e5 2. Nf3 Nc6 *\n\n\
    [White \"Var, A\"]\n[Black \"Var, B\"]\n[Result \"*\"]\n\n\
    1. d4 (1. e4 e5 2. Nf3) 1... d5 *\n\n\
    [White \"Main, C\"]\n[Black \"Main, D\"]\n[Result \"*\"]\n\n\
    1. e4 e5 2. Nf3 d6 3. d4 *\n\n\
    [White \"Other, A\"]\n[Black \"Other, B\"]\n[Result \"*\"]\n\n1. c4 c5 *\n";

/// Four games set up from a FEN, one for each kind of preset: an isolated
/// queen's pawn for White, a promotion, a pawn ending and a rook ending.
const PATTERNS: &str = "[White \"Iqp, A\"]\n[Black \"Iqp, B\"]\n[Result \"*\"]\n\
    [SetUp \"1\"]\n[FEN \"rnbqkbnr/pp3ppp/4p3/8/3P4/8/PP3PPP/RNBQKBNR w KQkq - 0 1\"]\n\n\
    1. Nf3 Nf6 *\n\n\
    [White \"Promo, A\"]\n[Black \"Promo, B\"]\n[Result \"*\"]\n\
    [SetUp \"1\"]\n[FEN \"8/5P2/8/k7/8/8/8/6K1 w - - 0 1\"]\n\n1. f8=Q Ka6 *\n\n\
    [White \"Pawns, A\"]\n[Black \"Pawns, B\"]\n[Result \"*\"]\n\
    [SetUp \"1\"]\n[FEN \"6k1/5ppp/8/8/8/8/5PPP/6K1 w - - 0 1\"]\n\n1. Kf1 Kf8 *\n\n\
    [White \"Rooks, A\"]\n[Black \"Rooks, B\"]\n[Result \"*\"]\n\
    [SetUp \"1\"]\n[FEN \"r5k1/5ppp/8/8/8/8/5PPP/R5K1 w - - 0 1\"]\n\n1. Kf1 Kf8 *\n";

/// Four games for the profile of a player: `Nord, Ana` plays three of them,
/// with both colours, three ratings and two opponents; `Nord, Bo` makes the
/// prefix `Nord` ambiguous.
const PLAYERS: &str = "[Event \"Rated\"]\n[Site \"Oslo\"]\n[Date \"2020.01.01\"]\n\
    [White \"Nord, Ana\"]\n[Black \"Sul, Bia\"]\n[Result \"1-0\"]\n[ECO \"B50\"]\n\
    [WhiteElo \"2500\"]\n[BlackElo \"2400\"]\n\n1. e4 c5 1-0\n\n\
    [Event \"Rated\"]\n[Date \"2021.06.02\"]\n\
    [White \"Sul, Bia\"]\n[Black \"Nord, Ana\"]\n[Result \"1-0\"]\n[ECO \"D00\"]\n\
    [WhiteElo \"2410\"]\n[BlackElo \"2550\"]\n\n1. d4 d5 1-0\n\n\
    [Event \"Rated\"]\n[Date \"2022.03.03\"]\n\
    [White \"Nord, Ana\"]\n[Black \"Leste, Caio\"]\n[Result \"1/2-1/2\"]\n[ECO \"C40\"]\n\
    [WhiteElo \"2600\"]\n\n1. e4 e5 1/2-1/2\n\n\
    [Event \"Rated\"]\n[Date \"2023.04.04\"]\n\
    [White \"Nord, Bo\"]\n[Black \"Leste, Caio\"]\n[Result \"1-0\"]\n\n1. c4 e5 1-0\n";

/// Two games that reach the position after 1.e4 e5: the first from the
/// initial position, the second from a FEN of its own and dated far later.
/// `Game > Find Novelty` reads only games played from the standard start.
const TRANSPOSE: &str = "[Date \"2000.01.01\"]\n[White \"Start, A\"]\n[Black \"Start, B\"]\n\
    [Result \"*\"]\n\n1. e4 e5 *\n\n\
    [Date \"2030.01.01\"]\n[White \"Setup, A\"]\n[Black \"Setup, B\"]\n[Result \"*\"]\n\
    [SetUp \"1\"]\n[FEN \"rnbqkbnr/pppppppp/8/8/4P3/8/PPPP1PPP/RNBQKBNR b KQkq - 0 1\"]\n\n\
    1... e5 *\n";

/// A context over the bases of a fresh temporary folder: the SI4 database
/// `games` (three games), the PGN file `extra` (one game) and `broken.si4`,
/// which is not a database at all.
fn rig() -> (tempfile::TempDir, ToolContext) {
    let dir = tempfile::tempdir().expect("tempdir");
    let si4 = make_si4(dir.path(), "games", THREE);
    let pgn = dir.path().join("extra.pgn");
    std::fs::write(
        &pgn,
        "[Event \"Friendly\"]\n[White \"Delta, D\"]\n[Black \"Alpha, A\"]\n[Result \"*\"]\n\n1. f4 *\n",
    )
    .expect("write pgn");
    let broken = dir.path().join("broken.si4");
    std::fs::write(&broken, b"not a database").expect("write broken");
    let boards = make_si4(dir.path(), "boards", BOARDS);
    let patterns = make_si4(dir.path(), "patterns", PATTERNS);
    let players = make_si4(dir.path(), "players", PLAYERS);
    let transpose = make_si4(dir.path(), "transpose", TRANSPOSE);

    let mut taken: Vec<String> = Vec::new();
    let mut bases = Vec::new();
    for (path, format) in [
        (si4, BaseFormat::Si4),
        (pgn, BaseFormat::Pgn),
        (broken, BaseFormat::Si4),
        (boards, BaseFormat::Si4),
        (patterns, BaseFormat::Si4),
        (players, BaseFormat::Si4),
        (transpose, BaseFormat::Si4),
    ] {
        let stem = path
            .file_stem()
            .and_then(|s| s.to_str())
            .expect("stem")
            .to_owned();
        let id = unique_base_id(&stem, &taken);
        taken.push(id.clone());
        let display = format!(
            "home:Databases/{}",
            path.file_name().unwrap().to_string_lossy()
        );
        bases.push(AllowedBase::from_file(id, stem, format, display, path));
    }
    let ctx = ToolContext::new(
        Vec::new(),
        None,
        EngineLimits::new(1, 1, 16),
        EnginePool::new(),
    )
    .with_databases(bases);
    (dir, ctx)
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
        other => panic!("expected an error from {name}, got {other:?}"),
    }
}

/// The numbers of the games of an answer, in the order they came.
fn numbers(answer: &Value) -> Vec<u64> {
    answer["games"]
        .as_array()
        .expect("games")
        .iter()
        .map(|game| game["number"].as_u64().expect("number"))
        .collect()
}

// --------------------------------------------------------------- db_list

#[tokio::test]
async fn the_list_names_every_base_with_its_kind_and_alias() {
    let (_dir, ctx) = rig();
    let answer = ok(&ctx, "db_list", json!({})).await;
    let bases = answer["bases"].as_array().expect("bases");
    assert_eq!(bases.len(), 7);
    assert_eq!(bases[0]["base_id"], "games");
    assert_eq!(bases[0]["kind"], "si4");
    assert_eq!(bases[0]["games"], 3);
    assert_eq!(bases[0]["root"], "home:Databases/games.si4");
    assert_eq!(bases[1]["base_id"], "extra");
    assert_eq!(bases[1]["kind"], "pgn");
    // A PGN is only counted once it is read: the listing does not read it.
    assert!(bases[1].get("games").is_none(), "{:?}", bases[1]);
}

#[tokio::test]
async fn a_file_that_is_not_a_database_is_listed_and_fails_only_when_read() {
    let (_dir, ctx) = rig();
    let answer = ok(&ctx, "db_list", json!({})).await;
    let bases = answer["bases"].as_array().expect("bases");
    assert_eq!(bases[2]["base_id"], "broken");
    assert!(bases[2].get("games").is_none());
    assert_eq!(
        code(&ctx, "db_search_header", json!({"base": "broken"})).await,
        ErrorCode::CorruptFile
    );
}

#[tokio::test]
async fn the_summary_of_the_list_names_the_bases() {
    let (_dir, ctx) = rig();
    let output = run(&ctx, "db_list", json!({})).await.expect("list");
    assert!(
        output.summary.contains("games (3 games, si4)"),
        "{}",
        output.summary
    );
    assert!(
        output.summary.contains("boards (4 games, si4)"),
        "{}",
        output.summary
    );
    assert!(output.summary.contains("extra (pgn)"), "{}", output.summary);
}

#[tokio::test]
async fn a_context_without_databases_answers_that_none_is_available() {
    let ctx = ToolContext::new(
        Vec::new(),
        None,
        EngineLimits::new(1, 1, 16),
        EnginePool::new(),
    );
    let output = run(&ctx, "db_list", json!({})).await.expect("list");
    assert_eq!(
        output.structured["bases"].as_array().expect("bases").len(),
        0
    );
    assert_eq!(output.summary, "No database is available.");
    let error = match run(&ctx, "db_get_game", json!({"base": "games", "number": 1})).await {
        Err(CallError::Tool(error)) => error,
        other => panic!("expected an error, got {other:?}"),
    };
    assert_eq!(error.code(), ErrorCode::UnknownBase);
    assert!(
        error.hint().unwrap_or_default().contains("db_list"),
        "{error:?}"
    );
}

// --------------------------------------------------------------- db_info

#[tokio::test]
async fn the_information_of_a_base_counts_games_results_and_dates() {
    let (_dir, ctx) = rig();
    let info = ok(&ctx, "db_info", json!({"base": "games"})).await;
    assert_eq!(info["base_id"], "games");
    assert_eq!(info["kind"], "si4");
    assert_eq!(info["games"], 3);
    assert_eq!(info["deleted"], 0);
    assert_eq!(info["results"]["white_win"], 1);
    assert_eq!(info["results"]["draw"], 1);
    assert_eq!(info["results"]["black_win"], 1);
    assert_eq!(info["results"]["unknown"], 0);
    assert_eq!(info["date_range"]["min"], "2023.09.01");
    assert_eq!(info["date_range"]["max"], "2024.04.11");
}

#[tokio::test]
async fn the_most_frequent_players_and_events_come_first() {
    let (_dir, ctx) = rig();
    let info = ok(&ctx, "db_info", json!({"base": "games"})).await;
    let players = info["top_players"].as_array().expect("top_players");
    // Alpha plays all three games, the others one each; ties are in
    // alphabetical order, so the answer never changes.
    assert_eq!(players[0]["name"], "Alpha, A");
    assert_eq!(players[0]["games"], 3);
    let rest: Vec<&str> = players[1..]
        .iter()
        .map(|p| p["name"].as_str().expect("name"))
        .collect();
    assert_eq!(rest, ["Beta, B", "Gamma, G"]);
    let events = info["top_events"].as_array().expect("top_events");
    assert_eq!(events[0]["name"], "Candidates");
    assert_eq!(events[0]["games"], 2);
    assert_eq!(events[1]["name"], "Open");
}

#[tokio::test]
async fn a_base_without_dates_has_no_range_and_a_pgn_is_described_too() {
    let (_dir, ctx) = rig();
    let info = ok(&ctx, "db_info", json!({"base": "extra"})).await;
    assert_eq!(info["kind"], "pgn");
    assert_eq!(info["games"], 1);
    assert_eq!(info["results"]["unknown"], 1);
    assert!(info.get("date_range").is_none(), "{info}");
    let summary = run(&ctx, "db_info", json!({"base": "extra"}))
        .await
        .expect("info")
        .summary;
    assert!(summary.contains("1 games (0 deleted)"), "{summary}");
}

#[tokio::test]
async fn the_information_of_an_unknown_or_broken_base_is_an_error() {
    let (_dir, ctx) = rig();
    assert_eq!(
        code(&ctx, "db_info", json!({"base": "mega"})).await,
        ErrorCode::UnknownBase
    );
    assert_eq!(
        code(&ctx, "db_info", json!({"base": "broken"})).await,
        ErrorCode::CorruptFile
    );
}

// ----------------------------------------------------- db_search_position

#[tokio::test]
async fn a_position_is_found_in_the_main_line_with_the_ply_of_the_hit() {
    let (_dir, ctx) = rig();
    let answer = ok(
        &ctx,
        "db_search_position",
        json!({"base": "boards", "moves": ["e4", "e5", "Nf3"]}),
    )
    .await;
    assert_eq!(answer["matched"], 2);
    assert_eq!(answer["total"], 4);
    assert_eq!(numbers(&answer), vec![1, 3]);
    // The position comes after three half moves.
    assert_eq!(answer["games"][0]["ply"], 3);
    assert_eq!(answer["games"][1]["ply"], 3);
}

#[tokio::test]
async fn the_same_position_can_be_given_as_a_fen() {
    let (_dir, ctx) = rig();
    let by_moves = ok(
        &ctx,
        "db_search_position",
        json!({"base": "boards", "moves": ["e4", "e5", "Nf3"]}),
    )
    .await;
    let by_fen = ok(
        &ctx,
        "db_search_position",
        json!({"base": "boards",
               "fen": "rnbqkbnr/pppp1ppp/8/4p3/4P3/5N2/PPPP1PPP/RNBQKB1R b KQkq - 1 2"}),
    )
    .await;
    assert_eq!(numbers(&by_fen), numbers(&by_moves));
}

#[tokio::test]
async fn a_variation_is_searched_only_when_asked() {
    let (_dir, ctx) = rig();
    let main_only = ok(
        &ctx,
        "db_search_position",
        json!({"base": "boards", "moves": ["e4", "e5", "Nf3"]}),
    )
    .await;
    assert_eq!(numbers(&main_only), vec![1, 3]);
    let with_variations = ok(
        &ctx,
        "db_search_position",
        json!({"base": "boards", "moves": ["e4", "e5", "Nf3"], "in_variations": true}),
    )
    .await;
    assert_eq!(numbers(&with_variations), vec![1, 2, 3]);
}

#[tokio::test]
async fn the_kind_of_match_widens_the_search() {
    let (_dir, ctx) = rig();
    // After 1.e4 e5 2.Nf3 d6 the knight is on f3 and the pawn on d6: the
    // exact position is only game 3, but by material every game of the base
    // with the same men and the same side to move counts.
    let exact = ok(
        &ctx,
        "db_search_position",
        json!({"base": "boards", "moves": ["e4", "e5", "Nf3", "d6"]}),
    )
    .await;
    assert_eq!(numbers(&exact), vec![3]);
    let material = ok(
        &ctx,
        "db_search_position",
        json!({"base": "boards", "moves": ["e4", "e5", "Nf3", "d6"], "match": "material"}),
    )
    .await;
    assert!(
        numbers(&material).len() >= numbers(&exact).len(),
        "material matches at least what exact does: {material}"
    );
    assert!(numbers(&material).contains(&3));
}

#[tokio::test]
async fn a_position_no_game_reaches_matches_nothing() {
    let (_dir, ctx) = rig();
    let answer = ok(
        &ctx,
        "db_search_position",
        json!({"base": "boards", "moves": ["a4", "a5", "Ra3"]}),
    )
    .await;
    assert_eq!(answer["matched"], 0);
    assert_eq!(numbers(&answer), Vec::<u64>::new());
}

#[tokio::test]
async fn a_position_search_pages_and_keeps_the_ply() {
    let (_dir, ctx) = rig();
    let found = ok(
        &ctx,
        "db_search_position",
        json!({"base": "boards", "moves": ["e4", "e5", "Nf3"], "limit": 1}),
    )
    .await;
    assert_eq!(numbers(&found), vec![1]);
    let result_id = found["result_id"].as_str().expect("result_id").to_owned();
    let page = ok(
        &ctx,
        "db_results",
        json!({"result_id": result_id, "offset": 1}),
    )
    .await;
    assert_eq!(numbers(&page), vec![3]);
    assert_eq!(page["games"][0]["ply"], 3);
}

#[tokio::test]
async fn a_header_search_pages_without_a_ply() {
    let (_dir, ctx) = rig();
    let found = ok(&ctx, "db_search_header", json!({"base": "games"})).await;
    assert!(found["games"][0].get("ply").is_none(), "{found}");
    let result_id = found["result_id"].as_str().expect("result_id").to_owned();
    let page = ok(&ctx, "db_results", json!({"result_id": result_id})).await;
    assert!(page["games"][0].get("ply").is_none(), "{page}");
}

#[tokio::test]
async fn a_position_search_narrows_an_earlier_one() {
    let (_dir, ctx) = rig();
    let players = ok(
        &ctx,
        "db_search_header",
        json!({"base": "boards", "player": "Main, C"}),
    )
    .await;
    let id = players["result_id"].as_str().expect("result_id").to_owned();
    let narrowed = ok(
        &ctx,
        "db_search_position",
        json!({"base": "boards", "moves": ["e4", "e5", "Nf3"],
               "within": {"result_id": id, "op": "and"}}),
    )
    .await;
    assert_eq!(numbers(&narrowed), vec![3]);
}

#[tokio::test]
async fn an_illegal_move_or_a_bad_fen_is_refused_before_the_search() {
    let (_dir, ctx) = rig();
    assert_eq!(
        code(
            &ctx,
            "db_search_position",
            json!({"base": "boards", "moves": ["e4", "e9"]})
        )
        .await,
        ErrorCode::IllegalMove
    );
    assert_eq!(
        code(
            &ctx,
            "db_search_position",
            json!({"base": "boards", "fen": "not a fen"})
        )
        .await,
        ErrorCode::InvalidPosition
    );
}

// ------------------------------------------------------- db_search_header

#[tokio::test]
async fn a_player_matches_either_colour_and_a_side_only_its_own() {
    let (_dir, ctx) = rig();
    let both = ok(
        &ctx,
        "db_search_header",
        json!({"base": "games", "player": "Alpha"}),
    )
    .await;
    assert_eq!(both["matched"], 3);
    assert_eq!(both["total"], 3);
    assert_eq!(numbers(&both), vec![1, 2, 3]);

    let white = ok(
        &ctx,
        "db_search_header",
        json!({"base": "games", "white": "Alpha"}),
    )
    .await;
    assert_eq!(white["matched"], 1);
    assert_eq!(numbers(&white), vec![1]);
}

#[tokio::test]
async fn names_match_by_prefix_ignoring_case() {
    let (_dir, ctx) = rig();
    let answer = ok(
        &ctx,
        "db_search_header",
        json!({"base": "games", "player": "alp"}),
    )
    .await;
    assert_eq!(answer["matched"], 3);
}

#[tokio::test]
async fn an_event_a_result_and_a_date_range_narrow_the_search() {
    let (_dir, ctx) = rig();
    let event = ok(
        &ctx,
        "db_search_header",
        json!({"base": "games", "event": "Candidates"}),
    )
    .await;
    assert_eq!(numbers(&event), vec![1, 2]);

    let drawn = ok(
        &ctx,
        "db_search_header",
        json!({"base": "games", "results": ["1/2-1/2"]}),
    )
    .await;
    assert_eq!(numbers(&drawn), vec![2]);

    let old = ok(
        &ctx,
        "db_search_header",
        json!({"base": "games", "date_max": "2023"}),
    )
    .await;
    assert_eq!(numbers(&old), vec![3]);
}

#[tokio::test]
async fn an_eco_range_and_a_length_narrow_the_search() {
    let (_dir, ctx) = rig();
    // The Sicilian of game 1 (B20 to B99).
    let sicilian = ok(
        &ctx,
        "db_search_header",
        json!({"base": "games", "eco_min": "B20", "eco_max": "B99"}),
    )
    .await;
    assert_eq!(numbers(&sicilian), vec![1]);
    assert_eq!(sicilian["games"][0]["eco"], "B50");

    let short = ok(
        &ctx,
        "db_search_header",
        json!({"base": "games", "plies_max": 2}),
    )
    .await;
    assert_eq!(numbers(&short), vec![2]);
}

#[tokio::test]
async fn a_malformed_eco_code_or_date_is_refused_before_the_search() {
    let (_dir, ctx) = rig();
    assert_eq!(
        code(
            &ctx,
            "db_search_header",
            json!({"base": "games", "eco_min": "ZZ9"})
        )
        .await,
        ErrorCode::InvalidArguments
    );
    assert_eq!(
        code(
            &ctx,
            "db_search_header",
            json!({"base": "games", "date_min": "yesterday"})
        )
        .await,
        ErrorCode::InvalidArguments
    );
    assert_eq!(
        code(
            &ctx,
            "db_search_header",
            json!({"base": "games", "results": ["won"]})
        )
        .await,
        ErrorCode::InvalidArguments
    );
}

#[tokio::test]
async fn an_unknown_base_lists_the_ids_that_exist() {
    let (_dir, ctx) = rig();
    let error = match run(&ctx, "db_search_header", json!({"base": "twic"})).await {
        Err(CallError::Tool(error)) => error,
        other => panic!("expected an error, got {other:?}"),
    };
    assert_eq!(error.code(), ErrorCode::UnknownBase);
    let hint = error.hint().unwrap_or_default().to_owned();
    assert!(
        hint.contains("games") && hint.contains("extra") && hint.contains("boards"),
        "{hint}"
    );
}

#[tokio::test]
async fn a_search_of_a_pgn_base_reads_the_file_on_the_first_call() {
    let (_dir, ctx) = rig();
    let answer = ok(
        &ctx,
        "db_search_header",
        json!({"base": "extra", "player": "Delta"}),
    )
    .await;
    assert_eq!(answer["matched"], 1);
    assert_eq!(answer["total"], 1);
    // Now that it is open, the listing knows how many games it holds.
    let listed = ok(&ctx, "db_list", json!({})).await;
    assert_eq!(listed["bases"][1]["games"], 1);
}

// ----------------------------------------------------- paging and within

#[tokio::test]
async fn a_search_pages_through_its_result_id() {
    let (_dir, ctx) = rig();
    let first = ok(
        &ctx,
        "db_search_header",
        json!({"base": "games", "player": "Alpha", "limit": 1}),
    )
    .await;
    assert_eq!(first["matched"], 3);
    assert_eq!(numbers(&first), vec![1]);
    let result_id = first["result_id"].as_str().expect("result_id").to_owned();

    let page = ok(
        &ctx,
        "db_results",
        json!({"result_id": result_id, "offset": 1, "limit": 1}),
    )
    .await;
    assert_eq!(page["matched"], 3);
    assert_eq!(page["offset"], 1);
    assert_eq!(numbers(&page), vec![2]);
}

#[tokio::test]
async fn a_limit_above_the_ceiling_is_clamped_and_zero_gives_one() {
    let (_dir, ctx) = rig();
    let answer = ok(
        &ctx,
        "db_search_header",
        json!({"base": "games", "limit": 9000}),
    )
    .await;
    assert_eq!(numbers(&answer).len(), 3, "only three games exist");
    let one = ok(
        &ctx,
        "db_search_header",
        json!({"base": "games", "limit": 0}),
    )
    .await;
    assert_eq!(numbers(&one).len(), 1);
}

#[tokio::test]
async fn within_keeps_the_games_of_both_searches_or_of_either() {
    let (_dir, ctx) = rig();
    let alpha = ok(
        &ctx,
        "db_search_header",
        json!({"base": "games", "player": "Alpha"}),
    )
    .await;
    let id = alpha["result_id"].as_str().expect("result_id").to_owned();

    let and = ok(
        &ctx,
        "db_search_header",
        json!({"base": "games", "event": "Candidates",
               "within": {"result_id": id.clone(), "op": "and"}}),
    )
    .await;
    assert_eq!(numbers(&and), vec![1, 2]);

    let gamma = ok(
        &ctx,
        "db_search_header",
        json!({"base": "games", "white": "Gamma"}),
    )
    .await;
    let gamma_id = gamma["result_id"].as_str().expect("result_id").to_owned();
    let or = ok(
        &ctx,
        "db_search_header",
        json!({"base": "games", "event": "Candidates",
               "within": {"result_id": gamma_id, "op": "or"}}),
    )
    .await;
    assert_eq!(numbers(&or), vec![1, 2, 3]);
}

#[tokio::test]
async fn an_unknown_result_id_and_one_of_another_base_are_refused() {
    let (_dir, ctx) = rig();
    assert_eq!(
        code(&ctx, "db_results", json!({"result_id": "r999"})).await,
        ErrorCode::UnknownHandle
    );
    let other = ok(&ctx, "db_search_header", json!({"base": "extra"})).await;
    let id = other["result_id"].as_str().expect("result_id").to_owned();
    assert_eq!(
        code(
            &ctx,
            "db_search_header",
            json!({"base": "games", "within": {"result_id": id, "op": "and"}})
        )
        .await,
        ErrorCode::InvalidArguments
    );
}

// ------------------------------------------------------------ db_get_game

#[tokio::test]
async fn a_game_comes_with_its_headers_and_its_main_line_in_san() {
    let (_dir, ctx) = rig();
    let answer = ok(&ctx, "db_get_game", json!({"base": "games", "number": 1})).await;
    assert_eq!(answer["game"]["white"], "Alpha, A");
    assert_eq!(answer["game"]["black"], "Beta, B");
    assert_eq!(answer["game"]["result"], "1-0");
    assert_eq!(answer["game"]["event"], "Candidates");
    assert_eq!(answer["game"]["site"], "London");
    assert_eq!(answer["game"]["date"], "2024.04.10");
    assert_eq!(answer["game"]["white_elo"], 2700);
    assert_eq!(
        answer["moves"]
            .as_array()
            .expect("moves")
            .iter()
            .map(|m| m.as_str().unwrap_or_default())
            .collect::<Vec<_>>(),
        ["e4", "c5", "Nf3", "d6"]
    );
    assert_eq!(answer["truncated"], false);
}

#[tokio::test]
async fn a_game_number_outside_the_base_says_the_range() {
    let (_dir, ctx) = rig();
    for number in [0, 4] {
        let error = match run(
            &ctx,
            "db_get_game",
            json!({"base": "games", "number": number}),
        )
        .await
        {
            Err(CallError::Tool(error)) => error,
            other => panic!("expected an error, got {other:?}"),
        };
        assert_eq!(error.code(), ErrorCode::InvalidArguments);
        assert!(
            error.hint().unwrap_or_default().contains("1 to 3"),
            "{error:?}"
        );
    }
}

// ------------------------------------------------------------- the hosts

#[tokio::test]
async fn an_unknown_field_is_refused_so_a_typo_never_widens_a_search() {
    let (_dir, ctx) = rig();
    assert_eq!(
        code(
            &ctx,
            "db_search_header",
            json!({"base": "games", "played_by": "Alpha"})
        )
        .await,
        ErrorCode::InvalidArguments
    );
}

#[test]
fn the_tools_refuse_to_run_without_a_context() {
    for (name, args) in [
        ("db_list", json!({})),
        ("db_info", json!({"base": "games"})),
        ("db_search_header", json!({"base": "games"})),
        (
            "db_search_position",
            json!({"base": "games", "moves": ["e4"]}),
        ),
        ("db_results", json!({"result_id": "r1"})),
        ("db_get_game", json!({"base": "games", "number": 1})),
    ] {
        match call(name, &args) {
            Err(CallError::Tool(error)) => {
                assert_eq!(error.code(), ErrorCode::NotAvailable, "{name}");
            }
            other => panic!("{name} answered without a context: {other:?}"),
        }
        assert!(
            mychess_app::llm_tools::needs_context(name, &json!({})),
            "{name}"
        );
    }
}

// -------------------------------------------------------- db_search_moves

#[tokio::test]
async fn a_sequence_of_moves_is_found_with_the_ply_after_its_first_move() {
    let (_dir, ctx) = rig();
    let answer = ok(
        &ctx,
        "db_search_moves",
        json!({"base": "boards", "moves": ["e4", "e5", "Nf3"]}),
    )
    .await;
    assert_eq!(answer["matched"], 2);
    assert_eq!(answer["total"], 4);
    assert_eq!(numbers(&answer), vec![1, 3]);
    // The board of a hit is the one right after the first move of the list.
    assert_eq!(answer["games"][0]["ply"], 1);
}

#[tokio::test]
async fn a_wildcard_stands_for_any_move_in_between() {
    let (_dir, ctx) = rig();
    let answer = ok(
        &ctx,
        "db_search_moves",
        json!({"base": "boards", "moves": ["e4", "?", "Nf3"]}),
    )
    .await;
    assert_eq!(numbers(&answer), vec![1, 3]);
}

#[tokio::test]
async fn a_wildcard_cannot_open_the_list() {
    let (_dir, ctx) = rig();
    assert_eq!(
        code(
            &ctx,
            "db_search_moves",
            json!({"base": "boards", "moves": ["?", "Nf3"]})
        )
        .await,
        ErrorCode::InvalidArguments
    );
}

#[tokio::test]
async fn the_side_decides_who_plays_the_first_move_of_the_list() {
    let (_dir, ctx) = rig();
    let black = ok(
        &ctx,
        "db_search_moves",
        json!({"base": "boards", "moves": ["e5"], "side": "black"}),
    )
    .await;
    assert_eq!(numbers(&black), vec![1, 3]);
    let white = ok(
        &ctx,
        "db_search_moves",
        json!({"base": "boards", "moves": ["e5"], "side": "white"}),
    )
    .await;
    assert_eq!(white["matched"], 0, "{white}");
}

#[tokio::test]
async fn max_ply_keeps_the_sequence_near_the_start() {
    let (_dir, ctx) = rig();
    // Game 2 opens with 1.d4; game 3 plays d4 on move 3.
    let anywhere = ok(
        &ctx,
        "db_search_moves",
        json!({"base": "boards", "moves": ["d4"]}),
    )
    .await;
    assert_eq!(numbers(&anywhere), vec![2, 3]);
    let first_move = ok(
        &ctx,
        "db_search_moves",
        json!({"base": "boards", "moves": ["d4"], "max_ply": 0}),
    )
    .await;
    assert_eq!(numbers(&first_move), vec![2]);
}

#[tokio::test]
async fn a_sequence_inside_a_variation_is_found_only_when_asked() {
    let (_dir, ctx) = rig();
    let with_variations = ok(
        &ctx,
        "db_search_moves",
        json!({"base": "boards", "moves": ["e4", "e5", "Nf3"], "in_variations": true}),
    )
    .await;
    assert_eq!(numbers(&with_variations), vec![1, 2, 3]);
}

#[tokio::test]
async fn a_word_that_is_not_a_move_is_refused() {
    let (_dir, ctx) = rig();
    for moves in [json!(["zz9"]), json!(["e4", "not a move"])] {
        assert_eq!(
            code(
                &ctx,
                "db_search_moves",
                json!({"base": "boards", "moves": moves})
            )
            .await,
            ErrorCode::InvalidArguments,
            "{moves}"
        );
    }
}

#[tokio::test]
async fn a_move_search_needs_at_least_one_move_and_at_most_sixty_four() {
    let (_dir, ctx) = rig();
    assert_eq!(
        code(
            &ctx,
            "db_search_moves",
            json!({"base": "boards", "moves": []})
        )
        .await,
        ErrorCode::InvalidArguments
    );
    let too_many: Vec<&str> = std::iter::repeat_n("e4", 65).collect();
    assert_eq!(
        code(
            &ctx,
            "db_search_moves",
            json!({"base": "boards", "moves": too_many})
        )
        .await,
        ErrorCode::LimitExceeded
    );
}

#[tokio::test]
async fn a_start_ply_past_the_format_is_refused() {
    let (_dir, ctx) = rig();
    assert_eq!(
        code(
            &ctx,
            "db_search_moves",
            json!({"base": "boards", "moves": ["e4"], "max_ply": 255})
        )
        .await,
        ErrorCode::InvalidArguments
    );
}

#[tokio::test]
async fn a_move_search_narrows_an_earlier_one() {
    let (_dir, ctx) = rig();
    let players = ok(
        &ctx,
        "db_search_header",
        json!({"base": "boards", "player": "Main, C"}),
    )
    .await;
    let id = players["result_id"].as_str().expect("result_id").to_owned();
    let narrowed = ok(
        &ctx,
        "db_search_moves",
        json!({"base": "boards", "moves": ["e4", "e5", "Nf3"],
               "within": {"result_id": id, "op": "and"}}),
    )
    .await;
    assert_eq!(numbers(&narrowed), vec![3]);
}

// ------------------------------------------------------ db_search_pattern

#[tokio::test]
async fn a_pawn_structure_preset_finds_the_game_that_has_it() {
    let (_dir, ctx) = rig();
    let answer = ok(
        &ctx,
        "db_search_pattern",
        json!({"base": "patterns", "preset": "iqp"}),
    )
    .await;
    assert_eq!(answer["matched"], 1, "{answer}");
    assert_eq!(numbers(&answer), vec![1]);
    assert!(
        answer["games"][0]["ply"].as_u64().is_some(),
        "the hit carries its ply: {answer}"
    );
}

#[tokio::test]
async fn a_tactic_preset_finds_the_move_that_plays_it() {
    let (_dir, ctx) = rig();
    let answer = ok(
        &ctx,
        "db_search_pattern",
        json!({"base": "patterns", "preset": "promotion"}),
    )
    .await;
    assert_eq!(numbers(&answer), vec![2], "{answer}");
}

#[tokio::test]
async fn an_ending_preset_matches_on_the_material() {
    let (_dir, ctx) = rig();
    let pawns = ok(
        &ctx,
        "db_search_pattern",
        json!({"base": "patterns", "preset": "ending-pawns"}),
    )
    .await;
    assert_eq!(numbers(&pawns), vec![3], "{pawns}");
    let rooks = ok(
        &ctx,
        "db_search_pattern",
        json!({"base": "patterns", "preset": "ending-rooks"}),
    )
    .await;
    assert_eq!(numbers(&rooks), vec![4], "{rooks}");
}

#[tokio::test]
async fn a_preset_that_has_no_side_refuses_one() {
    let (_dir, ctx) = rig();
    assert_eq!(
        code(
            &ctx,
            "db_search_pattern",
            json!({"base": "patterns", "preset": "iqp", "side": "white"})
        )
        .await,
        ErrorCode::InvalidArguments
    );
    assert_eq!(
        code(
            &ctx,
            "db_search_pattern",
            json!({"base": "patterns", "preset": "ending-rooks", "side": "black"})
        )
        .await,
        ErrorCode::InvalidArguments
    );
}

#[tokio::test]
async fn a_preset_takes_only_its_own_parameters() {
    let (_dir, ctx) = rig();
    // `n` belongs to mate_in, not to the structures or the endings.
    for preset in ["iqp", "ending-pawns"] {
        assert_eq!(
            code(
                &ctx,
                "db_search_pattern",
                json!({"base": "patterns", "preset": preset, "params": {"n": 3}})
            )
            .await,
            ErrorCode::InvalidArguments,
            "{preset}"
        );
    }
    // And a value out of its range is refused with the range in the message.
    let error = match run(
        &ctx,
        "db_search_pattern",
        json!({"base": "patterns", "preset": "mate_in", "params": {"n": 9}}),
    )
    .await
    {
        Err(CallError::Tool(error)) => error,
        other => panic!("expected an error, got {other:?}"),
    };
    assert_eq!(error.code(), ErrorCode::InvalidArguments);
    assert!(error.summary().contains("1 to 5"), "{}", error.summary());
}

#[tokio::test]
async fn a_preset_that_takes_a_side_accepts_one() {
    let (_dir, ctx) = rig();
    let white = ok(
        &ctx,
        "db_search_pattern",
        json!({"base": "patterns", "preset": "promotion", "side": "white"}),
    )
    .await;
    assert_eq!(numbers(&white), vec![2], "{white}");
    let black = ok(
        &ctx,
        "db_search_pattern",
        json!({"base": "patterns", "preset": "promotion", "side": "black"}),
    )
    .await;
    assert_eq!(black["matched"], 0, "{black}");
}

#[tokio::test]
async fn an_unknown_preset_is_refused_with_the_list_in_the_schema() {
    let (_dir, ctx) = rig();
    assert_eq!(
        code(
            &ctx,
            "db_search_pattern",
            json!({"base": "patterns", "preset": "no-such-preset"})
        )
        .await,
        ErrorCode::InvalidArguments
    );
}

#[tokio::test]
async fn a_pattern_search_narrows_an_earlier_one() {
    let (_dir, ctx) = rig();
    let others = ok(
        &ctx,
        "db_search_header",
        json!({"base": "patterns", "player": "Rooks"}),
    )
    .await;
    let id = others["result_id"].as_str().expect("result_id").to_owned();
    let narrowed = ok(
        &ctx,
        "db_search_pattern",
        json!({"base": "patterns", "preset": "ending-pawns",
               "within": {"result_id": id, "op": "and"}}),
    )
    .await;
    assert_eq!(narrowed["matched"], 0, "{narrowed}");
}

// --------------------------------------------------------- player_profile

#[tokio::test]
async fn a_profile_splits_the_games_of_the_player_by_colour() {
    let (_dir, ctx) = rig();
    let answer = ok(
        &ctx,
        "player_profile",
        json!({"base": "players", "name": "Nord, Ana"}),
    )
    .await;
    assert_eq!(answer["name"], "Nord, Ana");
    assert_eq!(answer["games"], 3);
    // Two games with White (a win and a draw) and one with Black (a loss).
    assert_eq!(answer["as_white"]["games"], 2);
    assert_eq!(answer["as_white"]["score"], 75.0);
    assert_eq!(answer["as_black"]["games"], 1);
    assert_eq!(answer["as_black"]["score"], 0.0);
    assert!(answer.get("candidates").is_none(), "{answer}");
}

#[tokio::test]
async fn a_profile_reports_the_first_last_and_highest_rating() {
    let (_dir, ctx) = rig();
    let answer = ok(
        &ctx,
        "player_profile",
        json!({"base": "players", "name": "Nord, Ana"}),
    )
    .await;
    assert_eq!(answer["elo"]["first"], 2500);
    assert_eq!(answer["elo"]["last"], 2600);
    assert_eq!(answer["elo"]["max"], 2600);
}

#[tokio::test]
async fn a_profile_lists_the_opponents_and_the_opening_groups() {
    let (_dir, ctx) = rig();
    let answer = ok(
        &ctx,
        "player_profile",
        json!({"base": "players", "name": "Nord, Ana"}),
    )
    .await;
    let opponents = answer["opponents"].as_array().expect("opponents");
    let names: Vec<&str> = opponents
        .iter()
        .map(|row| row["name"].as_str().expect("name"))
        .collect();
    assert_eq!(names, vec!["Sul, Bia", "Leste, Caio"], "{answer}");
    assert_eq!(opponents[0]["games"], 2);
    assert_eq!(opponents[1]["games"], 1);

    let openings = answer["openings"].as_array().expect("openings");
    let groups: Vec<(&str, &str)> = openings
        .iter()
        .map(|row| {
            (
                row["eco_group"].as_str().expect("eco_group"),
                row["side"].as_str().expect("side"),
            )
        })
        .collect();
    assert!(groups.contains(&("B50-B59", "white")), "{answer}");
    assert!(groups.contains(&("C40-C49", "white")), "{answer}");
    assert!(groups.contains(&("D00-D09", "black")), "{answer}");
}

#[tokio::test]
async fn an_ambiguous_name_answers_with_the_candidates_and_no_statistics() {
    let (_dir, ctx) = rig();
    let answer = ok(
        &ctx,
        "player_profile",
        json!({"base": "players", "name": "Nord"}),
    )
    .await;
    let candidates = answer["candidates"].as_array().expect("candidates");
    let names: Vec<&str> = candidates
        .iter()
        .map(|name| name.as_str().expect("name"))
        .collect();
    assert_eq!(names, vec!["Nord, Ana", "Nord, Bo"], "{answer}");
    assert!(answer.get("games").is_none(), "{answer}");
    assert!(answer.get("as_white").is_none(), "{answer}");
}

#[tokio::test]
async fn an_exact_name_is_compared_letter_by_letter() {
    let (_dir, ctx) = rig();
    let found = ok(
        &ctx,
        "player_profile",
        json!({"base": "players", "name": "Nord, Ana", "exact": true}),
    )
    .await;
    assert_eq!(found["games"], 3);
    // The prefix would find it; the exact comparison does not.
    let missed = ok(
        &ctx,
        "player_profile",
        json!({"base": "players", "name": "nord, ana", "exact": true}),
    )
    .await;
    assert!(missed.get("games").is_none(), "{missed}");
    assert!(missed.get("candidates").is_none(), "{missed}");
}

#[tokio::test]
async fn a_name_the_base_does_not_have_is_an_answer_not_an_error() {
    let (_dir, ctx) = rig();
    let answer = ok(
        &ctx,
        "player_profile",
        json!({"base": "players", "name": "Nobody, N"}),
    )
    .await;
    assert_eq!(answer["name"], "Nobody, N");
    assert!(answer.get("games").is_none(), "{answer}");
    let output = run(
        &ctx,
        "player_profile",
        json!({"base": "players", "name": "Nobody, N"}),
    )
    .await
    .expect("profile");
    assert!(output.summary.contains("No player"), "{}", output.summary);
}

#[tokio::test]
async fn a_profile_of_an_unknown_base_names_the_ones_that_exist() {
    let (_dir, ctx) = rig();
    assert_eq!(
        code(
            &ctx,
            "player_profile",
            json!({"base": "nope", "name": "Nord, Ana"})
        )
        .await,
        ErrorCode::UnknownBase
    );
}

// --------------------------------------------------------- opening_explore

#[tokio::test]
async fn the_tree_of_the_start_position_counts_every_first_move() {
    let (_dir, ctx) = rig();
    let answer = ok(&ctx, "opening_explore", json!({"base": "boards"})).await;
    assert_eq!(answer["total"]["games"], 4);
    let moves = answer["moves"].as_array().expect("moves");
    let played: Vec<(&str, u64, f64)> = moves
        .iter()
        .map(|row| {
            (
                row["san"].as_str().expect("san"),
                row["games"].as_u64().expect("games"),
                row["share"].as_f64().expect("share"),
            )
        })
        .collect();
    // Two games open with 1.e4; the variation of game 2 is not a main line.
    assert_eq!(
        played,
        vec![("e4", 2, 50.0), ("d4", 1, 25.0), ("c4", 1, 25.0)],
        "{answer}"
    );
    assert_eq!(answer["truncated"], false);
}

#[tokio::test]
async fn the_tree_of_a_line_scores_from_the_point_of_view_of_the_side_to_move() {
    let (_dir, ctx) = rig();
    let answer = ok(
        &ctx,
        "opening_explore",
        json!({"base": "boards", "moves": ["e4", "e5", "Nf3"]}),
    )
    .await;
    assert_eq!(answer["total"]["games"], 2);
    let moves = answer["moves"].as_array().expect("moves");
    assert_eq!(moves.len(), 2, "{answer}");
    for row in moves {
        assert_eq!(row["games"], 1);
        assert_eq!(row["share"], 50.0);
        // Every game of the base is unfinished: half a point either way.
        assert_eq!(row["score"], 50.0);
    }
}

#[tokio::test]
async fn the_tree_names_the_best_games_with_the_ply_they_reach_the_position() {
    let (_dir, ctx) = rig();
    let answer = ok(
        &ctx,
        "opening_explore",
        json!({"base": "boards", "moves": ["e4", "e5", "Nf3"], "best_games": 2}),
    )
    .await;
    let games = answer["best_games"].as_array().expect("best_games");
    assert_eq!(games.len(), 2, "{answer}");
    for game in games {
        assert_eq!(game["ply"], 3, "{answer}");
    }
    let none = ok(
        &ctx,
        "opening_explore",
        json!({"base": "boards", "moves": ["e4", "e5", "Nf3"], "best_games": 0}),
    )
    .await;
    assert!(none.get("best_games").is_none(), "{none}");
}

#[tokio::test]
async fn the_tree_cuts_the_list_at_max_moves_and_says_so() {
    let (_dir, ctx) = rig();
    let answer = ok(
        &ctx,
        "opening_explore",
        json!({"base": "boards", "max_moves": 1}),
    )
    .await;
    assert_eq!(answer["moves"].as_array().expect("moves").len(), 1);
    assert_eq!(answer["truncated"], true);
    assert_eq!(answer["moves"][0]["san"], "e4");
}

#[tokio::test]
async fn a_position_no_game_reaches_has_no_tree() {
    let (_dir, ctx) = rig();
    let answer = ok(
        &ctx,
        "opening_explore",
        json!({"base": "boards", "moves": ["a4", "a5", "Ra3"]}),
    )
    .await;
    assert!(answer.get("total").is_none(), "{answer}");
    assert_eq!(answer["moves"].as_array().expect("moves").len(), 0);
    let output = run(
        &ctx,
        "opening_explore",
        json!({"base": "boards", "moves": ["a4", "a5", "Ra3"]}),
    )
    .await
    .expect("tree");
    assert!(output.summary.contains("No game"), "{}", output.summary);
}

#[tokio::test]
async fn the_tree_refuses_an_illegal_move_and_an_unknown_base() {
    let (_dir, ctx) = rig();
    assert_eq!(
        code(
            &ctx,
            "opening_explore",
            json!({"base": "boards", "moves": ["e4", "e9"]})
        )
        .await,
        ErrorCode::IllegalMove
    );
    assert_eq!(
        code(&ctx, "opening_explore", json!({"base": "nope"})).await,
        ErrorCode::UnknownBase
    );
}

// --------------------------------------------------------- opening_novelty

/// A game of `boards` against `boards` itself: the game is left out of the
/// scan, so the first position only it reaches is the novelty.
#[tokio::test]
async fn the_novelty_of_a_game_of_the_base_leaves_that_game_out() {
    let (_dir, ctx) = rig();
    let answer = ok(
        &ctx,
        "opening_novelty",
        json!({"base": "boards", "number": 1}),
    )
    .await;
    // Game 1 is 1.e4 e5 2.Nf3 Nc6; game 3 shares every position up to 2.Nf3.
    assert_eq!(answer["novelty"]["ply"], 4, "{answer}");
    assert_eq!(answer["novelty"]["san"], "Nc6", "{answer}");
    assert_eq!(answer["novelty"]["move_number"], 2, "{answer}");
    assert_eq!(answer["novelty"]["color"], "black", "{answer}");
    assert_eq!(answer["known_positions"], 3, "{answer}");
    assert_eq!(answer["plies"], 4, "{answer}");
    // The last known position is the one after 2.Nf3, reached by game 3.
    assert_eq!(answer["last_known_game"]["number"], 3, "{answer}");
    assert_eq!(answer["last_known_game"]["ply"], 3, "{answer}");
    assert!(
        answer["novelty"]["fen_before"]
            .as_str()
            .expect("fen")
            .starts_with("rnbqkbnr/pppp1ppp/8/4p3/4P3/5N2/PPPP1PPP/RNBQKB1R b"),
        "{answer}"
    );
}

#[tokio::test]
async fn a_game_given_as_pgn_is_searched_against_the_base() {
    let (_dir, ctx) = rig();
    let answer = ok(
        &ctx,
        "opening_novelty",
        json!({"base": "boards", "pgn": "1. e4 e5 2. Nf3 Nc6 3. Bb5 *"}),
    )
    .await;
    assert_eq!(answer["novelty"]["ply"], 5, "{answer}");
    assert_eq!(answer["novelty"]["san"], "Bb5", "{answer}");
    assert_eq!(answer["novelty"]["color"], "white", "{answer}");
    assert_eq!(answer["known_positions"], 4, "{answer}");
    // Only game 1 reaches the position after 2...Nc6.
    assert_eq!(answer["last_known_game"]["number"], 1, "{answer}");
}

/// A game whose every position occurs in the base is an answer, not an
/// error.
#[tokio::test]
async fn a_game_the_base_knows_to_the_end_has_no_novelty() {
    let (_dir, ctx) = rig();
    let answer = ok(
        &ctx,
        "opening_novelty",
        json!({"base": "boards", "pgn": "1. e4 e5 2. Nf3 Nc6 *"}),
    )
    .await;
    assert!(answer.get("novelty").is_none(), "{answer}");
    assert_eq!(answer["known_positions"], 4, "{answer}");
    assert_eq!(answer["plies"], 4, "{answer}");
    assert_eq!(answer["last_known_game"]["number"], 1, "{answer}");
}

/// The moves of a game inside a variation of a reference game do not count:
/// only main lines are scanned, as in `Game > Find Novelty`.
#[tokio::test]
async fn a_position_only_in_a_variation_of_the_base_is_not_known() {
    let (_dir, ctx) = rig();
    // 1.d4 d5 is the main line of game 2; 1.d4 Nf6 is nowhere.
    let answer = ok(
        &ctx,
        "opening_novelty",
        json!({"base": "boards", "pgn": "1. d4 Nf6 *"}),
    )
    .await;
    assert_eq!(answer["novelty"]["ply"], 2, "{answer}");
    assert_eq!(answer["novelty"]["san"], "Nf6", "{answer}");
    assert_eq!(answer["last_known_game"]["number"], 2, "{answer}");
}

#[tokio::test]
async fn the_game_may_come_from_another_base() {
    let (_dir, ctx) = rig();
    // Game 1 of `games` is 1.e4 c5 2.Nf3 d6; `boards` only knows 1.e4.
    let answer = ok(
        &ctx,
        "opening_novelty",
        json!({"base": "boards", "game_base": "games", "number": 1}),
    )
    .await;
    assert_eq!(answer["novelty"]["ply"], 2, "{answer}");
    assert_eq!(answer["novelty"]["san"], "c5", "{answer}");
    assert_eq!(answer["known_positions"], 1, "{answer}");
    // Games 1 and 3 of `boards` play 1.e4 and neither has a date: the
    // highest number settles the tie.
    assert_eq!(answer["last_known_game"]["number"], 3, "{answer}");
}

#[tokio::test]
async fn older_only_ignores_the_reference_games_that_are_not_older() {
    let (_dir, ctx) = rig();
    let pgn = "[Date \"2021.01.01\"]\n[White \"New, A\"]\n[Black \"New, B\"]\n\
        [Result \"*\"]\n\n1. e4 e5 *";
    // 1.e4 e5 is the main line of the game of 2022; with every game in the
    // scan there is no novelty.
    let all = ok(
        &ctx,
        "opening_novelty",
        json!({"base": "players", "pgn": pgn}),
    )
    .await;
    assert!(all.get("novelty").is_none(), "{all}");

    // Older than 2021 there is only 1.e4 c5 of 2020: 1...e5 becomes new.
    let older = ok(
        &ctx,
        "opening_novelty",
        json!({"base": "players", "pgn": pgn, "older_only": true}),
    )
    .await;
    assert_eq!(older["novelty"]["ply"], 2, "{older}");
    assert_eq!(older["novelty"]["san"], "e5", "{older}");
    assert_eq!(older["known_positions"], 1, "{older}");
    assert_eq!(older["last_known_game"]["number"], 1, "{older}");
}

#[tokio::test]
async fn a_novelty_on_the_first_move_knows_no_position_and_names_no_game() {
    let (_dir, ctx) = rig();
    let answer = ok(
        &ctx,
        "opening_novelty",
        json!({"base": "boards", "pgn": "1. Nh3 *"}),
    )
    .await;
    assert_eq!(answer["novelty"]["ply"], 1, "{answer}");
    assert_eq!(answer["novelty"]["san"], "Nh3", "{answer}");
    assert_eq!(answer["known_positions"], 0, "{answer}");
    assert!(answer.get("last_known_game").is_none(), "{answer}");
}

#[tokio::test]
async fn the_summary_of_a_novelty_names_the_move_and_the_last_game() {
    let (_dir, ctx) = rig();
    let summary = run(
        &ctx,
        "opening_novelty",
        json!({"base": "boards", "pgn": "1. e4 e5 2. Nf3 Nc6 3. Bb5 *"}),
    )
    .await
    .expect("novelty")
    .summary;
    assert!(summary.contains("3.Bb5"), "{summary}");
    assert!(summary.contains("ply 5 of 5"), "{summary}");
    assert!(summary.contains("#1"), "{summary}");

    let none = run(
        &ctx,
        "opening_novelty",
        json!({"base": "boards", "pgn": "1. e4 e5 2. Nf3 Nc6 *"}),
    )
    .await
    .expect("novelty")
    .summary;
    assert!(none.contains("No novelty"), "{none}");
}

#[tokio::test]
async fn a_call_names_exactly_one_game() {
    let (_dir, ctx) = rig();
    assert_eq!(
        code(&ctx, "opening_novelty", json!({"base": "boards"})).await,
        ErrorCode::InvalidArguments
    );
    assert_eq!(
        code(
            &ctx,
            "opening_novelty",
            json!({"base": "boards", "number": 1, "pgn": "1. e4 *"})
        )
        .await,
        ErrorCode::InvalidArguments
    );
    assert_eq!(
        code(
            &ctx,
            "opening_novelty",
            json!({"base": "boards", "pgn": "1. e4 *", "game_base": "games"})
        )
        .await,
        ErrorCode::InvalidArguments
    );
}

#[tokio::test]
async fn an_unknown_base_and_a_number_out_of_range_are_refused() {
    let (_dir, ctx) = rig();
    assert_eq!(
        code(
            &ctx,
            "opening_novelty",
            json!({"base": "nope", "number": 1})
        )
        .await,
        ErrorCode::UnknownBase
    );
    assert_eq!(
        code(
            &ctx,
            "opening_novelty",
            json!({"base": "boards", "game_base": "nope", "number": 1})
        )
        .await,
        ErrorCode::UnknownBase
    );
    assert_eq!(
        code(
            &ctx,
            "opening_novelty",
            json!({"base": "boards", "number": 99})
        )
        .await,
        ErrorCode::InvalidArguments
    );
    assert_eq!(
        code(
            &ctx,
            "opening_novelty",
            json!({"base": "boards", "number": 0})
        )
        .await,
        ErrorCode::InvalidArguments
    );
}

#[tokio::test]
async fn a_pgn_without_moves_or_with_two_games_is_refused() {
    let (_dir, ctx) = rig();
    assert_eq!(
        code(
            &ctx,
            "opening_novelty",
            json!({"base": "boards", "pgn": "[White \"A\"]\n[Black \"B\"]\n[Result \"*\"]\n\n*"})
        )
        .await,
        ErrorCode::InvalidArguments
    );
    assert_eq!(
        code(
            &ctx,
            "opening_novelty",
            json!({"base": "boards", "pgn": "[White \"A\"]\n[Result \"*\"]\n\n1. e4 *\n\n\
                [White \"B\"]\n[Result \"*\"]\n\n1. d4 *"})
        )
        .await,
        ErrorCode::InvalidArguments
    );
}

#[tokio::test]
async fn a_pgn_above_the_ceiling_is_refused_before_it_is_read() {
    let (_dir, ctx) = rig();
    let huge = format!("1. e4 {} *", "{a comment} ".repeat(30_000));
    assert!(huge.len() > 256 * 1024);
    assert_eq!(
        code(
            &ctx,
            "opening_novelty",
            json!({"base": "boards", "pgn": huge})
        )
        .await,
        ErrorCode::LimitExceeded
    );
}

#[tokio::test]
async fn a_game_that_does_not_start_from_the_initial_position_is_not_available() {
    let (_dir, ctx) = rig();
    let pgn =
        "[SetUp \"1\"]\n[FEN \"8/5P2/8/k7/8/8/8/6K1 w - - 0 1\"]\n[Result \"*\"]\n\n1. f8=Q *";
    assert_eq!(
        code(
            &ctx,
            "opening_novelty",
            json!({"base": "boards", "pgn": pgn})
        )
        .await,
        ErrorCode::NotAvailable
    );
}

#[tokio::test]
async fn the_novelty_needs_a_context_and_a_readable_base() {
    let (_dir, ctx) = rig();
    // Without a context the tool refuses rather than reading anything.
    assert!(matches!(
        call("opening_novelty", &json!({"base": "boards", "number": 1})),
        Err(CallError::Tool(error)) if error.code() == ErrorCode::NotAvailable
    ));
    assert_eq!(
        code(
            &ctx,
            "opening_novelty",
            json!({"base": "broken", "pgn": "1. e4 *"})
        )
        .await,
        ErrorCode::CorruptFile
    );
}

/// A reference game played from a position of its own takes no part in the
/// novelty scan, so it is not named as the last game to reach a position
/// either, however recent it is.
#[tokio::test]
async fn a_reference_game_with_its_own_start_is_not_named_as_the_last_known() {
    let (_dir, ctx) = rig();
    let answer = ok(
        &ctx,
        "opening_novelty",
        json!({"base": "transpose", "pgn": "1. e4 e5 2. Nf3 *"}),
    )
    .await;
    assert_eq!(answer["novelty"]["ply"], 3, "{answer}");
    assert_eq!(answer["novelty"]["san"], "Nf3", "{answer}");
    assert_eq!(answer["known_positions"], 2, "{answer}");
    // Game 2 also holds the position after 1...e5 and is dated 2030, but it
    // starts from a FEN of its own: game 1 is the answer.
    assert_eq!(answer["last_known_game"]["number"], 1, "{answer}");
    assert_eq!(answer["last_known_game"]["date"], "2000.01.01", "{answer}");
}

/// `player` searches both colours with `ignore_colors`, which cannot be
/// combined with a side of its own: the call is refused instead of widening
/// the search without saying so.
#[tokio::test]
async fn player_together_with_white_or_black_is_refused() {
    let (_dir, ctx) = rig();
    assert_eq!(
        code(
            &ctx,
            "db_search_header",
            json!({"base": "games", "player": "Alpha", "white": "Beta"})
        )
        .await,
        ErrorCode::InvalidArguments
    );
    assert_eq!(
        code(
            &ctx,
            "db_search_header",
            json!({"base": "games", "player": "Alpha", "black": "Beta"})
        )
        .await,
        ErrorCode::InvalidArguments
    );
    // Each one alone still works.
    let either = ok(
        &ctx,
        "db_search_header",
        json!({"base": "games", "player": "Alpha"}),
    )
    .await;
    assert_eq!(either["matched"], 3, "{either}");
    let one_side = ok(
        &ctx,
        "db_search_header",
        json!({"base": "games", "white": "Alpha"}),
    )
    .await;
    assert_eq!(one_side["matched"], 1, "{one_side}");
}

// ------------------------------------------------------- cancelling a scan

/// The code of a failed call of a tool function.
fn error_code<T: std::fmt::Debug>(
    result: Result<T, mychess_app::llm_tools::ToolError>,
) -> ErrorCode {
    match result {
        Err(error) => error.code(),
        Ok(value) => panic!("the call should have been cancelled: {value:?}"),
    }
}

/// Spec M10-1, D4726: every scan takes the cancel token of the call, and a
/// cancelled one is answered `cancelled` — never with the half-built filter
/// of a scan that stopped, which reads like a complete result.
#[test]
fn a_cancelled_token_stops_every_scan_instead_of_answering_half_of_it() {
    use mychess_app::llm_tools::db;
    use mychess_db::CancelToken;

    let (_dir, ctx) = rig();
    let bases = ctx.bases_shared();
    let sets = ResultSets::new();
    let live = CancelToken::new();
    let stopped = CancelToken::new();
    stopped.cancel();

    let position = serde_json::from_value(json!({
        "base": "boards", "moves": ["e4", "e5", "Nf3"],
    }))
    .expect("arguments");
    assert!(db::search_position(&bases, &sets, None, &position, &live).is_ok());
    assert_eq!(
        error_code(db::search_position(
            &bases, &sets, None, &position, &stopped
        )),
        ErrorCode::Cancelled,
        "db_search_position"
    );

    let header =
        serde_json::from_value(json!({"base": "games", "player": "Alpha"})).expect("arguments");
    assert!(db::search(&bases, &sets, &header, &live).is_ok());
    assert_eq!(
        error_code(db::search(&bases, &sets, &header, &stopped)),
        ErrorCode::Cancelled,
        "db_search_header"
    );

    let moves = serde_json::from_value(json!({"base": "boards", "moves": ["e4", "e5"]}))
        .expect("arguments");
    assert!(db::search_moves(&bases, &sets, &moves, &live).is_ok());
    assert_eq!(
        error_code(db::search_moves(&bases, &sets, &moves, &stopped)),
        ErrorCode::Cancelled,
        "db_search_moves"
    );

    let pattern =
        serde_json::from_value(json!({"base": "patterns", "preset": "iqp"})).expect("arguments");
    assert!(db::search_pattern(&bases, &sets, &pattern, &live).is_ok());
    assert_eq!(
        error_code(db::search_pattern(&bases, &sets, &pattern, &stopped)),
        ErrorCode::Cancelled,
        "db_search_pattern"
    );

    let profile =
        serde_json::from_value(json!({"base": "players", "name": "Nord, Ana"})).expect("arguments");
    assert!(db::profile(&bases, &profile, &live).is_ok());
    assert_eq!(
        error_code(db::profile(&bases, &profile, &stopped)),
        ErrorCode::Cancelled,
        "player_profile"
    );

    let tree = serde_json::from_value(json!({"base": "boards", "moves": ["e4", "e5"]}))
        .expect("arguments");
    assert!(mychess_app::llm_tools::opening::explore(&bases, None, None, &tree, &live).is_ok());
    assert_eq!(
        error_code(mychess_app::llm_tools::opening::explore(
            &bases, None, None, &tree, &stopped
        )),
        ErrorCode::Cancelled,
        "opening_explore"
    );

    let novelty = serde_json::from_value(json!({"base": "transpose", "pgn": "1. e4 e5 2. Nf3 *"}))
        .expect("arguments");
    assert!(mychess_app::llm_tools::opening::novelty(&bases, &novelty, &live).is_ok());
    assert_eq!(
        error_code(mychess_app::llm_tools::opening::novelty(
            &bases, &novelty, &stopped
        )),
        ErrorCode::Cancelled,
        "opening_novelty"
    );
}

// ------------------------------------------------------- the cache of bases

/// The base of `ctx` with that id.
fn base_named<'a>(ctx: &'a ToolContext, id: &str) -> &'a AllowedBase {
    ctx.bases()
        .iter()
        .find(|base| base.id() == id)
        .unwrap_or_else(|| panic!("no base `{id}`"))
}

/// Gives the idle watch a few turns to run.
async fn settle() {
    for _ in 0..50 {
        tokio::task::yield_now().await;
    }
}

/// Spec M10-1, D4709: a base nobody reads for 60 s is closed, which gives the
/// file handle back. Windows refuses to rename or delete a file that is open,
/// so this is what lets the user move a base while the server runs.
#[tokio::test(start_paused = true)]
async fn an_idle_base_is_closed_and_its_file_can_then_be_renamed() {
    let (dir, ctx) = rig();
    let base = base_named(&ctx, "games");
    base.source().expect("open");
    assert!(base.is_open(), "the base did not open");

    tokio::time::advance(std::time::Duration::from_secs(61)).await;
    settle().await;
    assert!(!base.is_open(), "the idle base is still open");

    let from = dir.path().join("games.si4");
    let to = dir.path().join("moved.si4");
    std::fs::rename(&from, &to).expect("the file is free");
    assert!(to.is_file());
}

/// Spec M10-1, D4709: at most four files are open at a time; opening a fifth
/// closes the one that went unread longest.
#[tokio::test(start_paused = true)]
async fn at_most_four_bases_stay_open_and_the_oldest_one_goes_first() {
    let (_dir, ctx) = rig();
    let ids = ["games", "boards", "patterns", "players", "transpose"];
    for id in ids {
        base_named(&ctx, id).source().expect("open");
        // A second apart, so there is an oldest one. Far below the idle time.
        tokio::time::advance(std::time::Duration::from_secs(1)).await;
    }
    let open: Vec<&str> = ids
        .iter()
        .filter(|id| base_named(&ctx, id).is_open())
        .copied()
        .collect();
    assert_eq!(open.len(), 4, "{open:?}");
    assert!(!open.contains(&"games"), "the oldest base is still open");
    assert!(open.contains(&"transpose"), "the newest base was closed");
}

/// Spec M10-1, D4709: the GUI or the Scid may write the base while the server
/// holds it open. A file whose size or date changed is read again, so a search
/// never answers from an index that is no longer on disk.
#[tokio::test]
async fn a_base_whose_file_changed_is_read_again() {
    let dir = tempfile::tempdir().expect("tempdir");
    let path = dir.path().join("live.pgn");
    std::fs::write(
        &path,
        "[White \"A, A\"]\n[Black \"B, B\"]\n[Result \"*\"]\n\n1. e4 *\n",
    )
    .expect("write");
    let ctx = ToolContext::new(
        Vec::new(),
        None,
        EngineLimits::new(1, 1, 16),
        EnginePool::new(),
    )
    .with_databases(vec![AllowedBase::from_file(
        "live",
        "live",
        BaseFormat::Pgn,
        "home:Databases/live.pgn",
        path.clone(),
    )]);
    let base = base_named(&ctx, "live");
    base.source().expect("open");
    assert_eq!(base.games(), Some(1));

    std::fs::write(
        &path,
        "[White \"A, A\"]\n[Black \"B, B\"]\n[Result \"*\"]\n\n1. e4 *\n\n\
         [White \"C, C\"]\n[Black \"D, D\"]\n[Result \"*\"]\n\n1. d4 *\n",
    )
    .expect("rewrite");
    base.source().expect("reopen");
    assert_eq!(base.games(), Some(2), "the old index answered");
}

/// Spec M10-1, D4727 and D4709: a `result_id` names the games of a base as it
/// was. Once the file changes the numbers mean something else, so narrowing an
/// old set is refused instead of answering games of the wrong search.
#[tokio::test]
async fn a_result_id_expires_when_the_base_changes() {
    let dir = tempfile::tempdir().expect("tempdir");
    let path = dir.path().join("live.pgn");
    std::fs::write(
        &path,
        "[White \"A, A\"]\n[Black \"B, B\"]\n[Result \"*\"]\n\n1. e4 *\n",
    )
    .expect("write");
    let ctx = ToolContext::new(
        Vec::new(),
        None,
        EngineLimits::new(1, 1, 16),
        EnginePool::new(),
    )
    .with_databases(vec![AllowedBase::from_file(
        "live",
        "live",
        BaseFormat::Pgn,
        "home:Databases/live.pgn",
        path.clone(),
    )]);

    let first = ok(
        &ctx,
        "db_search_header",
        json!({"base": "live", "player": "A"}),
    )
    .await;
    let result_id = first["result_id"].as_str().expect("result_id").to_owned();
    // The same set still narrows while the file is untouched.
    let again = ok(
        &ctx,
        "db_search_header",
        json!({"base": "live", "player": "A", "within": {"result_id": result_id, "op": "and"}}),
    )
    .await;
    assert_eq!(again["matched"], 1, "{again}");

    std::fs::write(
        &path,
        "[White \"A, A\"]\n[Black \"B, B\"]\n[Result \"*\"]\n\n1. e4 *\n\n\
         [White \"C, C\"]\n[Black \"D, D\"]\n[Result \"*\"]\n\n1. d4 *\n",
    )
    .expect("rewrite");
    let stale = code(
        &ctx,
        "db_search_header",
        json!({"base": "live", "player": "A", "within": {"result_id": result_id, "op": "and"}}),
    )
    .await;
    assert_eq!(stale, ErrorCode::UnknownHandle);
}
