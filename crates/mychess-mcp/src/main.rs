//! The `mychess-mcp` binary: MCP server over stdio, or `--check`.

use std::process::ExitCode;

use clap::Parser;
use mychess_mcp::{Cli, Config, check, logging, serve_stdio};

/// Writes `text` to stdout: only `--check` does this (D4743).
#[allow(clippy::print_stdout)]
fn print_check(text: &str) {
    print!("{text}");
}

/// Reports a start-up failure on stderr (stdout is the protocol's).
#[allow(clippy::print_stderr)]
fn fail(message: &str) {
    eprintln!("mychess-mcp: {message}");
}

fn main() -> ExitCode {
    // `--help`, `--version` and wrong options end here with clap's own exit
    // code (clap prints help and version to stdout; no server is started).
    let cli = Cli::parse();
    let config = Config::from_options(&cli.options());

    if cli.check {
        let (text, ok) = check::report(&config);
        print_check(&text);
        return if ok {
            ExitCode::SUCCESS
        } else {
            ExitCode::FAILURE
        };
    }

    if let Some(note) = logging::init(config.log_file.as_deref()) {
        tracing::warn!("{note}");
    }
    for warning in &config.layout_warnings {
        tracing::warn!(?warning, "MyChess folder");
    }
    for problem in &config.problems {
        tracing::warn!("{problem}");
    }

    let runtime = match tokio::runtime::Builder::new_multi_thread()
        .enable_all()
        .thread_name("mychess-mcp")
        .build()
    {
        Ok(runtime) => runtime,
        Err(e) => {
            fail(&format!("cannot start the async runtime: {e}"));
            return ExitCode::FAILURE;
        }
    };
    match runtime.block_on(serve_stdio(&config)) {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            tracing::error!("{e}");
            fail(&e.to_string());
            ExitCode::FAILURE
        }
    }
}
