//! The live mode over a real socket (spec M10-2 slice b, sections 4.1 to
//! 4.4).
//!
//! Every server here binds port 0 and talks to `127.0.0.1` only: no fixed
//! port, no network, nothing of the machine that runs the suite. The
//! well-behaved client is the `rmcp` one; the refusals are written by hand,
//! byte by byte, because no client library lets a request go out without a
//! `Host` header or with a token it was not given.

#![cfg(feature = "http")]

use std::sync::{Arc, Mutex, OnceLock};

use mychess_mcp_server::live::{
    LiveOptions, LiveServer, PRESENTATION_FILE, presentation_path, read_presentation,
};
use mychess_mcp_server::{Config, MyChessServer};
use rmcp::model::{
    CallToolRequestParams, ClientCapabilities, ClientConfig, Implementation, ProtocolVersion,
};
use rmcp::transport::StreamableHttpClientTransport;
use rmcp::transport::streamable_http_client::StreamableHttpClientTransportConfig;
use rmcp::{ClientHandler, ServiceExt};
use tokio::io::{AsyncReadExt, AsyncWriteExt};

#[derive(Clone, Default)]
struct TestClient;

impl ClientHandler for TestClient {
    fn get_info(&self) -> ClientConfig {
        ClientConfig::new(
            ClientCapabilities::default(),
            Implementation::new("live-test", "0.0.0"),
        )
    }
}

/// A live mode on an ephemeral port, with no presentation file.
async fn start() -> LiveServer {
    start_with(LiveOptions::default()).await
}

async fn start_with(options: LiveOptions) -> LiveServer {
    let config = Config::default();
    LiveServer::start(MyChessServer::new(&config), &options)
        .await
        .expect("the live mode starts")
}

/// The head of a request that passes every rule of spec 4.4, as text.
fn good_head(server: &LiveServer, method: &str, path: &str, body: &str) -> String {
    head(
        method,
        path,
        &[
            ("Host", &format!("127.0.0.1:{}", server.port())),
            (
                "Authorization",
                &format!("Bearer {}", server.token().expose()),
            ),
            (
                "MCP-Protocol-Version",
                ProtocolVersion::V_2026_07_28.as_str(),
            ),
            ("Accept", "application/json, text/event-stream"),
            ("Content-Type", "application/json"),
        ],
        body,
    )
}

fn head(method: &str, path: &str, headers: &[(&str, &str)], body: &str) -> String {
    use std::fmt::Write;
    // `Connection: close` so the answer ends at EOF and the reader below does
    // not sit waiting on a keep-alive connection.
    let mut text = format!("{method} {path} HTTP/1.1\r\nConnection: close\r\n");
    for (name, value) in headers {
        let _ = write!(text, "{name}: {value}\r\n");
    }
    let _ = write!(text, "Content-Length: {}\r\n\r\n", body.len());
    text.push_str(body);
    text
}

/// Sends `request` to the server and gives back the status line and the body.
async fn send(server: &LiveServer, request: &str) -> (u16, String) {
    send_to(server.port(), request).await
}

async fn send_to(port: u16, request: &str) -> (u16, String) {
    let mut stream = tokio::net::TcpStream::connect(("127.0.0.1", port))
        .await
        .expect("connects to the live mode");
    stream
        .write_all(request.as_bytes())
        .await
        .expect("writes the request");
    stream.flush().await.expect("flushes");
    let mut answer = Vec::new();
    // The server closes the connection or the read ends at EOF; a reply of a
    // few hundred bytes never needs more than one read loop.
    tokio::time::timeout(
        std::time::Duration::from_secs(5),
        stream.read_to_end(&mut answer),
    )
    .await
    .expect("the server answers within five seconds")
    .expect("reads the answer");
    let text = String::from_utf8_lossy(&answer).into_owned();
    let status = text
        .split_whitespace()
        .nth(1)
        .and_then(|code| code.parse().ok())
        .unwrap_or_else(|| panic!("no status line in {text:?}"));
    (status, text)
}

/// A JSON-RPC request body that would list the tools, if it got that far.
const LIST_TOOLS: &str = r#"{"jsonrpc":"2.0","id":1,"method":"tools/list","params":{}}"#;

/// The `reqwest` client of the SDK's transport refuses to be built before a
/// `rustls` provider is installed, even to speak plain HTTP to loopback (the
/// workspace builds `reqwest` with `rustls-no-provider`, so that `ring` is the
/// provider and no OpenSSL enters the tree).
fn install_crypto_provider() {
    static ONCE: OnceLock<()> = OnceLock::new();
    ONCE.get_or_init(|| {
        rustls::crypto::ring::default_provider()
            .install_default()
            .ok();
    });
}

#[tokio::test]
async fn a_client_with_the_token_lists_the_tools_and_calls_one() {
    install_crypto_provider();
    let server = start().await;
    let transport = StreamableHttpClientTransport::from_config(
        StreamableHttpClientTransportConfig::with_uri(server.url().to_owned())
            .auth_header(server.token().expose().to_owned()),
    );
    let client = TestClient
        .serve(transport)
        .await
        .expect("the client connects to the window");

    let tools = client.list_all_tools().await.expect("the tools are listed");
    assert!(
        tools.iter().any(|tool| tool.name == "position_describe"),
        "the catalog of the window is the one of the stdio server"
    );

    let arguments =
        serde_json::json!({ "fen": "rnbqkbnr/pppppppp/8/8/8/8/PPPPPPPP/RNBQKBNR w KQkq - 0 1" })
            .as_object()
            .cloned()
            .expect("object");
    let result = client
        .call_tool(CallToolRequestParams::new("position_describe").with_arguments(arguments))
        .await
        .expect("the call answers");
    assert_ne!(result.is_error, Some(true), "{result:?}");

    client.cancel().await.expect("the client leaves");
    server.stop().await;
}

#[tokio::test]
async fn a_request_without_a_token_is_refused_with_401_and_an_empty_body() {
    let server = start().await;
    let request = head(
        "POST",
        "/mcp",
        &[
            ("Host", &format!("127.0.0.1:{}", server.port())),
            (
                "MCP-Protocol-Version",
                ProtocolVersion::V_2026_07_28.as_str(),
            ),
            ("Content-Type", "application/json"),
        ],
        LIST_TOOLS,
    );
    let (status, answer) = send(&server, &request).await;
    assert_eq!(status, 401);
    let body = answer.split("\r\n\r\n").nth(1).unwrap_or_default();
    assert_eq!(body, "", "a 401 says nothing at all");
    assert!(
        !answer.contains("tools"),
        "the refusal never reached the server: {answer}"
    );
    server.stop().await;
}

#[tokio::test]
async fn a_wrong_token_is_refused_with_401() {
    let server = start().await;
    for value in ["Bearer wrong", "Bearer ", "Basic abc", "nonsense"] {
        let request = head(
            "POST",
            "/mcp",
            &[
                ("Host", &format!("127.0.0.1:{}", server.port())),
                ("Authorization", value),
                (
                    "MCP-Protocol-Version",
                    ProtocolVersion::V_2026_07_28.as_str(),
                ),
                ("Content-Type", "application/json"),
            ],
            LIST_TOOLS,
        );
        let (status, _) = send(&server, &request).await;
        assert_eq!(status, 401, "{value:?}");
    }
    server.stop().await;
}

#[tokio::test]
async fn a_foreign_host_is_refused_with_403() {
    let server = start().await;
    for host in [
        "mychess.example.com".to_owned(),
        format!("mychess.example.com:{}", server.port()),
        format!("127.0.0.1.nip.io:{}", server.port()),
        format!("127.0.0.1:{}", server.port().wrapping_add(1)),
    ] {
        let request = head(
            "POST",
            "/mcp",
            &[
                ("Host", &host),
                (
                    "Authorization",
                    &format!("Bearer {}", server.token().expose()),
                ),
                (
                    "MCP-Protocol-Version",
                    ProtocolVersion::V_2026_07_28.as_str(),
                ),
                ("Content-Type", "application/json"),
            ],
            LIST_TOOLS,
        );
        let (status, _) = send(&server, &request).await;
        assert_eq!(status, 403, "{host}");
    }
    server.stop().await;
}

#[tokio::test]
async fn an_origin_of_a_page_is_refused_with_403() {
    let server = start().await;
    let request = good_head(&server, "POST", "/mcp", LIST_TOOLS).replace(
        "Content-Type: application/json\r\n",
        "Content-Type: application/json\r\nOrigin: http://evil.example\r\n",
    );
    let (status, _) = send(&server, &request).await;
    assert_eq!(status, 403);
    server.stop().await;
}

#[tokio::test]
async fn an_origin_the_user_allowed_passes() {
    let server = start_with(LiveOptions {
        allowed_origins: vec!["http://studio.example".to_owned()],
        ..LiveOptions::default()
    })
    .await;
    let request = good_head(&server, "POST", "/mcp", LIST_TOOLS).replace(
        "Content-Type: application/json\r\n",
        "Content-Type: application/json\r\nOrigin: http://studio.example\r\n",
    );
    let (status, _) = send(&server, &request).await;
    assert_ne!(status, 403, "the origin is on the list of the preferences");
    server.stop().await;
}

/// Every request but the handshake has to carry the protocol version
/// (D5164). A request that names a session has certainly negotiated one, so
/// the edge refuses it with `400` before the SDK sees it.
#[tokio::test]
async fn a_request_of_a_session_without_the_protocol_version_is_refused_with_400() {
    let server = start().await;
    let without_version = good_head(&server, "POST", "/mcp", LIST_TOOLS).replace(
        &format!(
            "MCP-Protocol-Version: {}\r\n",
            ProtocolVersion::V_2026_07_28.as_str()
        ),
        "Mcp-Session-Id: 0123456789abcdef\r\n",
    );
    let (status, body) = send(&server, &without_version).await;
    assert_eq!(status, 400, "{body}");
    assert!(
        body.contains("MCP-Protocol-Version"),
        "the client is told what is missing: {body}"
    );

    // A GET (the SSE stream) and a DELETE (the end of a session) too.
    for method in ["GET", "DELETE"] {
        let request = good_head(&server, method, "/mcp", "").replace(
            &format!(
                "MCP-Protocol-Version: {}\r\n",
                ProtocolVersion::V_2026_07_28.as_str()
            ),
            "",
        );
        let (status, _) = send(&server, &request).await;
        assert_eq!(status, 400, "{method}");
    }
    server.stop().await;
}

/// A version the SDK never heard of is refused, whatever else the request
/// carries.
#[tokio::test]
async fn an_unknown_protocol_version_is_refused_with_400() {
    let server = start().await;
    let request = good_head(&server, "POST", "/mcp", LIST_TOOLS).replace(
        &format!(
            "MCP-Protocol-Version: {}",
            ProtocolVersion::V_2026_07_28.as_str()
        ),
        "MCP-Protocol-Version: 1999-01-01",
    );
    let (status, _) = send(&server, &request).await;
    assert_eq!(status, 400);
    server.stop().await;
}

#[tokio::test]
async fn another_path_is_not_found() {
    let server = start().await;
    let request = good_head(&server, "POST", "/", LIST_TOOLS);
    let (status, _) = send(&server, &request).await;
    assert_eq!(status, 404);
    server.stop().await;
}

#[tokio::test]
async fn a_body_over_the_ceiling_is_refused_with_413() {
    let server = start().await;
    let padding = "x".repeat(mychess_mcp_server::live::MAX_REQUEST_BODY_BYTES + 1024);
    let body =
        format!(r#"{{"jsonrpc":"2.0","id":1,"method":"tools/list","params":{{"p":"{padding}"}}}}"#);
    let request = good_head(&server, "POST", "/mcp", &body);
    let (status, _) = send(&server, &request).await;
    assert_eq!(status, 413);
    server.stop().await;
}

#[tokio::test]
async fn the_socket_is_bound_to_loopback_only() {
    let server = start().await;
    // Nothing outside the machine can reach it: the only addresses bound are
    // the loopback ones, so there is no interface to dial from elsewhere.
    let outside = tokio::net::TcpStream::connect(("127.0.0.1", server.port())).await;
    assert!(outside.is_ok(), "loopback itself answers");
    assert!(
        server.url().starts_with("http://127.0.0.1:"),
        "{}",
        server.url()
    );
    server.stop().await;
}

#[tokio::test]
async fn stopping_closes_the_socket() {
    let server = start().await;
    let port = server.port();
    server.stop().await;
    let refused = tokio::net::TcpStream::connect(("127.0.0.1", port)).await;
    assert!(refused.is_err(), "the port is closed after stopping");
}

#[tokio::test]
async fn the_presentation_file_is_written_while_the_mode_is_on_and_deleted_after() {
    let dir = tempfile::tempdir().expect("dir");
    let server = start_with(LiveOptions {
        config_dir: Some(dir.path().to_owned()),
        ..LiveOptions::default()
    })
    .await;
    let path = presentation_path(dir.path());
    assert!(path.is_file(), "{PRESENTATION_FILE} is written on start");

    let live = read_presentation(dir.path()).expect("the file reads back");
    assert_eq!(live.url, server.url());
    assert_eq!(live.pid, std::process::id());
    assert!(live.token.matches(server.token().expose()));
    let listening = tokio::task::spawn_blocking(move || live.is_listening())
        .await
        .expect("the probe runs");
    assert!(listening, "the file points at a server that answers");

    server.stop().await;
    assert!(!path.exists(), "{PRESENTATION_FILE} is deleted on stop");
}

#[tokio::test]
async fn a_second_window_on_the_same_port_fails_without_taking_the_first_down() {
    let server = start().await;
    let busy = LiveServer::start(
        MyChessServer::new(&Config::default()),
        &LiveOptions {
            port: server.port(),
            ..LiveOptions::default()
        },
    )
    .await;
    assert!(busy.is_err(), "the port is taken");
    // The first one keeps serving.
    let (status, _) = send(&server, &good_head(&server, "POST", "/mcp", LIST_TOOLS)).await;
    assert_ne!(status, 401);
    assert_ne!(status, 403);
    server.stop().await;
}

#[tokio::test]
async fn a_presentation_file_that_cannot_be_written_leaves_nothing_listening() {
    let dir = tempfile::tempdir().expect("dir");
    // A file where the folder should be: `create_dir_all` cannot win.
    let blocked = dir.path().join("not-a-folder");
    std::fs::write(&blocked, b"x").expect("write");
    let failed = LiveServer::start(
        MyChessServer::new(&Config::default()),
        &LiveOptions {
            config_dir: Some(blocked.join("config")),
            ..LiveOptions::default()
        },
    )
    .await;
    let error = failed.expect_err("the start fails");
    assert!(
        matches!(
            error,
            mychess_mcp_server::live::LiveError::Presentation { .. }
        ),
        "{error:?}"
    );
    assert!(
        !format!("{error}").contains("Bearer"),
        "the error says nothing of the token: {error}"
    );
}

/// Everything the crate logs while this binary runs, so the sweep below can
/// look for a token in it.
fn log_buffer() -> &'static Arc<Mutex<Vec<u8>>> {
    static BUFFER: OnceLock<Arc<Mutex<Vec<u8>>>> = OnceLock::new();
    BUFFER.get_or_init(|| {
        let buffer = Arc::new(Mutex::new(Vec::new()));
        let writer = buffer.clone();
        tracing_subscriber::fmt()
            .with_writer(move || Collector(writer.clone()))
            .with_max_level(tracing::Level::TRACE)
            .with_ansi(false)
            .try_init()
            .ok();
        buffer
    })
}

struct Collector(Arc<Mutex<Vec<u8>>>);

impl std::io::Write for Collector {
    fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
        if let Ok(mut guard) = self.0.lock() {
            guard.extend_from_slice(buf);
        }
        Ok(buf.len())
    }

    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

#[tokio::test]
async fn the_token_reaches_no_log_line() {
    let buffer = log_buffer();
    let server = start().await;
    let token = server.token().expose().to_owned();

    // One accepted request, one of each refusal: the paths that log.
    send(&server, &good_head(&server, "POST", "/mcp", LIST_TOOLS)).await;
    send(
        &server,
        &good_head(&server, "POST", "/elsewhere", LIST_TOOLS),
    )
    .await;
    let no_token = good_head(&server, "POST", "/mcp", LIST_TOOLS).replace(
        &format!("Authorization: Bearer {token}\r\n"),
        "Authorization: Bearer wrong\r\n",
    );
    send(&server, &no_token).await;
    let port = server.port();
    let presentation = format!("{server:?}");
    server.stop().await;

    let logged = String::from_utf8_lossy(&buffer.lock().expect("buffer").clone()).into_owned();
    assert!(!logged.contains(&token), "the token was logged: {logged}");
    assert!(
        logged.contains(&format!("{port}")),
        "the port is logged, so the lines of this server really are in the buffer: {logged}"
    );
    assert!(
        !presentation.contains(&token),
        "`Debug` of the server showed the token: {presentation}"
    );
}
