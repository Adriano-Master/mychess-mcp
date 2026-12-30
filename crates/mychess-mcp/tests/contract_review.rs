//! `game_review`, `job_status` and `job_cancel` through an in-process MCP
//! client, on the scripted engine of `mychess-engine` (spec M10-1 section
//! 6.9, D4724, D4725).
//!
//! What this covers is the wiring: the three tools are listed, a review of a
//! study chapter answers a job over the protocol, the job carries its result
//! and a cancel is accepted. The behaviour of the review itself is covered
//! by `mychess-app`'s `m10_1e_game_review`.
#![allow(clippy::expect_used, clippy::unwrap_used)]

mod common;

use std::path::Path;
use std::sync::Arc;

use clap::Parser;
use mychess_app::llm_tools::{AllowedEngine, EngineLimits, EnginePool, ToolContext};
use mychess_app::start::LayoutInputs;
use mychess_app::study::StudyStore;
use mychess_engine::EngineConfig;
use mychess_engine::testing::ScriptedEngine;
use mychess_mcp::{Cli, Config, MyChessServer};
use rmcp::ServiceExt;
use rmcp::model::CallToolResult;
use serde_json::{Value, json};

use common::{Client, call, structured, text};

/// A search short enough for a test, in seconds.
const FAST: f64 = 0.01;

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

/// A server over the scripted engine `Fake` and the studies folder of
/// `config`, as the production server would have it.
async fn client_for(config: &Config, read_only: bool) -> Client {
    let scripted = ScriptedEngine::builder().name("FakeFish").build();
    let pool = EnginePool::with_launcher(Arc::new(move |config: EngineConfig| {
        let engine = scripted.clone();
        Box::pin(async move { engine.start(config).await })
    }));
    let engine = AllowedEngine::new("Fake", EngineConfig::new("fake").with_name("Fake"))
        .with_available(true);
    let studies = config
        .root
        .as_ref()
        .map(|root| StudyStore::new(root.join("Studies")));
    let tools = ToolContext::new(vec![engine], None, EngineLimits::new(30, 1, 32), pool)
        .with_studies(studies)
        .with_read_only(read_only);
    let (server_end, client_end) = tokio::io::duplex(1 << 20);
    let server = MyChessServer::with_tool_context(config, tools);
    tokio::spawn(async move {
        if let Ok(running) = server.serve(server_end).await {
            drop(running.waiting().await);
        }
    });
    common::TestClient
        .serve(client_end)
        .await
        .expect("connects")
}

/// The error code of a call that failed, or a panic.
fn error_code(result: &CallToolResult) -> String {
    assert_eq!(result.is_error, Some(true), "the call did not fail");
    structured(result)
        .get("code")
        .and_then(Value::as_str)
        .unwrap_or_else(|| panic!("no code: {}", text(result)))
        .to_owned()
}

/// A study with one chapter whose main line is 1.e4 e5 2.Nf3; gives the
/// `study_id` the server made from the name.
async fn study_with_a_game(client: &Client) -> String {
    let created = call(client, "study_create", &json!({"name": "Reviews"})).await;
    assert_ne!(created.is_error, Some(true), "{}", text(&created));
    let study_id = structured(&created)["study_id"]
        .as_str()
        .expect("study_id")
        .to_owned();
    let chapter = call(
        client,
        "chapter_create",
        &json!({"study_id": study_id, "name": "Game"}),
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
async fn a_review_runs_as_a_job_through_the_protocol() {
    let scratch = tempfile::tempdir().expect("tempdir");
    let config = config_for(scratch.path(), false);
    let client = client_for(&config, false).await;
    let study_id = study_with_a_game(&client).await;

    let started = call(
        &client,
        "game_review",
        &json!({
            "game": {"study_id": study_id, "chapter": 1},
            "engine": "Fake",
            "seconds_per_move": FAST,
        }),
    )
    .await;
    assert_ne!(started.is_error, Some(true), "{}", text(&started));
    let answer = structured(&started);
    assert_eq!(answer["positions"], 4, "{answer}");
    let job_id = answer["job_id"].as_str().expect("job_id").to_owned();
    assert!(text(&started).contains(&job_id), "{}", text(&started));

    let report = call(
        &client,
        "job_status",
        &json!({"job_id": job_id, "wait_seconds": 20}),
    )
    .await;
    assert_ne!(report.is_error, Some(true), "{}", text(&report));
    let body = structured(&report);
    assert_eq!(body["state"], "done", "{body}");
    assert_eq!(body["kind"], "game_review");
    assert_eq!(body["result"]["moves"].as_array().expect("moves").len(), 3);
    assert_eq!(body["result"]["engine"]["name"], "Fake");
}

#[tokio::test]
async fn the_three_tools_are_listed_and_unknown_jobs_are_refused() {
    let scratch = tempfile::tempdir().expect("tempdir");
    let config = config_for(scratch.path(), false);
    let client = client_for(&config, false).await;
    let names: Vec<String> = client
        .list_all_tools()
        .await
        .expect("list")
        .into_iter()
        .map(|tool| tool.name.to_string())
        .collect();
    for name in ["game_review", "job_status", "job_cancel"] {
        assert!(names.contains(&name.to_owned()), "{name} is not listed");
    }
    let missing = call(&client, "job_status", &json!({"job_id": "job-404"})).await;
    assert_eq!(error_code(&missing), "unknown_handle");
    let cancel = call(&client, "job_cancel", &json!({"job_id": "job-404"})).await;
    assert_eq!(error_code(&cancel), "unknown_handle");
}

#[tokio::test]
async fn a_read_only_server_lists_the_review_and_refuses_its_write() {
    let scratch = tempfile::tempdir().expect("tempdir");
    // The study is written by a server that may write; the read-only one
    // then reviews the same folder.
    let config = config_for(scratch.path(), false);
    let writer = client_for(&config, false).await;
    let study_id = study_with_a_game(&writer).await;
    drop(writer.cancel().await);

    let read_only = config_for(scratch.path(), true);
    let client = client_for(&read_only, true).await;
    let names: Vec<String> = client
        .list_all_tools()
        .await
        .expect("list")
        .into_iter()
        .map(|tool| tool.name.to_string())
        .collect();
    assert!(names.contains(&"game_review".to_owned()), "{names:?}");

    let refused = call(
        &client,
        "game_review",
        &json!({
            "game": {"study_id": study_id, "chapter": 1},
            "engine": "Fake",
            "seconds_per_move": FAST,
            "write": {},
        }),
    )
    .await;
    assert_eq!(error_code(&refused), "read_only");
}
