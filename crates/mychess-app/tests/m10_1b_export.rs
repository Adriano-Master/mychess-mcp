//! `study_export`: writing the PGN of a study to a file the host allows
//! (spec M10-1 section 6.4, D4706, D4707).
//!
//! The write target is a stub over a temporary folder, so the test covers the
//! contract of the tool and not the file sandbox of the MCP server, which has
//! its own tests.
#![allow(clippy::expect_used, clippy::unwrap_used)]

use std::path::{Path, PathBuf};
use std::sync::Arc;

use mychess_app::llm_tools::export::{
    StudyExport, StudyExportParams, WriteTarget, export, export_async, study_pgn_async,
};
use mychess_app::llm_tools::{EngineLimits, EnginePool, ErrorCode, ToolContext, ToolError};
use mychess_app::study::{StudyMeta, StudyStore};
use mychess_core::Position;
use mychess_pgn::read::{ReadOptions, parse_movetext};

/// A write target over one folder, addressed as `out:`. It refuses
/// everything else, as the sandbox of the server does.
#[derive(Debug)]
struct TestTarget {
    root: PathBuf,
}

impl WriteTarget for TestTarget {
    fn resolve(&self, input: &str) -> Result<PathBuf, ToolError> {
        let Some(rest) = input.strip_prefix("out:") else {
            return Err(ToolError::new(
                ErrorCode::OutsideSandbox,
                "the path is outside the folders MyChess may use",
            ));
        };
        if rest.is_empty() || rest.split('/').any(|part| part == ".." || part.is_empty()) {
            return Err(ToolError::new(
                ErrorCode::OutsideSandbox,
                "`..` is not allowed in paths",
            ));
        }
        if !rest.to_ascii_lowercase().ends_with(".pgn") {
            return Err(ToolError::new(
                ErrorCode::OutsideSandbox,
                "only files with these extensions are allowed here: pgn",
            ));
        }
        let mut path = self.root.clone();
        for part in rest.split('/') {
            path.push(part);
        }
        Ok(path)
    }

    fn display(&self, path: &Path) -> String {
        match path.strip_prefix(&self.root) {
            Ok(rest) => format!(
                "out:{}",
                rest.components()
                    .map(|c| c.as_os_str().to_string_lossy().into_owned())
                    .collect::<Vec<_>>()
                    .join("/")
            ),
            Err(_) => "out:<path>".to_owned(),
        }
    }
}

struct Fixture {
    _dir: tempfile::TempDir,
    out: PathBuf,
    store: StudyStore,
    ctx: ToolContext,
}

fn bare_context() -> ToolContext {
    ToolContext::new(Vec::new(), None, EngineLimits::default(), EnginePool::new())
}

fn chapter(movetext: &str) -> mychess_core::Game {
    parse_movetext(movetext, &Position::new(), &ReadOptions::default()).game
}

/// A studies folder holding `lines` with three chapters, plus a write target
/// over an empty `out` folder.
fn fixture() -> Fixture {
    let dir = tempfile::tempdir().expect("tempdir");
    let base = dir.path().to_path_buf();
    let out = base.join("out");
    std::fs::create_dir_all(&out).expect("mkdir");
    let store = StudyStore::new(base.join("Studies"));
    let mut study = store
        .create("lines", StudyMeta::new("Lines"))
        .expect("create");
    study.chapters.push(chapter("1. e4 c5 2. Nf3 d6"));
    study.chapters.push(chapter("1. d4 Nf6 2. c4 e6"));
    study.chapters.push(chapter("1. c4 e5"));
    store.save(&mut study, None).expect("save");
    let ctx = bare_context()
        .with_studies(Some(store.clone()))
        .with_write_target(Arc::new(TestTarget { root: out.clone() }));
    Fixture {
        _dir: dir,
        out,
        store,
        ctx,
    }
}

fn params(to: &str) -> StudyExportParams {
    StudyExportParams {
        study_id: "lines".to_owned(),
        to: to.to_owned(),
        chapters: None,
        overwrite: None,
    }
}

fn written(path: &Path) -> Vec<u8> {
    std::fs::read(path).expect("read the exported file")
}

#[test]
fn a_new_file_gets_the_whole_study_as_utf8_pgn_with_newlines() {
    let f = fixture();
    let answer: StudyExport = export(&f.ctx, &params("out:lines.pgn")).expect("export");
    assert_eq!(answer.file, "out:lines.pgn", "the path uses the root alias");
    assert_eq!(answer.chapters, 3);

    let bytes = written(&f.out.join("lines.pgn"));
    assert_eq!(
        answer.bytes,
        u64::try_from(bytes.len()).expect("fits"),
        "the answer counts the bytes that were written"
    );
    assert!(
        !bytes.starts_with(&[0xEF, 0xBB, 0xBF]),
        "a PGN is written without a byte-order mark"
    );
    assert!(
        !bytes.contains(&b'\r'),
        "line endings are \\n on every platform"
    );
    let text = String::from_utf8(bytes).expect("utf-8");
    assert_eq!(text.matches("[Event ").count(), 3, "one game per chapter");
    assert!(text.contains("2. Nf3 d6"), "{text}");
}

#[test]
fn a_file_that_is_already_there_needs_overwrite() {
    let f = fixture();
    let target = f.out.join("lines.pgn");
    std::fs::write(&target, b"old content\n").expect("write");

    let error = export(&f.ctx, &params("out:lines.pgn")).expect_err("refused");
    assert_eq!(error.code(), ErrorCode::AlreadyExists);
    assert!(
        error.hint().is_some_and(|hint| hint.contains("overwrite")),
        "{error:?}"
    );
    assert_eq!(
        written(&target),
        b"old content\n",
        "nothing is written when the call is refused"
    );

    let mut again = params("out:lines.pgn");
    again.overwrite = Some(true);
    let answer = export(&f.ctx, &again).expect("overwritten");
    assert_eq!(answer.chapters, 3);
    assert_ne!(written(&target), b"old content\n");
}

#[test]
fn chapters_picks_the_chapters_and_keeps_their_order() {
    let f = fixture();
    let mut picked = params("out:two.pgn");
    picked.chapters = Some(vec![3, 1]);
    let answer = export(&f.ctx, &picked).expect("export");
    assert_eq!(answer.chapters, 2);

    let text = String::from_utf8(written(&f.out.join("two.pgn"))).expect("utf-8");
    assert_eq!(text.matches("[Event ").count(), 2);
    let third = text.find("1. c4 e5").expect("chapter 3 is there");
    let first = text.find("1. e4 c5").expect("chapter 1 is there");
    assert!(
        third < first,
        "the chapters keep the order asked for: {text}"
    );
    assert!(!text.contains("Nf6"), "chapter 2 was not asked for");
}

#[test]
fn a_chapter_the_study_does_not_have_is_unknown_chapter() {
    let f = fixture();
    let mut over = params("out:lines.pgn");
    over.chapters = Some(vec![4]);
    let error = export(&f.ctx, &over).expect_err("refused");
    assert_eq!(error.code(), ErrorCode::UnknownChapter);
    assert!(
        error.hint().is_some_and(|hint| hint.contains("1 to 3")),
        "{error:?}"
    );
    assert!(
        !f.out.join("lines.pgn").exists(),
        "a refused call writes nothing"
    );
}

#[test]
fn a_study_that_is_not_there_is_unknown_study() {
    let f = fixture();
    let mut gone = params("out:gone.pgn");
    gone.study_id = "gone".to_owned();
    let error = export(&f.ctx, &gone).expect_err("refused");
    assert_eq!(error.code(), ErrorCode::UnknownStudy);

    let mut bad = params("out:bad.pgn");
    bad.study_id = "../etc/passwd".to_owned();
    let error = export(&f.ctx, &bad).expect_err("refused");
    assert_eq!(
        error.code(),
        ErrorCode::UnknownStudy,
        "an id that is not an id names no study"
    );
}

#[test]
fn a_path_the_host_refuses_is_outside_the_sandbox() {
    let f = fixture();
    for to in [
        "lines.pgn",
        "home:Databases/lines.pgn",
        "out:../escape.pgn",
        "out:lines.txt",
    ] {
        let error = export(&f.ctx, &params(to)).expect_err(to);
        assert_eq!(error.code(), ErrorCode::OutsideSandbox, "{to}");
    }
    assert!(
        std::fs::read_dir(&f.out)
            .expect("read dir")
            .next()
            .is_none(),
        "nothing was written anywhere"
    );
}

#[test]
fn without_a_write_target_the_tool_is_not_configured() {
    let f = fixture();
    let ctx = bare_context().with_studies(Some(f.store.clone()));
    let error = export(&ctx, &params("out:lines.pgn")).expect_err("refused");
    assert_eq!(error.code(), ErrorCode::NotConfigured);
    assert!(
        error
            .hint()
            .is_some_and(|hint| hint.contains("--write-dir")),
        "the hint says how the user allows writing: {error:?}"
    );
}

#[test]
fn without_a_studies_folder_the_tool_is_not_configured() {
    let f = fixture();
    let ctx = bare_context().with_write_target(Arc::new(TestTarget {
        root: f.out.clone(),
    }));
    let error = export(&ctx, &params("out:lines.pgn")).expect_err("refused");
    assert_eq!(error.code(), ErrorCode::NotConfigured);
    assert!(
        error.hint().is_some_and(|hint| hint.contains("--home")),
        "{error:?}"
    );
}

#[test]
fn a_study_with_no_chapter_writes_an_empty_file() {
    let f = fixture();
    f.store
        .create("empty", StudyMeta::new("Empty"))
        .expect("create");
    let mut empty = params("out:empty.pgn");
    empty.study_id = "empty".to_owned();
    let answer = export(&f.ctx, &empty).expect("export");
    assert_eq!(answer.chapters, 0);
    assert_eq!(answer.bytes, 0);
    assert!(answer.summary().contains("no chapter yet"), "{answer:?}");
}

#[tokio::test]
async fn the_async_form_writes_the_same_file() {
    let f = fixture();
    let answer = export_async(&f.ctx, &params("out:sub/deep/lines.pgn"))
        .await
        .expect("export");
    assert_eq!(answer.file, "out:sub/deep/lines.pgn");
    assert!(
        f.out.join("sub").join("deep").join("lines.pgn").is_file(),
        "the folders of the target are created"
    );
}

#[tokio::test]
async fn the_resource_pgn_of_a_study_and_of_one_chapter() {
    let f = fixture();
    let whole = study_pgn_async(&f.ctx, "lines", None).await.expect("study");
    assert_eq!(whole.matches("[Event ").count(), 3);

    let one = study_pgn_async(&f.ctx, "lines", Some(2))
        .await
        .expect("chapter");
    assert_eq!(one.matches("[Event ").count(), 1);
    assert!(one.contains("Nf6"), "chapter 2 is the second one: {one}");

    let error = study_pgn_async(&f.ctx, "lines", Some(9))
        .await
        .expect_err("refused");
    assert_eq!(error.code(), ErrorCode::UnknownChapter);
    let error = study_pgn_async(&f.ctx, "gone", None)
        .await
        .expect_err("refused");
    assert_eq!(error.code(), ErrorCode::UnknownStudy);
}
