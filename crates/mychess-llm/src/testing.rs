//! A fake LLM provider for tests (spec m10-3, section 4.5). Behind the
//! `testing` feature.
//!
//! [`FakeLlm`] is a small HTTP/1.1 server on `127.0.0.1:0` (no TLS, one
//! request per connection) that answers from a script and records every
//! request (method, path, query, headers, body). Nothing here touches the real
//! network.
//!
//! ```ignore
//! let fake = FakeLlm::start().await?;
//! fake.enqueue("POST", "/v1/messages", Reply::anthropic_text("hello"));
//! let endpoint = Endpoint::new(ProviderKind::Anthropic, fake.base_url(), "claude-opus-5-5", None);
//! // ... Client::new(endpoint, ClientOptions::default()) ...
//! let sent = fake.requests_for("POST", "/v1/messages")[0].json();
//! ```
//!
//! Routes are keyed by `METHOD path` (without the query). Each request
//! consumes the next queued reply of its route; when the queue is empty the
//! route's fallback is used; with neither, the answer is a `404` with an
//! error body.

use std::{
    collections::{HashMap, VecDeque},
    net::SocketAddr,
    sync::{Arc, Mutex, MutexGuard, PoisonError},
    time::Duration,
};

use serde_json::{Value, json};
use tokio::{
    io::{AsyncReadExt, AsyncWriteExt},
    net::{TcpListener, TcpStream},
    task::{JoinHandle, JoinSet},
};

/// Largest request body the fake reads.
const MAX_REQUEST_BODY: usize = 16 * 1024 * 1024;

/// A scripted response.
#[derive(Debug, Clone)]
pub struct Reply {
    status: u16,
    headers: Vec<(String, String)>,
    body: Vec<u8>,
    head_delay: Duration,
}

impl Reply {
    /// A JSON reply with the given status.
    #[must_use]
    pub fn json(status: u16, body: &Value) -> Self {
        Self::text(status, &body.to_string())
    }

    /// A reply with a literal text body (to test malformed JSON), sent as
    /// `application/json`.
    #[must_use]
    pub fn text(status: u16, body: &str) -> Self {
        Self::bytes(status, body.as_bytes().to_vec())
    }

    /// A reply with raw bytes as the body.
    #[must_use]
    pub fn bytes(status: u16, body: Vec<u8>) -> Self {
        Self {
            status,
            headers: vec![("Content-Type".to_owned(), "application/json".to_owned())],
            body,
            head_delay: Duration::ZERO,
        }
    }

    /// An error reply in the Anthropic format
    /// (`{"type":"error","error":{"type","message"}}`).
    #[must_use]
    pub fn anthropic_error(status: u16, error_type: &str, message: &str) -> Self {
        Self::json(
            status,
            &json!({"type": "error", "error": {"type": error_type, "message": message}}),
        )
    }

    /// An error reply in the OpenAI format (`{"error":{"message","type"}}`).
    #[must_use]
    pub fn openai_error(status: u16, message: &str) -> Self {
        Self::json(
            status,
            &json!({"error": {"message": message, "type": "invalid_request_error"}}),
        )
    }

    /// A `200` Anthropic message made of one text block, `end_turn`.
    #[must_use]
    pub fn anthropic_text(text: &str) -> Self {
        Self::anthropic_message(
            &json!([{"type": "text", "text": text}]),
            "end_turn",
            (10, 5, 0),
        )
    }

    /// A `200` Anthropic message with the given `content` blocks, `stop_reason`
    /// and `(input, output, cache_read)` tokens.
    #[must_use]
    pub fn anthropic_message(content: &Value, stop_reason: &str, tokens: (u64, u64, u64)) -> Self {
        Self::json(
            200,
            &json!({
                "id": "msg_fake",
                "type": "message",
                "role": "assistant",
                "model": "fake",
                "content": content,
                "stop_reason": stop_reason,
                "usage": {
                    "input_tokens": tokens.0,
                    "output_tokens": tokens.1,
                    "cache_read_input_tokens": tokens.2,
                },
            }),
        )
    }

    /// A `200` chat-completions answer with one text message, `stop`.
    #[must_use]
    pub fn openai_text(text: &str) -> Self {
        Self::openai_message(
            &json!({"role": "assistant", "content": text}),
            "stop",
            (10, 5),
        )
    }

    /// A `200` chat-completions answer with the given `message`,
    /// `finish_reason` and `(prompt, completion)` tokens.
    #[must_use]
    pub fn openai_message(message: &Value, finish_reason: &str, tokens: (u64, u64)) -> Self {
        Self::json(
            200,
            &json!({
                "id": "chatcmpl-fake",
                "object": "chat.completion",
                "model": "fake",
                "choices": [{"index": 0, "message": message, "finish_reason": finish_reason}],
                "usage": {"prompt_tokens": tokens.0, "completion_tokens": tokens.1},
            }),
        )
    }

    /// A `200` Ollama `/api/chat` answer with one text message, `stop`.
    #[must_use]
    pub fn ollama_text(text: &str) -> Self {
        Self::ollama_message(
            &json!({"role": "assistant", "content": text}),
            "stop",
            (10, 5),
        )
    }

    /// A `200` Ollama `/api/chat` answer with the given `message`,
    /// `done_reason` and `(prompt_eval_count, eval_count)`.
    #[must_use]
    pub fn ollama_message(message: &Value, done_reason: &str, tokens: (u64, u64)) -> Self {
        Self::json(
            200,
            &json!({
                "model": "fake",
                "created_at": "2026-01-01T00:00:00Z",
                "message": message,
                "done": true,
                "done_reason": done_reason,
                "prompt_eval_count": tokens.0,
                "eval_count": tokens.1,
            }),
        )
    }

    /// An Ollama error reply (`{"error": "..."}`).
    #[must_use]
    pub fn ollama_error(status: u16, message: &str) -> Self {
        Self::json(status, &json!({"error": message}))
    }

    /// A `200` `/api/tags` answer listing `names`.
    #[must_use]
    pub fn ollama_tags(names: &[&str]) -> Self {
        let models: Vec<Value> = names
            .iter()
            .map(|n| json!({"name": n, "model": n}))
            .collect();
        Self::json(200, &json!({"models": models}))
    }

    /// A `200` `/api/show` answer whose `model_info` carries
    /// `<family>.context_length`.
    #[must_use]
    pub fn ollama_show(family: &str, context_length: u64) -> Self {
        Self::json(
            200,
            &json!({"model_info": {
                "general.architecture": family,
                format!("{family}.context_length"): context_length,
            }}),
        )
    }

    /// Adds a response header (for example `retry-after`).
    #[must_use]
    pub fn header(mut self, name: &str, value: &str) -> Self {
        self.headers.push((name.to_owned(), value.to_owned()));
        self
    }

    /// Waits before answering (to test time limits and cancellation).
    #[must_use]
    pub fn delay(mut self, delay: Duration) -> Self {
        self.head_delay = delay;
        self
    }
}

/// A request the server received.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RecordedRequest {
    /// Method (`GET`, `POST`).
    pub method: String,
    /// Path without the query string.
    pub path: String,
    /// Query string without `?` (may be empty).
    pub query: String,
    /// Headers with lowercase names, in the order received.
    pub headers: Vec<(String, String)>,
    /// Body bytes as text (lossy).
    pub body: String,
}

impl RecordedRequest {
    /// First header with that name (case-insensitive).
    #[must_use]
    pub fn header(&self, name: &str) -> Option<&str> {
        let name = name.to_ascii_lowercase();
        self.headers
            .iter()
            .find(|(k, _)| *k == name)
            .map(|(_, v)| v.as_str())
    }

    /// The body parsed as JSON (`Null` when empty or invalid).
    #[must_use]
    pub fn json(&self) -> Value {
        serde_json::from_str(&self.body).unwrap_or(Value::Null)
    }

    /// The value of a query parameter (no percent-decoding).
    #[must_use]
    pub fn query_param(&self, name: &str) -> Option<&str> {
        self.query
            .split('&')
            .filter_map(|pair| pair.split_once('='))
            .find(|(k, _)| *k == name)
            .map(|(_, v)| v)
    }
}

#[derive(Default)]
struct Route {
    queue: VecDeque<Reply>,
    fallback: Option<Reply>,
}

#[derive(Default)]
struct Shared {
    routes: Mutex<HashMap<String, Route>>,
    requests: Mutex<Vec<RecordedRequest>>,
}

fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(PoisonError::into_inner)
}

fn key(method: &str, path: &str) -> String {
    format!("{method} {path}")
}

/// The fake server. Dropping it stops the server and its connections.
pub struct FakeLlm {
    addr: SocketAddr,
    shared: Arc<Shared>,
    accept: JoinHandle<()>,
}

impl std::fmt::Debug for FakeLlm {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("FakeLlm")
            .field("addr", &self.addr)
            .finish_non_exhaustive()
    }
}

impl Drop for FakeLlm {
    fn drop(&mut self) {
        self.accept.abort();
    }
}

impl FakeLlm {
    /// Starts the server on a free loopback port.
    ///
    /// # Errors
    /// The bind error.
    pub async fn start() -> std::io::Result<Self> {
        let listener = TcpListener::bind("127.0.0.1:0").await?;
        let addr = listener.local_addr()?;
        let shared = Arc::new(Shared::default());
        let s = shared.clone();
        let accept = tokio::spawn(async move {
            let mut conns = JoinSet::new();
            loop {
                tokio::select! {
                    accepted = listener.accept() => {
                        let Ok((sock, _)) = accepted else { break };
                        conns.spawn(handle(sock, s.clone()));
                    }
                    Some(_) = conns.join_next(), if !conns.is_empty() => {}
                }
            }
        });
        Ok(Self {
            addr,
            shared,
            accept,
        })
    }

    /// `http://127.0.0.1:<port>`: the base URL for the Anthropic and Ollama
    /// presets (routes `/api/chat`, `/api/tags`, `/api/show`). For
    /// an OpenAI-compatible endpoint use [`FakeLlm::base_url_v1`].
    #[must_use]
    pub fn base_url(&self) -> String {
        format!("http://{}", self.addr)
    }

    /// `http://127.0.0.1:<port>/v1`: the base URL of an OpenAI-compatible
    /// endpoint (routes then are `/v1/chat/completions` and `/v1/models`).
    #[must_use]
    pub fn base_url_v1(&self) -> String {
        format!("http://{}/v1", self.addr)
    }

    /// Queues a reply for `method path`; consumed by one request each.
    pub fn enqueue(&self, method: &str, path: &str, reply: Reply) {
        lock(&self.shared.routes)
            .entry(key(method, path))
            .or_default()
            .queue
            .push_back(reply);
    }

    /// Sets the reply used when the queue of `method path` is empty.
    pub fn fallback(&self, method: &str, path: &str, reply: Reply) {
        lock(&self.shared.routes)
            .entry(key(method, path))
            .or_default()
            .fallback = Some(reply);
    }

    /// Every request received so far, in order.
    #[must_use]
    pub fn requests(&self) -> Vec<RecordedRequest> {
        lock(&self.shared.requests).clone()
    }

    /// Requests for one route.
    #[must_use]
    pub fn requests_for(&self, method: &str, path: &str) -> Vec<RecordedRequest> {
        lock(&self.shared.requests)
            .iter()
            .filter(|r| r.method == method && r.path == path)
            .cloned()
            .collect()
    }

    /// Waits (up to 5 s of real time) until `method path` was requested `n`
    /// times.
    pub async fn wait_requests(&self, method: &str, path: &str, n: usize) -> bool {
        for _ in 0..1000 {
            if self.requests_for(method, path).len() >= n {
                return true;
            }
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
        false
    }
}

fn reason(status: u16) -> &'static str {
    match status {
        200 => "OK",
        302 => "Found",
        400 => "Bad Request",
        401 => "Unauthorized",
        403 => "Forbidden",
        404 => "Not Found",
        408 => "Request Timeout",
        409 => "Conflict",
        413 => "Payload Too Large",
        422 => "Unprocessable Entity",
        429 => "Too Many Requests",
        500 => "Internal Server Error",
        502 => "Bad Gateway",
        503 => "Service Unavailable",
        _ => "Status",
    }
}

async fn read_request(sock: &mut TcpStream) -> Option<RecordedRequest> {
    let mut buf = Vec::new();
    let mut tmp = [0u8; 8192];
    let head_end = loop {
        if let Some(pos) = buf.windows(4).position(|w| w == b"\r\n\r\n") {
            break pos;
        }
        if buf.len() > 64 * 1024 {
            return None;
        }
        let n = sock.read(&mut tmp).await.ok()?;
        if n == 0 {
            return None;
        }
        buf.extend_from_slice(&tmp[..n]);
    };
    let head = String::from_utf8_lossy(&buf[..head_end]).into_owned();
    let mut lines = head.split("\r\n");
    let mut first = lines.next()?.split(' ');
    let method = first.next()?.to_owned();
    let target = first.next()?;
    let (path, query) = target.split_once('?').unwrap_or((target, ""));
    let headers: Vec<(String, String)> = lines
        .filter_map(|l| l.split_once(':'))
        .map(|(k, v)| (k.trim().to_ascii_lowercase(), v.trim().to_owned()))
        .collect();
    let len = headers
        .iter()
        .find(|(k, _)| k == "content-length")
        .and_then(|(_, v)| v.parse::<usize>().ok())
        .unwrap_or(0)
        .min(MAX_REQUEST_BODY);
    let mut body = buf[head_end + 4..].to_vec();
    while body.len() < len {
        let n = sock.read(&mut tmp).await.ok()?;
        if n == 0 {
            break;
        }
        body.extend_from_slice(&tmp[..n]);
    }
    Some(RecordedRequest {
        method,
        path: path.to_owned(),
        query: query.to_owned(),
        headers,
        body: String::from_utf8_lossy(&body).into_owned(),
    })
}

async fn handle(mut sock: TcpStream, shared: Arc<Shared>) {
    let Some(req) = read_request(&mut sock).await else {
        return;
    };
    let k = key(&req.method, &req.path);
    lock(&shared.requests).push(req);
    let reply = {
        let mut routes = lock(&shared.routes);
        routes
            .get_mut(&k)
            .and_then(|r| r.queue.pop_front().or_else(|| r.fallback.clone()))
    };
    let reply = reply.unwrap_or_else(|| Reply::openai_error(404, "not scripted"));
    if !reply.head_delay.is_zero() {
        tokio::time::sleep(reply.head_delay).await;
    }
    let mut head = format!("HTTP/1.1 {} {}\r\n", reply.status, reason(reply.status));
    for (name, value) in &reply.headers {
        head = format!("{head}{name}: {value}\r\n");
    }
    head = format!(
        "{head}Content-Length: {}\r\nConnection: close\r\n\r\n",
        reply.body.len()
    );
    sock.write_all(head.as_bytes()).await.ok();
    sock.write_all(&reply.body).await.ok();
    sock.shutdown().await.ok();
}
