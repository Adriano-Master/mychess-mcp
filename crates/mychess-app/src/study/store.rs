//! The folder of studies: reading, writing and the revision (format
//! document sections 1, 3, 6 and 7; D4713, D4714).

use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use mychess_core::Game;
use mychess_pgn::read::{ReadOptions, parse_pgn_text};
use mychess_pgn::write::{WriteOptions, game_to_string};

use super::meta::{StudyMeta, parse_meta, render_meta};
use super::{MAX_CHAPTERS, MAX_META_BYTES, MAX_NODES_PER_CHAPTER, MAX_PGN_BYTES, valid_study_id};
use crate::fsutil::write_atomic;

/// The extension of the file that holds the chapters.
const PGN_EXT: &str = "pgn";

/// What the suffix of the metadata file looks like: `<id>.study.toml`.
const META_SUFFIX: &str = ".study.toml";

/// What can go wrong with a study on disk.
#[derive(Debug, thiserror::Error)]
pub enum StudyError {
    /// The id does not follow the rule of the format (section 2).
    #[error("\"{id}\" is not a study id")]
    InvalidId {
        /// The id as it was given, clipped.
        id: String,
    },
    /// No study of that id is in the folder.
    #[error("no study \"{id}\" in the studies folder")]
    NotFound {
        /// The id that was asked for.
        id: String,
    },
    /// A study of that id is already there.
    #[error("the study \"{id}\" already exists")]
    AlreadyExists {
        /// The id that is taken.
        id: String,
    },
    /// The PGN was written since it was read.
    #[error("the study changed since it was read (revision {current})")]
    RevisionConflict {
        /// The revision the file has now.
        current: String,
    },
    /// A ceiling of the format (section 7) was reached.
    #[error("{what} is over the limit of {limit}")]
    LimitExceeded {
        /// What was counted.
        what: String,
        /// The ceiling it passed.
        limit: usize,
    },
    /// The file cannot be read as a study.
    #[error("the study \"{id}\" cannot be read: {reason}")]
    Corrupt {
        /// The id of the study.
        id: String,
        /// Why it cannot be read.
        reason: String,
    },
    /// The study may only be read (a newer `.study.toml`).
    #[error("the study \"{id}\" is read-only: {reason}")]
    ReadOnly {
        /// The id of the study.
        id: String,
        /// Why it cannot be written.
        reason: String,
    },
    /// The file could not be read or written.
    #[error("i/o error on {path}")]
    Io {
        /// The file involved.
        path: PathBuf,
        /// What the system said.
        #[source]
        source: std::io::Error,
    },
}

/// The revision of a PGN: FNV-1a over its bytes, in 16 hexadecimal digits
/// (D4713). It does not depend on the `.study.toml`, so the same file always
/// gives the same revision, on every platform.
///
/// ```
/// use mychess_app::study::revision_of;
///
/// assert_eq!(revision_of(b""), "cbf29ce484222325");
/// assert_eq!(revision_of(b"a"), "af63dc4c8601ec8c");
/// assert_ne!(revision_of(b"x"), revision_of(b"y"));
/// ```
#[must_use]
pub fn revision_of(pgn: &[u8]) -> String {
    let mut hash: u64 = 0xcbf2_9ce4_8422_2325;
    for byte in pgn {
        hash ^= u64::from(*byte);
        hash = hash.wrapping_mul(0x0000_0100_0000_01b3);
    }
    format!("{hash:016x}")
}

/// A study in memory: the chapters as games, plus what the `.study.toml`
/// says. The `revision` is the one of the file it was read from (empty for a
/// study that was never written).
#[derive(Debug, Clone)]
pub struct Study {
    /// The id, which is the name of the file without its extension.
    pub id: String,
    /// What the `.study.toml` holds.
    pub meta: StudyMeta,
    /// The chapters, in the order of the file (chapter 1 is the first).
    pub chapters: Vec<Game>,
    /// The revision of the PGN as it was read.
    pub revision: String,
    /// What reading the files had to say: a hand-edited PGN, a `.study.toml`
    /// that does not parse. Data for the model, never an error.
    pub warnings: Vec<String>,
}

impl Study {
    /// The PGN of the whole study, as it is written to disk.
    ///
    /// # Errors
    ///
    /// [`StudyError::Corrupt`] when a chapter cannot be rendered.
    pub fn pgn(&self) -> Result<String, StudyError> {
        self.pgn_of(&(0..self.chapters.len()).collect::<Vec<usize>>())
    }

    /// The PGN of the chapters at `indexes` (0-based), in that order, with a
    /// blank line between them.
    ///
    /// # Errors
    ///
    /// [`StudyError::Corrupt`] when a chapter cannot be rendered.
    pub fn pgn_of(&self, indexes: &[usize]) -> Result<String, StudyError> {
        let options = WriteOptions::default();
        let mut text = String::new();
        for index in indexes {
            let Some(game) = self.chapters.get(*index) else {
                continue;
            };
            if !text.is_empty() {
                text.push('\n');
            }
            let rendered = game_to_string(game, &options).map_err(|error| StudyError::Corrupt {
                id: self.id.clone(),
                reason: format!("chapter {} cannot be written ({error})", index + 1),
            })?;
            text.push_str(&rendered);
        }
        Ok(text)
    }
}

/// The folder the studies live in. Cheap to clone; holds no file open.
#[derive(Debug, Clone)]
pub struct StudyStore(Arc<PathBuf>);

impl StudyStore {
    /// A store over `dir` (`MyChess/Studies`). The folder is created on the
    /// first write, not here (D4705).
    #[must_use]
    pub fn new(dir: impl Into<PathBuf>) -> StudyStore {
        StudyStore(Arc::new(dir.into()))
    }

    /// The folder itself.
    #[must_use]
    pub fn dir(&self) -> &Path {
        self.0.as_path()
    }

    /// The PGN of a study.
    #[must_use]
    pub fn path_of(&self, id: &str) -> PathBuf {
        self.0.join(format!("{id}.{PGN_EXT}"))
    }

    /// The `.study.toml` of a study.
    #[must_use]
    pub fn meta_path_of(&self, id: &str) -> PathBuf {
        self.0.join(format!("{id}{META_SUFFIX}"))
    }

    /// The ids of the studies in the folder, sorted, taking every `.pgn`
    /// whose name is a valid id (the user may drop files in). A folder that
    /// does not exist holds no study.
    ///
    /// # Errors
    ///
    /// [`StudyError::Io`] when the folder cannot be listed.
    pub fn ids(&self) -> Result<Vec<String>, StudyError> {
        let entries = match fs::read_dir(self.dir()) {
            Ok(entries) => entries,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(Vec::new()),
            Err(source) => {
                return Err(StudyError::Io {
                    path: self.dir().to_path_buf(),
                    source,
                });
            }
        };
        let mut ids: Vec<String> = Vec::new();
        for entry in entries.flatten() {
            let path = entry.path();
            let is_pgn = path
                .extension()
                .and_then(|ext| ext.to_str())
                .is_some_and(|ext| ext.eq_ignore_ascii_case(PGN_EXT));
            if !is_pgn {
                continue;
            }
            let Some(stem) = path.file_stem().and_then(|stem| stem.to_str()) else {
                continue;
            };
            if valid_study_id(stem) {
                ids.push(stem.to_owned());
            }
        }
        // `read_dir` has no order of its own: the answer must not depend on
        // the file system.
        ids.sort();
        ids.dedup();
        Ok(ids)
    }

    /// When the PGN of `id` was last written, as Unix seconds; `None` when
    /// the file or the time is not there.
    #[must_use]
    pub fn modified_unix(&self, id: &str) -> Option<i64> {
        let modified = fs::metadata(self.path_of(id)).ok()?.modified().ok()?;
        let seconds = modified
            .duration_since(std::time::UNIX_EPOCH)
            .ok()?
            .as_secs();
        i64::try_from(seconds).ok()
    }

    /// Reads a study: the chapters from the PGN and the rest from the
    /// `.study.toml`, with defaults for whatever it does not say.
    ///
    /// # Errors
    ///
    /// [`StudyError::InvalidId`], [`StudyError::NotFound`],
    /// [`StudyError::Corrupt`] (a file over [`MAX_PGN_BYTES`] or no chapter
    /// at all) and [`StudyError::Io`].
    pub fn load(&self, id: &str) -> Result<Study, StudyError> {
        if !valid_study_id(id) {
            return Err(StudyError::InvalidId {
                id: id.chars().take(64).collect(),
            });
        }
        let path = self.path_of(id);
        let bytes = match fs::read(&path) {
            Ok(bytes) => bytes,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
                return Err(StudyError::NotFound { id: id.to_owned() });
            }
            Err(source) => return Err(StudyError::Io { path, source }),
        };
        if bytes.len() > MAX_PGN_BYTES {
            return Err(StudyError::Corrupt {
                id: id.to_owned(),
                reason: format!(
                    "the file has {} bytes, more than the {MAX_PGN_BYTES} a study may hold",
                    bytes.len()
                ),
            });
        }
        let revision = revision_of(&bytes);
        let text = String::from_utf8_lossy(&bytes);
        let mut warnings: Vec<String> = Vec::new();
        if matches!(text, std::borrow::Cow::Owned(_)) {
            warnings.push("the PGN is not valid UTF-8: the bad bytes were replaced".to_owned());
        }
        let parsed = parse_pgn_text(&text, &ReadOptions::default());
        let mut chapters: Vec<Game> = Vec::with_capacity(parsed.len());
        let mut diagnostics = 0_usize;
        for game in parsed {
            diagnostics += game.diagnostics.len();
            chapters.push(game.game);
        }
        if diagnostics > 0 {
            warnings.push(format!(
                "the PGN has {diagnostics} reading problem(s); they were read as well as possible"
            ));
        }
        if chapters.len() > MAX_CHAPTERS {
            warnings.push(format!(
                "the study has {} chapters, more than the {MAX_CHAPTERS} a study may hold: it cannot be written until it is split",
                chapters.len()
            ));
        }
        let fallback = fallback_meta(id, chapters.first(), self.modified_unix(id));
        let (meta, meta_warnings) = self.read_meta(id, fallback);
        warnings.extend(meta_warnings);
        Ok(Study {
            id: id.to_owned(),
            meta,
            chapters,
            revision,
            warnings,
        })
    }

    /// Creates an empty study (no chapter) and writes both files.
    ///
    /// # Errors
    ///
    /// [`StudyError::AlreadyExists`] when the id is taken, plus the errors of
    /// [`StudyStore::save`].
    pub fn create(&self, id: &str, meta: StudyMeta) -> Result<Study, StudyError> {
        if !valid_study_id(id) {
            return Err(StudyError::InvalidId {
                id: id.chars().take(64).collect(),
            });
        }
        if self.path_of(id).exists() {
            return Err(StudyError::AlreadyExists { id: id.to_owned() });
        }
        let mut study = Study {
            id: id.to_owned(),
            meta,
            chapters: Vec::new(),
            revision: String::new(),
            warnings: Vec::new(),
        };
        self.save(&mut study, None)?;
        Ok(study)
    }

    /// Writes the study: the PGN first (atomically, with the previous
    /// version in `<id>.pgn.bak`), then the `.study.toml`. `expected` is the
    /// revision the caller read; when it does not match what is on disk,
    /// nothing is written. On success `study.revision` and `meta.updated`
    /// are the new ones.
    ///
    /// # Errors
    ///
    /// [`StudyError::RevisionConflict`], [`StudyError::LimitExceeded`],
    /// [`StudyError::ReadOnly`], [`StudyError::Corrupt`] and
    /// [`StudyError::Io`].
    pub fn save(&self, study: &mut Study, expected: Option<&str>) -> Result<String, StudyError> {
        if study.meta.future_version {
            return Err(StudyError::ReadOnly {
                id: study.id.clone(),
                reason: "its .study.toml was written by a newer MyChess".to_owned(),
            });
        }
        check_limits(study)?;
        let path = self.path_of(&study.id);
        if let Some(expected) = expected {
            let current = match fs::read(&path) {
                Ok(bytes) => revision_of(&bytes),
                Err(error) if error.kind() == std::io::ErrorKind::NotFound => String::new(),
                Err(source) => return Err(StudyError::Io { path, source }),
            };
            if current != expected {
                return Err(StudyError::RevisionConflict { current });
            }
        }
        let text = study.pgn()?;
        if text.len() > MAX_PGN_BYTES {
            return Err(StudyError::LimitExceeded {
                what: format!("the PGN of the study ({} bytes)", text.len()),
                limit: MAX_PGN_BYTES,
            });
        }
        fs::create_dir_all(self.dir()).map_err(|source| StudyError::Io {
            path: self.dir().to_path_buf(),
            source,
        })?;
        Self::keep_backup(&path)?;
        write_atomic(&path, |file| file.write_all(text.as_bytes())).map_err(|source| {
            StudyError::Io {
                path: path.clone(),
                source,
            }
        })?;
        study.revision = revision_of(text.as_bytes());
        study.meta.updated = super::now_rfc3339();
        self.write_meta(study);
        Ok(study.revision.clone())
    }

    /// Copies the current PGN to `<id>.pgn.bak` (one level, D4714). A
    /// missing file is nothing to keep.
    fn keep_backup(path: &Path) -> Result<(), StudyError> {
        if !path.exists() {
            return Ok(());
        }
        let mut backup = path.as_os_str().to_owned();
        backup.push(".bak");
        match fs::copy(path, PathBuf::from(backup)) {
            Ok(_) => Ok(()),
            Err(source) => Err(StudyError::Io {
                path: path.to_path_buf(),
                source,
            }),
        }
    }

    /// Writes the `.study.toml`. It is recriable, so a failure here only
    /// warns: the PGN is already saved and the study is whole.
    fn write_meta(&self, study: &Study) {
        let path = self.meta_path_of(&study.id);
        match render_meta(&study.meta) {
            Ok(text) => {
                if let Err(error) = write_atomic(&path, |file| file.write_all(text.as_bytes())) {
                    tracing::warn!(%error, path = %path.display(), "the .study.toml could not be written");
                }
            }
            Err(error) => {
                tracing::warn!(%error, "the .study.toml could not be rendered");
            }
        }
    }

    /// Reads the `.study.toml` of `id`, falling back to `defaults`.
    fn read_meta(&self, id: &str, defaults: StudyMeta) -> (StudyMeta, Vec<String>) {
        let path = self.meta_path_of(id);
        let bytes = match fs::read(&path) {
            Ok(bytes) => bytes,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
                return (defaults, Vec::new());
            }
            Err(error) => {
                return (
                    defaults,
                    vec![format!("the .study.toml could not be read ({error})")],
                );
            }
        };
        if bytes.len() > MAX_META_BYTES {
            return (
                defaults,
                vec![format!(
                    "the .study.toml has {} bytes, more than the {MAX_META_BYTES} allowed: it was ignored",
                    bytes.len()
                )],
            );
        }
        match String::from_utf8(bytes) {
            Ok(text) => parse_meta(&text, defaults),
            Err(_) => (
                defaults,
                vec!["the .study.toml is not valid UTF-8: it was ignored".to_owned()],
            ),
        }
    }
}

/// The metadata of a study with no `.study.toml`: the name comes from the
/// `StudyName` tag of the first chapter, else from the id, and the dates from
/// the file (format document section 4.2).
fn fallback_meta(id: &str, first: Option<&Game>, modified: Option<i64>) -> StudyMeta {
    let name = first
        .and_then(|game| game.tags().get_extra("StudyName"))
        .map(str::trim)
        .filter(|name| !name.is_empty())
        .map_or_else(|| id.to_owned(), ToOwned::to_owned);
    let stamp = modified.map_or_else(super::now_rfc3339, super::rfc3339_of_unix);
    let orientation = first
        .and_then(|game| game.tags().get_extra("Orientation"))
        .and_then(|text| text.parse().ok())
        .unwrap_or_default();
    StudyMeta {
        name,
        description: None,
        language: None,
        orientation,
        created: stamp.clone(),
        updated: stamp,
        created_by: String::new(),
        future_version: false,
    }
}

/// The ceilings a study must keep to be written (format document section 7).
fn check_limits(study: &Study) -> Result<(), StudyError> {
    if study.chapters.len() > MAX_CHAPTERS {
        return Err(StudyError::LimitExceeded {
            what: format!("the study has {} chapters", study.chapters.len()),
            limit: MAX_CHAPTERS,
        });
    }
    for (index, chapter) in study.chapters.iter().enumerate() {
        if chapter.node_count() > MAX_NODES_PER_CHAPTER {
            return Err(StudyError::LimitExceeded {
                what: format!("chapter {} has {} nodes", index + 1, chapter.node_count()),
                limit: MAX_NODES_PER_CHAPTER,
            });
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use mychess_core::Position;
    use mychess_pgn::read::{ReadOptions, parse_movetext};

    use super::super::Orientation;
    use super::*;

    fn store() -> (tempfile::TempDir, StudyStore) {
        let dir = tempfile::tempdir().expect("tempdir");
        let store = StudyStore::new(dir.path().join("Studies"));
        (dir, store)
    }

    fn chapter(text: &str) -> Game {
        parse_movetext(text, &Position::new(), &ReadOptions::default()).game
    }

    #[test]
    fn a_new_study_writes_both_files_and_has_no_chapter() {
        let (_dir, store) = store();
        let study = store
            .create("najdorf", StudyMeta::new("Najdorf"))
            .expect("create");
        assert!(study.chapters.is_empty());
        assert_eq!(study.revision.len(), 16);
        assert!(store.path_of("najdorf").is_file());
        assert!(store.meta_path_of("najdorf").is_file());
        assert_eq!(store.ids().expect("ids"), vec!["najdorf".to_owned()]);
    }

    #[test]
    fn a_study_reads_back_with_its_chapters_and_metadata() {
        let (_dir, store) = store();
        let mut meta = StudyMeta::new("Najdorf");
        meta.description = Some("Lines for Black.".to_owned());
        meta.orientation = Orientation::Black;
        let mut study = store.create("najdorf", meta).expect("create");
        study.chapters.push(chapter("1. e4 c5 2. Nf3 d6"));
        let revision = store.save(&mut study, None).expect("save");

        let read = store.load("najdorf").expect("load");
        assert_eq!(read.revision, revision);
        assert_eq!(read.chapters.len(), 1);
        assert_eq!(read.chapters[0].mainline().count(), 4);
        assert_eq!(read.meta.name, "Najdorf");
        assert_eq!(read.meta.description.as_deref(), Some("Lines for Black."));
        assert_eq!(read.meta.orientation, Orientation::Black);
        assert!(read.warnings.is_empty(), "{:?}", read.warnings);
    }

    #[test]
    fn saving_keeps_the_previous_version_as_a_backup() {
        let (_dir, store) = store();
        let mut study = store.create("s", StudyMeta::new("S")).expect("create");
        let first = study.revision.clone();
        study.chapters.push(chapter("1. d4"));
        store.save(&mut study, Some(&first)).expect("save");

        let backup = store.dir().join("s.pgn.bak");
        assert!(backup.is_file(), "the backup is missing");
        assert_eq!(
            revision_of(&fs::read(&backup).expect("read backup")),
            first,
            "the backup holds the version from before the write"
        );
    }

    #[test]
    fn a_revision_that_does_not_match_writes_nothing() {
        let (_dir, store) = store();
        let mut study = store.create("s", StudyMeta::new("S")).expect("create");
        let before = fs::read(store.path_of("s")).expect("read");
        study.chapters.push(chapter("1. e4"));
        let error = store
            .save(&mut study, Some("0000000000000000"))
            .expect_err("conflict");
        match error {
            StudyError::RevisionConflict { current } => assert_eq!(current, study.revision),
            other => panic!("{other:?}"),
        }
        assert_eq!(fs::read(store.path_of("s")).expect("read"), before);
    }

    #[test]
    fn a_pgn_the_user_dropped_in_is_a_study_with_defaults() {
        let (_dir, store) = store();
        fs::create_dir_all(store.dir()).expect("mkdir");
        fs::write(
            store.path_of("mine"),
            "[Event \"x\"]\n[StudyName \"My Lines\"]\n[Orientation \"black\"]\n\n1. e4 e5 *\n",
        )
        .expect("write");
        let study = store.load("mine").expect("load");
        assert_eq!(study.meta.name, "My Lines");
        assert_eq!(study.meta.orientation, Orientation::Black);
        assert_eq!(study.chapters.len(), 1);
        assert!(study.warnings.is_empty(), "{:?}", study.warnings);
    }

    #[test]
    fn a_study_that_is_not_there_is_not_found_and_a_bad_id_is_refused() {
        let (_dir, store) = store();
        assert!(matches!(
            store.load("gone").expect_err("not found"),
            StudyError::NotFound { .. }
        ));
        assert!(matches!(
            store.load("../etc").expect_err("invalid"),
            StudyError::InvalidId { .. }
        ));
        assert!(matches!(
            store
                .create("Bad Id", StudyMeta::new("x"))
                .expect_err("invalid"),
            StudyError::InvalidId { .. }
        ));
    }

    #[test]
    fn creating_over_an_existing_study_is_refused() {
        let (_dir, store) = store();
        drop(store.create("s", StudyMeta::new("S")).expect("create"));
        assert!(matches!(
            store.create("s", StudyMeta::new("S")).expect_err("exists"),
            StudyError::AlreadyExists { .. }
        ));
    }

    #[test]
    fn more_chapters_than_the_ceiling_are_not_written() {
        let (_dir, store) = store();
        let mut study = store.create("s", StudyMeta::new("S")).expect("create");
        for _ in 0..=MAX_CHAPTERS {
            study.chapters.push(chapter("1. e4"));
        }
        match store.save(&mut study, None).expect_err("limit") {
            StudyError::LimitExceeded { limit, .. } => assert_eq!(limit, MAX_CHAPTERS),
            other => panic!("{other:?}"),
        }
    }

    #[test]
    fn a_study_over_the_size_ceiling_is_corrupt_on_reading() {
        let (_dir, store) = store();
        fs::create_dir_all(store.dir()).expect("mkdir");
        let big = vec![b'x'; MAX_PGN_BYTES + 1];
        fs::write(store.path_of("big"), big).expect("write");
        assert!(matches!(
            store.load("big").expect_err("corrupt"),
            StudyError::Corrupt { .. }
        ));
    }

    #[test]
    fn a_future_version_of_the_metadata_blocks_writing() {
        let (_dir, store) = store();
        let mut study = store.create("s", StudyMeta::new("S")).expect("create");
        fs::write(
            store.meta_path_of("s"),
            "format = \"mychess-study\"\nversion = 99\n",
        )
        .expect("write");
        let read = store.load("s").expect("load");
        assert!(read.meta.future_version);
        study.meta = read.meta;
        assert!(matches!(
            store.save(&mut study, None).expect_err("read only"),
            StudyError::ReadOnly { .. }
        ));
    }

    #[test]
    fn the_folder_of_a_study_lists_only_pgn_files_with_valid_ids() {
        let (_dir, store) = store();
        fs::create_dir_all(store.dir()).expect("mkdir");
        for name in ["a.pgn", "b.PGN", "Bad Name.pgn", "notes.txt", "c.pgn.bak"] {
            fs::write(store.dir().join(name), "[Event \"x\"]\n\n*\n").expect("write");
        }
        assert_eq!(
            store.ids().expect("ids"),
            vec!["a".to_owned(), "b".to_owned()]
        );
    }

    #[test]
    fn the_pgn_of_a_study_puts_a_blank_line_between_chapters() {
        let (_dir, store) = store();
        let mut study = store.create("s", StudyMeta::new("S")).expect("create");
        study.chapters.push(chapter("1. e4"));
        study.chapters.push(chapter("1. d4"));
        let text = study.pgn().expect("pgn");
        assert!(text.contains("\n\n[Event"), "{text}");
        assert_eq!(study.pgn_of(&[1]).expect("one"), {
            let mut one = Study {
                id: "s".to_owned(),
                meta: StudyMeta::new("S"),
                chapters: vec![chapter("1. d4")],
                revision: String::new(),
                warnings: Vec::new(),
            };
            one.chapters.truncate(1);
            one.pgn().expect("pgn")
        });
    }
}
