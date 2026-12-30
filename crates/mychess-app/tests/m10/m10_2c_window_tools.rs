#![allow(clippy::unwrap_used, clippy::expect_used)]
//! The `window` tools of the live mode, slice c (spec M10-2 section 6.2,
//! D5170-D5179): the five tools, the online lock of the whole group, and the
//! promise that `update` answers through an effect instead of waiting.
//!
//! The ceilings of section 6.3, the orphan answer and the `cancelled` of
//! turning the mode off are tested on the hub itself
//! (`mychess_app::live::hub`), where the clock can be paused.

use std::path::PathBuf;

use mychess_app::live::{LiveHub, LiveMessage, LiveRequests};
use mychess_app::llm_tools::{ErrorCode, ToolOutput, WindowAnswer};
use mychess_app::online::{MarkerInfo, OnlineMessage};

use mychess_app::start::{LayoutMode, StartInfo, StartMessage};
use mychess_app::study::StudyStore;
use mychess_app::{
    AppState, BasesMessage, Effect, LayoutNode, Message, PaneKind, load_preferences, perform,
    update,
};
use serde_json::{Value, json};

/// Two games, so `game_open` has somewhere to go.
const GAMES: &str = "[Event \"First\"]\n[Site \"Paris FRA\"]\n[White \"Alice\"]\n\
    [Black \"Bob\"]\n[Result \"1-0\"]\n\n1. e4 e5 2. Nf3 1-0\n\n\
    [Event \"Second\"]\n[White \"Carol\"]\n[Black \"Dave\"]\n[Result \"0-1\"]\n\n\
    1. d4 d5 0-1\n";

/// A study with one chapter.
const STUDY: &str = "[Event \"Study\"]\n[Site \"?\"]\n[Date \"2026.01.01\"]\n\
    [Round \"-\"]\n[White \"?\"]\n[Black \"?\"]\n[Result \"*\"]\n\
    [StudyName \"Endings\"]\n[ChapterName \"Rook endgame\"]\n\n1. e4 c5 *\n";

struct Rig {
    app: AppState,
    hub: LiveHub,
    requests: LiveRequests,
    host: Vec<Effect>,
    root: PathBuf,
    #[allow(dead_code, reason = "keeps the temporary folder alive")]
    dir: tempfile::TempDir,
}

impl Rig {
    /// An app that the launch handed a MyChess folder, with the live hub of
    /// a session in place.
    fn new() -> Rig {
        let dir = tempfile::tempdir().expect("tempdir");
        let root = dir.path().join("MyChess");
        let mut app = AppState::default();
        app.open_pgn_in_slots = true;
        let info = StartInfo {
            root: Some(root.clone()),
            mode: LayoutMode::Normal,
            warnings: Vec::new(),
            files: Vec::new(),
            skip_tip: true,
        };
        drop(update(
            &mut app,
            Message::Start(StartMessage::Configure(Box::new(info))),
        ));
        drop(update(
            &mut app,
            Message::PreferencesLoaded(load_preferences("")),
        ));
        let hub = LiveHub::new();
        let requests = hub.requests().expect("the receiver");
        Rig {
            app,
            hub,
            requests,
            host: Vec::new(),
            root,
            dir,
        }
    }

    /// Runs `message` and every effect it causes, feeding the answers back.
    /// Host effects pile up in `host`.
    async fn pump(&mut self, message: Message) {
        let mut queue = vec![message];
        while let Some(message) = queue.pop() {
            for effect in update(&mut self.app, message) {
                if effect.runs_on_host() {
                    self.host.push(effect);
                } else if matches!(effect, Effect::ScheduleAutoplayTick { .. }) {
                } else {
                    queue.push(perform(effect).await);
                }
            }
        }
    }

    /// One window call, from the task that serves the client to the answer.
    async fn call(&mut self, tool: &str, arguments: Value) -> WindowAnswer {
        let hub = self.hub.clone();
        let name = tool.to_owned();
        let waiting = tokio::spawn(async move { hub.call_window(name, arguments).await });
        let message = loop {
            if let Some(message) = self.requests.try_next() {
                break message;
            }
            tokio::task::yield_now().await;
        };
        self.pump(message).await;
        waiting.await.expect("the task of the call")
    }

    async fn ok(&mut self, tool: &str, arguments: Value) -> ToolOutput {
        match self.call(tool, arguments).await {
            Ok(output) => output,
            Err(error) => panic!("{tool} failed: {error:?}"),
        }
    }

    async fn code(&mut self, tool: &str, arguments: Value) -> ErrorCode {
        match self.call(tool, arguments).await {
            Err(error) => error.code(),
            Ok(output) => panic!("{tool} answered instead of failing: {output:?}"),
        }
    }

    /// Opens the two-game PGN in a slot and loads its first game, as the
    /// user would (a file with two games does not load one by itself).
    async fn open_games(&mut self) -> PathBuf {
        let path = self.dir.path().join("games.pgn");
        std::fs::write(&path, GAMES).expect("write pgn");
        self.pump(Message::Bases(BasesMessage::Open(path.clone())))
            .await;
        let slot = self.app.bases.current();
        self.pump(Message::Bases(BasesMessage::LoadGame { slot, number: 1 }))
            .await;
        path
    }

    /// Writes a study into the folder of the run.
    fn put_study(&self, id: &str, pgn: &str) {
        let store = StudyStore::new(self.root.join("Studies"));
        std::fs::create_dir_all(store.dir()).expect("create folder");
        std::fs::write(store.path_of(id), pgn).expect("write study");
    }

    fn panes(&self) -> Vec<String> {
        self.app
            .prefs
            .layout
            .clone()
            .unwrap_or_else(LayoutNode::default_layout)
            .panes()
            .into_iter()
            .map(|pane| pane.name().to_owned())
            .collect()
    }
}

// ---- window_state --------------------------------------------------------

#[tokio::test]
async fn window_state_reports_the_game_the_board_the_bases_and_the_panes() {
    let mut rig = Rig::new();
    rig.open_games().await;
    let out = rig.ok("window_state", json!({})).await;
    let state = &out.structured;
    assert_eq!(state["headers"]["white"], "Alice");
    assert_eq!(state["headers"]["black"], "Bob");
    assert_eq!(state["headers"]["result"], "1-0");
    assert_eq!(state["board"]["mainline_plies"], 3);
    assert_eq!(state["board"]["unsaved_changes"], false);
    assert_eq!(state["online_game"], false);
    assert!(state["board"]["start_fen"].is_null(), "{state}");
    let bases = state["bases"].as_array().expect("bases");
    let games = bases
        .iter()
        .find(|base| base["name"] == "games.pgn")
        .expect("the open pgn");
    assert_eq!(games["games"], 2);
    assert_eq!(games["current_game"], 1, "opening a slot loads its game 1");
    assert_eq!(games["active"], true);
    let panes: Vec<String> = state["panes"]
        .as_array()
        .expect("panes")
        .iter()
        .map(|pane| pane.as_str().expect("name").to_owned())
        .collect();
    assert_eq!(panes, rig.panes(), "the panes come from the saved layout");
    assert!(panes.contains(&"board".to_owned()), "{panes:?}");
    assert_ne!(out.summary, "");
    assert!(out.summary.contains("Alice"), "{}", out.summary);
}

#[tokio::test]
async fn window_state_takes_no_arguments() {
    let mut rig = Rig::new();
    assert_eq!(
        rig.code("window_state", json!({"detail": "full"})).await,
        ErrorCode::InvalidArguments
    );
}

// ---- board_show ----------------------------------------------------------

#[tokio::test]
async fn board_show_moves_the_cursor_without_touching_the_moves() {
    let mut rig = Rig::new();
    rig.open_games().await;
    let before = rig.app.session.game().mainline().count();
    let out = rig.ok("board_show", json!({"moves": ["e4", "e5"]})).await;
    assert_eq!(out.structured["path"], json!(["e4", "e5"]));
    assert_eq!(out.structured["side_to_move"], "white");
    assert_eq!(
        rig.app.session.game().mainline().count(),
        before,
        "the game kept every move"
    );
    let state = rig.ok("window_state", json!({})).await;
    assert_eq!(state.structured["board"]["path"], json!(["e4", "e5"]));
    // An empty list goes back to the start position.
    let start = rig.ok("board_show", json!({"moves": []})).await;
    assert_eq!(start.structured["path"], json!([]));
    assert!(
        start.structured["fen"]
            .as_str()
            .expect("fen")
            .starts_with("rnbqkbnr/pppppppp"),
        "{}",
        start.structured["fen"]
    );
}

#[tokio::test]
async fn board_show_refuses_a_move_the_game_does_not_have() {
    let mut rig = Rig::new();
    rig.open_games().await;
    assert_eq!(
        rig.code("board_show", json!({"moves": ["d4"]})).await,
        ErrorCode::PathNotFound
    );
}

#[tokio::test]
async fn board_show_with_a_node_needs_that_chapter_open() {
    let mut rig = Rig::new();
    rig.put_study("endings", STUDY);
    let node = json!({"node": {"study_id": "endings", "chapter": 1, "path": ["e4"]}});
    assert_eq!(
        rig.code("board_show", node.clone()).await,
        ErrorCode::WindowUnavailable,
        "no study is open yet"
    );
    rig.ok("study_open", json!({"study_id": "endings"})).await;
    let out = rig.ok("board_show", node).await;
    assert_eq!(out.structured["path"], json!(["e4"]));
    let other = json!({"node": {"study_id": "endings", "chapter": 7, "path": []}});
    assert_eq!(
        rig.code("board_show", other).await,
        ErrorCode::WindowUnavailable,
        "another chapter is not the open one"
    );
}

#[tokio::test]
async fn board_show_takes_one_source_only() {
    let mut rig = Rig::new();
    let both = json!({
        "moves": ["e4"],
        "node": {"study_id": "endings", "chapter": 1, "path": []}
    });
    assert_eq!(
        rig.code("board_show", both).await,
        ErrorCode::InvalidArguments
    );
}

// ---- pane_show -----------------------------------------------------------

#[tokio::test]
async fn pane_show_asks_the_front_end_for_a_pane_that_is_not_visible() {
    let mut rig = Rig::new();
    let out = rig.ok("pane_show", json!({"pane": "analysis"})).await;
    assert_eq!(out.structured["pane"], "analysis");
    assert_eq!(out.structured["was_visible"], false);
    assert!(
        rig.host.iter().any(|effect| matches!(
            effect,
            Effect::ShowPane(pane) if *pane == PaneKind::Analysis
        )),
        "the front-end was asked to show it: {:?}",
        rig.host
    );
    // A pane the layout already shows needs nothing from the front-end.
    rig.host.clear();
    let visible = rig.panes().first().expect("a visible pane").clone();
    let again = rig.ok("pane_show", json!({"pane": visible})).await;
    assert_eq!(again.structured["was_visible"], true);
    assert!(rig.host.is_empty(), "{:?}", rig.host);
}

#[tokio::test]
async fn pane_show_refuses_a_name_that_is_not_a_pane() {
    let mut rig = Rig::new();
    let answer = rig.call("pane_show", json!({"pane": "nope"})).await;
    let error = answer.expect_err("not a pane");
    assert_eq!(error.code(), ErrorCode::WindowUnavailable);
    assert!(
        error.hint().expect("hint").contains("analysis"),
        "the hint lists the panes: {error:?}"
    );
}

// ---- study_open ----------------------------------------------------------

#[tokio::test]
async fn study_open_puts_the_chapter_in_the_window() {
    let mut rig = Rig::new();
    rig.put_study("endings", STUDY);
    let out = rig
        .ok("study_open", json!({"study_id": "endings", "chapter": 1}))
        .await;
    assert_eq!(out.structured["study_id"], "endings");
    assert_eq!(out.structured["chapter"], 1);
    assert_eq!(out.structured["chapter_name"], "Rook endgame");
    assert_eq!(out.structured["mainline_plies"], 2);
    let state = rig.ok("window_state", json!({})).await;
    assert_eq!(state.structured["study"]["study_id"], "endings");
    assert_eq!(state.structured["study"]["chapter"], 1);
    assert_eq!(state.structured["board"]["mainline_plies"], 2);
}

#[tokio::test]
async fn study_open_reports_an_unknown_study_and_an_unknown_chapter() {
    let mut rig = Rig::new();
    rig.put_study("endings", STUDY);
    assert_eq!(
        rig.code("study_open", json!({"study_id": "nothing"})).await,
        ErrorCode::UnknownStudy
    );
    assert_eq!(
        rig.code("study_open", json!({"study_id": "endings", "chapter": 9}))
            .await,
        ErrorCode::UnknownChapter
    );
}

#[tokio::test]
async fn study_open_refuses_to_throw_away_unsaved_changes() {
    let mut rig = Rig::new();
    rig.put_study("endings", STUDY);
    rig.open_games().await;
    play_a_move(&mut rig).await;
    assert!(rig.app.session.is_dirty());
    let answer = rig.call("study_open", json!({"study_id": "endings"})).await;
    let error = answer.expect_err("the game has changes");
    assert_eq!(error.code(), ErrorCode::WindowUnavailable);
    assert!(
        error.body().message.contains("not saved"),
        "{}",
        error.body().message
    );
}

// ---- game_open -----------------------------------------------------------

#[tokio::test]
async fn game_open_loads_a_game_of_an_open_database() {
    let mut rig = Rig::new();
    rig.open_games().await;
    let out = rig.ok("game_open", json!({"base": 1, "number": 2})).await;
    assert_eq!(out.structured["base"], 1);
    assert_eq!(out.structured["number"], 2);
    assert_eq!(out.structured["headers"]["white"], "Carol");
    assert_eq!(out.structured["mainline_plies"], 2);
    assert_eq!(rig.app.live.parked(), 0, "nothing is left waiting");
    let state = rig.ok("window_state", json!({})).await;
    assert_eq!(state.structured["headers"]["white"], "Carol");
}

#[tokio::test]
async fn game_open_refuses_a_slot_that_is_not_open_and_a_game_that_is_not_there() {
    let mut rig = Rig::new();
    rig.open_games().await;
    assert_eq!(
        rig.code("game_open", json!({"base": 4, "number": 1})).await,
        ErrorCode::WindowUnavailable,
        "slot 4 holds no database"
    );
    assert_eq!(
        rig.code("game_open", json!({"base": 1, "number": 9})).await,
        ErrorCode::WindowUnavailable,
        "the database has two games"
    );
    assert_eq!(
        rig.code("game_open", json!({"base": 99, "number": 1}))
            .await,
        ErrorCode::WindowUnavailable,
        "there is no slot 99"
    );
}

// ---- the rules of the group ---------------------------------------------

#[tokio::test]
async fn update_answers_through_an_effect_and_never_waits() {
    let mut rig = Rig::new();
    let hub = rig.hub.clone();
    let waiting =
        tokio::spawn(async move { hub.call_window("window_state".to_owned(), json!({})).await });
    let message = loop {
        if let Some(message) = rig.requests.try_next() {
            break message;
        }
        tokio::task::yield_now().await;
    };
    assert!(matches!(message, Message::Live(LiveMessage::Call { .. })));
    // `update` returns at once, with the answer inside an effect: until the
    // effect runs the call is still parked.
    let effects = update(&mut rig.app, message);
    assert_eq!(rig.hub.pending(), 1, "update did not answer by itself");
    let answer = effects
        .iter()
        .find(|effect| matches!(effect, Effect::Live(_)))
        .expect("the answer travels in an effect")
        .clone();
    drop(perform(answer).await);
    assert_eq!(rig.hub.pending(), 0);
    assert!(waiting.await.expect("the task").is_ok());
}

#[tokio::test]
async fn an_online_game_locks_every_tool_of_the_group() {
    let mut rig = Rig::new();
    rig.put_study("endings", STUDY);
    rig.open_games().await;
    rig.pump(Message::Online(OnlineMessage::MarkerRead(Some(
        MarkerInfo {
            game_id: "abcd1234".to_owned(),
            date: "2026-12-29T10:00:00Z".to_owned(),
        },
    ))))
    .await;
    assert!(rig.app.assist_locked(), "the marker locks the assistance");
    for (tool, arguments) in [
        ("window_state", json!({})),
        ("board_show", json!({"moves": []})),
        ("study_open", json!({"study_id": "endings"})),
        ("game_open", json!({"base": 1, "number": 2})),
        ("pane_show", json!({"pane": "analysis"})),
    ] {
        assert_eq!(
            rig.code(tool, arguments).await,
            ErrorCode::OnlineLock,
            "{tool}"
        );
    }
}

#[tokio::test]
async fn a_name_that_is_not_a_window_tool_is_refused_with_the_list() {
    let mut rig = Rig::new();
    let answer = rig.call("window_everything", json!({})).await;
    let error = answer.expect_err("not a window tool");
    assert_eq!(error.code(), ErrorCode::InvalidArguments);
    assert!(
        error.hint().expect("hint").contains("window_state"),
        "{error:?}"
    );
}

/// Plays one move at the end of the main line of `GAMES`, so the game of the
/// window counts as altered (after 1.e4 e5 2.Nf3 it is Black's turn).
async fn play_a_move(rig: &mut Rig) {
    use mychess_app::{GameMessage, Nav, PlayOptions};
    rig.pump(Message::Game(GameMessage::Navigate(Nav::GameEnd)))
        .await;
    let mv = rig
        .app
        .session
        .position()
        .parse_uci("b8c6")
        .expect("a legal move");
    rig.pump(Message::Game(GameMessage::PlayMove {
        mv,
        options: PlayOptions::default(),
    }))
    .await;
}
