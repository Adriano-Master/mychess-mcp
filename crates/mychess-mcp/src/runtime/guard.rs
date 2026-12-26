//! The online-game lock (D4731). The table of tool families lives in
//! `mychess_app::llm_tools` (`family_for`); this module reads the marker.
//!
//! While MyChess plays an online game it writes a marker file
//! (`online-active.toml`, `mychess_app::online::read_marker`). Every tool of an
//! assistive family answers `online_lock` while the marker exists, so an LLM
//! cannot be used to analyse a live game. The marker is read on **every** call
//! of such a tool: there is no cache and no way to switch the lock off.

use std::path::PathBuf;

use mychess_app::llm_tools::{ErrorCode, ToolError, family_for};
use mychess_app::online::{marker_path, read_marker};
use serde_json::{Map, Value};

/// Reads the marker in the configuration directory on every check.
#[derive(Debug, Clone, Default)]
pub struct Guard {
    config_dir: Option<PathBuf>,
}

impl Guard {
    /// A guard that looks for the marker in `config_dir` (`None`: never locked).
    #[must_use]
    pub fn new(config_dir: Option<PathBuf>) -> Self {
        if config_dir.is_none() {
            tracing::warn!(
                "no settings folder: the online-game lock cannot be checked, so it is not enforced"
            );
        }
        Self { config_dir }
    }

    /// Whether an online game is in progress.
    #[must_use]
    pub fn online_game_active(&self) -> bool {
        // Fail closed: only a definite "no such file" releases the lock; an
        // unreadable settings folder (or any stat error) keeps it.
        self.config_dir
            .as_deref()
            .is_some_and(|dir| marker_path(dir).try_exists().unwrap_or(true))
    }

    /// Checks the lock for a call of `tool` with `arguments`.
    ///
    /// # Errors
    ///
    /// `online_lock` when the tool is of an assistive family and a game is on.
    pub fn check(
        &self,
        tool: &str,
        arguments: Option<&Map<String, Value>>,
    ) -> Result<(), ToolError> {
        if family_for(tool, arguments).is_some() && self.online_game_active() {
            // The lock depends on the file existing (any content, even unreadable);
            // the content only enriches the message (D4749).
            let game = self
                .config_dir
                .as_deref()
                .and_then(read_marker)
                .map_or_else(String::new, |m| format!(" (game {})", m.game_id));
            return Err(ToolError::new(
                ErrorCode::OnlineLock,
                format!("An online game{game} is in progress in MyChess; analysis help is locked until it ends."),
            )
            .with_hint(
                "Stop and tell the user. Do not look for other ways to analyse this position.",
            ));
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use mychess_app::llm_tools::position::{DESCRIBE_NAME, VALIDATE_NAME};

    fn args(json: &str) -> Map<String, Value> {
        serde_json::from_str(json).expect("json object")
    }

    fn write_marker(dir: &std::path::Path) {
        std::fs::write(
            dir.join(mychess_app::online::MARKER_FILE),
            "game = \"abcd1234\"\ndate = \"2026-10-30\"\n",
        )
        .expect("write marker");
    }

    #[test]
    fn the_marker_is_read_on_every_call() {
        let dir = tempfile::tempdir().expect("tempdir");
        let guard = Guard::new(Some(dir.path().to_path_buf()));
        let full = args(r#"{"detail":"full"}"#);
        assert!(guard.check(DESCRIBE_NAME, Some(&full)).is_ok());
        write_marker(dir.path());
        let err = guard.check(DESCRIBE_NAME, Some(&full)).expect_err("locked");
        assert_eq!(err.code(), ErrorCode::OnlineLock);
        assert!(guard.check(DESCRIBE_NAME, Some(&args("{}"))).is_ok());
        assert!(guard.check(VALIDATE_NAME, None).is_ok());
        std::fs::remove_file(dir.path().join(mychess_app::online::MARKER_FILE)).expect("remove");
        assert!(guard.check(DESCRIBE_NAME, Some(&full)).is_ok());
    }

    #[test]
    fn a_malformed_marker_still_locks() {
        let dir = tempfile::tempdir().expect("tempdir");
        std::fs::write(
            dir.path().join(mychess_app::online::MARKER_FILE),
            "\u{0}garbage {{{",
        )
        .expect("write");
        let guard = Guard::new(Some(dir.path().to_path_buf()));
        let err = guard
            .check(DESCRIBE_NAME, Some(&args(r#"{"detail":"full"}"#)))
            .expect_err("locked");
        assert_eq!(err.code(), ErrorCode::OnlineLock);
    }

    #[cfg(unix)]
    #[test]
    fn an_unreadable_settings_folder_keeps_the_lock() {
        use std::os::unix::fs::PermissionsExt;
        let dir = tempfile::tempdir().expect("tempdir");
        let inner = dir.path().join("cfg");
        std::fs::create_dir(&inner).expect("mkdir");
        std::fs::set_permissions(&inner, std::fs::Permissions::from_mode(0o000)).expect("chmod");
        let probe = marker_path(&inner).try_exists();
        let guard = Guard::new(Some(inner.clone()));
        let result = guard.check(DESCRIBE_NAME, Some(&args(r#"{"detail":"full"}"#)));
        std::fs::set_permissions(&inner, std::fs::Permissions::from_mode(0o755)).expect("chmod");
        if probe.is_ok() {
            return; // running as root: the stat does not fail, nothing to test
        }
        assert_eq!(
            result.expect_err("fails closed").code(),
            ErrorCode::OnlineLock
        );
    }

    #[test]
    fn without_a_config_directory_nothing_is_locked() {
        let guard = Guard::new(None);
        assert!(
            guard
                .check(DESCRIBE_NAME, Some(&args(r#"{"detail":"full"}"#)))
                .is_ok()
        );
    }
}
