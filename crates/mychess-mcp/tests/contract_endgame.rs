//! `endgame_probe` and `opening_identify` through an in-process MCP client
//! (spec M10-1 sections 6.6 and 6.7, D4729, D4730, D4803). The tables are the
//! stub of `mychess-tablebase` and the book is a `.eco` file written in a
//! temporary folder: no Syzygy file and no network.
#![allow(clippy::expect_used, clippy::unwrap_used)]

mod common;

use std::path::Path;
use std::sync::Arc;

use clap::Parser;
use common::{args, structured, text};
use mychess_app::llm_tools::{
    EngineLimits, EnginePool, OnlineTables, TablebaseHandle, ToolContext,
};
use mychess_app::start::LayoutInputs;
use mychess_core::Position;
use mychess_mcp::{Cli, Config, MyChessServer};
use mychess_tablebase::testing::{StubProbe, report};
use mychess_tablebase::{Category, Evaluation, OnlineProbe, PositionProbe, Source};
use rmcp::ServiceExt;
use rmcp::model::CallToolRequestParams;
use serde_json::{Value, json};

/// Two kings and the white queen, white to move.
const KQK: &str = "8/8/8/8/4k3/8/8/Q3K3 w - - 0 1";

const ECO: &str = "B20 \"Sicilian Defence\" 1.e4 c5 *\n\
    B22 \"Sicilian Defence: Alapin Variation\" 1.e4 c5 2.c3 *\n";

fn position(fen: &str) -> Position {
    Position::from_fen(fen).expect("fen")
}

/// A stub that answers [`KQK`] with a win, labelled `source`.
fn stub(source: Source) -> Arc<StubProbe> {
    let tables = Arc::new(StubProbe::new(5));
    let pos = position(KQK);
    tables.answer(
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
            &[("a1a4", Category::Win, Some(8))],
        )),
    );
    tables
}

/// A server over `tools`, with the folder of `home` for everything else.
async fn client_with(config: &Config, tools: ToolContext) -> common::Client {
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

fn bare_tools() -> ToolContext {
    ToolContext::new(
        Vec::new(),
        None,
        EngineLimits::new(5, 1, 32),
        EnginePool::new(),
    )
}

/// The configuration of a server whose MyChess folder is `MyChess` under
/// `scratch`, with `--eco-file` pointing at a book written there.
fn config_with_eco(scratch: &Path) -> Config {
    let eco = scratch.join("test.eco");
    std::fs::write(&eco, ECO).expect("write eco");
    let cli = Cli::try_parse_from([
        "mychess-mcp",
        "--home",
        &scratch.to_string_lossy(),
        "--eco-file",
        &eco.to_string_lossy(),
    ])
    .expect("parse");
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
async fn both_tools_are_listed() {
    let client = common::connect_default().await;
    let names: Vec<String> = client
        .list_all_tools()
        .await
        .expect("list")
        .into_iter()
        .map(|tool| tool.name.to_string())
        .collect();
    for name in ["endgame_probe", "opening_identify"] {
        assert!(names.contains(&name.to_owned()), "{name} is missing");
    }
}

#[tokio::test]
async fn the_local_tables_answer_through_the_protocol() {
    let tables = stub(Source::Local);
    let tools = bare_tools().with_tablebase(
        Some(TablebaseHandle::ready(
            Arc::clone(&tables) as Arc<dyn PositionProbe>
        )),
        None,
    );
    let client = client_with(&Config::default(), tools).await;
    let result = call(&client, "endgame_probe", &json!({ "fen": KQK })).await;
    assert_ne!(result.is_error, Some(true), "{result:?}");
    let body = structured(&result);
    assert_eq!(body["source"], "local");
    assert_eq!(body["result"]["category"], "win");
    assert_eq!(body["moves"][0]["san"], "Qa4+");
    let summary = text(&result);
    assert!(summary.contains("win"), "{summary}");
    assert_eq!(tables.calls(), 1);
}

#[tokio::test]
async fn a_server_with_no_tables_answers_a_tool_error() {
    let client = common::connect_default().await;
    let result = call(&client, "endgame_probe", &json!({ "fen": KQK })).await;
    assert_eq!(result.is_error, Some(true));
    assert_eq!(structured(&result)["code"], "not_configured");
}

#[tokio::test]
async fn an_online_lookup_without_allow_network_is_refused() {
    let tools = bare_tools().with_tablebase(
        Some(TablebaseHandle::ready(
            stub(Source::Local) as Arc<dyn PositionProbe>
        )),
        None,
    );
    let client = client_with(&Config::default(), tools).await;
    let result = call(
        &client,
        "endgame_probe",
        &json!({ "fen": KQK, "online": true }),
    )
    .await;
    assert_eq!(result.is_error, Some(true));
    let body = structured(&result);
    assert_eq!(body["code"], "not_available");
    assert!(
        body["hint"]
            .as_str()
            .expect("hint")
            .contains("--allow-network"),
        "{body}"
    );
}

#[tokio::test]
async fn with_the_network_allowed_the_online_source_answers() {
    let tools = bare_tools().with_tablebase(
        None,
        Some(OnlineTables::new(
            stub(Source::Online) as Arc<dyn OnlineProbe>
        )),
    );
    let client = client_with(&Config::default(), tools).await;
    let result = call(
        &client,
        "endgame_probe",
        &json!({ "fen": KQK, "online": true }),
    )
    .await;
    assert_ne!(result.is_error, Some(true), "{result:?}");
    assert_eq!(structured(&result)["source"], "online");
}

#[tokio::test]
async fn the_server_reads_the_eco_file_it_was_given() {
    let scratch = tempfile::tempdir().expect("tempdir");
    let config = config_with_eco(scratch.path());
    let client = common::connect(&config, true).await;
    let result = call(
        &client,
        "opening_identify",
        &json!({ "moves": ["e4", "c5", "c3", "d5"] }),
    )
    .await;
    assert_ne!(result.is_error, Some(true), "{result:?}");
    let body = structured(&result);
    assert_eq!(body["opening"]["code"], "B22");
    assert_eq!(body["opening"]["matched_ply"], 3);
    assert!(text(&result).contains("B22"), "{}", text(&result));
}

#[tokio::test]
async fn a_server_with_no_eco_file_answers_a_tool_error() {
    let client = common::connect_default().await;
    let result = call(&client, "opening_identify", &json!({ "moves": ["e4"] })).await;
    assert_eq!(result.is_error, Some(true));
    assert_eq!(structured(&result)["code"], "not_configured");
}

#[tokio::test]
async fn an_unknown_field_is_refused_before_anything_is_read() {
    let tables = stub(Source::Local);
    let tools = bare_tools().with_tablebase(
        Some(TablebaseHandle::ready(
            Arc::clone(&tables) as Arc<dyn PositionProbe>
        )),
        None,
    );
    let client = client_with(&Config::default(), tools).await;
    let result = call(&client, "endgame_probe", &json!({ "fen": KQK, "depth": 3 })).await;
    assert_eq!(result.is_error, Some(true));
    assert!(
        text(&result).contains("unknown field `depth`"),
        "{}",
        text(&result)
    );
    assert_eq!(tables.calls(), 0);
}
