//! Command line, MyChess folder and the settings read from the app (spec 4).
//!
//! Precedence: argument > environment (`MYCHESS_HOME`) > the app's
//! preferences > default. The server only **reads** `preferences.toml` and
//! `engines.toml`; it never writes them and never looks at the `[online]`
//! section (D4705, D4707).

use std::io::Read;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use clap::{Parser, ValueEnum};
use mychess_app::engines::{EngineDraft, EngineList, Protocol, RunDefaults, load_engine_list};
use mychess_app::llm_tools::{
    AllowedBase, AllowedEngine, BaseFormat, EcoHandle, EngineLimits, EnginePool, Exposure, Group,
    OnlineTables, TablebaseHandle, ToolContext, executable_exists, unique_base_id,
};
use mychess_app::online::{MarkerInfo, marker_path, read_marker};
use mychess_app::start::{
    LayoutInputs, LayoutMode, LayoutWarning, config_dir as system_config_dir, detect_inputs,
    engine_folder, find_bundled_engines, is_writable_dir, resolve_layout,
};
use mychess_app::study::StudyStore;

use crate::sandbox::{Sandbox, SandboxRoots, SandboxWriteTarget};

/// Largest settings file read, in bytes.
const MAX_SETTINGS_BYTES: u64 = 4 << 20;

/// Most databases offered to the model (spec section 6.8).
pub const MAX_BASES: usize = 500;

/// How many levels of folders under a root are searched for databases: the
/// files of the root itself and those of its subfolders (spec section 6.8).
const MAX_BASE_DEPTH: usize = 2;

/// The extensions of a database file, without the dot and in lowercase.
const BASE_EXTENSIONS: [&str; 3] = ["si4", "pgn", "pgn.gz"];

/// Default hash ceiling per engine, in MiB (D4719).
pub const DEFAULT_HASH_MB: u32 = 256;
/// Default and maximum ceiling of one engine search, in seconds (D4721).
pub const DEFAULT_MAX_SEARCH_SECS: u32 = 30;
/// The largest value `--max-search-secs` accepts.
pub const MAX_SEARCH_SECS_LIMIT: u32 = 120;

/// A tool group as written on the command line (`--toolsets`).
///
/// `mychess_app::llm_tools::Group` cannot derive `clap::ValueEnum` (the app has
/// no `clap`), so the command line has this twin; [`From`] converts. The
/// names and help texts are the ones the CLI always had.
#[derive(Debug, Clone, Copy, PartialEq, Eq, ValueEnum)]
pub enum GroupArg {
    /// Position facts and move validation.
    Position,
    /// Engine analysis (slice c).
    Engine,
    /// Study authoring (slice b).
    Study,
    /// Opening identification and exploration (slices c and d).
    Opening,
    /// Endgame tablebases (slice c).
    Endgame,
    /// Databases (slice d).
    Db,
    /// Game review and jobs (slice e).
    Review,
}

impl From<GroupArg> for Group {
    fn from(arg: GroupArg) -> Self {
        match arg {
            GroupArg::Position => Group::Position,
            GroupArg::Engine => Group::Engine,
            GroupArg::Study => Group::Study,
            GroupArg::Opening => Group::Opening,
            GroupArg::Endgame => Group::Endgame,
            GroupArg::Db => Group::Db,
            GroupArg::Review => Group::Review,
        }
    }
}

/// The command line (spec 4.1).
#[derive(Debug, Clone, Default, PartialEq, Eq, Parser)]
#[command(
    name = "mychess-mcp",
    version,
    about = "MCP server that lets LLM clients use MyChess (stdio transport)"
)]
pub struct Cli {
    /// MyChess folder owner: replaces the user's home folder, like `$MYCHESS_HOME`
    /// (the folder used is `<DIR>/MyChess`). Default: the same folder as the app.
    #[arg(long, value_name = "DIR")]
    pub home: Option<PathBuf>,
    /// Portable mode, as in the app: use the folder next to the executable.
    #[arg(long)]
    pub portable: bool,
    /// Extra folder the server may READ (databases, books, PGN files); repeatable.
    #[arg(long = "allow-dir", value_name = "DIR")]
    pub allow_dir: Vec<PathBuf>,
    /// Extra folder the server may WRITE (exported studies); repeatable.
    #[arg(long = "write-dir", value_name = "DIR")]
    pub write_dir: Vec<PathBuf>,
    /// Hide every tool that writes (studies become read-only).
    #[arg(long = "read-only")]
    pub read_only: bool,
    /// Tool groups to expose, comma separated (default: all).
    #[arg(long, value_delimiter = ',', value_name = "LIST")]
    pub toolsets: Vec<GroupArg>,
    /// Default engine, by the name in engines.toml. Used from slice c.
    #[arg(long, value_name = "NAME")]
    pub engine: Option<String>,
    /// Ceiling of threads per engine (default: half the cores, at most 8). Used from slice c.
    #[arg(long, value_name = "N", value_parser = clap::value_parser!(u32).range(1..=1024))]
    pub threads: Option<u32>,
    /// Ceiling of hash per engine in MiB (default 256). Used from slice c.
    #[arg(long = "hash-mb", value_name = "N", value_parser = clap::value_parser!(u32).range(1..=1_048_576))]
    pub hash_mb: Option<u32>,
    /// Ceiling of one engine search in seconds (default 30, at most 120). Used from slice c.
    #[arg(long = "max-search-secs", value_name = "N", value_parser = clap::value_parser!(u32).range(1..=120))]
    pub max_search_secs: Option<u32>,
    /// Opening (.eco) file. Default: the one in the app's preferences. Used from slice c.
    #[arg(long = "eco-file", value_name = "FILE")]
    pub eco_file: Option<PathBuf>,
    /// Extra Syzygy tablebase folder; repeatable. Used from slice c.
    #[arg(long = "syzygy-dir", value_name = "DIR")]
    pub syzygy_dir: Vec<PathBuf>,
    /// Allow the online Lichess tablebase (the only network use). Used from slice c.
    #[arg(long = "allow-network")]
    pub allow_network: bool,
    /// Also write the log to this file (restarted at 5 MiB).
    #[arg(long = "log-file", value_name = "FILE")]
    pub log_file: Option<PathBuf>,
    /// Show the resolved configuration and exit (exit code 1 when something is wrong).
    #[arg(long)]
    pub check: bool,
}

/// Where an engine of the list comes from.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum EngineSource {
    /// An entry of `engines.toml`.
    Configured,
    /// An executable found in `MyChess/Engine/`.
    Bundled,
}

/// One engine the server could use (D4719).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EngineSummary {
    /// The name the LLM uses.
    pub name: String,
    /// `"uci"` or `"xboard"`.
    pub protocol: &'static str,
    /// The executable as configured.
    pub command: PathBuf,
    /// Whether the executable exists (a bare name is searched in `PATH`).
    pub exists: bool,
    /// Where it comes from.
    pub source: EngineSource,
    /// The saved settings (options, arguments, priority).
    pub draft: EngineDraft,
}

/// One database the server found (spec section 6.8). The path stays here:
/// the model is given `id` and `display` only (D4707).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BaseSummary {
    /// The id the model names.
    pub id: String,
    /// The name of the file without its extension.
    pub name: String,
    /// The kind of file.
    pub format: BaseFormat,
    /// Where the file is.
    pub path: PathBuf,
    /// The path written with a root alias (`home:Databases/twic.si4`).
    pub display: String,
}

/// The resolved configuration. Every field is read-only after
/// [`Config::resolve`]; fields marked "slice c" are only stored for now.
#[derive(Debug, Clone, PartialEq, Eq)]
#[allow(clippy::struct_field_names)] // `config_dir` names the app's folder, as `start::config_dir` does
pub struct Config {
    /// The MyChess folder (`home:`), `None` when there is no place for it.
    pub root: Option<PathBuf>,
    /// Which rule chose the folder.
    pub layout_mode: LayoutMode,
    /// Remarks about the choice of the folder.
    pub layout_warnings: Vec<LayoutWarning>,
    /// Directory of `preferences.toml`, `engines.toml` and the online marker.
    pub config_dir: Option<PathBuf>,
    /// `--allow-dir`.
    pub allow_dirs: Vec<PathBuf>,
    /// `--write-dir`.
    pub write_dirs: Vec<PathBuf>,
    /// Which tools are exposed (`--toolsets`, `--read-only`).
    pub exposure: Exposure,
    /// `--engine` (slice c).
    pub engine: Option<String>,
    /// Ceiling of threads per engine (slice c).
    pub threads: u32,
    /// Ceiling of hash per engine in MiB (slice c).
    pub hash_mb: u32,
    /// Ceiling of one engine search in seconds (slice c).
    pub max_search_secs: u32,
    /// The ECO file (slice c).
    pub eco_file: Option<PathBuf>,
    /// Syzygy folders: `--syzygy-dir` then the app's `[tablebase]` ones (slice c).
    pub syzygy_dirs: Vec<PathBuf>,
    /// `--allow-network` (slice c).
    pub allow_network: bool,
    /// `--log-file`.
    pub log_file: Option<PathBuf>,
    /// The engines available, configured ones first.
    pub engines: Vec<EngineSummary>,
    /// The databases found, in the order the model sees them.
    pub bases: Vec<BaseSummary>,
    /// Problems found while resolving (shown by `--check`).
    pub problems: Vec<String>,
}

impl Default for Config {
    fn default() -> Self {
        Self {
            root: None,
            layout_mode: LayoutMode::Normal,
            layout_warnings: Vec::new(),
            config_dir: None,
            allow_dirs: Vec::new(),
            write_dirs: Vec::new(),
            exposure: Exposure::default(),
            engine: None,
            threads: default_threads(),
            hash_mb: DEFAULT_HASH_MB,
            max_search_secs: DEFAULT_MAX_SEARCH_SECS,
            eco_file: None,
            syzygy_dirs: Vec::new(),
            allow_network: false,
            log_file: None,
            engines: Vec::new(),
            bases: Vec::new(),
            problems: Vec::new(),
        }
    }
}

fn default_threads() -> u32 {
    let cores = std::thread::available_parallelism().map_or(2, std::num::NonZeroUsize::get);
    u32::try_from((cores / 2).clamp(1, 8)).unwrap_or(1)
}

/// Reads at most [`MAX_SETTINGS_BYTES`] of a text file; `Ok(None)` when it
/// does not exist.
fn read_settings(path: &Path) -> Result<Option<String>, String> {
    let file = match std::fs::File::open(path) {
        Ok(file) => file,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(e) => return Err(format!("cannot open {}: {}", path.display(), e.kind())),
    };
    let mut bytes = Vec::new();
    file.take(MAX_SETTINGS_BYTES + 1)
        .read_to_end(&mut bytes)
        .map_err(|e| format!("cannot read {}: {}", path.display(), e.kind()))?;
    if bytes.len() as u64 > MAX_SETTINGS_BYTES {
        return Err(format!("{} is too large", path.display()));
    }
    let body = bytes.strip_prefix(&[0xef, 0xbb, 0xbf]).unwrap_or(&bytes);
    String::from_utf8(body.to_vec())
        .map(Some)
        .map_err(|_| format!("{} is not UTF-8 text", path.display()))
}

fn protocol_name(protocol: Protocol) -> &'static str {
    match protocol {
        Protocol::XBoard => "xboard",
        _ => "uci",
    }
}

impl Config {
    /// Resolves the configuration from the real environment (a few `stat`
    /// calls; in portable mode it may create the folder next to the program).
    #[must_use]
    pub fn from_cli(cli: &Cli) -> Config {
        Self::resolve(cli, detect_inputs(cli.portable))
    }

    /// Resolves the configuration from injected facts (for tests).
    #[must_use]
    pub fn resolve(cli: &Cli, mut inputs: LayoutInputs) -> Config {
        let mut problems = Vec::new();
        if let Some(home) = &cli.home {
            match std::path::absolute(home) {
                Ok(home) => inputs.env_home = Some(home),
                Err(e) => problems.push(format!("--home {}: {}", home.display(), e.kind())),
            }
        }
        inputs.force_portable = cli.portable;
        let layout = resolve_layout(&inputs, is_writable_dir);
        let config_dir = layout
            .dirs
            .as_ref()
            .map(|dirs| dirs.config.clone())
            .or_else(system_config_dir);

        let mut config = Config {
            root: layout.root,
            layout_mode: layout.mode,
            layout_warnings: layout.warnings,
            config_dir,
            allow_dirs: cli.allow_dir.clone(),
            write_dirs: cli.write_dir.clone(),
            exposure: Exposure {
                toolsets: cli
                    .toolsets
                    .iter()
                    .map(|group| Group::from(*group))
                    .collect(),
                read_only: cli.read_only,
            },
            engine: cli.engine.clone(),
            threads: cli.threads.unwrap_or_else(default_threads),
            hash_mb: cli.hash_mb.unwrap_or(DEFAULT_HASH_MB),
            max_search_secs: cli.max_search_secs.unwrap_or(DEFAULT_MAX_SEARCH_SECS),
            eco_file: cli.eco_file.clone(),
            syzygy_dirs: cli.syzygy_dir.clone(),
            allow_network: cli.allow_network,
            log_file: cli.log_file.clone(),
            engines: Vec::new(),
            bases: Vec::new(),
            problems,
        };
        config.read_preferences();
        config.read_engines();
        config.read_databases();
        config
    }

    /// Reads the two settings the server uses from `preferences.toml`: the ECO
    /// file and the local tablebase folders. Nothing else is kept.
    fn read_preferences(&mut self) {
        let Some(dir) = &self.config_dir else { return };
        let path = dir.join("preferences.toml");
        let text = match read_settings(&path) {
            Ok(Some(text)) => text,
            Ok(None) => return,
            Err(problem) => {
                self.problems.push(problem);
                return;
            }
        };
        let loaded = mychess_app::load_preferences(&text);
        if !loaded.issues.is_empty() {
            tracing::warn!(
                issues = loaded.issues.len(),
                "preferences.toml has problems; defaults used for them"
            );
        }
        if self.eco_file.is_none() {
            self.eco_file.clone_from(&loaded.prefs.files.eco_file);
        }
        if loaded.prefs.tablebase.local {
            for dir in loaded.prefs.tablebase.directories.iter().map(PathBuf::from) {
                if !self.syzygy_dirs.contains(&dir) {
                    self.syzygy_dirs.push(dir);
                }
            }
        }
    }

    /// Reads `engines.toml` (without the `.corrupt` copy that
    /// `load_engine_file` would make) and looks in `MyChess/Engine/`.
    fn read_engines(&mut self) {
        let mut list = EngineList::new();
        if let Some(dir) = &self.config_dir {
            match read_settings(&dir.join("engines.toml")) {
                Ok(Some(text)) => match load_engine_list(&text) {
                    Ok(loaded) => list = loaded.list,
                    Err(e) => self.problems.push(format!("engines.toml: {e}")),
                },
                Ok(None) => {}
                Err(problem) => self.problems.push(problem),
            }
        }
        for entry in list.engines() {
            self.engines.push(EngineSummary {
                name: entry.name.clone(),
                protocol: protocol_name(entry.protocol),
                command: entry.command.clone(),
                exists: executable_exists(&entry.command),
                source: EngineSource::Configured,
                draft: entry.to_draft(),
            });
        }
        if let Some(root) = &self.root {
            for found in find_bundled_engines(&engine_folder(root)) {
                if self
                    .engines
                    .iter()
                    .any(|e| e.name.eq_ignore_ascii_case(&found.name))
                {
                    continue;
                }
                self.engines.push(EngineSummary {
                    protocol: "uci",
                    exists: found.path.is_file(),
                    draft: EngineDraft::new(found.name.clone(), found.path.clone()),
                    command: found.path,
                    name: found.name,
                    source: EngineSource::Bundled,
                });
            }
        }
    }

    /// Looks for the databases in `MyChess/Databases/` and in the extra read
    /// roots: the `.si4`, `.pgn` and `.pgn.gz` files of each root and of its
    /// subfolders, at most [`MAX_BASES`] of them (spec section 6.8). Only the
    /// names are read here; a file is opened when a tool first reads it
    /// (D4707).
    fn read_databases(&mut self) {
        let sandbox = self.sandbox();
        let mut roots: Vec<PathBuf> = Vec::new();
        if let Some(root) = &self.root {
            roots.push(root.join("Databases"));
        }
        roots.extend(self.allow_dirs.iter().cloned());
        let mut taken: Vec<String> = Vec::new();
        let mut seen: Vec<PathBuf> = Vec::new();
        let mut full = false;
        for dir in &roots {
            for path in database_files(dir) {
                let identity = std::fs::canonicalize(&path).unwrap_or_else(|_| path.clone());
                if seen.contains(&identity) {
                    continue;
                }
                if self.bases.len() >= MAX_BASES {
                    full = true;
                    break;
                }
                seen.push(identity);
                let stem = base_stem(&path);
                let id = unique_base_id(&stem, &taken);
                taken.push(id.clone());
                self.bases.push(BaseSummary {
                    display: sandbox.display(&path),
                    format: base_format(&path),
                    name: stem,
                    id,
                    path,
                });
            }
            if full {
                break;
            }
        }
        if full {
            self.problems.push(format!(
                "more than {MAX_BASES} databases were found; only the first ones are offered"
            ));
        }
    }

    /// The databases the tools may read, each opened on the first call that
    /// reads it (D4707).
    #[must_use]
    fn allowed_bases(&self) -> Vec<AllowedBase> {
        self.bases
            .iter()
            .map(|base| {
                AllowedBase::from_file(
                    base.id.clone(),
                    base.name.clone(),
                    base.format,
                    base.display.clone(),
                    base.path.clone(),
                )
            })
            .collect()
    }

    /// The context of the engine, database, opening and endgame tools: the
    /// engines of the list (the program is only ever chosen by name), the
    /// ceilings, a fresh pool (D4719, D4721), the databases found, the ECO
    /// file (read by the first call that needs it, D4729) and the Syzygy
    /// tables. The online tablebase is only offered with `--allow-network`
    /// (D4730); nothing here touches the network. The file sandbox goes in as
    /// the write target of `study_export`, the only tool that writes outside
    /// the studies folder (D4706), and the studies folder itself as the store
    /// of the study tools (D4804).
    #[must_use]
    pub fn tool_context(&self) -> ToolContext {
        let defaults = RunDefaults {
            low_priority: true,
            log_lines: 200,
            ..RunDefaults::default()
        };
        let engines = self
            .engines
            .iter()
            .map(|e| {
                AllowedEngine::new(e.name.clone(), e.draft.to_config(&defaults))
                    .with_available(e.exists)
            })
            .collect();
        let mut context = ToolContext::new(
            engines,
            self.engine.clone(),
            EngineLimits::new(self.max_search_secs, self.threads, self.hash_mb),
            EnginePool::new(),
        )
        .with_databases(self.allowed_bases())
        .with_tablebase(self.local_tables(), self.online_tables())
        .with_write_target(Arc::new(SandboxWriteTarget::new(self.sandbox())))
        .with_read_only(self.exposure.read_only);
        // `Studies/` is created by the first tool that writes (D4705).
        context = context.with_studies(
            self.root
                .as_ref()
                .map(|root| StudyStore::new(root.join("Studies"))),
        );
        if let Some(path) = &self.eco_file {
            context = context.with_eco(EcoHandle::from_file(path));
        }
        context
    }

    /// The Syzygy folders, opened by the first call of `endgame_probe`
    /// (`--check` reports the folders themselves). With none configured the
    /// tool answers `not_configured`.
    fn local_tables(&self) -> Option<TablebaseHandle> {
        (!self.syzygy_dirs.is_empty()).then(|| TablebaseHandle::from_dirs(self.syzygy_dirs.clone()))
    }

    /// The Lichess tablebase, only with `--allow-network` (D4730). Nothing
    /// is asked until a tool calls it.
    fn online_tables(&self) -> Option<OnlineTables> {
        self.allow_network.then(OnlineTables::lichess).flatten()
    }

    /// The roots of the file sandbox.
    #[must_use]
    pub fn sandbox_roots(&self) -> SandboxRoots {
        SandboxRoots {
            home: self.root.clone(),
            allow_dirs: self.allow_dirs.clone(),
            write_dirs: self.write_dirs.clone(),
        }
    }

    /// The file sandbox (D4706).
    #[must_use]
    pub fn sandbox(&self) -> Sandbox {
        Sandbox::new(&self.sandbox_roots())
    }

    /// Whether the online-game marker file exists now (any content locks, D4749).
    #[must_use]
    pub fn online_lock_active(&self) -> bool {
        self.config_dir
            .as_deref()
            .is_some_and(|dir| marker_path(dir).try_exists().unwrap_or(true))
    }

    /// The marker of an online game in progress, read now (`None` when absent or unreadable).
    #[must_use]
    pub fn online_marker(&self) -> Option<MarkerInfo> {
        self.config_dir.as_deref().and_then(read_marker)
    }
}

/// The database files under `dir`: its own and those of its subfolders
/// ([`MAX_BASE_DEPTH`] levels), sorted by path so one folder always gives the
/// same ids. A folder that cannot be read is skipped (`--check` reports it).
///
/// Nothing here may depend on the order `read_dir` happens to give: the ids
/// the model uses come from this order (and so do the `-2` suffixes of
/// [`unique_base_id`]), and they have to be the same on every run and every
/// machine. The subfolders are therefore walked by name, and the whole list
/// is sorted before the ceiling cuts it.
fn database_files(dir: &Path) -> Vec<PathBuf> {
    let mut found: Vec<PathBuf> = Vec::new();
    let mut folders: Vec<(PathBuf, usize)> = vec![(dir.to_path_buf(), 1)];
    while let Some((folder, depth)) = folders.pop() {
        let Ok(entries) = std::fs::read_dir(&folder) else {
            continue;
        };
        let mut files: Vec<PathBuf> = Vec::new();
        let mut subfolders: Vec<PathBuf> = Vec::new();
        for entry in entries.flatten() {
            let path = entry.path();
            let Ok(kind) = entry.file_type() else {
                continue;
            };
            if kind.is_dir() {
                if depth < MAX_BASE_DEPTH {
                    subfolders.push(path);
                }
            } else if is_database_file(&path) {
                files.push(path);
            }
            if found.len() + files.len() > MAX_BASES {
                break;
            }
        }
        files.sort();
        found.extend(files);
        // The stack is popped from the end: pushing the names backwards
        // reads the subfolders in the order of their names.
        subfolders.sort();
        folders.extend(
            subfolders
                .into_iter()
                .rev()
                .map(|path| (path, depth.saturating_add(1))),
        );
        if found.len() > MAX_BASES {
            break;
        }
    }
    found.sort();
    found.truncate(MAX_BASES);
    found
}

/// Whether `path` is named like a database file, whatever its case.
fn is_database_file(path: &Path) -> bool {
    let Some(name) = path.file_name().and_then(|name| name.to_str()) else {
        return false;
    };
    let lower = name.to_ascii_lowercase();
    BASE_EXTENSIONS
        .iter()
        .any(|ext| lower.len() > ext.len() + 1 && lower.ends_with(&format!(".{ext}")))
}

/// The kind of database `path` holds, from its name. The file systems of
/// Windows and macOS ignore case, so the extension is compared without it.
fn base_format(path: &Path) -> BaseFormat {
    let si4 = path
        .extension()
        .and_then(|ext| ext.to_str())
        .is_some_and(|ext| ext.eq_ignore_ascii_case("si4"));
    if si4 {
        BaseFormat::Si4
    } else {
        BaseFormat::Pgn
    }
}

/// The name of a database without its extension (`twic.pgn.gz` gives
/// `twic`).
fn base_stem(path: &Path) -> String {
    let name = path
        .file_name()
        .and_then(|name| name.to_str())
        .unwrap_or_default();
    let lower = name.to_ascii_lowercase();
    for ext in BASE_EXTENSIONS {
        if let Some(cut) = lower.strip_suffix(&format!(".{ext}")) {
            return name[..cut.len()].to_owned();
        }
    }
    name.to_owned()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn parse(args: &[&str]) -> Result<Cli, clap::Error> {
        Cli::try_parse_from(std::iter::once("mychess-mcp").chain(args.iter().copied()))
    }

    fn inputs(home: &Path) -> LayoutInputs {
        LayoutInputs {
            exe_dir: None,
            home_dir: Some(home.to_path_buf()),
            env_home: None,
            force_portable: false,
            flag_present: false,
        }
    }

    #[test]
    fn no_arguments_is_the_default_configuration() {
        let cli = parse(&[]).expect("parse");
        assert_eq!(cli, Cli::default());
        assert!(!cli.check);
    }

    #[test]
    fn every_option_of_the_spec_parses() {
        let cli = parse(&[
            "--home",
            "/h",
            "--portable",
            "--allow-dir",
            "/a",
            "--allow-dir",
            "/b",
            "--write-dir",
            "/w",
            "--read-only",
            "--toolsets",
            "position,db",
            "--engine",
            "Stockfish",
            "--threads",
            "4",
            "--hash-mb",
            "512",
            "--max-search-secs",
            "60",
            "--eco-file",
            "/x.eco",
            "--syzygy-dir",
            "/s",
            "--allow-network",
            "--log-file",
            "/l.log",
            "--check",
        ])
        .expect("parse");
        assert_eq!(cli.allow_dir.len(), 2);
        assert_eq!(cli.toolsets, vec![GroupArg::Position, GroupArg::Db]);
        assert_eq!(cli.threads, Some(4));
        assert_eq!(cli.max_search_secs, Some(60));
        assert!(cli.read_only && cli.portable && cli.allow_network && cli.check);
    }

    #[test]
    fn limits_and_unknown_groups_are_rejected() {
        assert!(parse(&["--max-search-secs", "121"]).is_err());
        assert!(parse(&["--max-search-secs", "0"]).is_err());
        assert!(parse(&["--threads", "0"]).is_err());
        assert!(parse(&["--toolsets", "position,nothing"]).is_err());
    }

    #[test]
    fn the_home_argument_beats_the_environment() {
        let dir = tempfile::tempdir().expect("tempdir");
        let cli = parse(&["--home", &dir.path().to_string_lossy()]).expect("parse");
        let mut inputs = inputs(Path::new("/nowhere"));
        inputs.env_home = Some(PathBuf::from("/from-env"));
        let config = Config::resolve(&cli, inputs);
        assert_eq!(config.root, Some(dir.path().join("MyChess")));
        assert_eq!(config.layout_mode, LayoutMode::EnvHome);
    }

    #[test]
    fn without_a_home_folder_the_root_is_missing() {
        let cli = Cli::default();
        let config = Config::resolve(&cli, LayoutInputs::default());
        assert_eq!(config.root, None);
        assert!(
            config
                .layout_warnings
                .contains(&LayoutWarning::NoHomeFolder)
        );
    }

    #[test]
    fn defaults_follow_the_spec() {
        let config = Config::resolve(&Cli::default(), LayoutInputs::default());
        assert_eq!(config.hash_mb, 256);
        assert_eq!(config.max_search_secs, 30);
        assert!((1..=8).contains(&config.threads));
        assert!(!config.allow_network);
        assert!(config.exposure.toolsets.is_empty() && !config.exposure.read_only);
    }

    #[test]
    fn bundled_engines_of_the_engine_folder_are_listed() {
        let dir = tempfile::tempdir().expect("tempdir");
        let engine_dir = dir.path().join("MyChess").join("Engine");
        std::fs::create_dir_all(&engine_dir).expect("mkdir");
        let exe = engine_dir.join(if cfg!(windows) {
            "stockfish.exe"
        } else {
            "stockfish"
        });
        std::fs::write(&exe, b"#!/bin/sh\n").expect("write");
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            std::fs::set_permissions(&exe, std::fs::Permissions::from_mode(0o755)).expect("chmod");
        }
        let cli = parse(&["--home", &dir.path().to_string_lossy()]).expect("parse");
        let config = Config::resolve(&cli, inputs(Path::new("/nowhere")));
        assert!(
            config
                .engines
                .iter()
                .any(|e| e.name.eq_ignore_ascii_case("stockfish")
                    && e.source == EngineSource::Bundled
                    && e.exists),
            "{:?}",
            config.engines
        );
    }

    /// The ids the model uses come from the order of this list, so the order
    /// is the order of the paths, not the one `read_dir` happens to give.
    #[test]
    fn the_databases_are_found_in_the_order_of_their_paths() {
        let dir = tempfile::tempdir().expect("tempdir");
        let databases = dir.path().join("MyChess").join("Databases");
        // Created back to front on purpose: `read_dir` often answers in the
        // order the entries were made.
        std::fs::create_dir_all(databases.join("zz")).expect("mkdir");
        std::fs::write(databases.join("zz").join("alpha.si4"), b"x").expect("write");
        std::fs::create_dir_all(databases.join("aa")).expect("mkdir");
        std::fs::write(databases.join("aa").join("gamma.pgn"), b"x").expect("write");
        std::fs::write(databases.join("middle.si4"), b"x").expect("write");

        let cli = parse(&["--home", &dir.path().to_string_lossy()]).expect("parse");
        let config = Config::resolve(&cli, inputs(Path::new("/nowhere")));
        let ids: Vec<&str> = config.bases.iter().map(|base| base.id.as_str()).collect();
        assert_eq!(ids, vec!["gamma", "middle", "alpha"], "{:?}", config.bases);
    }

    /// Spec M10-1 section 6.8: the three extensions, in any case (the file
    /// systems of Windows and macOS ignore it), and nothing else.
    #[test]
    fn the_three_extensions_are_found_whatever_their_case() {
        let dir = tempfile::tempdir().expect("tempdir");
        let databases = dir.path().join("MyChess").join("Databases");
        std::fs::create_dir_all(&databases).expect("mkdir");
        for name in [
            "alpha.si4",
            "beta.SI4",
            "gamma.pgn",
            "delta.Pgn",
            "epsilon.pgn.gz",
            "zeta.PGN.GZ",
            "notes.txt",
            ".pgn",
        ] {
            std::fs::write(databases.join(name), b"x").expect("write");
        }

        let cli = parse(&["--home", &dir.path().to_string_lossy()]).expect("parse");
        let config = Config::resolve(&cli, inputs(Path::new("/nowhere")));
        let mut ids: Vec<&str> = config.bases.iter().map(|base| base.id.as_str()).collect();
        ids.sort_unstable();
        assert_eq!(
            ids,
            vec!["alpha", "beta", "delta", "epsilon", "gamma", "zeta"],
            "{:?}",
            config.bases
        );
        let si4: Vec<&str> = config
            .bases
            .iter()
            .filter(|base| base.format == BaseFormat::Si4)
            .map(|base| base.id.as_str())
            .collect();
        assert_eq!(si4.len(), 2, "{si4:?}");
        assert!(si4.contains(&"alpha") && si4.contains(&"beta"), "{si4:?}");
    }

    #[test]
    fn the_tool_context_names_the_engines_and_applies_the_ceilings() {
        let dir = tempfile::tempdir().expect("tempdir");
        let engine_dir = dir.path().join("MyChess").join("Engine");
        std::fs::create_dir_all(&engine_dir).expect("mkdir");
        let exe = engine_dir.join(if cfg!(windows) {
            "stockfish.exe"
        } else {
            "stockfish"
        });
        std::fs::write(&exe, b"x").expect("write");
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            std::fs::set_permissions(&exe, std::fs::Permissions::from_mode(0o755)).expect("chmod");
        }
        let cli = parse(&[
            "--home",
            &dir.path().to_string_lossy(),
            "--max-search-secs",
            "60",
            "--threads",
            "3",
            "--engine",
            "stockfish",
        ])
        .expect("parse");
        let config = Config::resolve(&cli, inputs(Path::new("/nowhere")));
        let ctx = config.tool_context();
        assert_eq!(ctx.default_name(), Some("stockfish"));
        assert_eq!(ctx.limits().max_seconds, 60);
        assert_eq!(ctx.limits().max_threads, 3);
        assert!(ctx.engines().iter().all(AllowedEngine::available));
    }

    #[test]
    fn settings_files_have_a_size_limit_and_a_utf8_check() {
        let dir = tempfile::tempdir().expect("tempdir");
        let bad = dir.path().join("bad.toml");
        std::fs::write(&bad, [0xff, 0xfe, 0x00]).expect("write");
        assert!(read_settings(&bad).is_err());
        assert_eq!(read_settings(&dir.path().join("none.toml")), Ok(None));
        let bom = dir.path().join("bom.toml");
        std::fs::write(&bom, b"\xef\xbb\xbfa = 1").expect("write");
        assert_eq!(read_settings(&bom), Ok(Some("a = 1".to_owned())));
    }
}
