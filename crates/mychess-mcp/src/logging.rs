//! Logging (D4742): `tracing` to `stderr` and, with `--log-file`, to a file.
//!
//! `stdout` belongs to the protocol, so nothing here ever touches it. The
//! `stderr` level comes from `RUST_LOG` (default `warn`); the file gets the
//! per-call lines (`info`) unless `RUST_LOG` is set. The file is moved to
//! `<name>.1` when it reaches [`MAX_LOG_BYTES`].

use std::fs::{File, OpenOptions};
use std::io::{self, Write};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, PoisonError};

use tracing_subscriber::EnvFilter;
use tracing_subscriber::fmt::MakeWriter;
use tracing_subscriber::prelude::*;

/// Size at which the log file is restarted, in bytes.
pub const MAX_LOG_BYTES: u64 = 5 << 20;

struct Inner {
    path: PathBuf,
    /// `None` only while the file is being rotated.
    file: Option<File>,
    written: u64,
}

fn open_append(path: &Path) -> io::Result<File> {
    OpenOptions::new().create(true).append(true).open(path)
}

impl Inner {
    fn open(path: &Path) -> io::Result<Inner> {
        if let Some(parent) = path.parent().filter(|p| !p.as_os_str().is_empty()) {
            std::fs::create_dir_all(parent)?;
        }
        let size = std::fs::metadata(path).map_or(0, |m| m.len());
        if size >= MAX_LOG_BYTES {
            // A failed rename must not keep the log from opening: append to the old file.
            drop(rotate(path));
        }
        let file = open_append(path)?;
        let written = file.metadata().map_or(0, |m| m.len());
        Ok(Inner {
            path: path.to_path_buf(),
            file: Some(file),
            written,
        })
    }

    fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
        if self.written >= MAX_LOG_BYTES {
            // Close the handle first: Windows cannot rename an open file.
            self.file = None;
            // A failed rename must not stop the log: keep appending to the same file.
            drop(rotate(&self.path));
            self.file = Some(open_append(&self.path)?);
            self.written = 0;
        }
        let file = self
            .file
            .as_mut()
            .ok_or_else(|| io::Error::other("the log file is closed"))?;
        let n = file.write(buf)?;
        self.written += n as u64;
        Ok(n)
    }
}

fn rotate(path: &Path) -> io::Result<()> {
    let mut name = path.as_os_str().to_os_string();
    name.push(".1");
    std::fs::rename(path, PathBuf::from(name))
}

/// A shared handle to the log file.
#[derive(Clone)]
pub struct LogFile(Arc<Mutex<Inner>>);

impl LogFile {
    /// Opens (creating folders and rotating when needed) the log file.
    ///
    /// # Errors
    ///
    /// The I/O error.
    pub fn open(path: &Path) -> io::Result<LogFile> {
        Ok(LogFile(Arc::new(Mutex::new(Inner::open(path)?))))
    }
}

impl Write for LogFile {
    fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
        self.0
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .write(buf)
    }

    fn flush(&mut self) -> io::Result<()> {
        match &mut self.0.lock().unwrap_or_else(PoisonError::into_inner).file {
            Some(file) => file.flush(),
            None => Ok(()),
        }
    }
}

impl<'a> MakeWriter<'a> for LogFile {
    type Writer = LogFile;

    fn make_writer(&'a self) -> Self::Writer {
        self.clone()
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
                .with_writer(file)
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_large_old_log_is_moved_aside_on_open() {
        let dir = tempfile::tempdir().expect("tempdir");
        let path = dir.path().join("logs").join("mcp.log");
        std::fs::create_dir_all(path.parent().expect("parent")).expect("mkdir");
        std::fs::write(
            &path,
            vec![b'x'; usize::try_from(MAX_LOG_BYTES).expect("fits")],
        )
        .expect("write");
        let mut log = LogFile::open(&path).expect("open");
        log.write_all(b"fresh\n").expect("write");
        log.flush().expect("flush");
        assert_eq!(std::fs::read_to_string(&path).expect("read"), "fresh\n");
        assert!(dir.path().join("logs").join("mcp.log.1").is_file());
    }

    #[test]
    fn the_file_restarts_while_running() {
        let dir = tempfile::tempdir().expect("tempdir");
        let path = dir.path().join("mcp.log");
        let mut log = LogFile::open(&path).expect("open");
        let chunk = vec![b'y'; 1 << 20];
        for _ in 0..6 {
            log.write_all(&chunk).expect("write");
        }
        log.write_all(b"tail\n").expect("write");
        log.flush().expect("flush");
        let size = std::fs::metadata(&path).expect("meta").len();
        assert!(size < MAX_LOG_BYTES, "size {size}");
        assert!(dir.path().join("mcp.log.1").is_file());
    }

    #[test]
    fn a_failed_rotation_keeps_the_log_going() {
        let dir = tempfile::tempdir().expect("tempdir");
        let path = dir.path().join("mcp.log");
        // `<log>.1` is a non-empty directory: the rename cannot succeed.
        let blocker = dir.path().join("mcp.log.1");
        std::fs::create_dir_all(blocker.join("inner")).expect("mkdir");
        let mut log = LogFile::open(&path).expect("open");
        let chunk = vec![b'z'; 1 << 20];
        for _ in 0..6 {
            log.write_all(&chunk).expect("write keeps working");
        }
        log.write_all(b"after\n").expect("write");
        log.flush().expect("flush");
        assert!(std::fs::read(&path).expect("read").ends_with(b"after\n"));
    }

    #[test]
    fn missing_folders_are_created() {
        let dir = tempfile::tempdir().expect("tempdir");
        let path = dir.path().join("a").join("b").join("x.log");
        assert!(LogFile::open(&path).is_ok());
    }
}
