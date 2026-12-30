#![allow(clippy::unwrap_used, clippy::expect_used)]
//! The live session, slice e (spec M10-2 sections 5 and 8, D5114, D5113):
//! a study chapter the window holds is read again when a tool of the session
//! writes it, and two hosts writing the same study settle it by revision.
//!
//! The rig is the one of slice d plus a `ToolContext` over the same studies
//! folder, which is what a window call and a study tool share in the live
//! mode.

use std::sync::Arc;

use mychess_app::live::{LiveHub, LiveMessage, LiveNotice, LiveRequests};
use mychess_app::llm_tools::chapter::{ChapterAddMovesParams, add_moves_async};
use mychess_app::llm_tools::{
    EngineLimits, EnginePool, ErrorCode, ToolContext, WindowBridge, call_async,
};
use mychess_app::start::{LayoutMode, StartInfo, StartMessage};
use mychess_app::study::{StudyMeta, StudyStore};
use mychess_app::{AppNotice, AppState, Effect, Message, load_preferences, perform, update};
use serde_json::{Value, json};

/// The study the window opens.
const STUDY: &str = "lines";

struct Rig {
    app: AppState,
    hub: Arc<LiveHub>,
    requests: LiveRequests,
    ctx: ToolContext,
    store: StudyStore,
    #[allow(dead_code, reason = "keeps the temporary folder alive")]
    dir: tempfile::TempDir,
}

impl Rig {
    /// An app whose window serves `hub`, with a study of one chapter that
    /// holds `1. e4 c5 2. Nf3 d6`.
    fn new() -> Rig {
        let dir = tempfile::tempdir().expect("tempdir");
        let root = dir.path().join("MyChess");
        let store = StudyStore::new(root.join("Studies"));
        drop(
            store
                .create(STUDY, StudyMeta::new("Lines"))
                .expect("create study"),
        );
        let mut app = AppState::default();
        let info = StartInfo {
            root: Some(root),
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
        let hub = Arc::new(LiveHub::new());
        let requests = hub.requests().expect("the receiver");
        let ctx = ToolContext::new(
            Vec::new(),
            None,
            EngineLimits::new(1, 1, 16),
            EnginePool::new(),
        )
        .with_studies(Some(store.clone()))
        .with_annotator("MyChess MCP (test)")
        .with_window(Arc::clone(&hub) as Arc<dyn WindowBridge>);
        Rig {
            app,
            hub,
            requests,
            ctx,
            store,
            dir,
        }
    }

    async fn pump(&mut self, message: Message) {
        let mut queue = vec![message];
        while let Some(message) = queue.pop() {
            for effect in update(&mut self.app, message) {
                if effect.runs_on_host() || matches!(effect, Effect::ScheduleAutoplayTick { .. }) {
                } else {
                    queue.push(perform(effect).await);
                }
            }
        }
    }

    /// Drains every message the hub has for the controller (a window call,
    /// or the notice that a study was written).
    async fn drain(&mut self) {
        while let Some(message) = self.requests.try_next() {
            self.pump(message).await;
        }
    }

    /// One window call, from the task that serves the client to the answer.
    async fn call(&mut self, tool: &str, arguments: Value) {
        let hub = Arc::clone(&self.hub);
        let name = tool.to_owned();
        let waiting = tokio::spawn(async move { hub.call_window(name, arguments).await });
        // Everything the hub has is pumped, not only the call: a study the
        // model wrote put its own message in the same queue.
        while !waiting.is_finished() {
            match self.requests.try_next() {
                Some(message) => self.pump(message).await,
                None => tokio::task::yield_now().await,
            }
        }
        let answer = waiting.await.expect("the task of the call");
        assert!(answer.is_ok(), "{tool}: {answer:?}");
    }

    /// Serves the mode and opens chapter 1 of the study in the window.
    async fn open_chapter(&mut self) {
        self.pump(Message::Live(LiveMessage::Enable)).await;
        self.pump(Message::Live(LiveMessage::Started {
            url: "http://127.0.0.1:51234/mcp".to_owned(),
            port: 51234,
        }))
        .await;
        self.chapter_with(&["e4", "c5", "Nf3", "d6"], None).await;
        self.call("study_open", json!({"study_id": STUDY, "chapter": 1}))
            .await;
    }

    /// Writes `moves` into chapter 1 through the study tools, as a client
    /// would. The study is created on the first call.
    async fn chapter_with(&mut self, moves: &[&str], after: Option<&[&str]>) {
        if self.store.load(STUDY).expect("load").chapters.is_empty() {
            let created = call_async(
                &self.ctx,
                "chapter_create",
                &json!({"study_id": STUDY, "name": "Najdorf"}),
            )
            .await;
            assert!(created.is_ok(), "{created:?}");
        }
        // Through the dispatcher, which is the path of both hosts: it is
        // what tells the window that a study was written (D5114).
        let added = call_async(
            &self.ctx,
            "chapter_add_moves",
            &json!({
                "study_id": STUDY,
                "chapter": 1,
                "after": after.unwrap_or(&[]),
                "moves": moves,
            }),
        )
        .await;
        assert!(added.is_ok(), "{added:?}");
    }

    fn notice(&self) -> Option<LiveNotice> {
        match self.app.notice.clone() {
            Some(AppNotice::Live(notice)) => Some(notice),
            _ => None,
        }
    }

    /// The moves of the main line the window holds.
    fn window_line(&self) -> Vec<String> {
        let game = self.app.session.game();
        let nodes: Vec<_> = game.mainline().collect();
        nodes
            .iter()
            .map(|&node| {
                let parent = game.parent(node).expect("parent").expect("not the root");
                let position = game.position_at(parent).expect("position");
                let mv = game.mv(node).expect("move");
                position.san(mv).unwrap_or_else(|_| position.uci(mv))
            })
            .collect()
    }

    /// The moves of the path the board of the window is on.
    async fn window_path(&mut self) -> Vec<String> {
        self.call("window_state", json!({})).await;
        let game = self.app.session.game();
        let nodes = game.path_to(self.app.session.cursor()).expect("path");
        nodes
            .iter()
            .map(|&node| {
                let parent = game.parent(node).expect("parent").expect("not the root");
                let position = game.position_at(parent).expect("position");
                let mv = game.mv(node).expect("move");
                position.san(mv).unwrap_or_else(|_| position.uci(mv))
            })
            .collect()
    }
}

// ---- the reload (D5114) --------------------------------------------------

#[tokio::test]
async fn a_chapter_the_window_holds_is_read_again_when_a_tool_writes_it() {
    let mut rig = Rig::new();
    rig.open_chapter().await;
    assert_eq!(rig.window_line(), ["e4", "c5", "Nf3", "d6"]);
    // The model adds a move to the line the window is showing.
    rig.chapter_with(&["d4"], Some(&["e4", "c5", "Nf3", "d6"]))
        .await;
    rig.drain().await;
    assert_eq!(
        rig.window_line(),
        ["e4", "c5", "Nf3", "d6", "d4"],
        "the window read the file again"
    );
    assert_eq!(rig.notice(), Some(LiveNotice::StudyReloaded));
}

#[tokio::test]
async fn the_position_of_the_user_is_kept_when_its_moves_still_exist() {
    let mut rig = Rig::new();
    rig.open_chapter().await;
    rig.call("board_show", json!({"moves": ["e4", "c5"]})).await;
    assert_eq!(rig.window_path().await, ["e4", "c5"]);
    rig.chapter_with(&["d4"], Some(&["e4", "c5", "Nf3", "d6"]))
        .await;
    rig.drain().await;
    assert_eq!(
        rig.window_line(),
        ["e4", "c5", "Nf3", "d6", "d4"],
        "the reload really happened"
    );
    assert_eq!(
        rig.window_path().await,
        ["e4", "c5"],
        "the same node after the reload"
    );
}

#[tokio::test]
async fn a_position_the_write_threw_away_falls_back_to_the_nearest_node() {
    let mut rig = Rig::new();
    rig.open_chapter().await;
    rig.call("board_show", json!({"moves": ["e4", "c5", "Nf3", "d6"]}))
        .await;
    assert_eq!(rig.window_path().await, ["e4", "c5", "Nf3", "d6"]);
    // The model drops everything after 1. e4 c5: the node the board is on no
    // longer exists in the file.
    let edited = call_async(
        &rig.ctx,
        "chapter_edit",
        &json!({
            "study_id": STUDY,
            "chapter": 1,
            "op": "truncate_after",
            "path": ["e4", "c5"],
        }),
    )
    .await;
    assert!(edited.is_ok(), "{edited:?}");
    rig.drain().await;
    assert_eq!(rig.window_line(), ["e4", "c5"], "the file lost the rest");
    assert_eq!(
        rig.window_path().await,
        ["e4", "c5"],
        "the deepest node of the old path that is still there"
    );
}

#[tokio::test]
async fn a_write_to_another_study_leaves_the_window_alone() {
    let mut rig = Rig::new();
    rig.open_chapter().await;
    rig.app.notice = None;
    drop(
        rig.store
            .create("other", StudyMeta::new("Other"))
            .expect("create"),
    );
    let created = call_async(
        &rig.ctx,
        "chapter_create",
        &json!({"study_id": "other", "name": "Elsewhere"}),
    )
    .await;
    assert!(created.is_ok(), "{created:?}");
    rig.drain().await;
    assert_eq!(rig.notice(), None, "nothing to say about another study");
    assert_eq!(rig.window_line(), ["e4", "c5", "Nf3", "d6"]);
}

#[tokio::test]
async fn a_window_the_user_has_edited_is_not_replaced_by_a_reload() {
    let mut rig = Rig::new();
    rig.open_chapter().await;
    // The user plays a move of their own: the game now has changes that are
    // not saved, and nothing of the live mode may replace it.
    rig.pump(Message::Game(mychess_app::GameMessage::Navigate(
        mychess_app::Nav::GameEnd,
    )))
    .await;
    // After 1. e4 c5 2. Nf3 d6 it is White to move, and d4 is not in the
    // chapter: the game of the window now has changes of its own.
    let mv = rig
        .app
        .session
        .position()
        .parse_uci("d2d4")
        .expect("a legal move");
    rig.pump(Message::Game(mychess_app::GameMessage::PlayMove {
        mv,
        options: mychess_app::PlayOptions::default(),
    }))
    .await;
    rig.app.notice = None;
    rig.chapter_with(&["d4"], Some(&["e4", "c5", "Nf3", "d6"]))
        .await;
    rig.drain().await;
    assert_eq!(rig.notice(), None, "nothing was reloaded");
    assert!(
        rig.app.session.is_dirty(),
        "the game of the user is still the one with changes"
    );
    assert_eq!(
        rig.window_line(),
        ["e4", "c5", "Nf3", "d6", "d4"],
        "the move of the user, not the one of the file"
    );
}

// ---- two hosts, one study (D5113) ----------------------------------------

#[tokio::test]
async fn the_second_host_to_write_the_same_study_hears_revision_conflict() {
    let rig = Rig::new();
    // A second context over the same folder: the window and a `mychess-mcp`
    // on stdio share the studies of the user.
    let stdio = ToolContext::new(
        Vec::new(),
        None,
        EngineLimits::new(1, 1, 16),
        EnginePool::new(),
    )
    .with_studies(Some(rig.store.clone()))
    .with_annotator("MyChess MCP (stdio)");
    let created = call_async(
        &rig.ctx,
        "chapter_create",
        &json!({"study_id": STUDY, "name": "Najdorf"}),
    )
    .await;
    assert!(created.is_ok(), "{created:?}");
    // Both read the same revision.
    let revision = rig.store.load(STUDY).expect("load").revision;
    let window = ChapterAddMovesParams {
        study_id: STUDY.to_owned(),
        chapter: 1,
        after: Vec::new(),
        moves: vec!["e4".to_owned()],
        mode: None,
        expected_revision: Some(revision.clone()),
    };
    let mut other = window.clone();
    other.moves = vec!["d4".to_owned()];
    let first = add_moves_async(&rig.ctx, &window).await;
    assert!(first.is_ok(), "{first:?}");
    let second = add_moves_async(&stdio, &other).await;
    let error = second.expect_err("the stale revision is refused");
    assert_eq!(error.code(), ErrorCode::RevisionConflict);
    // Nothing was corrupted: the study still reads, with the first write in
    // it and not the second.
    let study = rig.store.load(STUDY).expect("the study still reads");
    assert_eq!(study.chapters.len(), 1);
    assert_ne!(study.revision, revision, "the first write moved it");
}
