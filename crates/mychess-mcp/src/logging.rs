//! Logging (D4742): `tracing` to `stderr` and, with `--log-file`, to a file.
//!
//! `stdout` belongs to the protocol, so nothing here ever touches it. The
//! `stderr` level comes from `RUST_LOG` (default `warn`); the file gets the
//! per-call lines (`info`) unless `RUST_LOG` is set. The file itself (with
//! its rotation) is `mychess_app::logging`, shared with the app (D5048).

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
/// be opened (logging to `stderr` still works).
pub fn init(log_file: Option<&Path>) -> Option<String> {
    let from_env = || EnvFilter::try_from_default_env().ok();
    let stderr_layer = tracing_subscriber::fmt::layer()
        .with_writer(io::stderr)
        .with_ansi(false)
        .with_filter(from_env().unwrap_or_else(|| EnvFilter::new("warn")));
    let mut note = None;
    let file_layer = log_file.and_then(|path| match LogFile::open(path) {
        Ok(file) => Some(
            tracing_subscriber::fmt::layer()
                .with_writer(Writer(file))
                .with_ansi(false)
                .with_filter(from_env().unwrap_or_else(|| EnvFilter::new("info"))),
        ),
        Err(e) => {
            note = Some(format!(
                "cannot open the log file {}: {}",
                path.display(),
                e.kind()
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
