//! The host side of the live mode (spec M10-2 section 4.1, slice d).
//!
//! `mychess-app` decides *when* the mode is on; opening the socket is the
//! front-end's work, because the HTTP server and the session token must not
//! reach the controller (D5180). This module owns both: the [`LiveHub`] the
//! window calls arrive through, and the [`LiveServer`] that is listening.
//!
//! The token never enters `AppState`, a `Message` or an `Effect`: it stays in
//! [`LiveHost`], and the only way out is the clipboard, which the user asks
//! for in the dialog.

use std::sync::{Arc, Mutex};

use mychess_app::Message as AppMessage;
use mychess_app::live::{LiveHub, LiveMessage};
use mychess_mcp_server::live::{LiveOptions, LiveServer};
use mychess_mcp_server::{Config, MyChessServer, Options};

/// The server of the session, shared with the task that starts and stops it.
type ServerSlot = Arc<Mutex<Option<LiveServer>>>;

/// What the window keeps for the live mode while it is on.
#[derive(Debug, Default)]
pub struct LiveHost {
    /// The hub of this session. A hub that was cancelled refuses every later
    /// call, so turning the mode on again makes a new one.
    hub: Option<LiveHub>,
    /// The listening server, `None` while it starts, after it stopped, and
    /// when the mode is off.
    server: ServerSlot,
}

impl LiveHost {
    /// The hub of the session, for the subscription that pumps the calls.
    pub(crate) fn hub(&self) -> Option<&LiveHub> {
        self.hub.as_ref()
    }

    /// Starts a session: a fresh hub, which the task hands to the server.
    fn begin(&mut self) -> (LiveHub, ServerSlot) {
        let hub = LiveHub::new();
        self.hub = Some(hub.clone());
        (hub, Arc::clone(&self.server))
    }

    /// Ends the session as far as the window is concerned; the task that
    /// follows closes the sockets.
    fn end(&mut self) -> (Option<LiveHub>, ServerSlot) {
        (self.hub.take(), Arc::clone(&self.server))
    }

    /// Runs `with` over the text of the token, while there is a server. The
    /// closure is the only place the secret is readable, and nothing here
    /// returns it.
    pub(crate) fn with_token<T>(&self, with: impl FnOnce(&str) -> T) -> Option<T> {
        let server = self.server.lock().ok()?;
        server.as_ref().map(|server| with(server.token().expose()))
    }

    /// The endpoint of the server that is listening.
    pub(crate) fn url(&self) -> Option<String> {
        let server = self.server.lock().ok()?;
        server.as_ref().map(|server| server.url().to_owned())
    }
}

/// Opens the socket and starts serving the window, then reports what
/// happened as a [`LiveMessage`].
///
/// The whole of `mychess-mcp-server` runs here exactly as it does on stdio:
/// the same catalogue, the same sandbox, the same online lock, plus the
/// `window` group that reaches this window through the hub.
async fn start(
    hub: LiveHub,
    slot: ServerSlot,
    port: u16,
    allowed_origins: Vec<String>,
) -> AppMessage {
    // Resolving the configuration looks at the folders of the user: a
    // handful of `stat` calls, which run here (a task) and never in
    // `update`. The window serves what the stdio binary would serve with no
    // arguments, plus the `window` group (D5186).
    let config = Config::from_options(&Options::default());
    let options = LiveOptions {
        port,
        allowed_origins,
        config_dir: config.config_dir.clone(),
    };
    let server = MyChessServer::with_window(&config, Arc::new(hub));
    match LiveServer::start(server, &options).await {
        Ok(server) => {
            let started = LiveMessage::Started {
                url: server.url().to_owned(),
                port: server.port(),
            };
            // The lock is released before any `await`, so the future stays
            // `Send`: a poisoned slot gives the server back to be closed.
            let rejected = match slot.lock() {
                Ok(mut slot) => {
                    *slot = Some(server);
                    None
                }
                Err(_) => Some(server),
            };
            match rejected {
                None => AppMessage::Live(started),
                Some(server) => {
                    server.stop().await;
                    failed("the live mode lost its place to keep the server")
                }
            }
        }
        // The reason is shown in the dialog as it is; `LiveError` never
        // carries the token.
        Err(error) => failed(error.to_string()),
    }
}

/// Answers `cancelled` to the calls that are waiting, closes the sockets and
/// deletes the presentation file.
async fn stop(hub: Option<LiveHub>, slot: ServerSlot) -> AppMessage {
    if let Some(hub) = hub {
        hub.cancel_all();
    }
    let server = match slot.lock() {
        Ok(mut slot) => slot.take(),
        Err(_) => None,
    };
    if let Some(server) = server {
        server.stop().await;
    }
    AppMessage::Live(LiveMessage::Stopped)
}

fn failed(reason: impl Into<String>) -> AppMessage {
    AppMessage::Live(LiveMessage::StartFailed(reason.into()))
}

impl super::Shell {
    /// Runs [`Effect::StartLiveServer`](mychess_app::Effect::StartLiveServer).
    pub(super) fn start_live_server(
        &mut self,
        port: u16,
        allowed_origins: Vec<String>,
    ) -> iced::Task<super::Message> {
        let (hub, slot) = self.live.begin();
        iced::Task::perform(start(hub, slot, port, allowed_origins), super::Message::App)
    }

    /// Runs [`Effect::StopLiveServer`](mychess_app::Effect::StopLiveServer).
    pub(super) fn stop_live_server(&mut self) -> iced::Task<super::Message> {
        let (hub, slot) = self.live.end();
        iced::Task::perform(stop(hub, slot), super::Message::App)
    }
}
