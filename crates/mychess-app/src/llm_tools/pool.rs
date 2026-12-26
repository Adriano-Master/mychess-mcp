//! The engine pool of the engine tools (spec M10-3 section 11.1, D5001,
//! D5004; M10-1 D4720).
//!
//! One process per engine, started by the first search and ended after
//! [`IDLE_AFTER`] without use, when the pool is dropped, or by
//! [`EnginePool::shutdown`]. At most [`MAX_ALIVE`] engines are alive: to start
//! a third the oldest idle one is ended (when both are searching the call
//! answers `busy`). Searches on the same engine wait their turn in FIFO order
//! (the gate is a `tokio` mutex, which is fair); the wait counts against the
//! deadline of the call.
//!
//! Dropping the future of a search sends `stop` to the engine and leaves the
//! pool usable: the next search first reads the engine's events up to the
//! `bestmove` of the abandoned search (or restarts the engine if it does not
//! answer).
//!
//! No clock but `tokio::time` is read, so tests pause it.

use std::collections::BTreeMap;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::Duration;

use mychess_engine::{
    Bound, Engine, EngineCommand, EngineConfig, EngineError, EngineEvent, EngineEvents,
    OptionValue, SearchId, SearchInfo, SearchRequest,
};
use tokio::time::{Instant, timeout, timeout_at};

use super::error::{ErrorCode, ToolError};
use crate::engines::Launcher;

/// How long an engine may stay unused before it is ended (D4720).
pub const IDLE_AFTER: Duration = Duration::from_mins(5);
/// Most engines alive at once (D4720).
pub const MAX_ALIVE: usize = 2;
/// How long to wait for the `bestmove` that follows a `stop`.
const STOP_WAIT: Duration = Duration::from_secs(3);
/// How long to wait for the `bestmove` of an abandoned search.
const RECOVER_WAIT: Duration = Duration::from_secs(4);
/// The least time a search that already started is given, whatever the queue
/// took.
const MIN_SEARCH_GRACE: Duration = Duration::from_secs(1);

fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(PoisonError::into_inner)
}

/// What to search and until when.
pub(super) struct SearchJob {
    /// The request sent to the engine.
    pub request: SearchRequest,
    /// The number of lines asked for.
    pub multipv: u8,
    /// The number of lines the position can give (`multipv` or the number
    /// of moves it allows, whichever is less).
    pub expected_lines: usize,
    /// When the whole call must end: queue, search and the margin (D5002).
    pub deadline: Instant,
}

/// The raw outcome of a search.
pub(super) struct RawSearch {
    /// The name the engine announced.
    pub engine_name: String,
    /// The last complete set of lines, by line number.
    pub infos: Vec<SearchInfo>,
    /// The search was stopped by the deadline.
    pub partial: bool,
}

/// An engine that is up.
struct Live {
    engine: Engine,
    events: EngineEvents,
    /// A search was sent and its `bestmove` was not read yet.
    pending: bool,
    /// The `MultiPV` last sent.
    multipv: Option<u8>,
    /// The effective configuration the process was started with (D5043).
    fingerprint: String,
}

/// What identifies a started process: program, arguments, directory, options
/// (already capped by the caller) and priority.
fn fingerprint(config: &EngineConfig) -> String {
    format!(
        "{:?}",
        (
            &config.command,
            &config.args,
            &config.working_dir,
            &config.options,
            config.low_priority,
        )
    )
}

impl Live {
    /// Reads what the engine said since the last search. `false` when it is
    /// gone (or did not finish an abandoned search in time).
    async fn refresh(&mut self) -> bool {
        if self.pending {
            let events = &mut self.events;
            let finished = timeout(RECOVER_WAIT, async {
                loop {
                    match events.recv().await {
                        Some(EngineEvent::BestMove(_)) => return true,
                        Some(EngineEvent::Exited(_)) | None => return false,
                        Some(_) => {}
                    }
                }
            })
            .await;
            if finished != Ok(true) {
                return false;
            }
            self.pending = false;
        }
        while let Some(event) = self.events.try_recv() {
            if matches!(event, EngineEvent::Exited(_)) {
                return false;
            }
        }
        true
    }
}

/// One engine of the pool, by lowercase name.
struct Slot {
    key: String,
    /// Held for the whole search; the queue of the engine.
    gate: tokio::sync::Mutex<Option<Live>>,
    /// Whether `gate` holds a live engine (readable without the gate).
    alive: AtomicBool,
    /// A handle to end the engine from outside while it searches.
    handle: Mutex<Option<Engine>>,
    last_used: Mutex<Instant>,
    /// Bumped at every use; an idle timer ends the engine only if it still
    /// matches.
    generation: AtomicU64,
}

impl Slot {
    fn new(key: &str) -> Slot {
        Slot {
            key: key.to_owned(),
            gate: tokio::sync::Mutex::new(None),
            alive: AtomicBool::new(false),
            handle: Mutex::new(None),
            last_used: Mutex::new(Instant::now()),
            generation: AtomicU64::new(0),
        }
    }

    fn touch(&self) {
        *lock(&self.last_used) = Instant::now();
    }

    /// Ends the live engine of `guard` and clears the flags.
    async fn end(&self, guard: &mut Option<Live>) {
        self.alive.store(false, Ordering::SeqCst);
        lock(&self.handle).take();
        if let Some(live) = guard.take() {
            live.engine.shutdown().await;
        }
    }
}

struct Inner {
    launcher: Launcher,
    idle: Duration,
    max_alive: usize,
    slots: Mutex<Vec<Arc<Slot>>>,
    /// Starts are one at a time, so the count of living engines is exact.
    start: tokio::sync::Mutex<()>,
}

/// A set of engine processes shared by the calls of the engine tools. Cheap to
/// clone; the processes end when the last clone is dropped.
#[derive(Clone)]
pub struct EnginePool(Arc<Inner>);

impl std::fmt::Debug for EnginePool {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("EnginePool")
            .field("alive", &self.alive_count())
            .finish_non_exhaustive()
    }
}

impl Default for EnginePool {
    fn default() -> EnginePool {
        EnginePool::new()
    }
}

impl PartialEq for EnginePool {
    fn eq(&self, other: &EnginePool) -> bool {
        Arc::ptr_eq(&self.0, &other.0)
    }
}

impl EnginePool {
    /// A pool that starts real engine processes.
    #[must_use]
    pub fn new() -> EnginePool {
        EnginePool::with_launcher(Arc::new(|config| {
            Box::pin(async move { Engine::start(config).await })
        }))
    }

    /// A pool that starts engines with `launcher` (tests use the scripted
    /// engine of `mychess-engine`).
    #[must_use]
    pub fn with_launcher(launcher: Launcher) -> EnginePool {
        EnginePool::with_settings(launcher, IDLE_AFTER, MAX_ALIVE)
    }

    /// A pool with its own idle time and limit of living engines.
    #[must_use]
    pub fn with_settings(launcher: Launcher, idle: Duration, max_alive: usize) -> EnginePool {
        EnginePool(Arc::new(Inner {
            launcher,
            idle,
            max_alive: max_alive.max(1),
            slots: Mutex::new(Vec::new()),
            start: tokio::sync::Mutex::new(()),
        }))
    }

    /// Whether the engine called `name` (any case) has a live process.
    #[must_use]
    pub fn is_running(&self, name: &str) -> bool {
        let key = name.to_lowercase();
        lock(&self.0.slots)
            .iter()
            .any(|slot| slot.key == key && slot.alive.load(Ordering::SeqCst))
    }

    /// The number of live engine processes.
    #[must_use]
    pub fn alive_count(&self) -> usize {
        lock(&self.0.slots)
            .iter()
            .filter(|slot| slot.alive.load(Ordering::SeqCst))
            .count()
    }

    /// Ends every engine now (a search in progress fails). The pool stays
    /// usable: the next search starts the engine again.
    pub async fn shutdown(&self) {
        let slots: Vec<Arc<Slot>> = lock(&self.0.slots).clone();
        for slot in slots {
            let handle = lock(&slot.handle).take();
            if let Some(engine) = handle {
                engine.shutdown().await;
            }
            // An idle engine is still in the gate; a searching one clears it
            // itself when it sees the engine exit.
            if let Ok(mut guard) = slot.gate.try_lock() {
                slot.end(&mut guard).await;
            }
        }
    }

    fn slot(&self, key: &str) -> Arc<Slot> {
        let mut slots = lock(&self.0.slots);
        if let Some(found) = slots.iter().find(|slot| slot.key == key) {
            return Arc::clone(found);
        }
        let slot = Arc::new(Slot::new(key));
        slots.push(Arc::clone(&slot));
        slot
    }

    /// Searches with the engine `key`, starting it when needed.
    ///
    /// Cancelling (dropping) the future stops the search and keeps the pool
    /// usable.
    pub(super) async fn search(
        &self,
        key: &str,
        config: &EngineConfig,
        job: SearchJob,
    ) -> Result<RawSearch, ToolError> {
        let slot = self.slot(&key.to_lowercase());
        slot.generation.fetch_add(1, Ordering::SeqCst);
        // Dropped after the guard below: arms the idle timer whatever happens.
        let _release = Release {
            slot: Arc::clone(&slot),
            idle: self.0.idle,
        };
        let mut guard = timeout_at(job.deadline, slot.gate.lock())
            .await
            .map_err(|_| {
                ToolError::new(
                    ErrorCode::Busy,
                    "The engine stayed busy with other searches for the whole time of this call.",
                )
                .with_hint("Try again, or ask for a shorter search.")
            })?;
        self.ensure_live(&slot, &mut guard, config).await?;
        let result = run(&slot, &mut guard, job).await;
        slot.touch();
        result
    }

    /// Makes sure `guard` holds a live engine, ending a dead one and starting
    /// another (making room first).
    async fn ensure_live(
        &self,
        slot: &Arc<Slot>,
        guard: &mut Option<Live>,
        config: &EngineConfig,
    ) -> Result<(), ToolError> {
        if let Some(live) = guard.as_mut() {
            // A changed configuration needs another process (D5043).
            if live.fingerprint == fingerprint(config) && live.refresh().await {
                return Ok(());
            }
            slot.end(guard).await;
        }
        let _start = self.0.start.lock().await;
        self.make_room(slot).await?;
        let (engine, events) = (self.0.launcher)(config.clone())
            .await
            .map_err(|error| unavailable(&config.name, &error))?;
        if engine.identity().is_some_and(|i| i.capabilities.wdl) {
            // Best effort: the win/draw/loss is a bonus.
            engine
                .send(EngineCommand::SetOption {
                    name: "UCI_ShowWDL".to_owned(),
                    value: OptionValue::Bool(true),
                })
                .ok();
        }
        *lock(&slot.handle) = Some(engine.clone());
        slot.alive.store(true, Ordering::SeqCst);
        *guard = Some(Live {
            engine,
            events,
            pending: false,
            multipv: None,
            fingerprint: fingerprint(config),
        });
        Ok(())
    }

    /// Ends the oldest idle engine when starting `slot` would exceed the
    /// limit. Never waits for an engine that is searching.
    async fn make_room(&self, slot: &Arc<Slot>) -> Result<(), ToolError> {
        let mut others: Vec<Arc<Slot>> = lock(&self.0.slots)
            .iter()
            .filter(|s| !Arc::ptr_eq(s, slot) && s.alive.load(Ordering::SeqCst))
            .cloned()
            .collect();
        if others.len() < self.0.max_alive {
            return Ok(());
        }
        others.sort_by_key(|s| *lock(&s.last_used));
        for victim in others {
            if let Ok(mut victim_guard) = victim.gate.try_lock() {
                victim.end(&mut victim_guard).await;
                return Ok(());
            }
        }
        Err(ToolError::new(
            ErrorCode::Busy,
            format!(
                "{} engines are searching already, and that is the most that run at once.",
                self.0.max_alive
            ),
        )
        .with_hint("Wait for a search to finish and try again."))
    }
}

/// Arms the idle timer when a call leaves the engine, finished or not.
struct Release {
    slot: Arc<Slot>,
    idle: Duration,
}

impl Drop for Release {
    fn drop(&mut self) {
        let generation = self.slot.generation.fetch_add(1, Ordering::SeqCst) + 1;
        // Outside a runtime (it is shutting down) the engine dies with the
        // pool anyway.
        let Ok(runtime) = tokio::runtime::Handle::try_current() else {
            return;
        };
        let weak = Arc::downgrade(&self.slot);
        // Read now: a task starts polling later than it is spawned.
        let due = Instant::now() + self.idle;
        runtime.spawn(async move {
            tokio::time::sleep_until(due).await;
            let Some(slot) = weak.upgrade() else { return };
            if slot.generation.load(Ordering::SeqCst) != generation {
                return;
            }
            if let Ok(mut guard) = slot.gate.try_lock() {
                slot.end(&mut guard).await;
            }
        });
    }
}

/// Sends `stop` when dropped while armed: the search was abandoned (D5004).
struct StopOnDrop {
    engine: Engine,
    armed: bool,
}

impl Drop for StopOnDrop {
    fn drop(&mut self) {
        if self.armed {
            self.engine.send(EngineCommand::Stop).ok();
        }
    }
}

fn unavailable(name: &str, error: &EngineError) -> ToolError {
    ToolError::new(
        ErrorCode::EngineUnavailable,
        format!("The engine `{name}` could not be started: {error}."),
    )
    .with_hint(
        "Call engine_list to see which engines work, or ask the user to check this one in MyChess.",
    )
}

fn failed(message: impl Into<String>) -> ToolError {
    ToolError::new(ErrorCode::EngineFailed, message)
        .with_hint("The engine was restarted; try again, or use another engine.")
}

/// The lines of the last depth that has all of them.
struct Batch {
    expected: usize,
    depth: u32,
    current: BTreeMap<u8, SearchInfo>,
    complete: Option<Vec<SearchInfo>>,
}

impl Batch {
    fn new(expected: usize) -> Batch {
        Batch {
            expected: expected.max(1),
            depth: 0,
            current: BTreeMap::new(),
            complete: None,
        }
    }

    fn add(&mut self, info: SearchInfo) {
        let exact = matches!(info.score, Some((_, Bound::Exact)));
        if !exact || info.pv.is_empty() || info.multipv == 0 {
            return;
        }
        let depth = info.depth.unwrap_or(0);
        if depth < self.depth {
            return;
        }
        if depth > self.depth {
            self.depth = depth;
            self.current.clear();
        }
        self.current.insert(info.multipv, info);
        if self.current.len() >= self.expected {
            self.complete = Some(self.current.values().cloned().collect());
        }
    }

    fn lines(self) -> Vec<SearchInfo> {
        self.complete
            .unwrap_or_else(|| self.current.into_values().collect())
    }
}

/// Drops the dead engine of `guard` and builds the error.
async fn died(slot: &Slot, guard: &mut Option<Live>, how: &str) -> ToolError {
    slot.end(guard).await;
    failed(format!("The engine stopped {how}."))
}

#[allow(clippy::too_many_lines)] // one linear protocol exchange
async fn run(
    slot: &Slot,
    guard: &mut Option<Live>,
    job: SearchJob,
) -> Result<RawSearch, ToolError> {
    let Some(live) = guard.as_mut() else {
        return Err(failed("the engine is not running"));
    };
    let engine = live.engine.clone();
    let can_multipv = engine
        .identity()
        .is_some_and(|i| i.capabilities.multipv.is_some());
    if can_multipv && live.multipv != Some(job.multipv) {
        match engine.send(EngineCommand::SetMultiPv(job.multipv)) {
            Ok(()) => live.multipv = Some(job.multipv),
            Err(EngineError::Closed) => return Err(died(slot, guard, "unexpectedly").await),
            Err(_) => {}
        }
    }
    let Some(live) = guard.as_mut() else {
        return Err(failed("the engine is not running"));
    };
    live.pending = true;
    if let Err(error) = engine.send(EngineCommand::Search(job.request)) {
        live.pending = false;
        return Err(match error {
            EngineError::Closed => died(slot, guard, "unexpectedly").await,
            EngineError::Unsupported(what) => ToolError::new(
                ErrorCode::NotAvailable,
                format!("This engine cannot do that search: `{what}` is not supported."),
            )
            .with_hint("Search without `candidates`, or use a UCI engine."),
            EngineError::UnsupportedVariant => ToolError::new(
                ErrorCode::NotAvailable,
                "This engine does not support Chess960 positions.",
            ),
            other => failed(format!("the search was refused: {other}")),
        });
    }
    let mut stop = StopOnDrop {
        engine: engine.clone(),
        armed: true,
    };
    let hard = job.deadline.max(Instant::now() + MIN_SEARCH_GRACE);
    let mut batch = Batch::new(job.expected_lines);
    let mut id: Option<SearchId> = None;
    let mut partial = false;
    let mut gone: Option<&str> = None;
    while let Some(live) = guard.as_mut() {
        match timeout_at(hard, live.events.recv()).await {
            Err(_) => {
                partial = true;
                break;
            }
            Ok(None | Some(EngineEvent::Exited(_))) => {
                gone = Some("during the search");
                break;
            }
            Ok(Some(EngineEvent::SearchStarted(started))) => {
                id.get_or_insert(started);
            }
            Ok(Some(EngineEvent::Info(info))) if id == Some(info.search) => batch.add(info),
            Ok(Some(EngineEvent::BestMove(_))) => {
                live.pending = false;
                stop.armed = false;
                break;
            }
            Ok(Some(_)) => {}
        }
    }
    if let Some(how) = gone {
        stop.armed = false;
        return Err(died(slot, guard, how).await);
    }
    if partial {
        // The deadline: stop, and read the last report with the bestmove.
        engine.send(EngineCommand::Stop).ok();
        stop.armed = false;
        let Some(live) = guard.as_mut() else {
            return Err(failed("the engine is not running"));
        };
        let answered = timeout(STOP_WAIT, async {
            loop {
                match live.events.recv().await {
                    Some(EngineEvent::Info(info)) if id == Some(info.search) => batch.add(info),
                    Some(EngineEvent::BestMove(_)) => return true,
                    Some(EngineEvent::Exited(_)) | None => return false,
                    Some(_) => {}
                }
            }
        })
        .await;
        if answered == Ok(true) {
            live.pending = false;
        } else {
            slot.end(guard).await;
        }
    }
    let infos = batch.lines();
    if infos.is_empty() {
        return Err(if partial {
            failed("the engine reported no analysis before the time ran out")
        } else {
            failed("the engine finished without reporting any analysis")
        });
    }
    let engine_name = engine
        .identity()
        .map_or_else(String::new, |identity| identity.name.clone());
    Ok(RawSearch {
        engine_name,
        infos,
        partial,
    })
}
