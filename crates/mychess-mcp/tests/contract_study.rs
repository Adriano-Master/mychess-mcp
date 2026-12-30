//! The study tools through an in-process client (spec M10-1 section 6.4,
//! D4711-D4718, D4804, D4805): one authoring session from an empty folder to
//! an exported PGN, and the errors the model has to recover from.
//!
//! The server is the one production builds (`MyChessServer::new`), so the
//! test also covers the wiring of the studies folder in `Config::tool_context`.
//! Everything happens in a temporary MyChess folder: no engine, no network and
//! no file of the user's machine.
#![allow(clippy::expect_used, clippy::unwrap_used)]

mod common;

use std::path::{Path, PathBuf};

use clap::Parser;
use mychess_app::start::LayoutInputs;
use mychess_mcp::{Cli, Config};
use serde_json::{Value, json};

use common::{call, connect, structured, text};

/// A MyChess folder and a folder the server may write (`write1:`).
fn config_for(scratch: &Path) -> (Config, PathBuf) {
    let home = scratch.join("home");
    let out = scratch.join("out");
    std::fs::create_dir_all(&out).expect("mkdir");
    let cli = Cli::try_parse_from([
        "mychess-mcp",
        "--home",
        &home.to_string_lossy(),
        "--write-dir",
        &out.to_string_lossy(),
    ])
    .expect("parse");
    (
        Config::resolve(&cli.options(), LayoutInputs::default()),
        out,
    )
}

/// The studies folder of a MyChess folder that `--home` named.
fn studies_of(scratch: &Path) -> PathBuf {
    scratch.join("home").join("MyChess").join("Studies")
}

fn field<'a>(result: &'a Value, key: &str) -> &'a Value {
    result.get(key).unwrap_or_else(|| panic!("no `{key}`"))
}

fn string_of(result: &Value, key: &str) -> String {
    field(result, key)
        .as_str()
        .unwrap_or_else(|| panic!("`{key}` is not a string"))
        .to_owned()
}

#[tokio::test]
#[allow(clippy::too_many_lines)] // one session, step by step, in order
async fn a_whole_authoring_session_works_through_the_protocol() {
    let scratch = tempfile::tempdir().expect("tempdir");
    let (config, out) = config_for(scratch.path());
    let client = connect(&config, true).await;

    // 1. An empty study. The folder did not exist: the tool creates it.
    let created = call(&client, "study_create", &json!({"name": "Najdorf lines"})).await;
    assert_eq!(created.is_error, Some(false), "{}", text(&created));
    let created = structured(&created);
    let study_id = string_of(created, "study_id");
    assert_eq!(study_id, "najdorf-lines");
    assert!(
        studies_of(scratch.path())
            .join("najdorf-lines.pgn")
            .exists(),
        "the PGN is written before the answer (D4714)"
    );
    let revision = string_of(created, "revision");
    assert_eq!(revision.len(), 16, "FNV-1a in hex (D4713)");

    // 2. A chapter of its own line, with the revision of the answer.
    let chapter = call(
        &client,
        "chapter_create",
        &json!({
            "study_id": study_id,
            "name": "Main line",
            "expected_revision": revision,
            "from": {"moves": ["e4", "c5", "Nf3", "d6"]},
        }),
    )
    .await;
    assert_eq!(chapter.is_error, Some(false), "{}", text(&chapter));
    let chapter = structured(&chapter);
    assert_eq!(field(chapter, "chapter"), 1);
    let revision = string_of(chapter, "revision");

    // 3. Moves from a node of that line, as a variation.
    let added = call(
        &client,
        "chapter_add_moves",
        &json!({
            "study_id": study_id,
            "chapter": 1,
            "after": ["e4", "c5", "Nf3"],
            "moves": ["Nc6", "d4"],
            "as": "variation",
            "expected_revision": revision,
        }),
    )
    .await;
    assert_eq!(added.is_error, Some(false), "{}", text(&added));
    let added = structured(&added);
    assert_eq!(field(added, "created"), 2, "both moves are new");
    let revision = string_of(added, "revision");

    // 4. A comment and an arrow on a node of the main line.
    let annotated = call(
        &client,
        "chapter_annotate",
        &json!({
            "study_id": study_id,
            "chapter": 1,
            "expected_revision": revision,
            "annotations": [{
                "path": ["e4", "c5", "Nf3", "d6"],
                "comment": "The Najdorf starts here.",
                "nags": ["!"],
                "arrows": [{"from": "d2", "to": "d4", "color": "green"}],
            }],
        }),
    )
    .await;
    assert_eq!(annotated.is_error, Some(false), "{}", text(&annotated));
    let revision = string_of(structured(&annotated), "revision");

    // 5. The tree comes back with the path, the comment and the arrow.
    let got = call(
        &client,
        "study_get",
        &json!({"study_id": study_id, "chapter": 1}),
    )
    .await;
    assert_eq!(got.is_error, Some(false), "{}", text(&got));
    let tree = structured(&got);
    let pgn_of_the_node = tree.to_string();
    assert!(
        pgn_of_the_node.contains("The Najdorf starts here."),
        "the comment is in the tree: {pgn_of_the_node}"
    );
    assert!(
        pgn_of_the_node.contains("d2") && pgn_of_the_node.contains("d4"),
        "the arrow is a field of its own: {pgn_of_the_node}"
    );
    assert!(
        !pgn_of_the_node.contains("[%cal"),
        "marks never go back as text: {pgn_of_the_node}"
    );

    // 6. The study is listed, with its chapter counted.
    let listed = call(&client, "study_list", &json!({})).await;
    let listed = structured(&listed);
    assert_eq!(field(listed, "total"), 1);
    let studies = field(listed, "studies").as_array().expect("array").clone();
    assert_eq!(string_of(&studies[0], "study_id"), study_id);
    assert_eq!(field(&studies[0], "chapters"), 1);

    // 7. Exported to the folder `--write-dir` allowed, named by its alias.
    let exported = call(
        &client,
        "study_export",
        &json!({"study_id": study_id, "to": "write1:najdorf.pgn"}),
    )
    .await;
    assert_eq!(exported.is_error, Some(false), "{}", text(&exported));
    let exported = structured(&exported);
    assert_eq!(string_of(exported, "file"), "write1:najdorf.pgn");
    let written = std::fs::read_to_string(out.join("najdorf.pgn")).expect("the file is there");
    assert!(written.contains("1. e4 c5 2. Nf3 d6"), "{written}");
    assert!(!written.contains('\r'), "LF endings only");

    // 8. A revision that is no longer the current one stops a write, and the
    // answer says which one is.
    let stale = call(
        &client,
        "chapter_annotate",
        &json!({
            "study_id": study_id,
            "chapter": 1,
            "expected_revision": "0000000000000000",
            "annotations": [{"path": [], "comment": "late"}],
        }),
    )
    .await;
    assert_eq!(stale.is_error, Some(true));
    let stale = structured(&stale);
    assert_eq!(field(stale, "code"), "revision_conflict");
    assert!(field(stale, "hint").is_string());
    assert!(
        stale.to_string().contains(&revision),
        "the current revision is in the answer: {stale}"
    );

    client.cancel().await.expect("cancel");
}

#[tokio::test]
async fn a_study_the_folder_does_not_have_is_an_unknown_study() {
    let scratch = tempfile::tempdir().expect("tempdir");
    let (config, _) = config_for(scratch.path());
    let client = connect(&config, true).await;

    let answer = call(&client, "study_get", &json!({"study_id": "nothing"})).await;
    assert_eq!(answer.is_error, Some(true));
    assert_eq!(field(structured(&answer), "code"), "unknown_study");

    // An empty folder lists nothing, and that is not an error.
    let listed = call(&client, "study_list", &json!({})).await;
    assert_eq!(listed.is_error, Some(false), "{}", text(&listed));
    assert_eq!(field(structured(&listed), "total"), 0);

    client.cancel().await.expect("cancel");
}

#[tokio::test]
async fn an_illegal_move_writes_nothing_and_lists_the_legal_ones() {
    let scratch = tempfile::tempdir().expect("tempdir");
    let (config, _) = config_for(scratch.path());
    let client = connect(&config, true).await;

    let created = call(&client, "study_create", &json!({"name": "Try"})).await;
    let study_id = string_of(structured(&created), "study_id");
    let chapter = call(
        &client,
        "chapter_create",
        &json!({"study_id": study_id, "name": "One"}),
    )
    .await;
    let revision = string_of(structured(&chapter), "revision");

    let answer = call(
        &client,
        "chapter_add_moves",
        &json!({
            "study_id": study_id,
            "chapter": 1,
            "after": [],
            // After 2. Ke2 Ke7 the king blocks the queen: Qh5 is illegal.
            "moves": ["e4", "e5", "Ke2", "Ke7", "Qh5"],
        }),
    )
    .await;
    assert_eq!(answer.is_error, Some(true));
    let body = structured(&answer);
    assert_eq!(field(body, "code"), "illegal_move");
    assert!(
        body.to_string().contains("Qh5"),
        "the move that failed is named: {body}"
    );

    // Nothing was written: the revision did not move.
    let got = call(&client, "study_get", &json!({"study_id": study_id})).await;
    assert_eq!(string_of(structured(&got), "revision"), revision);

    client.cancel().await.expect("cancel");
}

#[tokio::test]
async fn an_export_outside_the_allowed_folders_is_refused() {
    let scratch = tempfile::tempdir().expect("tempdir");
    let (config, _) = config_for(scratch.path());
    let client = connect(&config, true).await;

    let created = call(&client, "study_create", &json!({"name": "Try"})).await;
    let study_id = string_of(structured(&created), "study_id");
    for target in [
        "/etc/passwd",
        "write1:../escape.pgn",
        "allow1:copy.pgn",
        "write1:copy.txt",
    ] {
        let answer = call(
            &client,
            "study_export",
            &json!({"study_id": study_id, "to": target}),
        )
        .await;
        assert_eq!(answer.is_error, Some(true), "{target}");
        assert_eq!(
            field(structured(&answer), "code"),
            "outside_sandbox",
            "{target}"
        );
        let body = structured(&answer).to_string();
        assert!(
            !body.contains(&scratch.path().to_string_lossy().to_string()),
            "no absolute path of the machine in the answer: {body}"
        );
    }

    client.cancel().await.expect("cancel");
}
