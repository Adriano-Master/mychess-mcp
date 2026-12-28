//! The assistant of the app reaches the databases the user has open (spec
//! M10-1 section 6.8, D4707; spec M10-3 section 11.3): one round of the loop
//! per tool, with a fake LLM server and a real SI4 database in a temporary
//! folder. No network and no engine.
#![allow(clippy::expect_used, clippy::unwrap_used)]

use std::collections::VecDeque;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use mychess_app::assistant::{
    AssistantHandle, AssistantMessage as A, AssistantPrefs, AssistantPreset,
};
use mychess_app::{AppState, BasesMessage, Effect, Message, perform, update};
use mychess_llm::ClientOptions;
use mychess_llm::testing::{FakeLlm, Reply};
use mychess_online::MemoryStore;
use serde_json::{Value, json};

const CHAT: &str = "/v1/chat/completions";

const TWO: &str = "[Event \"Candidates\"]\n[White \"Alpha, A\"]\n[Black \"Beta, B\"]\n\
    [Result \"1-0\"]\n\n1. e4 c5 1-0\n\n\
    [Event \"Open\"]\n[White \"Gamma, G\"]\n[Black \"Alpha, A\"]\n[Result \"0-1\"]\n\n1. d4 d5 0-1\n";

fn make_si4(dir: &Path, name: &str, pgn: &str) -> PathBuf {
    use mychess_db::si4::Si4Writer;
    use mychess_db::{CancelToken, ImportOptions, NoProgress, import_pgn};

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

struct Rig {
    app: AppState,
    fake: FakeLlm,
    #[allow(dead_code, reason = "keeps the temporary folder alive")]
    dir: tempfile::TempDir,
}

impl Rig {
    /// An app with the fake server configured and the database `twic` open.
    async fn new() -> Rig {
        let fake = FakeLlm::start().await.expect("fake server");
        let dir = tempfile::tempdir().expect("tempdir");
        let path = make_si4(dir.path(), "twic", TWO);
        let handle = AssistantHandle::with_stores(
            Arc::new(MemoryStore::new()),
            None,
            ClientOptions::default(),
        );
        let mut app = AppState::default();
        app.set_assistant_handle(handle);
        let mut prefs = AssistantPrefs::for_preset(AssistantPreset::Custom);
        prefs.base_url = fake.base_url_v1();
        "test-model".clone_into(&mut prefs.model);
        drop(update(&mut app, A::SetPrefs(Box::new(prefs)).into()));
        let mut rig = Rig { app, fake, dir };
        rig.run(BasesMessage::Open(path)).await;
        assert!(
            rig.app.bases.iter().any(|(id, _)| !id.is_clipbase()),
            "the database did not reach a slot"
        );
        rig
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

    /// The JSON of the **last** tool result of a request: in a second turn
    /// the body also carries the results of the first one.
    fn last_tool_result(&self, request: usize) -> Value {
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

    /// The JSON of the tool result sent back in the next request.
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
async fn db_list_shows_the_bases_the_user_has_open() {
    let mut rig = Box::pin(Rig::new()).await;
    rig.fake
        .enqueue("POST", CHAT, tool_reply("db_list", &json!({})));
    rig.fake
        .enqueue("POST", CHAT, Reply::openai_text("Two databases."));
    rig.run(A::Send("which databases are open?".to_owned()))
        .await;

    let result = rig.tool_result(1);
    let bases = result["bases"].as_array().expect("bases");
    let ids: Vec<&str> = bases
        .iter()
        .map(|base| base["base_id"].as_str().expect("base_id"))
        .collect();
    assert!(ids.contains(&"twic"), "{ids:?}");
    assert!(ids.contains(&"clipbase"), "{ids:?}");
    let twic = bases
        .iter()
        .find(|base| base["base_id"] == "twic")
        .expect("the open base");
    assert_eq!(twic["kind"], "si4");
    assert_eq!(twic["games"], 2);
    // The model sees the name of the file, never the folders it sits in.
    assert_eq!(twic["root"], "twic.si4");
    assert_eq!(twic["name"], "twic");
}

#[tokio::test]
async fn a_search_through_the_assistant_finds_the_games_of_the_open_base() {
    let mut rig = Box::pin(Rig::new()).await;
    rig.fake.enqueue(
        "POST",
        CHAT,
        tool_reply(
            "db_search_header",
            &json!({"base": "twic", "player": "Alpha"}),
        ),
    );
    rig.fake
        .enqueue("POST", CHAT, Reply::openai_text("Alpha played twice."));
    rig.run(A::Send("find the games of Alpha".to_owned())).await;

    let result = rig.tool_result(1);
    assert_eq!(result["matched"], 2);
    assert_eq!(result["total"], 2);
    assert_eq!(result["games"][0]["white"], "Alpha, A");
}

#[tokio::test]
async fn a_base_the_user_has_not_opened_is_unknown_to_the_model() {
    let mut rig = Box::pin(Rig::new()).await;
    rig.fake.enqueue(
        "POST",
        CHAT,
        tool_reply("db_get_game", &json!({"base": "mega", "number": 1})),
    );
    rig.fake
        .enqueue("POST", CHAT, Reply::openai_text("That base is not open."));
    rig.run(A::Send("read game 1 of mega".to_owned())).await;

    let result = rig.tool_result(1);
    assert_eq!(result["code"], "unknown_base");
    // The hint lists what is open, so the model can correct itself.
    assert!(
        result["hint"].as_str().unwrap_or_default().contains("twic"),
        "{result}"
    );
}

/// In the panel the game comes as the PGN `game_current` returned: the
/// assistant has no game number for the board.
#[tokio::test]
async fn the_novelty_of_a_game_given_as_pgn_runs_against_the_open_base() {
    let mut rig = Box::pin(Rig::new()).await;
    rig.fake.enqueue(
        "POST",
        CHAT,
        tool_reply(
            "opening_novelty",
            &json!({"base": "twic", "pgn": "[White \"Me\"]\n[Result \"*\"]\n\n1. e4 e5 *"}),
        ),
    );
    rig.fake
        .enqueue("POST", CHAT, Reply::openai_text("1...e5 is the novelty."));
    rig.run(A::Send("what is new in this game?".to_owned()))
        .await;

    let result = rig.tool_result(1);
    assert_eq!(result["novelty"]["ply"], 2, "{result}");
    assert_eq!(result["novelty"]["san"], "e5", "{result}");
    assert_eq!(result["known_positions"], 1, "{result}");
    // Game 1 (1.e4 c5) is the only one that reached the position after 1.e4.
    assert_eq!(result["last_known_game"]["number"], 1, "{result}");
}

/// A `result_id` is handed out in one turn and paged through in the next:
/// the store lives in the handle, not in the context of a batch (D4727).
#[tokio::test]
async fn a_result_id_of_one_turn_is_still_usable_in_the_next() {
    let mut rig = Box::pin(Rig::new()).await;
    rig.fake.enqueue(
        "POST",
        CHAT,
        tool_reply(
            "db_search_header",
            &json!({"base": "twic", "player": "Alpha", "limit": 1}),
        ),
    );
    rig.fake
        .enqueue("POST", CHAT, Reply::openai_text("Two games, first page."));
    rig.run(A::Send("find the games of Alpha".to_owned())).await;

    let first = rig.tool_result(1);
    let result_id = first["result_id"].as_str().expect("result_id").to_owned();
    assert_eq!(
        first["games"].as_array().expect("games").len(),
        1,
        "{first}"
    );

    rig.fake.enqueue(
        "POST",
        CHAT,
        tool_reply(
            "db_results",
            &json!({"result_id": result_id, "offset": 1, "limit": 1}),
        ),
    );
    rig.fake
        .enqueue("POST", CHAT, Reply::openai_text("And the second one."));
    rig.run(A::Send("show the next one".to_owned())).await;

    let page = rig.last_tool_result(3);
    assert!(page.get("code").is_none(), "the handle expired: {page}");
    assert_eq!(page["games"][0]["number"], 2, "{page}");
}
