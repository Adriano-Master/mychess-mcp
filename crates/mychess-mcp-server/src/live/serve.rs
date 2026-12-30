//! The local HTTP transport of the live mode (spec M10-2 sections 4.1 and
//! 4.2, D5160).
//!
//! The window hosts the same [`MyChessServer`] the `mychess-mcp` binary
//! serves on stdio, over the Streamable HTTP transport of the MCP, on the
//! loopback address only. The listener is opened by an explicit call: with
//! `[live] enabled = false`, which is the default, nothing here ever runs.
//!
//! What this module owns is the socket, the token and the presentation file.
//! Everything above it (the tools, the sandbox, the online-game lock) is the
//! server's, exactly as on stdio.

use std::convert::Infallible;
use std::net::{Ipv4Addr, Ipv6Addr, SocketAddr};
use std::path::PathBuf;
use std::sync::Arc;

use bytes::Bytes;
use http::{Request, Response};
use http_body_util::combinators::BoxBody;
use http_body_util::{BodyExt, Full};
use hyper::body::Incoming;
use hyper::server::conn::http1;
use hyper_util::rt::TokioIo;
use hyper_util::service::TowerToHyperService;
use rmcp::transport::streamable_http_server::session::local::LocalSessionManager;
use rmcp::transport::streamable_http_server::{StreamableHttpServerConfig, StreamableHttpService};
use tokio::net::TcpListener;
use tokio::sync::watch;
use tokio::task::JoinHandle;

use super::presentation::{Presentation, endpoint_url, remove_presentation, write_presentation};
use super::screen::{Refusal, Screen, screen};
use super::token::LiveToken;
use crate::protocol::MyChessServer;

/// Largest request body the live mode reads, in bytes. The same ceiling the
/// SDK applies on stdio; a body over it is `413` before any parsing.
pub const MAX_REQUEST_BODY_BYTES: usize = 4 << 20;

/// The answer to a request, with the body the SDK and the refusals share.
type LiveResponse = Response<BoxBody<Bytes, Infallible>>;

/// What the host asks the live mode for (the `[live]` preferences).
#[derive(Debug, Clone, Default)]
pub struct LiveOptions {
    /// The port to bind; `0`, the default, lets the system choose.
    pub port: u16,
    /// The browser origins the user allows. Empty refuses every request that
    /// carries an `Origin` at all, which is what an MCP client never does.
    pub allowed_origins: Vec<String>,
    /// Where to write `mcp-live.toml`. `None` writes no presentation file
    /// (the tests, and a host with no configuration folder).
    pub config_dir: Option<PathBuf>,
}

/// Why the live mode could not start.
#[derive(Debug, thiserror::Error)]
#[non_exhaustive]
pub enum LiveError {
    /// The loopback port is taken, or the system refused the socket.
    #[error("could not listen on 127.0.0.1:{port}")]
    Bind {
        /// The port that was asked for (`0` means any).
        port: u16,
        /// What the system said.
        #[source]
        source: std::io::Error,
    },
    /// No token could be made, so there would be nothing to authenticate.
    #[error("could not make the session token")]
    Token(#[source] super::token::RandomFailed),
    /// The presentation file could not be written.
    #[error("could not write {path}")]
    Presentation {
        /// The file that was being written.
        path: PathBuf,
        /// What the system said.
        #[source]
        source: std::io::Error,
    },
    /// A blocking task was dropped before it answered (the runtime is going
    /// down).
    #[error("the live mode was stopped while starting")]
    Interrupted,
}

/// What every connection of one session shares.
struct Shared {
    /// The MCP service of the SDK, adapted to `hyper`.
    mcp: TowerToHyperService<StreamableHttpService<MyChessServer, LocalSessionManager>>,
    /// The token of this session.
    token: LiveToken,
    /// The port that was bound, which the `Host` of a request must name.
    port: u16,
    /// `[live] allowed_origins`.
    allowed_origins: Vec<String>,
}

impl Shared {
    /// Screens a request and, when it passes, hands it to the SDK.
    async fn handle(&self, request: Request<Incoming>) -> LiveResponse {
        let path = request.uri().path().to_owned();
        let method = request.method().clone();
        let screening = screen(
            &method,
            &path,
            request.headers(),
            &Screen {
                token: &self.token,
                port: self.port,
                allowed_origins: &self.allowed_origins,
            },
        );
        if let Err(refusal) = screening {
            // Neither the token nor the body is logged, and the refusal never
            // reaches the session log of the window (spec 4.4).
            tracing::warn!(
                status = refusal.status().as_u16(),
                rule = refusal.rule(),
                "the live MCP mode refused a request at the edge"
            );
            return refused(refusal);
        }
        match hyper::service::Service::call(&self.mcp, request).await {
            Ok(response) => response,
            // The service of the SDK answers `Infallible`.
            Err(never) => match never {},
        }
    }
}

/// The answer to a request the edge refused.
fn refused(refusal: Refusal) -> LiveResponse {
    Response::builder()
        .status(refusal.status())
        .header(http::header::CONTENT_TYPE, "text/plain; charset=utf-8")
        .body(Full::new(Bytes::from_static(refusal.body().as_bytes())).boxed())
        .unwrap_or_else(|_| {
            // Unreachable: the status and the header are constants. An
            // answer is still owed, so the fallback is a bare `500`.
            let mut response = Response::new(Full::new(Bytes::new()).boxed());
            *response.status_mut() = http::StatusCode::INTERNAL_SERVER_ERROR;
            response
        })
}

/// A live mode that is up: the sockets, the token and the presentation file.
///
/// Dropping it stops the accept loops, but [`LiveServer::stop`] is what
/// deletes the presentation file: drop cannot await, and leaving the file
/// behind would hand a client a token that no longer works.
#[derive(Debug)]
pub struct LiveServer {
    url: String,
    port: u16,
    token: LiveToken,
    config_dir: Option<PathBuf>,
    started: String,
    stop: watch::Sender<bool>,
    accepting: Vec<JoinHandle<()>>,
}

impl LiveServer {
    /// Binds the loopback address, starts serving `server` and writes the
    /// presentation file.
    ///
    /// The sockets are `127.0.0.1` and, when the system has it, `[::1]` on
    /// the same port. With `options.port` at `0` the system picks the port,
    /// which [`LiveServer::port`] then reports.
    ///
    /// # Errors
    ///
    /// [`LiveError::Bind`] when the port is taken, [`LiveError::Token`] when
    /// the random source fails and [`LiveError::Presentation`] when the file
    /// cannot be written. Nothing is left listening after an error.
    pub async fn start(
        server: MyChessServer,
        options: &LiveOptions,
    ) -> Result<LiveServer, LiveError> {
        let token = LiveToken::generate().map_err(LiveError::Token)?;
        let address = SocketAddr::from((Ipv4Addr::LOCALHOST, options.port));
        let listener = TcpListener::bind(address)
            .await
            .map_err(|source| LiveError::Bind {
                port: options.port,
                source,
            })?;
        let port = listener
            .local_addr()
            .map_err(|source| LiveError::Bind {
                port: options.port,
                source,
            })?
            .port();
        let mut listeners = vec![listener];
        // IPv6 is a courtesy: a system without it, or with the port already
        // taken in its own space, keeps working over IPv4.
        match TcpListener::bind(SocketAddr::from((Ipv6Addr::LOCALHOST, port))).await {
            Ok(listener) => listeners.push(listener),
            Err(error) => {
                tracing::debug!(%error, port, "the live MCP mode is listening on IPv4 only");
            }
        }

        let shared = Arc::new(Shared {
            mcp: TowerToHyperService::new(StreamableHttpService::new(
                move || Ok(server.clone()),
                Arc::new(LocalSessionManager::default()),
                StreamableHttpServerConfig::default()
                    .with_allowed_hosts(ours(port))
                    .with_allowed_origins(options.allowed_origins.clone())
                    .enforce_origin_validation()
                    .with_max_request_body_bytes(MAX_REQUEST_BODY_BYTES),
            )),
            token: token.clone(),
            port,
            allowed_origins: options.allowed_origins.clone(),
        });

        let (stop, _) = watch::channel(false);
        let accepting: Vec<JoinHandle<()>> = listeners
            .into_iter()
            .map(|listener| {
                let shared = Arc::clone(&shared);
                let stop = stop.subscribe();
                tokio::spawn(accept_loop(listener, shared, stop))
            })
            .collect();

        let live = Presentation::new(port, token.clone());
        let started = live.started.clone();
        if let Some(dir) = options.config_dir.clone() {
            let written = tokio::task::spawn_blocking({
                let dir = dir.clone();
                move || write_presentation(&dir, &live)
            })
            .await;
            let failure = match written {
                Ok(Ok(_)) => None,
                Ok(Err(source)) => Some(LiveError::Presentation {
                    path: super::presentation_path(&dir),
                    source,
                }),
                Err(_) => Some(LiveError::Interrupted),
            };
            if let Some(failure) = failure {
                // Nothing may be left listening after an error: the sockets
                // close before the caller hears about it, so a retry does not
                // meet its own port.
                stop.send_replace(true);
                for task in accepting {
                    task.await.ok();
                }
                return Err(failure);
            }
        }

        tracing::info!(port, "the live MCP mode is listening on loopback");
        Ok(LiveServer {
            url: endpoint_url(port),
            port,
            token,
            config_dir: options.config_dir.clone(),
            started,
            stop,
            accepting,
        })
    }

    /// The endpoint a client is pointed at.
    #[must_use]
    pub fn url(&self) -> &str {
        &self.url
    }

    /// The port that was bound.
    #[must_use]
    pub fn port(&self) -> u16 {
        self.port
    }

    /// The token of this session.
    #[must_use]
    pub fn token(&self) -> &LiveToken {
        &self.token
    }

    /// The presentation of this session, as the file holds it.
    #[must_use]
    pub fn presentation(&self) -> Presentation {
        Presentation {
            url: self.url.clone(),
            token: self.token.clone(),
            pid: std::process::id(),
            started: self.started.clone(),
        }
    }

    /// Closes the sockets and deletes the presentation file.
    ///
    /// Connections that are being served are shut down gracefully, so a
    /// client gets the answer it was waiting for instead of a broken pipe.
    pub async fn stop(self) {
        self.stop.send_replace(true);
        for task in self.accepting {
            // The loops answer the signal at once; a task that is already
            // gone gives `Err`, which is fine.
            task.await.ok();
        }
        if let Some(dir) = self.config_dir {
            tokio::task::spawn_blocking(move || {
                if let Err(error) = remove_presentation(&dir) {
                    tracing::warn!(%error, "could not delete the presentation file");
                }
            })
            .await
            .ok();
        }
        tracing::info!(port = self.port, "the live MCP mode stopped");
    }
}

/// The authorities a request of this server may name in its `Host`.
fn ours(port: u16) -> Vec<String> {
    vec![
        format!("127.0.0.1:{port}"),
        format!("[::1]:{port}"),
        format!("localhost:{port}"),
    ]
}

/// Accepts connections until the stop signal, one task per connection.
async fn accept_loop(listener: TcpListener, shared: Arc<Shared>, mut stop: watch::Receiver<bool>) {
    loop {
        let accepted = tokio::select! {
            accepted = listener.accept() => accepted,
            _ = stop.changed() => break,
        };
        let (stream, peer) = match accepted {
            Ok(accepted) => accepted,
            Err(error) => {
                // A connection that dies between the knock and the accept is
                // ordinary; the loop keeps going.
                tracing::debug!(%error, "the live MCP mode could not accept a connection");
                continue;
            }
        };
        if !peer.ip().is_loopback() {
            // Unreachable while the socket is bound to loopback, but the
            // check is cheap and the invariant is the whole security model.
            tracing::warn!("the live MCP mode dropped a connection from outside loopback");
            continue;
        }
        let shared = Arc::clone(&shared);
        let stop = stop.clone();
        tokio::spawn(serve_connection(stream, shared, stop));
    }
}

/// Serves one connection until it closes or the live mode stops.
async fn serve_connection(
    stream: tokio::net::TcpStream,
    shared: Arc<Shared>,
    mut stop: watch::Receiver<bool>,
) {
    let service = hyper::service::service_fn(move |request: Request<Incoming>| {
        let shared = Arc::clone(&shared);
        async move { Ok::<LiveResponse, Infallible>(shared.handle(request).await) }
    });
    let connection = http1::Builder::new().serve_connection(TokioIo::new(stream), service);
    let mut connection = std::pin::pin!(connection);
    tokio::select! {
        result = connection.as_mut() => {
            if let Err(error) = result {
                tracing::debug!(%error, "a live MCP connection ended");
            }
        }
        _ = stop.changed() => {
            connection.as_mut().graceful_shutdown();
            if let Err(error) = connection.await {
                tracing::debug!(%error, "a live MCP connection ended while stopping");
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::live::ENDPOINT_PATH;

    #[test]
    fn the_host_authorities_carry_the_port() {
        assert_eq!(
            ours(51_234),
            vec![
                "127.0.0.1:51234".to_owned(),
                "[::1]:51234".to_owned(),
                "localhost:51234".to_owned(),
            ]
        );
    }

    #[test]
    fn a_refusal_answers_its_status_and_body() {
        let response = refused(Refusal::Unauthorized);
        assert_eq!(response.status(), http::StatusCode::UNAUTHORIZED);
        let response = refused(Refusal::UnsupportedVersion);
        assert_eq!(response.status(), http::StatusCode::BAD_REQUEST);
    }

    #[test]
    fn the_endpoint_path_is_the_one_of_the_url() {
        assert!(endpoint_url(51_234).ends_with(ENDPOINT_PATH));
    }
}
