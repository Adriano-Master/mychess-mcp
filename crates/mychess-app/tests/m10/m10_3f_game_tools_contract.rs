#![allow(
    clippy::assert_is_empty,
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::large_futures // the online rig owns the whole `AppState` across awaits
)]
//! Contract tests of the game tools of the assistant, slice f (spec M10-3
//! section 12 and D5025-D5029): the gaps of the first suite. Dates, Unicode,
//! unknown keys, the name book, the undo group, `game_new` edge cases, the
//! saved Clipbase game, the embedded commands, a whole conversation and the
//! online lock.

use crate::m8_3_common;
use std::collections::VecDeque;
use std::sync::Arc;

use m8_3_common::{Rig as Online, finished};
use mychess_app::assistant::{
    AssistantHandle, AssistantMessage as A, AssistantPreset, AssistantStatus, ChatItem,
};
use mychess_app::llm_tools::ErrorCode;
use mychess_app::{AppState, Effect, GameMessage, Message, NameKind, SlotId, perform, update};
use mychess_core::{Game, GameResult, Tags};
use mychess_db::GameSource;
use mychess_llm::ClientOptions;
use mychess_llm::testing::{FakeLlm, Reply};
use mychess_online::MemoryStore;
use mychess_pgn::write::{WriteOptions, game_to_string};
use serde_json::{Value, json};

const CHAT: &str = "/v1/chat/completions";

struct Rig {
    app: AppState,
    fake: FakeLlm,
    _dir: tempfile::TempDir,
}

impl Rig {
    async fn new() -> Rig {
        let fake = FakeLlm::start().await.expect("fake server");
        let handle = AssistantHandle::with_stores(
            Arc::new(MemoryStore::new()),
            None,
            ClientOptions::default(),
        );
        let mut app = AppState::default();
        app.set_assistant_handle(handle);
        let mut prefs = (*app.prefs.assistant).clone();
        prefs.preset = AssistantPreset::Custom;
        prefs.base_url = fake.base_url_v1();
        "test-model".clone_into(&mut prefs.model);
        drop(update(&mut app, A::SetPrefs(Box::new(prefs)).into()));
        // The editor starts on the Clipbase; D5040: a game that belongs to
        // the Clipbase is not copied into it, so work in a file base.
        let dir = tempfile::tempdir().expect("dir");
        let path = dir.path().join("work.pgn");
        std::fs::write(&path, "[Event \"?\"]\n\n*\n").expect("pgn");
        Box::pin(open_base(&mut app, path)).await;
        assert!(!app.bases.current().is_clipbase(), "a file base is current");
        Rig {
            app,
            fake,
            _dir: dir,
        }
    }

    async fn drive(&mut self, message: impl Into<Message>) {
        let mut queue: VecDeque<Effect> = update(&mut self.app, message.into()).into();
        while let Some(effect) = queue.pop_front() {
            if !matches!(effect, Effect::Assistant(_)) {
                continue;
            }
            let answer = perform(effect).await;
            queue.extend(update(&mut self.app, answer));
        }
    }

    /// One tool call: the content of its result as JSON.
    async fn call(&mut self, name: &str, args: &Value) -> Value {
        let call = json!({"id": "c0", "type": "function",
            "function": {"name": name, "arguments": args.to_string()}});
        self.fake.enqueue(
            "POST",
            CHAT,
            Reply::openai_message(
                &json!({"role": "assistant", "content": null, "tool_calls": [call]}),
                "tool_calls",
                (20, 7),
            ),
        );
        self.fake.enqueue("POST", CHAT, Reply::openai_text("ok"));
        self.drive(A::Send("go".to_owned())).await;
        let requests = self.fake.requests_for("POST", CHAT);
        let last = requests.last().expect("follow-up request").json();
        let content = last["messages"]
            .as_array()
            .expect("messages")
            .iter()
            .rfind(|m| m["role"] == "tool")
            .expect("tool message")["content"]
            .as_str()
            .expect("text")
            .to_owned();
        // A new conversation per call keeps the requests independent.
        self.drive(A::NewConversation).await;
        serde_json::from_str(&content).expect("json result")
    }

    fn tags(&self) -> Tags {
        self.app.session.game().tags().clone()
    }

    fn clipbase_len(&self) -> u32 {
        let slot = self.app.bases.slot(SlotId::CLIPBASE).expect("clipbase");
        GameSource::len(&*slot.source.read())
    }

    fn undo(&mut self) {
        drop(update(&mut self.app, GameMessage::Undo.into()));
    }
}

fn code(result: &Value) -> &str {
    result["code"].as_str().unwrap_or("")
}

fn pgn(game: &Game) -> String {
    game_to_string(game, &WriteOptions::default()).expect("pgn")
}

impl Rig {
    async fn headers(&mut self, headers: Value) -> Value {
        self.call("game_set_headers", &json!({ "headers": headers }))
            .await
    }

    /// The `n`th game (1-based) of the Clipbase.
    fn clip_game(&self, n: u32) -> Game {
        let slot = self.app.bases.slot(SlotId::CLIPBASE).expect("clipbase");
        slot.source.lock().game(n).expect("clipbase game")
    }
}

// ---- 1. game_set_headers -------------------------------------------------

#[tokio::test]
async fn partial_dates_are_accepted() {
    let mut rig = Box::pin(Rig::new()).await;
    for date in [
        "2024.??.??",
        "????.??.??",
        "2024.05.??",
        "2024.05.17",
        "2024.02.29",
    ] {
        let result = rig.headers(json!({ "Date": date })).await;
        assert_eq!(code(&result), "", "{date}: {result}");
        assert_eq!(rig.tags().date.to_string(), date);
        assert_eq!(result["headers"]["Date"], date);
    }
}

#[tokio::test]
async fn impossible_or_malformed_dates_are_refused_and_change_nothing() {
    let mut rig = Box::pin(Rig::new()).await;
    let before = rig.tags();
    for date in [
        "2024.13.01",
        "2024.05.32",
        "24.05.01",
        "2024/05/01",
        "2024.5.?",
        "2024.05.1?",
        "20245.01.01",
        "abcd.ef.gh",
        "2024.05.01 ",
    ] {
        let result = rig.headers(json!({ "Date": date })).await;
        // A trailing blank is trimmed (the text is trimmed first), so that
        // one is the only value that may be accepted.
        if date.trim() == "2024.05.01" {
            continue;
        }
        assert_eq!(code(&result), "invalid_arguments", "{date}: {result}");
        assert_eq!(rig.tags(), before, "{date}");
    }
}

#[tokio::test]
async fn header_limit_counts_characters_not_bytes() {
    let mut rig = Box::pin(Rig::new()).await;
    let ok = "é".repeat(255); // 510 bytes
    let result = rig.headers(json!({ "White": ok })).await;
    assert_eq!(code(&result), "", "{result}");
    assert_eq!(rig.tags().white.chars().count(), 255);
    let too_long = "日".repeat(256);
    let result = rig.headers(json!({ "Black": too_long })).await;
    assert_eq!(code(&result), "limit_exceeded", "{result}");
    assert_eq!(rig.tags().black, "?");
    let result = rig.headers(json!({ "Event": "Köln 日本 ♟ Zürich" })).await;
    assert_eq!(code(&result), "", "{result}");
    assert_eq!(rig.tags().event, "Köln 日本 ♟ Zürich");
}

#[tokio::test]
async fn control_characters_are_refused() {
    let mut rig = Box::pin(Rig::new()).await;
    for text in ["a\rb", "a\u{0}b", "a\u{7}b", "a\u{1b}[0m", "a\u{85}b"] {
        let result = rig.headers(json!({ "Site": text })).await;
        assert_eq!(code(&result), "invalid_arguments", "{text:?}: {result}");
    }
    assert_eq!(rig.tags(), Tags::default());
}

#[tokio::test]
async fn elo_accepts_numbers_and_numeric_text_in_range() {
    let mut rig = Box::pin(Rig::new()).await;
    for (value, expected) in [
        (json!(1500), 1500),
        (json!("1600"), 1600),
        (json!(" 1700 "), 1700),
        (json!(4000), 4000),
        (json!(1), 1),
    ] {
        let result = rig.headers(json!({ "WhiteElo": value })).await;
        assert_eq!(code(&result), "", "{value}: {result}");
        assert_eq!(
            rig.tags().white_rating.map(|r| r.value.get()),
            Some(expected),
            "{value}"
        );
        assert_eq!(result["headers"]["WhiteElo"], expected.to_string());
    }
    // Zero and empty remove it.
    for value in [json!(0), json!(""), json!("0")] {
        rig.headers(json!({ "WhiteElo": 1800 })).await;
        let result = rig.headers(json!({ "WhiteElo": value })).await;
        assert_eq!(code(&result), "", "{value}: {result}");
        assert_eq!(rig.tags().white_rating, None, "{value}");
    }
    // Out of range or not an integer.
    for value in [
        json!(4001),
        json!("4001"),
        json!(-1),
        json!(1500.5),
        json!("15e2"),
        json!(true),
        json!(null),
        json!([1500]),
    ] {
        let result = rig.headers(json!({ "BlackElo": value })).await;
        assert!(
            matches!(code(&result), "invalid_arguments" | "limit_exceeded"),
            "{value}: {result}"
        );
        assert_eq!(rig.tags().black_rating, None, "{value}");
    }
}

#[tokio::test]
async fn unknown_keys_and_wrong_shapes_are_refused() {
    let mut rig = Box::pin(Rig::new()).await;
    let before = rig.tags();
    for args in [
        json!({"headers": {"Colour": "x"}}),
        json!({"headers": {"white": "A"}}),
        json!({"headers": {"White": "A", "Foo": "B"}}),
        json!({"headers": {"White": "A"}, "extra": 1}),
        json!({"headers": []}),
        json!({"headers": null}),
        json!({"headers": "White=A"}),
        json!({"headers": {"White": 5}}),
        json!({"headers": {"White": null}}),
        json!({}),
        json!({"White": "A"}),
    ] {
        let result = rig.call("game_set_headers", &args).await;
        assert_eq!(code(&result), "invalid_arguments", "{args}: {result}");
        assert_eq!(rig.tags(), before, "{args}");
    }
    assert!(!rig.app.session.is_dirty());
}

#[tokio::test]
async fn fen_setup_and_eco_cannot_be_edited_here() {
    let mut rig = Box::pin(Rig::new()).await;
    let before = rig.tags();
    for key in ["FEN", "SetUp", "ECO", "Variant", "PlyCount"] {
        let result = rig.headers(json!({ key: "x" })).await;
        assert_eq!(code(&result), "invalid_arguments", "{key}: {result}");
    }
    assert_eq!(rig.tags(), before);
    assert_eq!(
        rig.app.session.game().start_position().fen(),
        mychess_core::Position::new().fen()
    );
}

#[tokio::test]
async fn each_standard_header_goes_back_to_its_default_when_emptied() {
    let mut rig = Box::pin(Rig::new()).await;
    rig.headers(json!({
        "White": "W", "Black": "B", "Event": "E", "Site": "S", "Round": "4",
        "Date": "2000.01.01", "Result": "0-1"
    }))
    .await;
    let result = rig
        .headers(json!({
            "White": "", "Black": "", "Event": "", "Site": "", "Round": "",
            "Date": "", "Result": ""
        }))
        .await;
    assert_eq!(code(&result), "", "{result}");
    let tags = rig.tags();
    for text in [
        &tags.white,
        &tags.black,
        &tags.event,
        &tags.site,
        &tags.round,
    ] {
        assert_eq!(text, "?");
    }
    assert_eq!(tags.result, GameResult::Unknown);
    assert_eq!(tags.date.to_string(), "????.??.??");
    assert_eq!(result["headers"]["Result"], "*");
}

#[tokio::test]
async fn result_accepts_only_the_four_values() {
    let mut rig = Box::pin(Rig::new()).await;
    for (value, expected) in [
        ("1-0", GameResult::White),
        ("0-1", GameResult::Black),
        ("1/2-1/2", GameResult::Draw),
        ("*", GameResult::Unknown),
    ] {
        let result = rig.headers(json!({ "Result": value })).await;
        assert_eq!(code(&result), "", "{value}: {result}");
        assert_eq!(rig.tags().result, expected);
    }
    let before = rig.tags();
    for bad in ["1:0", "½-½", "draw", "1/2", "0-0", "1-0 "] {
        if bad.trim() == "1-0" {
            continue;
        }
        let result = rig.headers(json!({ "Result": bad })).await;
        assert_eq!(code(&result), "invalid_arguments", "{bad}: {result}");
        assert_eq!(rig.tags(), before);
    }
}

#[tokio::test]
async fn one_undo_reverts_only_the_last_call_and_names_feed_the_name_book() {
    let mut rig = Box::pin(Rig::new()).await;
    rig.headers(json!({"White": "Carlsen, Magnus", "Event": "Altibox Norway"}))
        .await;
    let after_first = rig.tags();
    rig.headers(json!({"Black": "Caruana, Fabiano", "Site": "Stavanger NOR"}))
        .await;
    rig.undo();
    assert_eq!(rig.tags(), after_first, "only the second call is undone");
    rig.undo();
    assert_eq!(rig.tags(), Tags::default());

    // The names are offered to the editor of the information dialog.
    let mut rig = Box::pin(Rig::new()).await;
    rig.headers(json!({
        "White": "Zugzwang, Zeta", "Black": "Yates, Frederick", "Event": "Qwerty Open",
        "Site": "Xanadu", "Round": "11"
    }))
    .await;
    let names = &rig.app.names;
    let has = |kind, prefix: &str, want: &str| {
        names
            .matches(kind, prefix, 5)
            .iter()
            .any(|m| m.name == want)
    };
    assert!(has(NameKind::Player, "zug", "Zugzwang, Zeta"));
    assert!(has(NameKind::Player, "yat", "Yates, Frederick"));
    assert!(has(NameKind::Event, "qwe", "Qwerty Open"));
    assert!(has(NameKind::Site, "xan", "Xanadu"));
    assert!(has(NameKind::Round, "11", "11"));
}

#[tokio::test]
async fn setting_the_same_values_again_is_harmless() {
    let mut rig = Box::pin(Rig::new()).await;
    rig.headers(json!({"White": "A"})).await;
    let result = rig.headers(json!({"White": "A"})).await;
    assert_eq!(code(&result), "", "{result}");
    assert_eq!(rig.tags().white, "A");
    // Never a panic and the history stays consistent.
    rig.undo();
    rig.undo();
    assert!(matches!(rig.tags().white.as_str(), "A" | "?"));
}

// ---- 2. game_new ---------------------------------------------------------

#[tokio::test]
async fn game_new_with_a_chess960_or_odd_castling_fen_never_corrupts_the_game() {
    let mut rig = Box::pin(Rig::new()).await;
    for fen in [
        "bbqnnrkr/pppppppp/8/8/8/8/PPPPPPPP/BBQNNRKR w HFhf - 0 1",
        "4k3/8/8/8/8/8/8/4K3 w KQkq - 0 1",
        "r3k2r/8/8/8/8/8/8/R3K2R w KQkq - 0 1",
        "4k3/8/8/8/8/8/8/4K3 b - - 0 1",
        "4k3/8/8/8/8/8/8/4K3 w - e3 0 1",
    ] {
        let result = rig.call("game_new", &json!({ "fen": fen })).await;
        match code(&result) {
            "" => {
                // Whatever was accepted must be a playable, clean game.
                assert!(!rig.app.session.is_dirty(), "{fen}");
                assert!(result["fen"].as_str().is_some(), "{fen}: {result}");
            }
            other => {
                assert_eq!(other, "invalid_position", "{fen}: {result}");
            }
        }
    }
}

#[tokio::test]
async fn game_new_fen_length_is_capped_at_256_characters() {
    let mut rig = Box::pin(Rig::new()).await;
    let fen = "4k3/8/8/8/8/8/4P3/4K3 w - - 0 1";
    let at_limit = format!("{fen}{}", " ".repeat(256 - fen.len()));
    assert_eq!(at_limit.chars().count(), 256);
    let result = rig.call("game_new", &json!({ "fen": at_limit })).await;
    assert_eq!(code(&result), "", "{result}");
    let over = format!("{fen}{}", " ".repeat(257 - fen.len()));
    let result = rig.call("game_new", &json!({ "fen": over })).await;
    assert_eq!(code(&result), "limit_exceeded", "{result}");
    // A very long multi-byte text is counted by characters and refused.
    let result = rig
        .call("game_new", &json!({ "fen": "é".repeat(300) }))
        .await;
    assert!(
        matches!(code(&result), "limit_exceeded" | "invalid_position"),
        "{result}"
    );
}

#[tokio::test]
async fn game_new_refuses_unknown_arguments() {
    let mut rig = Box::pin(Rig::new()).await;
    for args in [
        json!({"fens": "x"}),
        json!({"fen": 5}),
        json!({"fen": null, "force": true}),
    ] {
        let result = rig.call("game_new", &args).await;
        assert_eq!(code(&result), "invalid_arguments", "{args}: {result}");
    }
}

#[tokio::test]
async fn game_new_after_saving_in_the_clipbase_still_refuses() {
    let mut rig = Box::pin(Rig::new()).await;
    rig.call("game_add_moves", &json!({"moves": ["d4", "d5"]}))
        .await;
    rig.call("game_save_clipbase", &json!({})).await;
    assert!(rig.app.session.is_dirty(), "D5026: the game is not saved");
    let before = rig.app.session.game().clone();
    let result = rig.call("game_new", &json!({})).await;
    assert_eq!(code(&result), "not_available", "{result}");
    assert!(rig.app.session.game().same_content(&before));
    assert_eq!(rig.clipbase_len(), 1);
}

#[tokio::test]
async fn game_new_does_not_enter_the_undo_history() {
    let mut rig = Box::pin(Rig::new()).await;
    let fen = "4k3/8/8/8/8/8/4P3/4K3 w - - 0 1";
    rig.call("game_new", &json!({ "fen": fen })).await;
    rig.undo();
    assert_eq!(rig.app.session.game().start_position().fen(), fen);
    assert_eq!(rig.app.session.position().fen(), fen);
}

#[tokio::test]
async fn game_new_over_a_game_undone_back_to_empty_is_allowed() {
    let mut rig = Box::pin(Rig::new()).await;
    rig.call("game_add_moves", &json!({"moves": ["e4"]})).await;
    rig.undo();
    assert_eq!(rig.app.session.game().mainline().count(), 0);
    let result = rig.call("game_new", &json!({})).await;
    assert_eq!(code(&result), "", "{result}");
}

#[tokio::test]
async fn game_new_resets_headers_of_a_clean_game_with_a_fen() {
    let mut rig = Box::pin(Rig::new()).await;
    let result = rig
        .call(
            "game_new",
            &json!({"fen": "4k3/8/8/8/8/8/4P3/4K3 w - - 0 1"}),
        )
        .await;
    assert_eq!(code(&result), "", "{result}");
    // The game is clean, so a second game_new is allowed too.
    let result = rig.call("game_new", &json!({})).await;
    assert_eq!(code(&result), "", "{result}");
    assert_eq!(result["standard"], true);
    assert_eq!(
        rig.app.session.game().start_position().fen(),
        mychess_core::Position::new().fen()
    );
}

// ---- 3. game_save_clipbase -----------------------------------------------

async fn build_rich_game(rig: &mut Rig) {
    rig.headers(json!({
        "White": "Alpha, A", "Black": "Beta, B", "Event": "Contract Cup", "Round": "2",
        "Date": "2024.05.??", "Result": "1-0", "WhiteElo": 2100
    }))
    .await;
    rig.call(
        "game_add_moves",
        &json!({"moves": ["e4", "e5", "Nf3"], "comment": "Open game"}),
    )
    .await;
    // A variation on the second move.
    let var = rig
        .call(
            "game_add_moves",
            &json!({"path": ["e4"], "moves": ["c5", "Nf3"], "comment": "Sicilian"}),
        )
        .await;
    assert_eq!(code(&var), "", "{var}");
    let ann = rig
        .call(
            "game_annotate",
            &json!({"path": ["e4"], "comment": "King pawn", "nag": "!"}),
        )
        .await;
    assert_eq!(code(&ann), "", "{ann}");
}

#[tokio::test]
async fn saved_game_has_the_headers_comments_and_variations_of_the_open_one() {
    let mut rig = Box::pin(Rig::new()).await;
    build_rich_game(&mut rig).await;
    let first = rig.call("game_save_clipbase", &json!({})).await;
    let second = rig.call("game_save_clipbase", &json!({})).await;
    assert_eq!(first["game_number"], 1, "{first}");
    assert_eq!(second["game_number"], 2, "{second}");
    assert_eq!(second["clipbase_games"], 2);
    let open = rig.app.session.game().clone();
    let text = pgn(&open);
    assert!(
        text.contains("Open game") && text.contains("Sicilian"),
        "{text}"
    );
    assert!(text.contains('(') && text.contains("King pawn"), "{text}");
    for n in [1, 2] {
        let saved = rig.clip_game(n);
        assert_eq!(saved.tags().white, "Alpha, A");
        assert_eq!(saved.tags().date.to_string(), "2024.05.??");
        assert_eq!(pgn(&saved), text, "game {n} equals the open one");
    }
    // Both copies are the same and the editor keeps its own game.
    assert_eq!(pgn(&rig.clip_game(1)), pgn(&rig.clip_game(2)));
    assert_eq!(pgn(rig.app.session.game()), text);
}

#[tokio::test]
async fn the_game_list_of_the_clipbase_slot_follows_each_save() {
    let mut rig = Box::pin(Rig::new()).await;
    rig.call("game_add_moves", &json!({"moves": ["c4"]})).await;
    for expected in 1..=3u32 {
        rig.call("game_save_clipbase", &json!({})).await;
        let slot = rig.app.bases.slot(SlotId::CLIPBASE).expect("slot");
        assert_eq!(slot.total(), expected);
        assert_eq!(slot.filter().len(), expected);
    }
}

#[tokio::test]
async fn saving_an_empty_default_game_appends_it_too() {
    let mut rig = Box::pin(Rig::new()).await;
    let result = rig.call("game_save_clipbase", &json!({})).await;
    assert_eq!(code(&result), "", "{result}");
    assert_eq!(result["game_number"], 1);
    assert_eq!(rig.clipbase_len(), 1);
    assert!(!rig.app.session.is_dirty());
}

#[tokio::test]
async fn saving_keeps_the_undo_history_of_the_editor() {
    let mut rig = Box::pin(Rig::new()).await;
    rig.call("game_add_moves", &json!({"moves": ["e4", "e5"]}))
        .await;
    rig.call("game_save_clipbase", &json!({})).await;
    rig.undo();
    assert_eq!(rig.app.session.game().mainline().count(), 0);
    assert_eq!(rig.clipbase_len(), 1, "undo does not touch the Clipbase");
}

// ---- 4. embedded commands ------------------------------------------------

#[tokio::test]
async fn every_embedded_command_is_removed_from_an_annotation() {
    let mut rig = Box::pin(Rig::new()).await;
    rig.call("game_add_moves", &json!({"moves": ["e4"]})).await;
    for text in [
        "Good [%eval 0.5] move",
        "Good [%clk 0:01:00] move",
        "Good [%cal Ge2e4] move",
        "Good [%csl Rd4] move",
        "Good [%draw arrow,e2,e4,green] move",
        "Good [%EVAL 1.0] move",
        "Good [%foo] move",
        "Good [%] move",
        "[%eval 0.5][%clk 0:01:00] Good move",
        "Good [%eval 0.5]  [%clk 0:01:00] [%cal Ge2e4] move",
    ] {
        let result = rig
            .call(
                "game_annotate",
                &json!({"path": ["e4"], "comment": text, "replace": true}),
            )
            .await;
        assert_eq!(code(&result), "", "{text}: {result}");
        let comment = result["comment"].as_str().expect("comment");
        assert!(!comment.contains("[%"), "{text}: {comment}");
        assert!(
            comment.contains("Good") && comment.contains("move"),
            "{text}: {comment}"
        );
        assert!(
            result["warnings"].as_array().is_some_and(|w| !w.is_empty()),
            "{text}: {result}"
        );
        let node = rig.app.session.game().mainline().next().expect("e4");
        let stored = rig.app.session.game().comment(node).expect("n").expect("c");
        assert!(!stored.contains("[%"), "{text}: {stored}");
    }
}

#[tokio::test]
async fn plain_brackets_are_preserved_without_warnings() {
    let mut rig = Box::pin(Rig::new()).await;
    rig.call("game_add_moves", &json!({"moves": ["e4"]})).await;
    let result = rig
        .call(
            "game_annotate",
            &json!({"path": ["e4"], "comment": "See [nota] and [1] [%] no", "replace": true}),
        )
        .await;
    // `[%]` is a command-looking token; the plain brackets must survive.
    assert_eq!(code(&result), "", "{result}");
    let comment = result["comment"].as_str().expect("comment");
    assert!(
        comment.contains("[nota]") && comment.contains("[1]"),
        "{comment}"
    );
    let result = rig
        .call(
            "game_annotate",
            &json!({"path": ["e4"], "comment": "Only [nota] here", "replace": true}),
        )
        .await;
    assert_eq!(code(&result), "", "{result}");
    assert_eq!(result["comment"], "Only [nota] here");
    assert!(result.get("warnings").is_none(), "{result}");
}

#[tokio::test]
async fn an_unclosed_command_keeps_the_following_text_but_loses_its_percent() {
    let mut rig = Box::pin(Rig::new()).await;
    rig.call("game_add_moves", &json!({"moves": ["e4"]})).await;
    let result = rig
        .call(
            "game_annotate",
            &json!({"path": ["e4"], "comment": "Start [%eval 0.3 and more words", "replace": true}),
        )
        .await;
    assert_eq!(code(&result), "", "{result}");
    let comment = result["comment"].as_str().expect("comment");
    assert!(!comment.contains("[%"), "{comment}");
    assert!(
        comment.contains("Start") && comment.contains("more words"),
        "{comment}"
    );
    assert!(result["warnings"].as_array().is_some_and(|w| !w.is_empty()));
}

#[tokio::test]
async fn a_comment_of_only_commands_in_add_moves_attaches_nothing() {
    let mut rig = Box::pin(Rig::new()).await;
    let result = rig
        .call(
            "game_add_moves",
            &json!({"moves": ["e4", "e5"], "comment": "[%eval 0.5] [%clk 0:01:00]"}),
        )
        .await;
    assert_eq!(code(&result), "", "{result}");
    assert!(
        result["warnings"].as_array().is_some_and(|w| !w.is_empty()),
        "{result}"
    );
    let game = rig.app.session.game();
    for node in game.mainline() {
        let comment = game.comment(node).expect("node");
        assert!(
            comment.is_none_or(str::is_empty),
            "no comment is attached: {comment:?}"
        );
    }
}

#[tokio::test]
async fn embedded_commands_never_reach_the_saved_clipbase_game() {
    let mut rig = Box::pin(Rig::new()).await;
    rig.call(
        "game_add_moves",
        &json!({"moves": ["e4"], "comment": "Nice [%eval 9.9] [%cal Rd4d5]"}),
    )
    .await;
    rig.call("game_save_clipbase", &json!({})).await;
    let text = pgn(&rig.clip_game(1));
    assert!(text.contains("Nice"), "{text}");
    assert!(
        !text.contains("[%eval") && !text.contains("[%cal"),
        "{text}"
    );
}

// ---- 5. a whole conversation ---------------------------------------------

fn tool_call(id: &str, name: &str, args: &Value) -> Value {
    json!({"id": id, "type": "function",
        "function": {"name": name, "arguments": args.to_string()}})
}

fn calls_reply(calls: &[Value]) -> Reply {
    Reply::openai_message(
        &json!({"role": "assistant", "content": null, "tool_calls": calls}),
        "tool_calls",
        (20, 7),
    )
}

#[tokio::test]
async fn a_conversation_writes_annotates_and_saves_a_game_in_the_clipbase() {
    let mut rig = Box::pin(Rig::new()).await;
    let steps = [
        ("game_new", json!({})),
        (
            "game_add_moves",
            json!({"moves": ["e4", "e5", "Nf3", "Nc6", "Bb5"]}),
        ),
        (
            "game_set_headers",
            json!({"headers": {"White": "Me", "Black": "You", "Event": "Casual", "Result": "*"}}),
        ),
        (
            "game_annotate",
            json!({"path": ["e4", "e5", "Nf3", "Nc6", "Bb5"], "comment": "Ruy Lopez [%eval 0.3]", "nag": "!?"}),
        ),
        ("game_save_clipbase", json!({})),
    ];
    for (i, (name, args)) in steps.iter().enumerate() {
        rig.fake.enqueue(
            "POST",
            CHAT,
            calls_reply(&[tool_call(&format!("c{i}"), name, args)]),
        );
    }
    rig.fake.enqueue("POST", CHAT, Reply::openai_text("Done."));
    rig.drive(A::Send("write a game".to_owned())).await;

    // Every step answered without an error.
    let codes: Vec<_> = rig
        .app
        .assistant_view()
        .items
        .iter()
        .filter_map(|e| match &e.item {
            ChatItem::Tool(t) => Some(t.code),
            _ => None,
        })
        .collect();
    assert_eq!(codes, vec![None; 5], "{codes:?}");

    assert_eq!(rig.clipbase_len(), 1);
    let saved = rig.clip_game(1);
    assert_eq!(saved.tags().white, "Me");
    assert_eq!(saved.tags().black, "You");
    assert_eq!(saved.tags().event, "Casual");
    assert_eq!(saved.mainline().count(), 5);
    let text = pgn(&saved);
    assert!(
        text.contains("Ruy Lopez") && !text.contains("[%eval"),
        "{text}"
    );
    assert!(text.contains("1. e4 e5 2. Nf3 Nc6 3. Bb5"), "{text}");
    assert_eq!(text, pgn(rig.app.session.game()));
    assert!(rig.app.session.is_dirty(), "D5026");
}

#[tokio::test]
async fn a_failing_step_in_the_middle_does_not_stop_the_later_ones_from_answering() {
    let mut rig = Box::pin(Rig::new()).await;
    rig.call("game_add_moves", &json!({"moves": ["e4"]})).await;
    // One reply with three calls: bad headers, new (refused), save.
    rig.fake.enqueue(
        "POST",
        CHAT,
        calls_reply(&[
            tool_call(
                "a",
                "game_set_headers",
                &json!({"headers": {"Date": "2024.13.40"}}),
            ),
            tool_call("b", "game_new", &json!({})),
            tool_call("c", "game_save_clipbase", &json!({})),
        ]),
    );
    rig.fake.enqueue("POST", CHAT, Reply::openai_text("ok"));
    rig.drive(A::Send("go".to_owned())).await;
    let codes: Vec<_> = rig
        .app
        .assistant_view()
        .items
        .iter()
        .filter_map(|e| match &e.item {
            ChatItem::Tool(t) => Some(t.code),
            _ => None,
        })
        .collect();
    assert_eq!(
        codes,
        vec![
            Some(ErrorCode::InvalidArguments),
            Some(ErrorCode::NotAvailable),
            None
        ]
    );
    assert_eq!(rig.clipbase_len(), 1);
    assert_eq!(rig.tags(), Tags::default());
}

// ---- 6. online lock ------------------------------------------------------

#[tokio::test]
async fn the_game_tools_do_not_run_during_an_online_game() {
    let fake = FakeLlm::start().await.expect("fake llm");
    let handle =
        AssistantHandle::with_stores(Arc::new(MemoryStore::new()), None, ClientOptions::default());
    let mut online = Online::new(1).await;
    online.state.set_assistant_handle(handle);
    let mut prefs = (*online.state.prefs.assistant).clone();
    prefs.preset = AssistantPreset::Custom;
    prefs.base_url = fake.base_url_v1();
    "m".clone_into(&mut prefs.model);
    drop(update(
        &mut online.state,
        A::SetPrefs(Box::new(prefs)).into(),
    ));

    online.start_game().await;
    assert!(online.lock());
    fake.enqueue(
        "POST",
        CHAT,
        calls_reply(&[
            tool_call(
                "a",
                "game_set_headers",
                &json!({"headers": {"White": "Cheat"}}),
            ),
            tool_call("b", "game_new", &json!({})),
            tool_call("c", "game_save_clipbase", &json!({})),
        ]),
    );
    // New work is dropped while an online game is on: no request, no tools.
    let effects = update(&mut online.state, A::Send("go".to_owned()).into());
    assert!(effects.is_empty(), "{effects:?}");
    assert_eq!(
        online.state.assistant_view().status,
        AssistantStatus::Blocked
    );
    let ran = online
        .state
        .assistant_view()
        .items
        .iter()
        .any(|e| matches!(e.item, ChatItem::Tool(_)));
    assert!(!ran);
    assert!(fake.requests_for("POST", CHAT).is_empty());
    assert_eq!(online.clipbase_games(), 0);
    assert_ne!(online.state.session.game().tags().white, "Cheat");
    online.games[0].line(&finished("", "aborted", None));
}

#[tokio::test]
async fn zero_month_or_day_is_read_as_unknown_like_the_scid() {
    // The Scid reads a zero segment as unknown; the PGN standard has no zero.
    // Accepting it is harmless as long as it is stored as `?`.
    let mut rig = Box::pin(Rig::new()).await;
    for (date, stored) in [("2024.00.10", "2024.??.10"), ("2024.05.00", "2024.05.??")] {
        let result = rig.headers(json!({ "Date": date })).await;
        if code(&result).is_empty() {
            assert_eq!(rig.tags().date.to_string(), stored, "{date}");
        }
    }
}

#[tokio::test]
async fn day_is_only_checked_against_31_like_the_scid() {
    // Observation, not a requirement: `PartialDate::is_valid_str` (as the
    // Scid) does not check the day against the month, so Feb 30 is stored.
    // If the project decides to be stricter, flip these expectations.
    let mut rig = Box::pin(Rig::new()).await;
    for date in ["2024.02.30", "2023.02.29", "2024.04.31"] {
        let result = rig.headers(json!({ "Date": date })).await;
        assert_eq!(code(&result), "", "{date}: {result}");
        assert_eq!(rig.tags().date.to_string(), date);
    }
}

/// Opens a PGN file base and runs every effect it asks for.
async fn open_base(app: &mut AppState, path: std::path::PathBuf) {
    let mut queue: VecDeque<Effect> =
        update(app, mychess_app::BasesMessage::Open(path).into()).into();
    while let Some(effect) = queue.pop_front() {
        let answer = perform(effect).await;
        queue.extend(update(app, answer));
    }
}
