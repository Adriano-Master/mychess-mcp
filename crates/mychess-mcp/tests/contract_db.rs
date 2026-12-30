//! The database tools through an in-process MCP client, over a MyChess folder
//! built in a temporary directory (spec M10-1 section 6.8, D4707, D4727).
//!
//! The server finds the files itself: the test never hands it a base. What it
//! checks is the whole path of the host — discovery, ids, the root alias, the
//! file opened only when a tool reads it, and the eleven routes.
#![allow(clippy::expect_used, clippy::unwrap_used)]

mod common;

use std::path::{Path, PathBuf};

use clap::Parser;
use common::{args, structured, text};
use mychess_app::start::LayoutInputs;
use mychess_mcp::{Cli, Config};
use rmcp::model::CallToolRequestParams;
use serde_json::{Value, json};

const TWO: &str = "[Event \"Candidates\"]\n[Site \"London\"]\n[Date \"2024.04.10\"]\n\
    [White \"Alpha, A\"]\n[Black \"Beta, B\"]\n[Result \"1-0\"]\n\n1. e4 c5 2. Nf3 d6 1-0\n\n\
    [Event \"Open\"]\n[Site \"Lisbon\"]\n[Date \"2023.09.01\"]\n\
    [White \"Gamma, G\"]\n[Black \"Alpha, A\"]\n[Result \"0-1\"]\n\n1. d4 d5 0-1\n";

fn make_si4(dir: &Path, name: &str, pgn: &str) -> PathBuf {
    use mychess_db::si4::Si4Writer;
    use mychess_db::{CancelToken, ImportOptions, NoProgress, import_pgn};

    std::fs::create_dir_all(dir).expect("mkdir");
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

/// A MyChess folder with `Databases/twic.si4` (two games), a PGN in a
/// subfolder and a file of another kind.
fn home_with_bases(scratch: &Path) -> PathBuf {
    let home = scratch.join("MyChess");
    let databases = home.join("Databases");
    make_si4(&databases, "twic", TWO);
    std::fs::create_dir_all(databases.join("old")).expect("mkdir");
    std::fs::write(
        databases.join("old").join("friendly.pgn"),
        "[White \"Delta, D\"]\n[Black \"Alpha, A\"]\n[Result \"*\"]\n\n1. f4 *\n",
    )
    .expect("write pgn");
    std::fs::write(databases.join("notes.txt"), b"not a database").expect("write txt");
    std::fs::create_dir_all(home.join("Studies")).expect("mkdir");
    home
}

/// The configuration of a server whose MyChess folder is `MyChess` under
/// `scratch`, as `--home` resolves it.
fn config_for(scratch: &Path) -> Config {
    let cli =
        Cli::try_parse_from(["mychess-mcp", "--home", &scratch.to_string_lossy()]).expect("parse");
    Config::resolve(&cli.options(), LayoutInputs::default())
}

async fn call(
    client: &common::Client,
    tool: &'static str,
    arguments: &Value,
) -> rmcp::model::CallToolResult {
    client
        .call_tool(CallToolRequestParams::new(tool).with_arguments(args(arguments)))
        .await
        .expect("result")
}

#[tokio::test]
async fn the_database_tools_are_listed() {
    let scratch = tempfile::tempdir().expect("tempdir");
    home_with_bases(scratch.path());
    let client = common::connect(&config_for(scratch.path()), true).await;
    let names: Vec<String> = client
        .list_all_tools()
        .await
        .expect("list")
        .into_iter()
        .map(|tool| tool.name.to_string())
        .collect();
    for name in [
        "db_list",
        "db_info",
        "db_search_header",
        "db_search_position",
        "db_search_moves",
        "db_search_pattern",
        "db_results",
        "db_get_game",
        "player_profile",
        "opening_explore",
        "opening_novelty",
    ] {
        assert!(
            names.contains(&name.to_owned()),
            "{name} is missing: {names:?}"
        );
    }
    client.cancel().await.expect("cancel");
}

#[tokio::test]
async fn the_server_finds_the_bases_of_the_folder_and_names_them_by_alias() {
    let scratch = tempfile::tempdir().expect("tempdir");
    home_with_bases(scratch.path());
    let client = common::connect(&config_for(scratch.path()), true).await;

    let listed = call(&client, "db_list", &json!({})).await;
    assert_ne!(listed.is_error, Some(true), "{:?}", text(&listed));
    let bases = structured(&listed)["bases"]
        .as_array()
        .expect("bases")
        .clone();
    let ids: Vec<&str> = bases
        .iter()
        .map(|base| base["base_id"].as_str().expect("base_id"))
        .collect();
    // The `.si4` of the folder and the `.pgn` one level below it; the `.txt`
    // is not a database.
    assert!(ids.contains(&"twic"), "{ids:?}");
    assert!(ids.contains(&"friendly"), "{ids:?}");
    assert!(!ids.contains(&"notes"), "{ids:?}");

    let twic = bases
        .iter()
        .find(|base| base["base_id"] == "twic")
        .expect("twic");
    assert_eq!(twic["kind"], "si4");
    assert_eq!(twic["root"], "home:Databases/twic.si4");
    // The count comes from the index header, without opening the database.
    assert_eq!(twic["games"], 2);

    let friendly = bases
        .iter()
        .find(|base| base["base_id"] == "friendly")
        .expect("friendly");
    assert_eq!(friendly["kind"], "pgn");
    assert_eq!(friendly["root"], "home:Databases/old/friendly.pgn");
    client.cancel().await.expect("cancel");
}

#[tokio::test]
async fn a_search_pages_and_reads_a_game_of_a_base_the_server_found() {
    let scratch = tempfile::tempdir().expect("tempdir");
    home_with_bases(scratch.path());
    let client = common::connect(&config_for(scratch.path()), true).await;

    let found = call(
        &client,
        "db_search_header",
        &json!({"base": "twic", "player": "Alpha", "limit": 1}),
    )
    .await;
    assert_ne!(found.is_error, Some(true), "{:?}", text(&found));
    let outcome = structured(&found);
    assert_eq!(outcome["matched"], 2);
    assert_eq!(outcome["total"], 2);
    let result_id = outcome["result_id"].as_str().expect("result_id").to_owned();

    let page = call(
        &client,
        "db_results",
        &json!({"result_id": result_id, "offset": 1}),
    )
    .await;
    let games = structured(&page)["games"]
        .as_array()
        .expect("games")
        .clone();
    assert_eq!(games.len(), 1);
    assert_eq!(games[0]["number"], 2);

    let game = call(
        &client,
        "db_get_game",
        &json!({"base": "twic", "number": 1}),
    )
    .await;
    let detail = structured(&game);
    assert_eq!(detail["game"]["white"], "Alpha, A");
    assert_eq!(
        detail["moves"].as_array().expect("moves").len(),
        4,
        "{detail}"
    );
    assert!(text(&game).contains("Alpha, A"), "{:?}", text(&game));
    client.cancel().await.expect("cancel");
}

#[tokio::test]
async fn a_path_is_not_a_base_id() {
    let scratch = tempfile::tempdir().expect("tempdir");
    let home = home_with_bases(scratch.path());
    let client = common::connect(&config_for(scratch.path()), true).await;
    for base in [
        "home:Databases/twic.si4",
        "twic.si4",
        "../twic",
        &home.join("Databases").join("twic.si4").to_string_lossy(),
    ] {
        let answer = call(&client, "db_search_header", &json!({"base": base})).await;
        assert_eq!(answer.is_error, Some(true), "{base} was accepted");
        assert_eq!(structured(&answer)["code"], "unknown_base", "{base}");
    }
    client.cancel().await.expect("cancel");
}

#[tokio::test]
async fn a_server_without_a_folder_has_no_base_at_all() {
    let client = common::connect_default().await;
    let listed = call(&client, "db_list", &json!({})).await;
    assert_eq!(
        structured(&listed)["bases"]
            .as_array()
            .expect("bases")
            .len(),
        0
    );
    let answer = call(
        &client,
        "db_get_game",
        &json!({"base": "twic", "number": 1}),
    )
    .await;
    assert_eq!(answer.is_error, Some(true));
    assert_eq!(structured(&answer)["code"], "unknown_base");
    client.cancel().await.expect("cancel");
}

#[tokio::test]
async fn db_info_describes_a_base_the_server_found() {
    let scratch = tempfile::tempdir().expect("tempdir");
    home_with_bases(scratch.path());
    let client = common::connect(&config_for(scratch.path()), true).await;

    let described = call(&client, "db_info", &json!({"base": "twic"})).await;
    assert_ne!(described.is_error, Some(true), "{:?}", text(&described));
    let info = structured(&described);
    assert_eq!(info["base_id"], "twic");
    assert_eq!(info["kind"], "si4");
    assert_eq!(info["games"], 2);
    assert_eq!(info["deleted"], 0);
    assert_eq!(info["results"]["white_win"], 1);
    assert_eq!(info["results"]["black_win"], 1);
    assert_eq!(info["date_range"]["min"], "2023.09.01");
    assert_eq!(info["date_range"]["max"], "2024.04.10");
    // Alpha plays both games, the others one each.
    let players = info["top_players"].as_array().expect("top_players");
    assert_eq!(players[0]["name"], "Alpha, A", "{info}");
    assert_eq!(players[0]["games"], 2);
    assert!(text(&described).contains('2'), "{:?}", text(&described));
    client.cancel().await.expect("cancel");
}

#[tokio::test]
async fn a_position_search_reports_the_ply_of_the_game_it_found() {
    let scratch = tempfile::tempdir().expect("tempdir");
    home_with_bases(scratch.path());
    let client = common::connect(&config_for(scratch.path()), true).await;

    // Only the first game opens 1. e4 c5.
    let found = call(
        &client,
        "db_search_position",
        &json!({"base": "twic", "moves": ["e4", "c5"]}),
    )
    .await;
    assert_ne!(found.is_error, Some(true), "{:?}", text(&found));
    let outcome = structured(&found);
    assert_eq!(outcome["matched"], 1, "{outcome}");
    assert_eq!(outcome["total"], 2);
    let games = outcome["games"].as_array().expect("games");
    assert_eq!(games.len(), 1);
    assert_eq!(games[0]["number"], 1);
    assert_eq!(games[0]["ply"], 2, "{outcome}");
    client.cancel().await.expect("cancel");
}

#[tokio::test]
async fn a_move_search_finds_the_game_that_plays_the_sequence() {
    let scratch = tempfile::tempdir().expect("tempdir");
    home_with_bases(scratch.path());
    let client = common::connect(&config_for(scratch.path()), true).await;

    // Only the first game plays 1. e4 c5 2. Nf3.
    let found = call(
        &client,
        "db_search_moves",
        &json!({"base": "twic", "moves": ["e4", "c5", "Nf3"]}),
    )
    .await;
    assert_ne!(found.is_error, Some(true), "{:?}", text(&found));
    let outcome = structured(&found);
    assert_eq!(outcome["matched"], 1, "{outcome}");
    let games = outcome["games"].as_array().expect("games");
    assert_eq!(games[0]["number"], 1);
    // The board of a hit is the one right after the first move of the list.
    assert_eq!(games[0]["ply"], 1, "{outcome}");
    client.cancel().await.expect("cancel");
}

#[tokio::test]
async fn a_pattern_search_takes_only_the_presets_of_the_schema() {
    let scratch = tempfile::tempdir().expect("tempdir");
    home_with_bases(scratch.path());
    let client = common::connect(&config_for(scratch.path()), true).await;

    // Neither game of the base has an isolated queen's pawn.
    let found = call(
        &client,
        "db_search_pattern",
        &json!({"base": "twic", "preset": "iqp"}),
    )
    .await;
    assert_ne!(found.is_error, Some(true), "{:?}", text(&found));
    assert_eq!(structured(&found)["matched"], 0);
    assert_eq!(structured(&found)["total"], 2);

    // An id outside the enum of the schema never reaches the tool: the
    // router refuses the arguments themselves.
    let refused = call(
        &client,
        "db_search_pattern",
        &json!({"base": "twic", "preset": "no-such-pattern"}),
    )
    .await;
    assert_eq!(refused.is_error, Some(true));
    let said = text(&refused);
    assert!(
        said.contains("unknown variant")
            && said.contains("`iqp`")
            && said.contains("`ending-rooks`"),
        "the refusal lists the ids it takes: {said:?}"
    );
    client.cancel().await.expect("cancel");
}

#[tokio::test]
async fn a_profile_reads_the_player_of_a_base_the_server_found() {
    let scratch = tempfile::tempdir().expect("tempdir");
    home_with_bases(scratch.path());
    let client = common::connect(&config_for(scratch.path()), true).await;

    // Alpha plays both games: White in the first, Black in the second.
    let profile = call(
        &client,
        "player_profile",
        &json!({"base": "twic", "name": "Alpha"}),
    )
    .await;
    assert_ne!(profile.is_error, Some(true), "{:?}", text(&profile));
    let found = structured(&profile);
    assert_eq!(found["name"], "Alpha, A");
    assert_eq!(found["games"], 2, "{found}");
    assert_eq!(found["as_white"]["games"], 1);
    assert_eq!(found["as_black"]["games"], 1);
    client.cancel().await.expect("cancel");
}

#[tokio::test]
async fn the_opening_tree_of_a_base_counts_the_first_moves() {
    let scratch = tempfile::tempdir().expect("tempdir");
    home_with_bases(scratch.path());
    let client = common::connect(&config_for(scratch.path()), true).await;

    let tree = call(&client, "opening_explore", &json!({"base": "twic"})).await;
    assert_ne!(tree.is_error, Some(true), "{:?}", text(&tree));
    let found = structured(&tree);
    assert_eq!(found["total"]["games"], 2, "{found}");
    let moves = found["moves"].as_array().expect("moves");
    let played: Vec<&str> = moves
        .iter()
        .map(|row| row["san"].as_str().expect("san"))
        .collect();
    assert_eq!(played, vec!["e4", "d4"], "{found}");
    assert!(text(&tree).contains("2 games"), "{:?}", text(&tree));
    client.cancel().await.expect("cancel");
}

#[tokio::test]
async fn the_novelty_of_a_game_of_the_base_comes_with_the_last_known_game() {
    let scratch = tempfile::tempdir().expect("tempdir");
    home_with_bases(scratch.path());
    let client = common::connect(&config_for(scratch.path()), true).await;

    // 1.e4 c5 2.Nf3 Nc6 against `twic`, whose game 1 is 1.e4 c5 2.Nf3 d6.
    let found = call(
        &client,
        "opening_novelty",
        &json!({"base": "twic", "pgn": "1. e4 c5 2. Nf3 Nc6 *"}),
    )
    .await;
    assert_ne!(found.is_error, Some(true), "{:?}", text(&found));
    let answer = structured(&found);
    assert_eq!(answer["novelty"]["ply"], 4, "{answer}");
    assert_eq!(answer["novelty"]["san"], "Nc6", "{answer}");
    assert_eq!(answer["known_positions"], 3, "{answer}");
    assert_eq!(answer["last_known_game"]["number"], 1, "{answer}");
    assert_eq!(answer["last_known_game"]["white"], "Alpha, A", "{answer}");
    assert!(
        text(&found).contains("Novelty at move 2...Nc6"),
        "{:?}",
        text(&found)
    );

    // The game of the base itself is left out of its own scan.
    let own = call(
        &client,
        "opening_novelty",
        &json!({"base": "twic", "number": 1}),
    )
    .await;
    assert_ne!(own.is_error, Some(true), "{:?}", text(&own));
    let answer = structured(&own);
    assert_eq!(answer["novelty"]["ply"], 1, "{answer}");
    assert_eq!(answer["novelty"]["san"], "e4", "{answer}");
    assert_eq!(answer["known_positions"], 0, "{answer}");
    assert!(answer.get("last_known_game").is_none(), "{answer}");
    client.cancel().await.expect("cancel");
}

#[tokio::test]
async fn a_novelty_call_with_no_game_is_a_tool_error() {
    let scratch = tempfile::tempdir().expect("tempdir");
    home_with_bases(scratch.path());
    let client = common::connect(&config_for(scratch.path()), true).await;
    let refused = call(&client, "opening_novelty", &json!({"base": "twic"})).await;
    assert_eq!(refused.is_error, Some(true), "{:?}", text(&refused));
    assert!(
        text(&refused).contains("No game was given"),
        "{:?}",
        text(&refused)
    );
    client.cancel().await.expect("cancel");
}
