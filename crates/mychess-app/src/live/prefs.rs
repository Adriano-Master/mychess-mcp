//! What the user configured about the live mode, in `[live]` (spec M10-2
//! section 4.1, D5108 and D5160).

use serde::Serialize;

/// Most origins kept in `[live] allowed_origins`.
pub const MAX_ALLOWED_ORIGINS: usize = 16;
/// Longest origin kept, in characters.
pub const MAX_ORIGIN_CHARS: usize = 256;

/// What the user configured about the live MCP mode, in `[live]`.
///
/// The token is not here, and never will be: it is made when the mode starts
/// and forgotten when it stops (D5109).
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize)]
pub struct LivePrefs {
    /// Whether the window serves the MCP tools over local HTTP. Off by
    /// default, and not kept across runs in this version (D5109): turning it
    /// on is always an explicit act.
    pub enabled: bool,
    /// The port to listen on; `0`, the default, lets the system choose an
    /// ephemeral one. A fixed port is for a client whose configuration file
    /// has to stay the same between runs.
    pub port: u16,
    /// The browser origins allowed to call the live mode. Empty, the default,
    /// refuses every request that carries an `Origin` at all, which is what
    /// an ordinary MCP client never sends.
    pub allowed_origins: Vec<String>,
}

impl LivePrefs {
    /// Trims the origins, drops the empty, the too long and the repeated
    /// ones and keeps at most [`MAX_ALLOWED_ORIGINS`].
    #[must_use]
    pub fn sanitized(mut self) -> LivePrefs {
        let mut seen: Vec<String> = Vec::new();
        for origin in std::mem::take(&mut self.allowed_origins) {
            let origin = origin.trim().to_owned();
            if origin.is_empty()
                || origin.chars().count() > MAX_ORIGIN_CHARS
                || seen.iter().any(|kept| kept.eq_ignore_ascii_case(&origin))
            {
                continue;
            }
            if seen.len() < MAX_ALLOWED_ORIGINS {
                seen.push(origin);
            }
        }
        self.allowed_origins = seen;
        self
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_live_mode_is_off_and_without_a_port_by_default() {
        let prefs = LivePrefs::default();
        assert!(!prefs.enabled, "no port is ever opened by default (D5108)");
        assert_eq!(prefs.port, 0, "the system chooses the port");
        assert_eq!(prefs.allowed_origins, [] as [String; 0]);
    }

    #[test]
    fn the_origins_are_trimmed_deduplicated_and_limited() {
        let prefs = LivePrefs {
            enabled: true,
            port: 51_234,
            allowed_origins: vec![
                "  http://studio.example  ".to_owned(),
                "http://studio.example".to_owned(),
                "HTTP://STUDIO.EXAMPLE".to_owned(),
                String::new(),
                "x".repeat(MAX_ORIGIN_CHARS + 1),
            ],
        }
        .sanitized();
        assert_eq!(prefs.allowed_origins, vec!["http://studio.example"]);
        assert_eq!(prefs.port, 51_234);
        assert!(prefs.enabled);
    }

    #[test]
    fn no_more_origins_than_the_ceiling_are_kept() {
        let prefs = LivePrefs {
            allowed_origins: (0..MAX_ALLOWED_ORIGINS + 5)
                .map(|n| format!("http://{n}.example"))
                .collect(),
            ..LivePrefs::default()
        }
        .sanitized();
        assert_eq!(prefs.allowed_origins.len(), MAX_ALLOWED_ORIGINS);
    }
}
