//! The file sandbox (D4706, D4707, D4708).
//!
//! Every path that comes from the LLM goes through [`Sandbox::resolve_read`]
//! or [`Sandbox::resolve_write`]; nothing else turns client text into a file
//! path. Paths are written with a root alias (`home:Databases/twic.si4`,
//! `allow1:games.pgn`, `write1:out/study.pgn`) so that results never carry the
//! user's real folder names ([`Sandbox::display`]).
//!
//! A path is accepted when, after canonicalization (links resolved), it lies
//! inside an allowed tree. `..` is refused before touching the file system,
//! Windows reserved and invalid names are refused on every platform, and
//! extensions are compared without regard to case.

use std::io;
use std::path::{Component, Path, PathBuf};

use mychess_app::llm_tools::export::WriteTarget;
use mychess_app::llm_tools::{ErrorCode, ToolError};

/// Longest path text accepted from the client, in characters.
pub const MAX_PATH_CHARS: usize = 1024;

/// Alias of the MyChess folder.
pub const HOME_ALIAS: &str = "home";

/// Characters Windows forbids in file names.
const INVALID_NAME_CHARS: &[char] = &['<', '>', ':', '"', '/', '\\', '|', '?', '*'];

/// Windows device names (compared without regard to case and extension).
const RESERVED_NAMES: &[&str] = &[
    "CON", "PRN", "AUX", "NUL", "COM1", "COM2", "COM3", "COM4", "COM5", "COM6", "COM7", "COM8",
    "COM9", "LPT1", "LPT2", "LPT3", "LPT4", "LPT5", "LPT6", "LPT7", "LPT8", "LPT9",
];

/// One allowed tree and the alias that names paths below `base`.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Root {
    alias: String,
    /// What the alias stands for (`home:` is the MyChess folder).
    base: PathBuf,
    /// The part of `base` that may be used.
    tree: PathBuf,
}

/// A root as shown by `--check`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RootInfo {
    /// The alias.
    pub alias: String,
    /// The allowed folder.
    pub path: PathBuf,
    /// Whether the folder exists now.
    pub exists: bool,
}

/// What the sandbox is built from.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct SandboxRoots {
    /// The MyChess folder (`home:`), if there is one.
    pub home: Option<PathBuf>,
    /// `--allow-dir`: extra read roots (`allow1:`, `allow2:`...).
    pub allow_dirs: Vec<PathBuf>,
    /// `--write-dir`: extra write roots (`write1:`, `write2:`...).
    pub write_dirs: Vec<PathBuf>,
}

/// The read and write roots.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Sandbox {
    read: Vec<Root>,
    write: Vec<Root>,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Mode {
    Read,
    Write,
}

fn outside(message: impl Into<String>) -> ToolError {
    ToolError::new(ErrorCode::OutsideSandbox, message)
}

/// The longest existing prefix canonicalized, the rest appended as written.
/// The caller has already refused `..`, so the rest cannot climb out.
fn canonical_lenient(path: &Path) -> io::Result<PathBuf> {
    let mut existing = path.to_path_buf();
    let mut rest: Vec<std::ffi::OsString> = Vec::new();
    loop {
        match std::fs::canonicalize(&existing) {
            Ok(mut canonical) => {
                canonical.extend(rest.iter().rev());
                return Ok(canonical);
            }
            Err(e) if e.kind() == io::ErrorKind::NotFound => {
                // `canonicalize` also says NotFound for a dangling link: a link is never
                // accepted as "does not exist yet" (a later write would follow it).
                if std::fs::symlink_metadata(&existing).is_ok() {
                    return Err(io::Error::new(
                        io::ErrorKind::InvalidInput,
                        "dangling symbolic link",
                    ));
                }
                let Some(name) = existing.file_name().map(std::ffi::OsStr::to_os_string) else {
                    return Err(e);
                };
                rest.push(name);
                if !existing.pop() {
                    return Err(e);
                }
            }
            Err(e) => return Err(e),
        }
    }
}

fn check_name(name: &str) -> Result<(), ToolError> {
    if name.is_empty()
        || name
            .chars()
            .any(|c| c.is_control() || INVALID_NAME_CHARS.contains(&c))
        || name.ends_with('.')
        || name.ends_with(' ')
    {
        return Err(outside(format!(
            "{name:?} is not a valid file name on every platform"
        )));
    }
    let stem = name.split('.').next().unwrap_or(name);
    if RESERVED_NAMES
        .iter()
        .any(|r| r.eq_ignore_ascii_case(stem.trim_end()))
    {
        return Err(outside(format!("{name:?} is a reserved name on Windows")));
    }
    Ok(())
}

impl Sandbox {
    /// Builds the roots (D4706): `Databases/`, `Books/` and `Studies/` of the
    /// MyChess folder and every `--allow-dir` for reading; `Studies/` and every
    /// `--write-dir` for writing. The folders need not exist yet.
    #[must_use]
    pub fn new(roots: &SandboxRoots) -> Self {
        let mut read = Vec::new();
        let mut write = Vec::new();
        if let Some(home) = &roots.home {
            for sub in ["Databases", "Books", "Studies"] {
                read.push(Root {
                    alias: HOME_ALIAS.to_owned(),
                    base: home.clone(),
                    tree: home.join(sub),
                });
            }
            write.push(Root {
                alias: HOME_ALIAS.to_owned(),
                base: home.clone(),
                tree: home.join("Studies"),
            });
        }
        for (i, dir) in roots.allow_dirs.iter().enumerate() {
            read.push(Root {
                alias: format!("allow{}", i + 1),
                base: dir.clone(),
                tree: dir.clone(),
            });
        }
        for (i, dir) in roots.write_dirs.iter().enumerate() {
            write.push(Root {
                alias: format!("write{}", i + 1),
                base: dir.clone(),
                tree: dir.clone(),
            });
        }
        Self { read, write }
    }

    /// The read roots, for `--check`.
    #[must_use]
    pub fn read_roots(&self) -> Vec<RootInfo> {
        Self::infos(&self.read)
    }

    /// The write roots, for `--check`.
    #[must_use]
    pub fn write_roots(&self) -> Vec<RootInfo> {
        Self::infos(&self.write)
    }

    fn infos(roots: &[Root]) -> Vec<RootInfo> {
        roots
            .iter()
            .map(|r| RootInfo {
                alias: r.alias.clone(),
                path: r.tree.clone(),
                exists: r.tree.is_dir(),
            })
            .collect()
    }

    fn aliases(&self, mode: Mode) -> String {
        let roots = if mode == Mode::Read {
            &self.read
        } else {
            &self.write
        };
        let mut names: Vec<&str> = roots.iter().map(|r| r.alias.as_str()).collect();
        names.dedup();
        if names.is_empty() {
            "none configured".to_owned()
        } else {
            names.join(", ")
        }
    }

    /// Resolves a path to read: the file must exist. `extensions` (without the
    /// dot, any case, `pgn.gz` allowed) restricts the file type; empty allows
    /// anything.
    ///
    /// # Errors
    ///
    /// `outside_sandbox` for `..`, other roots, links that leave a root, bad
    /// names and extensions; `io` when the file does not exist.
    pub fn resolve_read(&self, input: &str, extensions: &[&str]) -> Result<PathBuf, ToolError> {
        self.resolve(input, Mode::Read, extensions)
    }

    /// Resolves a path to write: the file may not exist yet (its folder may
    /// not either; the caller creates it). The same rules as
    /// [`Sandbox::resolve_read`]. A dangling link is refused.
    ///
    /// The check is a snapshot: whoever writes must use a temporary file in
    /// the same directory and `rename` it over the target, never following
    /// links (slice b).
    ///
    /// # Errors
    ///
    /// See [`Sandbox::resolve_read`].
    pub fn resolve_write(&self, input: &str, extensions: &[&str]) -> Result<PathBuf, ToolError> {
        self.resolve(input, Mode::Write, extensions)
    }

    fn resolve(&self, input: &str, mode: Mode, extensions: &[&str]) -> Result<PathBuf, ToolError> {
        let roots = if mode == Mode::Read {
            &self.read
        } else {
            &self.write
        };
        let input = input.trim();
        if input.is_empty() || input.chars().count() > MAX_PATH_CHARS || input.contains('\0') {
            return Err(outside(
                "the path is empty, too long or has a NUL character",
            ));
        }
        let candidate = self.candidate(input, roots, mode)?;
        // Decide "inside a root?" on the canonical (links resolved) path first, so
        // that the answer never depends on whether a path outside the roots exists.
        let canonical = match canonical_lenient(&candidate) {
            Ok(canonical) => canonical,
            Err(e) => {
                // Inside a root a plain I/O failure is reported as such, without
                // the absolute path; anything else (and every link problem) is outside.
                let lexically_inside = e.kind() != io::ErrorKind::InvalidInput
                    && roots.iter().any(|r| candidate.starts_with(&r.tree));
                return Err(if lexically_inside {
                    ToolError::new(ErrorCode::Io, format!("cannot use {input}: {}", e.kind()))
                } else {
                    outside("the path is outside the folders MyChess may use")
                });
            }
        };
        let root_rel = roots.iter().find_map(|root| {
            let tree = canonical_lenient(&root.tree).ok()?;
            canonical.strip_prefix(&tree).ok().map(Path::to_path_buf)
        });
        let Some(rel) = root_rel else {
            return Err(
                outside("the path is outside the folders MyChess may use").with_hint(format!(
                    "Use a path of the form alias:relative/path. Aliases for this operation: {}.",
                    self.aliases(mode)
                )),
            );
        };
        if mode == Mode::Read && !canonical.exists() {
            return Err(
                ToolError::new(ErrorCode::Io, format!("no such file or folder: {input}"))
                    .with_hint("List what exists first (for example with db_list)."),
            );
        }
        for component in rel.components() {
            if let Component::Normal(name) = component {
                check_name(&name.to_string_lossy())?;
            }
        }
        if !extensions.is_empty() {
            let name = canonical
                .file_name()
                .map(|n| n.to_string_lossy().to_ascii_lowercase())
                .unwrap_or_default();
            let fits = extensions
                .iter()
                .any(|ext| name.ends_with(&format!(".{}", ext.to_ascii_lowercase())));
            if !fits {
                return Err(outside(format!(
                    "only files with these extensions are allowed here: {}",
                    extensions.join(", ")
                )));
            }
        }
        Ok(canonical)
    }

    /// The path as the client wrote it, as an absolute candidate (not yet
    /// canonical). Refuses `..` and unknown aliases.
    fn candidate(&self, input: &str, roots: &[Root], mode: Mode) -> Result<PathBuf, ToolError> {
        let native = Path::new(input);
        if native.is_absolute() {
            if native
                .components()
                .any(|c| matches!(c, Component::ParentDir))
            {
                return Err(outside("`..` is not allowed in paths"));
            }
            return Ok(native.to_path_buf());
        }
        let Some((alias, rel)) = input.split_once(':') else {
            return Err(
                outside("relative paths need a root alias").with_hint(format!(
                    "Write alias:relative/path. Aliases for this operation: {}.",
                    self.aliases(mode)
                )),
            );
        };
        let Some(root) = roots.iter().find(|r| r.alias == alias) else {
            return Err(
                outside(format!("unknown root alias {alias:?}")).with_hint(format!(
                    "Aliases for this operation: {}.",
                    self.aliases(mode)
                )),
            );
        };
        let mut path = root.base.clone();
        for part in rel.split(['/', '\\']) {
            match part {
                "" | "." => {}
                ".." => return Err(outside("`..` is not allowed in paths")),
                name => path.push(name),
            }
        }
        Ok(path)
    }

    /// Writes `path` with its root alias and `/` separators (D4707). A path
    /// that is in no root shows only its file name.
    #[must_use]
    pub fn display(&self, path: &Path) -> String {
        let canonical = canonical_lenient(path).unwrap_or_else(|_| path.to_path_buf());
        for root in self.read.iter().chain(&self.write) {
            let (Ok(base), Ok(tree)) =
                (canonical_lenient(&root.base), canonical_lenient(&root.tree))
            else {
                continue;
            };
            if !canonical.starts_with(&tree) {
                continue;
            }
            if let Ok(rel) = canonical.strip_prefix(&base) {
                let parts: Vec<String> = rel
                    .components()
                    .filter_map(|c| match c {
                        Component::Normal(n) => Some(n.to_string_lossy().into_owned()),
                        _ => None,
                    })
                    .collect();
                return format!("{}:{}", root.alias, parts.join("/"));
            }
        }
        path.file_name()
            .map_or_else(|| "<path>".to_owned(), |n| n.to_string_lossy().into_owned())
    }
}

/// Extensions `study_export` may write: a study leaves MyChess as plain PGN,
/// so the compressed kind the sandbox reads is not offered here.
pub const PGN_EXTENSIONS: &[&str] = &["pgn"];

/// The sandbox as the write target of the tools (D4706): it resolves the path
/// a client wrote inside a write root and shows it with its root alias
/// (D4707). This is the only way `study_export` reaches the file system.
#[derive(Debug, Clone)]
pub struct SandboxWriteTarget(Sandbox);

impl SandboxWriteTarget {
    /// A target over `sandbox`.
    #[must_use]
    pub fn new(sandbox: Sandbox) -> SandboxWriteTarget {
        SandboxWriteTarget(sandbox)
    }
}

impl WriteTarget for SandboxWriteTarget {
    fn resolve(&self, input: &str) -> Result<PathBuf, ToolError> {
        self.0.resolve_write(input, PGN_EXTENSIONS)
    }

    fn display(&self, path: &Path) -> String {
        self.0.display(path)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    struct Fixture {
        _dir: tempfile::TempDir,
        home: PathBuf,
        extra: PathBuf,
        out: PathBuf,
        other: PathBuf,
        sandbox: Sandbox,
    }

    fn fixture() -> Fixture {
        let dir = tempfile::tempdir().expect("tempdir");
        let base = std::fs::canonicalize(dir.path()).expect("canonical");
        let home = base.join("MyChess");
        let extra = base.join("extra");
        let out = base.join("out");
        let other = base.join("other");
        for d in [
            home.join("Databases"),
            home.join("Books"),
            extra.clone(),
            out.clone(),
            other.clone(),
        ] {
            std::fs::create_dir_all(d).expect("mkdir");
        }
        std::fs::write(home.join("Databases").join("twic.si4"), b"x").expect("write");
        std::fs::write(home.join("Databases").join("Big.PGN"), b"x").expect("write");
        std::fs::write(extra.join("games.pgn.gz"), b"x").expect("write");
        std::fs::write(other.join("secret.pgn"), b"x").expect("write");
        let sandbox = Sandbox::new(&SandboxRoots {
            home: Some(home.clone()),
            allow_dirs: vec![extra.clone()],
            write_dirs: vec![out.clone()],
        });
        Fixture {
            _dir: dir,
            home,
            extra,
            out,
            other,
            sandbox,
        }
    }

    #[test]
    fn reads_by_alias_and_by_absolute_path() {
        let f = fixture();
        let by_alias = f
            .sandbox
            .resolve_read("home:Databases/twic.si4", &["si4"])
            .expect("alias");
        assert_eq!(by_alias, f.home.join("Databases").join("twic.si4"));
        let absolute = f.home.join("Databases").join("twic.si4");
        let by_path = f
            .sandbox
            .resolve_read(&absolute.to_string_lossy(), &[])
            .expect("absolute");
        assert_eq!(by_path, by_alias);
        assert!(
            f.sandbox
                .resolve_read("allow1:games.pgn.gz", &["pgn.gz"])
                .is_ok()
        );
    }

    #[test]
    fn extensions_ignore_case() {
        let f = fixture();
        assert!(
            f.sandbox
                .resolve_read("home:Databases/Big.PGN", &["pgn"])
                .is_ok()
        );
        assert!(
            f.sandbox
                .resolve_read("home:Databases/twic.si4", &["PGN", "SI4"])
                .is_ok()
        );
        let err = f
            .sandbox
            .resolve_read("home:Databases/twic.si4", &["pgn"])
            .expect_err("ext");
        assert_eq!(err.code(), ErrorCode::OutsideSandbox);
    }

    #[test]
    fn dot_dot_is_refused_in_every_form() {
        let f = fixture();
        for input in [
            "home:Databases/../../other/secret.pgn",
            "home:Databases\\..\\twic.si4",
            "allow1:../other/secret.pgn",
        ] {
            let err = f.sandbox.resolve_read(input, &[]).expect_err(input);
            assert_eq!(err.code(), ErrorCode::OutsideSandbox, "{input}");
        }
        let sneaky = format!("{}/../other/secret.pgn", f.extra.display());
        let err = f
            .sandbox
            .resolve_read(&sneaky, &[])
            .expect_err("absolute dot dot");
        assert_eq!(err.code(), ErrorCode::OutsideSandbox);
    }

    #[test]
    fn paths_outside_the_roots_are_refused() {
        let f = fixture();
        let secret = f.other.join("secret.pgn");
        let err = f
            .sandbox
            .resolve_read(&secret.to_string_lossy(), &[])
            .expect_err("outside");
        assert_eq!(err.code(), ErrorCode::OutsideSandbox);
        assert!(err.hint().is_some_and(|h| h.contains("home")));
        // The MyChess folder itself is not a root, only its three subfolders.
        std::fs::write(f.home.join("preferences.toml"), b"x").expect("write");
        let err = f
            .sandbox
            .resolve_read("home:preferences.toml", &[])
            .expect_err("home");
        assert_eq!(err.code(), ErrorCode::OutsideSandbox);
        let err = f
            .sandbox
            .resolve_read("nope:file.pgn", &[])
            .expect_err("alias");
        assert_eq!(err.code(), ErrorCode::OutsideSandbox);
        let err = f
            .sandbox
            .resolve_read("relative.pgn", &[])
            .expect_err("relative");
        assert_eq!(err.code(), ErrorCode::OutsideSandbox);
    }

    #[test]
    fn a_missing_file_is_an_io_error_not_a_sandbox_error() {
        let f = fixture();
        let err = f
            .sandbox
            .resolve_read("home:Databases/missing.si4", &[])
            .expect_err("missing");
        assert_eq!(err.code(), ErrorCode::Io);
    }

    #[cfg(unix)]
    #[test]
    fn a_link_that_leaves_the_root_is_refused() {
        let f = fixture();
        std::os::unix::fs::symlink(&f.other, f.extra.join("escape")).expect("symlink");
        let err = f
            .sandbox
            .resolve_read("allow1:escape/secret.pgn", &[])
            .expect_err("link");
        assert_eq!(err.code(), ErrorCode::OutsideSandbox);
        std::os::unix::fs::symlink(&f.other, f.out.join("escape")).expect("symlink");
        let err = f
            .sandbox
            .resolve_write("write1:escape/new.pgn", &["pgn"])
            .expect_err("link");
        assert_eq!(err.code(), ErrorCode::OutsideSandbox);
        // A link that stays inside the root is fine.
        std::os::unix::fs::symlink(f.extra.join("games.pgn.gz"), f.extra.join("inside.pgn.gz"))
            .expect("symlink");
        assert!(f.sandbox.resolve_read("allow1:inside.pgn.gz", &[]).is_ok());
    }

    #[cfg(unix)]
    #[test]
    fn a_dangling_link_pointing_outside_is_refused() {
        let f = fixture();
        let target = f.other.join("not-there-yet.pgn");
        std::os::unix::fs::symlink(&target, f.extra.join("dangling.pgn")).expect("symlink");
        std::os::unix::fs::symlink(&target, f.out.join("dangling.pgn")).expect("symlink");
        let err = f
            .sandbox
            .resolve_read("allow1:dangling.pgn", &[])
            .expect_err("read");
        assert_eq!(err.code(), ErrorCode::OutsideSandbox);
        let err = f
            .sandbox
            .resolve_write("write1:dangling.pgn", &[])
            .expect_err("write");
        assert_eq!(err.code(), ErrorCode::OutsideSandbox);
        // A dangling link in the middle of the path as well.
        std::os::unix::fs::symlink(f.other.join("nodir"), f.out.join("dir")).expect("symlink");
        let err = f
            .sandbox
            .resolve_write("write1:dir/new.pgn", &[])
            .expect_err("middle");
        assert_eq!(err.code(), ErrorCode::OutsideSandbox);
    }

    #[cfg(unix)]
    #[test]
    fn an_io_failure_inside_a_root_is_io_without_the_absolute_path() {
        let f = fixture();
        // A file used as a folder: NotADirectory (or NotFound) inside the root.
        let err = f
            .sandbox
            .resolve_read("home:Databases/twic.si4/inner", &[])
            .expect_err("not a dir");
        assert!(matches!(err.code(), ErrorCode::Io), "{err:?}");
        assert!(!err.body().message.contains(&*f.home.to_string_lossy()));
    }

    #[test]
    fn writes_may_create_the_studies_folder_and_new_files() {
        let f = fixture();
        let path = f
            .sandbox
            .resolve_write("home:Studies/najdorf.pgn", &["pgn"])
            .expect("studies");
        assert_eq!(path, f.home.join("Studies").join("najdorf.pgn"));
        assert!(
            !f.home.join("Studies").exists(),
            "resolving must not create anything"
        );
        let path = f
            .sandbox
            .resolve_write("write1:deep/er/x.PGN", &["pgn"])
            .expect("write dir");
        assert_eq!(path, f.out.join("deep").join("er").join("x.PGN"));
    }

    #[test]
    fn writes_are_refused_in_read_only_roots() {
        let f = fixture();
        for input in [
            "home:Databases/new.pgn",
            "allow1:new.pgn",
            "home:Books/new.pgn",
        ] {
            let err = f.sandbox.resolve_write(input, &["pgn"]).expect_err(input);
            assert_eq!(err.code(), ErrorCode::OutsideSandbox, "{input}");
        }
    }

    #[test]
    fn windows_reserved_and_invalid_names_are_refused_everywhere() {
        let f = fixture();
        for input in [
            "write1:CON.pgn",
            "write1:nul",
            "write1:sub/com1.txt.pgn",
            "write1:Lpt9.pgn",
            "write1:a*b.pgn",
            "write1:what?.pgn",
            "write1:trailing.",
        ] {
            let err = f.sandbox.resolve_write(input, &[]).expect_err(input);
            assert_eq!(err.code(), ErrorCode::OutsideSandbox, "{input}");
        }
        assert!(
            f.sandbox
                .resolve_write("write1:console.pgn", &["pgn"])
                .is_ok()
        );
    }

    #[test]
    fn display_uses_aliases_and_forward_slashes() {
        let f = fixture();
        let path = f
            .sandbox
            .resolve_read("home:Databases/twic.si4", &[])
            .expect("path");
        assert_eq!(f.sandbox.display(&path), "home:Databases/twic.si4");
        let path = f
            .sandbox
            .resolve_write("write1:a/b.pgn", &[])
            .expect("path");
        assert_eq!(f.sandbox.display(&path), "write1:a/b.pgn");
        let path = f
            .sandbox
            .resolve_read("allow1:games.pgn.gz", &[])
            .expect("path");
        assert_eq!(f.sandbox.display(&path), "allow1:games.pgn.gz");
        let secret = f.other.join("secret.pgn");
        assert_eq!(
            f.sandbox.display(&secret),
            "secret.pgn",
            "never an absolute path"
        );
    }

    #[test]
    fn an_empty_sandbox_refuses_everything() {
        let sandbox = Sandbox::default();
        let err = sandbox.resolve_read("home:x.pgn", &[]).expect_err("none");
        assert_eq!(err.code(), ErrorCode::OutsideSandbox);
        assert!(err.hint().is_some_and(|h| h.contains("none configured")));
    }

    #[test]
    fn hostile_input_does_not_panic() {
        let f = fixture();
        for input in [
            "",
            " ",
            "\0",
            "home:",
            ":",
            "::::",
            "home:\u{202e}x",
            &"a".repeat(5000),
        ] {
            assert!(f.sandbox.resolve_read(input, &[]).is_err(), "{input:?}");
            assert!(f.sandbox.resolve_write(input, &[]).is_err(), "{input:?}");
        }
    }

    #[test]
    fn roots_are_listed_for_check() {
        let f = fixture();
        let roots = f.sandbox.read_roots();
        assert_eq!(roots.len(), 4);
        assert_eq!(roots[0].alias, "home");
        assert!(roots[0].exists);
        assert!(!roots[2].exists, "Studies is created on demand");
        assert_eq!(f.sandbox.write_roots().len(), 2);
    }
}
