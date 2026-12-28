//! The assistant of the app reaches the ECO book and the tablebases of the
//! program (spec M10-1 sections 6.6 and 6.7, D4729, D4730, D4803): one round
//! of the loop per tool, with a fake LLM server and the stub tables. No
//! network, no Syzygy file and no engine.
#![allow(clippy::expect_used, clippy::unwrap_used)]

use std::collections::VecDeque;
use std::sync::Arc;

use mychess_app::assistant::{
    AssistantHandle, AssistantMessage as A, AssistantPrefs, AssistantPreset,
};
use mychess_app::tablebase::{LocalHandle, OnlineHandle, OpenedSet, TablebaseEffect};
use mychess_app::tablebase::{TablebaseMessage as T, TablebaseMessage};
use mychess_app::{AppState, Effect, Message, SharedEco, perform, update};
use mychess_core::{EcoBook, Game, Position};
use mychess_llm::ClientOptions;
use mychess_llm::testing::{FakeLlm, Reply};
use mychess_online::MemoryStore;
use mychess_tablebase::testing::{StubProbe, report};
use mychess_tablebase::{Category, Evaluation, OpenReport, PositionProbe, Source};
use serde_json::{Value, json};

const CHAT: &str = "/v1/chat/completions";

/// Two entries that transpose into each other.
const ECO: &str = "B20 \"Sicilian Defence\" 1.e4 c5 *\n\
    B22 \"Sicilian Defence: Alapin Variation\" 1.e4 c5 2.c3 *\n";

/// Two kings and the white queen, white to move.
const KQK: &str = "8/8/8/8/4k3/8/8/Q3K3 w - - 0 1";

fn position(fen: &str) -> Position {
    Position::from_fen(fen).expect("fen")
}

/// The answer of both stubs for [`KQK`], labelled with `source`.
fn answer(source: Source) -> mychess_tablebase::PositionReport {
    let pos = position(KQK);
    report(
        &pos,
        source,
        Evaluation {
            category: Category::Win,
            dtz: Some(12),
            dtz_rounded: false,
            dtm: None,
        },
        &[("a1a4", Category::Win, Some(8))],
    )
}

struct Rig {
    app: AppState,
    fake: FakeLlm,
    local: Arc<StubProbe>,
    online: Arc<StubProbe>,
    #[allow(dead_code, reason = "keeps the temporary folder alive")]
    dir: tempfile::TempDir,
}

impl Rig {
    /// An app with the fake server configured, the ECO book loaded and both
    /// stub sources ready (the panel still has to open the local one).
    async fn new() -> Rig {
        let fake = FakeLlm::start().await.expect("fake server");
        let dir = tempfile::tempdir().expect("tempdir");
        let handle = AssistantHandle::with_stores(
            Arc::new(MemoryStore::new()),
            None,
            ClientOptions::default(),
        );
        let mut app = AppState::with_preferences_path(Some(dir.path().join("preferences.toml")));
        app.set_assistant_handle(handle);
        let online = Arc::new(StubProbe::new(7));
        online.answer(&position(KQK), Ok(answer(Source::Online)));
        app.set_tablebase_online(OnlineHandle::from_probe(Arc::clone(&online) as Arc<_>));
        app.eco_book = Some(SharedEco::new(EcoBook::parse(ECO).expect("eco")));
        app.session.replace_game(Game::from_position(position(KQK)));
        let mut prefs = AssistantPrefs::for_preset(AssistantPreset::Custom);
        prefs.base_url = fake.base_url_v1();
        "test-model".clone_into(&mut prefs.model);
        drop(update(&mut app, A::SetPrefs(Box::new(prefs)).into()));
        let local = Arc::new(StubProbe::new(5));
        local.answer(&position(KQK), Ok(answer(Source::Local)));
        Rig {
            app,
            fake,
            local,
            online,
            dir,
        }
    }

    /// Opens the tablebase panel over one folder, answering the open with the
    /// local stub: the panel then holds the tables the tools share.
    async fn open_local_tables(&mut self) {
        self.app.prefs.tablebase.directories = vec!["tables".to_owned()];
        self.run(T::SetLocal(true)).await;
        self.run(T::Toggle).await;
        assert!(
            self.app.tablebase_view().summary.is_some(),
            "the panel did not take the tables"
        );
    }

    /// `update`, then every effect that does not belong to the front-end is
    /// performed and its answer fed back. An `Open` of the tablebase is
    /// answered with the stub instead of reading the folders.
    async fn run(&mut self, message: impl Into<Message>) {
        let mut queue: VecDeque<Effect> = update(&mut self.app, message.into()).into();
        while let Some(effect) = queue.pop_front() {
            if effect.runs_on_host() {
                continue;
            }
            let answer = match effect {
                Effect::Tablebase(TablebaseEffect::Open { request, .. }) => {
                    Message::Tablebase(TablebaseMessage::Opened {
                        request,
                        result: Box::new(Ok(OpenedSet {
                            handle: LocalHandle::new(Arc::clone(&self.local) as Arc<_>),
                            report: OpenReport {
                                max_pieces: PositionProbe::max_pieces(self.local.as_ref()),
                                wdl_files: 1,
                                ..OpenReport::default()
                            },
                        })),
                    })
                }
                Effect::Tablebase(TablebaseEffect::Delay { .. }) => continue,
                other => perform(other).await,
            };
            queue.extend(update(&mut self.app, answer));
        }
    }

    /// The JSON of the last tool result sent back to the model.
    fn tool_result(&self, request: usize) -> Value {
        let requests = self.fake.requests_for("POST", CHAT);
        let body = requests[request].json();
        let tool = body["messages"]
            .as_array()
            .expect("messages")
            .iter()
            .rfind(|m| m["role"] == "tool")
            .expect("a tool result")
            .clone();
        serde_json::from_str(tool["content"].as_str().expect("text")).expect("json")
    }

    /// Queues one tool call and the answer that follows it.
    fn expect_call(&mut self, name: &str, arguments: &Value) {
        let call = json!({"id": "c1", "type": "function",
            "function": {"name": name, "arguments": arguments.to_string()}});
        self.fake.enqueue(
            "POST",
            CHAT,
            Reply::openai_message(
                &json!({"role": "assistant", "content": null, "tool_calls": [call]}),
                "tool_calls",
                (20, 7),
            ),
        );
        self.fake
            .enqueue("POST", CHAT, Reply::openai_text("Here it is."));
    }
}

#[tokio::test]
async fn the_assistant_names_the_opening_with_the_book_of_the_app() {
    let mut rig = Box::pin(Rig::new()).await;
    rig.expect_call("opening_identify", &json!({"moves": ["e4", "c5", "c3"]}));
    rig.run(A::Send("which opening is this?".to_owned())).await;

    let result = rig.tool_result(1);
    assert_eq!(result["opening"]["code"], "B22");
    assert_eq!(
        result["opening"]["name"],
        "Sicilian Defence: Alapin Variation"
    );
}

#[tokio::test]
async fn without_a_book_the_assistant_is_told_to_configure_one() {
    let mut rig = Box::pin(Rig::new()).await;
    rig.app.eco_book = None;
    rig.expect_call("opening_identify", &json!({"moves": ["e4"]}));
    rig.run(A::Send("which opening is this?".to_owned())).await;

    let result = rig.tool_result(1);
    assert_eq!(result["code"], "not_configured");
    assert!(
        result["hint"].as_str().expect("hint").contains("ECO"),
        "{result}"
    );
}

#[tokio::test]
async fn the_assistant_reads_the_tables_the_panel_opened() {
    let mut rig = Box::pin(Rig::new()).await;
    rig.open_local_tables().await;
    let before = rig.local.calls();
    rig.expect_call("endgame_probe", &json!({"fen": KQK}));
    rig.run(A::Send("is this won?".to_owned())).await;

    let result = rig.tool_result(1);
    assert_eq!(result["source"], "local");
    assert_eq!(result["result"]["category"], "win");
    assert_eq!(result["moves"][0]["san"], "Qa4+");
    assert_eq!(
        rig.local.calls(),
        before + 1,
        "the tool asked the same tables as the panel"
    );
}

#[tokio::test]
async fn with_no_tables_open_the_assistant_is_told_to_configure_them() {
    let mut rig = Box::pin(Rig::new()).await;
    rig.expect_call("endgame_probe", &json!({"fen": KQK}));
    rig.run(A::Send("is this won?".to_owned())).await;

    let result = rig.tool_result(1);
    assert_eq!(result["code"], "not_configured");
    assert_eq!(rig.local.calls(), 0);
}

#[tokio::test]
async fn folders_that_held_no_table_are_reported_as_not_configured() {
    let mut rig = Box::pin(Rig::new()).await;
    // The folder opened, but it holds nothing: the tools must say that no
    // tables are configured, not that the tables cover 0 pieces.
    rig.local = Arc::new(StubProbe::new(0));
    rig.app.prefs.tablebase.directories = vec!["tables".to_owned()];
    rig.run(T::SetLocal(true)).await;
    rig.run(T::Toggle).await;
    rig.expect_call("endgame_probe", &json!({"fen": KQK}));
    rig.run(A::Send("is this won?".to_owned())).await;

    let result = rig.tool_result(1);
    assert_eq!(result["code"], "not_configured", "{result}");
    assert_eq!(rig.local.calls(), 0, "the empty tables were not asked");
}

#[tokio::test]
async fn the_online_tablebase_answers_only_when_the_user_turned_it_on() {
    let mut rig = Box::pin(Rig::new()).await;
    rig.expect_call("endgame_probe", &json!({"fen": KQK, "online": true}));
    rig.run(A::Send("ask the online tablebase".to_owned()))
        .await;
    let refused = rig.tool_result(1);
    assert_eq!(refused["code"], "not_available");
    assert_eq!(rig.online.calls(), 0, "nothing left the program");

    rig.app.prefs.tablebase.online = true;
    rig.expect_call("endgame_probe", &json!({"fen": KQK, "online": true}));
    rig.run(A::Send("now ask it".to_owned())).await;
    let result = rig.tool_result(3);
    assert_eq!(result["source"], "online");
    assert_eq!(result["result"]["dtz"], 12);
    assert_eq!(rig.online.calls(), 1);
}
