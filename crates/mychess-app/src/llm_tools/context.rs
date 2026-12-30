//! The execution context of the tools that need state (D5000): the engines
//! they may use, the ceilings and the pool of processes, the databases the
//! host resolved, the ECO book and the tablebases.
//!
//! Nothing here knows `AppState`, `Message` or `Effect`; a host builds a
//! [`ToolContext`] and calls [`call_async`](super::call_async).

use std::fmt;
use std::path::{Path, PathBuf};
use std::sync::{Arc, OnceLock};

use mychess_engine::{EngineConfig, OptionValue, Protocol};
use mychess_tablebase::{OnlineProbe, PositionProbe};

use super::db::{AllowedBase, ResultSets};
use super::error::{ErrorCode, ToolError};
use super::export::WriteTarget;
use super::jobs::Jobs;
use super::pool::EnginePool;
use super::window::WindowBridge;
use crate::shared::SharedEco;
use crate::study::StudyStore;

/// Longest search a host may allow, in seconds (D4721).
pub const MAX_SEARCH_SECS_LIMIT: u32 = 120;

/// Whether `command` names an existing executable file. A bare name is looked
/// for in `PATH`, with and without `.exe` (no platform-specific code).
#[must_use]
pub fn executable_exists(command: &Path) -> bool {
    let has_dir = command.components().count() > 1 || command.is_absolute();
    if has_dir {
        return command.is_file();
    }
    let Some(paths) = std::env::var_os("PATH") else {
        return false;
    };
    let exe = {
        let mut name = command.as_os_str().to_os_string();
        name.push(".exe");
        PathBuf::from(name)
    };
    std::env::split_paths(&paths).any(|dir| dir.join(command).is_file() || dir.join(&exe).is_file())
}

/// An engine the tools may start, by name. The configuration is already
/// resolved (saved options included); the LLM only ever names it.
#[derive(Debug, Clone)]
pub struct AllowedEngine {
    name: String,
    config: EngineConfig,
    available: bool,
}

impl AllowedEngine {
    /// An engine called `name`; `available` is whether its program exists now.
    #[must_use]
    pub fn new(name: impl Into<String>, config: EngineConfig) -> AllowedEngine {
        let available = executable_exists(&config.command);
        AllowedEngine {
            name: name.into(),
            config,
            available,
        }
    }

    /// Overrides whether the program was found (tests with an in-memory
    /// engine have no program).
    #[must_use]
    pub fn with_available(mut self, available: bool) -> AllowedEngine {
        self.available = available;
        self
    }

    /// The name the LLM uses.
    #[must_use]
    pub fn name(&self) -> &str {
        &self.name
    }

    /// Whether the program exists.
    #[must_use]
    pub fn available(&self) -> bool {
        self.available
    }

    /// `"uci"` or `"xboard"`.
    #[must_use]
    pub fn protocol_name(&self) -> &'static str {
        match self.config.protocol {
            Protocol::XBoard => "xboard",
            _ => "uci",
        }
    }

    /// The saved value of the integer option `name`, limited by `ceiling`.
    pub(super) fn effective_option(&self, name: &str, ceiling: u32) -> Option<u32> {
        self.config
            .options
            .iter()
            .find(|(n, _)| n.eq_ignore_ascii_case(name))
            .and_then(|(_, v)| match v {
                OptionValue::Int(n) => Some(*n),
                _ => None,
            })
            .map(|n| u32::try_from(n.max(1)).unwrap_or(ceiling).min(ceiling))
    }

    /// The configuration to start with: `Threads` and `Hash` limited by the
    /// ceilings (D5001).
    pub(super) fn effective_config(&self, limits: &EngineLimits) -> EngineConfig {
        let mut config = self.config.clone();
        for (name, value) in &mut config.options {
            let ceiling = if name.eq_ignore_ascii_case("Threads") {
                limits.max_threads
            } else if name.eq_ignore_ascii_case("Hash") {
                limits.max_hash_mb
            } else {
                continue;
            };
            if let OptionValue::Int(n) = value {
                *n = (*n).clamp(1, i64::from(ceiling));
            }
        }
        config
    }
}

/// The ceilings of the engine tools (D5002).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[allow(clippy::struct_field_names)] // the `max_` prefix is the meaning
pub struct EngineLimits {
    /// Longest search in seconds (1 to [`MAX_SEARCH_SECS_LIMIT`]).
    pub max_seconds: u32,
    /// Deepest search in plies.
    pub max_depth: u32,
    /// Most nodes.
    pub max_nodes: u64,
    /// Most lines (at most 10).
    pub max_multipv: u8,
    /// Ceiling of the `Threads` option.
    pub max_threads: u32,
    /// Ceiling of the `Hash` option, in MiB.
    pub max_hash_mb: u32,
}

impl EngineLimits {
    /// The limits of the spec with the given time, thread and hash ceilings.
    #[must_use]
    pub fn new(max_seconds: u32, max_threads: u32, max_hash_mb: u32) -> EngineLimits {
        EngineLimits {
            max_seconds: max_seconds.clamp(1, MAX_SEARCH_SECS_LIMIT),
            max_depth: 40,
            max_nodes: 1_000_000_000,
            max_multipv: 5,
            max_threads: max_threads.max(1),
            max_hash_mb: max_hash_mb.max(1),
        }
    }
}

impl Default for EngineLimits {
    fn default() -> EngineLimits {
        EngineLimits::new(30, 2, 256)
    }
}

/// The ECO book of the opening tools, as the host offers it (D4729): either
/// one the host already has in memory (the app loads it for the whole
/// program) or a file read on the first call that needs it (the server,
/// which must not read a big file at startup). Cheap to clone.
#[derive(Clone)]
pub struct EcoHandle(Arc<EcoInner>);

struct EcoInner {
    /// The file to read on demand; `None` when the book is already there.
    path: Option<PathBuf>,
    /// The book, once it has been loaded. `Some(None)` means the file was
    /// tried and could not be read: it is not tried again.
    book: OnceLock<Option<SharedEco>>,
}

impl fmt::Debug for EcoHandle {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        // The path of the file never reaches a model, so it stays out of
        // the Debug of a context that may be logged.
        f.debug_struct("EcoHandle")
            .field("from_file", &self.0.path.is_some())
            .field("loaded", &self.0.book.get().is_some())
            .finish()
    }
}

impl EcoHandle {
    /// A handle over a book the host already loaded.
    #[must_use]
    pub fn ready(book: SharedEco) -> EcoHandle {
        let cell = OnceLock::new();
        let already: Result<(), Option<SharedEco>> = cell.set(Some(book));
        debug_assert!(already.is_ok(), "invariant: the cell was just created");
        EcoHandle(Arc::new(EcoInner {
            path: None,
            book: cell,
        }))
    }

    /// A handle over an ECO file, read by the first call that needs it. A
    /// file that cannot be read counts as no book at all (the tool then
    /// answers `not_configured`), and is not read again.
    #[must_use]
    pub fn from_file(path: impl Into<PathBuf>) -> EcoHandle {
        EcoHandle(Arc::new(EcoInner {
            path: Some(path.into()),
            book: OnceLock::new(),
        }))
    }

    /// The book, loading the file on the first call. Reading blocks, so the
    /// first call of a tool runs this off the async threads.
    #[must_use]
    pub fn book(&self) -> Option<SharedEco> {
        self.0
            .book
            .get_or_init(|| {
                let path = self.0.path.as_deref()?;
                match mychess_pgn::eco_file::read_eco_file(path) {
                    Ok(report) => Some(SharedEco::new(report.book)),
                    Err(error) => {
                        tracing::warn!(%error, "the ECO file of the tools cannot be read");
                        None
                    }
                }
            })
            .clone()
    }
}

impl PartialEq for EcoHandle {
    /// By identity: two handles are the same book only when they are the
    /// same handle (`EngineSetup` compares them).
    fn eq(&self, other: &EcoHandle) -> bool {
        Arc::ptr_eq(&self.0, &other.0)
    }
}

/// The Syzygy tables of `endgame_probe`, as the host offers them: either a
/// source the host already opened (the app shares the one of its panel) or a
/// list of folders opened by the first call that needs them (the server,
/// which must not read the files at startup). Cheap to clone.
#[derive(Clone)]
pub struct TablebaseHandle(Arc<TablebaseInner>);

struct TablebaseInner {
    /// The folders to open on demand; empty when the source is already
    /// there.
    dirs: Vec<PathBuf>,
    /// The source, once it has been opened. `Some(None)` means the folders
    /// were tried and gave nothing: they are not tried again.
    tables: OnceLock<Option<Arc<dyn PositionProbe>>>,
}

impl fmt::Debug for TablebaseHandle {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        // The folders of the user never reach a model, so they stay out of
        // the Debug of a context that may be logged.
        f.debug_struct("TablebaseHandle")
            .field("folders", &self.0.dirs.len())
            .field("opened", &self.0.tables.get().is_some())
            .finish()
    }
}

impl TablebaseHandle {
    /// A handle over tables the host already opened.
    #[must_use]
    pub fn ready(tables: Arc<dyn PositionProbe>) -> TablebaseHandle {
        let cell = OnceLock::new();
        let already: Result<(), Option<Arc<dyn PositionProbe>>> = cell.set(Some(tables));
        debug_assert!(already.is_ok(), "invariant: the cell was just created");
        TablebaseHandle(Arc::new(TablebaseInner {
            dirs: Vec::new(),
            tables: cell,
        }))
    }

    /// A handle over Syzygy folders, opened by the first call that needs
    /// them. Folders that give no table at all count as no tables, and are
    /// not opened again.
    #[must_use]
    pub fn from_dirs(dirs: Vec<PathBuf>) -> TablebaseHandle {
        TablebaseHandle(Arc::new(TablebaseInner {
            dirs,
            tables: OnceLock::new(),
        }))
    }

    /// The tables, opening the folders on the first call. Opening reads
    /// files, so a tool runs this off the async threads.
    #[must_use]
    pub fn tables(&self) -> Option<Arc<dyn PositionProbe>> {
        self.0
            .tables
            .get_or_init(|| {
                if self.0.dirs.is_empty() {
                    return None;
                }
                match mychess_tablebase::LocalTablebase::open(&self.0.dirs) {
                    Ok((tables, _)) if tables.max_pieces() > 0 => {
                        Some(Arc::new(tables) as Arc<dyn PositionProbe>)
                    }
                    Ok(_) => None,
                    Err(error) => {
                        tracing::warn!(%error, "the Syzygy folders of the tools cannot be opened");
                        None
                    }
                }
            })
            .clone()
    }
}

impl PartialEq for TablebaseHandle {
    /// By identity, as [`EcoHandle`].
    fn eq(&self, other: &TablebaseHandle) -> bool {
        Arc::ptr_eq(&self.0, &other.0)
    }
}

/// The online tablebase of `endgame_probe`. A host only builds one when the
/// user allowed the network (D4730); holding one is the permission.
#[derive(Clone)]
pub struct OnlineTables(Arc<dyn OnlineProbe>);

impl fmt::Debug for OnlineTables {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_tuple("OnlineTables").finish()
    }
}

impl OnlineTables {
    /// The Lichess tablebase, cached. Nothing is asked until a tool calls
    /// it. `None` when the client cannot be built.
    #[must_use]
    pub fn lichess() -> Option<OnlineTables> {
        match mychess_tablebase::LichessTablebase::new() {
            Ok(tables) => Some(OnlineTables(Arc::new(
                mychess_tablebase::CachedOnline::new(tables),
            ))),
            Err(error) => {
                tracing::warn!(%error, "the online tablebase client cannot be built");
                None
            }
        }
    }

    /// A handle over a source the host already has (the app shares the one
    /// of its panel; tests use a fake server).
    #[must_use]
    pub fn new(probe: Arc<dyn OnlineProbe>) -> OnlineTables {
        OnlineTables(probe)
    }

    /// The source itself.
    #[must_use]
    pub fn probe(&self) -> Arc<dyn OnlineProbe> {
        Arc::clone(&self.0)
    }
}

impl PartialEq for OnlineTables {
    /// By identity, as [`EcoHandle`].
    fn eq(&self, other: &OnlineTables) -> bool {
        Arc::ptr_eq(&self.0, &other.0)
    }
}

/// Everything the stateful tools need. Cheap to clone.
#[derive(Debug, Clone)]
pub struct ToolContext {
    engines: Arc<[AllowedEngine]>,
    default_engine: Option<String>,
    limits: EngineLimits,
    pool: EnginePool,
    bases: Arc<[AllowedBase]>,
    result_sets: ResultSets,
    eco: Option<EcoHandle>,
    tablebase: Option<TablebaseHandle>,
    online_tablebase: Option<OnlineTables>,
    studies: Option<StudyStore>,
    annotator: Option<String>,
    write_target: Option<Arc<dyn WriteTarget>>,
    window: Option<Arc<dyn WindowBridge>>,
    read_only: bool,
    jobs: Jobs,
}

impl ToolContext {
    /// A context with `engines`, the engine used when none is named
    /// (`default_engine`; falls back to the first), the ceilings and the pool.
    #[must_use]
    pub fn new(
        engines: Vec<AllowedEngine>,
        default_engine: Option<String>,
        limits: EngineLimits,
        pool: EnginePool,
    ) -> ToolContext {
        ToolContext {
            engines: engines.into(),
            default_engine,
            limits,
            pool,
            bases: Vec::new().into(),
            result_sets: ResultSets::new(),
            eco: None,
            tablebase: None,
            online_tablebase: None,
            studies: None,
            annotator: None,
            write_target: None,
            window: None,
            read_only: false,
            jobs: Jobs::new(),
        }
    }

    /// The same context over the job registry `jobs` instead of a fresh one.
    /// A host that builds a context per batch of calls (the in-app
    /// assistant) has to keep the registry itself, or the `job_id` of a
    /// review would be gone by the next call (D4725).
    #[must_use]
    pub fn with_jobs(mut self, jobs: Jobs) -> ToolContext {
        self.jobs = jobs;
        self
    }

    /// The jobs of this host.
    #[must_use]
    pub fn jobs(&self) -> &Jobs {
        &self.jobs
    }

    /// The same context with writing refused, as `--read-only` asks
    /// (D4736). The tools that only write are hidden from the list; this
    /// stops the ones that can do both, such as `engine_analyze.insert`.
    #[must_use]
    pub fn with_read_only(mut self, read_only: bool) -> ToolContext {
        self.read_only = read_only;
        self
    }

    /// Whether this host refuses every write.
    #[must_use]
    pub fn read_only(&self) -> bool {
        self.read_only
    }

    /// The same context with the ECO book `eco` (D4729). Without it
    /// `opening_identify` answers `not_configured` and the `eco` of the
    /// other answers stays empty.
    #[must_use]
    pub fn with_eco(mut self, eco: EcoHandle) -> ToolContext {
        self.eco = Some(eco);
        self
    }

    /// The same context with the tablebases: `local` the Syzygy files the
    /// host opened, `online` the Lichess tablebase, which a host only hands
    /// over when the user allowed the network (D4730).
    #[must_use]
    pub fn with_tablebase(
        mut self,
        local: Option<TablebaseHandle>,
        online: Option<OnlineTables>,
    ) -> ToolContext {
        self.tablebase = local;
        self.online_tablebase = online;
        self
    }

    /// The ECO book, loaded on the first call that asks for it.
    #[must_use]
    pub fn eco(&self) -> Option<SharedEco> {
        self.eco.as_ref().and_then(EcoHandle::book)
    }

    /// The handle over the local tablebases. Opening them reads files, so
    /// the handle travels and [`TablebaseHandle::tables`] is called off the
    /// async threads.
    #[must_use]
    pub fn tablebase(&self) -> Option<TablebaseHandle> {
        self.tablebase.clone()
    }

    /// The online tablebase; only a host with the network allowed has one.
    #[must_use]
    pub fn online_tablebase(&self) -> Option<Arc<dyn OnlineProbe>> {
        self.online_tablebase.as_ref().map(OnlineTables::probe)
    }

    /// The studies folder, when the host offers one.
    #[must_use]
    pub fn studies(&self) -> Option<StudyStore> {
        self.studies.clone()
    }

    /// What goes in the `Annotator` tag of a new chapter.
    #[must_use]
    pub fn annotator(&self) -> &str {
        self.annotator.as_deref().unwrap_or("MyChess MCP")
    }

    /// The same context over the result store `sets` instead of a fresh
    /// one. A host that builds a context per batch of calls (the in-app
    /// assistant) has to keep the store itself, or the `result_id` of a
    /// search would be gone by the next call (D4727).
    #[must_use]
    pub fn with_result_sets(mut self, sets: ResultSets) -> ToolContext {
        self.result_sets = sets;
        self
    }

    /// The same context over the studies folder `studies` (D4705). Without
    /// this the study tools answer `not_configured`.
    #[must_use]
    pub fn with_studies(mut self, studies: Option<StudyStore>) -> ToolContext {
        self.studies = studies;
        self
    }

    /// The same context over `window`, the bridge the live mode uses to
    /// reach the MyChess window (spec M10-2, D5170). Only a host that has a
    /// window sets it.
    #[must_use]
    pub fn with_window(mut self, window: Arc<dyn WindowBridge>) -> ToolContext {
        self.window = Some(window);
        self
    }

    /// The bridge to the MyChess window, when the host has one. Without it
    /// every `window` tool answers `window_unavailable`.
    #[must_use]
    pub fn window(&self) -> Option<Arc<dyn WindowBridge>> {
        self.window.clone()
    }

    /// The same context writing through `target`, which decides where a tool
    /// may write outside the studies folder (D4706): the file sandbox of the
    /// MCP server. Without it `study_export` answers `not_configured`.
    #[must_use]
    pub fn with_write_target(mut self, target: Arc<dyn WriteTarget>) -> ToolContext {
        self.write_target = Some(target);
        self
    }

    /// Where `study_export` may write, when the host allows writing at all.
    #[must_use]
    pub fn write_target(&self) -> Option<Arc<dyn WriteTarget>> {
        self.write_target.clone()
    }

    /// The same context writing `annotator` in the `Annotator` tag of the
    /// chapters it creates (format document section 3.2). The default is
    /// `MyChess MCP`.
    #[must_use]
    pub fn with_annotator(mut self, annotator: impl Into<String>) -> ToolContext {
        let annotator = annotator.into();
        self.annotator = (!annotator.trim().is_empty()).then_some(annotator);
        self
    }

    /// The same context with the databases `bases`, which the host resolved
    /// (D4707). Without this the database tools answer `unknown_base`.
    #[must_use]
    pub fn with_databases(mut self, bases: Vec<AllowedBase>) -> ToolContext {
        // One cache for the whole host, so the four open files of D4709 are
        // counted across every base and not one by one.
        let cache = Arc::new(super::db::BaseCache::default());
        for base in &bases {
            base.attach(&cache);
        }
        self.bases = bases.into();
        self
    }

    /// The databases the tools may read.
    #[must_use]
    pub fn bases(&self) -> &[AllowedBase] {
        &self.bases
    }

    /// The same list, shared: a database tool takes it to a blocking thread.
    #[must_use]
    pub fn bases_shared(&self) -> Arc<[AllowedBase]> {
        Arc::clone(&self.bases)
    }

    /// The result sets of the searches.
    #[must_use]
    pub fn result_sets(&self) -> &ResultSets {
        &self.result_sets
    }

    /// The ceilings.
    #[must_use]
    pub fn limits(&self) -> &EngineLimits {
        &self.limits
    }

    /// The pool of engine processes.
    #[must_use]
    pub fn pool(&self) -> &EnginePool {
        &self.pool
    }

    /// The allowed engines.
    #[must_use]
    pub fn engines(&self) -> &[AllowedEngine] {
        &self.engines
    }

    /// The names of the allowed engines.
    #[must_use]
    pub fn names(&self) -> Vec<&str> {
        self.engines.iter().map(AllowedEngine::name).collect()
    }

    fn find(&self, name: &str) -> Option<&AllowedEngine> {
        let name = name.trim();
        self.engines
            .iter()
            .find(|e| e.name.eq_ignore_ascii_case(name))
    }

    /// The name of the engine used when none is named.
    #[must_use]
    pub fn default_name(&self) -> Option<&str> {
        self.default_engine
            .as_deref()
            .and_then(|name| self.find(name))
            .or_else(|| self.engines.first())
            .map(AllowedEngine::name)
    }

    /// The engine a call names (case ignored) or the default.
    pub(super) fn pick(&self, name: Option<&str>) -> Result<&AllowedEngine, ToolError> {
        let unavailable = |message: String| {
            ToolError::new(ErrorCode::EngineUnavailable, message).with_hint(format!(
                "Valid engines: {}.",
                if self.engines.is_empty() {
                    "none configured".to_owned()
                } else {
                    self.names().join(", ")
                }
            ))
        };
        match name {
            Some(name) => self.find(name).ok_or_else(|| {
                unavailable(format!(
                    "No engine called `{}`.",
                    super::clip_chars(name, 64)
                ))
            }),
            None => self
                .default_name()
                .and_then(|n| self.find(n))
                .ok_or_else(|| unavailable("No engine is configured.".to_owned())),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn engine(name: &str) -> AllowedEngine {
        AllowedEngine::new(name, EngineConfig::new(name)).with_available(true)
    }

    #[test]
    fn the_default_is_the_named_one_or_the_first() {
        let pool = EnginePool::new();
        let two = || vec![engine("Alpha"), engine("Beta")];
        let ctx = ToolContext::new(
            two(),
            Some("beta".into()),
            EngineLimits::default(),
            pool.clone(),
        );
        assert_eq!(ctx.default_name(), Some("Beta"));
        let ctx = ToolContext::new(
            two(),
            Some("nope".into()),
            EngineLimits::default(),
            pool.clone(),
        );
        assert_eq!(ctx.default_name(), Some("Alpha"));
        let ctx = ToolContext::new(Vec::new(), None, EngineLimits::default(), pool);
        assert_eq!(ctx.default_name(), None);
        assert_eq!(
            ctx.pick(None).expect_err("none").code(),
            ErrorCode::EngineUnavailable
        );
    }

    #[test]
    fn an_unknown_engine_lists_the_valid_names() {
        let ctx = ToolContext::new(
            vec![engine("Alpha")],
            None,
            EngineLimits::default(),
            EnginePool::new(),
        );
        assert_eq!(ctx.pick(Some("ALPHA")).expect("found").name(), "Alpha");
        let error = ctx.pick(Some("rm -rf")).expect_err("unknown");
        assert_eq!(error.code(), ErrorCode::EngineUnavailable);
        assert!(error.hint().is_some_and(|h| h.contains("Alpha")));
    }

    #[test]
    fn threads_and_hash_are_limited_by_the_ceilings() {
        let mut config = EngineConfig::new("x");
        config.options = vec![
            ("Threads".into(), OptionValue::Int(64)),
            ("hash".into(), OptionValue::Int(4096)),
            ("Ponder".into(), OptionValue::Bool(true)),
        ];
        let engine = AllowedEngine::new("x", config);
        let limits = EngineLimits::new(30, 4, 256);
        let effective = engine.effective_config(&limits);
        assert_eq!(effective.options[0].1, OptionValue::Int(4));
        assert_eq!(effective.options[1].1, OptionValue::Int(256));
        assert_eq!(effective.options[2].1, OptionValue::Bool(true));
        assert_eq!(engine.effective_option("Threads", 4), Some(4));
        assert_eq!(engine.effective_option("Nope", 4), None);
    }

    #[test]
    fn limits_are_clamped() {
        assert_eq!(EngineLimits::new(0, 0, 0).max_seconds, 1);
        assert_eq!(EngineLimits::new(999, 1, 1).max_seconds, 120);
    }

    #[test]
    fn executable_lookup_handles_paths_and_bare_names() {
        let dir = tempfile::tempdir().expect("tempdir");
        let file = dir.path().join("engine-bin");
        std::fs::write(&file, b"x").expect("write");
        assert!(executable_exists(&file));
        assert!(!executable_exists(&dir.path().join("missing")));
        assert!(!executable_exists(Path::new(
            "definitely-not-a-real-program-xyz"
        )));
    }
}
