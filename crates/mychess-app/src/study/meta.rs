//! The `.study.toml` of a study (format document section 4): what PGN keeps
//! badly. Reading is tolerant — an unknown field is ignored, a missing one
//! takes its default and an unreadable file does not stop the study from
//! opening, because the PGN is the truth.

use std::fmt;
use std::str::FromStr;

use serde::{Deserialize, Serialize};

use super::{MAX_DESCRIPTION_CHARS, MAX_LANGUAGE_CHARS, MAX_NAME_CHARS};

/// The `format` field every `.study.toml` carries.
pub(super) const FORMAT: &str = "mychess-study";

/// The `version` this crate writes and reads.
pub(super) const VERSION: u32 = 1;

/// Which side the board shows at the bottom.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Orientation {
    /// White at the bottom.
    #[default]
    White,
    /// Black at the bottom.
    Black,
}

impl Orientation {
    /// The word the PGN tag and the TOML field use.
    #[must_use]
    pub fn as_str(self) -> &'static str {
        match self {
            Orientation::White => "white",
            Orientation::Black => "black",
        }
    }
}

impl fmt::Display for Orientation {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

impl FromStr for Orientation {
    type Err = ();

    fn from_str(text: &str) -> Result<Orientation, ()> {
        match text.trim().to_ascii_lowercase().as_str() {
            "white" | "w" => Ok(Orientation::White),
            "black" | "b" => Ok(Orientation::Black),
            _ => Err(()),
        }
    }
}

/// What the `.study.toml` holds.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StudyMeta {
    /// The name of the study, 1 to [`MAX_NAME_CHARS`] characters.
    pub name: String,
    /// What the study is about, at most [`MAX_DESCRIPTION_CHARS`].
    pub description: Option<String>,
    /// BCP 47 tag of the language of the content (`pt-BR`).
    pub language: Option<String>,
    /// The orientation new chapters take.
    pub orientation: Orientation,
    /// When the study was created (RFC 3339, UTC).
    pub created: String,
    /// When it was last written (RFC 3339, UTC).
    pub updated: String,
    /// The program that wrote it last.
    pub created_by: String,
    /// The file says a version this crate does not know: the study opens
    /// read-only (format document section 4.2).
    pub future_version: bool,
}

impl StudyMeta {
    /// Fresh metadata for a study named `name`, created now.
    #[must_use]
    pub fn new(name: impl Into<String>) -> StudyMeta {
        let now = now_rfc3339();
        StudyMeta {
            name: name.into(),
            description: None,
            language: None,
            orientation: Orientation::White,
            created: now.clone(),
            updated: now,
            created_by: created_by(),
            future_version: false,
        }
    }
}

/// The `created_by` of this build.
fn created_by() -> String {
    format!("mychess-mcp {}", env!("CARGO_PKG_VERSION"))
}

/// The file as serde sees it: every field optional, so a half-written or
/// hand-edited file still reads.
#[derive(Debug, Default, Deserialize)]
struct RawMeta {
    format: Option<String>,
    version: Option<u32>,
    name: Option<String>,
    description: Option<String>,
    language: Option<String>,
    orientation: Option<String>,
    created: Option<String>,
    updated: Option<String>,
    created_by: Option<String>,
}

/// What the file is written as.
#[derive(Debug, Serialize)]
struct FileMeta<'a> {
    format: &'a str,
    version: u32,
    name: &'a str,
    #[serde(skip_serializing_if = "Option::is_none")]
    description: Option<&'a str>,
    #[serde(skip_serializing_if = "Option::is_none")]
    language: Option<&'a str>,
    orientation: Orientation,
    created: &'a str,
    updated: &'a str,
    created_by: &'a str,
}

/// Reads a `.study.toml`, falling back to `defaults` field by field. The
/// warnings are for the model, never an error: the PGN is the truth.
pub(super) fn parse_meta(text: &str, defaults: StudyMeta) -> (StudyMeta, Vec<String>) {
    let mut warnings: Vec<String> = Vec::new();
    let raw: RawMeta = match toml::from_str(text) {
        Ok(raw) => raw,
        Err(error) => {
            warnings.push(format!(
                "the .study.toml could not be read ({}); the defaults of the PGN are used",
                first_line(&error.to_string())
            ));
            return (defaults, warnings);
        }
    };
    if raw.format.as_deref().is_some_and(|f| f != FORMAT) {
        warnings.push("the .study.toml does not say format = \"mychess-study\"".to_owned());
    }
    let future_version = raw.version.is_some_and(|version| version > VERSION);
    if future_version {
        warnings.push(
            "the .study.toml was written by a newer MyChess: the study is read-only".to_owned(),
        );
    }
    let mut clip = |value: Option<String>, limit: usize, what: &str| -> Option<String> {
        let value = value
            .map(|text| text.trim().to_owned())
            .filter(|t| !t.is_empty())?;
        if value.chars().count() > limit {
            warnings.push(format!(
                "the {what} of the .study.toml is longer than {limit} characters and was cut"
            ));
            return Some(value.chars().take(limit).collect());
        }
        Some(value)
    };
    let mut meta = StudyMeta {
        name: defaults.name,
        description: None,
        language: None,
        orientation: defaults.orientation,
        created: defaults.created,
        updated: defaults.updated,
        created_by: defaults.created_by,
        future_version,
    };
    if let Some(name) = clip(raw.name, MAX_NAME_CHARS, "name") {
        meta.name = name;
    }
    meta.description = clip(raw.description, MAX_DESCRIPTION_CHARS, "description");
    meta.language = clip(raw.language, MAX_LANGUAGE_CHARS, "language");
    if let Some(text) = raw.orientation {
        match text.parse() {
            Ok(orientation) => meta.orientation = orientation,
            Err(()) => warnings.push(format!(
                "the orientation \"{}\" of the .study.toml is neither white nor black",
                text.chars().take(16).collect::<String>()
            )),
        }
    }
    if let Some(created) = raw.created.filter(|t| !t.trim().is_empty()) {
        meta.created = created;
    }
    if let Some(updated) = raw.updated.filter(|t| !t.trim().is_empty()) {
        meta.updated = updated;
    }
    if let Some(by) = raw.created_by.filter(|t| !t.trim().is_empty()) {
        meta.created_by = by;
    }
    (meta, warnings)
}

/// The text of a `.study.toml`.
pub(super) fn render_meta(meta: &StudyMeta) -> Result<String, toml::ser::Error> {
    toml::to_string_pretty(&FileMeta {
        format: FORMAT,
        version: VERSION,
        name: &meta.name,
        description: meta.description.as_deref(),
        language: meta.language.as_deref(),
        orientation: meta.orientation,
        created: &meta.created,
        updated: &meta.updated,
        created_by: &meta.created_by,
    })
}

/// The first line of a message, for a warning that goes to a model.
fn first_line(text: &str) -> String {
    text.lines().next().unwrap_or_default().trim().to_owned()
}

/// Now, as RFC 3339 in UTC (`2026-12-27T14:05:00Z`).
#[must_use]
pub fn now_rfc3339() -> String {
    let seconds = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .ok()
        .and_then(|d| i64::try_from(d.as_secs()).ok())
        .unwrap_or(0);
    rfc3339_of_unix(seconds)
}

/// A Unix time as RFC 3339 in UTC, with the days-from-civil algorithm of
/// Howard Hinnant (the same one the app uses for PGN dates).
///
/// ```
/// use mychess_app::study::rfc3339_of_unix;
///
/// assert_eq!(rfc3339_of_unix(0), "1970-01-01T00:00:00Z");
/// assert_eq!(rfc3339_of_unix(1_767_225_600), "2026-01-01T00:00:00Z");
/// ```
#[must_use]
pub fn rfc3339_of_unix(seconds: i64) -> String {
    let days = seconds.div_euclid(86_400);
    let time = seconds.rem_euclid(86_400);
    let shifted = days + 719_468;
    let era = shifted.div_euclid(146_097);
    let day_of_era = shifted.rem_euclid(146_097);
    let year_of_era =
        (day_of_era - day_of_era / 1460 + day_of_era / 36_524 - day_of_era / 146_096) / 365;
    let day_of_year = day_of_era - (365 * year_of_era + year_of_era / 4 - year_of_era / 100);
    let shifted_month = (5 * day_of_year + 2) / 153;
    let day = day_of_year - (153 * shifted_month + 2) / 5 + 1;
    let month = if shifted_month < 10 {
        shifted_month + 3
    } else {
        shifted_month - 9
    };
    let year = year_of_era + era * 400 + i64::from(month <= 2);
    format!(
        "{year:04}-{month:02}-{day:02}T{:02}:{:02}:{:02}Z",
        time / 3600,
        (time / 60) % 60,
        time % 60
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    fn defaults() -> StudyMeta {
        StudyMeta {
            name: "fallback".to_owned(),
            description: None,
            language: None,
            orientation: Orientation::White,
            created: "2026-01-01T00:00:00Z".to_owned(),
            updated: "2026-01-02T00:00:00Z".to_owned(),
            created_by: "test".to_owned(),
            future_version: false,
        }
    }

    #[test]
    fn a_whole_file_reads_back_as_written() {
        let mut meta = StudyMeta::new("Najdorf: 6.Bg5");
        meta.description = Some("Main lines.".to_owned());
        meta.language = Some("pt-BR".to_owned());
        meta.orientation = Orientation::Black;
        let text = render_meta(&meta).expect("render");
        let (read, warnings) = parse_meta(&text, defaults());
        assert_eq!(read, meta);
        assert!(warnings.is_empty(), "{warnings:?}");
    }

    #[test]
    fn an_unknown_field_is_ignored_and_a_missing_one_takes_the_default() {
        let text = "format = \"mychess-study\"\nversion = 1\nmood = \"happy\"\n";
        let (meta, warnings) = parse_meta(text, defaults());
        assert_eq!(meta.name, "fallback");
        assert_eq!(meta.created, "2026-01-01T00:00:00Z");
        assert!(warnings.is_empty(), "{warnings:?}");
    }

    #[test]
    fn a_file_that_does_not_parse_leaves_the_defaults_with_a_warning() {
        let (meta, warnings) = parse_meta("name = \n", defaults());
        assert_eq!(meta, defaults());
        assert_eq!(warnings.len(), 1, "{warnings:?}");
        assert!(warnings[0].contains("could not be read"), "{warnings:?}");
    }

    #[test]
    fn a_newer_version_makes_the_study_read_only() {
        let text = format!("format = \"{FORMAT}\"\nversion = {}\n", VERSION + 1);
        let (meta, warnings) = parse_meta(&text, defaults());
        assert!(meta.future_version);
        assert!(
            warnings.iter().any(|w| w.contains("read-only")),
            "{warnings:?}"
        );
    }

    #[test]
    fn a_long_name_is_cut_with_a_warning() {
        let text = format!("name = \"{}\"\n", "x".repeat(MAX_NAME_CHARS + 10));
        let (meta, warnings) = parse_meta(&text, defaults());
        assert_eq!(meta.name.chars().count(), MAX_NAME_CHARS);
        assert!(warnings.iter().any(|w| w.contains("cut")), "{warnings:?}");
    }

    #[test]
    fn an_orientation_that_is_not_a_side_is_a_warning() {
        let (meta, warnings) = parse_meta("orientation = \"up\"\n", defaults());
        assert_eq!(meta.orientation, Orientation::White);
        assert_eq!(warnings.len(), 1, "{warnings:?}");
    }

    #[test]
    fn the_timestamp_is_rfc_3339_in_utc() {
        assert_eq!(rfc3339_of_unix(1_767_312_645), "2026-01-02T00:10:45Z");
        assert_eq!(rfc3339_of_unix(-1), "1969-12-31T23:59:59Z");
        let now = now_rfc3339();
        assert!(now.ends_with('Z') && now.len() == 20, "{now}");
    }
}
