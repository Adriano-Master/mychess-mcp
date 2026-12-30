//! The edge defences of the live mode (spec M10-2 section 4.4, D5112).
//!
//! Every request is screened here before anything else happens: no tool runs,
//! no file is touched and nothing reaches the session log of the window until
//! the token, the `Host`, the `Origin` and the protocol version check out.
//! A refusal is an HTTP status, not a [`ToolError`](mychess_app::llm_tools::ToolError):
//! it never became a tool call.
//!
//! The rules are pure functions of the request head, so every one of them is
//! tested without a socket.

use http::{HeaderMap, Method, StatusCode, header};
use rmcp::model::ProtocolVersion;

use super::token::LiveToken;

/// The header a client sends the negotiated protocol version in.
const PROTOCOL_VERSION_HEADER: &str = "mcp-protocol-version";

/// The header a client sends the session it already opened in. The
/// handshake, and only the handshake, goes without it.
const SESSION_HEADER: &str = "mcp-session-id";

/// The one path the live mode answers on.
pub const ENDPOINT_PATH: &str = "/mcp";

/// Why a request was refused at the edge.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Refusal {
    /// No `Authorization: Bearer <token>`, or the wrong token.
    Unauthorized,
    /// A `Host` that is not this server's loopback authority.
    ForeignHost,
    /// An `Origin` that the preferences do not allow (a page in a browser).
    ForeignOrigin,
    /// No `MCP-Protocol-Version`, or one this server does not know.
    UnsupportedVersion,
    /// A path other than [`ENDPOINT_PATH`].
    UnknownPath,
}

impl Refusal {
    /// The status the client gets.
    pub(crate) fn status(self) -> StatusCode {
        match self {
            Refusal::Unauthorized => StatusCode::UNAUTHORIZED,
            Refusal::ForeignHost | Refusal::ForeignOrigin => StatusCode::FORBIDDEN,
            Refusal::UnsupportedVersion => StatusCode::BAD_REQUEST,
            Refusal::UnknownPath => StatusCode::NOT_FOUND,
        }
    }

    /// The name of the rule, for the log line. Never the value that broke it:
    /// the token must not reach a log, and a `Host` or `Origin` is text from
    /// outside.
    pub(crate) fn rule(self) -> &'static str {
        match self {
            Refusal::Unauthorized => "authorization",
            Refusal::ForeignHost => "host",
            Refusal::ForeignOrigin => "origin",
            Refusal::UnsupportedVersion => "protocol-version",
            Refusal::UnknownPath => "path",
        }
    }

    /// The body the client gets. Empty for the refusals that must not say
    /// what was wrong (D5110: a `401` does not tell a missing token from a
    /// wrong one); a short sentence where the client can act on it.
    pub(crate) fn body(self) -> &'static str {
        match self {
            Refusal::Unauthorized | Refusal::ForeignHost | Refusal::ForeignOrigin => "",
            Refusal::UnsupportedVersion => {
                "Bad Request: every request of the MyChess live mode must carry a supported MCP-Protocol-Version header.\n"
            }
            Refusal::UnknownPath => "Not Found: the MyChess live mode answers on /mcp.\n",
        }
    }
}

/// What a request is screened against: the token of the session, the port it
/// is listening on and the origins the user allowed.
#[derive(Debug)]
pub(crate) struct Screen<'a> {
    /// The token of this session.
    pub(crate) token: &'a LiveToken,
    /// The port the server bound, which the `Host` must name.
    pub(crate) port: u16,
    /// `[live] allowed_origins`; empty refuses every request that carries an
    /// `Origin` at all.
    pub(crate) allowed_origins: &'a [String],
}

/// Screens the head of a request, in the order of the table of spec 4.4.
///
/// The path is checked last on purpose: an unauthenticated prober learns
/// nothing about which paths exist.
pub(crate) fn screen(
    method: &Method,
    path: &str,
    headers: &HeaderMap,
    screen: &Screen<'_>,
) -> Result<(), Refusal> {
    authorized(headers, screen.token)?;
    host_is_ours(headers, screen.port)?;
    origin_is_allowed(headers, screen.allowed_origins)?;
    version_is_supported(method, headers)?;
    if path != ENDPOINT_PATH {
        return Err(Refusal::UnknownPath);
    }
    Ok(())
}

/// `Authorization: Bearer <token>`, compared in constant time (D5110).
fn authorized(headers: &HeaderMap, token: &LiveToken) -> Result<(), Refusal> {
    let value = headers
        .get(header::AUTHORIZATION)
        .and_then(|value| value.to_str().ok())
        .ok_or(Refusal::Unauthorized)?;
    let (scheme, candidate) = value.split_once(' ').ok_or(Refusal::Unauthorized)?;
    if !scheme.eq_ignore_ascii_case("bearer") {
        return Err(Refusal::Unauthorized);
    }
    if token.matches(candidate.trim()) {
        Ok(())
    } else {
        Err(Refusal::Unauthorized)
    }
}

/// The `Host` has to be this server's own loopback authority, port included:
/// that is the defence against a name that resolves to `127.0.0.1` from a
/// page in a browser (DNS rebinding).
fn host_is_ours(headers: &HeaderMap, port: u16) -> Result<(), Refusal> {
    let host = headers
        .get(header::HOST)
        .and_then(|value| value.to_str().ok())
        .ok_or(Refusal::ForeignHost)?;
    let ours = [
        format!("127.0.0.1:{port}"),
        format!("[::1]:{port}"),
        format!("localhost:{port}"),
    ];
    if ours.iter().any(|ours| host.eq_ignore_ascii_case(ours)) {
        Ok(())
    } else {
        Err(Refusal::ForeignHost)
    }
}

/// An `Origin` only comes from a browser. Absent is fine (an MCP client is
/// not a page); present has to be one the user listed.
fn origin_is_allowed(headers: &HeaderMap, allowed: &[String]) -> Result<(), Refusal> {
    let Some(origin) = headers.get(header::ORIGIN) else {
        return Ok(());
    };
    let origin = origin.to_str().map_err(|_| Refusal::ForeignOrigin)?;
    if allowed
        .iter()
        .any(|allowed| allowed.trim().eq_ignore_ascii_case(origin.trim()))
    {
        Ok(())
    } else {
        Err(Refusal::ForeignOrigin)
    }
}

/// `MCP-Protocol-Version`, present and known to the SDK.
///
/// The one request that may go without it is the handshake (D5164): the MCP
/// specification says a client learns the version from the answer of
/// `initialize`, so it cannot have sent it yet. A POST with no session is
/// that handshake. Every other request — the ones that call tools — must
/// carry a version this SDK knows, which is what keeps a form posted by a
/// page in a browser from reaching the server even if it somehow had the
/// token.
fn version_is_supported(method: &Method, headers: &HeaderMap) -> Result<(), Refusal> {
    let Some(version) = headers.get(PROTOCOL_VERSION_HEADER) else {
        let handshake = method == Method::POST && !headers.contains_key(SESSION_HEADER);
        return if handshake {
            Ok(())
        } else {
            Err(Refusal::UnsupportedVersion)
        };
    };
    let version = version.to_str().map_err(|_| Refusal::UnsupportedVersion)?;
    if ProtocolVersion::KNOWN_VERSIONS
        .iter()
        .any(|known| known.as_str() == version)
    {
        Ok(())
    } else {
        Err(Refusal::UnsupportedVersion)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const PORT: u16 = 51_234;

    fn token() -> LiveToken {
        LiveToken::from_text("Zm9vYmFyZm9vYmFyZm9vYmFy")
    }

    /// A head that passes every rule, so each test spoils exactly one thing.
    fn good_headers() -> HeaderMap {
        let mut headers = HeaderMap::new();
        headers.insert(
            header::AUTHORIZATION,
            "Bearer Zm9vYmFyZm9vYmFyZm9vYmFy".parse().expect("value"),
        );
        headers.insert(
            header::HOST,
            format!("127.0.0.1:{PORT}").parse().expect("value"),
        );
        headers.insert(
            PROTOCOL_VERSION_HEADER,
            ProtocolVersion::V_2026_07_28
                .as_str()
                .parse()
                .expect("value"),
        );
        headers
    }

    fn check(headers: &HeaderMap) -> Result<(), Refusal> {
        check_with_origins(headers, &[])
    }

    fn check_with_origins(headers: &HeaderMap, allowed: &[String]) -> Result<(), Refusal> {
        screen(
            &Method::POST,
            ENDPOINT_PATH,
            headers,
            &Screen {
                token: &token(),
                port: PORT,
                allowed_origins: allowed,
            },
        )
    }

    #[test]
    fn a_well_formed_request_passes() {
        assert_eq!(check(&good_headers()), Ok(()));
    }

    #[test]
    fn the_token_is_required_and_must_be_exact() {
        let mut headers = good_headers();
        headers.remove(header::AUTHORIZATION);
        assert_eq!(check(&headers), Err(Refusal::Unauthorized));
        for value in [
            "",
            "Bearer",
            "Bearer ",
            "Bearer wrong",
            "Bearer Zm9vYmFyZm9vYmFyZm9vYmF",
            "Bearer Zm9vYmFyZm9vYmFyZm9vYmFyX",
            "Basic Zm9vYmFyZm9vYmFyZm9vYmFy",
            "Zm9vYmFyZm9vYmFyZm9vYmFy",
        ] {
            headers.insert(header::AUTHORIZATION, value.parse().expect("value"));
            assert_eq!(check(&headers), Err(Refusal::Unauthorized), "{value:?}");
        }
    }

    #[test]
    fn the_scheme_is_read_without_case() {
        let mut headers = good_headers();
        headers.insert(
            header::AUTHORIZATION,
            "bearer Zm9vYmFyZm9vYmFyZm9vYmFy".parse().expect("value"),
        );
        assert_eq!(check(&headers), Ok(()));
    }

    #[test]
    fn only_this_servers_loopback_authority_is_accepted() {
        let mut headers = good_headers();
        headers.remove(header::HOST);
        assert_eq!(check(&headers), Err(Refusal::ForeignHost));
        for host in [
            format!("[::1]:{PORT}"),
            format!("localhost:{PORT}"),
            format!("LOCALHOST:{PORT}"),
        ] {
            headers.insert(header::HOST, host.parse().expect("value"));
            assert_eq!(check(&headers), Ok(()), "{host}");
        }
        for host in [
            "127.0.0.1".to_owned(),
            format!("127.0.0.1:{}", PORT + 1),
            format!("mychess.example.com:{PORT}"),
            format!("127.0.0.1.nip.io:{PORT}"),
            format!("192.168.0.5:{PORT}"),
        ] {
            headers.insert(header::HOST, host.parse().expect("value"));
            assert_eq!(check(&headers), Err(Refusal::ForeignHost), "{host}");
        }
    }

    #[test]
    fn an_origin_is_refused_unless_the_user_listed_it() {
        let mut headers = good_headers();
        headers.insert(
            header::ORIGIN,
            "http://evil.example".parse().expect("value"),
        );
        assert_eq!(check(&headers), Err(Refusal::ForeignOrigin));
        assert_eq!(
            check_with_origins(&headers, &["http://evil.example".to_owned()]),
            Ok(())
        );
        // `null` is what a sandboxed page sends; it is not special here.
        headers.insert(header::ORIGIN, "null".parse().expect("value"));
        assert_eq!(check(&headers), Err(Refusal::ForeignOrigin));
    }

    #[test]
    fn a_request_without_an_origin_passes() {
        let headers = good_headers();
        assert!(!headers.contains_key(header::ORIGIN));
        assert_eq!(check(&headers), Ok(()));
    }

    #[test]
    fn only_the_handshake_may_go_without_the_protocol_version() {
        let mut headers = good_headers();
        headers.remove(PROTOCOL_VERSION_HEADER);
        // A POST with no session is the `initialize` of a client that cannot
        // know the version yet (D5164).
        assert_eq!(check(&headers), Ok(()));
        // Anything else has to carry it: a session already negotiated one...
        let mut with_session = headers.clone();
        with_session.insert(SESSION_HEADER, "abc123".parse().expect("value"));
        assert_eq!(check(&with_session), Err(Refusal::UnsupportedVersion));
        // ...and so do the SSE stream and the end of a session.
        for method in [Method::GET, Method::DELETE] {
            let refused = screen(
                &method,
                ENDPOINT_PATH,
                &headers,
                &Screen {
                    token: &token(),
                    port: PORT,
                    allowed_origins: &[],
                },
            );
            assert_eq!(refused, Err(Refusal::UnsupportedVersion), "{method}");
        }
    }

    #[test]
    fn a_version_the_sdk_does_not_know_is_refused() {
        let mut headers = good_headers();
        for version in ["", "2026-07-28-rc1", "1999-01-01", "nonsense"] {
            headers.insert(PROTOCOL_VERSION_HEADER, version.parse().expect("value"));
            assert_eq!(
                check(&headers),
                Err(Refusal::UnsupportedVersion),
                "{version}"
            );
        }
        for known in ProtocolVersion::KNOWN_VERSIONS {
            headers.insert(
                PROTOCOL_VERSION_HEADER,
                known.as_str().parse().expect("value"),
            );
            assert_eq!(check(&headers), Ok(()), "{}", known.as_str());
        }
    }

    #[test]
    fn another_path_is_not_found_but_only_after_the_token() {
        let good = good_headers();
        let probe = |path: &str, headers: &HeaderMap| {
            screen(
                &Method::POST,
                path,
                headers,
                &Screen {
                    token: &token(),
                    port: PORT,
                    allowed_origins: &[],
                },
            )
        };
        for path in ["/", "/mcp/", "/mcp/sse", "/sse", "/.well-known/mcp"] {
            assert_eq!(probe(path, &good), Err(Refusal::UnknownPath), "{path}");
        }
        // Without the token, an unknown path answers `401`, not `404`: a
        // prober does not get a map of the server.
        let mut headers = good.clone();
        headers.remove(header::AUTHORIZATION);
        assert_eq!(probe("/secret", &headers), Err(Refusal::Unauthorized));
    }

    #[test]
    fn the_statuses_are_the_ones_of_the_table_of_the_spec() {
        assert_eq!(Refusal::Unauthorized.status(), StatusCode::UNAUTHORIZED);
        assert_eq!(Refusal::ForeignHost.status(), StatusCode::FORBIDDEN);
        assert_eq!(Refusal::ForeignOrigin.status(), StatusCode::FORBIDDEN);
        assert_eq!(
            Refusal::UnsupportedVersion.status(),
            StatusCode::BAD_REQUEST
        );
        assert_eq!(Refusal::UnknownPath.status(), StatusCode::NOT_FOUND);
    }

    #[test]
    fn the_refusals_that_must_say_nothing_have_an_empty_body() {
        assert_eq!(Refusal::Unauthorized.body(), "");
        assert_eq!(Refusal::ForeignHost.body(), "");
        assert_eq!(Refusal::ForeignOrigin.body(), "");
        assert_ne!(Refusal::UnsupportedVersion.body(), "");
    }
}
