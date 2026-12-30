//! The hub of the live mode: how a window call crosses the MVU (spec M10-2,
//! D5102 to D5106 and D5173 to D5175).
//!
//! The task that serves one HTTP request calls [`LiveHub::call_window`]. The
//! hub checks the ceilings of section 6.3, parks a one-shot channel under a
//! [`LiveRequestId`] and sends a [`LiveMessage::Call`] to the controller; the
//! controller answers with [`LiveEffect::Answer`], whose [`perform`] delivers
//! the answer to that channel. So `update` never waits for the client and the
//! client never waits for ever: a call that is not answered inside
//! [`WINDOW_DEADLINE`] becomes `timeout`, and one that is still parked when
//! the mode is turned off becomes `cancelled`.
//!
//! Only the id travels in the message (D5104): the one-shot sender stays in
//! the hub, so [`Message`] and [`Effect`](crate::Effect) keep deriving
//! `Clone` and `PartialEq`.

use std::collections::VecDeque;
use std::fmt;
use std::hash::{Hash, Hasher};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::Duration;

use serde_json::Value;
use tokio::sync::{mpsc, oneshot};
use tokio::time::Instant;

use crate::llm_tools::{ErrorCode, ToolError, WindowAnswer, WindowBridge, WindowFuture};
use crate::message::Message;
use crate::shared::SharedGame;
use crate::study::StudyStore;

/// How long a window call waits for `update` before it answers `timeout`
/// (spec section 6.3, D5105).
pub const WINDOW_DEADLINE: Duration = Duration::from_secs(10);

/// How many window calls may be waiting for the controller at the same time
/// (spec section 6.3).
pub const MAX_PENDING_CALLS: usize = 8;

/// How many window calls one minute may hold (spec section 6.3).
pub const MAX_CALLS_PER_MINUTE: usize = 120;

/// The minute the rate ceiling counts over.
const RATE_WINDOW: Duration = Duration::from_secs(60);

/// How many messages wait for the front-end before the hub refuses more: a
/// front-end that stopped reading is a front-end that cannot answer, and the
/// ceilings above keep the queue far shorter than this.
const EVENT_QUEUE: usize = 64;

/// Identifies one window call while it waits for its answer.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct LiveRequestId(u64);

impl fmt::Display for LiveRequestId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}", self.0)
    }
}

/// What the client asked the window to do: a tool of the `window` group and
/// its arguments, exactly as they arrived.
#[derive(Debug, Clone, PartialEq)]
pub struct WindowCall {
    /// The tool name (one of `llm_tools::window::NAMES`).
    pub tool: String,
    /// The arguments, a JSON object.
    pub arguments: Value,
}

/// An event of the live mode.
#[derive(Debug, Clone, PartialEq)]
#[non_exhaustive]
pub enum LiveMessage {
    /// A client asked the window for something; the controller answers with
    /// [`LiveEffect::Answer`] for the same `id`.
    Call {
        /// The hub that is waiting.
        hub: LiveHub,
        /// The call.
        id: LiveRequestId,
        /// What was asked.
        call: WindowCall,
    },
    /// A chapter asked for by `study_open` was read (or could not be):
    /// `update` installs it in the window and answers the call.
    StudyLoaded {
        /// The hub that is waiting.
        hub: LiveHub,
        /// Which call.
        id: LiveRequestId,
        /// What was asked for, for the session log: a refusal has no chapter
        /// to name (spec M10-2, D5184).
        target: String,
        /// The chapter, or why it could not be read.
        loaded: Box<Result<LoadedChapter, ToolError>>,
    },
    /// An answer was delivered (or discarded): nothing to do.
    Ack,
    /// A study was written by a tool of this session: a window holding one of
    /// its chapters reads it again (spec M10-2, D5114).
    StudyWritten {
        /// The study that was written.
        study_id: String,
    },
    /// The chapter the window holds was read again.
    StudyReloaded {
        /// The chapter, or why it could not be read.
        loaded: Box<Result<LoadedChapter, ToolError>>,
    },

    // ---- the window of the user (spec section 4.1, slice d) ----
    /// Opens or closes the dialog of the live mode. Closing it leaves the
    /// server as it is.
    SetDialogOpen(bool),
    /// The user turned the mode on: answers `Effect::StartLiveServer`, which
    /// only the front-end can run.
    Enable,
    /// The user turned the mode off, or the window is closing.
    Disable,
    /// The front-end opened the socket.
    Started {
        /// The endpoint the client is given.
        url: String,
        /// The port it listens on.
        port: u16,
    },
    /// The socket could not be opened; the text is shown in the dialog.
    StartFailed(String),
    /// The front-end closed the socket and answered the pending calls.
    Stopped,
}

/// A chapter of a study, read from the studies folder for `study_open`.
#[derive(Debug, Clone, PartialEq)]
pub struct LoadedChapter {
    /// The study it came from.
    pub study_id: String,
    /// The number of the chapter, from 1.
    pub chapter: u32,
    /// Its name, as `study_get` shows it.
    pub chapter_name: String,
    /// The game of the chapter.
    pub game: SharedGame,
}

/// Something the live mode has to do outside `update`.
#[derive(Debug, Clone, PartialEq)]
#[non_exhaustive]
pub enum LiveEffect {
    /// Delivers the answer of a window call to the task that is waiting for
    /// it; answers [`LiveMessage::Ack`].
    Answer {
        /// The hub that parked the call.
        hub: LiveHub,
        /// Which call.
        id: LiveRequestId,
        /// What to answer.
        answer: WindowAnswer,
    },
    /// Reads again the chapter the window holds, after a tool wrote its
    /// study; answers [`LiveMessage::StudyReloaded`] (spec M10-2, D5114).
    ReloadStudy {
        /// The studies folder of the window.
        studies: PathBuf,
        /// The study to read.
        study_id: String,
        /// The chapter, from 1.
        chapter: u32,
    },
    /// Reads a chapter of a study for `study_open`, off the controller;
    /// answers [`LiveMessage::StudyLoaded`].
    OpenStudy {
        /// The hub that is waiting.
        hub: LiveHub,
        /// Which call.
        id: LiveRequestId,
        /// The studies folder of the window (`<MyChess>/Studies`).
        studies: PathBuf,
        /// The study to read.
        study_id: String,
        /// The chapter, from 1.
        chapter: u32,
    },
}

struct Parked {
    id: LiveRequestId,
    answer: oneshot::Sender<WindowAnswer>,
}

#[derive(Default)]
struct Pending {
    next: u64,
    parked: Vec<Parked>,
    recent: VecDeque<Instant>,
    closed: bool,
}

struct Inner {
    tx: mpsc::Sender<Message>,
    rx: Mutex<Option<mpsc::Receiver<Message>>>,
    pending: Mutex<Pending>,
}

/// The bridge between the tasks that serve the live mode and the controller.
/// Cheap to clone; clones share everything.
#[derive(Clone)]
pub struct LiveHub {
    inner: Arc<Inner>,
}

impl fmt::Debug for LiveHub {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("LiveHub").finish_non_exhaustive()
    }
}

impl PartialEq for LiveHub {
    fn eq(&self, other: &LiveHub) -> bool {
        Arc::ptr_eq(&self.inner, &other.inner)
    }
}

impl Eq for LiveHub {}

impl Hash for LiveHub {
    fn hash<H: Hasher>(&self, state: &mut H) {
        Arc::as_ptr(&self.inner).hash(state);
    }
}

impl Default for LiveHub {
    fn default() -> LiveHub {
        LiveHub::new()
    }
}

fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(PoisonError::into_inner)
}

/// The receiver of the events of the hub, taken once by the front-end.
#[derive(Debug)]
pub struct LiveRequests {
    rx: mpsc::Receiver<Message>,
}

impl LiveRequests {
    /// The next message; `None` when the hub is gone.
    pub async fn next(&mut self) -> Option<Message> {
        self.rx.recv().await
    }

    /// A message already waiting, if any.
    pub fn try_next(&mut self) -> Option<Message> {
        self.rx.try_recv().ok()
    }
}

fn limit_exceeded(message: String, hint: &str) -> ToolError {
    ToolError::new(ErrorCode::LimitExceeded, message).with_hint(hint.to_owned())
}

impl LiveHub {
    /// A hub with nothing parked.
    #[must_use]
    pub fn new() -> LiveHub {
        let (tx, rx) = mpsc::channel(EVENT_QUEUE);
        LiveHub {
            inner: Arc::new(Inner {
                tx,
                rx: Mutex::new(Some(rx)),
                pending: Mutex::new(Pending::default()),
            }),
        }
    }

    /// Takes the receiver of the calls: the first call gets it.
    #[must_use]
    pub fn requests(&self) -> Option<LiveRequests> {
        lock(&self.inner.rx).take().map(|rx| LiveRequests { rx })
    }

    /// How many calls are waiting for the controller.
    #[must_use]
    pub fn pending(&self) -> usize {
        lock(&self.inner.pending).parked.len()
    }

    /// Whether the mode was turned off: every later call answers `cancelled`.
    #[must_use]
    pub fn is_closed(&self) -> bool {
        lock(&self.inner.pending).closed
    }

    /// Parks a call and returns its id and the channel of its answer, or the
    /// error that refuses it (spec section 6.3, D5175).
    fn park(&self) -> Result<(LiveRequestId, oneshot::Receiver<WindowAnswer>), ToolError> {
        let mut pending = lock(&self.inner.pending);
        if pending.closed {
            return Err(cancelled_error());
        }
        let now = Instant::now();
        while pending
            .recent
            .front()
            .is_some_and(|at| now.duration_since(*at) >= RATE_WINDOW)
        {
            pending.recent.pop_front();
        }
        if pending.recent.len() >= MAX_CALLS_PER_MINUTE {
            return Err(limit_exceeded(
                format!(
                    "The window answers at most {MAX_CALLS_PER_MINUTE} calls a minute, and this minute is full."
                ),
                "Wait a few seconds and call again; window_state already reports everything at once.",
            ));
        }
        if pending.parked.len() >= MAX_PENDING_CALLS {
            return Err(limit_exceeded(
                format!(
                    "The window already has {MAX_PENDING_CALLS} calls waiting, which is the limit."
                ),
                "Wait for an answer before asking the window for more.",
            ));
        }
        let id = LiveRequestId(pending.next);
        pending.next = pending.next.wrapping_add(1);
        let (tx, rx) = oneshot::channel();
        pending.parked.push(Parked { id, answer: tx });
        pending.recent.push_back(now);
        Ok((id, rx))
    }

    /// Forgets a parked call, if it is still there.
    fn unpark(&self, id: LiveRequestId) -> Option<oneshot::Sender<WindowAnswer>> {
        let mut pending = lock(&self.inner.pending);
        let at = pending.parked.iter().position(|call| call.id == id)?;
        Some(pending.parked.remove(at).answer)
    }

    /// Runs one window call: it goes to the controller as a
    /// [`LiveMessage::Call`] and the answer comes back by
    /// [`LiveEffect::Answer`].
    ///
    /// Never panics and always answers, with `limit_exceeded` above a ceiling
    /// of section 6.3, `timeout` after [`WINDOW_DEADLINE`], `cancelled` when
    /// the mode is turned off and `window_unavailable` when the window is no
    /// longer reading its messages.
    pub async fn call_window(&self, tool: String, arguments: Value) -> WindowAnswer {
        let (id, answer) = self.park()?;
        let message = Message::Live(LiveMessage::Call {
            hub: self.clone(),
            id,
            call: WindowCall { tool, arguments },
        });
        if self.inner.tx.send(message).await.is_err() {
            self.unpark(id);
            return Err(ToolError::new(
                ErrorCode::WindowUnavailable,
                "The MyChess window is not listening any more.",
            ));
        }
        match tokio::time::timeout(WINDOW_DEADLINE, answer).await {
            Ok(Ok(answer)) => answer,
            // The sender was dropped without an answer: the effect was
            // discarded, which is what turning the mode off does.
            Ok(Err(_)) => Err(cancelled_error()),
            Err(_) => {
                self.unpark(id);
                Err(ToolError::new(
                    ErrorCode::Timeout,
                    format!(
                        "The MyChess window did not answer within {} seconds.",
                        WINDOW_DEADLINE.as_secs()
                    ),
                )
                .with_hint("The window may be busy or waiting for the user; try again."))
            }
        }
    }

    /// Delivers the answer of the call `id`. An answer for a call that is no
    /// longer parked (it timed out, or the mode was turned off) is discarded,
    /// as D5105 asks.
    pub fn answer(&self, id: LiveRequestId, answer: WindowAnswer) {
        let Some(sender) = self.unpark(id) else {
            tracing::debug!(request = %id, "live: answer for a call that is gone");
            return;
        };
        // The receiver is gone when the task that asked went away: nothing
        // to report, the call is over either way.
        sender.send(answer).ok();
    }

    /// Answers `cancelled` to everything that is parked and refuses later
    /// calls: what turning the mode off does (D5106).
    pub fn cancel_all(&self) {
        let parked = {
            let mut pending = lock(&self.inner.pending);
            pending.closed = true;
            std::mem::take(&mut pending.parked)
        };
        for call in parked {
            call.answer.send(Err(cancelled_error())).ok();
        }
    }
}

fn cancelled_error() -> ToolError {
    ToolError::new(
        ErrorCode::Cancelled,
        "The live mode of MyChess was turned off.",
    )
    .with_hint("Ask the user to turn it on again in MyChess.")
}

impl WindowBridge for LiveHub {
    fn call<'a>(&'a self, tool: &'a str, arguments: Value) -> WindowFuture<'a> {
        Box::pin(self.call_window(tool.to_owned(), arguments))
    }

    fn study_written(&self, study_id: &str) {
        // Nothing waits for this: a full queue means the window is busy with
        // the calls themselves, and it reads the study again on the next
        // write anyway.
        let sent = self
            .inner
            .tx
            .try_send(Message::Live(LiveMessage::StudyWritten {
                study_id: study_id.to_owned(),
            }));
        if sent.is_err() {
            tracing::debug!(study = study_id, "live: the reload notice was dropped");
        }
    }
}

/// Reads chapter `chapter` of the study `study_id` of the folder `studies`.
fn read_chapter(studies: &Path, study_id: &str, chapter: u32) -> Result<LoadedChapter, ToolError> {
    let study = StudyStore::new(studies)
        .load(study_id)
        .map_err(crate::llm_tools::study::tool_error)?;
    let index = usize::try_from(chapter.saturating_sub(1)).unwrap_or(usize::MAX);
    let game = study.chapters.get(index).ok_or_else(|| {
        ToolError::new(
            ErrorCode::UnknownChapter,
            format!(
                "The study has {} chapter(s), so there is no chapter {chapter}.",
                study.chapters.len()
            ),
        )
        .with_hint("Call study_get to see the chapters of the study.")
    })?;
    Ok(LoadedChapter {
        study_id: study.id.clone(),
        chapter,
        chapter_name: crate::llm_tools::study::chapter_name(game, chapter),
        game: SharedGame::new(game.clone()),
    })
}

/// Runs one effect of the live mode (the `perform` of the module).
pub(crate) async fn perform(effect: LiveEffect) -> Message {
    match effect {
        LiveEffect::Answer { hub, id, answer } => {
            hub.answer(id, answer);
            Message::Live(LiveMessage::Ack)
        }
        LiveEffect::OpenStudy {
            hub,
            id,
            studies,
            study_id,
            chapter,
        } => {
            let target = format!("{study_id} chapter {chapter}");
            let loaded =
                tokio::task::spawn_blocking(move || read_chapter(&studies, &study_id, chapter))
                    .await
                    .unwrap_or_else(|_| {
                        Err(ToolError::new(
                            ErrorCode::Io,
                            "reading the study of the window failed",
                        ))
                    });
            Message::Live(LiveMessage::StudyLoaded {
                hub,
                id,
                target,
                loaded: Box::new(loaded),
            })
        }
        LiveEffect::ReloadStudy {
            studies,
            study_id,
            chapter,
        } => {
            let loaded =
                tokio::task::spawn_blocking(move || read_chapter(&studies, &study_id, chapter))
                    .await
                    .unwrap_or_else(|_| {
                        Err(ToolError::new(
                            ErrorCode::Io,
                            "reading the study of the window failed",
                        ))
                    });
            Message::Live(LiveMessage::StudyReloaded {
                loaded: Box::new(loaded),
            })
        }
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;
    use crate::llm_tools::ToolOutput;

    #[allow(clippy::unnecessary_wraps)] // the tests pass it where an answer goes
    fn ok(text: &str) -> WindowAnswer {
        Ok(ToolOutput {
            summary: text.to_owned(),
            structured: json!({}),
        })
    }

    fn code(answer: &WindowAnswer) -> ErrorCode {
        match answer {
            Err(error) => error.code(),
            Ok(output) => panic!("expected an error, got {output:?}"),
        }
    }

    /// Takes the call the hub sent to the controller.
    fn taken(requests: &mut LiveRequests) -> (LiveHub, LiveRequestId, WindowCall) {
        match requests.try_next() {
            Some(Message::Live(LiveMessage::Call { hub, id, call })) => (hub, id, call),
            other => panic!("expected a call, got {other:?}"),
        }
    }

    #[tokio::test]
    async fn a_call_reaches_the_controller_and_its_answer_comes_back() {
        let hub = LiveHub::new();
        let mut requests = hub.requests().expect("the receiver");
        let waiting = tokio::spawn({
            let hub = hub.clone();
            async move { hub.call_window("window_state".to_owned(), json!({})).await }
        });
        tokio::task::yield_now().await;
        let (same, id, call) = taken(&mut requests);
        assert_eq!(same, hub, "the hub travels with the call");
        assert_eq!(call.tool, "window_state");
        assert_eq!(hub.pending(), 1);
        perform(LiveEffect::Answer {
            hub: hub.clone(),
            id,
            answer: ok("all good"),
        })
        .await;
        let answer = waiting.await.expect("the task");
        assert_eq!(answer.expect("ok").summary, "all good");
        assert_eq!(hub.pending(), 0);
    }

    #[tokio::test]
    async fn the_receiver_is_taken_once() {
        let hub = LiveHub::new();
        assert!(hub.requests().is_some());
        assert!(hub.requests().is_none());
    }

    #[tokio::test(start_paused = true)]
    async fn a_call_without_an_answer_times_out_and_stops_waiting() {
        let hub = LiveHub::new();
        let mut requests = hub.requests().expect("the receiver");
        let waiting = tokio::spawn({
            let hub = hub.clone();
            async move { hub.call_window("window_state".to_owned(), json!({})).await }
        });
        tokio::task::yield_now().await;
        let (_, _, _) = taken(&mut requests);
        let answer = waiting.await.expect("the task");
        assert_eq!(code(&answer), ErrorCode::Timeout);
        assert!(
            answer
                .unwrap_err()
                .body()
                .message
                .contains(&WINDOW_DEADLINE.as_secs().to_string()),
            "the deadline is in the message"
        );
        assert_eq!(hub.pending(), 0, "the call is no longer parked");
    }

    #[tokio::test]
    async fn an_answer_for_an_unknown_call_is_discarded() {
        let hub = LiveHub::new();
        hub.answer(LiveRequestId(404), ok("nobody asked"));
        assert_eq!(hub.pending(), 0);
    }

    #[tokio::test]
    async fn turning_the_mode_off_answers_cancelled_and_refuses_later_calls() {
        let hub = LiveHub::new();
        let mut requests = hub.requests().expect("the receiver");
        let waiting = tokio::spawn({
            let hub = hub.clone();
            async move { hub.call_window("window_state".to_owned(), json!({})).await }
        });
        tokio::task::yield_now().await;
        let (_, _, _) = taken(&mut requests);
        hub.cancel_all();
        assert_eq!(
            code(&waiting.await.expect("the task")),
            ErrorCode::Cancelled
        );
        assert!(hub.is_closed());
        let later = hub.call_window("window_state".to_owned(), json!({})).await;
        assert_eq!(code(&later), ErrorCode::Cancelled);
    }

    #[tokio::test(start_paused = true)]
    async fn too_many_calls_at_once_are_refused_with_the_limit_in_the_message() {
        let hub = LiveHub::new();
        let mut requests = hub.requests().expect("the receiver");
        let mut tasks = Vec::new();
        for _ in 0..MAX_PENDING_CALLS {
            let hub = hub.clone();
            tasks.push(tokio::spawn(async move {
                hub.call_window("window_state".to_owned(), json!({})).await
            }));
        }
        while hub.pending() < MAX_PENDING_CALLS {
            tokio::task::yield_now().await;
        }
        let refused = hub.call_window("window_state".to_owned(), json!({})).await;
        assert_eq!(code(&refused), ErrorCode::LimitExceeded);
        assert!(
            refused
                .unwrap_err()
                .body()
                .message
                .contains(&MAX_PENDING_CALLS.to_string())
        );
        // Drain so the tasks end instead of waiting for the deadline.
        for _ in 0..MAX_PENDING_CALLS {
            let (_, id, _) = taken(&mut requests);
            hub.answer(id, ok("done"));
        }
        for task in tasks {
            assert!(task.await.expect("the task").is_ok());
        }
    }

    #[tokio::test(start_paused = true)]
    async fn too_many_calls_a_minute_are_refused_until_the_minute_passes() {
        let hub = LiveHub::new();
        let mut requests = hub.requests().expect("the receiver");
        for _ in 0..MAX_CALLS_PER_MINUTE {
            let waiting = tokio::spawn({
                let hub = hub.clone();
                async move { hub.call_window("window_state".to_owned(), json!({})).await }
            });
            tokio::task::yield_now().await;
            let (_, id, _) = taken(&mut requests);
            hub.answer(id, ok("done"));
            waiting.await.expect("the task").expect("ok");
        }
        let refused = hub.call_window("window_state".to_owned(), json!({})).await;
        assert_eq!(code(&refused), ErrorCode::LimitExceeded);
        assert!(
            refused
                .unwrap_err()
                .body()
                .message
                .contains(&MAX_CALLS_PER_MINUTE.to_string())
        );
        tokio::time::advance(RATE_WINDOW).await;
        let waiting = tokio::spawn({
            let hub = hub.clone();
            async move { hub.call_window("window_state".to_owned(), json!({})).await }
        });
        tokio::task::yield_now().await;
        let (_, id, _) = taken(&mut requests);
        hub.answer(id, ok("again"));
        assert_eq!(
            waiting.await.expect("the task").expect("ok").summary,
            "again"
        );
    }

    #[tokio::test]
    async fn a_window_that_stopped_reading_answers_window_unavailable() {
        let hub = LiveHub::new();
        drop(hub.requests().expect("the receiver"));
        let answer = hub.call_window("window_state".to_owned(), json!({})).await;
        assert_eq!(code(&answer), ErrorCode::WindowUnavailable);
        assert_eq!(hub.pending(), 0);
    }

    #[tokio::test]
    async fn the_bridge_runs_the_same_call() {
        let hub = LiveHub::new();
        let mut requests = hub.requests().expect("the receiver");
        let bridge: Arc<dyn WindowBridge> = Arc::new(hub.clone());
        let waiting = tokio::spawn(async move { bridge.call("pane_show", json!({})).await });
        tokio::task::yield_now().await;
        let (_, id, call) = taken(&mut requests);
        assert_eq!(call.tool, "pane_show");
        hub.answer(id, ok("shown"));
        assert_eq!(
            waiting.await.expect("the task").expect("ok").summary,
            "shown"
        );
    }
}
