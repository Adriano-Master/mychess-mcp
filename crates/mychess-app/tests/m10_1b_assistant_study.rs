//! The assistant of the app writes studies in `MyChess/Studies` (spec M10-1
//! section 5, D4705; spec M10-3 section 11.3, D5047): one round of the loop
//! per tool, with a fake LLM server and a MyChess folder in a temporary
//! directory. No network and no engine.
//!
//! Until D5047 the panel had no studies folder, so every study tool answered
//! `not_configured` and the model told the user to configure a folder that
//! does not exist in the options.
#![allow(clippy::expect_used, clippy::unwrap_used)]

use std::collections::VecDeque;
use std::path::PathBuf;
use std::sync::Arc;

use mychess_app::assistant::{
    AssistantHandle, AssistantMessage as A, AssistantPrefs, AssistantPreset,
};

use mychess_app::start::{LayoutMode, StartInfo, StartMessage};
use mychess_app::study::STUDIES_DIR;
use mychess_app::{AppState, Effect, Message, load_preferences, perform, update};
use mychess_llm::ClientOptions;
use mychess_llm::testing::{FakeLlm, Reply};
use mychess_online::MemoryStore;
use serde_json::{Value, json};

const CHAT: &str = "/v1/chat/completions";

struct Rig {
    app: AppState,
    fake: FakeLlm,
    root: PathBuf,
    #[allow(dead_code, reason = "keeps the temporary folder alive")]
    dir: tempfile::TempDir,
}

impl Rig {
    /// An app with the fake server configured. With `folder`, the launch
    /// handed over a MyChess folder, as the front-end does at start-up.
    async fn new(folder: bool) -> Rig {
        let fake = FakeLlm::start().await.expect("fake server");
        let dir = tempfile::tempdir().expect("tempdir");
        let root = dir.path().join("MyChess");
        let mut app = AppState::default();
        let info = StartInfo {
            root: folder.then(|| root.clone()),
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
        app.set_assistant_handle(AssistantHandle::with_stores(
            Arc::new(MemoryStore::new()),
            None,
            ClientOptions::default(),
        ));
        let mut prefs = AssistantPrefs::for_preset(AssistantPreset::Custom);
        prefs.base_url = fake.base_url_v1();
        "test-model".clone_into(&mut prefs.model);
        drop(update(&mut app, A::SetPrefs(Box::new(prefs)).into()));
        Rig {
            app,
            fake,
            root,
            dir,
        }
    }

    /// `update`, then every effect that does not belong to the front-end is
    /// performed and its answer fed back.
    async fn run(&mut self, message: impl Into<Message>) {
        let mut queue: VecDeque<Effect> = update(&mut self.app, message.into()).into();
        while let Some(effect) = queue.pop_front() {
            if effect.runs_on_host() {
                continue;
            }
            let answer = perform(effect).await;
            queue.extend(update(&mut self.app, answer));
        }
    }

    /// The JSON of the first tool result sent back in request `request`.
    fn tool_result(&self, request: usize) -> Value {
        let requests = self.fake.requests_for("POST", CHAT);
        let body = requests[request].json();
        let tool = body["messages"]
            .as_array()
            .expect("messages")
            .iter()
            .find(|m| m["role"] == "tool")
            .expect("a tool result")
            .clone();
        serde_json::from_str(tool["content"].as_str().expect("text")).expect("json")
    }

    /// The folder the studies should land in.
    fn studies(&self) -> PathBuf {
        self.root.join(STUDIES_DIR)
    }
}

fn tool_reply(name: &str, arguments: &Value) -> Reply {
    let call = json!({"id": "c1", "type": "function",
        "function": {"name": name, "arguments": arguments.to_string()}});
    Reply::openai_message(
        &json!({"role": "assistant", "content": null, "tool_calls": [call]}),
        "tool_calls",
        (20, 7),
    )
}

#[tokio::test]
async fn the_panel_creates_a_study_in_the_mychess_folder() {
    let mut rig = Box::pin(Rig::new(true)).await;
    rig.fake.enqueue(
        "POST",
        CHAT,
        tool_reply("study_create", &json!({"name": "Najdorf 6.Bg5"})),
    );
    rig.fake
        .enqueue("POST", CHAT, Reply::openai_text("The study is ready."));
    rig.run(A::Send("make a study of this game".to_owned()))
        .await;

    let result = rig.tool_result(1);
    assert_eq!(
        result.get("code"),
        None,
        "the study tools must not fail here: {result}"
    );
    let id = result["study_id"].as_str().expect("study_id");
    assert_eq!(id, "najdorf-6-bg5", "{result}");
    let pgn = rig.studies().join(format!("{id}.pgn"));
    assert!(pgn.is_file(), "{} was not written", pgn.display());
}

#[tokio::test]
async fn a_study_of_the_panel_says_the_assistant_wrote_it() {
    let mut rig = Box::pin(Rig::new(true)).await;
    rig.fake.enqueue(
        "POST",
        CHAT,
        tool_reply("study_create", &json!({"name": "Lucena"})),
    );
    rig.fake.enqueue(
        "POST",
        CHAT,
        tool_reply(
            "chapter_create",
            &json!({"study_id": "lucena", "name": "The bridge"}),
        ),
    );
    rig.fake.enqueue("POST", CHAT, Reply::openai_text("Done."));
    rig.run(A::Send("study of the Lucena".to_owned())).await;

    let pgn = std::fs::read_to_string(rig.studies().join("lucena.pgn")).expect("the study");
    // The panel is not the MCP server, and the chapter says so (D5047).
    assert!(pgn.contains("[Annotator \"MyChess Assistant\"]"), "{pgn}");
}

#[tokio::test]
async fn without_a_mychess_folder_the_study_tools_stay_unconfigured() {
    let mut rig = Box::pin(Rig::new(false)).await;
    rig.fake.enqueue(
        "POST",
        CHAT,
        tool_reply("study_create", &json!({"name": "Najdorf"})),
    );
    rig.fake
        .enqueue("POST", CHAT, Reply::openai_text("There is no folder."));
    rig.run(A::Send("make a study".to_owned())).await;

    let result = rig.tool_result(1);
    assert_eq!(result["code"], "not_configured", "{result}");
}
