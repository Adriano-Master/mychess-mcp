//! The failures the assistant shows, worded by the front-end from the
//! variant (never from the provider's text, D4962).

use mychess_llm::{Error, HttpErrorKind};

/// Why a call to the model, a key operation or a connection test failed.
///
/// Nothing here carries the API key. `message` fields hold the provider's own
/// message (at most 500 characters, key redacted by `mychess-llm`) and are
/// only a detail to show below the translated line.
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub enum AssistantError {
    /// 401: the key is missing or wrong.
    Auth {
        /// The provider's message, may be empty.
        message: String,
    },
    /// 403: the key may not use the model or the feature.
    Permission {
        /// The provider's message, may be empty.
        message: String,
    },
    /// 404: wrong address or unknown model.
    NotFound {
        /// The provider's message, may be empty.
        message: String,
    },
    /// 429: too many requests.
    RateLimited {
        /// Seconds the provider asked to wait, when it said.
        retry_after_secs: Option<u64>,
        /// The provider's message, may be empty.
        message: String,
    },
    /// 529: the provider is overloaded.
    Overloaded {
        /// The provider's message, may be empty.
        message: String,
    },
    /// 400, 413 or 422: the request was refused.
    BadRequest {
        /// The provider's message, may be empty.
        message: String,
    },
    /// Another 5xx.
    Server {
        /// The provider's message, may be empty.
        message: String,
    },
    /// Any other status.
    Http {
        /// The status code.
        status: u16,
        /// The provider's message, may be empty.
        message: String,
    },
    /// The server could not be reached.
    Connect,
    /// The server did not answer in time.
    Timeout,
    /// The answer was not what the adapter expects.
    InvalidResponse,
    /// The answer is larger than the limit.
    ResponseTooLarge,
    /// The address is not usable.
    InvalidEndpoint,
    /// A key is set and the address is `http` to a host that is not this
    /// computer (D4925).
    InsecureKeyTransport,
    /// The request could not be built (no model chosen, ...).
    InvalidRequest,
    /// The key store (keychain or file) failed.
    KeyStore,
    /// The text is not usable as an API key.
    InvalidKey,
    /// Something broke inside the application.
    Internal,
}

impl AssistantError {
    /// Translates a client error.
    #[must_use]
    pub fn from_llm(error: &Error) -> AssistantError {
        match error {
            Error::InvalidEndpoint { .. } => AssistantError::InvalidEndpoint,
            Error::InsecureKeyTransport => AssistantError::InsecureKeyTransport,
            Error::InvalidRequest { .. } => AssistantError::InvalidRequest,
            Error::Connect { .. } => AssistantError::Connect,
            Error::Timeout => AssistantError::Timeout,
            Error::Http {
                status,
                kind,
                message,
            } => {
                let message = message.clone();
                match kind {
                    HttpErrorKind::Auth => AssistantError::Auth { message },
                    HttpErrorKind::Permission => AssistantError::Permission { message },
                    HttpErrorKind::NotFound => AssistantError::NotFound { message },
                    HttpErrorKind::RateLimited { retry_after } => AssistantError::RateLimited {
                        retry_after_secs: retry_after.map(|d| d.as_secs().max(1)),
                        message,
                    },
                    HttpErrorKind::Overloaded => AssistantError::Overloaded { message },
                    HttpErrorKind::BadRequest => AssistantError::BadRequest { message },
                    HttpErrorKind::Server => AssistantError::Server { message },
                    HttpErrorKind::Other => AssistantError::Http {
                        status: *status,
                        message,
                    },
                }
            }
            Error::InvalidResponse { .. } => AssistantError::InvalidResponse,
            Error::ResponseTooLarge { .. } => AssistantError::ResponseTooLarge,
        }
    }

    /// The Fluent key of the line (`assistant-error-...`).
    #[must_use]
    pub fn message_key(&self) -> &'static str {
        match self {
            AssistantError::Auth { .. } => "assistant-error-auth",
            AssistantError::Permission { .. } => "assistant-error-permission",
            AssistantError::NotFound { .. } => "assistant-error-not-found",
            AssistantError::RateLimited { .. } => "assistant-error-rate-limited",
            AssistantError::Overloaded { .. } => "assistant-error-overloaded",
            AssistantError::BadRequest { .. } => "assistant-error-bad-request",
            AssistantError::Server { .. } => "assistant-error-server",
            AssistantError::Http { .. } => "assistant-error-http",
            AssistantError::Connect => "assistant-error-connect",
            AssistantError::Timeout => "assistant-error-timeout",
            AssistantError::InvalidResponse => "assistant-error-invalid-response",
            AssistantError::ResponseTooLarge => "assistant-error-too-large",
            AssistantError::InvalidEndpoint => "assistant-error-invalid-endpoint",
            AssistantError::InsecureKeyTransport => "assistant-error-insecure",
            AssistantError::InvalidRequest => "assistant-error-invalid-request",
            AssistantError::KeyStore => "assistant-error-key-store",
            AssistantError::InvalidKey => "assistant-error-invalid-key",
            AssistantError::Internal => "assistant-error-internal",
        }
    }

    /// The provider's own message, when there is one (a detail to show under
    /// the translated line).
    #[must_use]
    pub fn detail(&self) -> Option<&str> {
        match self {
            AssistantError::Auth { message }
            | AssistantError::Permission { message }
            | AssistantError::NotFound { message }
            | AssistantError::RateLimited { message, .. }
            | AssistantError::Overloaded { message }
            | AssistantError::BadRequest { message }
            | AssistantError::Server { message }
            | AssistantError::Http { message, .. } => {
                Some(message.as_str()).filter(|m| !m.is_empty())
            }
            _ => None,
        }
    }
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use super::*;

    #[test]
    fn http_kinds_map_to_variants() {
        let http = |status, kind| Error::Http {
            status,
            kind,
            message: "boom".to_owned(),
        };
        let auth = AssistantError::from_llm(&http(401, HttpErrorKind::Auth));
        assert_eq!(auth.message_key(), "assistant-error-auth");
        assert_eq!(auth.detail(), Some("boom"));
        let limited = AssistantError::from_llm(&http(
            429,
            HttpErrorKind::RateLimited {
                retry_after: Some(Duration::from_millis(100)),
            },
        ));
        assert!(matches!(
            limited,
            AssistantError::RateLimited {
                retry_after_secs: Some(1),
                ..
            }
        ));
        assert_eq!(
            AssistantError::from_llm(&Error::Timeout),
            AssistantError::Timeout
        );
        assert_eq!(AssistantError::Connect.detail(), None);
    }
}
