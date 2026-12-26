//! Provider kind, endpoint, API key and the presets (D4920, D4921).

use std::fmt;
use std::net::IpAddr;

use reqwest::Url;
use zeroize::Zeroizing;

use crate::error::{Error, Result};

/// Which wire protocol an endpoint speaks.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum ProviderKind {
    /// Anthropic Messages API (`POST {base}/v1/messages`).
    Anthropic,
    /// OpenAI-style chat completions (`POST {base}/chat/completions`): OpenAI,
    /// Ollama, LM Studio, OpenRouter and many others.
    OpenAiCompatible,
    /// The native Ollama API (`POST {base}/api/chat`, D5060).
    Ollama,
}

impl ProviderKind {
    /// Short stable name, used in logs.
    #[must_use]
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Anthropic => "anthropic",
            Self::OpenAiCompatible => "openai-compatible",
            Self::Ollama => "ollama",
        }
    }
}

/// An API key. The memory is wiped on drop; `Debug` and `Display` never show
/// the value (D4920).
#[derive(Clone, PartialEq, Eq)]
pub struct ApiKey(Zeroizing<String>);

impl ApiKey {
    /// Wraps a secret.
    #[must_use]
    pub fn new(secret: impl Into<String>) -> Self {
        Self(Zeroizing::new(secret.into()))
    }

    /// The secret. Only for building the request header.
    #[must_use]
    pub fn expose(&self) -> &str {
        &self.0
    }

    /// Whether the key is empty (an empty key is treated as no key).
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.0.trim().is_empty()
    }
}

impl fmt::Debug for ApiKey {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("ApiKey(***)")
    }
}

impl fmt::Display for ApiKey {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("***")
    }
}

/// Where and how to talk to a provider.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Endpoint {
    /// Wire protocol.
    pub kind: ProviderKind,
    /// Base URL, for example `https://api.anthropic.com` or
    /// `http://localhost:11434/v1`. Validated by [`Endpoint::validate`] (and by
    /// `Client::new`).
    pub base_url: String,
    /// Model identifier sent in every request (may be empty to only list
    /// models).
    pub model: String,
    /// The API key, when the provider needs one.
    pub api_key: Option<ApiKey>,
}

impl Endpoint {
    /// Builds an endpoint (not validated yet).
    #[must_use]
    pub fn new(
        kind: ProviderKind,
        base_url: impl Into<String>,
        model: impl Into<String>,
        api_key: Option<ApiKey>,
    ) -> Self {
        Self {
            kind,
            base_url: base_url.into(),
            model: model.into(),
            api_key,
        }
    }

    /// Checks the base URL and the key transport.
    ///
    /// # Errors
    /// [`Error::InvalidEndpoint`] for a URL that is not `http(s)` with a host,
    /// or that has credentials, a query or a fragment;
    /// [`Error::InsecureKeyTransport`] for a key with `http` to a host that is
    /// not loopback (D4925).
    pub fn validate(&self) -> Result<()> {
        parse_base(&self.base_url, self.has_key()).map(|_| ())
    }

    pub(crate) fn has_key(&self) -> bool {
        self.api_key.as_ref().is_some_and(|k| !k.is_empty())
    }
}

/// Parses and checks a base URL; returns it without the trailing slash.
pub(crate) fn parse_base(text: &str, has_key: bool) -> Result<String> {
    let invalid = |reason: &str| Error::InvalidEndpoint {
        reason: reason.to_owned(),
    };
    let text = text.trim();
    if text.is_empty() {
        return Err(invalid("the base URL is empty"));
    }
    let url = Url::parse(text).map_err(|_| invalid("the base URL is not a valid URL"))?;
    if !matches!(url.scheme(), "http" | "https") {
        return Err(invalid("the base URL must start with http:// or https://"));
    }
    if url.cannot_be_a_base() || url.host_str().is_none() {
        return Err(invalid("the base URL has no host"));
    }
    if !url.username().is_empty() || url.password().is_some() {
        return Err(invalid("the base URL must not contain credentials"));
    }
    if url.query().is_some() || url.fragment().is_some() {
        return Err(invalid("the base URL must not have a query or a fragment"));
    }
    if has_key && url.scheme() == "http" && !is_loopback_host(url.host_str().unwrap_or_default()) {
        return Err(Error::InsecureKeyTransport);
    }
    Ok(url.as_str().trim_end_matches('/').to_owned())
}

/// `localhost`, `127.0.0.0/8` and `::1` (also as IPv4-mapped).
fn is_loopback_host(host: &str) -> bool {
    let host = host.trim_start_matches('[').trim_end_matches(']');
    if host.eq_ignore_ascii_case("localhost") {
        return true;
    }
    match host.parse::<IpAddr>() {
        Ok(IpAddr::V4(ip)) => ip.is_loopback(),
        Ok(IpAddr::V6(ip)) => {
            ip.is_loopback() || ip.to_ipv4_mapped().is_some_and(|v4| v4.is_loopback())
        }
        Err(_) => false,
    }
}

/// Whether a preset needs an API key.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum KeyPolicy {
    /// The provider refuses requests without a key.
    Required,
    /// A key may be set (custom servers).
    Optional,
    /// Local servers: no key.
    None,
}

/// A starting point for an endpoint (D4921). Values are editable defaults.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Preset {
    /// Stable identifier (preferences, key store account).
    pub id: &'static str,
    /// Display name (English; the interface may localize it by `id`).
    pub name: &'static str,
    /// Wire protocol.
    pub kind: ProviderKind,
    /// Initial base URL (empty for the custom preset).
    pub base_url: &'static str,
    /// Initial model (empty except for Anthropic; "List models" fills it).
    pub model: &'static str,
    /// Key requirement.
    pub key: KeyPolicy,
}

impl Preset {
    /// Whether the preset needs a key.
    #[must_use]
    pub fn requires_key(&self) -> bool {
        self.key == KeyPolicy::Required
    }

    /// The initial [`Endpoint`] of the preset.
    #[must_use]
    pub fn endpoint(&self, api_key: Option<ApiKey>) -> Endpoint {
        Endpoint::new(self.kind, self.base_url, self.model, api_key)
    }
}

/// The presets, in display order.
pub const PRESETS: &[Preset] = &[
    Preset {
        id: "anthropic",
        name: "Anthropic",
        kind: ProviderKind::Anthropic,
        base_url: "https://api.anthropic.com",
        model: "claude-opus-5-5",
        key: KeyPolicy::Required,
    },
    Preset {
        id: "ollama",
        name: "Ollama (local)",
        kind: ProviderKind::Ollama,
        base_url: "http://localhost:11434",
        model: "",
        key: KeyPolicy::None,
    },
    Preset {
        id: "lmstudio",
        name: "LM Studio (local)",
        kind: ProviderKind::OpenAiCompatible,
        base_url: "http://localhost:1234/v1",
        model: "",
        key: KeyPolicy::None,
    },
    Preset {
        id: "openai",
        name: "OpenAI",
        kind: ProviderKind::OpenAiCompatible,
        base_url: "https://api.openai.com/v1",
        model: "",
        key: KeyPolicy::Required,
    },
    Preset {
        id: "openrouter",
        name: "OpenRouter",
        kind: ProviderKind::OpenAiCompatible,
        base_url: "https://openrouter.ai/api/v1",
        model: "",
        key: KeyPolicy::Required,
    },
    Preset {
        id: "custom",
        name: "Custom",
        kind: ProviderKind::OpenAiCompatible,
        base_url: "",
        model: "",
        key: KeyPolicy::Optional,
    },
];

/// Finds a preset by its [`Preset::id`].
#[must_use]
pub fn preset(id: &str) -> Option<&'static Preset> {
    PRESETS.iter().find(|p| p.id == id)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn key_debug_and_display_hide_the_value() {
        let key = ApiKey::new("sk-secret-123");
        assert_eq!(format!("{key:?}"), "ApiKey(***)");
        assert_eq!(key.to_string(), "***");
        let endpoint = Endpoint::new(ProviderKind::Anthropic, "https://x.io", "m", Some(key));
        let shown = format!("{endpoint:?} {endpoint:#?}");
        assert!(!shown.contains("sk-secret"));
    }

    #[test]
    fn base_url_checks() {
        let ok = |u: &str, key: bool| parse_base(u, key);
        assert_eq!(
            ok("https://api.anthropic.com/", true).unwrap(),
            "https://api.anthropic.com"
        );
        assert_eq!(
            ok("http://localhost:11434/v1/", true).unwrap(),
            "http://localhost:11434/v1"
        );
        assert!(ok("http://127.0.0.1:8080", true).is_ok());
        assert!(ok("http://127.5.5.5", true).is_ok());
        assert!(ok("http://[::1]:8080", true).is_ok());
        assert!(ok("http://LocalHost", true).is_ok());
        assert_eq!(
            ok("http://192.168.0.5:11434/v1", true),
            Err(Error::InsecureKeyTransport)
        );
        assert_eq!(
            ok("http://example.com", true),
            Err(Error::InsecureKeyTransport)
        );
        assert!(ok("http://192.168.0.5:11434/v1", false).is_ok());
        for bad in [
            "",
            "   ",
            "not a url",
            "ftp://x.io",
            "https://u:p@x.io",
            "https://x.io/?q=1",
            "https://x.io/#f",
            "mailto:a@b.c",
        ] {
            assert!(
                matches!(ok(bad, false), Err(Error::InvalidEndpoint { .. })),
                "{bad}"
            );
        }
    }

    #[test]
    fn empty_key_counts_as_no_key() {
        let e = Endpoint::new(
            ProviderKind::OpenAiCompatible,
            "http://example.com/v1",
            "m",
            Some(ApiKey::new("  ")),
        );
        assert!(e.validate().is_ok());
    }

    #[test]
    fn presets_match_the_spec() {
        assert_eq!(PRESETS.len(), 6);
        let a = preset("anthropic").unwrap();
        assert_eq!(
            (a.kind, a.model, a.requires_key()),
            (ProviderKind::Anthropic, "claude-opus-5-5", true)
        );
        let o = preset("ollama").unwrap();
        assert_eq!(
            (o.kind, o.base_url),
            (ProviderKind::Ollama, "http://localhost:11434")
        );
        assert_eq!(
            preset("lmstudio").unwrap().base_url,
            "http://localhost:1234/v1"
        );
        assert_eq!(
            preset("openrouter").unwrap().base_url,
            "https://openrouter.ai/api/v1"
        );
        assert!(preset("openai").unwrap().requires_key());
        assert_eq!(preset("custom").unwrap().key, KeyPolicy::Optional);
        assert!(preset("nope").is_none());
        for p in PRESETS {
            if !p.base_url.is_empty() {
                assert!(
                    p.endpoint(Some(ApiKey::new("k"))).validate().is_ok(),
                    "{}",
                    p.id
                );
            }
        }
    }
}
