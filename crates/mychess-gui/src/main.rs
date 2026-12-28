//! The `mychess` executable: command line, folders, logging, preferences and
//! the window.

// On Windows the release binaries are GUI-subsystem programs, so no console
// window opens beside the application. Debug builds keep the console (logs).
// A side effect: `--help` and `--version` print nowhere when started from a
// Windows terminal.
#![cfg_attr(all(windows, not(debug_assertions)), windows_subsystem = "windows")]

use anyhow::Context;
use mychess_gui::cli::{self, Cli};

fn main() -> anyhow::Result<()> {
    // `--help`, `--version` and wrong options end here with their own exit
    // code (0 for the first two, 2 for a mistake).
    let cli = match Cli::parse_args(std::env::args_os()) {
        Ok(cli) => cli,
        Err(error) => error.exit(),
    };
    // `stderr` always, and the file of `--log-file` when there is one: a
    // program started from the desktop menu has no terminal to read (D5048).
    let note = mychess_gui::logging::init(cli.log_file.as_deref());
    if let Some(note) = note {
        tracing::warn!("{note}");
    }
    // Where the files live (portable mode moves the configuration too); it
    // must be settled before anything asks for a path.
    let layout = cli::resolve(&cli);
    if let Some(dirs) = layout.dirs.clone() {
        mychess_app::start::install_app_dirs(dirs);
    }
    for warning in &layout.warnings {
        tracing::warn!(?warning, "start-up folders");
    }
    let launch = cli::start_info(&cli, &layout);
    // The sound sink: silent when there is no audio device (spec M8-11).
    mychess_gui::audio::install();
    let prefs_path = mychess_gui::default_preferences_path();
    mychess_gui::run(prefs_path, Some(launch)).context("the user interface stopped with an error")
}
