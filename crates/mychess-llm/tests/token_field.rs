//! D4980: the output-limit field of the OpenAI-compatible adapter.

mod common;

use common::{anthropic_client, fake, openai_client, request, user};
use mychess_llm::testing::Reply;
use mychess_llm::{OpenAiTokenField, ProviderOptions};

const CHAT: &str = "/v1/chat/completions";
const MESSAGES: &str = "/v1/messages";

#[tokio::test]
async fn default_field_is_max_tokens() {
    assert_eq!(
        ProviderOptions::default().openai_token_field,
        OpenAiTokenField::MaxTokens
    );
    let fake = fake().await;
    fake.enqueue("POST", CHAT, Reply::openai_text("ok"));
    let client = openai_client(&fake, None);
    let turns = [user("x")];
    client.chat(&request(&turns, &[])).await.unwrap();
    let body = fake.requests_for("POST", CHAT)[0].json();
    assert!(body.get("max_tokens").is_some());
    assert!(body.get("max_completion_tokens").is_none());
}

#[tokio::test]
async fn max_completion_tokens_replaces_max_tokens() {
    let fake = fake().await;
    fake.enqueue("POST", CHAT, Reply::openai_text("ok"));
    let client = openai_client(&fake, None);
    let turns = [user("x")];
    let mut req = request(&turns, &[]);
    req.options.openai_token_field = OpenAiTokenField::MaxCompletionTokens;
    client.chat(&req).await.unwrap();
    let body = fake.requests_for("POST", CHAT)[0].json();
    assert_eq!(body["max_completion_tokens"], req.max_tokens);
    assert!(body.get("max_tokens").is_none());
}

#[tokio::test]
async fn anthropic_never_gets_max_completion_tokens() {
    let fake = fake().await;
    fake.enqueue("POST", MESSAGES, Reply::anthropic_text("ok"));
    let client = anthropic_client(&fake, "claude-opus-5-5");
    let turns = [user("x")];
    let mut req = request(&turns, &[]);
    req.options.openai_token_field = OpenAiTokenField::MaxCompletionTokens;
    client.chat(&req).await.unwrap();
    let body = fake.requests_for("POST", MESSAGES)[0].json();
    assert!(body.get("max_completion_tokens").is_none());
    assert!(body.get("max_tokens").is_some());
}
