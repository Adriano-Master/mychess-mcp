//! The command line of the `mychess-mcp` binary (spec 4.1).
//!
//! `clap` stops here: the server library takes a plain [`Options`], which the
//! window fills from the preferences instead (ADR 0022).

use std::path::PathBuf;

use clap::{Parser, ValueEnum};
use mychess_mcp_server::Options;
use mychess_mcp_server::config::Group;

/// A tool group as written on the command line (`--toolsets`).
///
/// `mychess_app::llm_tools::Group` cannot derive `clap::ValueEnum` (the app has
/// no `clap`), so the command line has this twin; [`From`] converts. The
/// names and help texts are the ones the CLI always had.
#[derive(Debug, Clone, Copy, PartialEq, Eq, ValueEnum)]
pub enum GroupArg {
    /// Position facts and move validation.
    Position,
    /// Engine analysis.
    Engine,
    /// Study authoring.
    Study,
    /// Opening identification and exploration.
    Opening,
    /// Endgame tablebases.
    Endgame,
    /// Databases.
    Db,
    /// Game review and jobs.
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
    /// Default engine, by the name in engines.toml.
    #[arg(long, value_name = "NAME")]
    pub engine: Option<String>,
    /// Ceiling of threads per engine (default: half the cores, at most 8).
    #[arg(long, value_name = "N", value_parser = clap::value_parser!(u32).range(1..=1024))]
    pub threads: Option<u32>,
    /// Ceiling of hash per engine in MiB (default 256).
    #[arg(long = "hash-mb", value_name = "N", value_parser = clap::value_parser!(u32).range(1..=1_048_576))]
    pub hash_mb: Option<u32>,
    /// Ceiling of one engine search in seconds (default 30, at most 120).
    #[arg(long = "max-search-secs", value_name = "N", value_parser = clap::value_parser!(u32).range(1..=120))]
    pub max_search_secs: Option<u32>,
    /// Opening (.eco) file. Default: the one in the app's preferences.
    #[arg(long = "eco-file", value_name = "FILE")]
    pub eco_file: Option<PathBuf>,
    /// Extra Syzygy tablebase folder; repeatable.
    #[arg(long = "syzygy-dir", value_name = "DIR")]
    pub syzygy_dir: Vec<PathBuf>,
    /// Allow the online Lichess tablebase (the only network use).
    #[arg(long = "allow-network")]
    pub allow_network: bool,
    /// Also write the log to this file (restarted at 5 MiB).
    #[arg(long = "log-file", value_name = "FILE")]
    pub log_file: Option<PathBuf>,
    /// Show the resolved configuration and exit (exit code 1 when something is wrong).
    #[arg(long)]
    pub check: bool,
}

impl Cli {
    /// What the server library is asked for. `--check` is not part of it: it
    /// is this binary's own behaviour.
    #[must_use]
    pub fn options(&self) -> Options {
        Options {
            home: self.home.clone(),
            portable: self.portable,
            allow_dirs: self.allow_dir.clone(),
            write_dirs: self.write_dir.clone(),
            read_only: self.read_only,
            toolsets: self.toolsets.iter().map(|g| Group::from(*g)).collect(),
            engine: self.engine.clone(),
            threads: self.threads,
            hash_mb: self.hash_mb,
            max_search_secs: self.max_search_secs,
            eco_file: self.eco_file.clone(),
            syzygy_dirs: self.syzygy_dir.clone(),
            allow_network: self.allow_network,
            log_file: self.log_file.clone(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn parse(args: &[&str]) -> Result<Cli, clap::Error> {
        Cli::try_parse_from(std::iter::once("mychess-mcp").chain(args.iter().copied()))
    }

    #[test]
    fn no_arguments_is_the_default_configuration() {
        let cli = parse(&[]).expect("parse");
        assert_eq!(cli, Cli::default());
        assert!(!cli.check);
        assert_eq!(cli.options(), Options::default());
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
    fn every_argument_reaches_the_server_options() {
        let cli = parse(&[
            "--home",
            "/h",
            "--portable",
            "--allow-dir",
            "/a",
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
        ])
        .expect("parse");
        let options = cli.options();
        assert_eq!(
            options,
            Options {
                home: Some(PathBuf::from("/h")),
                portable: true,
                allow_dirs: vec![PathBuf::from("/a")],
                write_dirs: vec![PathBuf::from("/w")],
                read_only: true,
                toolsets: vec![Group::Position, Group::Db],
                engine: Some("Stockfish".to_owned()),
                threads: Some(4),
                hash_mb: Some(512),
                max_search_secs: Some(60),
                eco_file: Some(PathBuf::from("/x.eco")),
                syzygy_dirs: vec![PathBuf::from("/s")],
                allow_network: true,
                log_file: Some(PathBuf::from("/l.log")),
            }
        );
    }
}
