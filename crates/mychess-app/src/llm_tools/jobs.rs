//! Long jobs and the tools that watch them: `job_status` and `job_cancel`
//! (spec M10-1 section 6.9, D4725, D4726).
//!
//! A job is work that takes longer than a call should: today only
//! `game_review`, which searches every position of a game. The client starts
//! it, gets a `job_id`, and asks for the outcome later — so it works on any
//! client, with no Tasks extension of the protocol (D4725).
//!
//! What the registry guarantees:
//!
//! - **a job outlives the call that created it**: the work runs on its own
//!   task, so a client that drops the request (or times out) does not throw
//!   the search away; only `job_cancel` ends it;
//! - **at most [`MAX_RUNNING`] run at once**, the rest wait as `queued`, so a
//!   model cannot start ten games and swamp the machine;
//! - **the last [`MAX_KEPT`] outcomes stay for [`KEEP_FOR`]**, and older ones
//!   are forgotten, so the registry cannot grow without bound;
//! - jobs live in memory only: a restart forgets them (what a job already
//!   wrote into a study stays, D4725).

use std::collections::VecDeque;
use std::fmt::Write as _;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::Duration;

use mychess_db::CancelToken;
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use tokio::sync::{Semaphore, watch};
use tokio::time::Instant;

use super::catalog::{clip_chars, clip_summary};
use super::error::{ErrorCode, ToolError, ToolErrorBody};

/// Name of `job_status`.
pub const STATUS_NAME: &str = "job_status";
/// Name of `job_cancel`.
pub const CANCEL_NAME: &str = "job_cancel";

/// Description of `job_status` (at most 600 characters).
pub const STATUS_DESCRIPTION: &str = "Ask how a job is going and read its result when it is done. game_review answers with a job_id; this is how you collect it. wait_seconds (0 to 20, default 0) waits for the job to finish before answering, so one call is usually enough: give it the estimated_seconds the job reported, capped at 20, and call again while the state is queued or running. state is queued, running, done, failed or cancelled; result is there only when it is done, and error only when it failed.";

/// Description of `job_cancel` (at most 600 characters).
pub const CANCEL_DESCRIPTION: &str = "Stop a job: the engine search ends and the job becomes cancelled. Use it when the user asks to stop, or when a review is taking longer than it is worth. Cancelling a job that already finished is not an error, it just answers with the state it has. What the job already wrote into a study stays written.";

/// Jobs that may run at the same time; the others wait as `queued` (D4725).
pub const MAX_RUNNING: usize = 2;
/// Outcomes the registry keeps (D4725).
pub const MAX_KEPT: usize = 16;
/// How long a finished job stays readable (D4725).
pub const KEEP_FOR: Duration = Duration::from_mins(30);
/// The longest `job_status` waits before answering (D4725).
pub const MAX_WAIT_SECONDS: u64 = 20;
/// At most this many characters of a job id reach an error message.
const MAX_ECHO_CHARS: usize = 32;

/// How a job stands.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum State {
    /// Waiting for a slot.
    Queued,
    /// Working now.
    Running,
    /// Finished with a result.
    Done,
    /// Stopped by an error.
    Failed,
    /// Stopped by `job_cancel`.
    Cancelled,
}

impl State {
    /// Whether the job will not change state again.
    #[must_use]
    pub fn is_final(self) -> bool {
        matches!(self, State::Done | State::Failed | State::Cancelled)
    }

    fn text(self) -> &'static str {
        match self {
            State::Queued => "queued",
            State::Running => "running",
            State::Done => "done",
            State::Failed => "failed",
            State::Cancelled => "cancelled",
        }
    }
}

/// How far a job has got.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct Progress {
    /// Units finished (positions, for `game_review`).
    pub done: u32,
    /// Units in all; 0 when the job cannot say.
    pub total: u32,
}

/// What the registry holds about one job.
#[derive(Debug, Clone, PartialEq)]
struct Snapshot {
    state: State,
    progress: Progress,
    result: Option<Value>,
    error: Option<ToolError>,
}

impl Snapshot {
    fn queued(total: u32) -> Snapshot {
        Snapshot {
            state: State::Queued,
            progress: Progress { done: 0, total },
            result: None,
            error: None,
        }
    }
}

struct Entry {
    id: String,
    kind: &'static str,
    cancel: CancelToken,
    tx: watch::Sender<Snapshot>,
    /// When the job reached a final state, for [`KEEP_FOR`].
    finished: Mutex<Option<Instant>>,
}

impl Entry {
    fn snapshot(&self) -> Snapshot {
        self.tx.borrow().clone()
    }

    /// Moves the job to a final state, once.
    fn finish(&self, state: State, result: Option<Value>, error: Option<ToolError>) {
        self.tx.send_modify(|snapshot| {
            if snapshot.state.is_final() {
                return;
            }
            snapshot.state = state;
            snapshot.result = result;
            snapshot.error = error;
        });
        if self.snapshot().state.is_final() {
            *lock(&self.finished) = Some(Instant::now());
        }
    }
}

fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(PoisonError::into_inner)
}

/// A handle a running job uses to report progress and to notice a cancel.
#[derive(Clone)]
pub struct JobHandle {
    entry: Arc<Entry>,
}

impl JobHandle {
    /// Reports that `done` units of the work are finished.
    pub fn report(&self, done: u32) {
        self.entry.tx.send_modify(|snapshot| {
            if !snapshot.state.is_final() {
                snapshot.progress.done = done;
            }
        });
    }

    /// Whether `job_cancel` asked the job to stop.
    #[must_use]
    pub fn is_cancelled(&self) -> bool {
        self.entry.cancel.is_cancelled()
    }

    /// The token to hand to work that takes one (`mychess-db` searches).
    #[must_use]
    pub fn token(&self) -> CancelToken {
        self.entry.cancel.clone()
    }
}

/// The jobs of one host, shared by every call (D4725).
///
/// Cloning shares the registry.
#[derive(Clone)]
pub struct Jobs(Arc<Inner>);

struct Inner {
    entries: Mutex<VecDeque<Arc<Entry>>>,
    next: AtomicU64,
    slots: Arc<Semaphore>,
}

impl Default for Jobs {
    fn default() -> Jobs {
        Jobs::new()
    }
}

impl std::fmt::Debug for Jobs {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Jobs")
            .field("count", &lock(&self.0.entries).len())
            .finish()
    }
}

impl Jobs {
    /// An empty registry.
    #[must_use]
    pub fn new() -> Jobs {
        Jobs::with_running(MAX_RUNNING)
    }

    /// A registry that runs at most `running` jobs at a time (tests).
    #[must_use]
    pub fn with_running(running: usize) -> Jobs {
        Jobs(Arc::new(Inner {
            entries: Mutex::new(VecDeque::new()),
            next: AtomicU64::new(1),
            slots: Arc::new(Semaphore::new(running.max(1))),
        }))
    }

    /// Drops the outcomes that are over [`MAX_KEPT`] or older than
    /// [`KEEP_FOR`]. A job that is still queued or running is never dropped.
    fn prune(entries: &mut VecDeque<Arc<Entry>>) {
        let now = Instant::now();
        entries.retain(|entry| {
            let finished = *lock(&entry.finished);
            match finished {
                None => true,
                Some(at) => now.saturating_duration_since(at) < KEEP_FOR,
            }
        });
        // The oldest finished ones go first, so a live job is never lost.
        while entries.len() > MAX_KEPT {
            let Some(index) = entries
                .iter()
                .position(|entry| lock(&entry.finished).is_some())
            else {
                break;
            };
            drop(entries.remove(index));
        }
    }

    /// Starts `work` as a job of kind `kind` over `total` units.
    ///
    /// The future runs on its own task: dropping the call that created the
    /// job does not stop it (D4725). It waits for a free slot first, so at
    /// most [`MAX_RUNNING`] jobs search at a time.
    pub fn start<F, Fut>(&self, kind: &'static str, total: u32, work: F) -> String
    where
        F: FnOnce(JobHandle) -> Fut + Send + 'static,
        Fut: Future<Output = Result<Value, ToolError>> + Send,
    {
        let id = format!("job-{}", self.0.next.fetch_add(1, Ordering::SeqCst));
        let entry = Arc::new(Entry {
            id: id.clone(),
            kind,
            cancel: CancelToken::new(),
            tx: watch::Sender::new(Snapshot::queued(total)),
            finished: Mutex::new(None),
        });
        {
            let mut entries = lock(&self.0.entries);
            entries.push_back(Arc::clone(&entry));
            Jobs::prune(&mut entries);
        }
        let handle = JobHandle {
            entry: Arc::clone(&entry),
        };
        let slots = Arc::clone(&self.0.slots);
        tokio::spawn(async move {
            // The queue: the job stays `queued` until a slot frees up.
            let permit = slots.acquire_owned().await;
            if permit.is_err() {
                entry.finish(
                    State::Failed,
                    None,
                    Some(ToolError::new(
                        ErrorCode::Io,
                        "the job queue is no longer running",
                    )),
                );
                return;
            }
            if handle.is_cancelled() {
                entry.finish(State::Cancelled, None, None);
                return;
            }
            entry.tx.send_modify(|snapshot| {
                if !snapshot.state.is_final() {
                    snapshot.state = State::Running;
                }
            });
            let outcome = work(handle.clone()).await;
            // A cancel during the work wins over whatever it returned.
            if handle.is_cancelled() {
                entry.finish(State::Cancelled, None, None);
                return;
            }
            match outcome {
                Ok(value) => entry.finish(State::Done, Some(value), None),
                Err(error) => entry.finish(State::Failed, None, Some(error)),
            }
        });
        id
    }

    fn entry(&self, id: &str) -> Result<Arc<Entry>, ToolError> {
        let mut entries = lock(&self.0.entries);
        Jobs::prune(&mut entries);
        entries
            .iter()
            .find(|entry| entry.id == id)
            .map(Arc::clone)
            .ok_or_else(|| {
                ToolError::new(
                    ErrorCode::UnknownHandle,
                    format!("There is no job `{}`.", clip_chars(id, MAX_ECHO_CHARS)),
                )
                .with_hint(
                    "A job_id comes from game_review, and an outcome is kept for 30 minutes.",
                )
            })
    }

    /// `job_status`: the state now, after waiting up to `wait_seconds` for
    /// the job to finish.
    ///
    /// # Errors
    ///
    /// `unknown_handle` for an id the registry does not hold (or no longer
    /// holds), `invalid_arguments` for a wait over the ceiling.
    pub async fn status(&self, params: &JobStatusParams) -> Result<JobReport, ToolError> {
        let wait = match params.wait_seconds {
            None => 0,
            Some(seconds) if seconds > MAX_WAIT_SECONDS => {
                return Err(ToolError::new(
                    ErrorCode::InvalidArguments,
                    format!("`wait_seconds` {seconds} is above the limit of {MAX_WAIT_SECONDS}."),
                )
                .with_hint("Wait at most 20 s per call, and call again while it runs."));
            }
            Some(seconds) => seconds,
        };
        let entry = self.entry(&params.job_id)?;
        if wait > 0 && !entry.snapshot().state.is_final() {
            let mut rx = entry.tx.subscribe();
            let deadline = Duration::from_secs(wait);
            let _ = tokio::time::timeout(deadline, async {
                while !rx.borrow_and_update().state.is_final() {
                    if rx.changed().await.is_err() {
                        break;
                    }
                }
            })
            .await;
        }
        Ok(report_of(&entry))
    }

    /// `job_cancel`: asks the job to stop. A job that already finished keeps
    /// the state it has, which is not an error (D4725).
    ///
    /// # Errors
    ///
    /// `unknown_handle` for an id the registry does not hold.
    pub fn cancel(&self, params: &JobCancelParams) -> Result<JobCancelled, ToolError> {
        let entry = self.entry(&params.job_id)?;
        let state = entry.snapshot().state;
        if !state.is_final() {
            entry.cancel.cancel();
            // A queued job has nothing to interrupt: end it here.
            if state == State::Queued {
                entry.finish(State::Cancelled, None, None);
            }
        }
        Ok(JobCancelled {
            job_id: entry.id.clone(),
            state: entry.snapshot().state,
        })
    }

    /// How many jobs the registry holds (tests and `--check`).
    #[must_use]
    pub fn len(&self) -> usize {
        lock(&self.0.entries).len()
    }

    /// Whether the registry holds no job.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }
}

fn report_of(entry: &Entry) -> JobReport {
    let snapshot = entry.snapshot();
    JobReport {
        job_id: entry.id.clone(),
        kind: entry.kind.to_owned(),
        state: snapshot.state,
        progress: snapshot.progress,
        result: snapshot.result,
        error: snapshot.error.map(|error| error.body().clone()),
    }
}

/// Arguments of `job_status`.
#[derive(Debug, Clone, Default, PartialEq, Eq, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct JobStatusParams {
    /// The id `game_review` answered with.
    pub job_id: String,
    /// Wait this many seconds (0 to 20, default 0) for the job to finish
    /// before answering.
    #[serde(default)]
    pub wait_seconds: Option<u64>,
}

/// Arguments of `job_cancel`.
#[derive(Debug, Clone, Default, PartialEq, Eq, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct JobCancelParams {
    /// The id of the job to stop.
    pub job_id: String,
}

/// What `job_status` answers.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct JobReport {
    /// The id of the job.
    pub job_id: String,
    /// What kind of work it is (`game_review`).
    pub kind: String,
    /// How it stands.
    pub state: State,
    /// How far it has got.
    pub progress: Progress,
    /// The outcome, only when the state is `done`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub result: Option<Value>,
    /// Why it stopped, only when the state is `failed`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub error: Option<ToolErrorBody>,
}

impl JobReport {
    /// A short text for clients that ignore `structuredContent`.
    #[must_use]
    pub fn summary(&self) -> String {
        let mut out = format!("Job {} ({}): {}", self.job_id, self.kind, self.state.text());
        if self.progress.total > 0 && !self.state.is_final() {
            let _ = write!(
                out,
                ", {}/{} positions",
                self.progress.done, self.progress.total
            );
        }
        match (&self.error, self.state) {
            (Some(error), _) => {
                let _ = write!(out, ". {}: {}", error.code, error.message);
            }
            (None, State::Done) => out.push_str(". The result is in structuredContent."),
            (None, _) => {}
        }
        clip_summary(out)
    }
}

/// What `job_cancel` answers.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct JobCancelled {
    /// The id of the job.
    pub job_id: String,
    /// The state it is in now.
    pub state: State,
}

impl JobCancelled {
    /// A short text for clients that ignore `structuredContent`.
    #[must_use]
    pub fn summary(&self) -> String {
        clip_summary(format!("Job {} is {}.", self.job_id, self.state.text()))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::llm_tools::MAX_DESCRIPTION_CHARS;

    #[test]
    fn descriptions_fit_the_limit() {
        for text in [STATUS_DESCRIPTION, CANCEL_DESCRIPTION] {
            assert!(
                text.chars().count() <= MAX_DESCRIPTION_CHARS,
                "{} characters",
                text.chars().count()
            );
        }
    }

    #[test]
    fn only_the_final_states_are_final() {
        assert!(!State::Queued.is_final());
        assert!(!State::Running.is_final());
        assert!(State::Done.is_final());
        assert!(State::Failed.is_final());
        assert!(State::Cancelled.is_final());
    }

    #[tokio::test]
    async fn a_job_reports_its_result() {
        let jobs = Jobs::new();
        let id = jobs.start("game_review", 3, |handle| async move {
            handle.report(3);
            Ok(Value::from(7))
        });
        let report = jobs
            .status(&JobStatusParams {
                job_id: id,
                wait_seconds: Some(5),
            })
            .await
            .expect("status");
        assert_eq!(report.state, State::Done);
        assert_eq!(report.result, Some(Value::from(7)));
        assert_eq!(report.progress, Progress { done: 3, total: 3 });
    }

    #[tokio::test]
    async fn an_unknown_job_is_an_unknown_handle() {
        let jobs = Jobs::new();
        let error = jobs
            .status(&JobStatusParams {
                job_id: "job-404".to_owned(),
                wait_seconds: None,
            })
            .await
            .expect_err("unknown");
        assert_eq!(error.code(), ErrorCode::UnknownHandle);
    }

    #[tokio::test]
    async fn a_wait_over_the_ceiling_is_refused() {
        let jobs = Jobs::new();
        let id = jobs.start("game_review", 1, |_| async { Ok(Value::Null) });
        let error = jobs
            .status(&JobStatusParams {
                job_id: id,
                wait_seconds: Some(21),
            })
            .await
            .expect_err("over the ceiling");
        assert_eq!(error.code(), ErrorCode::InvalidArguments);
    }

    #[tokio::test]
    async fn cancelling_a_finished_job_is_not_an_error() {
        let jobs = Jobs::new();
        let id = jobs.start("game_review", 1, |_| async { Ok(Value::Null) });
        let done = jobs
            .status(&JobStatusParams {
                job_id: id.clone(),
                wait_seconds: Some(5),
            })
            .await
            .expect("status");
        assert_eq!(done.state, State::Done);
        let cancelled = jobs
            .cancel(&JobCancelParams { job_id: id })
            .expect("cancel a finished job");
        assert_eq!(cancelled.state, State::Done);
    }

    /// D4725: `job_cancel` reaches the work itself (the engine search sees
    /// the token), and the outcome the work returns afterwards is dropped.
    #[tokio::test]
    async fn cancelling_a_running_job_stops_the_work_and_ends_cancelled() {
        let jobs = Jobs::new();
        let seen = Arc::new(std::sync::atomic::AtomicBool::new(false));
        let flag = Arc::clone(&seen);
        let (started, running) = tokio::sync::oneshot::channel();
        let id = jobs.start("game_review", 2, move |handle| async move {
            let _ = started.send(());
            while !handle.is_cancelled() {
                tokio::task::yield_now().await;
            }
            flag.store(true, Ordering::SeqCst);
            Ok(Value::from(7))
        });
        running.await.expect("the job started");
        let asked = jobs
            .cancel(&JobCancelParams { job_id: id.clone() })
            .expect("cancel");
        assert_eq!(asked.state, State::Running, "it is still stopping");
        let report = jobs
            .status(&JobStatusParams {
                job_id: id,
                wait_seconds: Some(5),
            })
            .await
            .expect("status");
        assert_eq!(report.state, State::Cancelled);
        assert!(report.result.is_none(), "a cancelled job has no result");
        assert!(seen.load(Ordering::SeqCst), "the work saw the cancel");
    }

    #[tokio::test]
    async fn a_failed_job_reports_the_error() {
        let jobs = Jobs::new();
        let id = jobs.start("game_review", 1, |_| async {
            Err(ToolError::new(ErrorCode::EngineFailed, "the engine died"))
        });
        let report = jobs
            .status(&JobStatusParams {
                job_id: id,
                wait_seconds: Some(5),
            })
            .await
            .expect("status");
        assert_eq!(report.state, State::Failed);
        assert_eq!(
            report.error.map(|body| body.code),
            Some(ErrorCode::EngineFailed)
        );
    }
}
