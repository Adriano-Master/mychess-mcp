//! Transport and secrets: contract gaps (spec 4.4, D4925, D4927, D4934-D4937).

#![allow(
    clippy::needless_pass_by_value,
    clippy::assert_is_empty,
    clippy::unwrap_used
)]

mod common;

use std::time::Duration;

use common::{KEY, fake, request, user};
use mychess_llm::testing::{FakeLlm, Reply};
use mychess_llm::{
    ApiKey, ChatRequest, Client, ClientOptions, Endpoint, Error, HttpErrorKind, MAX_MESSAGE_CHARS,
    ProviderKind,
};
use pretty_assertions::assert_eq;
use serde_json::json;
use tokio::time::Instant;

const MESSAGES: &str = "/v1/messages";
const CHAT: &str = "/v1/chat/completions";

fn client_for(
    kind: ProviderKind,
    fake: &FakeLlm,
    key: Option<&str>,
    options: ClientOptions,
) -> Client {
    let base = match kind {
        ProviderKind::Anthropic | ProviderKind::Ollama => fake.base_url(),
        ProviderKind::OpenAiCompatible => fake.base_url_v1(),
    };
    Client::new(
        Endpoint::new(kind, base, "model-x", key.map(ApiKey::new)),
        options,
    )
    .expect("client")
}

fn path_of(kind: ProviderKind) -> &'static str {
    match kind {
        ProviderKind::Anthropic => MESSAGES,
        ProviderKind::OpenAiCompatible => CHAT,
        ProviderKind::Ollama => "/api/chat",
    }
}

fn error_reply(kind: ProviderKind, status: u16, message: &str) -> Reply {
    match kind {
        ProviderKind::Anthropic => Reply::anthropic_error(status, "err", message),
        ProviderKind::OpenAiCompatible => Reply::openai_error(status, message),
        ProviderKind::Ollama => Reply::ollama_error(status, message),
    }
}

fn ok_reply(kind: ProviderKind) -> Reply {
    match kind {
        ProviderKind::Anthropic => Reply::anthropic_text("ok"),
        ProviderKind::OpenAiCompatible => Reply::openai_text("ok"),
        ProviderKind::Ollama => Reply::ollama_text("ok"),
    }
}

async fn chat(client: &Client) -> Result<mychess_llm::ChatResponse, Error> {
    let turns = [user("x")];
    client.chat(&request(&turns, &[])).await
}

const KINDS: [ProviderKind; 2] = [ProviderKind::Anthropic, ProviderKind::OpenAiCompatible];

// ---- D4925: the key and TLS ----

#[test]
fn m10_3b_tricky_hosts_with_a_key_over_http() {
    let refused = [
        "http://localhost.evil.com",
        "http://127.0.0.1.evil.com",
        "http://0.0.0.0:8080",
        "http://10.1.2.3",
        "http://172.16.0.1/v1",
        "http://[fe80::1]:80",
        "http://[::ffff:10.0.0.1]",
        "HTTP://example.com",
        "http://example.com:443",
    ];
    let allowed = [
        "http://127.0.0.2:1",
        "http://127.255.255.254",
        "http://LOCALHOST:11434/v1",
        "http://[::1]:11434/v1",
        "http://[::ffff:127.0.0.1]:9",
        "https://example.com",
        "HTTPS://Example.com/v1",
    ];
    for url in refused {
        for kind in KINDS {
            let endpoint = Endpoint::new(kind, url, "m", Some(ApiKey::new(KEY)));
            assert_eq!(
                endpoint.validate(),
                Err(Error::InsecureKeyTransport),
                "{url}"
            );
            assert_eq!(
                Client::new(endpoint, ClientOptions::default()).unwrap_err(),
                Error::InsecureKeyTransport,
                "{url}"
            );
        }
        // Without a key the same address is fine.
        let keyless = Endpoint::new(ProviderKind::OpenAiCompatible, url, "m", None);
        assert!(keyless.validate().is_ok(), "{url} without a key");
    }
    for url in allowed {
        let endpoint = Endpoint::new(ProviderKind::Anthropic, url, "m", Some(ApiKey::new(KEY)));
        assert_eq!(endpoint.validate(), Ok(()), "{url}");
    }
    // Credentials in the URL are rejected whatever the host.
    let sneaky = Endpoint::new(
        ProviderKind::Anthropic,
        "http://localhost@evil.com",
        "m",
        Some(ApiKey::new(KEY)),
    );
    assert!(matches!(
        sneaky.validate(),
        Err(Error::InvalidEndpoint { .. })
    ));
}

#[test]
fn m10_3b_refused_key_transport_opens_no_connection() {
    // A listener on loopback stands in for the remote host: the URL names a
    // non-loopback address with the listener's port; nothing may connect.
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    listener.set_nonblocking(true).unwrap();
    let port = listener.local_addr().unwrap().port();
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .unwrap();
    for kind in KINDS {
        let endpoint = Endpoint::new(
            kind,
            format!("http://192.168.50.7:{port}"),
            "m",
            Some(ApiKey::new(KEY)),
        );
        assert_eq!(
            Client::new(endpoint, ClientOptions::default()).unwrap_err(),
            Error::InsecureKeyTransport
        );
    }
    // No client exists, but also prove that a real call to the listener via
    // loopback would have been seen, so the silence above means something.
    runtime.block_on(async {
        let client = Client::new(
            Endpoint::new(
                ProviderKind::Anthropic,
                format!("http://127.0.0.1:{port}"),
                "m",
                None,
            ),
            ClientOptions {
                total_timeout: Duration::from_millis(200),
                max_retries: 0,
                ..ClientOptions::default()
            },
        )
        .unwrap();
        drop(chat(&client).await);
    });
    // The loopback attempt is the only connection that ever arrived.
    assert!(listener.accept().is_ok());
    assert!(listener.accept().is_err(), "a second connection arrived");
}

#[tokio::test]
async fn m10_3b_key_over_loopback_http_works_for_every_loopback_spelling() {
    for kind in KINDS {
        let fake = fake().await;
        fake.enqueue("POST", path_of(kind), ok_reply(kind));
        let base = match kind {
            ProviderKind::Anthropic | ProviderKind::Ollama => fake.base_url(),
            ProviderKind::OpenAiCompatible => fake.base_url_v1(),
        };
        let local = base.replace("127.0.0.1", "localhost");
        let client = Client::new(
            Endpoint::new(kind, local, "m", Some(ApiKey::new(KEY))),
            ClientOptions::default(),
        )
        .unwrap();
        // `localhost` may resolve to ::1 first; the retry covers a v4-only fake.
        assert!(chat(&client).await.is_ok(), "{kind:?}");
    }
}

// ---- status mapping (all adapters) ----

#[tokio::test(start_paused = true)]
async fn m10_3b_every_status_maps_to_its_kind_for_both_adapters() {
    let table = [
        (400, HttpErrorKind::BadRequest, false),
        (401, HttpErrorKind::Auth, false),
        (403, HttpErrorKind::Permission, false),
        (404, HttpErrorKind::NotFound, false),
        (413, HttpErrorKind::BadRequest, false),
        (422, HttpErrorKind::BadRequest, false),
        (418, HttpErrorKind::Other, false),
        (301, HttpErrorKind::Other, false),
        (307, HttpErrorKind::Other, false),
        (500, HttpErrorKind::Server, true),
        (502, HttpErrorKind::Server, true),
        (503, HttpErrorKind::Server, true),
        (529, HttpErrorKind::Overloaded, true),
        (429, HttpErrorKind::RateLimited { retry_after: None }, true),
    ];
    for kind in KINDS {
        for (status, expected, retried) in table {
            let fake = fake().await;
            fake.fallback("POST", path_of(kind), error_reply(kind, status, "msg"));
            let client = client_for(kind, &fake, None, ClientOptions::default());
            let error = chat(&client).await.unwrap_err();
            assert_eq!(
                error,
                Error::Http {
                    status,
                    kind: expected,
                    message: "msg".into()
                },
                "{kind:?} {status}"
            );
            assert_eq!(
                fake.requests().len(),
                if retried { 3 } else { 1 },
                "{kind:?} {status}"
            );
        }
    }
}

// ---- retry-after (D4927, D4937) ----

#[tokio::test(start_paused = true)]
async fn m10_3b_retry_after_decimal_is_honoured() {
    let fake = fake().await;
    fake.enqueue(
        "POST",
        MESSAGES,
        error_reply(ProviderKind::Anthropic, 429, "slow").header("retry-after", "1.5"),
    );
    fake.enqueue("POST", MESSAGES, ok_reply(ProviderKind::Anthropic));
    let client = client_for(
        ProviderKind::Anthropic,
        &fake,
        None,
        ClientOptions::default(),
    );
    let start = Instant::now();
    chat(&client).await.unwrap();
    let waited = start.elapsed();
    assert!(
        waited >= Duration::from_millis(1500) && waited < Duration::from_millis(2000),
        "{waited:?}"
    );
}

#[tokio::test(start_paused = true)]
async fn m10_3b_retry_after_threshold_is_thirty_seconds() {
    for (header, waits) in [("30", true), ("29.9", true), ("30.5", false), ("31", false)] {
        let fake = fake().await;
        fake.enqueue(
            "POST",
            MESSAGES,
            error_reply(ProviderKind::Anthropic, 429, "slow").header("retry-after", header),
        );
        fake.enqueue("POST", MESSAGES, ok_reply(ProviderKind::Anthropic));
        let client = client_for(
            ProviderKind::Anthropic,
            &fake,
            None,
            ClientOptions::default(),
        );
        let start = Instant::now();
        let result = chat(&client).await;
        assert_eq!(result.is_ok(), waits, "{header}");
        if waits {
            assert!(start.elapsed() >= Duration::from_secs_f64(header.parse().unwrap()));
        } else {
            assert!(start.elapsed() < Duration::from_secs(1), "{header}");
            let Err(Error::Http { kind, .. }) = result else {
                panic!("expected an HTTP error")
            };
            assert_eq!(
                kind,
                HttpErrorKind::RateLimited {
                    retry_after: Some(Duration::from_secs_f64(header.parse().unwrap()))
                }
            );
        }
    }
}

#[tokio::test(start_paused = true)]
async fn m10_3b_unusable_retry_after_values_fall_back_to_the_base_delay_without_panic() {
    for header in [
        "Wed, 21 Oct 2026 07:28:00 GMT",
        "-5",
        "abc",
        "nan",
        "inf",
        "-inf",
        "1e999",
        "1e308",
        "99999999999999999999999999",
        "",
        " ",
    ] {
        let fake = fake().await;
        fake.enqueue(
            "POST",
            MESSAGES,
            error_reply(ProviderKind::Anthropic, 429, "slow").header("retry-after", header),
        );
        fake.enqueue("POST", MESSAGES, ok_reply(ProviderKind::Anthropic));
        let client = client_for(
            ProviderKind::Anthropic,
            &fake,
            None,
            ClientOptions::default(),
        );
        let start = Instant::now();
        let result = chat(&client).await;
        let waited = start.elapsed();
        // Either ignored (1 s base delay, then success) or, for a huge number,
        // treated as a long wait (error returned at once). Never a panic and
        // never an hour-long sleep.
        match result {
            Ok(_) => assert!(waited < Duration::from_secs(2), "{header:?}: {waited:?}"),
            Err(Error::Http { kind, .. }) => {
                assert!(
                    matches!(kind, HttpErrorKind::RateLimited { .. }),
                    "{header:?}"
                );
                assert!(waited < Duration::from_secs(1), "{header:?}: {waited:?}");
            }
            Err(other) => panic!("{header:?}: {other:?}"),
        }
    }
}

#[tokio::test(start_paused = true)]
async fn m10_3b_retry_after_on_every_retry_and_at_most_two_retries() {
    let fake = fake().await;
    fake.fallback(
        "POST",
        MESSAGES,
        error_reply(ProviderKind::Anthropic, 429, "slow").header("retry-after", "2"),
    );
    let client = client_for(
        ProviderKind::Anthropic,
        &fake,
        None,
        ClientOptions::default(),
    );
    let start = Instant::now();
    let error = chat(&client).await.unwrap_err();
    assert_eq!(fake.requests().len(), 3);
    let waited = start.elapsed();
    assert!(
        waited >= Duration::from_secs(4) && waited < Duration::from_secs(5),
        "{waited:?}"
    );
    assert_eq!(
        error,
        Error::Http {
            status: 429,
            kind: HttpErrorKind::RateLimited {
                retry_after: Some(Duration::from_secs(2))
            },
            message: "slow".into()
        }
    );
}

#[tokio::test(start_paused = true)]
async fn m10_3b_timeout_is_not_retried() {
    for kind in KINDS {
        let fake = fake().await;
        fake.fallback(
            "POST",
            path_of(kind),
            ok_reply(kind).delay(Duration::from_secs(50)),
        );
        let options = ClientOptions {
            total_timeout: Duration::from_secs(5),
            ..ClientOptions::default()
        };
        let client = client_for(kind, &fake, None, options);
        assert_eq!(chat(&client).await.unwrap_err(), Error::Timeout, "{kind:?}");
        assert_eq!(fake.requests().len(), 1, "{kind:?}");
    }
}

#[tokio::test(start_paused = true)]
async fn m10_3b_retry_budget_is_per_call_not_per_client() {
    let fake = fake().await;
    let client = client_for(
        ProviderKind::Anthropic,
        &fake,
        None,
        ClientOptions::default(),
    );
    for _ in 0..2 {
        fake.enqueue(
            "POST",
            MESSAGES,
            error_reply(ProviderKind::Anthropic, 500, "a"),
        );
        fake.enqueue(
            "POST",
            MESSAGES,
            error_reply(ProviderKind::Anthropic, 500, "b"),
        );
        fake.enqueue("POST", MESSAGES, ok_reply(ProviderKind::Anthropic));
        assert!(chat(&client).await.is_ok());
    }
    assert_eq!(fake.requests().len(), 6);
}

// ---- body limits and JSON ----

fn padded_valid_body(len: usize) -> Vec<u8> {
    let mut bytes = serde_json::to_vec(&json!({
        "content": [{"type": "text", "text": "hi"}], "stop_reason": "end_turn"
    }))
    .unwrap();
    assert!(bytes.len() <= len);
    bytes.resize(len, b' ');
    bytes
}

#[tokio::test]
async fn m10_3b_body_exactly_at_the_limit_is_accepted_one_byte_more_is_not() {
    let limit = 2048;
    let options = ClientOptions {
        max_body: limit,
        ..ClientOptions::default()
    };
    let fake = fake().await;
    fake.enqueue(
        "POST",
        MESSAGES,
        Reply::bytes(200, padded_valid_body(limit)),
    );
    fake.enqueue(
        "POST",
        MESSAGES,
        Reply::bytes(200, padded_valid_body(limit + 1)),
    );
    let client = client_for(ProviderKind::Anthropic, &fake, None, options);
    assert_eq!(chat(&client).await.unwrap().turn.text, "hi");
    assert_eq!(
        chat(&client).await.unwrap_err(),
        Error::ResponseTooLarge { limit }
    );
}

#[tokio::test(start_paused = true)]
async fn m10_3b_oversized_model_bodies_are_refused_too() {
    let options = || ClientOptions {
        max_body: 512,
        ..ClientOptions::default()
    };
    // M10-3b review: an error body is read up to a small cap and cut, so the
    // status survives (no longer `ResponseTooLarge`); see m10_3b_fixes.rs.
    let fake = fake_models(vec![b' '; 4096]).await;
    for kind in KINDS {
        let client = client_for(kind, &fake, None, options());
        assert_eq!(
            client.list_models().await.unwrap_err(),
            Error::ResponseTooLarge { limit: 512 },
            "{kind:?}"
        );
    }
}

async fn fake_models(body: Vec<u8>) -> FakeLlm {
    let fake = fake().await;
    fake.fallback("GET", "/v1/models", Reply::bytes(200, body));
    fake
}

#[tokio::test]
async fn m10_3b_bodies_that_are_not_the_expected_json_are_invalid_responses() {
    let bodies: [&[u8]; 9] = [
        b"",
        b"   ",
        b"null",
        b"[]",
        b"\"text\"",
        b"{\"content\": [",
        b"<html><body>502</body></html>",
        b"\xff\xfe\x00",
        b"{\"content\": []}\n{\"content\": []}",
    ];
    for kind in KINDS {
        for body in bodies {
            let fake = fake().await;
            fake.enqueue("POST", path_of(kind), Reply::bytes(200, body.to_vec()));
            let client = client_for(kind, &fake, None, ClientOptions::default());
            let error = chat(&client).await.unwrap_err();
            assert!(
                matches!(error, Error::InvalidResponse { .. }),
                "{kind:?} {:?}: {error:?}",
                String::from_utf8_lossy(body)
            );
            let shown = format!("{error} {error:?}");
            assert!(!shown.contains("html"), "the body leaked into the error");
        }
    }
}

#[tokio::test]
async fn m10_3b_deeply_nested_json_is_an_error_not_a_crash() {
    let deep = format!("{}{}", "[".repeat(100_000), "]".repeat(100_000));
    for kind in KINDS {
        let fake = fake().await;
        fake.enqueue(
            "POST",
            path_of(kind),
            Reply::bytes(200, deep.clone().into_bytes()),
        );
        let client = client_for(kind, &fake, None, ClientOptions::default());
        assert!(matches!(
            chat(&client).await,
            Err(Error::InvalidResponse { .. })
        ));
    }
}

// ---- redirects (D4934) ----

#[tokio::test]
async fn m10_3b_redirects_never_carry_the_key_to_another_host() {
    for status in [301, 302, 303, 307, 308] {
        for kind in KINDS {
            let target = fake().await;
            target.fallback("POST", path_of(kind), ok_reply(kind));
            target.fallback("GET", "/v1/models", Reply::json(200, &json!({"data": []})));
            let origin = fake().await;
            let location = format!("{}{}", target.base_url(), path_of(kind));
            origin.fallback(
                "POST",
                path_of(kind),
                Reply::text(status, "").header("Location", &location),
            );
            let models_location = format!("{}/v1/models", target.base_url());
            origin.fallback(
                "GET",
                "/v1/models",
                Reply::text(status, "").header("Location", &models_location),
            );
            let client = client_for(kind, &origin, Some(KEY), ClientOptions::default());
            let error = chat(&client).await.unwrap_err();
            assert!(
                matches!(error, Error::Http { kind: HttpErrorKind::Other, status: s, .. } if s == status),
                "{status}: {error:?}"
            );
            let error = client.list_models().await.unwrap_err();
            assert!(
                matches!(
                    error,
                    Error::Http {
                        kind: HttpErrorKind::Other,
                        ..
                    }
                ),
                "{status}: {error:?}"
            );
            assert_eq!(target.requests().len(), 0, "the key followed a {status}");
            assert_eq!(origin.requests().len(), 2, "{status} was retried");
        }
    }
}

// ---- secrets (D4935) ----

#[tokio::test(start_paused = true)]
async fn m10_3b_key_never_appears_in_debug_display_or_errors() {
    let key = ApiKey::new(KEY);
    let endpoint = Endpoint::new(
        ProviderKind::Anthropic,
        "https://api.anthropic.com",
        "m",
        Some(key.clone()),
    );
    let turns = [user("hello")];
    let req = ChatRequest::new("sys", &turns, &[]);
    let fake = fake().await;
    fake.fallback(
        "POST",
        MESSAGES,
        error_reply(
            ProviderKind::Anthropic,
            401,
            &format!("bad key {KEY}; x-api-key: {KEY}; Bearer {KEY}"),
        ),
    );
    fake.fallback(
        "POST",
        CHAT,
        error_reply(ProviderKind::OpenAiCompatible, 500, &format!("echo {KEY}")),
    );
    fake.fallback(
        "GET",
        "/v1/models",
        error_reply(ProviderKind::OpenAiCompatible, 403, &format!("echo {KEY}")),
    );
    let mut shown = vec![
        format!("{key:?} {key:#?} {key} {}", key.to_string()),
        format!("{endpoint:?} {endpoint:#?}"),
        format!("{req:?} {req:#?}"),
    ];
    for kind in KINDS {
        let client = client_for(kind, &fake, Some(KEY), ClientOptions::default());
        shown.push(format!("{client:?} {client:#?}"));
        let error = chat(&client).await.unwrap_err();
        shown.push(format!("{error} {error:?} {error:#?}"));
        let error = client.list_models().await.unwrap_err();
        shown.push(format!("{error} {error:?} {error:#?}"));
    }
    for text in shown {
        assert!(!text.contains(KEY), "key leaked: {text}");
    }
}

#[tokio::test]
async fn m10_3b_key_is_redacted_before_the_500_character_cut() {
    // The key straddles the cut: a redaction done after clipping would leave
    // a prefix of the key in the message.
    let fake = fake().await;
    let message = format!("{}{KEY} tail", "a".repeat(MAX_MESSAGE_CHARS - 10));
    fake.enqueue(
        "POST",
        MESSAGES,
        error_reply(ProviderKind::Anthropic, 400, &message),
    );
    let client = client_for(
        ProviderKind::Anthropic,
        &fake,
        Some(KEY),
        ClientOptions::default(),
    );
    let Err(Error::Http { message, .. }) = chat(&client).await else {
        panic!("expected an HTTP error")
    };
    assert!(!message.contains("sk-"), "{message}");
    assert!(message.contains("aaaaaaaaaa*** tai"), "{message}");
}

#[tokio::test]
async fn m10_3b_key_with_surrounding_spaces_is_still_redacted() {
    // A pasted key often has a trailing space. HTTP strips it on the wire, so
    // the provider echoes the bare key.
    let fake = fake().await;
    fake.enqueue(
        "POST",
        MESSAGES,
        error_reply(ProviderKind::Anthropic, 401, &format!("bad {KEY}")),
    );
    let client = Client::new(
        Endpoint::new(
            ProviderKind::Anthropic,
            fake.base_url(),
            "m",
            Some(ApiKey::new(format!("{KEY} "))),
        ),
        ClientOptions::default(),
    )
    .unwrap();
    let Err(Error::Http { message, .. }) = chat(&client).await else {
        panic!("expected an HTTP error")
    };
    assert!(!message.contains(KEY), "{message}");
}

#[tokio::test]
async fn m10_3b_connection_failures_do_not_echo_the_url_or_the_key() {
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
            ProviderKind::OpenAiCompatible,
            format!("http://127.0.0.1:{port}/v1"),
            "m",
            Some(ApiKey::new(KEY)),
        ),
        options,
    )
    .unwrap();
    let error = chat(&client).await.unwrap_err();
    let shown = format!("{error} {error:?}");
    assert!(!shown.contains(KEY));
    assert!(!shown.contains("127.0.0.1"));
}
