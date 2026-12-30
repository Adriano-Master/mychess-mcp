//! The presentation file `mcp-live.toml` (spec M10-2 section 4.3, D5111).
//!
//! While the live mode is on, the configuration folder holds a small file
//! with the URL, the token, the PID of the window and the time it started, so
//! that an MCP client can be pointed at the window without the user copying
//! anything by hand. Turning the live mode off deletes it.
//!
//! Whoever reads it checks that the server is still there before trusting the
//! token: a file left behind by a crash carries a dead one. The check is the
//! socket, not the PID (D5163): there is no portable way to ask whether a PID
//! is alive without a new dependency and `unsafe`, while a process that is
//! gone holds no port. The PID is written all the same, so the user can see
//! which window wrote the file.

use std::io::{Read, Write};
use std::net::{Ipv4Addr, Ipv6Addr, SocketAddr, TcpStream};
use std::path::{Path, PathBuf};
use std::time::Duration;

use serde::{Deserialize, Serialize};

use super::token::LiveToken;

/// The name of the file, in the directory of the preferences.
pub const PRESENTATION_FILE: &str = "mcp-live.toml";

/// Largest presentation file read, in bytes (as the online marker, D1332).
const MAX_PRESENTATION_BYTES: u64 = 4096;

/// How long [`Presentation::is_listening`] waits for the socket.
const PROBE_TIMEOUT: Duration = Duration::from_millis(250);

/// The header the file opens with, so that whoever finds it knows what it is.
const HEADER: &str =
    "# Written by MyChess while the live MCP mode is on. Deleted when it goes off.\n";

/// What the file holds.
#[derive(Debug, Serialize, Deserialize)]
struct PresentationFile {
    url: String,
    token: String,
    pid: u32,
    started: String,
}

/// The live mode, as a client discovers it.
#[derive(Clone)]
pub struct Presentation {
    /// The endpoint, for example `http://127.0.0.1:51234/mcp`.
    pub url: String,
    /// The bearer token of this session.
    pub token: LiveToken,
    /// The process that is serving.
    pub pid: u32,
    /// When it started, RFC 3339 in UTC.
    pub started: String,
}

impl std::fmt::Debug for Presentation {
    /// Writes the token as `***`, like [`LiveToken`] itself.
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Presentation")
            .field("url", &self.url)
            .field("token", &self.token)
            .field("pid", &self.pid)
            .field("started", &self.started)
            .finish()
    }
}

impl Presentation {
    /// The presentation of a server listening on `port` with `token`, as of
    /// now.
    #[must_use]
    pub fn new(port: u16, token: LiveToken) -> Presentation {
        Presentation {
            url: endpoint_url(port),
            token,
            pid: std::process::id(),
            started: mychess_app::study::now_rfc3339(),
        }
    }

    /// The port of [`Presentation::url`], when it reads as the endpoint of a
    /// live mode on loopback.
    #[must_use]
    pub fn port(&self) -> Option<u16> {
        let rest = self.url.strip_prefix("http://")?;
        let authority = rest.strip_suffix("/mcp")?;
        let port = match authority.rsplit_once(':') {
            Some((host, port)) if is_loopback_host(host) => port,
            _ => return None,
        };
        port.parse().ok()
    }

    /// Whether something answers on the port of the URL, which is what tells
    /// a live file from one a crash left behind (D5163).
    ///
    /// Blocking, and worth at most a quarter of a second per address: a host
    /// with an async runtime calls it from `spawn_blocking`.
    #[must_use]
    pub fn is_listening(&self) -> bool {
        let Some(port) = self.port() else {
            return false;
        };
        if self.pid == 0 {
            return false;
        }
        // The two loopback addresses the server binds, without a name lookup.
        let addresses = [
            SocketAddr::from((Ipv4Addr::LOCALHOST, port)),
            SocketAddr::from((Ipv6Addr::LOCALHOST, port)),
        ];
        addresses
            .iter()
            .any(|address| TcpStream::connect_timeout(address, PROBE_TIMEOUT).is_ok())
    }
}

/// The endpoint of a live mode listening on `port`.
#[must_use]
pub fn endpoint_url(port: u16) -> String {
    format!("http://127.0.0.1:{port}/mcp")
}

/// Whether `host` is a loopback name or address, as the `Host` rule of spec
/// 4.4 spells it.
fn is_loopback_host(host: &str) -> bool {
    host.eq_ignore_ascii_case("localhost")
        || host == "127.0.0.1"
        || host == "[::1]"
        || host == "::1"
}

/// The path of the presentation file inside `dir`.
#[must_use]
pub fn presentation_path(dir: &Path) -> PathBuf {
    dir.join(PRESENTATION_FILE)
}

/// Writes the presentation of `live` into `dir`, replacing an older one.
///
/// The file is written to a temporary name in the same directory and renamed
/// over the destination, so a reader never sees half of it; on Unix it is
/// created readable and writable by the owner only (`0600`).
///
/// # Errors
///
/// The I/O error of creating the directory, writing or renaming.
pub fn write_presentation(dir: &Path, live: &Presentation) -> std::io::Result<PathBuf> {
    std::fs::create_dir_all(dir)?;
    let body = toml::to_string(&PresentationFile {
        url: live.url.clone(),
        token: live.token.expose().to_owned(),
        pid: live.pid,
        started: live.started.clone(),
    })
    .map_err(std::io::Error::other)?;

    // The name carries the PID so two windows never fight over the temporary.
    let temporary = dir.join(format!("{PRESENTATION_FILE}.{}.tmp", std::process::id()));
    let mut options = std::fs::OpenOptions::new();
    options.write(true).create(true).truncate(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(0o600);
    }
    let write = |path: &Path| -> std::io::Result<()> {
        let mut file = options.open(path)?;
        file.write_all(HEADER.as_bytes())?;
        file.write_all(body.as_bytes())?;
        file.sync_all()
    };
    if let Err(error) = write(&temporary) {
        std::fs::remove_file(&temporary).ok();
        return Err(error);
    }
    let destination = presentation_path(dir);
    if let Err(error) = std::fs::rename(&temporary, &destination) {
        std::fs::remove_file(&temporary).ok();
        return Err(error);
    }
    Ok(destination)
}

/// Deletes the presentation file of `dir`; an absent file is fine.
///
/// # Errors
///
/// The I/O error, other than "not found".
pub fn remove_presentation(dir: &Path) -> std::io::Result<()> {
    match std::fs::remove_file(presentation_path(dir)) {
        Err(error) if error.kind() != std::io::ErrorKind::NotFound => Err(error),
        _ => Ok(()),
    }
}

/// Reads the presentation of `dir`.
///
/// An absent, oversized, unreadable or malformed file gives `None`, as does
/// one whose URL is not a loopback endpoint or whose token is not a plausible
/// one: a client falls back to asking the user, never to failing. A file that
/// parses still has to pass [`Presentation::is_listening`] before its token
/// is worth sending.
#[must_use]
pub fn read_presentation(dir: &Path) -> Option<Presentation> {
    let file = std::fs::File::open(presentation_path(dir)).ok()?;
    let mut text = String::new();
    file.take(MAX_PRESENTATION_BYTES)
        .read_to_string(&mut text)
        .ok()?;
    let parsed: PresentationFile = toml::from_str(&text).ok()?;
    let plausible_token = (16..=256).contains(&parsed.token.len())
        && parsed
            .token
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_');
    if !plausible_token {
        return None;
    }
    let live = Presentation {
        url: parsed.url,
        token: LiveToken::from_text(parsed.token),
        pid: parsed.pid,
        started: parsed.started.chars().take(32).collect(),
    };
    live.port().map(|_| live)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample(port: u16) -> Presentation {
        Presentation {
            url: endpoint_url(port),
            token: LiveToken::from_text("Zm9vYmFyZm9vYmFyZm9vYmFy"),
            pid: 4321,
            started: "2026-12-29T10:00:00Z".to_owned(),
        }
    }

    #[test]
    fn a_presentation_round_trips_and_removal_is_idempotent() {
        let dir = tempfile::tempdir().expect("dir");
        assert!(read_presentation(dir.path()).is_none());
        let path = write_presentation(dir.path(), &sample(51_234)).expect("write");
        assert_eq!(path, presentation_path(dir.path()));
        let read = read_presentation(dir.path()).expect("presentation");
        assert_eq!(read.url, "http://127.0.0.1:51234/mcp");
        assert_eq!(read.port(), Some(51_234));
        assert_eq!(read.pid, 4321);
        assert_eq!(read.started, "2026-12-29T10:00:00Z");
        assert!(read.token.matches("Zm9vYmFyZm9vYmFyZm9vYmFy"));
        remove_presentation(dir.path()).expect("remove");
        remove_presentation(dir.path()).expect("remove again");
        assert!(read_presentation(dir.path()).is_none());
    }

    #[test]
    fn writing_twice_replaces_the_file_and_leaves_no_temporary() {
        let dir = tempfile::tempdir().expect("dir");
        write_presentation(dir.path(), &sample(51_234)).expect("write");
        write_presentation(dir.path(), &sample(51_235)).expect("write again");
        let read = read_presentation(dir.path()).expect("presentation");
        assert_eq!(read.port(), Some(51_235));
        let names: Vec<String> = std::fs::read_dir(dir.path())
            .expect("read dir")
            .flatten()
            .map(|entry| entry.file_name().to_string_lossy().into_owned())
            .collect();
        assert_eq!(names, vec![PRESENTATION_FILE.to_owned()]);
    }

    #[cfg(unix)]
    #[test]
    fn the_file_is_readable_by_its_owner_only() {
        use std::os::unix::fs::PermissionsExt;
        let dir = tempfile::tempdir().expect("dir");
        let path = write_presentation(dir.path(), &sample(51_234)).expect("write");
        let mode = std::fs::metadata(&path)
            .expect("metadata")
            .permissions()
            .mode();
        assert_eq!(mode & 0o777, 0o600, "mode was {:o}", mode & 0o777);
    }

    #[test]
    fn the_header_says_what_the_file_is() {
        let dir = tempfile::tempdir().expect("dir");
        let path = write_presentation(dir.path(), &sample(51_234)).expect("write");
        let text = std::fs::read_to_string(path).expect("read");
        assert!(text.starts_with("# Written by MyChess"), "{text}");
    }

    #[test]
    fn a_malformed_or_foreign_file_is_refused() {
        let dir = tempfile::tempdir().expect("dir");
        let path = presentation_path(dir.path());
        for text in [
            "",
            "url = 3",
            "url = \"http://127.0.0.1:1/mcp\"",
            // No token.
            "url = \"http://127.0.0.1:1/mcp\"\npid = 1\nstarted = \"x\"",
            // A token that is not base64url.
            "url = \"http://127.0.0.1:1/mcp\"\ntoken = \"a b c d e f g h i j k l\"\npid = 1\nstarted = \"x\"",
            // A token far too short to be one of ours.
            "url = \"http://127.0.0.1:1/mcp\"\ntoken = \"short\"\npid = 1\nstarted = \"x\"",
            // Not loopback: a file that points somewhere else is not ours.
            "url = \"http://example.com:80/mcp\"\ntoken = \"Zm9vYmFyZm9vYmFyZm9vYmFy\"\npid = 1\nstarted = \"x\"",
            // Not the endpoint path.
            "url = \"http://127.0.0.1:1/\"\ntoken = \"Zm9vYmFyZm9vYmFyZm9vYmFy\"\npid = 1\nstarted = \"x\"",
            "\u{0}\u{1}",
        ] {
            std::fs::write(&path, text).expect("write");
            assert!(read_presentation(dir.path()).is_none(), "{text:?}");
        }
    }

    #[test]
    fn a_file_over_the_limit_is_refused() {
        let dir = tempfile::tempdir().expect("dir");
        let padding = "#".repeat(usize::try_from(MAX_PRESENTATION_BYTES).expect("fits") + 1);
        let text = format!(
            "{padding}\nurl = \"http://127.0.0.1:1/mcp\"\ntoken = \"Zm9vYmFyZm9vYmFyZm9vYmFy\"\npid = 1\nstarted = \"x\"\n"
        );
        std::fs::write(presentation_path(dir.path()), text).expect("write");
        assert!(read_presentation(dir.path()).is_none());
    }

    #[test]
    fn an_orphan_of_a_crash_is_not_listening() {
        let dir = tempfile::tempdir().expect("dir");
        // A port nothing listens on: the file parses, but its token is dead.
        let free = std::net::TcpListener::bind("127.0.0.1:0").expect("bind");
        let port = free.local_addr().expect("address").port();
        drop(free);
        write_presentation(dir.path(), &sample(port)).expect("write");
        let read = read_presentation(dir.path()).expect("presentation");
        assert!(!read.is_listening());
    }

    #[test]
    fn a_pid_of_zero_is_never_live() {
        let listener = std::net::TcpListener::bind("127.0.0.1:0").expect("bind");
        let port = listener.local_addr().expect("address").port();
        let mut live = sample(port);
        assert!(live.is_listening(), "the test's own listener answers");
        live.pid = 0;
        assert!(!live.is_listening());
    }

    #[test]
    fn debug_hides_the_token() {
        let text = format!("{:?}", sample(1));
        assert!(!text.contains("Zm9vYmFy"), "{text}");
        assert!(text.contains("***"), "{text}");
    }
}
