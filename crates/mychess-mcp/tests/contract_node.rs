//! The study `node` of a `PositionRef` through an in-process client (spec
//! M10-1 section 6.1, D4712, D4752).
//!
//! The server is the one production builds, so this covers the wiring of the
//! studies folder into `Config::tool_context` for the tools that take a
//! position, not only for the study tools. No engine and no network: the
//! engine side of `insert` is covered by `mychess-app`'s
//! `m10_1c_engine_insert`, against the scripted engine.
#![allow(clippy::expect_used, clippy::unwrap_used)]

mod common;

use std::path::Path;

use clap::Parser;
use mychess_app::start::LayoutInputs;
use mychess_mcp::{Cli, Config};
use serde_json::{Value, json};

use common::{Client, call, connect, structured, text};

fn config_for(scratch: &Path, read_only: bool) -> Config {
    let home = scratch.join("home");
    let mut argv = vec![
        "mychess-mcp".to_owned(),
        "--home".to_owned(),
        home.to_string_lossy().into_owned(),
    ];
    if read_only {
        argv.push("--read-only".to_owned());
    }
    let cli = Cli::try_parse_from(argv).expect("parse");
    Config::resolve(&cli.options(), LayoutInputs::default())
}

/// The error code of a call that failed, or a panic.
fn error_code(result: &rmcp::model::CallToolResult) -> String {
    assert_eq!(result.is_error, Some(true), "the call did not fail");
    structured(result)
        .get("code")
        .and_then(Value::as_str)
        .unwrap_or_else(|| panic!("no code: {}", text(result)))
        .to_owned()
}

/// A study with one chapter whose main line is 1.e4 e5 2.Nf3; gives the
/// `study_id` the server made from the name.
async fn study_with_a_line(client: &Client) -> String {
    let created = call(client, "study_create", &json!({"name": "Open games"})).await;
    assert_ne!(created.is_error, Some(true), "{}", text(&created));
    let study_id = structured(&created)["study_id"]
        .as_str()
        .expect("study_id")
        .to_owned();
    let chapter = call(
        client,
        "chapter_create",
        &json!({"study_id": study_id, "name": "Main"}),
    )
    .await;
    assert_ne!(chapter.is_error, Some(true), "{}", text(&chapter));
    let moves = call(
        client,
        "chapter_add_moves",
        &json!({
            "study_id": study_id, "chapter": 1, "after": [],
            "moves": ["e4", "e5", "Nf3"],
        }),
    )
    .await;
    assert_ne!(moves.is_error, Some(true), "{}", text(&moves));
    study_id
}

#[tokio::test]
async fn a_node_names_a_position_through_the_protocol() {
    let scratch = tempfile::tempdir().expect("tempdir");
    let client = connect(&config_for(scratch.path(), false), true).await;
    let study_id = study_with_a_line(&client).await;

    let by_node = call(
        &client,
        "position_describe",
        &json!({"node": {"study_id": study_id, "chapter": 1, "path": ["e4", "e5"]}}),
    )
    .await;
    assert_ne!(by_node.is_error, Some(true), "{}", text(&by_node));
    let by_moves = call(
        &client,
        "position_describe",
        &json!({"moves": ["e4", "e5"]}),
    )
    .await;
    assert_eq!(structured(&by_node), structured(&by_moves));
    assert_eq!(
        structured(&by_node)["fen"],
        "rnbqkbnr/pppp1ppp/8/4p3/4P3/8/PPPP1PPP/RNBQKBNR w KQkq - 0 2"
    );

    client.cancel().await.expect("cancel");
}

#[tokio::test]
async fn a_node_and_a_fen_together_are_refused_through_the_protocol() {
    let scratch = tempfile::tempdir().expect("tempdir");
    let client = connect(&config_for(scratch.path(), false), true).await;
    let study_id = study_with_a_line(&client).await;

    let result = call(
        &client,
        "position_describe",
        &json!({
            "fen": "8/8/8/8/8/8/8/K6k w - - 0 1",
            "node": {"study_id": study_id, "chapter": 1, "path": []},
        }),
    )
    .await;
    assert_eq!(error_code(&result), "invalid_arguments");

    client.cancel().await.expect("cancel");
}

#[tokio::test]
async fn a_path_that_names_no_node_is_reported_through_the_protocol() {
    let scratch = tempfile::tempdir().expect("tempdir");
    let client = connect(&config_for(scratch.path(), false), true).await;
    let study_id = study_with_a_line(&client).await;

    let result = call(
        &client,
        "position_describe",
        &json!({"node": {"study_id": study_id, "chapter": 1, "path": ["d4"]}}),
    )
    .await;
    assert_eq!(error_code(&result), "path_not_found");

    client.cancel().await.expect("cancel");
}

#[tokio::test]
async fn insert_is_refused_on_a_read_only_server_through_the_protocol() {
    let scratch = tempfile::tempdir().expect("tempdir");
    // A read-only server still lists engine_analyze (table 6.2), so the
    // refusal has to come from the call and not from the catalogue.
    let client = connect(&config_for(scratch.path(), true), true).await;

    let listed = client.list_all_tools().await.expect("tools/list");
    assert!(
        listed.iter().any(|tool| tool.name == "engine_analyze"),
        "engine_analyze is not listed on a read-only server"
    );

    let result = call(
        &client,
        "engine_analyze",
        &json!({
            "node": {"study_id": "open", "chapter": 1, "path": []},
            "insert": {},
        }),
    )
    .await;
    assert_eq!(error_code(&result), "read_only");

    client.cancel().await.expect("cancel");
}

#[tokio::test]
async fn insert_without_a_node_is_refused_through_the_protocol() {
    let scratch = tempfile::tempdir().expect("tempdir");
    let client = connect(&config_for(scratch.path(), false), true).await;

    let result = call(
        &client,
        "engine_analyze",
        &json!({"fen": "8/8/8/8/8/8/8/K6k w - - 0 1", "insert": {}}),
    )
    .await;
    assert_eq!(error_code(&result), "invalid_arguments");

    client.cancel().await.expect("cancel");
}
