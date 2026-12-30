//! What the controller keeps for the live mode: the window calls it started
//! work for, and which study chapter the window holds (spec M10-2, D5178).

use crate::bases::SlotId;
use crate::error::RequestId;
use crate::llm_tools::window::OpenStudy;

use super::hub::{LiveHub, LiveRequestId};

/// A window call the controller cannot answer yet: it asked the rest of the
/// application for something and answers when that arrives.
#[derive(Debug)]
pub(crate) struct PendingCall {
    /// The hub that is waiting.
    pub hub: LiveHub,
    /// Which call.
    pub id: LiveRequestId,
    /// What it is waiting for.
    pub wait: Wait,
}

/// What a pending window call waits for.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Wait {
    /// `game_open`: the game `number` of the slot is being read, under the
    /// request the bases flow gave it.
    BaseGame {
        /// The request of the read.
        request: RequestId,
        /// The slot it comes from.
        slot: SlotId,
        /// The game number, from 1.
        number: u32,
    },
}

/// The live-mode part of the state of the application.
#[derive(Debug, Default)]
pub struct LiveState {
    pending: Vec<PendingCall>,
    study: Option<(OpenStudy, u64)>,
    dialog_open: bool,
    status: LiveStatus,
    log: std::collections::VecDeque<LiveLogEntry>,
    changes: u64,
    quit_waiting: bool,
}

impl LiveState {
    /// Parks a call that waits for `wait`.
    pub(crate) fn park(&mut self, hub: LiveHub, id: LiveRequestId, wait: Wait) {
        self.pending.push(PendingCall { hub, id, wait });
    }

    /// How many calls are parked (the tests and the session log read it).
    #[must_use]
    pub fn parked(&self) -> usize {
        self.pending.len()
    }

    /// Takes out every parked call that `settled` accepts.
    pub(crate) fn take_settled(
        &mut self,
        mut settled: impl FnMut(&Wait) -> bool,
    ) -> Vec<PendingCall> {
        let mut out = Vec::new();
        let mut index = 0;
        while index < self.pending.len() {
            if settled(&self.pending[index].wait) {
                out.push(self.pending.remove(index));
            } else {
                index += 1;
            }
        }
        out
    }

    /// Records the study chapter the window now holds, together with the
    /// generation of the game it was installed as.
    pub(crate) fn set_study(&mut self, study: OpenStudy, generation: u64) {
        self.study = Some((study, generation));
    }

    /// The study chapter the window holds, if the game is still the one that
    /// was opened: a different game (another study, a database game, a new
    /// game) raises the generation and the answer becomes `None`.
    #[must_use]
    pub fn study(&self, generation: u64) -> Option<&OpenStudy> {
        self.study
            .as_ref()
            .filter(|(_, when)| *when == generation)
            .map(|(study, _)| study)
    }

    /// Whether the dialog of the live mode is open.
    #[must_use]
    pub fn dialog_open(&self) -> bool {
        self.dialog_open
    }

    /// Opens or closes the dialog. Closing it does **not** stop the server:
    /// the mode is turned off by its own switch (D5108).
    pub(crate) fn set_dialog_open(&mut self, open: bool) {
        self.dialog_open = open;
    }

    /// Whether the mode is serving, starting, stopped or failed.
    #[must_use]
    pub fn status(&self) -> &LiveStatus {
        &self.status
    }

    pub(crate) fn set_status(&mut self, status: LiveStatus) {
        self.status = status;
    }

    /// The session log, oldest line first (at most [`MAX_LOG_ENTRIES`]).
    pub fn log(&self) -> impl ExactSizeIterator<Item = &LiveLogEntry> {
        self.log.iter()
    }

    /// How many window calls changed the window in this session: the dialog
    /// and the notice of the front-end watch this number.
    #[must_use]
    pub fn changes(&self) -> u64 {
        self.changes
    }

    /// Writes one line of the log, dropping the oldest when it is full.
    pub(crate) fn record(&mut self, entry: LiveLogEntry) {
        if entry.is_change() {
            self.changes = self.changes.saturating_add(1);
        }
        while self.log.len() >= MAX_LOG_ENTRIES {
            self.log.pop_front();
        }
        self.log.push_back(entry);
    }

    /// Forgets the log and the count: turning the mode off ends the session
    /// (D5109), and the next one starts clean.
    pub(crate) fn clear_session(&mut self) {
        self.log.clear();
        self.changes = 0;
    }

    /// Whether the quit is waiting for the socket to close (D5185).
    #[must_use]
    pub fn quit_waiting(&self) -> bool {
        self.quit_waiting
    }

    pub(crate) fn set_quit_waiting(&mut self, waiting: bool) {
        self.quit_waiting = waiting;
    }
}

/// The text of a log line that says what a call acted on, clipped. The text
/// comes from the client, so it is cut and never interpreted.
pub(crate) fn log_target(text: &str) -> String {
    text.chars().take(MAX_TARGET_CHARS).collect()
}

// ---------------------------------------------------------------------------
// What the window shows about the mode (spec M10-2 section 4.1, slice d)
// ---------------------------------------------------------------------------

/// How many lines of the session log the dialog keeps (spec section 6.3).
/// The oldest line is dropped; a full log never refuses a call.
pub const MAX_LOG_ENTRIES: usize = 200;

/// Longest target text of a log line, in characters.
const MAX_TARGET_CHARS: usize = 80;

/// Whether the live mode is serving, and what the dialog shows about it.
// Not `#[non_exhaustive]`: the front-end draws one line per state, and a
// state added here must break that `match` (spec M10-2, D5181).
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub enum LiveStatus {
    /// No port is open.
    #[default]
    Off,
    /// The front-end is opening the socket.
    Starting,
    /// The server is up.
    On {
        /// The endpoint the client is given (`http://127.0.0.1:<port>/mcp`).
        url: String,
        /// The port it listens on.
        port: u16,
    },
    /// The front-end is closing the socket.
    Stopping,
    /// The last attempt failed; the text comes from the host and is shown as
    /// it is. The token is never part of it.
    Failed(String),
}

impl LiveStatus {
    /// Whether a port is open right now.
    #[must_use]
    pub fn is_on(&self) -> bool {
        matches!(self, LiveStatus::On { .. })
    }

    /// Whether the mode is in the middle of starting or stopping: the switch
    /// of the dialog is disabled while it is.
    #[must_use]
    pub fn is_busy(&self) -> bool {
        matches!(self, LiveStatus::Starting | LiveStatus::Stopping)
    }

    /// The endpoint, while the server is up.
    #[must_use]
    pub fn url(&self) -> Option<&str> {
        match self {
            LiveStatus::On { url, .. } => Some(url),
            _ => None,
        }
    }
}

/// One line of the session log (D5123): what the model did to the window, with
/// no conversation and no tool result in it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LiveLogEntry {
    /// When it happened, as RFC 3339 in UTC.
    pub at: String,
    /// The tool that was called.
    pub tool: &'static str,
    /// What it acted on, in a few words (a pane name, a study chapter, a game
    /// number); empty when the call names nothing.
    pub target: String,
    /// The error code the call answered, or `None` when it worked.
    pub refused: Option<&'static str>,
}

impl LiveLogEntry {
    /// Whether the line is a change of the window, which is what lights the
    /// notice: a call that only read, or that was refused, is not.
    #[must_use]
    pub fn is_change(&self) -> bool {
        self.refused.is_none() && self.tool != super::super::llm_tools::window::STATE_NAME
    }
}

/// A remark of the live mode for the status bar (spec M10-2, D5123).
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub enum LiveNotice {
    /// The server is up.
    Started,
    /// The server is down.
    Stopped,
    /// The socket could not be opened; the dialog shows the reason.
    StartFailed,
    /// The model changed the window: the front-end lights the notice and the
    /// line is already in the log.
    WindowChanged,
    /// A window call arrived while an online game is on, and was refused.
    OnlineLock,
    /// The study chapter the window holds was written by the model and read
    /// again (D5114).
    StudyReloaded,
}

impl LiveNotice {
    /// The Fluent key of the message.
    #[must_use]
    pub fn message_key(&self) -> &'static str {
        match self {
            LiveNotice::Started => "live-notice-started",
            LiveNotice::Stopped => "live-notice-stopped",
            LiveNotice::StartFailed => "live-notice-start-failed",
            LiveNotice::WindowChanged => "live-notice-window-changed",
            LiveNotice::OnlineLock => "live-notice-online-lock",
            LiveNotice::StudyReloaded => "live-notice-study-reloaded",
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn entry(tool: &'static str, refused: Option<&'static str>) -> LiveLogEntry {
        LiveLogEntry {
            at: "2026-12-29T10:00:00Z".to_owned(),
            tool,
            target: String::new(),
            refused,
        }
    }

    #[test]
    fn the_log_keeps_the_newest_entries_only() {
        let mut state = LiveState::default();
        for _ in 0..MAX_LOG_ENTRIES + 5 {
            state.record(entry(crate::llm_tools::window::PANE_SHOW_NAME, None));
        }
        state.record(entry(crate::llm_tools::window::STATE_NAME, None));
        assert_eq!(state.log().len(), MAX_LOG_ENTRIES);
        assert_eq!(
            state.log().last().expect("a line").tool,
            crate::llm_tools::window::STATE_NAME,
            "the newest line is the last one"
        );
        assert_eq!(
            state.changes(),
            u64::try_from(MAX_LOG_ENTRIES + 5).expect("fits"),
            "a line that fell off the log is still counted"
        );
    }

    #[test]
    fn only_a_call_that_changed_the_window_counts() {
        let mut state = LiveState::default();
        state.record(entry(crate::llm_tools::window::STATE_NAME, None));
        state.record(entry(
            crate::llm_tools::window::PANE_SHOW_NAME,
            Some("online_lock"),
        ));
        assert_eq!(state.changes(), 0);
        state.record(entry(crate::llm_tools::window::PANE_SHOW_NAME, None));
        assert_eq!(state.changes(), 1);
    }

    #[test]
    fn turning_the_mode_off_forgets_the_session() {
        let mut state = LiveState::default();
        state.record(entry(crate::llm_tools::window::PANE_SHOW_NAME, None));
        state.clear_session();
        assert_eq!(state.log().len(), 0);
        assert_eq!(state.changes(), 0);
    }

    #[test]
    fn the_text_of_a_log_line_is_clipped() {
        let long = "a".repeat(MAX_TARGET_CHARS * 2);
        assert_eq!(log_target(&long).chars().count(), MAX_TARGET_CHARS);
    }

    #[test]
    fn the_status_says_what_the_switch_may_do() {
        assert!(!LiveStatus::Off.is_on() && !LiveStatus::Off.is_busy());
        assert!(LiveStatus::Starting.is_busy());
        assert!(LiveStatus::Stopping.is_busy());
        let on = LiveStatus::On {
            url: "http://127.0.0.1:1/mcp".to_owned(),
            port: 1,
        };
        assert!(on.is_on() && !on.is_busy());
        assert_eq!(on.url(), Some("http://127.0.0.1:1/mcp"));
        assert_eq!(LiveStatus::Failed("no".to_owned()).url(), None);
    }

    #[test]
    fn every_notice_has_a_key_of_its_own() {
        let keys = [
            LiveNotice::Started,
            LiveNotice::Stopped,
            LiveNotice::StartFailed,
            LiveNotice::WindowChanged,
            LiveNotice::OnlineLock,
            LiveNotice::StudyReloaded,
        ]
        .map(|notice| notice.message_key());
        let mut sorted = keys.to_vec();
        sorted.sort_unstable();
        sorted.dedup();
        assert_eq!(sorted.len(), keys.len(), "{keys:?}");
        assert!(keys.iter().all(|key| key.starts_with("live-notice-")));
    }
}
