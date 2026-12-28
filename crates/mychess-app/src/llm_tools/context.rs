//! The execution context of the tools that need state (D5000): the engines
//! they may use, the ceilings and the pool of processes.
//!
//! Nothing here knows `AppState`, `Message` or `Effect`; a host builds a
//! [`ToolContext`] and calls [`call_async`](super::call_async).

use std::path::{Path, PathBuf};
use std::sync::Arc;

use mychess_engine::{EngineConfig, OptionValue, Protocol};

use super::db::{AllowedBase, ResultSets};
use super::error::{ErrorCode, ToolError};
use super::pool::EnginePool;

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

/// Everything the stateful tools need. Cheap to clone.
#[derive(Debug, Clone)]
pub struct ToolContext {
    engines: Arc<[AllowedEngine]>,
    default_engine: Option<String>,
    limits: EngineLimits,
    pool: EnginePool,
    bases: Arc<[AllowedBase]>,
    result_sets: ResultSets,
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
        }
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

    /// The same context with the databases `bases`, which the host resolved
    /// (D4707). Without this the database tools answer `unknown_base`.
    #[must_use]
    pub fn with_databases(mut self, bases: Vec<AllowedBase>) -> ToolContext {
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
