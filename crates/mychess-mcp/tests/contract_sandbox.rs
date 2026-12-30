//! The file sandbox against the contract (spec 10, D4706-D4708, D4757).

use std::fs;
use std::path::{Path, PathBuf};

use mychess_app::llm_tools::ErrorCode;
use mychess_mcp::sandbox::{Sandbox, SandboxRoots};
use rstest::rstest;

struct Fx {
    _tmp: tempfile::TempDir,
    home: PathBuf,
    allow: PathBuf,
    write: PathBuf,
    outside: PathBuf,
    sandbox: Sandbox,
}

fn touch(path: &Path) {
    fs::create_dir_all(path.parent().expect("parent")).expect("mkdir");
    fs::write(path, b"x").expect("write");
}

fn fx() -> Fx {
    let tmp = tempfile::tempdir().expect("tempdir");
    let base = fs::canonicalize(tmp.path()).expect("canonical");
    let home = base.join("MyChess");
    let allow = base.join("extra-read");
    let write = base.join("extra-write");
    let outside = base.join("secret");
    for dir in [&home, &allow, &write, &outside] {
        fs::create_dir_all(dir).expect("mkdir");
    }
    for rel in [
        "Databases/twic.si4",
        "Databases/Upper.SI4",
        "Databases/games.PGN.GZ",
        "Databases/old.Pgn",
        "Books/book.bin",
        "Studies/s.pgn",
        "preferences.toml",
    ] {
        touch(&home.join(rel));
    }
    touch(&allow.join("a.pgn"));
    touch(&outside.join("token.pgn"));
    touch(&outside.join("token.si4"));
    let sandbox = Sandbox::new(&SandboxRoots {
        home: Some(home.clone()),
        allow_dirs: vec![allow.clone()],
        write_dirs: vec![write.clone()],
    });
    Fx {
        _tmp: tmp,
        home,
        allow,
        write,
        outside,
        sandbox,
    }
}

fn code(result: Result<PathBuf, mychess_app::llm_tools::ToolError>) -> ErrorCode {
    result.expect_err("must be refused").code()
}

#[test]
fn aliases_and_both_separators_resolve_inside_the_roots() {
    let f = fx();
    for input in [
        "home:Databases/twic.si4",
        "home:Databases\\twic.si4",
        "home:Databases/./twic.si4",
        "  home:Databases/twic.si4  ",
    ] {
        let path = f
            .sandbox
            .resolve_read(input, &["si4"])
            .unwrap_or_else(|e| panic!("{input}: {e:?}"));
        assert!(path.starts_with(&f.home), "{path:?}");
    }
    let p = f
        .sandbox
        .resolve_read("allow1:a.pgn", &["pgn"])
        .expect("allow1");
    assert!(p.starts_with(&f.allow));
    // An absolute path inside a root works too.
    let abs = f.home.join("Databases").join("twic.si4");
    assert!(
        f.sandbox
            .resolve_read(&abs.to_string_lossy(), &["si4"])
            .is_ok()
    );
}

#[rstest]
#[case("home:Databases/../preferences.toml")]
#[case("home:Databases/..")]
#[case("home:../secret/token.pgn")]
#[case("home:Databases\\..\\..\\secret\\token.pgn")]
#[case("home:Databases/sub/../../preferences.toml")]
#[case("allow1:../secret/token.pgn")]
fn dot_dot_is_refused_in_every_form(#[case] input: &str) {
    let f = fx();
    assert_eq!(
        code(f.sandbox.resolve_read(input, &[])),
        ErrorCode::OutsideSandbox,
        "{input}"
    );
    assert_eq!(
        code(f.sandbox.resolve_write(input, &[])),
        ErrorCode::OutsideSandbox,
        "{input}"
    );
}

#[test]
fn an_absolute_path_with_dot_dot_that_lands_inside_is_still_refused() {
    let f = fx();
    let sneaky = f
        .home
        .join("Databases")
        .join("..")
        .join("Databases")
        .join("twic.si4");
    assert_eq!(
        code(f.sandbox.resolve_read(&sneaky.to_string_lossy(), &["si4"])),
        ErrorCode::OutsideSandbox
    );
}

#[test]
fn absolute_paths_outside_the_roots_are_refused_without_leaking_them() {
    let f = fx();
    let target = f.outside.join("token.pgn");
    let err = f
        .sandbox
        .resolve_read(&target.to_string_lossy(), &["pgn"])
        .expect_err("outside");
    assert_eq!(err.code(), ErrorCode::OutsideSandbox);
    // The hint teaches the alias form and names no real folder.
    let hint = err.hint().expect("hint");
    assert!(hint.contains("home") && hint.contains("allow1"), "{hint}");
    assert!(!hint.contains(&*f.outside.to_string_lossy()), "{hint}");
    assert!(
        !err.summary()
            .contains(&*f.home.to_string_lossy().into_owned())
    );
}

#[test]
fn only_databases_books_and_studies_are_roots_of_home() {
    let f = fx();
    // `preferences.toml` exists in the fixture, so the refusal is the sandbox's.
    assert_eq!(
        code(f.sandbox.resolve_read("home:preferences.toml", &[])),
        ErrorCode::OutsideSandbox
    );
    for input in ["home:engines.toml", "home:Engine/sf", "home:"] {
        assert!(f.sandbox.resolve_read(input, &[]).is_err(), "{input}");
    }
    assert!(
        f.sandbox
            .resolve_read("home:Books/book.bin", &["bin"])
            .is_ok()
    );
    assert!(
        f.sandbox
            .resolve_read("home:Studies/s.pgn", &["pgn"])
            .is_ok()
    );
}

#[test]
fn unknown_aliases_and_bare_relative_paths_are_refused_with_a_hint() {
    let f = fx();
    for input in [
        "bogus:x.si4",
        "allow2:a.pgn",
        "write1:x.pgn",
        "twic.si4",
        "Databases/twic.si4",
    ] {
        let err = f.sandbox.resolve_read(input, &[]).expect_err(input);
        assert_eq!(err.code(), ErrorCode::OutsideSandbox, "{input}");
        assert!(
            err.hint()
                .is_some_and(|h| h.to_lowercase().contains("alias")),
            "{input}: {err:?}"
        );
    }
}

#[rstest]
#[case("home:Databases/CON.si4")]
#[case("home:Databases/con.pgn")]
#[case("home:Databases/Nul")]
#[case("home:Databases/aux.txt.pgn")]
#[case("home:Databases/COM1.pgn")]
#[case("home:Databases/com9.si4")]
#[case("home:Databases/LPT1.pgn")]
#[case("home:Databases/lpt9.pgn")]
#[case("home:Databases/PRN.pgn")]
#[case("home:Databases/trailing-dot.pgn.")]
#[case("home:Databases/trailing-space. /x.pgn")]
#[case("home:Databases/we?ird.pgn")]
#[case("home:Databases/a*b.pgn")]
#[case("home:Databases/a<b>.pgn")]
#[case("home:Databases/a|b.pgn")]
#[case("home:Databases/a\"b.pgn")]
#[case("home:Databases/a:b.pgn")]
#[case("home:Databases/tab\there.pgn")]
fn windows_reserved_and_invalid_names_are_refused_on_every_platform(#[case] input: &str) {
    let f = fx();
    assert_eq!(
        code(
            f.sandbox
                .resolve_write(&input.replace("home:Databases", "home:Studies"), &[])
        ),
        ErrorCode::OutsideSandbox,
        "write {input}"
    );
    // Reading a name that does not exist reports `io` before the name check
    // (D4757: a missing file is `io`); either way nothing is resolved.
    assert!(f.sandbox.resolve_read(input, &[]).is_err(), "read {input}");
}

#[rstest]
#[case("home:Databases/Upper.SI4", &["si4"])]
#[case("home:Databases/UPPER.si4", &["SI4"])]
#[case("home:Databases/games.PGN.GZ", &["pgn.gz"])]
#[case("home:Databases/old.Pgn", &["pgn"])]
fn extensions_are_compared_without_regard_to_case(#[case] input: &str, #[case] ext: &[&str]) {
    let f = fx();
    // The file `UPPER.si4` does not exist: asking for it is `io`, never a
    // sandbox error, so only the existing spellings are asserted as Ok.
    match f.sandbox.resolve_read(input, ext) {
        Ok(p) => assert!(p.starts_with(&f.home)),
        Err(e) => assert_eq!(e.code(), ErrorCode::Io, "{input}: {e:?}"),
    }
}

#[test]
fn an_extension_outside_the_list_is_refused_even_in_a_root() {
    let f = fx();
    assert_eq!(
        code(
            f.sandbox
                .resolve_read("home:Databases/twic.si4", &["pgn", "pgn.gz"])
        ),
        ErrorCode::OutsideSandbox
    );
    // A double extension does not smuggle another type in.
    touch(&f.home.join("Databases").join("evil.si4.exe"));
    assert_eq!(
        code(
            f.sandbox
                .resolve_read("home:Databases/evil.si4.exe", &["si4"])
        ),
        ErrorCode::OutsideSandbox
    );
}

/// A missing file outside every root must look like an existing one: the code
/// must not tell the LLM which files exist elsewhere on the disk.
#[test]
fn existence_outside_the_roots_is_not_revealed() {
    let f = fx();
    let existing = f.outside.join("token.pgn");
    let missing = f.outside.join("missing.pgn");
    let a = f
        .sandbox
        .resolve_read(&existing.to_string_lossy(), &["pgn"])
        .expect_err("outside");
    let b = f
        .sandbox
        .resolve_read(&missing.to_string_lossy(), &["pgn"])
        .expect_err("outside");
    assert_eq!(a.code(), b.code());
    assert_eq!(a.code(), ErrorCode::OutsideSandbox);
}

#[test]
fn a_missing_file_is_io_and_the_message_has_the_alias_form_only() {
    let f = fx();
    let err = f
        .sandbox
        .resolve_read("home:Databases/none.si4", &["si4"])
        .expect_err("missing");
    assert_eq!(err.code(), ErrorCode::Io);
    assert!(
        !err.summary().contains(&*f.home.to_string_lossy()),
        "{}",
        err.summary()
    );
}

#[test]
fn writes_go_only_to_studies_and_the_write_dirs() {
    let f = fx();
    let ok = f
        .sandbox
        .resolve_write("home:Studies/new/dir/x.pgn", &["pgn"])
        .expect("studies");
    assert!(ok.starts_with(&f.home));
    assert!(!ok.exists(), "resolving must not create anything");
    let ok = f
        .sandbox
        .resolve_write("write1:out/x.pgn", &["pgn"])
        .expect("write1");
    assert!(ok.starts_with(&f.write));
    for input in [
        "home:Databases/x.pgn",
        "home:Books/x.bin",
        "allow1:x.pgn",
        "home:x.pgn",
    ] {
        assert_eq!(
            code(f.sandbox.resolve_write(input, &[])),
            ErrorCode::OutsideSandbox,
            "{input}"
        );
    }
    // Reading from a write-only root is not allowed either.
    assert_eq!(
        code(f.sandbox.resolve_read("write1:out/x.pgn", &[])),
        ErrorCode::OutsideSandbox
    );
}

#[test]
fn hostile_inputs_are_refused_not_panicked_on() {
    let f = fx();
    let long = format!("home:Databases/{}.si4", "a".repeat(5000));
    let inputs = [
        String::new(),
        " ".to_owned(),
        "\0".to_owned(),
        "home:Databases/x\0.si4".to_owned(),
        long,
        ":".to_owned(),
        "::::".to_owned(),
        "home::".to_owned(),
        "/".to_owned(),
        "\\\\?\\C:\\Windows".to_owned(),
        "\\\\server\\share\\x.pgn".to_owned(),
        "C:\\Windows\\win.ini".to_owned(),
        "home:Databases/\u{202e}gnp.x".to_owned(),
        "home:Databases/%2e%2e/preferences.toml".to_owned(),
        "file:///etc/passwd".to_owned(),
        "~/.ssh/id_rsa".to_owned(),
    ];
    for input in &inputs {
        let results = [
            f.sandbox.resolve_read(input, &["si4"]),
            f.sandbox.resolve_write(input, &["si4"]),
        ];
        // The only acceptable success is a path inside a root.
        for path in results.into_iter().flatten() {
            assert!(
                path.starts_with(&f.home) || path.starts_with(&f.write),
                "{input:?} -> {path:?}"
            );
        }
    }
}

#[test]
fn display_shows_alias_and_forward_slashes_never_the_absolute_path() {
    let f = fx();
    let p = f.home.join("Databases").join("twic.si4");
    assert_eq!(f.sandbox.display(&p), "home:Databases/twic.si4");
    let p = f.allow.join("a.pgn");
    assert_eq!(f.sandbox.display(&p), "allow1:a.pgn");
    let p = f.write.join("deep").join("x.pgn");
    assert_eq!(f.sandbox.display(&p), "write1:deep/x.pgn");
    // A path in no root shows only the file name.
    let shown = f.sandbox.display(&f.outside.join("token.pgn"));
    assert_eq!(shown, "token.pgn");
    for shown in [
        f.sandbox
            .display(&f.home.join("Databases").join("twic.si4")),
        f.sandbox.display(&f.outside.join("token.pgn")),
        f.sandbox
            .display(Path::new("/definitely/not/there/zzz.pgn")),
    ] {
        assert!(!shown.contains('\\'), "{shown}");
        assert!(!shown.starts_with('/') && !shown.contains(":\\"), "{shown}");
    }
}

#[test]
fn an_empty_sandbox_refuses_everything() {
    let sandbox = Sandbox::new(&SandboxRoots::default());
    for input in ["home:Databases/x.si4", "allow1:x", "/etc/passwd"] {
        assert!(sandbox.resolve_read(input, &[]).is_err(), "{input}");
        assert!(sandbox.resolve_write(input, &[]).is_err(), "{input}");
    }
}

#[cfg(unix)]
mod unix_links {
    use super::*;
    use std::os::unix::fs::symlink;

    #[test]
    fn a_file_link_that_leaves_the_root_is_refused() {
        let f = fx();
        symlink(
            f.outside.join("token.si4"),
            f.home.join("Databases").join("leak.si4"),
        )
        .expect("link");
        assert_eq!(
            code(f.sandbox.resolve_read("home:Databases/leak.si4", &["si4"])),
            ErrorCode::OutsideSandbox
        );
    }

    #[test]
    fn a_folder_link_that_leaves_the_root_is_refused_for_reading_and_writing() {
        let f = fx();
        symlink(&f.outside, f.home.join("Databases").join("dir")).expect("link");
        assert_eq!(
            code(
                f.sandbox
                    .resolve_read("home:Databases/dir/token.pgn", &["pgn"])
            ),
            ErrorCode::OutsideSandbox
        );
        symlink(&f.outside, f.home.join("Studies").join("out")).expect("link");
        // Creating a new file below a link that escapes must be refused too.
        assert_eq!(
            code(
                f.sandbox
                    .resolve_write("home:Studies/out/new.pgn", &["pgn"])
            ),
            ErrorCode::OutsideSandbox
        );
        assert!(!f.outside.join("new.pgn").exists());
    }

    #[test]
    fn the_whole_root_may_be_a_link_to_a_real_folder() {
        // Users often link Databases/ to another disk: the root is canonicalized
        // too, so files inside the link target are inside the root.
        let tmp = tempfile::tempdir().expect("tempdir");
        let base = fs::canonicalize(tmp.path()).expect("canonical");
        let home = base.join("MyChess");
        let real = base.join("big-disk");
        fs::create_dir_all(&home).expect("mkdir");
        touch(&real.join("t.si4"));
        symlink(&real, home.join("Databases")).expect("link");
        let sandbox = Sandbox::new(&SandboxRoots {
            home: Some(home),
            ..SandboxRoots::default()
        });
        assert!(
            sandbox
                .resolve_read("home:Databases/t.si4", &["si4"])
                .is_ok()
        );
    }

    #[test]
    fn a_link_chain_back_inside_is_accepted_and_a_loop_is_not_a_panic() {
        let f = fx();
        symlink(
            f.home.join("Databases").join("twic.si4"),
            f.home.join("Databases").join("alias.si4"),
        )
        .expect("link");
        assert!(
            f.sandbox
                .resolve_read("home:Databases/alias.si4", &["si4"])
                .is_ok()
        );
        symlink(
            f.home.join("Databases").join("loop2.si4"),
            f.home.join("Databases").join("loop1.si4"),
        )
        .expect("link");
        symlink(
            f.home.join("Databases").join("loop1.si4"),
            f.home.join("Databases").join("loop2.si4"),
        )
        .expect("link");
        let err = f
            .sandbox
            .resolve_read("home:Databases/loop1.si4", &["si4"])
            .expect_err("loop");
        assert!(matches!(
            err.code(),
            ErrorCode::Io | ErrorCode::OutsideSandbox
        ));
    }

    #[test]
    fn display_of_a_link_target_outside_shows_no_absolute_path() {
        let f = fx();
        let link = f.home.join("Databases").join("leak.si4");
        symlink(f.outside.join("token.si4"), &link).expect("link");
        let shown = f.sandbox.display(&link);
        assert!(!shown.contains(&*f.outside.to_string_lossy()), "{shown}");
        assert!(
            !shown.contains(&*f.home.to_string_lossy().into_owned()),
            "{shown}"
        );
    }
}

#[cfg(unix)]
#[test]
fn a_dangling_symlink_pointing_outside_is_outside_sandbox_for_read_and_write() {
    use std::os::unix::fs::symlink;
    let f = fx();
    let missing_target = f.outside.join("not-there.pgn");
    // Last component: Studies/link.pgn -> outside/not-there.pgn (absent).
    symlink(&missing_target, f.home.join("Studies").join("link.pgn")).expect("symlink");
    // Middle component: Studies/dir -> outside/not-there-dir (absent).
    symlink(
        f.outside.join("not-there-dir"),
        f.home.join("Studies").join("dir"),
    )
    .expect("symlink");
    // Same, in a write dir.
    symlink(&missing_target, f.write.join("link.pgn")).expect("symlink");
    symlink(f.outside.join("not-there-dir"), f.write.join("dir")).expect("symlink");

    for input in ["home:Studies/link.pgn", "home:Studies/dir/x.pgn"] {
        assert_eq!(
            code(f.sandbox.resolve_read(input, &["pgn"])),
            ErrorCode::OutsideSandbox,
            "read {input}"
        );
        assert_eq!(
            code(f.sandbox.resolve_write(input, &["pgn"])),
            ErrorCode::OutsideSandbox,
            "write {input}"
        );
    }
    for rel in ["link.pgn", "dir/x.pgn"] {
        let abs = f.write.join(rel);
        assert_eq!(
            code(f.sandbox.resolve_write(&abs.to_string_lossy(), &["pgn"])),
            ErrorCode::OutsideSandbox,
            "write {rel}"
        );
        assert_eq!(
            code(f.sandbox.resolve_read(&abs.to_string_lossy(), &["pgn"])),
            ErrorCode::OutsideSandbox,
            "read {rel}"
        );
    }
    assert!(
        !f.outside.join("not-there-dir").exists(),
        "nothing was created"
    );
}

/// Every `.rs` file under `dir`, recursively.
fn rust_files(dir: &Path, out: &mut Vec<PathBuf>) {
    let mut entries: Vec<PathBuf> = fs::read_dir(dir)
        .unwrap_or_else(|e| panic!("read {}: {e}", dir.display()))
        .flatten()
        .map(|entry| entry.path())
        .collect();
    entries.sort();
    for path in entries {
        if path.is_dir() {
            rust_files(&path, out);
        } else if path.extension().is_some_and(|ext| ext == "rs") {
            out.push(path);
        }
    }
}

/// The code that reaches a database, scanned (spec M10-1 section 10, D4710):
/// the v1 never writes to SI4, because the GUI may have the same base open and
/// `formatos-binarios.md` allows one writer at a time. A line comment may name
/// the type (this rule is written down in several of them), so only code
/// counts.
#[test]
fn no_code_the_server_runs_ever_opens_an_si4_writer() {
    let workspace = Path::new(env!("CARGO_MANIFEST_DIR")).join("..").join("..");
    let mut files = Vec::new();
    rust_files(
        &workspace.join("crates").join("mychess-mcp").join("src"),
        &mut files,
    );
    // The adapter moved to `mychess-mcp-server` in M10-2a (ADR 0022); without
    // this folder the scan would walk only the shell and pass for free.
    rust_files(
        &workspace
            .join("crates")
            .join("mychess-mcp-server")
            .join("src"),
        &mut files,
    );
    rust_files(
        &workspace
            .join("crates")
            .join("mychess-app")
            .join("src")
            .join("llm_tools"),
        &mut files,
    );
    assert!(files.len() > 10, "the scan found almost nothing: {files:?}");
    let mut found: Vec<String> = Vec::new();
    for path in &files {
        let text =
            fs::read_to_string(path).unwrap_or_else(|e| panic!("read {}: {e}", path.display()));
        for (number, line) in text.lines().enumerate() {
            let code = line.split("//").next().unwrap_or_default();
            if code.contains("Si4Writer") {
                found.push(format!("{}:{}", path.display(), number + 1));
            }
        }
    }
    assert!(found.is_empty(), "SI4 is written somewhere: {found:?}");
}
