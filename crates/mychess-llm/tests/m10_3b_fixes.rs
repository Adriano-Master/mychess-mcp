//! Review fixes of M10-3b: retry-after cap, error bodies, empty `tool_calls`.

#![allow(
    clippy::unwrap_used,
    clippy::needless_pass_by_value,
    clippy::assert_is_empty
)]

mod common;

use std::time::Duration;

use common::{KEY, fake, openai_client, request, user};
use mychess_llm::testing::Reply;
use mychess_llm::{
    ApiKey, Client, ClientOptions, Endpoint, Error, HttpErrorKind, ProviderKind, StopReason,
};
use pretty_assertions::assert_eq;
use serde_json::json;

const MESSAGES: &str = "/v1/messages";
const CHAT: &str = "/v1/chat/completions";

fn anthropic(fake: &mychess_llm::testing::FakeLlm) -> Client {
    Client::new(
        Endpoint::new(
            ProviderKind::Anthropic,
            fake.base_url(),
            "model-x",
            Some(ApiKey::new(KEY)),
        ),
        ClientOptions::default(),
    )
    .unwrap()
}

#[tokio::test(start_paused = true)]
async fn huge_decimal_retry_after_is_clamped_and_not_retried() {
    for header in ["100000.5", "1e9"] {
        let fake = fake().await;
        fake.enqueue(
            "POST",
            MESSAGES,
            Reply::anthropic_error(429, "rate_limit_error", "slow").header("retry-after", header),
        );
        fake.enqueue("POST", MESSAGES, Reply::anthropic_text("ok"));
        let client = anthropic(&fake);
        let turns = [user("hi")];
        let err = client.chat(&request(&turns, &[])).await.unwrap_err();
        let Error::Http { kind, .. } = err else {
            panic!("expected an HTTP error for {header}")
        };
        assert_eq!(
            kind,
            HttpErrorKind::RateLimited {
                retry_after: Some(Duration::from_hours(24))
            },
            "{header}"
        );
        assert_eq!(fake.requests_for("POST", MESSAGES).len(), 1, "{header}");
    }
}

#[tokio::test(start_paused = true)]
async fn oversized_error_body_keeps_the_status_and_retries() {
    let fake = fake().await;
    fake.enqueue("POST", MESSAGES, Reply::bytes(503, vec![b'x'; 200_000]));
    fake.enqueue("POST", MESSAGES, Reply::anthropic_text("ok"));
    let client = anthropic(&fake);
    let turns = [user("hi")];
    assert_eq!(
        client.chat(&request(&turns, &[])).await.unwrap().turn.text,
        "ok"
    );
    assert_eq!(fake.requests_for("POST", MESSAGES).len(), 2);

    let fake = common::fake().await;
    fake.fallback("POST", MESSAGES, Reply::bytes(401, vec![b'x'; 200_000]));
    let client = anthropic(&fake);
    let Err(Error::Http { status, kind, .. }) = client.chat(&request(&turns, &[])).await else {
        panic!("expected an HTTP error")
    };
    assert_eq!((status, kind), (401, HttpErrorKind::Auth));
}

#[tokio::test(start_paused = true)]
async fn tool_calls_finish_reason_without_calls_is_end_turn() {
    let fake = fake().await;
    let message = json!({"role": "assistant", "content": "just text"});
    fake.enqueue(
        "POST",
        CHAT,
        Reply::openai_message(&message, "tool_calls", (1, 1)),
    );
    let client = openai_client(&fake, None);
    let turns = [user("hi")];
    let response = client.chat(&request(&turns, &[])).await.unwrap();
    assert_eq!(response.stop, StopReason::EndTurn);
    assert!(response.turn.tool_calls.is_empty());
}
