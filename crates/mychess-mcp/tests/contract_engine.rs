#![allow(clippy::assert_is_empty)]
//! `engine_list` and `engine_analyze` through an in-process MCP client, on the
//! scripted engine of `mychess-engine` (spec M10-3 D5005-D5007).

mod common;

use std::sync::Arc;

use common::{args, structured, text};
use mychess_app::llm_tools::{AllowedEngine, EngineLimits, EnginePool, ToolContext};
use mychess_engine::EngineConfig;
use mychess_engine::testing::ScriptedEngine;
use mychess_mcp::{Config, MyChessServer};
use rmcp::ServiceExt;
use rmcp::model::CallToolRequestParams;
use serde_json::{Value, json};

fn context() -> ToolContext {
    let scripted = ScriptedEngine::builder().name("FakeFish").build();
    let pool = EnginePool::with_launcher(Arc::new(move |config: EngineConfig| {
        let engine = scripted.clone();
        Box::pin(async move { engine.start(config).await })
    }));
    let engine = AllowedEngine::new("Fake", EngineConfig::new("fake").with_name("Fake"))
        .with_available(true);
    ToolContext::new(vec![engine], None, EngineLimits::new(5, 1, 32), pool)
}

async fn client() -> common::Client {
    let (server_end, client_end) = tokio::io::duplex(1 << 20);
    let server = MyChessServer::with_tool_context(&Config::default(), context());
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
async fn the_engine_tools_are_listed_and_answer() {
    let client = client().await;
    let names: Vec<String> = client
        .list_all_tools()
        .await
        .expect("list")
        .into_iter()
        .map(|t| t.name.to_string())
        .collect();
    assert!(
        names.contains(&"engine_list".to_owned()) && names.contains(&"engine_analyze".to_owned())
    );

    let listing = call(&client, "engine_list", &json!({})).await;
    assert_eq!(structured(&listing)["engines"][0]["name"], "Fake");
    assert!(text(&listing).contains("Fake (default)"));

    let result = call(
        &client,
        "engine_analyze",
        &json!({"depth": 3, "multipv": 2}),
    )
    .await;
    assert_ne!(result.is_error, Some(true), "{}", text(&result));
    let value = structured(&result);
    assert_eq!(value["engine"]["name"], "FakeFish");
    assert_eq!(value["lines"].as_array().expect("lines").len(), 2);
    assert!(text(&result).contains("WHITE") || text(&result).contains("White"));
    client.cancel().await.expect("cancel");
}

#[tokio::test]
async fn an_unknown_engine_is_a_tool_error_with_the_names() {
    let client = client().await;
    let result = call(&client, "engine_analyze", &json!({"engine": "evil"})).await;
    assert_eq!(result.is_error, Some(true));
    assert_eq!(structured(&result)["code"], "engine_unavailable");
    assert!(
        structured(&result)["hint"]
            .as_str()
            .is_some_and(|h| h.contains("Fake"))
    );
    let over = call(&client, "engine_analyze", &json!({"seconds": 99})).await;
    assert_eq!(structured(&over)["code"], "limit_exceeded");
    client.cancel().await.expect("cancel");
}

#[tokio::test]
async fn the_online_lock_blocks_the_analysis_but_not_the_list() {
    let dir = tempfile::tempdir().expect("tempdir");
    std::fs::write(
        dir.path().join(mychess_app::online::MARKER_FILE),
        "game = \"abcd1234\"\ndate = \"2026-10-30\"\n",
    )
    .expect("marker");
    let config = Config {
        config_dir: Some(dir.path().to_path_buf()),
        ..Config::default()
    };
    let (server_end, client_end) = tokio::io::duplex(1 << 20);
    let server = MyChessServer::with_tool_context(&config, context());
    tokio::spawn(async move {
        if let Ok(running) = server.serve(server_end).await {
            drop(running.waiting().await);
        }
    });
    let client = common::TestClient
        .serve(client_end)
        .await
        .expect("connects");
    let locked = call(&client, "engine_analyze", &json!({"depth": 1})).await;
    assert_eq!(structured(&locked)["code"], "online_lock");
    let list = call(&client, "engine_list", &json!({})).await;
    assert_ne!(list.is_error, Some(true));
    client.cancel().await.expect("cancel");
}
