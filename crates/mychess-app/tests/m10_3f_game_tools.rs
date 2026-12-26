#![allow(clippy::unwrap_used, clippy::expect_used)]
//! The game tools of the assistant, slice f (spec M10-3 section 12,
//! D5020-D5024): `game_set_headers`, `game_new`, `game_save_clipbase` and
//! the removal of `[%...]` commands from the comments of the model (D5023).
//! Driven through the loop of the agent against the fake LLM server.

use std::collections::VecDeque;
use std::sync::Arc;

use mychess_app::assistant::{AssistantHandle, AssistantPreset};
use mychess_app::{AppState, Effect, GameMessage, Message, SlotId, perform, update};
use mychess_core::{GameResult, Tags};
use mychess_db::GameSource;
use mychess_llm::ClientOptions;
use mychess_llm::testing::{FakeLlm, Reply};
use mychess_online::MemoryStore;
use serde_json::{Value, json};

const CHAT: &str = "/v1/chat/completions";

struct Rig {
    app: AppState,
    fake: FakeLlm,
    _dir: tempfile::TempDir,
}

impl Rig {
    async fn new() -> Rig {
        Box::pin(Rig::build(true)).await
    }

    /// The app as it opens: the Clipbase is the current base (D5041).
    async fn on_clipbase() -> Rig {
        Box::pin(Rig::build(false)).await
    }

    async fn build(file_base: bool) -> Rig {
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
        drop(update(
            &mut app,
            mychess_app::assistant::AssistantMessage::SetPrefs(Box::new(prefs)).into(),
        ));
        // The editor starts on the Clipbase; D5040: a game that belongs to
        // the Clipbase is not copied into it, so work in a file base.
        let dir = tempfile::tempdir().expect("dir");
        let path = dir.path().join("work.pgn");
        std::fs::write(&path, "[Event \"?\"]\n\n*\n").expect("pgn");
        if file_base {
            Box::pin(open_base(&mut app, path)).await;
            assert!(!app.bases.current().is_clipbase(), "a file base is current");
        } else {
            assert!(app.bases.current().is_clipbase(), "the Clipbase is current");
        }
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
        self.drive(mychess_app::assistant::AssistantMessage::Send(
            "go".to_owned(),
        ))
        .await;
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
        self.drive(mychess_app::assistant::AssistantMessage::NewConversation)
            .await;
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

#[tokio::test]
async fn valid_headers_are_set_and_one_undo_reverts_them() {
    let mut rig = Box::pin(Rig::new()).await;
    let before = rig.tags();
    let result = rig
        .call(
            "game_set_headers",
            &json!({"headers": {
                "White": "Carlsen, Magnus", "Black": "Caruana, Fabiano", "Event": "Test Open",
                "Site": "Oslo NOR", "Date": "2024.05.??", "Round": "3", "Result": "1/2-1/2",
                "WhiteElo": 2830, "BlackElo": "2805", "Annotator": "MyChess"
            }}),
        )
        .await;
    assert_eq!(code(&result), "", "{result}");
    let tags = rig.tags();
    assert_eq!(tags.white, "Carlsen, Magnus");
    assert_eq!(tags.date.to_string(), "2024.05.??");
    assert_eq!(tags.result, GameResult::Draw);
    assert_eq!(tags.white_rating.map(|r| r.value.get()), Some(2830));
    assert_eq!(tags.black_rating.map(|r| r.value.get()), Some(2805));
    assert_eq!(tags.get_extra("Annotator"), Some("MyChess"));
    assert_eq!(result["headers"]["White"], "Carlsen, Magnus");
    assert_eq!(result["headers"]["WhiteElo"], "2830");
    assert!(rig.app.session.is_dirty());
    rig.undo();
    assert_eq!(rig.tags(), before, "one Ctrl+Z undoes the whole call");
}

#[tokio::test]
async fn invalid_headers_change_nothing() {
    let mut rig = Box::pin(Rig::new()).await;
    let long = "x".repeat(256);
    let cases = [
        (json!({"Date": "2024-05-01"}), "invalid_arguments"),
        (json!({"Date": "2024.13.01"}), "invalid_arguments"),
        (json!({"Date": "2024.5.1"}), "invalid_arguments"),
        (json!({"Date": "2024"}), "invalid_arguments"),
        (json!({"Result": "1-1"}), "invalid_arguments"),
        (json!({"WhiteElo": 4001}), "invalid_arguments"),
        (json!({"BlackElo": "twenty"}), "invalid_arguments"),
        (json!({"BlackElo": -5}), "invalid_arguments"),
        (json!({"White": long}), "limit_exceeded"),
        (json!({"Event": "line\nbreak"}), "invalid_arguments"),
        (json!({"Site": "tab\there"}), "invalid_arguments"),
        (json!({}), "invalid_arguments"),
        (json!({"FEN": "x"}), "invalid_arguments"),
        // One bad value spoils the whole call, even next to good ones.
        (
            json!({"White": "Good", "Result": "2-0"}),
            "invalid_arguments",
        ),
    ];
    let before = rig.tags();
    for (headers, expected) in cases {
        let result = rig
            .call("game_set_headers", &json!({ "headers": headers }))
            .await;
        assert_eq!(code(&result), expected, "{headers}: {result}");
        assert_eq!(rig.tags(), before, "{headers}");
    }
    assert!(!rig.app.session.is_dirty());
}

#[tokio::test]
async fn header_text_limit_is_255_characters_and_values_are_trimmed() {
    let mut rig = Box::pin(Rig::new()).await;
    let ok = "y".repeat(255);
    let result = rig
        .call("game_set_headers", &json!({"headers": {"Event": ok}}))
        .await;
    assert_eq!(code(&result), "");
    assert_eq!(rig.tags().event.chars().count(), 255);
    rig.call(
        "game_set_headers",
        &json!({"headers": {"Site": "  Paris  "}}),
    )
    .await;
    assert_eq!(rig.tags().site, "Paris");
}

#[tokio::test]
async fn empty_values_clear_or_restore_the_defaults() {
    let mut rig = Box::pin(Rig::new()).await;
    rig.call(
        "game_set_headers",
        &json!({"headers": {
            "White": "A", "Event": "E", "Date": "2024.01.02", "Result": "1-0",
            "WhiteElo": 2000, "Annotator": "me"
        }}),
    )
    .await;
    let result = rig
        .call(
            "game_set_headers",
            &json!({"headers": {
                "White": "", "Event": "  ", "Date": "", "Result": "",
                "WhiteElo": "", "Annotator": ""
            }}),
        )
        .await;
    assert_eq!(code(&result), "", "{result}");
    let tags = rig.tags();
    assert_eq!(tags, Tags::default());
}

#[tokio::test]
async fn header_writes_obey_the_write_rules() {
    let mut rig = Box::pin(Rig::new()).await;
    let args = json!({"headers": {"White": "A"}});
    // Not allowed by the user.
    let mut prefs = (*rig.app.prefs.assistant).clone();
    prefs.allow_game_edits = false;
    drop(update(
        &mut rig.app,
        mychess_app::assistant::AssistantMessage::SetPrefs(Box::new(prefs.clone())).into(),
    ));
    for (name, args) in [
        ("game_set_headers", args.clone()),
        ("game_new", json!({})),
        ("game_save_clipbase", json!({})),
    ] {
        let result = rig.call(name, &args).await;
        assert_eq!(code(&result), "read_only", "{name}");
    }
    assert_eq!(rig.tags(), Tags::default());
    assert_eq!(rig.clipbase_len(), 0);
    // Blocked: trial mode.
    prefs.allow_game_edits = true;
    drop(update(
        &mut rig.app,
        mychess_app::assistant::AssistantMessage::SetPrefs(Box::new(prefs)).into(),
    ));
    drop(update(
        &mut rig.app,
        GameMessage::EnterTrial { null_move: false }.into(),
    ));
    for (name, args) in [
        ("game_set_headers", args),
        ("game_new", json!({})),
        ("game_save_clipbase", json!({})),
    ] {
        let result = rig.call(name, &args).await;
        assert_eq!(code(&result), "not_available", "{name}");
    }
    assert_eq!(rig.tags(), Tags::default());
    assert_eq!(rig.clipbase_len(), 0);
}

#[tokio::test]
async fn game_new_on_a_clean_game_starts_from_the_standard_position() {
    let mut rig = Box::pin(Rig::new()).await;
    let result = rig.call("game_new", &json!({})).await;
    assert_eq!(code(&result), "", "{result}");
    assert_eq!(result["standard"], true);
    assert!(!rig.app.session.is_dirty());
    assert_eq!(rig.app.session.game().mainline().count(), 0);
}

#[tokio::test]
async fn game_new_with_a_fen_starts_there() {
    let mut rig = Box::pin(Rig::new()).await;
    let fen = "4k3/8/8/8/8/8/4P3/4K3 w - - 0 1";
    let result = rig.call("game_new", &json!({ "fen": fen })).await;
    assert_eq!(code(&result), "", "{result}");
    assert_eq!(result["standard"], false);
    assert_eq!(rig.app.session.game().start_position().fen(), fen);
    assert_eq!(rig.app.session.position().fen(), fen);
}

#[tokio::test]
async fn game_new_rejects_a_bad_fen_and_keeps_the_game() {
    let mut rig = Box::pin(Rig::new()).await;
    for (fen, expected) in [
        ("not a fen", "invalid_position"),
        ("", "invalid_position"),
        ("8/8/8/8/8/8/8/8 w - - 0 1", "invalid_position"),
    ] {
        let result = rig.call("game_new", &json!({ "fen": fen })).await;
        assert_eq!(code(&result), expected, "{fen}: {result}");
    }
    let long = format!("8/8/8/8/8/8/8/8 w - - 0 1 {}", " ".repeat(300));
    let result = rig.call("game_new", &json!({ "fen": long })).await;
    assert_eq!(code(&result), "limit_exceeded");
    assert_eq!(
        rig.app.session.game().start_position().fen(),
        mychess_core::Position::new().fen()
    );
}

#[tokio::test]
async fn game_new_never_discards_unsaved_changes() {
    let mut rig = Box::pin(Rig::new()).await;
    rig.call("game_add_moves", &json!({"moves": ["e4", "e5"]}))
        .await;
    let before = rig.app.session.game().clone();
    let result = rig.call("game_new", &json!({})).await;
    assert_eq!(code(&result), "not_available", "{result}");
    assert!(
        result["hint"]
            .as_str()
            .is_some_and(|h| h.contains("save or discard")),
        "{result}"
    );
    assert!(rig.app.session.game().same_content(&before));
    // Altered headers count as work too.
    let mut rig = Box::pin(Rig::new()).await;
    rig.call("game_set_headers", &json!({"headers": {"White": "A"}}))
        .await;
    let result = rig.call("game_new", &json!({})).await;
    assert_eq!(code(&result), "not_available");
    assert_eq!(rig.tags().white, "A");
}

#[tokio::test]
async fn save_clipbase_appends_new_games_and_never_replaces() {
    let mut rig = Box::pin(Rig::new()).await;
    rig.call("game_add_moves", &json!({"moves": ["e4", "e5"]}))
        .await;
    let first = rig.call("game_save_clipbase", &json!({})).await;
    assert_eq!(code(&first), "", "{first}");
    assert_eq!(first["game_number"], 1);
    assert_eq!(rig.clipbase_len(), 1);
    let second = rig.call("game_save_clipbase", &json!({})).await;
    assert_eq!(second["game_number"], 2);
    assert_eq!(second["clipbase_games"], 2);
    assert_eq!(rig.clipbase_len(), 2);
    // The game of the editor is untouched (and still altered).
    assert_eq!(rig.app.session.game().mainline().count(), 2);
    assert!(rig.app.session.is_dirty());
    // Extra fields are refused.
    let bad = rig.call("game_save_clipbase", &json!({"replace": 1})).await;
    assert_eq!(code(&bad), "invalid_arguments");
    assert_eq!(rig.clipbase_len(), 2);
}

#[tokio::test]
async fn save_clipbase_in_the_clipbase_saves_a_new_game_like_save_and_then_refuses() {
    // D5041: the app as it opens (Clipbase current, new game).
    let mut rig = Box::pin(Rig::on_clipbase()).await;
    rig.call("game_add_moves", &json!({"moves": ["e4", "e5"]}))
        .await;
    assert!(rig.app.session.is_dirty());
    let first = rig.call("game_save_clipbase", &json!({})).await;
    assert_eq!(code(&first), "", "{first}");
    assert_eq!(first["game_number"], 1);
    assert_eq!(first["clipbase_games"], 1);
    assert_eq!(rig.clipbase_len(), 1);
    // The session counts as saved and points at the new game.
    assert!(!rig.app.session.is_dirty());
    let slot = rig.app.bases.slot(SlotId::CLIPBASE).expect("slot");
    assert_eq!(slot.current_game, Some(1));
    assert_eq!(slot.total(), 1);
    assert_eq!(slot.filter().len(), 1);
    // Without changes a second save is refused (case 2).
    let second = rig.call("game_save_clipbase", &json!({})).await;
    assert_eq!(code(&second), "not_available", "{second}");
    assert!(second.to_string().contains("usual Save"), "{second}");
    assert_eq!(rig.clipbase_len(), 1);
}

#[tokio::test]
async fn save_clipbase_refuses_an_altered_game_loaded_from_the_clipbase() {
    let mut rig = Box::pin(Rig::on_clipbase()).await;
    rig.call("game_add_moves", &json!({"moves": ["e4"]})).await;
    rig.call("game_save_clipbase", &json!({})).await;
    // Load game 1 from the Clipbase list, then alter it.
    drop(update(
        &mut rig.app,
        mychess_app::BasesMessage::LoadGame {
            slot: SlotId::CLIPBASE,
            number: 1,
        }
        .into(),
    ));
    assert_eq!(rig.app.bases.current(), SlotId::CLIPBASE);
    rig.call("game_add_moves", &json!({"moves": ["e5"]})).await;
    assert!(rig.app.session.is_dirty());
    let before = rig.app.session.game().clone();
    let result = rig.call("game_save_clipbase", &json!({})).await;
    assert_eq!(code(&result), "not_available", "{result}");
    assert!(result.to_string().contains("usual Save"), "{result}");
    assert_eq!(rig.clipbase_len(), 1, "never replaces or appends");
    assert!(rig.app.session.is_dirty());
    assert!(rig.app.session.game().same_content(&before));
}

#[tokio::test]
async fn embedded_commands_are_removed_from_added_comments_with_a_warning() {
    let mut rig = Box::pin(Rig::new()).await;
    let result = rig
        .call(
            "game_add_moves",
            &json!({"moves": ["e4"], "comment": "[%eval 0.3] Good [%clk 0:01:00] move [%cal Ge2e4]"}),
        )
        .await;
    assert_eq!(code(&result), "", "{result}");
    assert!(result["warnings"].as_array().is_some_and(|w| w.len() == 1));
    let node = rig.app.session.game().mainline().next().expect("e4");
    let text = rig
        .app
        .session
        .game()
        .comment(node)
        .expect("node")
        .expect("comment")
        .to_owned();
    assert!(!text.contains("[%"), "{text}");
    assert!(text.contains("Good") && text.contains("move"), "{text}");
}

#[tokio::test]
async fn embedded_commands_are_removed_from_annotations() {
    let mut rig = Box::pin(Rig::new()).await;
    rig.call("game_add_moves", &json!({"moves": ["e4"]})).await;
    let result = rig
        .call(
            "game_annotate",
            &json!({"path": ["e4"], "comment": "Centre. [%csl Rd4] [%eval 0.2]", "nag": "!"}),
        )
        .await;
    assert_eq!(code(&result), "", "{result}");
    assert!(result["warnings"].as_array().is_some_and(|w| !w.is_empty()));
    let comment = result["comment"].as_str().expect("comment");
    assert!(
        comment.contains("Centre.") && !comment.contains("[%"),
        "{comment}"
    );
    // Only commands, replace=true: the existing comment is not wiped.
    let kept = rig
        .call(
            "game_annotate",
            &json!({"path": ["e4"], "comment": "[%eval 1.0]", "replace": true, "nag": "?!"}),
        )
        .await;
    assert_eq!(code(&kept), "", "{kept}");
    assert!(kept["comment"].as_str().expect("c").contains("Centre."));
    // Only commands and nothing else: nothing to do.
    let none = rig
        .call(
            "game_annotate",
            &json!({"path": ["e4"], "comment": "[%clk 0:00:10]"}),
        )
        .await;
    assert_eq!(code(&none), "invalid_arguments", "{none}");
    // Marks still come through their own parameters.
    let marks = rig
        .call(
            "game_annotate",
            &json!({"path": ["e4"], "arrows": ["Ge2e4"]}),
        )
        .await;
    assert_eq!(marks["marks_added"], 1);
    assert!(marks.get("warnings").is_none());
}

#[tokio::test]
async fn unclosed_commands_cannot_swallow_later_marks() {
    let mut rig = Box::pin(Rig::new()).await;
    rig.call("game_add_moves", &json!({"moves": ["e4"]})).await;
    let result = rig
        .call(
            "game_annotate",
            &json!({"path": ["e4"], "comment": "Open [%eval 0.3", "arrows": ["Ge2e4"]}),
        )
        .await;
    assert_eq!(code(&result), "", "{result}");
    assert!(result["warnings"].as_array().is_some());
    let node = rig.app.session.game().mainline().next().expect("e4");
    let text = rig.app.session.game().comment(node).expect("n").expect("c");
    assert!(text.contains("[%draw arrow,e2,e4,green]"), "{text}");
    assert!(!text.contains("[%eval"), "{text}");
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
