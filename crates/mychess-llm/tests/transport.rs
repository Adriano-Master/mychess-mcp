//! Transport rules: key safety, retries, limits (spec 4.4 and 4.5).

#![allow(clippy::needless_pass_by_value, clippy::assert_is_empty)]

mod common;

use std::time::Duration;

use common::{KEY, anthropic_client, fake, openai_client, request, user};
use mychess_llm::testing::Reply;
use mychess_llm::{
    ApiKey, Client, ClientOptions, Endpoint, Error, HttpErrorKind, MAX_MESSAGE_CHARS, ProviderKind,
};
use pretty_assertions::assert_eq;
use serde_json::json;
use tokio::time::Instant;

const MESSAGES: &str = "/v1/messages";

fn client_with(fake: &mychess_llm::testing::FakeLlm, options: ClientOptions) -> Client {
    Client::new(
        Endpoint::new(
            ProviderKind::Anthropic,
            fake.base_url(),
            "claude-opus-5-5",
            Some(ApiKey::new(KEY)),
        ),
        options,
    )
    .expect("client")
}

async fn chat(client: &Client) -> Result<mychess_llm::ChatResponse, Error> {
    let turns = [user("x")];
    client.chat(&request(&turns, &[])).await
}

#[test]
fn key_over_plain_http_to_a_remote_host_is_refused_before_connecting() {
    for url in [
        "http://api.example.com",
        "http://192.168.1.10:11434/v1",
        "http://10.0.0.1",
    ] {
        let endpoint = Endpoint::new(
            ProviderKind::OpenAiCompatible,
            url,
            "m",
            Some(ApiKey::new(KEY)),
        );
        let error = Client::new(endpoint, ClientOptions::default()).unwrap_err();
        assert_eq!(error, Error::InsecureKeyTransport, "{url}");
    }
    // Without a key, a LAN server is fine; loopback is fine with a key.
    let lan = Endpoint::new(
        ProviderKind::OpenAiCompatible,
        "http://192.168.1.10:11434/v1",
        "m",
        None,
    );
    assert!(Client::new(lan, ClientOptions::default()).is_ok());
    for url in [
        "http://localhost:11434/v1",
        "http://127.0.0.1:1",
        "http://[::1]:8080",
    ] {
        let endpoint = Endpoint::new(
            ProviderKind::OpenAiCompatible,
            url,
            "m",
            Some(ApiKey::new(KEY)),
        );
        assert!(
            Client::new(endpoint, ClientOptions::default()).is_ok(),
            "{url}"
        );
    }
    let https = Endpoint::new(
        ProviderKind::Anthropic,
        "https://api.anthropic.com",
        "m",
        Some(ApiKey::new(KEY)),
    );
    assert!(Client::new(https, ClientOptions::default()).is_ok());
}

#[test]
fn bad_endpoints_and_keys_are_invalid_endpoint_errors() {
    let bad_url = Endpoint::new(ProviderKind::Anthropic, "not a url", "m", None);
    assert!(matches!(
        Client::new(bad_url, ClientOptions::default()),
        Err(Error::InvalidEndpoint { .. })
    ));
    let bad_key = Endpoint::new(
        ProviderKind::Anthropic,
        "https://x.io",
        "m",
        Some(ApiKey::new("line\nbreak-SECRET")),
    );
    let error = Client::new(bad_key, ClientOptions::default()).unwrap_err();
    assert!(matches!(error, Error::InvalidEndpoint { .. }));
    assert!(!format!("{error} {error:?}").contains("SECRET"));
}

#[tokio::test]
async fn debug_of_client_and_errors_never_show_the_key() {
    let fake = fake().await;
    fake.enqueue(
        "POST",
        MESSAGES,
        Reply::anthropic_error(401, "authentication_error", "bad key"),
    );
    let client = anthropic_client(&fake, "claude-opus-5-5");
    let error = chat(&client).await.unwrap_err();
    let shown = format!("{client:?} {error:?} {error}");
    assert!(!shown.contains(KEY), "{shown}");
}

#[tokio::test]
async fn provider_message_is_redacted_and_clipped() {
    let fake = fake().await;
    let long = "x".repeat(2000);
    fake.enqueue(
        "POST",
        MESSAGES,
        Reply::anthropic_error(
            400,
            "invalid_request_error",
            &format!("key {KEY} rejected {long}"),
        ),
    );
    let client = anthropic_client(&fake, "claude-opus-5-5");
    let Err(Error::Http { message, .. }) = chat(&client).await else {
        panic!("expected an HTTP error")
    };
    assert!(!message.contains(KEY));
    assert!(message.starts_with("key *** rejected"));
    assert_eq!(message.chars().count(), MAX_MESSAGE_CHARS);
}

#[tokio::test]
async fn non_json_error_body_gives_an_empty_message() {
    let fake = fake().await;
    fake.enqueue(
        "POST",
        MESSAGES,
        Reply::text(502, "<html>secret page</html>"),
    );
    fake.enqueue("POST", MESSAGES, Reply::text(502, "<html>"));
    fake.enqueue("POST", MESSAGES, Reply::text(502, "<html>"));
    let client = anthropic_client(&fake, "claude-opus-5-5");
    let options = ClientOptions {
        retry_base_delay: Duration::from_millis(1),
        ..ClientOptions::default()
    };
    let client2 = client_with(&fake, options);
    drop(client);
    assert_eq!(
        chat(&client2).await.unwrap_err(),
        Error::Http {
            status: 502,
            kind: HttpErrorKind::Server,
            message: String::new()
        }
    );
}

#[tokio::test]
async fn invalid_json_body_is_an_invalid_response() {
    let fake = fake().await;
    fake.enqueue("POST", MESSAGES, Reply::text(200, "{not json"));
    let client = anthropic_client(&fake, "claude-opus-5-5");
    let error = chat(&client).await.unwrap_err();
    assert!(matches!(error, Error::InvalidResponse { .. }), "{error:?}");
    assert!(!error.to_string().contains("not json"));
}

#[tokio::test]
async fn oversized_body_is_refused() {
    let fake = fake().await;
    fake.enqueue("POST", MESSAGES, Reply::bytes(200, vec![b' '; 4096]));
    let options = ClientOptions {
        max_body: 1024,
        ..ClientOptions::default()
    };
    let client = client_with(&fake, options);
    assert_eq!(
        chat(&client).await.unwrap_err(),
        Error::ResponseTooLarge { limit: 1024 }
    );
}

#[tokio::test]
async fn default_limit_is_8_mib() {
    let fake = fake().await;
    fake.enqueue(
        "POST",
        MESSAGES,
        Reply::bytes(200, vec![b' '; 8 * 1024 * 1024 + 1]),
    );
    let client = anthropic_client(&fake, "claude-opus-5-5");
    assert_eq!(
        chat(&client).await.unwrap_err(),
        Error::ResponseTooLarge {
            limit: 8 * 1024 * 1024
        }
    );
}

#[tokio::test]
async fn redirects_are_not_followed() {
    let fake = fake().await;
    fake.enqueue(
        "POST",
        MESSAGES,
        Reply::text(302, "").header("Location", "http://127.0.0.1:1/steal"),
    );
    let client = anthropic_client(&fake, "claude-opus-5-5");
    let error = chat(&client).await.unwrap_err();
    assert!(
        matches!(
            error,
            Error::Http {
                status: 302,
                kind: HttpErrorKind::Other,
                ..
            }
        ),
        "{error:?}"
    );
    assert_eq!(fake.requests().len(), 1);
}

#[tokio::test]
async fn slow_answer_times_out() {
    let fake = fake().await;
    fake.enqueue(
        "POST",
        MESSAGES,
        Reply::anthropic_text("late").delay(Duration::from_secs(5)),
    );
    let options = ClientOptions {
        total_timeout: Duration::from_millis(200),
        ..ClientOptions::default()
    };
    let client = client_with(&fake, options);
    assert_eq!(chat(&client).await.unwrap_err(), Error::Timeout);
}

#[tokio::test]
async fn dropping_the_future_cancels_the_call() {
    let fake = fake().await;
    fake.enqueue(
        "POST",
        MESSAGES,
        Reply::anthropic_text("late").delay(Duration::from_secs(5)),
    );
    let client = anthropic_client(&fake, "claude-opus-5-5");
    let result = tokio::time::timeout(Duration::from_millis(100), chat(&client)).await;
    assert!(result.is_err(), "the call was still running");
}

#[tokio::test]
async fn connection_failure_is_retried_then_reported() {
    // A port that nobody listens on.
    let port = {
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        listener.local_addr().unwrap().port()
    };
    let options = ClientOptions {
        retry_base_delay: Duration::from_millis(1),
        ..ClientOptions::default()
    };
    let client = Client::new(
        Endpoint::new(
            ProviderKind::Anthropic,
            format!("http://127.0.0.1:{port}"),
            "m",
            None,
        ),
        options,
    )
    .unwrap();
    let error = chat(&client).await.unwrap_err();
    let Error::Connect { reason } = error else {
        panic!("expected Connect")
    };
    assert!(!reason.contains(&port.to_string()), "no URL in the reason");
}

// ---- retries, with the tokio clock paused ----

#[tokio::test(start_paused = true)]
async fn server_error_is_retried_with_1s_then_2s() {
    let fake = fake().await;
    fake.enqueue(
        "POST",
        MESSAGES,
        Reply::anthropic_error(500, "api_error", "boom"),
    );
    fake.enqueue(
        "POST",
        MESSAGES,
        Reply::anthropic_error(529, "overloaded_error", "busy"),
    );
    fake.enqueue("POST", MESSAGES, Reply::anthropic_text("finally"));
    let client = anthropic_client(&fake, "claude-opus-5-5");
    let start = Instant::now();
    let response = chat(&client).await.unwrap();
    assert_eq!(response.turn.text, "finally");
    assert_eq!(fake.requests().len(), 3);
    let waited = start.elapsed();
    assert!(
        waited >= Duration::from_secs(3) && waited < Duration::from_secs(4),
        "{waited:?}"
    );
}

#[tokio::test(start_paused = true)]
async fn gives_up_after_two_retries() {
    let fake = fake().await;
    fake.fallback(
        "POST",
        MESSAGES,
        Reply::anthropic_error(529, "overloaded_error", "busy"),
    );
    let client = anthropic_client(&fake, "claude-opus-5-5");
    assert_eq!(
        chat(&client).await.unwrap_err(),
        Error::Http {
            status: 529,
            kind: HttpErrorKind::Overloaded,
            message: "busy".into()
        }
    );
    assert_eq!(fake.requests().len(), 3, "first try plus two retries");
}

#[tokio::test(start_paused = true)]
async fn short_retry_after_is_honoured() {
    let fake = fake().await;
    fake.enqueue(
        "POST",
        MESSAGES,
        Reply::anthropic_error(429, "rate_limit_error", "slow down").header("retry-after", "7"),
    );
    fake.enqueue("POST", MESSAGES, Reply::anthropic_text("ok"));
    let client = anthropic_client(&fake, "claude-opus-5-5");
    let start = Instant::now();
    chat(&client).await.unwrap();
    let waited = start.elapsed();
    assert!(
        waited >= Duration::from_secs(7) && waited < Duration::from_secs(8),
        "{waited:?}"
    );
    assert_eq!(fake.requests().len(), 2);
}

#[tokio::test(start_paused = true)]
async fn long_retry_after_is_returned_without_waiting() {
    let fake = fake().await;
    fake.enqueue(
        "POST",
        MESSAGES,
        Reply::anthropic_error(429, "rate_limit_error", "slow down").header("retry-after", "120"),
    );
    let client = anthropic_client(&fake, "claude-opus-5-5");
    let start = Instant::now();
    let error = chat(&client).await.unwrap_err();
    assert_eq!(
        error,
        Error::Http {
            status: 429,
            kind: HttpErrorKind::RateLimited {
                retry_after: Some(Duration::from_secs(120))
            },
            message: "slow down".into(),
        }
    );
    assert!(start.elapsed() < Duration::from_secs(1));
    assert_eq!(fake.requests().len(), 1);
}

#[tokio::test(start_paused = true)]
async fn retried_statuses_are_408_409_429_and_5xx_only() {
    for (status, retried) in [
        (408, true),
        (409, true),
        (429, true),
        (503, true),
        (400, false),
        (401, false),
        (404, false),
        (422, false),
    ] {
        let fake = fake().await;
        fake.enqueue(
            "POST",
            MESSAGES,
            Reply::json(status, &json!({"error": {"message": "m"}})),
        );
        fake.enqueue("POST", MESSAGES, Reply::anthropic_text("ok"));
        let client = anthropic_client(&fake, "claude-opus-5-5");
        let result = chat(&client).await;
        assert_eq!(result.is_ok(), retried, "{status}");
        assert_eq!(
            fake.requests().len(),
            if retried { 2 } else { 1 },
            "{status}"
        );
    }
}

#[tokio::test(start_paused = true)]
async fn openai_adapter_retries_too() {
    let fake = fake().await;
    fake.enqueue(
        "POST",
        "/v1/chat/completions",
        Reply::openai_error(500, "oops"),
    );
    fake.enqueue("POST", "/v1/chat/completions", Reply::openai_text("ok"));
    let client = openai_client(&fake, None);
    let turns = [user("x")];
    client.chat(&request(&turns, &[])).await.unwrap();
    assert_eq!(fake.requests().len(), 2);
}
