//! Helpers shared by the integration tests (included with `mod common;`).
#![allow(dead_code, unreachable_pub, missing_docs, clippy::mod_module_files)]

use mychess_llm::testing::FakeLlm;
use mychess_llm::{
    ApiKey, ChatRequest, Client, ClientOptions, Endpoint, ProviderKind, ToolDef, Turn,
};
use serde_json::json;

pub const KEY: &str = "sk-test-secret-key";

pub async fn fake() -> FakeLlm {
    FakeLlm::start().await.expect("fake server")
}

pub fn anthropic_client(fake: &FakeLlm, model: &str) -> Client {
    Client::new(
        Endpoint::new(
            ProviderKind::Anthropic,
            fake.base_url(),
            model,
            Some(ApiKey::new(KEY)),
        ),
        ClientOptions::default(),
    )
    .expect("client")
}

pub fn openai_client(fake: &FakeLlm, key: Option<&str>) -> Client {
    Client::new(
        Endpoint::new(
            ProviderKind::OpenAiCompatible,
            fake.base_url_v1(),
            "local-model",
            key.map(ApiKey::new),
        ),
        ClientOptions::default(),
    )
    .expect("client")
}

pub fn user(text: &str) -> Turn {
    Turn::User {
        text: text.to_owned(),
    }
}

pub fn tool_defs() -> Vec<ToolDef> {
    vec![ToolDef {
        name: "position_describe".to_owned(),
        description: "Describes a position.".to_owned(),
        input_schema: json!({"type":"object","properties":{"fen":{"type":"string"}},"required":["fen"]}),
    }]
}

pub fn request<'a>(turns: &'a [Turn], tools: &'a [ToolDef]) -> ChatRequest<'a> {
    ChatRequest::new("You are a chess assistant.", turns, tools)
}
