#![allow(clippy::unwrap_used, clippy::expect_used)]
//! The window of the live mode, slice d (spec M10-2 section 4.1,
//! D5180-D5189): the menu entry, the switch, the session log, the remarks of
//! the status bar and the quit that closes the socket first.
//!
//! The rig is a trimmed copy of the one of slice c: the tools themselves are
//! tested there, and what is checked here is what the window shows about
//! them.

use mychess_app::live::{LiveHub, LiveMessage, LiveNotice, LiveRequests, LiveStatus};
use mychess_app::llm_tools::ErrorCode;
use mychess_app::online::{MarkerInfo, OnlineMessage};
use mychess_app::start::{LayoutMode, StartInfo, StartMessage};
use mychess_app::{
    Action, AppNotice, AppState, Effect, Message, load_preferences, perform, update,
};
use serde_json::{Value, json};

struct Rig {
    app: AppState,
    hub: LiveHub,
    requests: LiveRequests,
    host: Vec<Effect>,
    #[allow(dead_code, reason = "keeps the temporary folder alive")]
    dir: tempfile::TempDir,
}

impl Rig {
    fn new() -> Rig {
        let dir = tempfile::tempdir().expect("tempdir");
        let mut app = AppState::default();
        let info = StartInfo {
            root: Some(dir.path().join("MyChess")),
            mode: LayoutMode::Normal,
            warnings: Vec::new(),
            files: Vec::new(),
            skip_tip: true,
        };
        drop(update(
            &mut app,
            Message::Start(StartMessage::Configure(Box::new(info))),
        ));
        drop(update(
            &mut app,
            Message::PreferencesLoaded(load_preferences("")),
        ));
        let hub = LiveHub::new();
        let requests = hub.requests().expect("the receiver");
        Rig {
            app,
            hub,
            requests,
            host: Vec::new(),
            dir,
        }
    }

    async fn pump(&mut self, message: Message) {
        let mut queue = vec![message];
        while let Some(message) = queue.pop() {
            for effect in update(&mut self.app, message) {
                if effect.runs_on_host() {
                    self.host.push(effect);
                } else if matches!(
                    effect,
                    Effect::ScheduleAutoplayTick { .. } | Effect::QuitDeadline { .. }
                ) {
                    // The deadline is sent by hand where a test wants it.
                } else {
                    queue.push(perform(effect).await);
                }
            }
        }
    }

    /// One window call, from the task that serves the client to the answer.
    async fn call(&mut self, tool: &str, arguments: Value) {
        let hub = self.hub.clone();
        let name = tool.to_owned();
        let waiting = tokio::spawn(async move { hub.call_window(name, arguments).await });
        let message = loop {
            if let Some(message) = self.requests.try_next() {
                break message;
            }
            tokio::task::yield_now().await;
        };
        self.pump(message).await;
        drop(waiting.await.expect("the task of the call"));
    }

    /// Brings the mode up without a real socket, as the host would.
    async fn serve(&mut self) {
        self.pump(Message::Live(LiveMessage::Enable)).await;
        self.pump(Message::Live(LiveMessage::Started {
            url: "http://127.0.0.1:51234/mcp".to_owned(),
            port: 51234,
        }))
        .await;
    }

    fn notice(&self) -> Option<LiveNotice> {
        match self.app.notice.clone() {
            Some(AppNotice::Live(notice)) => Some(notice),
            _ => None,
        }
    }

    fn log(&self) -> Vec<(&'static str, String, Option<&'static str>)> {
        self.app
            .live
            .log()
            .map(|entry| (entry.tool, entry.target.clone(), entry.refused))
            .collect()
    }
}

// ---- the window ----------------------------------------------------------

#[tokio::test]
async fn the_menu_action_opens_the_window_and_the_close_button_shuts_it() {
    let mut rig = Rig::new();
    assert!(!rig.app.live.dialog_open());
    rig.pump(Message::Action(Action::LiveDialog)).await;
    assert!(rig.app.live.dialog_open(), "the menu entry opens it");
    rig.pump(Message::Live(LiveMessage::SetDialogOpen(false)))
        .await;
    assert!(!rig.app.live.dialog_open());
}

#[tokio::test]
async fn closing_the_window_does_not_stop_the_mode() {
    let mut rig = Rig::new();
    rig.serve().await;
    rig.host.clear();
    rig.pump(Message::Live(LiveMessage::SetDialogOpen(false)))
        .await;
    assert!(
        rig.app.live.status().is_on(),
        "the switch is what turns it off"
    );
    assert!(rig.host.is_empty(), "{:?}", rig.host);
}

// ---- the switch ----------------------------------------------------------

#[tokio::test]
async fn turning_the_mode_on_asks_the_host_for_the_socket() {
    let mut rig = Rig::new();
    rig.pump(Message::Live(LiveMessage::Enable)).await;
    assert_eq!(*rig.app.live.status(), LiveStatus::Starting);
    let asked = rig
        .host
        .iter()
        .find_map(|effect| match effect {
            Effect::StartLiveServer {
                port,
                allowed_origins,
            } => Some((*port, allowed_origins.clone())),
            _ => None,
        })
        .expect("the host is asked to open the socket");
    assert_eq!(asked, (0, Vec::new()), "the preferences of a new install");
    assert!(
        rig.app.prefs.live.enabled,
        "the switch writes the preference (D5182)"
    );
    assert!(rig.app.prefs_dirty);
}

#[tokio::test]
async fn a_second_switch_while_it_starts_asks_nothing_more() {
    let mut rig = Rig::new();
    rig.pump(Message::Live(LiveMessage::Enable)).await;
    rig.host.clear();
    rig.pump(Message::Live(LiveMessage::Enable)).await;
    assert!(rig.host.is_empty(), "{:?}", rig.host);
}

#[tokio::test]
async fn the_socket_that_opened_shows_its_address_and_remarks() {
    let mut rig = Rig::new();
    rig.serve().await;
    assert_eq!(
        rig.app.live.status(),
        &LiveStatus::On {
            url: "http://127.0.0.1:51234/mcp".to_owned(),
            port: 51234,
        }
    );
    assert_eq!(rig.notice(), Some(LiveNotice::Started));
}

#[tokio::test]
async fn a_socket_that_could_not_open_shows_the_reason() {
    let mut rig = Rig::new();
    rig.pump(Message::Live(LiveMessage::Enable)).await;
    rig.pump(Message::Live(LiveMessage::StartFailed(
        "could not listen on 127.0.0.1:1".to_owned(),
    )))
    .await;
    assert_eq!(
        rig.app.live.status(),
        &LiveStatus::Failed("could not listen on 127.0.0.1:1".to_owned())
    );
    assert_eq!(rig.notice(), Some(LiveNotice::StartFailed));
    // The switch of a failed attempt only clears the message: nothing is
    // listening, so the host is not asked to close anything.
    rig.host.clear();
    rig.pump(Message::Live(LiveMessage::Disable)).await;
    assert_eq!(*rig.app.live.status(), LiveStatus::Off);
    assert!(rig.host.is_empty(), "{:?}", rig.host);
}

#[tokio::test]
async fn turning_the_mode_off_closes_the_socket_and_ends_the_session() {
    let mut rig = Rig::new();
    rig.serve().await;
    rig.call("window_state", json!({})).await;
    assert_eq!(rig.log().len(), 1);
    rig.host.clear();
    rig.pump(Message::Live(LiveMessage::Disable)).await;
    assert_eq!(*rig.app.live.status(), LiveStatus::Stopping);
    assert!(
        rig.host.iter().any(|e| matches!(e, Effect::StopLiveServer)),
        "{:?}",
        rig.host
    );
    assert!(!rig.app.prefs.live.enabled, "the preference goes with it");
    rig.pump(Message::Live(LiveMessage::Stopped)).await;
    assert_eq!(*rig.app.live.status(), LiveStatus::Off);
    assert_eq!(rig.notice(), Some(LiveNotice::Stopped));
    assert!(rig.log().is_empty(), "the log is of one session (D5109)");
    assert_eq!(rig.app.live.changes(), 0);
}

// ---- the session log and the remark --------------------------------------

#[tokio::test]
async fn a_call_that_changes_the_window_lights_the_remark_and_is_logged() {
    let mut rig = Rig::new();
    rig.serve().await;
    rig.call("pane_show", json!({"pane": "analysis"})).await;
    assert_eq!(rig.notice(), Some(LiveNotice::WindowChanged));
    assert_eq!(rig.app.live.changes(), 1);
    assert_eq!(rig.log(), [("pane_show", "analysis".to_owned(), None)]);
}

#[tokio::test]
async fn reading_the_state_is_logged_but_is_not_a_change() {
    let mut rig = Rig::new();
    rig.serve().await;
    rig.pump(Message::Live(LiveMessage::SetDialogOpen(true)))
        .await;
    rig.app.notice = None;
    rig.call("window_state", json!({})).await;
    assert_eq!(rig.notice(), None, "reading says nothing to the user");
    assert_eq!(rig.app.live.changes(), 0);
    assert_eq!(rig.log(), [("window_state", String::new(), None)]);
}

#[tokio::test]
async fn a_refused_call_records_its_code_and_is_not_a_change() {
    let mut rig = Rig::new();
    rig.serve().await;
    rig.app.notice = None;
    rig.call("study_open", json!({"study_id": "nothing-here"}))
        .await;
    assert_eq!(rig.app.live.changes(), 0);
    let log = rig.log();
    assert_eq!(log.len(), 1, "{log:?}");
    assert_eq!(log[0].0, "study_open");
    assert!(
        log[0].1.contains("nothing-here"),
        "the refusal still names what was asked for (D5184): {log:?}"
    );
    assert!(log[0].2.is_some(), "the code of the refusal is kept");
}

#[tokio::test]
async fn the_online_lock_refuses_the_call_and_remarks() {
    let mut rig = Rig::new();
    rig.serve().await;
    rig.pump(Message::Online(OnlineMessage::MarkerRead(Some(
        MarkerInfo {
            game_id: "abcd1234".to_owned(),
            date: "2026-12-29T10:00:00Z".to_owned(),
        },
    ))))
    .await;
    rig.call("pane_show", json!({"pane": "analysis"})).await;
    assert_eq!(rig.notice(), Some(LiveNotice::OnlineLock));
    assert_eq!(rig.app.live.changes(), 0);
    let log = rig.log();
    assert_eq!(log.len(), 1, "{log:?}");
    assert_eq!(log[0].2, Some(ErrorCode::OnlineLock.as_str()));
}

// ---- closing the window --------------------------------------------------

#[tokio::test]
async fn closing_the_window_closes_the_socket_before_it_exits() {
    let mut rig = Rig::new();
    rig.serve().await;
    rig.host.clear();
    rig.app.notice = None;
    rig.pump(Message::Quit).await;
    assert_eq!(*rig.app.live.status(), LiveStatus::Stopping);
    assert!(rig.app.live.quit_waiting());
    assert!(
        rig.host.iter().any(|e| matches!(e, Effect::StopLiveServer)),
        "{:?}",
        rig.host
    );
    assert!(
        !rig.host.iter().any(|e| matches!(e, Effect::Exit)),
        "the program waits for the socket: {:?}",
        rig.host
    );
    rig.pump(Message::Live(LiveMessage::Stopped)).await;
    assert!(
        rig.host.iter().any(|e| matches!(e, Effect::Exit)),
        "{:?}",
        rig.host
    );
    assert_eq!(rig.notice(), None, "a window that is closing says nothing");
}

#[tokio::test]
async fn a_socket_that_does_not_close_in_time_does_not_hold_the_quit() {
    let mut rig = Rig::new();
    rig.serve().await;
    rig.host.clear();
    rig.pump(Message::Quit).await;
    rig.pump(Message::Bases(mychess_app::BasesMessage::QuitDeadline))
        .await;
    assert_eq!(*rig.app.live.status(), LiveStatus::Off);
    assert!(!rig.app.live.quit_waiting());
    assert!(
        rig.host.iter().any(|e| matches!(e, Effect::Exit)),
        "{:?}",
        rig.host
    );
}
