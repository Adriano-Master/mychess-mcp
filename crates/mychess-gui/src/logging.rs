//! Logging of the `mychess` executable (D5048).
//!
//! `tracing` writes to `stderr`, at the level of `RUST_LOG` (default
//! `warn`), and with `--log-file` also to a file, at `info` unless `RUST_LOG`
//! says otherwise. A program started from the desktop menu has no terminal
//! to read, so the file is the only way to see what happened: the per-call
//! lines of the assistant tools and of the model live there.
//!
//! The file itself, with its rotation, is `mychess_app::logging`, shared
//! with the MCP server.

use std::io;
use std::path::Path;

use mychess_app::logging::LogFile;
use tracing_subscriber::EnvFilter;
use tracing_subscriber::fmt::MakeWriter;
use tracing_subscriber::prelude::*;

/// Hands a clone of the log file to every event. The impl cannot live in
/// `mychess_app` (orphan rule), and it is three lines.
#[derive(Clone)]
struct Writer(LogFile);

impl<'a> MakeWriter<'a> for Writer {
    type Writer = LogFile;

    fn make_writer(&'a self) -> LogFile {
        self.0.clone()
    }
}

/// Installs the global subscriber. Returns a note when `--log-file` could not
/// be opened; logging to `stderr` works either way, so the program goes on.
#[must_use]
pub fn init(log_file: Option<&Path>) -> Option<String> {
    let from_env = || EnvFilter::try_from_default_env().ok();
    let stderr_layer = tracing_subscriber::fmt::layer()
        .with_writer(io::stderr)
        .with_filter(from_env().unwrap_or_else(|| EnvFilter::new("warn")));
    let mut note = None;
    let file_layer = log_file.and_then(|path| match LogFile::open(path) {
        Ok(file) => Some(
            tracing_subscriber::fmt::layer()
                .with_writer(Writer(file))
                .with_ansi(false)
                .with_filter(from_env().unwrap_or_else(|| EnvFilter::new("info"))),
        ),
        Err(error) => {
            note = Some(format!(
                "cannot open the log file {}: {}",
                path.display(),
                error.kind()
            ));
            None
        }
    });
    // A second `init` (tests) is not an error worth reporting.
    tracing_subscriber::registry()
        .with(stderr_layer)
        .with(file_layer)
        .try_init()
        .ok();
    note
}
