//! The MCP resources through an in-process client (spec M10-1 section 8,
//! D4738, D4740): the templates, the PGN of a study, of a chapter and of a
//! game of a database, and the annotation guide.
//!
//! The studies folder and the database live in a temporary MyChess folder; no
//! engine, no network and no file of the user's machine.
#![allow(clippy::expect_used, clippy::unwrap_used)]

mod common;

use std::path::{Path, PathBuf};

use clap::Parser;
use mychess_app::llm_tools::ToolContext;
use mychess_app::start::LayoutInputs;
use mychess_app::study::StudyStore;
use mychess_mcp::{Cli, Config, MyChessServer};
use rmcp::ServiceExt;
use rmcp::model::{ReadResourceRequestParams, ReadResourceResult, ResourceContents};
use rmcp::service::ServiceError;

const GUIDE_URI: &str = "mychess://guides/annotation";

/// Two chapters, as a PGN the user could have dropped in the folder.
const STUDY_PGN: &str = "[Event \"Lines\"]\n[Result \"*\"]\n\n1. e4 c5 2. Nf3 d6 *\n\n\
    [Event \"Lines\"]\n[Result \"*\"]\n\n1. d4 Nf6 2. c4 e6 *\n";

const GAMES: &str = "[Event \"Candidates\"]\n[Site \"London\"]\n[Date \"2024.04.10\"]\n\
    [White \"Alpha, A\"]\n[Black \"Beta, B\"]\n[Result \"1-0\"]\n\n1. e4 c5 2. Nf3 d6 1-0\n";

fn make_si4(dir: &Path, name: &str, pgn: &str) -> PathBuf {
    use mychess_db::si4::Si4Writer;
    use mychess_db::{CancelToken, ImportOptions, NoProgress, import_pgn};

    std::fs::create_dir_all(dir).expect("mkdir");
    let base = dir.join(name);
    let mut writer = Si4Writer::create(&base, 0).expect("create si4");
    import_pgn(
        pgn.as_bytes(),
        &mut writer,
        &ImportOptions::default(),
        None,
        &mut NoProgress,
        &CancelToken::new(),
    )
    .expect("import");
    drop(writer);
    base.with_extension("si4")
}

/// A MyChess folder with `Databases/twic.si4` (one game) and a study `lines`
/// of two chapters.
fn home_with_study(scratch: &Path) -> PathBuf {
    let home = scratch.join("MyChess");
    make_si4(&home.join("Databases"), "twic", GAMES);
    let studies = home.join("Studies");
    std::fs::create_dir_all(&studies).expect("mkdir");
    std::fs::write(studies.join("lines.pgn"), STUDY_PGN).expect("write study");
    home
}

fn config_for(scratch: &Path) -> Config {
    let cli =
        Cli::try_parse_from(["mychess-mcp", "--home", &scratch.to_string_lossy()]).expect("parse");
    Config::resolve(&cli.options(), LayoutInputs::default())
}

/// A client over a server whose context knows the studies folder of `home`
/// (the databases come from the configuration itself).
async fn client_for(config: &Config, home: &Path) -> common::Client {
    let tools: ToolContext = config
        .tool_context()
        .with_studies(Some(StudyStore::new(home.join("Studies"))));
    let (server_end, client_end) = tokio::io::duplex(1 << 20);
    let server = MyChessServer::with_tool_context(config, tools);
    tokio::spawn(async move {
        if let Ok(running) = server.serve(server_end).await {
            drop(running.waiting().await);
        }
    });
    common::TestClient
        .serve(client_end)
        .await
        .expect("connects")
}

/// The text and the media type of the single content block of a read.
fn one_text(result: &ReadResourceResult) -> (String, String) {
    assert_eq!(result.contents.len(), 1, "one block per resource");
    match &result.contents[0] {
        ResourceContents::TextResourceContents {
            text, mime_type, ..
        } => (text.clone(), mime_type.clone().unwrap_or_default()),
        other => panic!("the resource is not text: {other:?}"),
    }
}

async fn read(client: &common::Client, uri: &str) -> Result<ReadResourceResult, ServiceError> {
    client
        .read_resource(ReadResourceRequestParams::new(uri))
        .await
}

#[tokio::test]
async fn the_three_pgn_resources_are_templates() {
    let scratch = tempfile::tempdir().expect("tempdir");
    let home = home_with_study(scratch.path());
    let client = client_for(&config_for(scratch.path()), &home).await;

    let listed = client
        .list_resource_templates(None)
        .await
        .expect("templates");
    let uris: Vec<String> = listed
        .resource_templates
        .iter()
        .map(|template| template.uri_template.clone())
        .collect();
    assert_eq!(
        uris,
        vec![
            "mychess://studies/{study_id}".to_owned(),
            "mychess://studies/{study_id}/chapters/{chapter}".to_owned(),
            "mychess://bases/{base_id}/games/{number}".to_owned(),
        ]
    );
    for template in &listed.resource_templates {
        assert_eq!(
            template.mime_type.as_deref(),
            Some("application/vnd.chess-pgn"),
            "{}",
            template.uri_template
        );
    }
    client.cancel().await.expect("cancel");
}

#[tokio::test]
async fn the_annotation_guide_is_the_fixed_resource() {
    let scratch = tempfile::tempdir().expect("tempdir");
    let home = home_with_study(scratch.path());
    let client = client_for(&config_for(scratch.path()), &home).await;

    let listed = client.list_resources(None).await.expect("resources");
    assert_eq!(listed.resources.len(), 1);
    let guide = &listed.resources[0];
    assert_eq!(guide.uri, GUIDE_URI);
    assert_eq!(guide.mime_type.as_deref(), Some("text/markdown"));
    assert!(guide.description.is_some(), "the model reads the listing");
    client.cancel().await.expect("cancel");
}

#[tokio::test]
async fn a_study_reads_as_the_pgn_of_every_chapter() {
    let scratch = tempfile::tempdir().expect("tempdir");
    let home = home_with_study(scratch.path());
    let client = client_for(&config_for(scratch.path()), &home).await;

    let result = read(&client, "mychess://studies/lines")
        .await
        .expect("study");
    let (text, mime) = one_text(&result);
    assert_eq!(mime, "application/vnd.chess-pgn");
    assert_eq!(text.matches("[Event ").count(), 2, "{text}");
    assert!(text.contains("2. Nf3 d6"), "{text}");
    assert!(!text.contains('\r'), "the PGN is written with \\n");
    client.cancel().await.expect("cancel");
}

#[tokio::test]
async fn a_chapter_reads_as_the_pgn_of_that_chapter_only() {
    let scratch = tempfile::tempdir().expect("tempdir");
    let home = home_with_study(scratch.path());
    let client = client_for(&config_for(scratch.path()), &home).await;

    let result = read(&client, "mychess://studies/lines/chapters/2")
        .await
        .expect("chapter");
    let (text, mime) = one_text(&result);
    assert_eq!(mime, "application/vnd.chess-pgn");
    assert_eq!(text.matches("[Event ").count(), 1, "{text}");
    assert!(
        text.contains("Nf6") && !text.contains("c5"),
        "chapter 2 is the second chapter: {text}"
    );
    client.cancel().await.expect("cancel");
}

#[tokio::test]
async fn a_game_of_a_database_reads_as_pgn_with_its_headers() {
    let scratch = tempfile::tempdir().expect("tempdir");
    let home = home_with_study(scratch.path());
    let client = client_for(&config_for(scratch.path()), &home).await;

    let result = read(&client, "mychess://bases/twic/games/1")
        .await
        .expect("game");
    let (text, mime) = one_text(&result);
    assert_eq!(mime, "application/vnd.chess-pgn");
    assert!(text.contains("[White \"Alpha, A\"]"), "{text}");
    assert!(text.contains("1. e4 c5"), "{text}");
    client.cancel().await.expect("cancel");
}

#[tokio::test]
async fn the_guide_reads_as_markdown_with_the_english_san_rule() {
    let scratch = tempfile::tempdir().expect("tempdir");
    let home = home_with_study(scratch.path());
    let client = client_for(&config_for(scratch.path()), &home).await;

    let result = read(&client, GUIDE_URI).await.expect("guide");
    let (text, mime) = one_text(&result);
    assert_eq!(mime, "text/markdown");
    assert!(text.contains("English SAN"), "D4740 is in the guide");
    assert!(text.contains("$1"), "the NAG table is in the guide");
    assert!(text.contains('G'), "the arrow colours are in the guide");
    client.cancel().await.expect("cancel");
}

#[tokio::test]
async fn an_unknown_uri_and_an_unknown_study_are_refused() {
    let scratch = tempfile::tempdir().expect("tempdir");
    let home = home_with_study(scratch.path());
    let client = client_for(&config_for(scratch.path()), &home).await;

    for uri in [
        "mychess://guides/other",
        "file:///etc/passwd",
        "mychess://studies/lines/chapters/9",
        "mychess://studies/gone",
        "mychess://bases/nope/games/1",
        "mychess://bases/twic/games/99",
    ] {
        let error = read(&client, uri).await.expect_err(uri);
        match error {
            ServiceError::McpError(data) => assert!(
                !data.message.is_empty(),
                "{uri} is refused with a message the client can show"
            ),
            other => panic!("{uri}: {other:?}"),
        }
    }
    client.cancel().await.expect("cancel");
}

#[tokio::test]
async fn a_study_id_that_is_not_an_id_names_no_resource() {
    let scratch = tempfile::tempdir().expect("tempdir");
    let home = home_with_study(scratch.path());
    let client = client_for(&config_for(scratch.path()), &home).await;

    for uri in [
        "mychess://studies/..",
        "mychess://studies/Lines",
        "mychess://studies/..%2F..%2Fetc%2Fpasswd",
        "mychess://studies/lines.pgn",
    ] {
        let error = read(&client, uri).await.expect_err(uri);
        assert!(
            matches!(error, ServiceError::McpError(_)),
            "{uri}: {error:?}"
        );
    }
    // The real id still works, so the refusals are about the ids and not
    // about the folder.
    drop(
        read(&client, "mychess://studies/lines")
            .await
            .expect("the study itself reads"),
    );
    client.cancel().await.expect("cancel");
}
