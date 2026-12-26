#![allow(clippy::assert_is_empty)]
//! MCP cancellation of `engine_analyze` (spec M10-1 D4726, M10-3 D5017): a
//! `notifications/cancelled` drops the search, which stops the engine, and the
//! server keeps answering with the same engine.

mod common;

use std::sync::Arc;
use std::time::Duration;

use common::{structured, text};
use mychess_app::llm_tools::{AllowedEngine, EngineLimits, EnginePool, ToolContext};
use mychess_engine::EngineConfig;
use mychess_engine::testing::ScriptedEngine;
use mychess_mcp::{Config, MyChessServer};
use rmcp::ServiceExt;
use rmcp::model::{CallToolRequest, CallToolRequestParams, ClientRequest};
use rmcp::service::PeerRequestOptions;
use serde_json::json;

fn context(scripted: &ScriptedEngine) -> ToolContext {
    let scripted = scripted.clone();
    let pool = EnginePool::with_launcher(Arc::new(move |config: EngineConfig| {
        let engine = scripted.clone();
        Box::pin(async move { engine.start(config).await })
    }));
    let engine = AllowedEngine::new("Fake", EngineConfig::new("fake").with_name("Fake"))
        .with_available(true);
    ToolContext::new(vec![engine], None, EngineLimits::new(30, 1, 32), pool)
}

#[tokio::test]
async fn a_cancelled_request_stops_the_engine_and_the_next_search_works() {
    let scripted = ScriptedEngine::builder().name("FakeFish").build();
    let (server_end, client_end) = tokio::io::duplex(1 << 20);
    let server = MyChessServer::with_tool_context(&Config::default(), context(&scripted));
    tokio::spawn(async move {
        if let Ok(running) = server.serve(server_end).await {
            drop(running.waiting().await);
        }
    });
    let client = common::TestClient
        .serve(client_end)
        .await
        .expect("connects");

    let params = CallToolRequestParams::new("engine_analyze")
        .with_arguments(common::args(&json!({"seconds": 25})));
    let request: ClientRequest = CallToolRequest::new(params).into();
    let handle = client
        .peer()
        .send_cancellable_request(request, PeerRequestOptions::no_options())
        .await
        .expect("sent");
    // Wait for the engine to be searching.
    for _ in 0..300 {
        if scripted.received().iter().any(|l| l.starts_with("go")) {
            break;
        }
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    assert!(scripted.received().iter().any(|l| l.starts_with("go")));
    handle
        .cancel(Some("test".to_owned()))
        .await
        .expect("cancel sent");
    for _ in 0..300 {
        if scripted.received().iter().any(|l| l == "stop") {
            break;
        }
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    assert!(
        scripted.received().iter().any(|l| l == "stop"),
        "{:?}",
        scripted.received()
    );

    // The same engine answers the next call.
    let next = client
        .call_tool(
            CallToolRequestParams::new("engine_analyze")
                .with_arguments(common::args(&json!({"depth": 2, "multipv": 1}))),
        )
        .await
        .expect("result");
    assert_ne!(next.is_error, Some(true), "{}", text(&next));
    let value = structured(&next);
    assert_eq!(value["partial"], false);
    assert_eq!(value["engine"]["name"], "FakeFish");
    let list = client
        .call_tool(CallToolRequestParams::new("engine_list"))
        .await
        .expect("list");
    assert_eq!(structured(&list)["engines"][0]["running"], true);
    client.cancel().await.expect("cancel");
}
