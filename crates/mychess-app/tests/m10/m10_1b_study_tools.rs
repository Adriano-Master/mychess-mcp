//! The study tools of `llm_tools` over a real studies folder (spec M10-1
//! section 6.4, D4705, D4707, D4711-D4718): `study_create`, `study_list` and
//! `study_get`.
//!
//! The folder is a temporary one. Studies with chapters are written straight
//! into it as PGN files, as the format allows (any `.pgn` the user drops in
//! `Studies/` is a study), so these tests do not depend on the tools that
//! write chapters.
#![allow(clippy::expect_used, clippy::unwrap_used)]

use mychess_app::llm_tools::study::{
    MAX_ANSWER_PGN_BYTES, StudyCreateParams, StudyFormat, StudyGetParams, StudyListParams,
    StudyView, create, create_async, get, list,
};
use mychess_app::llm_tools::{EngineLimits, EnginePool, ErrorCode, ToolContext, ToolError};
use mychess_app::study::StudyStore;

/// A chapter with a variation, comments, NAGs, arrows, marked squares and an
/// evaluation.
const SICILIAN: &str = "[Event \"Najdorf: Main line\"]\n\
    [Site \"MyChess\"]\n\
    [Date \"2026.10.30\"]\n\
    [Round \"?\"]\n\
    [White \"?\"]\n\
    [Black \"?\"]\n\
    [Result \"*\"]\n\
    [StudyName \"Najdorf\"]\n\
    [ChapterName \"Main line\"]\n\
    [Annotator \"MyChess MCP\"]\n\n\
    {The plan is f4 and long castling.} 1. e4 c5 2. Nf3 $5 {[%csl Gd4] Taking \
    the centre.} (2. Nc3 Nc6 3. g3) 2... d6 {[%cal Gd2d4] [%eval +0.32] \
    Stockfish 18, depth 24.} *\n";

/// A second chapter, from a position of its own.
const ENDGAME: &str = "[Event \"Najdorf: Rook endgame\"]\n\
    [Site \"MyChess\"]\n\
    [Date \"2026.10.31\"]\n\
    [Round \"?\"]\n\
    [White \"?\"]\n\
    [Black \"?\"]\n\
    [Result \"*\"]\n\
    [StudyName \"Najdorf\"]\n\
    [ChapterName \"Rook endgame\"]\n\
    [SetUp \"1\"]\n\
    [FEN \"8/8/8/8/8/5k2/5p2/5K1R w - - 0 1\"]\n\n\
    1. Rh3+ Kg4 *\n";

/// A store over a fresh temporary folder.
fn store() -> (tempfile::TempDir, StudyStore) {
    let dir = tempfile::tempdir().expect("tempdir");
    let store = StudyStore::new(dir.path().join("Studies"));
    (dir, store)
}

/// Writes a study straight into the folder, as a user would.
fn put(store: &StudyStore, id: &str, pgn: &str) {
    std::fs::create_dir_all(store.dir()).expect("create folder");
    std::fs::write(store.path_of(id), pgn).expect("write pgn");
}

/// Writes the `.study.toml` of a study, with the `updated` stamp of the test.
fn put_meta(store: &StudyStore, id: &str, name: &str, updated: &str) {
    std::fs::create_dir_all(store.dir()).expect("create folder");
    let text = format!(
        "format = \"mychess-study\"\nversion = 1\nname = \"{name}\"\n\
         created = \"2026-01-01T00:00:00Z\"\nupdated = \"{updated}\"\n\
         created_by = \"test\"\norientation = \"white\"\n"
    );
    std::fs::write(store.meta_path_of(id), text).expect("write meta");
}

fn named(name: &str) -> StudyCreateParams {
    StudyCreateParams {
        name: name.to_owned(),
        description: None,
        language: None,
        orientation: None,
    }
}

fn of(study_id: &str) -> StudyGetParams {
    StudyGetParams {
        study_id: study_id.to_owned(),
        chapter: None,
        format: None,
        from_path: None,
        max_nodes: None,
    }
}

fn path(moves: &[&str]) -> Vec<String> {
    moves.iter().map(|m| (*m).to_owned()).collect()
}

fn tree_of(view: &StudyView) -> &[mychess_app::llm_tools::study::TreeNode] {
    view.tree.as_deref().expect("a tree")
}

// ---------------------------------------------------------------------------
// study_create
// ---------------------------------------------------------------------------

#[test]
fn creating_a_study_writes_both_files_and_answers_with_the_file_name() {
    let (_dir, store) = store();
    let created = create(
        &store,
        &StudyCreateParams {
            name: "Najdorf: 6.Bg5!".to_owned(),
            description: Some("  Main lines for Black.  ".to_owned()),
            language: Some("pt-BR".to_owned()),
            orientation: Some(mychess_app::llm_tools::position::Side::Black),
        },
    )
    .expect("create");

    assert_eq!(created.study_id, "najdorf-6-bg5");
    assert_eq!(
        created.file, "najdorf-6-bg5.pgn",
        "the answer has no folder"
    );
    assert_eq!(created.revision.len(), 16, "{}", created.revision);
    assert!(store.path_of("najdorf-6-bg5").is_file());
    assert!(store.meta_path_of("najdorf-6-bg5").is_file());

    let view = get(&store, &of("najdorf-6-bg5")).expect("get");
    assert_eq!(view.name, "Najdorf: 6.Bg5!");
    assert_eq!(view.description.as_deref(), Some("Main lines for Black."));
    assert_eq!(view.language.as_deref(), Some("pt-BR"));
    assert_eq!(view.chapters.as_deref(), Some([].as_slice()));
    assert_eq!(view.revision, created.revision);
}

#[test]
fn a_name_already_in_use_gets_a_number() {
    let (_dir, store) = store();
    assert_eq!(
        create(&store, &named("Najdorf")).expect("1").study_id,
        "najdorf"
    );
    assert_eq!(
        create(&store, &named("Najdorf")).expect("2").study_id,
        "najdorf-2"
    );
    assert_eq!(
        create(&store, &named("najdorf")).expect("3").study_id,
        "najdorf-3"
    );
    let ids = store.ids().expect("ids");
    assert_eq!(ids, vec!["najdorf", "najdorf-2", "najdorf-3"]);
}

#[test]
fn a_name_that_is_empty_or_too_long_is_refused() {
    let (_dir, store) = store();
    for name in ["", "   ", &"a".repeat(121)] {
        let error = create(&store, &named(name)).expect_err("refused");
        assert_eq!(error.code(), ErrorCode::LimitExceeded, "{name:?}");
    }
    assert_eq!(
        create(&store, &named(&"b".repeat(120)))
            .expect("120 fits")
            .study_id
            .len(),
        64
    );
    assert_eq!(
        store.ids().expect("ids").len(),
        1,
        "only the study with the name of 120 characters was written"
    );
}

#[test]
fn a_description_or_a_language_over_the_ceiling_is_refused() {
    let (_dir, store) = store();
    let long_description = StudyCreateParams {
        description: Some("x".repeat(2001)),
        ..named("Study")
    };
    assert_eq!(
        create(&store, &long_description)
            .expect_err("refused")
            .code(),
        ErrorCode::LimitExceeded
    );
    let long_language = StudyCreateParams {
        language: Some("x".repeat(36)),
        ..named("Study")
    };
    assert_eq!(
        create(&store, &long_language).expect_err("refused").code(),
        ErrorCode::LimitExceeded
    );
    assert_eq!(store.ids().expect("ids").len(), 0, "nothing was written");
}

// ---------------------------------------------------------------------------
// study_list
// ---------------------------------------------------------------------------

#[test]
fn an_empty_folder_lists_no_study() {
    let (_dir, store) = store();
    let listing = list(&store, &StudyListParams::default()).expect("list");
    assert_eq!(listing.total, 0);
    assert_eq!(listing.studies.len(), 0);
    assert!(listing.summary().contains("study_create"));
}

#[test]
fn the_list_puts_the_most_recently_updated_first() {
    let (_dir, store) = store();
    put(&store, "older", SICILIAN);
    put_meta(&store, "older", "Older", "2026-01-02T00:00:00Z");
    put(&store, "newest", SICILIAN);
    put_meta(&store, "newest", "Newest", "2026-12-24T10:00:00Z");
    put(&store, "middle", SICILIAN);
    put_meta(&store, "middle", "Middle", "2026-06-01T00:00:00Z");

    let listing = list(&store, &StudyListParams::default()).expect("list");
    assert_eq!(listing.total, 3);
    let ids: Vec<&str> = listing
        .studies
        .iter()
        .map(|s| s.study_id.as_str())
        .collect();
    assert_eq!(ids, vec!["newest", "middle", "older"]);
    let first = &listing.studies[0];
    assert_eq!(first.name, "Newest");
    assert_eq!(first.chapters, 1);
    assert_eq!(first.updated, "2026-12-24T10:00:00Z");
}

#[test]
fn the_list_pages_with_offset_and_limit() {
    let (_dir, store) = store();
    for n in 1..=5 {
        let id = format!("study-{n}");
        put(&store, &id, SICILIAN);
        put_meta(&store, &id, &id, &format!("2026-01-0{n}T00:00:00Z"));
    }
    let page = list(
        &store,
        &StudyListParams {
            offset: Some(1),
            limit: Some(2),
        },
    )
    .expect("list");
    assert_eq!(page.total, 5, "the total counts every study, not the page");
    let ids: Vec<&str> = page.studies.iter().map(|s| s.study_id.as_str()).collect();
    assert_eq!(ids, vec!["study-4", "study-3"]);

    let past_the_end = list(
        &store,
        &StudyListParams {
            offset: Some(99),
            limit: None,
        },
    )
    .expect("list");
    assert_eq!(past_the_end.total, 5);
    assert_eq!(past_the_end.studies.len(), 0, "the page is past the end");
}

#[test]
fn a_study_the_user_dropped_in_the_folder_is_listed_with_the_defaults() {
    let (_dir, store) = store();
    put(&store, "najdorf", SICILIAN);
    let listing = list(&store, &StudyListParams::default()).expect("list");
    assert_eq!(listing.total, 1);
    let entry = &listing.studies[0];
    assert_eq!(entry.study_id, "najdorf");
    assert_eq!(entry.name, "Najdorf", "the StudyName tag names the study");
    assert_eq!(entry.chapters, 1);
    assert_eq!(entry.description, None);
}

// ---------------------------------------------------------------------------
// study_get: outline
// ---------------------------------------------------------------------------

#[test]
fn the_outline_describes_every_chapter_of_the_study() {
    let (_dir, store) = store();
    put(&store, "najdorf", &format!("{SICILIAN}\n{ENDGAME}"));

    let view = get(&store, &of("najdorf")).expect("get");
    let chapters = view.chapters.as_deref().expect("chapters");
    assert_eq!(chapters.len(), 2);

    assert_eq!(chapters[0].chapter, 1);
    assert_eq!(chapters[0].name, "Main line");
    assert_eq!(chapters[0].start_fen, None);
    assert_eq!(chapters[0].mainline_plies, 4);
    assert_eq!(chapters[0].variations, 1);
    assert_eq!(chapters[0].comments, 3, "the intro and the two comments");

    assert_eq!(chapters[1].chapter, 2);
    assert_eq!(chapters[1].name, "Rook endgame");
    assert_eq!(
        chapters[1].start_fen.as_deref(),
        Some("8/8/8/8/8/5k2/5p2/5K1R w - - 0 1")
    );
    assert_eq!(chapters[1].mainline_plies, 2);
    assert_eq!(chapters[1].variations, 0);
    assert!(!view.truncated);
    assert!(view.summary().contains("Main line"));
}

#[test]
fn an_outline_of_one_chapter_answers_only_that_chapter() {
    let (_dir, store) = store();
    put(&store, "najdorf", &format!("{SICILIAN}\n{ENDGAME}"));
    let view = get(
        &store,
        &StudyGetParams {
            chapter: Some(2),
            format: Some(StudyFormat::Outline),
            ..of("najdorf")
        },
    )
    .expect("get");
    let chapters = view.chapters.as_deref().expect("chapters");
    assert_eq!(chapters.len(), 1);
    assert_eq!(chapters[0].chapter, 2);
    assert_eq!(chapters[0].name, "Rook endgame");
}

// ---------------------------------------------------------------------------
// study_get: tree
// ---------------------------------------------------------------------------

#[test]
fn a_chapter_answers_with_its_tree_in_pre_order() {
    let (_dir, store) = store();
    put(&store, "najdorf", SICILIAN);
    let view = get(
        &store,
        &StudyGetParams {
            chapter: Some(1),
            ..of("najdorf")
        },
    )
    .expect("get");
    let tree = tree_of(&view);

    let paths: Vec<Vec<String>> = tree.iter().map(|node| node.path.clone()).collect();
    assert_eq!(
        paths,
        vec![
            path(&["e4"]),
            path(&["e4", "c5"]),
            path(&["e4", "c5", "Nf3"]),
            path(&["e4", "c5", "Nf3", "d6"]),
            path(&["e4", "c5", "Nc3"]),
            path(&["e4", "c5", "Nc3", "Nc6"]),
            path(&["e4", "c5", "Nc3", "Nc6", "g3"]),
        ]
    );
    assert_eq!(
        tree.iter().map(|node| node.mainline).collect::<Vec<bool>>(),
        vec![true, true, true, true, false, false, false]
    );
    assert_eq!(
        view.intro.as_deref(),
        Some("The plan is f4 and long castling.")
    );

    let nf3 = &tree[2];
    assert_eq!(nf3.san, "Nf3");
    assert_eq!(nf3.ply, 3);
    assert_eq!(nf3.children, 1);
    assert_eq!(nf3.nags.as_deref(), Some(["!?".to_owned()].as_slice()));
    assert_eq!(nf3.comment.as_deref(), Some("Taking the centre."));
    let squares = nf3.squares.as_deref().expect("squares");
    assert_eq!(squares[0].from, "d4");
    assert_eq!(squares[0].color, "green");
    assert_eq!(squares[0].to, None);

    let d6 = &tree[3];
    assert_eq!(d6.children, 0, "the line ends there");
    let arrows = d6.arrows.as_deref().expect("arrows");
    assert_eq!(arrows[0].from, "d2");
    assert_eq!(arrows[0].to.as_deref(), Some("d4"));
    let eval = d6.eval.as_ref().expect("eval");
    assert_eq!(eval.cp, Some(32));
    assert_eq!(eval.text, "+0.32");
    assert_eq!(eval.side_to_move, "+0.32", "White is to move after 2...d6");
    assert_eq!(
        d6.comment.as_deref(),
        Some("Stockfish 18, depth 24."),
        "the embedded commands are not repeated in the text"
    );
    assert!(!view.truncated);
}

#[test]
fn from_path_starts_the_tree_at_what_follows_the_node() {
    let (_dir, store) = store();
    put(&store, "najdorf", SICILIAN);
    let view = get(
        &store,
        &StudyGetParams {
            chapter: Some(1),
            from_path: Some(path(&["e4", "c5", "Nc3"])),
            ..of("najdorf")
        },
    )
    .expect("get");
    let paths: Vec<Vec<String>> = tree_of(&view).iter().map(|n| n.path.clone()).collect();
    assert_eq!(
        paths,
        vec![
            path(&["e4", "c5", "Nc3", "Nc6"]),
            path(&["e4", "c5", "Nc3", "Nc6", "g3"]),
        ],
        "the paths stay rooted at the start of the chapter"
    );
}

#[test]
fn from_path_takes_tolerant_san_and_uci() {
    let (_dir, store) = store();
    put(&store, "najdorf", SICILIAN);
    let view = get(
        &store,
        &StudyGetParams {
            chapter: Some(1),
            from_path: Some(path(&["e2e4", "c5", "Ngf3"])),
            ..of("najdorf")
        },
    )
    .expect("get");
    let tree = tree_of(&view);
    assert_eq!(tree.len(), 1);
    assert_eq!(tree[0].path, path(&["e4", "c5", "Nf3", "d6"]));
}

#[test]
fn a_from_path_that_names_no_node_is_a_path_error_naming_the_moves_there() {
    let (_dir, store) = store();
    put(&store, "najdorf", SICILIAN);
    let error = get(
        &store,
        &StudyGetParams {
            chapter: Some(1),
            from_path: Some(path(&["e4", "c5", "d4"])),
            ..of("najdorf")
        },
    )
    .expect_err("no node");
    assert_eq!(error.code(), ErrorCode::PathNotFound);
    let hint = error.hint().expect("hint");
    assert!(hint.contains("Nf3") && hint.contains("Nc3"), "{hint}");
}

#[test]
fn a_tree_over_max_nodes_is_cut_and_says_how_to_read_the_rest() {
    let (_dir, store) = store();
    put(&store, "najdorf", SICILIAN);
    let view = get(
        &store,
        &StudyGetParams {
            chapter: Some(1),
            max_nodes: Some(3),
            ..of("najdorf")
        },
    )
    .expect("get");
    assert_eq!(tree_of(&view).len(), 3);
    assert!(view.truncated);
    assert!(view.summary().contains("from_path"), "{}", view.summary());
}

#[test]
fn a_tree_needs_a_chapter() {
    let (_dir, store) = store();
    put(&store, "najdorf", SICILIAN);
    let error = get(
        &store,
        &StudyGetParams {
            format: Some(StudyFormat::Tree),
            ..of("najdorf")
        },
    )
    .expect_err("no chapter");
    assert_eq!(error.code(), ErrorCode::InvalidArguments);
    assert!(error.hint().is_some_and(|hint| hint.contains("chapter")));
}

#[test]
fn a_chapter_the_study_does_not_have_is_an_unknown_chapter() {
    let (_dir, store) = store();
    put(&store, "najdorf", SICILIAN);
    for chapter in [0, 2, 99] {
        let error = get(
            &store,
            &StudyGetParams {
                chapter: Some(chapter),
                ..of("najdorf")
            },
        )
        .expect_err("unknown chapter");
        assert_eq!(error.code(), ErrorCode::UnknownChapter, "chapter {chapter}");
    }
}

// ---------------------------------------------------------------------------
// study_get: pgn
// ---------------------------------------------------------------------------

#[test]
fn the_pgn_of_one_chapter_and_of_the_whole_study_can_be_read() {
    let (_dir, store) = store();
    put(&store, "najdorf", &format!("{SICILIAN}\n{ENDGAME}"));

    let whole = get(
        &store,
        &StudyGetParams {
            format: Some(StudyFormat::Pgn),
            ..of("najdorf")
        },
    )
    .expect("get");
    let text = whole.pgn.as_deref().expect("pgn");
    assert!(text.contains("[ChapterName \"Main line\"]"), "{text}");
    assert!(text.contains("[ChapterName \"Rook endgame\"]"), "{text}");
    assert!(!whole.truncated);
    assert!(whole.tree.is_none() && whole.chapters.is_none());

    let one = get(
        &store,
        &StudyGetParams {
            chapter: Some(2),
            format: Some(StudyFormat::Pgn),
            ..of("najdorf")
        },
    )
    .expect("get");
    let text = one.pgn.as_deref().expect("pgn");
    assert!(text.contains("[ChapterName \"Rook endgame\"]"), "{text}");
    assert!(!text.contains("Main line"), "{text}");
    assert!(text.contains("Rh3+"), "{text}");
}

#[test]
fn a_pgn_over_the_answer_ceiling_is_cut_and_says_so() {
    let (_dir, store) = store();
    // Three comments of 100 000 characters: more text than the 256 KiB one
    // answer may carry.
    let long = "x".repeat(100_000);
    let pgn = format!(
        "[Event \"Long\"]\n[Site \"MyChess\"]\n[Result \"*\"]\n[StudyName \"Long\"]\n\n\
         1. e4 {{{long}}} e5 {{{long}}} 2. Nf3 {{{long}}} *\n"
    );
    put(&store, "long", &pgn);

    let view = get(
        &store,
        &StudyGetParams {
            format: Some(StudyFormat::Pgn),
            ..of("long")
        },
    )
    .expect("get");
    let text = view.pgn.as_deref().expect("pgn");
    assert!(view.truncated, "{} bytes", text.len());
    assert!(text.len() <= MAX_ANSWER_PGN_BYTES);
}

// ---------------------------------------------------------------------------
// Errors
// ---------------------------------------------------------------------------

#[test]
fn a_study_that_is_not_there_is_an_unknown_study() {
    let (_dir, store) = store();
    put(&store, "najdorf", SICILIAN);
    let error = get(&store, &of("tarrasch")).expect_err("unknown");
    assert_eq!(error.code(), ErrorCode::UnknownStudy);
    assert!(error.hint().is_some_and(|hint| hint.contains("study_list")));
}

#[test]
fn an_id_that_is_not_an_id_is_refused_before_any_file_is_touched() {
    let (_dir, store) = store();
    for id in ["../etc/passwd", "Najdorf", "a/b", "", &"a".repeat(65)] {
        let error = get(&store, &of(id)).expect_err("invalid id");
        assert_eq!(error.code(), ErrorCode::InvalidArguments, "{id:?}");
        assert!(
            !error.hint().unwrap_or_default().contains('/'),
            "the hint shows no path"
        );
    }
}

#[test]
fn a_corrupt_study_is_left_out_of_the_list_without_hiding_the_others() {
    let (_dir, store) = store();
    put(&store, "najdorf", SICILIAN);
    // Over the 4 MiB a study may hold: the file cannot be read as a study.
    put(&store, "huge", &"\n".repeat(5 * 1024 * 1024));

    let listing = list(&store, &StudyListParams::default()).expect("list");
    assert_eq!(listing.total, 1);
    assert_eq!(listing.studies[0].study_id, "najdorf");

    let error = get(&store, &of("huge")).expect_err("corrupt");
    assert_eq!(error.code(), ErrorCode::CorruptFile);
}

// ---------------------------------------------------------------------------
// Without a studies folder
// ---------------------------------------------------------------------------

fn context(store: Option<StudyStore>) -> ToolContext {
    ToolContext::new(Vec::new(), None, EngineLimits::default(), EnginePool::new())
        .with_studies(store)
}

fn assert_not_configured(error: &ToolError) {
    assert_eq!(error.code(), ErrorCode::NotConfigured);
    assert!(
        error.hint().is_some_and(|hint| hint.contains("Studies")),
        "{:?}",
        error.hint()
    );
}

#[tokio::test]
async fn a_host_with_no_studies_folder_answers_not_configured() {
    let ctx = context(None);
    assert_not_configured(
        &create_async(&ctx, &named("Najdorf"))
            .await
            .expect_err("not configured"),
    );
    assert_not_configured(
        &mychess_app::llm_tools::study::list_async(&ctx, &StudyListParams::default())
            .await
            .expect_err("not configured"),
    );
    assert_not_configured(
        &mychess_app::llm_tools::study::get_async(&ctx, &of("najdorf"))
            .await
            .expect_err("not configured"),
    );
}

#[tokio::test]
async fn the_tools_run_off_the_async_threads_over_the_folder_of_the_host() {
    let (_dir, store) = store();
    let ctx = context(Some(store.clone()));
    let created = create_async(&ctx, &named("Najdorf")).await.expect("create");
    assert_eq!(created.study_id, "najdorf");

    let listing = mychess_app::llm_tools::study::list_async(&ctx, &StudyListParams::default())
        .await
        .expect("list");
    assert_eq!(listing.total, 1);

    let view = mychess_app::llm_tools::study::get_async(&ctx, &of("najdorf"))
        .await
        .expect("get");
    assert_eq!(view.study_id, "najdorf");
    assert_eq!(view.revision, created.revision);
}
