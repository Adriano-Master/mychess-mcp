//! `--check`: the resolved configuration as text (spec 4.2, D4743).
//!
//! This is the only place where the program writes free text to `stdout`, and
//! only because `--check` never opens the server.

use std::fmt::Write as _;
use std::path::Path;

use mychess_app::start::LayoutMode;

use crate::config::{Config, EngineSource};
use crate::sandbox::RootInfo;
use mychess_app::llm_tools::{BaseFormat, CATALOG, Group};

/// Most database entries listed.
const MAX_LISTED_FILES: usize = 50;

/// The text of `--check` and whether everything is fine.
#[must_use]
pub fn report(config: &Config) -> (String, bool) {
    let mut out = String::new();
    let mut problems: Vec<String> = config.problems.clone();
    let _ = writeln!(out, "mychess-mcp {}", env!("CARGO_PKG_VERSION"));
    folders(&mut out, config, &mut problems);
    files(&mut out, config);
    engines(&mut out, config, &mut problems);
    tablebase_and_eco(&mut out, config, &mut problems);
    tools(&mut out, config, &mut problems);
    if problems.is_empty() {
        let _ = writeln!(out, "Result: OK");
    } else {
        let _ = writeln!(out, "Problems:");
        for problem in &problems {
            let _ = writeln!(out, "  - {problem}");
        }
        let _ = writeln!(out, "Result: PROBLEMS FOUND");
    }
    (out, problems.is_empty())
}

/// The MyChess folder, the settings folder and the sandbox roots.
fn folders(out: &mut String, config: &Config, problems: &mut Vec<String>) {
    if let Some(root) = &config.root {
        let mode = match config.layout_mode {
            LayoutMode::Normal => "normal",
            LayoutMode::Portable => "portable",
            LayoutMode::EnvHome => "MYCHESS_HOME or --home",
        };
        let exists = root.is_dir();
        let _ = writeln!(
            out,
            "MyChess folder: {} ({mode}{})",
            root.display(),
            if exists { "" } else { ", DOES NOT EXIST" }
        );
        if !exists {
            problems.push(format!(
                "the MyChess folder {} does not exist",
                root.display()
            ));
        }
    } else {
        let _ = writeln!(out, "MyChess folder: none");
        problems.push("there is no MyChess folder (no home directory found)".to_owned());
    }
    let settings = config
        .config_dir
        .as_ref()
        .map_or_else(|| "none".to_owned(), |dir| dir.display().to_string());
    let _ = writeln!(out, "Settings folder: {settings}");
    let sandbox = config.sandbox();
    let _ = writeln!(out, "Read roots:");
    roots(out, &sandbox.read_roots());
    let _ = writeln!(out, "Write roots:");
    roots(out, &sandbox.write_roots());
    for dir in config.allow_dirs.iter().chain(&config.write_dirs) {
        if !dir.is_dir() {
            problems.push(format!("{} is not a folder", dir.display()));
        }
    }
}

/// The databases and books found. The databases are the ones the tools
/// offer, with the id the model names and the path as it sees it.
fn files(out: &mut String, config: &Config) {
    let _ = writeln!(out, "Databases:");
    if config.bases.is_empty() {
        let _ = writeln!(out, "  (none in MyChess/Databases or the extra read roots)");
    }
    for base in config.bases.iter().take(MAX_LISTED_FILES) {
        let kind = match base.format {
            BaseFormat::Si4 => "si4",
            BaseFormat::Pgn => "pgn",
            BaseFormat::Clipbase => "clipbase",
            // `BaseFormat` is non-exhaustive: a kind added later is named
            // after its serialisation, not left out of the report.
            _ => "other",
        };
        let _ = writeln!(out, "  {} [{kind}] {}", base.id, base.display);
    }
    if config.bases.len() > MAX_LISTED_FILES {
        let _ = writeln!(
            out,
            "  ... and {} more",
            config.bases.len() - MAX_LISTED_FILES
        );
    }
    let _ = writeln!(out, "Books:");
    if let Some(root) = &config.root {
        list_files(out, &root.join("Books"), &["bin"]);
    }
}

fn engines(out: &mut String, config: &Config, problems: &mut Vec<String>) {
    let _ = writeln!(out, "Engines:");
    if config.engines.is_empty() {
        let _ = writeln!(
            out,
            "  none (add one in MyChess or put it in MyChess/Engine/)"
        );
    }
    for engine in &config.engines {
        let origin = match engine.source {
            EngineSource::Configured => "engines.toml",
            EngineSource::Bundled => "Engine folder",
        };
        let _ = writeln!(
            out,
            "  {} [{}] {} ({origin}, {})",
            engine.name,
            engine.protocol,
            engine.command.display(),
            if engine.exists { "found" } else { "NOT FOUND" }
        );
    }
    if let Some(name) = &config.engine {
        if !config
            .engines
            .iter()
            .any(|e| e.name.eq_ignore_ascii_case(name))
        {
            problems.push(format!("--engine {name:?} is not an available engine"));
        }
        let _ = writeln!(out, "Default engine: {name}");
    }
    let _ = writeln!(
        out,
        "Limits: threads {}, hash {} MiB, search {} s",
        config.threads, config.hash_mb, config.max_search_secs
    );
}

fn tablebase_and_eco(out: &mut String, config: &Config, problems: &mut Vec<String>) {
    match &config.eco_file {
        Some(file) => {
            let exists = file.is_file();
            let _ = writeln!(
                out,
                "ECO file: {}{}",
                file.display(),
                if exists { "" } else { " (NOT FOUND)" }
            );
            if !exists {
                problems.push(format!("the ECO file {} does not exist", file.display()));
            }
        }
        None => {
            let _ = writeln!(out, "ECO file: not configured");
        }
    }
    if config.syzygy_dirs.is_empty() {
        let _ = writeln!(out, "Syzygy folders: none");
    } else {
        let _ = writeln!(out, "Syzygy folders:");
        for dir in &config.syzygy_dirs {
            let exists = dir.is_dir();
            let _ = writeln!(
                out,
                "  {}{}",
                dir.display(),
                if exists { "" } else { " (NOT FOUND)" }
            );
            if !exists {
                problems.push(format!(
                    "the Syzygy folder {} does not exist",
                    dir.display()
                ));
            }
        }
    }
    let _ = writeln!(
        out,
        "Network (online tablebase): {}",
        if config.allow_network {
            "allowed"
        } else {
            "off"
        }
    );
}

/// The exposed tools, the online-game marker and the log file.
fn tools(out: &mut String, config: &Config, problems: &mut Vec<String>) {
    let groups: Vec<String> = if config.exposure.toolsets.is_empty() {
        // Empty means every group but the window one, which needs a window.
        Group::ALL
            .iter()
            .filter(|group| **group != Group::Window)
            .map(ToString::to_string)
            .collect()
    } else {
        config
            .exposure
            .toolsets
            .iter()
            .map(ToString::to_string)
            .collect()
    };
    let _ = writeln!(
        out,
        "Toolsets: {}{}",
        groups.join(","),
        if config.exposure.read_only {
            " (read-only)"
        } else {
            ""
        }
    );
    let names = config.exposure.names();
    if names.is_empty() {
        problems.push("no tool is exposed: --toolsets and --read-only leave nothing".to_owned());
    }
    // The window group is not this host's: `--check` belongs to a server
    // without a window, so the total counts the tools it could serve (D5171).
    let total = CATALOG
        .iter()
        .filter(|tool| tool.group != Group::Window)
        .count();
    let _ = writeln!(
        out,
        "Tools exposed ({} of {}): {}",
        names.len(),
        total,
        names.join(", ")
    );
    if config.online_lock_active() {
        let game = config
            .online_marker()
            .map_or_else(String::new, |m| format!(" (game {})", m.game_id));
        let _ = writeln!(
            out,
            "Online game: IN PROGRESS{game}; assistance tools are locked"
        );
    } else if config.config_dir.is_none() {
        let _ = writeln!(
            out,
            "Online game: UNKNOWN (no settings folder; the lock cannot be checked and is not enforced)"
        );
    } else {
        let _ = writeln!(out, "Online game: none");
    }
    if let Some(file) = &config.log_file {
        let _ = writeln!(out, "Log file: {}", file.display());
    }
}

fn roots(out: &mut String, roots: &[RootInfo]) {
    if roots.is_empty() {
        let _ = writeln!(out, "  none");
    }
    for root in roots {
        let _ = writeln!(
            out,
            "  {}: {}{}",
            root.alias,
            root.path.display(),
            if root.exists {
                ""
            } else {
                " (does not exist yet)"
            }
        );
    }
}

/// Lists the files of `dir` (one level) whose name ends with one of `extensions`.
fn list_files(out: &mut String, dir: &Path, extensions: &[&str]) {
    let Ok(entries) = std::fs::read_dir(dir) else {
        let _ = writeln!(out, "  (cannot read {})", dir.display());
        return;
    };
    let mut names: Vec<String> = entries
        .flatten()
        .filter(|e| e.path().is_file())
        .map(|e| e.file_name().to_string_lossy().into_owned())
        .filter(|name| {
            let lower = name.to_ascii_lowercase();
            extensions
                .iter()
                .any(|ext| lower.ends_with(&format!(".{ext}")))
        })
        .collect();
    names.sort();
    if names.is_empty() {
        let _ = writeln!(out, "  (none in {})", dir.display());
    }
    for name in names.iter().take(MAX_LISTED_FILES) {
        let _ = writeln!(out, "  {name}");
    }
    if names.len() > MAX_LISTED_FILES {
        let _ = writeln!(out, "  ... and {} more", names.len() - MAX_LISTED_FILES);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::Options;
    use mychess_app::start::LayoutInputs;

    fn config_for(home: &Path, tweak: impl FnOnce(&mut Options)) -> Config {
        let mut options = Options {
            home: Some(home.to_path_buf()),
            ..Options::default()
        };
        tweak(&mut options);
        Config::resolve(&options, LayoutInputs::default())
    }

    #[test]
    fn a_missing_folder_is_a_problem() {
        let dir = tempfile::tempdir().expect("tempdir");
        let (text, ok) = report(&config_for(dir.path(), |_| {}));
        assert!(!ok, "{text}");
        assert!(text.contains("DOES NOT EXIST"), "{text}");
        assert!(text.contains("PROBLEMS FOUND"));
    }

    #[test]
    fn an_existing_folder_lists_databases_roots_and_tools() {
        let dir = tempfile::tempdir().expect("tempdir");
        let databases = dir.path().join("MyChess").join("Databases");
        std::fs::create_dir_all(&databases).expect("mkdir");
        std::fs::write(databases.join("twic.SI4"), b"x").expect("write");
        std::fs::write(databases.join("notes.txt"), b"x").expect("write");
        let (text, ok) = report(&config_for(dir.path(), |o| {
            o.toolsets = vec![Group::Position];
        }));
        assert!(ok, "{text}");
        // The id the model names, the kind and the path with its root alias;
        // the file is not opened to say that much.
        assert!(
            text.contains("twic [si4] home:Databases/twic.SI4") && !text.contains("notes.txt"),
            "{text}"
        );
        assert!(text.contains("home:"), "{text}");
        assert!(
            text.contains("Tools exposed (2 of 28): position_describe, moves_validate"),
            "{text}"
        );
        assert!(text.contains("Result: OK"));
        assert!(text.contains("Online game: none"));
    }

    #[test]
    fn every_group_exposes_at_least_one_tool() {
        let dir = tempfile::tempdir().expect("tempdir");
        std::fs::create_dir_all(dir.path().join("MyChess")).expect("mkdir");
        for group in Group::ALL {
            let (text, _) = report(&config_for(dir.path(), |o| o.toolsets = vec![group]));
            assert!(!text.contains("no tool is exposed"), "{group}: {text}");
        }
        let (text, ok) = report(&config_for(dir.path(), |o| {
            o.toolsets = vec![Group::Review];
        }));
        assert!(ok, "{text}");
        assert!(
            text.contains("Tools exposed (3 of 28): game_review, job_status, job_cancel"),
            "{text}"
        );
    }

    #[test]
    fn unknown_engine_and_missing_eco_are_reported() {
        let dir = tempfile::tempdir().expect("tempdir");
        std::fs::create_dir_all(dir.path().join("MyChess")).expect("mkdir");
        let eco = dir.path().join("missing.eco");
        let (text, ok) = report(&config_for(dir.path(), |o| {
            o.engine = Some("Nope".to_owned());
            o.eco_file = Some(eco.clone());
        }));
        assert!(!ok);
        assert!(
            text.contains("\"Nope\" is not an available engine"),
            "{text}"
        );
        assert!(text.contains("ECO file"), "{text}");
    }
}
