//! The five prompts through an in-process MCP client (spec M10-1 section 7,
//! D4737, D4740).
//!
//! `prompts/list` is pinned by a snapshot: the names, titles, descriptions
//! and arguments are what the user's client shows, so a change to them is a
//! decision, not an accident.
#![allow(clippy::expect_used, clippy::unwrap_used)]

mod common;

use rmcp::model::GetPromptRequestParams;
use serde_json::json;

use common::connect_default;

/// The text of a prompt answer, with its roles.
async fn message(name: &str, arguments: serde_json::Value) -> (String, String) {
    let client = connect_default().await;
    let mut request = GetPromptRequestParams::new(name);
    if let Some(object) = arguments.as_object() {
        request = request.with_arguments(object.clone());
    }
    let answer = client
        .get_prompt(request)
        .await
        .expect("the prompt answers");
    let first = answer.messages.first().expect("one message at least");
    let role = format!("{:?}", first.role).to_lowercase();
    let text = first
        .content
        .as_text()
        .map(|t| t.text.clone())
        .expect("text content");
    (role, text)
}

#[tokio::test]
async fn snapshot_of_prompts_list() {
    let client = connect_default().await;
    let prompts = client.list_all_prompts().await.expect("prompts/list");
    insta::assert_snapshot!(
        "prompts_list",
        serde_json::to_string_pretty(&prompts).expect("json")
    );
}

#[tokio::test]
async fn the_five_prompts_of_section_seven_are_listed() {
    let client = connect_default().await;
    let names: Vec<String> = client
        .list_all_prompts()
        .await
        .expect("prompts/list")
        .into_iter()
        .map(|prompt| prompt.name.clone())
        .collect();
    // The rmcp router lists prompts in alphabetical order, as it does tools
    // (D4753); section 7 lists them by the flow they belong to.
    assert_eq!(
        names,
        [
            "annotate_game",
            "endgame_study",
            "model_games",
            "opening_study",
            "strategy_study"
        ]
    );
}

#[tokio::test]
async fn a_prompt_answers_a_user_message_with_its_arguments() {
    let (role, text) = message(
        "opening_study",
        json!({"opening": "Najdorf", "side": "black", "language": "pt-BR"}),
    )
    .await;
    assert_eq!(role, "user");
    assert!(text.contains("# Build an opening study"), "{text}");
    assert!(text.contains("- `opening`: Najdorf"), "{text}");
    assert!(text.contains("- `side`: black"), "{text}");
    assert!(text.contains("- `language`: pt-BR"), "{text}");
    // The golden rules and the closing summary travel with every prompt.
    assert!(text.contains("Never state a"), "{text}");
    assert!(text.contains("## Finish"), "{text}");
}

#[tokio::test]
async fn every_prompt_answers_with_its_own_flow() {
    for (name, arguments, needle) in [
        (
            "annotate_game",
            json!({"base": "twic", "number": "7"}),
            "game_review",
        ),
        ("endgame_study", json!({"theme": "Lucena"}), "endgame_probe"),
        (
            "strategy_study",
            json!({"theme": "iqp", "base": "twic"}),
            "db_search_pattern",
        ),
        (
            "model_games",
            json!({"query": "Tal sacrifices", "base": "twic"}),
            "db_search_header",
        ),
    ] {
        let (role, text) = message(name, arguments).await;
        assert_eq!(role, "user", "{name}");
        assert!(text.contains(needle), "{name} does not mention {needle}");
        assert!(text.contains("## Arguments"), "{name}");
    }
}

#[tokio::test]
async fn a_missing_required_argument_is_an_error_not_a_guess() {
    let client = connect_default().await;
    // `base` is required.
    let request = GetPromptRequestParams::new("strategy_study").with_arguments(
        json!({"theme": "iqp"})
            .as_object()
            .cloned()
            .expect("object"),
    );
    let answer = client.get_prompt(request).await;
    assert!(answer.is_err(), "{answer:?}");
}

#[tokio::test]
async fn an_unknown_prompt_is_an_error() {
    let client = connect_default().await;
    let request = GetPromptRequestParams::new("nope");
    assert!(client.get_prompt(request).await.is_err());
}

/// D4737, acceptance criterion of slice e: a flow may only name tools the
/// server really has. A typo would send the model after something that does
/// not exist, and a renamed tool would leave the flow behind.
#[tokio::test]
async fn the_flows_only_name_tools_the_server_has() {
    /// Identifiers of the texts that are parameters or states, not tools.
    /// Everything else whose first word names a tool domain must be a tool.
    const NOT_TOOLS: [&str; 4] = ["job_id", "study_id", "game_id", "position_ref"];
    /// The first word of every tool name of the catalog.
    const DOMAINS: [&str; 11] = [
        "position", "moves", "engine", "study", "chapter", "opening", "endgame", "db", "player",
        "game", "job",
    ];

    let client = connect_default().await;
    let tools: Vec<String> = client
        .list_all_tools()
        .await
        .expect("tools/list")
        .iter()
        .map(|tool| tool.name.to_string())
        .collect();

    for (name, arguments) in [
        (
            "opening_study",
            json!({"opening": "Najdorf", "base": "twic"}),
        ),
        ("annotate_game", json!({"base": "twic", "number": "7"})),
        ("endgame_study", json!({"theme": "Lucena"})),
        ("strategy_study", json!({"theme": "iqp", "base": "twic"})),
        (
            "model_games",
            json!({"query": "Tal sacrifices", "base": "twic"}),
        ),
    ] {
        let (_, text) = message(name, arguments).await;
        let mut cited = 0;
        for word in text.split('`').skip(1).step_by(2) {
            let Some((domain, _)) = word.split_once('_') else {
                continue;
            };
            if !DOMAINS.contains(&domain) || NOT_TOOLS.contains(&word) {
                continue;
            }
            assert!(
                tools.iter().any(|tool| tool == word),
                "{name} names `{word}`, which is not a tool of this server"
            );
            cited += 1;
        }
        assert!(cited > 0, "{name} names no tool at all");
    }
}
