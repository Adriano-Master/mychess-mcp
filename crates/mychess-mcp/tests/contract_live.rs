//! What a host with a window publishes (spec M10-2 sections 7 to 9,
//! D5119-D5121): 33 tools, 6 prompts, the state of the window as a resource
//! and an instructions text of its own.
//!
//! The snapshots here are the contract of the live mode. The ones of the
//! stdio host live in `contract_protocol.rs` and `contract_prompts.rs`, and
//! D5121 promises they do not move: the test at the end of this file is what
//! holds the two texts together.
#![allow(clippy::expect_used, clippy::unwrap_used)]

mod common;

use std::sync::Arc;

use mychess_app::live::LiveHub;
use mychess_app::llm_tools::{CATALOG, Group};
use mychess_mcp::text::{INSTRUCTIONS, LIVE_INSTRUCTIONS};
use serde_json::{Value, json};

use common::connect_live;

fn hub() -> Arc<LiveHub> {
    Arc::new(LiveHub::new())
}

#[tokio::test]
async fn snapshot_of_live_tools_list() {
    let client = connect_live(hub()).await;
    let tools = client.list_all_tools().await.expect("tools/list");
    client.cancel().await.expect("cancel");
    let listed: Vec<Value> = tools
        .iter()
        .map(|tool| {
            json!({
                "name": tool.name,
                "title": tool.title,
                "annotations": tool.annotations,
            })
        })
        .collect();
    assert_eq!(listed.len(), CATALOG.len(), "every tool of the catalog");
    insta::assert_snapshot!(
        "live_tools_list",
        serde_json::to_string_pretty(&listed).expect("json")
    );
}

#[tokio::test]
async fn the_window_group_is_the_only_difference_from_the_stdio_catalogue() {
    let client = connect_live(hub()).await;
    let tools = client.list_all_tools().await.expect("tools/list");
    client.cancel().await.expect("cancel");
    let names: Vec<&str> = tools.iter().map(|tool| tool.name.as_ref()).collect();
    let window: Vec<&str> = CATALOG
        .iter()
        .filter(|tool| tool.group == Group::Window)
        .map(|tool| tool.name)
        .collect();
    assert_eq!(window.len(), 5);
    for name in &window {
        assert!(names.contains(name), "{name} is not routed");
    }
    assert_eq!(names.len(), CATALOG.len());
}

#[tokio::test]
async fn snapshot_of_live_prompts_list() {
    let client = connect_live(hub()).await;
    let prompts = client.list_all_prompts().await.expect("prompts/list");
    client.cancel().await.expect("cancel");
    assert_eq!(prompts.len(), 6, "the five of the stdio host plus one");
    insta::assert_snapshot!(
        "live_prompts_list",
        serde_json::to_string_pretty(&prompts).expect("json")
    );
}

#[tokio::test]
async fn snapshot_of_live_resources_list() {
    let client = connect_live(hub()).await;
    let resources = client.list_all_resources().await.expect("resources/list");
    client.cancel().await.expect("cancel");
    insta::assert_snapshot!(
        "live_resources_list",
        serde_json::to_string_pretty(&resources).expect("json")
    );
}

#[test]
fn snapshot_of_the_live_server_instructions() {
    insta::assert_snapshot!("live_instructions", LIVE_INSTRUCTIONS);
}

/// D5121: the stdio text is the first thing the live text says, byte for
/// byte, so a change to the live mode can never move the stdio snapshot.
#[test]
fn the_live_instructions_start_with_the_stdio_text() {
    assert!(
        LIVE_INSTRUCTIONS.starts_with(INSTRUCTIONS),
        "the live text no longer begins with the stdio one"
    );
    let extra = &LIVE_INSTRUCTIONS[INSTRUCTIONS.len()..];
    assert!(extra.contains("window_state"), "{extra}");
    assert!(extra.contains("online_lock"), "{extra}");
    // The addition is a short section, not a second manual.
    assert!(extra.len() <= 1024, "{} bytes", extra.len());
}
