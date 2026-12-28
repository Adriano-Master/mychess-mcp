#![allow(
    clippy::assert_is_empty,
    clippy::large_futures, // the online rig owns the whole `AppState` across awaits
    clippy::unwrap_used,
    clippy::expect_used
)]
//! Contract tests of the assistant of the app (spec M10-3 section 5, fatia c),
//! the gaps the first suite left: the online lock through the real path, the
//! turns after errors and limits (D4948), the tools of the open game
//! (D4944/D4955/D4956), the limits, the preferences and the keys.
//!
//! No real network: the fake LLM server of `mychess-llm` and the fake Lichess
//! of `mychess-online`.

use crate::m8_3_common;
use std::collections::VecDeque;
use std::sync::Arc;
use std::time::Duration;

use m8_3_common::{Rig as Online, finished};
use mychess_app::assistant::{
    AssistantError, AssistantHandle, AssistantKey, AssistantMessage as A, AssistantPrefs,
    AssistantPreset, AssistantStatus, AssistantWarning, ChatItem, ChatOutcome, KeyState,
};
use mychess_app::llm_tools::ErrorCode;
use mychess_app::online::TokenStorePref;
use mychess_app::{AppState, Effect, GameMessage, Message, perform, update};
use mychess_core::{Game, Position};
use mychess_llm::ClientOptions;
use mychess_llm::testing::{FakeLlm, Reply};
use mychess_online::{FileStore, MemoryStore, Token, TokenStore};
use mychess_pgn::write::{WriteOptions, game_to_string};
use serde_json::{Value, json};

const CHAT: &str = "/v1/chat/completions";
const MESSAGES: &str = "/v1/messages";

// ---------------------------------------------------------------------------
// Helpers
// ---------------------------------------------------------------------------

/// Runs the effects of the assistant until the queue is empty (the effects of
/// other slices are not run).
async fn drive(app: &mut AppState, message: impl Into<Message>) {
    let mut queue: VecDeque<Effect> = update(app, message.into()).into();
    while let Some(effect) = queue.pop_front() {
        if !matches!(effect, Effect::Assistant(_)) {
            continue;
        }
        let answer = perform(effect).await;
        queue.extend(update(app, answer));
    }
}

fn chat_effect(effects: Vec<Effect>) -> Effect {
    effects
        .into_iter()
        .find(|e| matches!(e, Effect::Assistant(_)))
        .expect("an assistant effect")
}

fn items_of(app: &AppState) -> Vec<ChatItem> {
    app.assistant_view()
        .items
        .iter()
        .map(|e| e.item.clone())
        .collect()
}

fn warnings_of(app: &AppState) -> Vec<AssistantWarning> {
    items_of(app)
        .into_iter()
        .filter_map(|i| match i {
            ChatItem::Warning(w) => Some(w),
            _ => None,
        })
        .collect()
}

fn tool_codes_of(app: &AppState) -> Vec<Option<ErrorCode>> {
    items_of(app)
        .into_iter()
        .filter_map(|i| match i {
            ChatItem::Tool(t) => Some(t.code),
            _ => None,
        })
        .collect()
}

/// A keychain with one entry per name (`MemoryStore` keeps only one).
#[derive(Debug, Default)]
struct MultiStore(std::sync::Mutex<std::collections::HashMap<String, Token>>);

impl TokenStore for MultiStore {
    fn load(&self, login: &str) -> mychess_online::Result<Option<Token>> {
        Ok(self
            .0
            .lock()
            .expect("lock")
            .get(login)
            .map(Token::duplicate))
    }

    fn save(&self, login: &str, token: &Token) -> mychess_online::Result<()> {
        self.0
            .lock()
            .expect("lock")
            .insert(login.to_owned(), token.duplicate());
        Ok(())
    }

    fn delete(&self, login: &str) -> mychess_online::Result<()> {
        self.0.lock().expect("lock").remove(login);
        Ok(())
    }
}

struct Rig {
    app: AppState,
    fake: FakeLlm,
    handle: AssistantHandle,
    keys: Arc<MultiStore>,
}

impl Rig {
    /// An app whose assistant talks to the fake server as a custom
    /// OpenAI-compatible endpoint.
    async fn new() -> Rig {
        let fake = FakeLlm::start().await.expect("fake server");
        let keys = Arc::new(MultiStore::default());
        let handle = AssistantHandle::with_stores(keys.clone(), None, ClientOptions::default());
        let mut app = AppState::default();
        app.set_assistant_handle(handle.clone());
        let mut rig = Rig {
            app,
            fake,
            handle,
            keys,
        };
        let url = rig.fake.base_url_v1();
        rig.prefs(|p| {
            p.preset = AssistantPreset::Custom;
            p.base_url = url;
            "test-model".clone_into(&mut p.model);
        });
        rig
    }

    /// The same, as the Anthropic preset with a key saved.
    async fn anthropic() -> Rig {
        let mut rig = Rig::new().await;
        let url = rig.fake.base_url();
        rig.prefs(|p| {
            *p = AssistantPrefs::for_preset(AssistantPreset::Anthropic);
            p.base_url = url;
        });
        rig.run(A::SetOpen(true)).await;
        rig.run(A::SaveKey(AssistantKey::new("sk-ant-KEY"))).await;
        assert_eq!(rig.app.assistant_view().key, KeyState::Present);
        rig
    }

    fn prefs(&mut self, change: impl FnOnce(&mut AssistantPrefs)) {
        let mut prefs = (*self.app.prefs.assistant).clone();
        change(&mut prefs);
        drop(update(&mut self.app, A::SetPrefs(Box::new(prefs)).into()));
    }

    async fn run(&mut self, message: impl Into<Message>) {
        drive(&mut self.app, message).await;
    }

    async fn send(&mut self, text: &str) {
        self.run(A::Send(text.to_owned())).await;
    }

    fn requests(&self) -> Vec<Value> {
        self.fake
            .requests_for("POST", CHAT)
            .iter()
            .map(mychess_llm::testing::RecordedRequest::json)
            .collect()
    }

    fn anthropic_requests(&self) -> Vec<Value> {
        self.fake
            .requests_for("POST", MESSAGES)
            .iter()
            .map(mychess_llm::testing::RecordedRequest::json)
            .collect()
    }

    /// The text of the game as PGN (to compare before and after).
    fn pgn(&self) -> String {
        game_to_string(self.app.session.game(), &WriteOptions::default()).expect("pgn")
    }

    /// One call of a tool: the content of its result as JSON (`Null` when
    /// the text was cut and is not JSON any more).
    async fn call(&mut self, name: &str, args: &Value) -> Value {
        self.call_many(&[(name, args.clone())])
            .await
            .pop()
            .expect("one result")
    }

    /// Several calls in one response: one result each, in order.
    async fn call_many(&mut self, calls: &[(&str, Value)]) -> Vec<Value> {
        let calls: Vec<Value> = calls
            .iter()
            .enumerate()
            .map(|(i, (name, args))| tool_call(&format!("c{i}"), name, &args.to_string()))
            .collect();
        self.fake.enqueue("POST", CHAT, calls_reply(&calls));
        self.fake.enqueue("POST", CHAT, Reply::openai_text("ok"));
        self.send("go").await;
        let last = self.requests().pop().expect("follow-up request");
        tool_messages(&last)
            .iter()
            .rev()
            .take(calls.len())
            .rev()
            .map(|m| {
                serde_json::from_str(m["content"].as_str().expect("text")).unwrap_or(Value::Null)
            })
            .collect()
    }

    /// Builds a game with `game_add_moves` (one call).
    async fn add(&mut self, args: &Value) -> Value {
        self.call("game_add_moves", args).await
    }
}

fn tool_call(id: &str, name: &str, arguments: &str) -> Value {
    json!({"id": id, "type": "function", "function": {"name": name, "arguments": arguments}})
}

fn calls_reply(calls: &[Value]) -> Reply {
    Reply::openai_message(
        &json!({"role": "assistant", "content": null, "tool_calls": calls}),
        "tool_calls",
        (20, 7),
    )
}

fn tool_messages(request: &Value) -> Vec<Value> {
    request["messages"]
        .as_array()
        .expect("messages")
        .iter()
        .filter(|m| m["role"] == "tool")
        .cloned()
        .collect()
}

fn tool_codes(request: &Value) -> Vec<String> {
    tool_messages(request)
        .iter()
        .map(|m| {
            let content: Value =
                serde_json::from_str(m["content"].as_str().expect("text")).unwrap_or(Value::Null);
            content["code"].as_str().unwrap_or("").to_owned()
        })
        .collect()
}

fn roles(request: &Value) -> Vec<String> {
    request["messages"]
        .as_array()
        .expect("messages")
        .iter()
        .map(|m| m["role"].as_str().expect("role").to_owned())
        .collect()
}

fn code(result: &Value) -> &str {
    result["code"].as_str().unwrap_or("")
}

/// Every text of the `user` messages of an Anthropic request, in order.
fn anthropic_user_texts(request: &Value) -> Vec<String> {
    let mut texts = Vec::new();
    for message in request["messages"].as_array().expect("messages") {
        if message["role"] != "user" {
            continue;
        }
        match &message["content"] {
            Value::String(s) => texts.push(s.clone()),
            Value::Array(blocks) => {
                for block in blocks {
                    if block["type"] == "text" {
                        texts.push(block["text"].as_str().expect("text").to_owned());
                    }
                }
            }
            other => panic!("unexpected content {other}"),
        }
    }
    texts
}

fn anthropic_tool_use(id: &str) -> Reply {
    Reply::anthropic_message(
        &json!([{"type": "tool_use", "id": id, "name": "position_describe", "input": {}}]),
        "tool_use",
        (10, 5, 0),
    )
}

// ---------------------------------------------------------------------------
// 1. The online lock through the real path (`online_close_assist`)
// ---------------------------------------------------------------------------

#[tokio::test]
async fn a_real_online_game_aborts_the_request_in_flight() {
    let fake = FakeLlm::start().await.expect("fake llm");
    let handle =
        AssistantHandle::with_stores(Arc::new(MemoryStore::new()), None, ClientOptions::default());
    let mut online = Online::new(1).await;
    online.state.set_assistant_handle(handle.clone());
    let mut prefs = (*online.state.prefs.assistant).clone();
    prefs.preset = AssistantPreset::Custom;
    prefs.base_url = fake.base_url_v1();
    "m".clone_into(&mut prefs.model);
    drop(update(
        &mut online.state,
        A::SetPrefs(Box::new(prefs)).into(),
    ));
    fake.enqueue(
        "POST",
        CHAT,
        Reply::openai_text("late").delay(Duration::from_secs(30)),
    );
    let chat = chat_effect(update(&mut online.state, A::Send("slow".to_owned()).into()));
    let task = tokio::spawn(perform(chat));
    assert!(fake.wait_requests("POST", CHAT, 1).await);
    assert!(handle.request_in_flight());

    // The game starts at the server: the lock turns on in `update`.
    online.start_game().await;
    assert!(online.lock());
    assert_eq!(
        online.state.assistant_view().status,
        AssistantStatus::Blocked
    );
    let answer = tokio::time::timeout(Duration::from_secs(5), task)
        .await
        .expect("the request was aborted by the lock")
        .expect("no panic");
    assert!(matches!(
        &answer,
        Message::Assistant(A::Answered { outcome, .. }) if **outcome == ChatOutcome::Cancelled
    ));
    drop(update(&mut online.state, answer));
    assert!(!handle.request_in_flight());
    assert!(warnings_of(&online.state).contains(&AssistantWarning::Cancelled));
    assert!(
        items_of(&online.state).contains(&ChatItem::User("slow".to_owned())),
        "the message of the user stays"
    );
}

#[tokio::test]
async fn the_online_lock_answers_pending_calls_drops_new_work_and_the_conversation_resumes() {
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

    fake.enqueue(
        "POST",
        CHAT,
        calls_reply(&[
            tool_call("a", "position_describe", "{}"),
            tool_call("b", "position_describe", "{}"),
        ]),
    );
    let chat = chat_effect(update(&mut online.state, A::Send("go".to_owned()).into()));
    let answer = perform(chat).await;
    // The domain tools are returned as an effect that is NOT run here.
    let effects = update(&mut online.state, answer);
    assert!(effects.iter().any(|e| matches!(e, Effect::Assistant(_))));
    assert_eq!(
        online.state.assistant_view().status,
        AssistantStatus::RunningTools
    );

    online.start_game().await;
    assert!(online.lock());
    assert_eq!(
        online.state.assistant_view().status,
        AssistantStatus::Blocked
    );
    // Both calls were answered `cancelled` at once.
    assert_eq!(
        tool_codes_of(&online.state),
        vec![Some(ErrorCode::Cancelled), Some(ErrorCode::Cancelled)]
    );

    // New work is dropped while blocked.
    let before = items_of(&online.state);
    assert!(update(&mut online.state, A::Send("more".to_owned()).into()).is_empty());
    assert!(update(&mut online.state, A::Retry.into()).is_empty());
    assert_eq!(items_of(&online.state), before);
    // The settings stay free.
    let mut prefs = (*online.state.prefs.assistant).clone();
    prefs.max_tokens = 1234;
    drop(update(
        &mut online.state,
        A::SetPrefs(Box::new(prefs)).into(),
    ));
    assert_eq!(online.state.prefs.assistant.max_tokens, 1234);

    // The game ends: the conversation goes on and is valid for the API.
    online.games[0].line(&finished("", "aborted", None));
    online.until("unlocked", |s| !s.assist_locked()).await;
    fake.enqueue("POST", CHAT, Reply::openai_text("back"));
    drive(&mut online.state, A::Send("next".to_owned())).await;
    let last = fake
        .requests_for("POST", CHAT)
        .pop()
        .expect("request")
        .json();
    assert_eq!(
        roles(&last),
        ["system", "user", "assistant", "tool", "tool", "user"]
    );
    assert_eq!(tool_codes(&last), ["cancelled", "cancelled"]);
    assert_eq!(
        items_of(&online.state).last(),
        Some(&ChatItem::Assistant("back".to_owned()))
    );
}

#[tokio::test]
async fn cancel_and_new_conversation_are_free_while_an_online_game_blocks() {
    let fake = FakeLlm::start().await.expect("fake llm");
    let mut online = Online::new(1).await;
    online
        .state
        .set_assistant_handle(AssistantHandle::with_stores(
            Arc::new(MemoryStore::new()),
            None,
            ClientOptions::default(),
        ));
    let mut prefs = (*online.state.prefs.assistant).clone();
    prefs.preset = AssistantPreset::Custom;
    prefs.base_url = fake.base_url_v1();
    "m".clone_into(&mut prefs.model);
    drop(update(
        &mut online.state,
        A::SetPrefs(Box::new(prefs)).into(),
    ));
    fake.enqueue("POST", CHAT, Reply::openai_text("hello"));
    drive(&mut online.state, A::Send("hi".to_owned())).await;
    assert_eq!(items_of(&online.state).len(), 2);

    online.start_game().await;
    assert!(online.lock());
    let before = items_of(&online.state);
    assert!(update(&mut online.state, A::Cancel.into()).is_empty());
    assert_eq!(
        items_of(&online.state),
        before,
        "an idle cancel adds nothing"
    );
    assert!(update(&mut online.state, A::NewConversation.into()).is_empty());
    assert!(online.state.assistant_view().conversation_empty);
    assert!(items_of(&online.state).is_empty());
}

// ---------------------------------------------------------------------------
// 2. Send after a network error (not Retry)
// ---------------------------------------------------------------------------

#[tokio::test]
async fn send_after_an_http_error_keeps_both_user_messages_openai() {
    let mut rig = Rig::new().await;
    rig.fake
        .enqueue("POST", CHAT, Reply::openai_error(401, "bad key"));
    rig.send("first").await;
    assert!(rig.app.assistant_view().error.is_some());
    rig.fake.enqueue("POST", CHAT, Reply::openai_text("ok"));
    rig.send("second").await;
    let last = rig.requests().pop().expect("request");
    assert_eq!(roles(&last), ["system", "user", "user"]);
    let texts: Vec<&str> = last["messages"]
        .as_array()
        .expect("messages")
        .iter()
        .filter(|m| m["role"] == "user")
        .map(|m| m["content"].as_str().expect("text"))
        .collect();
    assert_eq!(texts, ["first", "second"]);
    assert!(
        rig.app.assistant_view().error.is_none(),
        "a new message clears the error"
    );
    assert_eq!(
        rig.app.assistant_view().items.len(),
        3,
        "both messages and the answer are shown"
    );
}

#[tokio::test]
async fn send_after_an_http_error_loses_no_text_anthropic() {
    let mut rig = Rig::anthropic().await;
    rig.fake.enqueue(
        "POST",
        MESSAGES,
        Reply::anthropic_error(401, "authentication_error", "bad key"),
    );
    rig.send("first").await;
    assert!(rig.app.assistant_view().error.is_some());
    rig.fake
        .enqueue("POST", MESSAGES, Reply::anthropic_text("fine"));
    rig.send("second").await;
    let last = rig.anthropic_requests().pop().expect("request");
    assert_eq!(anthropic_user_texts(&last), ["first", "second"]);
    // The API takes consecutive `user` messages (it merges them), so the
    // adapter may either keep two messages or merge: nothing else may appear.
    let roles = roles_of_anthropic(&last);
    assert!(roles.iter().all(|r| r == "user"), "{roles:?}");
}

fn roles_of_anthropic(request: &Value) -> Vec<String> {
    roles(request)
}

// ---------------------------------------------------------------------------
// 3. D4948: ToolResults then User, Anthropic
// ---------------------------------------------------------------------------

#[tokio::test]
async fn after_the_round_limit_the_next_message_joins_the_tool_results_in_one_user_message() {
    let mut rig = Rig::anthropic().await;
    rig.prefs(|p| p.max_tool_rounds = 1);
    rig.fake
        .enqueue("POST", MESSAGES, anthropic_tool_use("toolu_1"));
    rig.fake
        .enqueue("POST", MESSAGES, anthropic_tool_use("toolu_2"));
    rig.send("go").await;
    assert_eq!(rig.anthropic_requests().len(), 2, "the loop stopped");
    assert!(warnings_of(&rig.app).contains(&AssistantWarning::RoundLimit));

    rig.fake
        .enqueue("POST", MESSAGES, Reply::anthropic_text("done"));
    rig.send("again").await;
    let last = rig.anthropic_requests().pop().expect("request");
    let messages = last["messages"].as_array().expect("messages");
    // user, assistant, user(tool_result), assistant, user(tool_result + text)
    let roles: Vec<&str> = messages
        .iter()
        .map(|m| m["role"].as_str().expect("role"))
        .collect();
    assert_eq!(
        roles,
        ["user", "assistant", "user", "assistant", "user"],
        "strict alternation: nothing was edited, the adapter merged"
    );
    let content = messages[4]["content"].as_array().expect("blocks");
    assert_eq!(content[0]["type"], "tool_result");
    assert_eq!(content[0]["tool_use_id"], "toolu_2");
    assert_eq!(content[0]["is_error"], true);
    let tail = content.last().expect("text block");
    assert_eq!(tail["type"], "text");
    assert_eq!(tail["text"], "again");
}

#[tokio::test]
async fn after_a_cancel_the_next_anthropic_message_joins_the_cancelled_results() {
    let mut rig = Rig::anthropic().await;
    rig.fake
        .enqueue("POST", MESSAGES, anthropic_tool_use("toolu_9"));
    let chat = chat_effect(update(&mut rig.app, A::Send("go".to_owned()).into()));
    let answer = perform(chat).await;
    let effects = update(&mut rig.app, answer);
    assert!(effects.iter().any(|e| matches!(e, Effect::Assistant(_))));
    drop(update(&mut rig.app, A::Cancel.into()));
    rig.fake
        .enqueue("POST", MESSAGES, Reply::anthropic_text("fine"));
    rig.send("next").await;
    let last = rig.anthropic_requests().pop().expect("request");
    let messages = last["messages"].as_array().expect("messages");
    assert_eq!(messages.len(), 3);
    let content = messages[2]["content"].as_array().expect("blocks");
    assert_eq!(content[0]["type"], "tool_result");
    assert_eq!(content[0]["tool_use_id"], "toolu_9");
    assert!(
        content[0]["content"].to_string().contains("cancelled"),
        "{}",
        content[0]
    );
    assert_eq!(content.last().expect("last")["text"], "next");
}

// ---------------------------------------------------------------------------
// 4. Tools of the open game
// ---------------------------------------------------------------------------

fn game_with(white: &str, black: &str, event: &str) -> Game {
    let mut game = Game::new();
    white.clone_into(&mut game.tags_mut().white);
    black.clone_into(&mut game.tags_mut().black);
    event.clone_into(&mut game.tags_mut().event);
    game
}

#[tokio::test]
async fn game_current_reports_headers_and_the_start_position() {
    let mut rig = Rig::new().await;
    rig.app
        .session
        .replace_game(game_with("Alice", "Bob", "Club"));
    let r = rig.call("game_current", &json!({})).await;
    assert_eq!(r["headers"]["White"], "Alice");
    assert_eq!(r["headers"]["Black"], "Bob");
    assert_eq!(r["headers"]["Event"], "Club");
    assert!(r["headers"].get("WhiteElo").is_none());
    assert_eq!(r["position"]["path"], json!([]));
    assert_eq!(r["position"]["side_to_move"], "white");
    assert_eq!(r["position"]["legal_move_count"], 20);
    assert_eq!(
        r["position"]["legal_moves"]
            .as_array()
            .expect("moves")
            .len(),
        20
    );
    assert!(
        r.get("start_fen").is_none(),
        "the standard start is not repeated"
    );
    assert_eq!(r["pgn_truncated"], false);
}

#[tokio::test]
async fn game_current_gives_the_start_fen_only_when_it_is_not_standard() {
    let mut rig = Rig::new().await;
    let fen = "4k3/8/8/8/8/8/4P3/4K3 w - - 0 1";
    rig.app
        .session
        .replace_game(Game::from_position(Position::from_fen(fen).expect("fen")));
    let r = rig.call("game_current", &json!({})).await;
    assert_eq!(r["start_fen"], fen);
}

#[tokio::test]
async fn game_current_lists_legal_moves_only_up_to_sixty() {
    let mut rig = Rig::new().await;
    // 218 legal moves for White.
    let fen = "R6R/3Q4/1Q4Q1/4Q3/2Q4Q/Q4Q2/pp1Q4/kBNN1KB1 w - - 0 1";
    rig.app
        .session
        .replace_game(Game::from_position(Position::from_fen(fen).expect("fen")));
    let r = rig.call("game_current", &json!({})).await;
    assert_eq!(r["position"]["legal_move_count"], 218);
    assert!(r["position"].get("legal_moves").is_none());
}

#[tokio::test]
async fn game_current_follows_the_cursor_with_a_san_path() {
    let mut rig = Rig::new().await;
    rig.add(&json!({"moves": ["e4", "e5", "Nf3"]})).await;
    let r = rig.call("game_current", &json!({})).await;
    assert_eq!(r["position"]["path"], json!(["e4", "e5", "Nf3"]));
    assert_eq!(r["position"]["side_to_move"], "black");
    assert!(
        r["position"]["fen"]
            .as_str()
            .expect("fen")
            .starts_with("rnbqkbnr/pppp1ppp/8/4p3/4P3/5N2/PPPP1PPP/RNBQKB1R b")
    );
}

#[tokio::test]
async fn game_current_cuts_the_pgn_at_twelve_kib_with_a_flag() {
    let mut rig = Rig::new().await;
    let comment = "x".repeat(2000);
    let moves = ["e4", "e5", "Nf3", "Nc6", "Bb5", "a6", "Ba4", "Nf6"];
    // One call per move, all in one response: 8 comments of 2000 bytes.
    let calls: Vec<(&str, Value)> = moves
        .iter()
        .map(|m| ("game_add_moves", json!({"moves": [m], "comment": comment})))
        .collect();
    let results = rig.call_many(&calls).await;
    assert!(results.iter().all(|r| code(r).is_empty()), "{results:?}");
    let r = rig.call("game_current", &json!({})).await;
    assert_eq!(r["pgn_truncated"], true);
    assert!(r["pgn"].as_str().expect("pgn").len() <= 12 * 1024);
    // The cursor still tells where the game is.
    assert_eq!(r["position"]["path"].as_array().expect("path").len(), 8);
}

#[tokio::test]
async fn game_current_cuts_multibyte_text_on_a_character_boundary() {
    let mut rig = Rig::new().await;
    let comment = "é".repeat(2000);
    let moves = ["e4", "e5", "Nf3", "Nc6", "Bb5", "a6", "Ba4", "Nf6"];
    let calls: Vec<(&str, Value)> = moves
        .iter()
        .map(|m| ("game_add_moves", json!({"moves": [m], "comment": comment})))
        .collect();
    drop(rig.call_many(&calls).await);
    let r = rig.call("game_current", &json!({})).await;
    assert_eq!(r["pgn_truncated"], true);
    let pgn = r["pgn"].as_str().expect("pgn");
    assert!(pgn.len() <= 12 * 1024);
    assert!(pgn.contains('é'));
}

#[tokio::test]
async fn a_tool_result_is_cut_at_sixteen_kib_on_a_character_boundary() {
    let mut rig = Rig::new().await;
    // 40 KB of headers: the result of game_current exceeds 16 KiB.
    rig.app
        .session
        .replace_game(game_with(&"é".repeat(20_000), "Bob", "Club"));
    let r = rig.call("game_current", &json!({})).await;
    assert_eq!(r, Value::Null, "the cut text is not JSON any more");
    let last = rig.requests().pop().expect("request");
    let content = tool_messages(&last)[0]["content"]
        .as_str()
        .expect("text")
        .to_owned();
    assert!(content.len() <= 16 * 1024, "{}", content.len());
    assert!(content.len() > 15 * 1024, "{}", content.len());
    assert!(content.contains("truncated"), "a visible cut mark");
    assert!(content.contains('é'));
}

#[tokio::test]
async fn add_moves_with_an_absent_path_starts_at_the_cursor() {
    let mut rig = Rig::new().await;
    let first = rig.add(&json!({"moves": ["e4"]})).await;
    assert_eq!(first["inserted"], 1);
    let second = rig.add(&json!({"moves": ["e5", "Nf3"]})).await;
    assert_eq!(second["path"], json!(["e4", "e5", "Nf3"]));
    assert_eq!(second["inserted"], 2);
    assert_eq!(second["in_variation"], false);
    assert_eq!(rig.app.session.game().node_count(), 4);
}

#[tokio::test]
async fn add_moves_walks_existing_moves_and_a_new_one_makes_a_variation() {
    let mut rig = Rig::new().await;
    rig.add(&json!({"moves": ["e4", "e5", "Nf3"]})).await;
    let nodes = rig.app.session.game().node_count();
    // Existing moves are only walked: nothing is created.
    let walked = rig.add(&json!({"path": [], "moves": ["e4", "e5"]})).await;
    assert_eq!(walked["inserted"], 0);
    assert_eq!(walked["followed_existing"], 2);
    assert_eq!(rig.app.session.game().node_count(), nodes);
    // A different second move starts a variation; the rest goes along.
    let varied = rig
        .add(&json!({"path": ["e4"], "moves": ["c5", "Nf3"]}))
        .await;
    assert_eq!(varied["inserted"], 2);
    assert_eq!(varied["in_variation"], true);
    assert_eq!(varied["path"], json!(["e4", "c5", "Nf3"]));
    assert_eq!(rig.app.session.game().node_count(), nodes + 2);
    // The main line is still 1.e4 e5 2.Nf3.
    let pgn = rig.pgn();
    let main = pgn.find("1. e4 e5").expect("the main line is kept");
    let var = pgn.find("c5").expect("variation");
    assert!(main < var, "{pgn}");
    let r = rig.call("game_current", &json!({})).await;
    let text = r["pgn"].as_str().expect("pgn");
    assert!(text.starts_with("1. e4 e5"), "{text}");
}

#[tokio::test]
async fn add_moves_with_a_path_that_is_not_in_the_game_changes_nothing() {
    let mut rig = Rig::new().await;
    rig.add(&json!({"moves": ["e4"]})).await;
    let before = rig.pgn();
    let r = rig.add(&json!({"path": ["d4"], "moves": ["d5"]})).await;
    assert_eq!(code(&r), "path_not_found");
    assert_eq!(rig.pgn(), before);
}

#[tokio::test]
async fn an_illegal_move_in_the_middle_changes_nothing_and_reports_the_index() {
    let mut rig = Rig::new().await;
    rig.add(&json!({"moves": ["e4"]})).await;
    let before = rig.pgn();
    let revision = rig.app.session.revision();
    let nodes = rig.app.session.game().node_count();
    let r = rig
        .add(&json!({"moves": ["e5", "Nf3", "Qxd8"], "comment": "never"}))
        .await;
    assert_eq!(code(&r), "illegal_move");
    assert_eq!(r["details"]["index"], 2);
    assert!(
        r["hint"].as_str().expect("hint").contains("Legal moves"),
        "the legal moves are listed"
    );
    assert_eq!(rig.pgn(), before);
    assert_eq!(rig.app.session.game().node_count(), nodes);
    assert_eq!(rig.app.session.revision(), revision);
}

#[tokio::test]
async fn add_moves_puts_the_comment_after_the_last_move() {
    let mut rig = Rig::new().await;
    rig.add(&json!({"moves": ["e4", "e5"], "comment": "symmetry"}))
        .await;
    let pgn = rig.pgn();
    let e5 = pgn.find("e5").expect("e5");
    let note = pgn.find("{symmetry}").expect("the comment");
    assert!(e5 < note, "{pgn}");
    assert!(
        !pgn[..e5].contains("symmetry"),
        "the comment is not on e4: {pgn}"
    );
}

#[tokio::test]
async fn add_moves_checks_the_number_of_moves_and_the_comment_size() {
    let mut rig = Rig::new().await;
    let none = rig.add(&json!({"moves": []})).await;
    assert_eq!(code(&none), "limit_exceeded");
    let sixty_one = vec!["Nf3"; 61];
    let many = rig.add(&json!({"moves": sixty_one})).await;
    assert_eq!(code(&many), "limit_exceeded");
    let long = rig
        .add(&json!({"moves": ["e4"], "comment": "c".repeat(2001)}))
        .await;
    assert_eq!(code(&long), "limit_exceeded");
    // 2000 characters (4000 bytes) are fine.
    let ok = rig
        .add(&json!({"moves": ["e4"], "comment": "é".repeat(2000)}))
        .await;
    assert_eq!(code(&ok), "", "{ok}");
    assert_eq!(rig.app.session.game().node_count(), 2);
}

#[tokio::test]
async fn one_undo_reverts_a_whole_call_and_no_more() {
    let mut rig = Rig::new().await;
    rig.add(&json!({"moves": ["e4"]})).await;
    rig.add(&json!({"moves": ["e5", "Nf3", "Nc6"], "comment": "develop"}))
        .await;
    assert_eq!(rig.app.session.game().node_count(), 5);
    drop(update(&mut rig.app, GameMessage::Undo.into()));
    assert_eq!(
        rig.app.session.game().node_count(),
        2,
        "the three moves and the comment go together"
    );
    assert!(!rig.pgn().contains("develop"));
    drop(update(&mut rig.app, GameMessage::Undo.into()));
    assert_eq!(rig.app.session.game().node_count(), 1);
}

#[tokio::test]
async fn game_writes_are_refused_in_trial_mode_but_reading_works() {
    let mut rig = Rig::new().await;
    rig.add(&json!({"moves": ["e4"]})).await;
    drop(update(
        &mut rig.app,
        GameMessage::EnterTrial { null_move: false }.into(),
    ));
    assert!(rig.app.session.in_trial());
    let before = rig.pgn();
    let results = rig
        .call_many(&[
            ("game_add_moves", json!({"moves": ["e5"]})),
            ("game_annotate", json!({"path": ["e4"], "nag": "!"})),
            ("game_current", json!({})),
        ])
        .await;
    assert_eq!(code(&results[0]), "not_available");
    assert_eq!(code(&results[1]), "not_available");
    assert_eq!(code(&results[2]), "");
    assert_eq!(rig.pgn(), before);
}

#[tokio::test]
async fn annotate_and_read_obey_allow_game_edits() {
    let mut rig = Rig::new().await;
    rig.add(&json!({"moves": ["e4"]})).await;
    rig.prefs(|p| p.allow_game_edits = false);
    let before = rig.pgn();
    let results = rig
        .call_many(&[
            ("game_annotate", json!({"path": ["e4"], "comment": "x"})),
            ("game_add_moves", json!({"moves": ["e5"]})),
            ("game_current", json!({})),
        ])
        .await;
    assert_eq!(code(&results[0]), "read_only");
    assert_eq!(code(&results[1]), "read_only");
    assert_eq!(code(&results[2]), "", "reading stays allowed");
    assert_eq!(rig.pgn(), before);
}

#[tokio::test]
async fn annotate_with_an_empty_path_sets_the_initial_comment() {
    let mut rig = Rig::new().await;
    rig.add(&json!({"moves": ["e4"]})).await;
    let first = rig
        .call("game_annotate", &json!({"path": [], "comment": "Opening"}))
        .await;
    assert_eq!(code(&first), "", "{first}");
    assert_eq!(first["comment"], "Opening");
    let pgn = rig.pgn();
    assert!(
        pgn.find("{Opening}").expect("comment") < pgn.find("1.").expect("first move"),
        "{pgn}"
    );
}

#[tokio::test]
async fn annotate_appends_with_a_space_and_replaces_only_when_asked() {
    let mut rig = Rig::new().await;
    rig.add(&json!({"moves": ["e4"]})).await;
    let args = |comment: &str, replace: Option<bool>| {
        let mut v = json!({"path": ["e4"], "comment": comment});
        if let Some(r) = replace {
            v["replace"] = json!(r);
        }
        v
    };
    rig.call("game_annotate", &args("one", None)).await;
    let appended = rig.call("game_annotate", &args("two", None)).await;
    assert_eq!(appended["comment"], "one two");
    let still = rig.call("game_annotate", &args("three", Some(false))).await;
    assert_eq!(still["comment"], "one two three");
    let replaced = rig.call("game_annotate", &args("four", Some(true))).await;
    assert_eq!(replaced["comment"], "four");
}

#[tokio::test]
async fn annotate_takes_nags_by_symbol_and_rejects_unknown_ones() {
    let mut rig = Rig::new().await;
    rig.add(&json!({"moves": ["e4", "e5"]})).await;
    let good = rig
        .call("game_annotate", &json!({"path": ["e4"], "nag": "!?"}))
        .await;
    assert_eq!(good["nags"], json!(["!?"]));
    let before = rig.pgn();
    let bad = rig
        .call("game_annotate", &json!({"path": ["e4"], "nag": "hello"}))
        .await;
    assert_eq!(code(&bad), "invalid_arguments");
    assert_eq!(rig.pgn(), before);
    let missing = rig
        .call("game_annotate", &json!({"path": ["d4"], "nag": "!"}))
        .await;
    assert_eq!(code(&missing), "path_not_found");
    let nothing = rig.call("game_annotate", &json!({"path": ["e4"]})).await;
    assert_eq!(code(&nothing), "invalid_arguments");
}

#[tokio::test]
async fn annotate_adds_marks_without_toggling_them() {
    let mut rig = Rig::new().await;
    rig.add(&json!({"moves": ["e4"]})).await;
    let args = json!({"path": ["e4"], "arrows": ["Ge2e4"], "squares": ["Rd4"]});
    let first = rig.call("game_annotate", &args).await;
    assert_eq!(first["marks_added"], 2);
    let again = rig.call("game_annotate", &args).await;
    assert_eq!(again["marks_added"], 0, "calling twice does not remove");
    let comment = again["comment"].as_str().expect("comment");
    assert_eq!(comment.matches("arrow,e2,e4,green").count(), 1, "{comment}");
    assert!(
        comment.contains("arrow,e2,e4,green") && comment.contains("full,d4"),
        "{comment}"
    );
    // Another color on the same arrow is another mark.
    let other = rig
        .call(
            "game_annotate",
            &json!({"path": ["e4"], "arrows": ["Re2e4"]}),
        )
        .await;
    assert_eq!(other["marks_added"], 1);
    // The marks go with a text comment too.
    let text = rig
        .call(
            "game_annotate",
            &json!({"path": ["e4"], "comment": "key", "arrows": ["Ge2e4"]}),
        )
        .await;
    let comment = text["comment"].as_str().expect("comment");
    assert!(comment.contains("key"), "{comment}");
    assert_eq!(comment.matches("arrow,e2,e4,green").count(), 1, "{comment}");
}

#[tokio::test]
async fn annotate_limits_marks_and_comment_length() {
    let mut rig = Rig::new().await;
    rig.add(&json!({"moves": ["e4"]})).await;
    let files = ["a", "b", "c", "d", "e", "f", "g", "h"];
    let arrows: Vec<String> = files
        .iter()
        .flat_map(|f| [format!("G{f}1{f}2"), format!("G{f}1{f}3")])
        .collect();
    assert_eq!(arrows.len(), 16);
    let ok = rig
        .call("game_annotate", &json!({"path": ["e4"], "arrows": arrows}))
        .await;
    assert_eq!(ok["marks_added"], 16, "{ok}");
    let mut seventeen = arrows.clone();
    seventeen.push("Ga2a3".to_owned());
    let before = rig.pgn();
    let over = rig
        .call(
            "game_annotate",
            &json!({"path": ["e4"], "arrows": seventeen}),
        )
        .await;
    assert_eq!(code(&over), "limit_exceeded");
    let squares: Vec<String> = (0..17)
        .map(|i| format!("R{}{}", files[i % 8], 1 + i / 8))
        .collect();
    let over_squares = rig
        .call(
            "game_annotate",
            &json!({"path": ["e4"], "squares": squares}),
        )
        .await;
    assert_eq!(code(&over_squares), "limit_exceeded");
    let long = rig
        .call(
            "game_annotate",
            &json!({"path": ["e4"], "comment": "c".repeat(2001)}),
        )
        .await;
    assert_eq!(code(&long), "limit_exceeded");
    let edge = rig
        .call(
            "game_annotate",
            &json!({"path": ["e4"], "comment": "é".repeat(2000), "replace": true}),
        )
        .await;
    assert_eq!(code(&edge), "", "{edge}");
    assert_ne!(rig.pgn(), before);
}

#[tokio::test]
async fn annotate_rejects_bad_marks_and_changes_nothing() {
    let mut rig = Rig::new().await;
    rig.add(&json!({"moves": ["e4"]})).await;
    let before = rig.pgn();
    for args in [
        json!({"path": ["e4"], "arrows": ["Xe2e4"]}),
        json!({"path": ["e4"], "arrows": ["Ge2"]}),
        json!({"path": ["e4"], "arrows": ["Ge2e2"]}),
        json!({"path": ["e4"], "squares": ["Rz9"]}),
        json!({"path": ["e4"], "squares": [""]}),
    ] {
        let r = rig.call("game_annotate", &args).await;
        assert_eq!(code(&r), "invalid_arguments", "{args}");
    }
    assert_eq!(rig.pgn(), before);
}

#[tokio::test]
async fn one_undo_reverts_a_whole_annotation() {
    let mut rig = Rig::new().await;
    rig.add(&json!({"moves": ["e4"]})).await;
    let before = rig.pgn();
    rig.call(
        "game_annotate",
        &json!({"path": ["e4"], "comment": "c", "nag": "!", "arrows": ["Ge2e4"]}),
    )
    .await;
    assert_ne!(rig.pgn(), before);
    drop(update(&mut rig.app, GameMessage::Undo.into()));
    assert_eq!(rig.pgn(), before);
}

#[tokio::test]
async fn game_tools_ignore_unknown_fields_by_failing_without_changes() {
    let mut rig = Rig::new().await;
    let before = rig.pgn();
    let results = rig
        .call_many(&[
            ("game_add_moves", json!({"moves": ["e4"], "extra": 1})),
            ("game_current", json!({"verbose": true})),
            ("game_add_moves", json!({"moves": "e4"})),
        ])
        .await;
    for r in &results {
        assert_eq!(code(r), "invalid_arguments", "{r}");
    }
    assert_eq!(rig.pgn(), before);
}

// ---------------------------------------------------------------------------
// 5. Limits
// ---------------------------------------------------------------------------

#[tokio::test]
async fn user_text_boundaries_count_characters_not_bytes() {
    let mut rig = Rig::new().await;
    rig.fake.fallback("POST", CHAT, Reply::openai_text("ok"));
    rig.send("").await;
    rig.send(" \t\n ").await;
    assert!(rig.requests().is_empty() && rig.app.assistant_view().items.is_empty());
    rig.send("x").await;
    assert_eq!(rig.requests().len(), 1);
    rig.send(&"x".repeat(8000)).await;
    assert_eq!(rig.requests().len(), 2, "8000 characters go");
    rig.send(&"é".repeat(8000)).await;
    assert_eq!(rig.requests().len(), 3, "8000 characters of 2 bytes go");
    rig.send(&"x".repeat(8001)).await;
    rig.send(&"é".repeat(8001)).await;
    assert_eq!(rig.requests().len(), 3, "8001 do not");
    assert_eq!(
        warnings_of(&rig.app),
        vec![AssistantWarning::TextTooLong, AssistantWarning::TextTooLong]
    );
    // What was refused is not part of the conversation.
    let users = items_of(&rig.app)
        .into_iter()
        .filter(|i| matches!(i, ChatItem::User(_)))
        .count();
    assert_eq!(users, 3);
}

#[tokio::test]
async fn a_conversation_above_400_kib_asks_for_a_new_one() {
    let mut rig = Rig::new().await;
    let big = "y".repeat(150 * 1024);
    for _ in 0..3 {
        rig.fake.enqueue("POST", CHAT, Reply::openai_text(&big));
    }
    rig.send("a").await;
    rig.send("b").await;
    assert!(!rig.app.assistant_view().conversation_full);
    rig.send("c").await;
    assert!(rig.app.assistant_view().conversation_full);
    assert_eq!(rig.requests().len(), 3);
    rig.send("d").await;
    assert_eq!(rig.requests().len(), 3, "nothing more is sent");
    assert!(warnings_of(&rig.app).contains(&AssistantWarning::ConversationFull));
    // A new conversation works again.
    rig.run(A::NewConversation).await;
    assert!(!rig.app.assistant_view().conversation_full);
    rig.fake.enqueue("POST", CHAT, Reply::openai_text("ok"));
    rig.send("e").await;
    assert_eq!(rig.requests().len(), 4);
}

// ---------------------------------------------------------------------------
// 6. Preferences `[assistant]`
// ---------------------------------------------------------------------------

#[test]
fn wrong_types_in_the_assistant_table_fall_back_to_the_defaults() {
    let loaded = mychess_app::load_preferences(
        "[assistant]\npreset = 5\nbase_url = [1]\nmodel = 7\nmax_tokens = \"many\"\n\
         effort = true\nserver_fallback = 3\nallow_game_edits = \"no\"\nmax_tool_rounds = 2.5\n",
    );
    assert_eq!(*loaded.prefs.assistant, AssistantPrefs::default());
    assert!(
        loaded.issues.len() >= 8,
        "each bad value is reported: {:?}",
        loaded.issues
    );
}

#[test]
fn a_table_that_is_not_a_table_and_an_unknown_preset_use_the_defaults() {
    let loaded = mychess_app::load_preferences("assistant = 5\n");
    assert_eq!(*loaded.prefs.assistant, AssistantPrefs::default());
    let loaded = mychess_app::load_preferences("[assistant]\npreset = \"gemini\"\n");
    assert_eq!(*loaded.prefs.assistant, AssistantPrefs::default());
    assert!(!loaded.issues.is_empty());
    let loaded = mychess_app::load_preferences("[general]\n");
    assert_eq!(*loaded.prefs.assistant, AssistantPrefs::default());
}

#[test]
fn numbers_out_of_range_are_reported_and_land_inside_the_range() {
    // The spec says "invalid = default"; the app clamps like the other
    // sections. Either way the value must be valid and the issue reported.
    for (text, key) in [
        ("max_tokens = 0", "max_tokens"),
        ("max_tokens = 255", "max_tokens"),
        ("max_tokens = 64001", "max_tokens"),
        ("max_tokens = -5", "max_tokens"),
        ("max_tool_rounds = 0", "max_tool_rounds"),
        ("max_tool_rounds = 26", "max_tool_rounds"),
        ("max_tool_rounds = 9999999999999", "max_tool_rounds"),
    ] {
        let loaded = mychess_app::load_preferences(&format!("[assistant]\n{text}\n"));
        let p = &loaded.prefs.assistant;
        assert!((256..=64_000).contains(&p.max_tokens), "{text}: {p:?}");
        assert!((1..=25).contains(&p.max_tool_rounds), "{text}: {p:?}");
        assert!(!loaded.issues.is_empty(), "{text} ({key}) is reported");
    }
    // The edges themselves are kept as they are.
    let loaded =
        mychess_app::load_preferences("[assistant]\nmax_tokens = 256\nmax_tool_rounds = 25\n");
    assert_eq!(loaded.prefs.assistant.max_tokens, 256);
    assert_eq!(loaded.prefs.assistant.max_tool_rounds, 25);
    let loaded =
        mychess_app::load_preferences("[assistant]\nmax_tokens = 64000\nmax_tool_rounds = 1\n");
    assert_eq!(loaded.prefs.assistant.max_tokens, 64_000);
    assert_eq!(loaded.prefs.assistant.max_tool_rounds, 1);
}

#[test]
fn a_missing_preset_uses_ollama_and_keeps_the_other_keys() {
    let loaded = mychess_app::load_preferences(
        "[assistant]\nmodel = \"llama3.2\"\nallow_game_edits = false\neffort = \"high\"\n",
    );
    let p = &loaded.prefs.assistant;
    assert_eq!(p.preset, AssistantPreset::Ollama);
    assert_eq!(p.base_url, "http://localhost:11434");
    assert_eq!(p.model, "llama3.2");
    assert!(!p.allow_game_edits);
    assert_eq!(p.effort, mychess_app::assistant::EffortPref::High);
    assert!(loaded.issues.is_empty(), "{:?}", loaded.issues);
}

#[test]
fn every_preset_survives_a_round_trip_with_changed_values() {
    for preset in AssistantPreset::ALL {
        let mut prefs = AssistantPrefs::for_preset(preset);
        prefs.model = format!("model-{}", preset.as_str());
        // No `/v1`: the Ollama preset would migrate it (D5062).
        "https://example.test/api".clone_into(&mut prefs.base_url);
        prefs.max_tokens = 4096;
        prefs.max_tool_rounds = 3;
        prefs.effort = mychess_app::assistant::EffortPref::Low;
        prefs.server_fallback = false;
        prefs.allow_game_edits = false;
        let mut all = mychess_app::load_preferences("").prefs;
        *all.assistant = prefs.clone();
        let text = mychess_app::render_preferences(&all);
        let again = mychess_app::load_preferences(&text);
        assert_eq!(*again.prefs.assistant, prefs, "{preset:?}\n{text}");
    }
}

#[tokio::test]
async fn the_key_never_reaches_the_preferences_file_or_any_debug_text() {
    let dir = tempfile::tempdir().expect("dir");
    let keys = Arc::new(MemoryStore::new());
    let file = Arc::new(FileStore::secret_at(
        dir.path().join("assistant-openai-key"),
    ));
    let handle =
        AssistantHandle::with_stores(keys.clone(), Some(file.clone()), ClientOptions::default());
    let mut app = AppState::default();
    app.set_assistant_handle(handle);
    app.prefs.online.token_store = TokenStorePref::File;
    drop(update(
        &mut app,
        A::SetPrefs(Box::new(AssistantPrefs::for_preset(
            AssistantPreset::OpenAi,
        )))
        .into(),
    ));
    let message: Message = A::SaveKey(AssistantKey::new("sk-SECRETVALUE-123")).into();
    let shown = format!("{message:?}");
    let effects = update(&mut app, message);
    let effects_shown = format!("{effects:?}");
    for text in [&shown, &effects_shown] {
        assert!(!text.contains("SECRET"), "{text}");
    }
    for effect in effects {
        let answer = perform(effect).await;
        assert!(!format!("{answer:?}").contains("SECRET"));
        let more = update(&mut app, answer);
        assert!(!format!("{more:?}").contains("SECRET"));
    }
    assert_eq!(app.assistant_view().key, KeyState::Present);
    // It went to the file store (chosen), under the slot of the preset.
    let saved = file.load("openai").expect("load").expect("saved");
    assert_eq!(saved.expose(), "sk-SECRETVALUE-123");
    assert!(
        keys.load("openai").expect("load").is_none(),
        "not in the keychain"
    );
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let mode = std::fs::metadata(dir.path().join("assistant-openai-key"))
            .expect("meta")
            .permissions()
            .mode();
        assert_eq!(mode & 0o077, 0, "the key file is private: {mode:o}");
    }
    let text = mychess_app::render_preferences(&app.prefs);
    assert!(!text.contains("SECRET") && text.contains("[assistant]"));
    assert!(!format!("{:?}", app.assistant_view()).contains("SECRET"));
    assert!(!format!("{:?}", app.prefs).contains("SECRET"));
}

// ---------------------------------------------------------------------------
// 7. Keys
// ---------------------------------------------------------------------------

#[tokio::test]
async fn a_local_preset_needs_no_key_and_has_no_key_slot() {
    let mut rig = Rig::new().await;
    let url = rig.fake.base_url();
    rig.prefs(|p| {
        *p = AssistantPrefs::for_preset(AssistantPreset::Ollama);
        p.base_url = url;
        "llama".clone_into(&mut p.model);
    });
    let view = rig.app.assistant_view();
    assert!(view.configured && !view.has_key_slot && !view.key_required);
    // Opening looks for no key, saving or removing one does nothing.
    assert!(update(&mut rig.app, A::SetOpen(true).into()).is_empty());
    assert!(
        update(
            &mut rig.app,
            A::SaveKey(AssistantKey::new("sk-nope")).into()
        )
        .is_empty()
    );
    assert!(update(&mut rig.app, A::RemoveKey.into()).is_empty());
    rig.fake
        .enqueue("POST", "/api/chat", Reply::ollama_text("hi"));
    rig.send("hello").await;
    let sent = rig.fake.requests_for("POST", "/api/chat");
    assert_eq!(sent.len(), 1);
    assert!(sent[0].header("authorization").is_none());
    assert!(rig.keys.load("ollama").expect("load").is_none());
}

#[tokio::test]
async fn an_absent_key_makes_a_remote_preset_not_configured() {
    let mut rig = Rig::new().await;
    let url = rig.fake.base_url();
    rig.prefs(|p| {
        *p = AssistantPrefs::for_preset(AssistantPreset::Anthropic);
        p.base_url = url;
    });
    rig.run(A::SetOpen(true)).await;
    let view = rig.app.assistant_view();
    assert_eq!(view.key, KeyState::Absent);
    assert!(view.key_required && !view.configured);
    rig.send("hi").await;
    assert_eq!(warnings_of(&rig.app), vec![AssistantWarning::NotConfigured]);
    assert!(rig.anthropic_requests().is_empty());
}

#[tokio::test]
async fn a_remote_preset_with_an_unknown_key_ends_idle_with_a_visible_failure() {
    // The panel was never opened: the key state is `Unknown`. D4990: that
    // counts as not configured, so nothing leaves and the user is told.
    let mut rig = Rig::new().await;
    let url = rig.fake.base_url();
    rig.prefs(|p| {
        *p = AssistantPrefs::for_preset(AssistantPreset::Anthropic);
        p.base_url = url;
    });
    rig.fake.fallback(
        "POST",
        MESSAGES,
        Reply::anthropic_error(401, "authentication_error", "no key"),
    );
    rig.send("hi").await;
    assert_eq!(rig.app.assistant_view().status, AssistantStatus::Idle);
    assert!(
        rig.app.assistant_view().error.is_some() || !warnings_of(&rig.app).is_empty(),
        "the failure is shown"
    );
}

#[tokio::test]
async fn an_unknown_key_sends_nothing_and_the_next_send_works_once_present() {
    // D4990.
    let mut rig = Rig::new().await;
    let url = rig.fake.base_url();
    rig.prefs(|p| {
        *p = AssistantPrefs::for_preset(AssistantPreset::Anthropic);
        p.base_url = url;
    });
    rig.keys
        .save(
            "anthropic",
            &Token::new_secret("sk-ant-KEY").expect("token"),
        )
        .expect("save");
    rig.fake
        .fallback("POST", MESSAGES, Reply::anthropic_text("hello"));
    assert_eq!(rig.app.assistant_view().key, KeyState::Unknown);
    assert!(!rig.app.assistant_view().configured);

    // The first send reads the key (an effect) and warns; no request leaves.
    let effects = update(&mut rig.app, A::Send("hi".to_owned()).into());
    assert!(
        effects.iter().any(|e| matches!(e, Effect::Assistant(_))),
        "the key is read"
    );
    assert!(rig.fake.requests().is_empty(), "nothing was requested");
    assert!(warnings_of(&rig.app).contains(&AssistantWarning::NotConfigured));
    let mut queue: VecDeque<Effect> = effects.into();
    while let Some(effect) = queue.pop_front() {
        let answer = perform(effect).await;
        queue.extend(update(&mut rig.app, answer));
    }
    assert!(rig.fake.requests().is_empty(), "still nothing requested");
    assert_eq!(rig.app.assistant_view().key, KeyState::Present);
    assert_eq!(rig.app.assistant_view().status, AssistantStatus::Idle);

    rig.send("hi again").await;
    let sent = rig.anthropic_requests();
    assert_eq!(sent.len(), 1);
    let recorded = rig.fake.requests_for("POST", MESSAGES);
    assert_eq!(recorded[0].header("x-api-key"), Some("sk-ant-KEY"));
}

#[tokio::test]
async fn keys_are_stored_per_preset_and_removed_per_preset() {
    let mut rig = Rig::new().await;
    for (preset, secret) in [
        (AssistantPreset::Anthropic, "sk-ant-1"),
        (AssistantPreset::OpenAi, "sk-oai-2"),
    ] {
        // Run the effects: with the panel open, a changed provider looks
        // for its key.
        rig.run(A::SetPrefs(Box::new(AssistantPrefs::for_preset(preset))))
            .await;
        rig.run(A::SetOpen(true)).await;
        rig.run(A::SaveKey(AssistantKey::new(secret))).await;
        assert_eq!(rig.app.assistant_view().key, KeyState::Present);
    }
    assert_eq!(
        rig.keys
            .load("anthropic")
            .expect("load")
            .expect("key")
            .expose(),
        "sk-ant-1"
    );
    assert_eq!(
        rig.keys
            .load("openai")
            .expect("load")
            .expect("key")
            .expose(),
        "sk-oai-2"
    );
    rig.run(A::RemoveKey).await;
    assert_eq!(rig.app.assistant_view().key, KeyState::Absent);
    assert!(!rig.app.assistant_view().configured);
    assert!(rig.keys.load("openai").expect("load").is_none());
    assert!(rig.keys.load("anthropic").expect("load").is_some());
}

#[tokio::test]
async fn an_invalid_or_empty_key_is_refused_and_keeps_the_state() {
    let mut rig = Rig::new().await;
    rig.prefs(|p| *p = AssistantPrefs::for_preset(AssistantPreset::OpenAi));
    rig.run(A::SetOpen(true)).await;
    assert!(update(&mut rig.app, A::SaveKey(AssistantKey::new("")).into()).is_empty());
    rig.run(A::SaveKey(AssistantKey::new("has a space"))).await;
    assert_eq!(rig.app.assistant_view().key, KeyState::Absent);
    assert!(matches!(
        rig.app.assistant_view().key_error,
        Some(AssistantError::InvalidKey)
    ));
    assert!(!rig.app.assistant_view().key_busy);
    assert!(rig.keys.load("openai").expect("load").is_none());
}

#[tokio::test]
async fn the_key_is_in_no_debug_text_of_the_state_the_view_or_the_requests_log() {
    let mut rig = Rig::anthropic().await;
    rig.fake
        .enqueue("POST", MESSAGES, Reply::anthropic_text("hello"));
    rig.send("hi").await;
    let view = format!("{:?}", rig.app.assistant_view());
    assert!(!view.contains("sk-ant-KEY"), "{view}");
    assert!(!format!("{:?}", rig.handle).contains("sk-ant-KEY"));
    let request = &rig.fake.requests_for("POST", MESSAGES)[0];
    assert_eq!(request.header("x-api-key"), Some("sk-ant-KEY"));
    // The key is a header only: never in the body.
    assert!(!request.body.contains("sk-ant-KEY"));
}

// ---------------------------------------------------------------------------
// 8. Secrets of `mychess-online` (the Lichess names stay the same)
// ---------------------------------------------------------------------------

#[test]
fn secret_shape_boundaries() {
    use mychess_online::Token;
    assert!(Token::new_secret("").is_err());
    assert!(Token::new_secret("a").is_ok());
    assert!(Token::new_secret(&"a".repeat(1024)).is_ok());
    assert!(Token::new_secret(&"a".repeat(1025)).is_err());
    // The length is that of the trimmed text.
    assert!(Token::new_secret(&format!("  {}  ", "a".repeat(1024))).is_ok());
    assert!(Token::new_secret("caf\u{e9}").is_err());
    assert!(Token::new_secret("sk with space").is_err());
    assert!(Token::new_secret("tab\tinside").is_err());
    assert!(Token::new_secret("nul\0byte").is_err());
    assert!(Token::new_secret("line\nbreak").is_err());
    assert_eq!(
        Token::new_secret("  sk-1  ").expect("trimmed").expose(),
        "sk-1"
    );
}

#[test]
fn the_lichess_stores_keep_their_names_and_shape() {
    use mychess_online::Token;
    assert_eq!(FileStore::FILE_NAME, "lichess-token");
    if let Some(store) = FileStore::in_data_dir() {
        assert_eq!(
            store.path().file_name().and_then(|n| n.to_str()),
            Some("lichess-token")
        );
    }
    // The strict shape of Lichess is unchanged: no dashes.
    assert!(Token::new("sk-ant-api03-abc").is_err());
    assert!(Token::new("lip_abcdef0123456789").is_ok());
    // The secret store of a key lands in the file asked for.
    let dir = tempfile::tempdir().expect("dir");
    let path = dir.path().join("assistant-custom-key");
    let store = FileStore::secret_at(&path);
    assert_eq!(store.path(), path);
    let key = Token::new_secret("sk-custom-1").expect("key");
    store.save("custom", &key).expect("save");
    assert_eq!(
        store.load("custom").expect("load").expect("some").expose(),
        "sk-custom-1"
    );
    // A different slot name does not read it.
    assert!(store.load("openai").expect("load").is_none());
}
