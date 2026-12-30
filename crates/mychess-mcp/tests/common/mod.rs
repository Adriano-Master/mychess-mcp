//! Shared helpers of the contract tests: an in-process `rmcp` client wired to
//! the server by a `tokio::io::duplex` pipe.

#![allow(dead_code)]

use mychess_mcp::{Config, MyChessServer};
use rmcp::model::{
    CallToolRequestParams, CallToolResult, ClientCapabilities, ClientConfig, Implementation,
    ProtocolVersion,
};
use rmcp::service::RunningService;
use rmcp::{ClientHandler, ClientLifecycleMode, ClientServiceExt, RoleClient, ServiceExt};
use serde_json::{Map, Value};

#[derive(Clone, Default)]
pub(crate) struct TestClient;

impl ClientHandler for TestClient {
    fn get_info(&self) -> ClientConfig {
        ClientConfig::new(
            ClientCapabilities::default(),
            Implementation::new("contract-test", "0.0.0"),
        )
    }
}

pub(crate) type Client = RunningService<RoleClient, TestClient>;

/// Connects a client; `discover` picks the 2026-07-28 lifecycle, otherwise the
/// legacy `initialize`.
pub(crate) async fn connect(config: &Config, discover: bool) -> Client {
    let (server_end, client_end) = tokio::io::duplex(1 << 20);
    let server = MyChessServer::new(config);
    tokio::spawn(async move {
        if let Ok(running) = server.serve(server_end).await {
            drop(running.waiting().await);
        }
    });
    if discover {
        TestClient
            .serve_with_lifecycle(
                client_end,
                ClientLifecycleMode::Discover {
                    preferred_versions: vec![ProtocolVersion::V_2026_07_28],
                },
            )
            .await
            .expect("client connects with server/discover")
    } else {
        TestClient
            .serve(client_end)
            .await
            .expect("client connects with initialize")
    }
}

pub(crate) async fn connect_default() -> Client {
    connect(&Config::default(), true).await
}

/// Connects a client to a server that has a window, as the live mode does
/// (spec M10-2). The hub answers nothing on its own: what the live snapshots
/// need is the shape of the server, not a running window.
#[allow(dead_code, reason = "only the live contract test uses it")]
pub(crate) async fn connect_live(hub: std::sync::Arc<mychess_app::live::LiveHub>) -> Client {
    let (server_end, client_end) = tokio::io::duplex(1 << 20);
    let server = MyChessServer::with_window(&Config::default(), hub);
    tokio::spawn(async move {
        if let Ok(running) = server.serve(server_end).await {
            drop(running.waiting().await);
        }
    });
    TestClient
        .serve_with_lifecycle(
            client_end,
            ClientLifecycleMode::Discover {
                preferred_versions: vec![ProtocolVersion::V_2026_07_28],
            },
        )
        .await
        .expect("client connects with server/discover")
}

pub(crate) fn args(value: &Value) -> Map<String, Value> {
    value.as_object().cloned().expect("object")
}

pub(crate) async fn call(client: &Client, tool: &'static str, arguments: &Value) -> CallToolResult {
    client
        .call_tool(CallToolRequestParams::new(tool).with_arguments(args(arguments)))
        .await
        .expect("the call returns a result")
}

pub(crate) fn text(result: &CallToolResult) -> String {
    result
        .content
        .iter()
        .filter_map(|c| c.as_text().map(|t| t.text.clone()))
        .collect::<Vec<_>>()
        .join("\n")
}

pub(crate) fn structured(result: &CallToolResult) -> &Value {
    result
        .structured_content
        .as_ref()
        .expect("structuredContent")
}
