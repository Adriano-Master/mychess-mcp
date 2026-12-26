//! The HTTP client: transport, limits and retries (spec 4.4, D4925, D4927).

use std::sync::{Arc, Mutex, Once, PoisonError};
use std::time::{Duration, Instant};

use reqwest::header::{HeaderMap, HeaderName, HeaderValue};
use reqwest::redirect::Policy;
use serde_json::Value;
use zeroize::Zeroizing;

use crate::conversation::{ChatRequest, ChatResponse};
use crate::endpoint::{ApiKey, Endpoint, ProviderKind, parse_base};
use crate::error::{Error, HttpErrorKind, MAX_MESSAGE_CHARS, Result, clip, invalid_request};
use crate::{anthropic, ollama, openai};

/// Largest error body read (the rest is discarded): enough for a provider
/// message, small enough that a huge error page cannot hide the status (D4986).
const MAX_ERROR_BODY: usize = 64 * 1024;

/// Longest `retry-after` that is reported; larger finite values are clamped.
const MAX_RETRY_AFTER_SECS: f64 = 86_400.0;

/// Pages of the Anthropic model list that are followed.
const MAX_MODEL_PAGES: usize = 5;

/// Default time for the Ollama `/api/show` query: it only refines an
/// optional cap, so a slow server must not delay the chat for long (D5046).
const DEFAULT_SHOW_TIMEOUT: Duration = Duration::from_secs(10);

/// Limits and timings. The defaults are the product values; tests inject
/// smaller ones.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ClientOptions {
    /// Time to open the connection (default 15 s).
    pub connect_timeout: Duration,
    /// Time for the whole request, body included (default 600 s: local models
    /// and long answers are slow, the user has Cancel).
    pub total_timeout: Duration,
    /// Largest response body accepted (default 8 MiB).
    pub max_body: usize,
    /// Retries after the first attempt (default 2).
    pub max_retries: u32,
    /// Waits longer than this are not done: the error is returned instead
    /// (default 30 s).
    pub max_retry_wait: Duration,
    /// Wait before the first retry when the provider gives no `retry-after`;
    /// doubles on each retry (default 1 s, then 2 s).
    pub retry_base_delay: Duration,
    /// Time allowed for the Ollama `/api/show` query that precedes the first
    /// chat (default 10 s, D5046). On expiry the chat goes on uncapped and
    /// the query is retried on the next chat.
    pub show_timeout: Duration,
}

impl Default for ClientOptions {
    fn default() -> Self {
        Self {
            connect_timeout: Duration::from_secs(15),
            total_timeout: Duration::from_secs(600),
            max_body: 8 * 1024 * 1024,
            max_retries: 2,
            max_retry_wait: Duration::from_secs(30),
            retry_base_delay: Duration::from_secs(1),
            show_timeout: DEFAULT_SHOW_TIMEOUT,
        }
    }
}

struct Inner {
    http: reqwest::Client,
    kind: ProviderKind,
    base: String,
    model: String,
    key: Option<ApiKey>,
    options: ClientOptions,
    /// Ollama: the model's own context maximum (outer `None` = not settled
    /// yet; inner `None` = settled as unknown), D5061. Only definitive answers
    /// are stored (D5046). Never held across an `.await`.
    #[allow(clippy::option_option)] // three states: unsettled, unknown, known
    model_max_context: Mutex<Option<Option<u32>>>,
}

/// Client of one endpoint. Cheap to clone (shares the connection pool).
///
/// Cancelling a call is dropping its future: the connection is closed.
#[derive(Clone)]
pub struct Client {
    inner: Arc<Inner>,
}

impl std::fmt::Debug for Client {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Client")
            .field("kind", &self.inner.kind)
            .field("base", &self.inner.base)
            .field("model", &self.inner.model)
            .field("authenticated", &self.inner.key.is_some())
            .finish_non_exhaustive()
    }
}

static CRYPTO: Once = Once::new();

/// Installs the `ring` provider for rustls (the workspace avoids `aws-lc-rs`,
/// see the root `Cargo.toml`). An already installed provider is kept.
fn install_crypto_provider() {
    CRYPTO.call_once(|| {
        rustls::crypto::ring::default_provider()
            .install_default()
            .ok();
    });
}

/// A finished HTTP exchange.
struct Raw {
    status: u16,
    retry_after: Option<Duration>,
    body: Vec<u8>,
}

impl Client {
    /// Builds the client.
    ///
    /// # Errors
    /// [`Error::InvalidEndpoint`] for a bad base URL or a key that cannot go
    /// in a header; [`Error::InsecureKeyTransport`] for a key with `http` to a
    /// host that is not loopback (nothing is connected before this check);
    /// [`Error::Connect`] if the TLS stack cannot start.
    pub fn new(endpoint: Endpoint, options: ClientOptions) -> Result<Self> {
        let has_key = endpoint.has_key();
        let base = parse_base(&endpoint.base_url, has_key)?;
        let key = if has_key { endpoint.api_key } else { None };
        if let Some(key) = &key {
            // Fail early, and without echoing the key, if it is not a legal
            // header value.
            HeaderValue::from_str(key.expose().trim()).map_err(|_| Error::InvalidEndpoint {
                reason: "the API key contains characters that cannot be sent".to_owned(),
            })?;
        }
        install_crypto_provider();
        let mut builder =
            reqwest::Client::builder().user_agent(concat!("MyChess/", env!("CARGO_PKG_VERSION")));
        if !use_system_proxy(&base) {
            // D4984: a plain-`http` request must not be handed to a system
            // proxy, which would see the key in clear text.
            builder = builder.no_proxy();
        }
        let http = builder
            // A redirect could carry the key to another host.
            .redirect(Policy::none())
            .connect_timeout(options.connect_timeout)
            .timeout(options.total_timeout)
            .build()
            .map_err(|e| Error::Connect {
                reason: describe(&e),
            })?;
        Ok(Self {
            inner: Arc::new(Inner {
                http,
                kind: endpoint.kind,
                base,
                model: endpoint.model,
                key,
                options,
                model_max_context: Mutex::new(None),
            }),
        })
    }

    /// The wire protocol of this client.
    #[must_use]
    pub fn kind(&self) -> ProviderKind {
        self.inner.kind
    }

    /// The model every request uses.
    #[must_use]
    pub fn model(&self) -> &str {
        &self.inner.model
    }

    /// Sends the conversation and returns the model's answer.
    ///
    /// # Errors
    /// Any [`Error`]. Retryable failures (D4927) are retried first.
    pub async fn chat(&self, req: &ChatRequest<'_>) -> Result<ChatResponse> {
        let inner = &*self.inner;
        if inner.model.trim().is_empty() {
            return Err(invalid_request("no model is selected"));
        }
        let (url, body, extra) = match inner.kind {
            ProviderKind::Anthropic => {
                let body = anthropic::build_body(&inner.model, req)?;
                let mut extra = Vec::new();
                if anthropic::use_fallback(&inner.model, req.options.server_fallback) {
                    extra.push(("anthropic-beta", anthropic::FALLBACK_BETA));
                }
                (format!("{}/v1/messages", inner.base), body, extra)
            }
            ProviderKind::OpenAiCompatible => (
                format!("{}/chat/completions", inner.base),
                openai::build_body(&inner.model, req)?,
                Vec::new(),
            ),
            ProviderKind::Ollama => {
                let num_ctx = match req.options.ollama_num_ctx {
                    Some(n) => ollama::effective_context(Some(n), self.model_max_context().await),
                    None => None,
                };
                (
                    format!("{}/api/chat", inner.base),
                    ollama::build_body(&inner.model, req, num_ctx)?,
                    Vec::new(),
                )
            }
        };
        let bytes = serde_json::to_vec(&body)
            .map_err(|_| invalid_request("the request cannot be encoded as JSON"))?;
        let started = Instant::now();
        let raw = self.send(Some(bytes), &url, &extra, &[]).await?;
        let value = parse_json(&raw.body)?;
        let response = match inner.kind {
            ProviderKind::Anthropic => anthropic::parse_response(&value)?,
            ProviderKind::OpenAiCompatible => openai::parse_response(&value)?,
            ProviderKind::Ollama => ollama::parse_response(&value)?,
        };
        tracing::info!(
            provider = inner.kind.as_str(),
            model = %inner.model,
            status = raw.status,
            duration_ms = u64::try_from(started.elapsed().as_millis()).unwrap_or(u64::MAX),
            input_tokens = response.usage.input_tokens,
            output_tokens = response.usage.output_tokens,
            "llm chat"
        );
        Ok(response)
    }

    /// Lists the model ids of the provider, sorted and without repeats.
    ///
    /// # Errors
    /// Any [`Error`].
    pub async fn list_models(&self) -> Result<Vec<String>> {
        let inner = &*self.inner;
        let mut ids: Vec<String> = Vec::new();
        match inner.kind {
            ProviderKind::OpenAiCompatible => {
                let url = format!("{}/models", inner.base);
                let raw = self.send(None, &url, &[], &[]).await?;
                ids = openai::parse_models(&parse_json(&raw.body)?)?;
            }
            ProviderKind::Ollama => {
                let url = format!("{}/api/tags", inner.base);
                let raw = self.send(None, &url, &[], &[]).await?;
                ids = ollama::parse_models(&parse_json(&raw.body)?)?;
            }
            ProviderKind::Anthropic => {
                let url = format!("{}/v1/models", inner.base);
                let mut after: Option<String> = None;
                for _ in 0..MAX_MODEL_PAGES {
                    let limit = anthropic::MODELS_PAGE_LIMIT.to_string();
                    let mut query = vec![("limit", limit.as_str())];
                    if let Some(after) = after.as_deref() {
                        query.push(("after_id", after));
                    }
                    let raw = self.send(None, &url, &[], &query).await?;
                    let page = anthropic::parse_models_page(&parse_json(&raw.body)?)?;
                    ids.extend(page.ids);
                    match page.next {
                        Some(next) => after = Some(next),
                        None => break,
                    }
                }
            }
        }
        ids.sort();
        ids.dedup();
        Ok(ids)
    }

    /// The model's own context maximum (`POST /api/show`). A definitive answer
    /// (a value, or a 2xx/4xx without a usable one) is remembered; a transport
    /// failure, a timeout or a 5xx is not, so the next chat asks again. It
    /// never stops the chat (D5061, D5046).
    async fn model_max_context(&self) -> Option<u32> {
        let inner = &*self.inner;
        let settled = *inner
            .model_max_context
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        if let Some(known) = settled {
            return known;
        }
        // Expiry counts as `(None, false)`: not definitive, asked again later.
        let (found, definitive) =
            tokio::time::timeout(inner.options.show_timeout, self.query_model_max_context())
                .await
                .unwrap_or_default();
        if definitive {
            // A concurrent call may have stored the same answer first.
            *inner
                .model_max_context
                .lock()
                .unwrap_or_else(PoisonError::into_inner) = Some(found);
        }
        found
    }

    /// The answer and whether it is definitive.
    async fn query_model_max_context(&self) -> (Option<u32>, bool) {
        let inner = &*self.inner;
        let Ok(bytes) = serde_json::to_vec(&serde_json::json!({"model": inner.model})) else {
            return (None, true);
        };
        let Ok(headers) = self.headers(&[]) else {
            return (None, true);
        };
        let url = format!("{}/api/show", inner.base);
        // One attempt, no retries: this is only an optimisation.
        let Ok(raw) = self.once(Some(&bytes), &url, &headers, &[]).await else {
            return (None, false);
        };
        if raw.status >= 500 {
            return (None, false);
        }
        if !(200..300).contains(&raw.status) {
            return (None, true);
        }
        let found = parse_json(&raw.body)
            .ok()
            .and_then(|v| ollama::parse_context_length(&v));
        (found, true)
    }

    fn headers(&self, extra: &[(&'static str, &str)]) -> Result<HeaderMap> {
        let inner = &*self.inner;
        let mut headers = HeaderMap::new();
        let mut put = |name: HeaderName, value: HeaderValue| {
            headers.insert(name, value);
        };
        match inner.kind {
            ProviderKind::Anthropic => {
                put(
                    HeaderName::from_static("anthropic-version"),
                    HeaderValue::from_static(anthropic::VERSION),
                );
                if let Some(key) = &inner.key {
                    put(
                        HeaderName::from_static("x-api-key"),
                        secret_header(key.expose().trim())?,
                    );
                }
            }
            ProviderKind::OpenAiCompatible | ProviderKind::Ollama => {
                if let Some(key) = &inner.key {
                    // Wiped on drop, like the key itself.
                    let bearer = Zeroizing::new(format!("Bearer {}", key.expose().trim()));
                    put(reqwest::header::AUTHORIZATION, secret_header(&bearer)?);
                }
            }
        }
        for (name, value) in extra {
            let value = HeaderValue::from_str(value)
                .map_err(|_| invalid_request("a header value is not valid"))?;
            put(HeaderName::from_static(name), value);
        }
        Ok(headers)
    }

    /// One logical request with the retry policy (D4927). `body` is `None`
    /// for a `GET`.
    async fn send(
        &self,
        body: Option<Vec<u8>>,
        url: &str,
        extra: &[(&'static str, &str)],
        query: &[(&str, &str)],
    ) -> Result<Raw> {
        let inner = &*self.inner;
        let opts = &inner.options;
        let headers = self.headers(extra)?;
        let mut attempt: u32 = 0;
        loop {
            let started = Instant::now();
            let outcome = self.once(body.as_deref(), url, &headers, query).await;
            let (error, retry_after) = match outcome {
                Ok(raw) if (200..300).contains(&raw.status) => return Ok(raw),
                Ok(raw) => {
                    let retry_after = raw.retry_after;
                    (self.http_error(&raw), retry_after)
                }
                Err(error) => (error, None),
            };
            tracing::warn!(
                provider = inner.kind.as_str(),
                model = %inner.model,
                status = status_of(&error),
                duration_ms = u64::try_from(started.elapsed().as_millis()).unwrap_or(u64::MAX),
                attempt,
                "llm request failed"
            );
            if attempt >= opts.max_retries || !retryable(&error) {
                return Err(error);
            }
            let wait = retry_after.unwrap_or_else(|| {
                opts.retry_base_delay
                    .saturating_mul(2u32.saturating_pow(attempt))
            });
            if wait > opts.max_retry_wait {
                return Err(error);
            }
            tokio::time::sleep(wait).await;
            attempt += 1;
        }
    }

    /// A single HTTP exchange: no retries, body bounded.
    async fn once(
        &self,
        body: Option<&[u8]>,
        url: &str,
        headers: &HeaderMap,
        query: &[(&str, &str)],
    ) -> Result<Raw> {
        let inner = &*self.inner;
        let mut target = reqwest::Url::parse(url).map_err(|_| Error::InvalidEndpoint {
            reason: "the base URL is not a valid URL".to_owned(),
        })?;
        if !query.is_empty() {
            target.query_pairs_mut().extend_pairs(query);
        }
        let request = match body {
            Some(bytes) => inner
                .http
                .post(target)
                .header(reqwest::header::CONTENT_TYPE, "application/json")
                .body(bytes.to_vec()),
            None => inner.http.get(target),
        };
        let request = request.headers(headers.clone());
        let mut response = request.send().await.map_err(|e| map_transport(&e))?;
        let status = response.status().as_u16();
        let retry_after = parse_retry_after(response.headers());
        // D4986: an error body is only read for its message; one over the
        // small cap is cut, so the status (and the retry) is never lost.
        let success = (200..300).contains(&status);
        let limit = if success {
            inner.options.max_body
        } else {
            MAX_ERROR_BODY
        };
        if success
            && response
                .content_length()
                .is_some_and(|len| len > u64::try_from(limit).unwrap_or(u64::MAX))
        {
            return Err(Error::ResponseTooLarge { limit });
        }
        let mut data: Vec<u8> = Vec::new();
        while let Some(chunk) = response.chunk().await.map_err(|e| map_transport(&e))? {
            if data.len().saturating_add(chunk.len()) > limit {
                if success {
                    return Err(Error::ResponseTooLarge { limit });
                }
                // Cut error body: the message is dropped, the rest discarded.
                data.clear();
                break;
            }
            data.extend_from_slice(&chunk);
        }
        Ok(Raw {
            status,
            retry_after,
            body: data,
        })
    }

    fn http_error(&self, raw: &Raw) -> Error {
        let extract = match self.inner.kind {
            ProviderKind::Anthropic => anthropic::error_message,
            ProviderKind::OpenAiCompatible | ProviderKind::Ollama => openai::error_message,
        };
        let mut message = serde_json::from_slice::<Value>(&raw.body)
            .ok()
            .and_then(|v| extract(&v))
            .unwrap_or_default();
        // Some providers echo (part of) the key in their auth errors.
        if let Some(key) = self.inner.key.as_ref().filter(|k| !k.is_empty()) {
            // Both the raw and the trimmed value (D4981).
            message = message.replace(key.expose(), "***");
            message = message.replace(key.expose().trim(), "***");
        }
        Error::Http {
            status: raw.status,
            kind: HttpErrorKind::from_status(raw.status, raw.retry_after),
            message: clip(&message, MAX_MESSAGE_CHARS),
        }
    }
}

fn secret_header(text: &str) -> Result<HeaderValue> {
    let mut value = HeaderValue::from_str(text).map_err(|_| Error::InvalidEndpoint {
        reason: "the API key contains characters that cannot be sent".to_owned(),
    })?;
    // Keeps the value out of any `Debug` output of the request.
    value.set_sensitive(true);
    Ok(value)
}

fn parse_json(bytes: &[u8]) -> Result<Value> {
    serde_json::from_slice(bytes).map_err(|_| Error::InvalidResponse {
        reason: "the body is not valid JSON".to_owned(),
    })
}

/// `retry-after` in seconds, at most 24 h (an HTTP date is ignored).
fn parse_retry_after(headers: &HeaderMap) -> Option<Duration> {
    let text = headers
        .get(reqwest::header::RETRY_AFTER)?
        .to_str()
        .ok()?
        .trim();
    if let Ok(secs) = text.parse::<u64>() {
        return Some(Duration::from_secs(secs));
    }
    let secs = text.parse::<f64>().ok()?;
    // Finite and positive but above the cap: a "too long" wait, clamped, so the
    // caller does not retry (D4987). NaN, negative, infinite: no value.
    if !secs.is_finite() || secs < 0.0 {
        return None;
    }
    Some(Duration::from_secs_f64(secs.min(MAX_RETRY_AFTER_SECS)))
}

/// Whether the system proxy (`HTTP_PROXY`, ...) may be used for this base URL:
/// only for `https` (end-to-end TLS); never for plain `http` (D4984).
fn use_system_proxy(base: &str) -> bool {
    base.get(..8)
        .is_some_and(|p| p.eq_ignore_ascii_case("https://"))
}

/// 408, 409, 429, 5xx (529 included) and connection failures (D4927).
fn retryable(error: &Error) -> bool {
    match error {
        Error::Connect { .. } => true,
        Error::Http { status, .. } => matches!(status, 408 | 409 | 429 | 500..=599),
        _ => false,
    }
}

fn status_of(error: &Error) -> u16 {
    match error {
        Error::Http { status, .. } => *status,
        _ => 0,
    }
}

fn map_transport(error: &reqwest::Error) -> Error {
    if error.is_timeout() {
        Error::Timeout
    } else if error.is_body() || error.is_decode() {
        Error::InvalidResponse {
            reason: "the response was interrupted".to_owned(),
        }
    } else {
        Error::Connect {
            reason: describe(error),
        }
    }
}

/// A short description with no URL and no header.
fn describe(error: &reqwest::Error) -> String {
    if error.is_connect() {
        "connection failed".to_owned()
    } else if error.is_builder() {
        "the HTTP client could not be built".to_owned()
    } else if error.is_request() {
        "request failed".to_owned()
    } else {
        "i/o error".to_owned()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn retry_header(value: &str) -> Option<Duration> {
        let mut headers = HeaderMap::new();
        headers.insert(
            reqwest::header::RETRY_AFTER,
            HeaderValue::from_str(value).expect("header"),
        );
        parse_retry_after(&headers)
    }

    #[test]
    fn retry_after_clamps_large_finite_values_and_rejects_the_rest() {
        let cap = Some(Duration::from_hours(24));
        assert_eq!(retry_header("100000.5"), cap);
        assert_eq!(retry_header("1e9"), cap);
        assert_eq!(retry_header("1.5"), Some(Duration::from_millis(1500)));
        for bad in ["-1", "-0.5", "NaN", "inf", "soon", ""] {
            assert_eq!(retry_header(bad), None, "{bad:?}");
        }
    }

    #[test]
    fn system_proxy_is_used_only_for_https() {
        assert!(use_system_proxy("https://api.example.com"));
        assert!(use_system_proxy("HTTPS://api.example.com"));
        assert!(!use_system_proxy("http://localhost:11434"));
        assert!(!use_system_proxy("http://192.168.0.2:1234/v1"));
        assert!(!use_system_proxy(""));
    }
}
