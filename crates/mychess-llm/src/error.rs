//! Errors of the LLM client. None of them carries the API key or a whole
//! response body (D4925).

use std::time::Duration;

/// Result alias of the crate.
pub type Result<T, E = Error> = std::result::Result<T, E>;

/// Longest provider message kept in [`Error::Http`], in characters.
pub const MAX_MESSAGE_CHARS: usize = 500;

/// Class of an HTTP failure, for the panel to word it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HttpErrorKind {
    /// 401: missing or wrong key.
    Auth,
    /// 403: the key may not use the model or the feature.
    Permission,
    /// 404: wrong base URL or unknown model.
    NotFound,
    /// 429: too many requests; the `retry-after` header, when present.
    RateLimited {
        /// How long the provider asked to wait.
        retry_after: Option<Duration>,
    },
    /// 529: the provider is overloaded.
    Overloaded,
    /// 400, 413 or 422: the request was refused as malformed.
    BadRequest,
    /// Any other 5xx.
    Server,
    /// Any other non-success status (including redirects, which are not
    /// followed so the key never goes to another host).
    Other,
}

impl HttpErrorKind {
    /// Classifies a status code (without the `retry-after` header).
    #[must_use]
    pub fn from_status(status: u16, retry_after: Option<Duration>) -> Self {
        match status {
            401 => Self::Auth,
            403 => Self::Permission,
            404 => Self::NotFound,
            429 => Self::RateLimited { retry_after },
            529 => Self::Overloaded,
            400 | 413 | 422 => Self::BadRequest,
            500..=599 => Self::Server,
            _ => Self::Other,
        }
    }
}

/// Failure of a call to a provider.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum Error {
    /// The endpoint configuration is unusable (bad URL, key that cannot be a
    /// header, ...).
    #[error("invalid endpoint: {reason}")]
    InvalidEndpoint {
        /// What is wrong (never contains the key).
        reason: String,
    },
    /// An API key is set and the URL is plain `http` to a non-loopback host
    /// (D4925). Raised before any connection.
    #[error("refusing to send the API key over an unencrypted connection to a non-local host")]
    InsecureKeyTransport,
    /// The request could not be built (for example an assistant turn whose
    /// `native` message is not an assistant message, or no model chosen).
    #[error("invalid request: {reason}")]
    InvalidRequest {
        /// What is wrong.
        reason: String,
    },
    /// Could not connect (after the retries).
    #[error("could not connect to the provider: {reason}")]
    Connect {
        /// Short description without URL.
        reason: String,
    },
    /// The whole-request time limit expired.
    #[error("the provider did not answer in time")]
    Timeout,
    /// The provider answered with an error status.
    #[error("provider error (HTTP {status}): {message}")]
    Http {
        /// Status code.
        status: u16,
        /// Class of the error.
        kind: HttpErrorKind,
        /// The provider's own message (`error.message`), at most
        /// [`MAX_MESSAGE_CHARS`] characters; may be empty.
        message: String,
    },
    /// The answer was not what the adapter expects.
    #[error("unexpected response from the provider: {reason}")]
    InvalidResponse {
        /// What is wrong (no body excerpt).
        reason: String,
    },
    /// The response body is larger than `ClientOptions::max_body`.
    #[error("the response is larger than {limit} bytes")]
    ResponseTooLarge {
        /// The limit that was exceeded.
        limit: usize,
    },
}

pub(crate) fn invalid_response(reason: impl Into<String>) -> Error {
    Error::InvalidResponse {
        reason: reason.into(),
    }
}

pub(crate) fn invalid_request(reason: impl Into<String>) -> Error {
    Error::InvalidRequest {
        reason: reason.into(),
    }
}

/// Cuts `text` to `max` characters.
pub(crate) fn clip(text: &str, max: usize) -> String {
    text.chars().take(max).collect()
}
