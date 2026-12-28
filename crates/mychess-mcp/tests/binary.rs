//! End to end: the real binary over pipes. Every line of `stdout` must be a
//! JSON-RPC message (the protocol owns `stdout`, `.claude/rules/mcp.md`).

use std::io::{BufRead, BufReader, Write};
use std::path::Path;
use std::process::{Child, Command, Stdio};
use std::sync::mpsc::{self, Receiver};
use std::time::{Duration, Instant};

use serde_json::{Value, json};

const BIN: &str = env!("CARGO_BIN_EXE_mychess-mcp");
const WAIT: Duration = Duration::from_secs(20);

/// A command with every per-user folder pointed into `scratch`, so the test
/// never reads the settings of whoever runs it.
fn command(scratch: &Path) -> Command {
    let mut cmd = Command::new(BIN);
    cmd.env("HOME", scratch)
        .env("XDG_CONFIG_HOME", scratch.join("xdg-config"))
        .env("XDG_DATA_HOME", scratch.join("xdg-data"))
        .env("APPDATA", scratch.join("appdata"))
        .env("LOCALAPPDATA", scratch.join("localappdata"))
        .env_remove("MYCHESS_HOME")
        .env_remove("RUST_LOG");
    cmd
}

struct Server {
    child: Child,
    lines: Receiver<String>,
    seen: Vec<String>,
}

impl Server {
    fn start(mut cmd: Command) -> Server {
        let mut child = cmd
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()
            .expect("spawn mychess-mcp");
        let stdout = child.stdout.take().expect("stdout");
        let (tx, lines) = mpsc::channel();
        std::thread::spawn(move || {
            for line in BufReader::new(stdout).lines().map_while(Result::ok) {
                if tx.send(line).is_err() {
                    break;
                }
            }
        });
        Server {
            child,
            lines,
            seen: Vec::new(),
        }
    }

    fn send_raw(&mut self, text: &str) {
        let stdin = self.child.stdin.as_mut().expect("stdin");
        stdin.write_all(text.as_bytes()).expect("write");
        stdin.write_all(b"\n").expect("write");
        stdin.flush().expect("flush");
    }

    fn send(&mut self, message: &Value) {
        self.send_raw(&message.to_string());
    }

    /// Waits for the response with `id`, remembering every line on the way.
    fn response(&mut self, id: i64) -> Value {
        let deadline = Instant::now() + WAIT;
        loop {
            let left = deadline.saturating_duration_since(Instant::now());
            let line = self
                .lines
                .recv_timeout(left)
                .unwrap_or_else(|e| panic!("no response with id {id}: {e}; saw {:?}", self.seen));
            self.seen.push(line.clone());
            if let Ok(value) = serde_json::from_str::<Value>(&line)
                && value.get("id") == Some(&json!(id))
            {
                return value;
            }
        }
    }

    /// Closes stdin, waits for the exit and returns every line seen.
    fn finish(mut self) -> (Vec<String>, std::process::ExitStatus) {
        drop(self.child.stdin.take());
        let deadline = Instant::now() + WAIT;
        let status = loop {
            if let Some(status) = self.child.try_wait().expect("wait") {
                break status;
            }
            assert!(
                Instant::now() < deadline,
                "the server did not exit after EOF"
            );
            std::thread::sleep(Duration::from_millis(20));
        };
        while let Ok(line) = self.lines.recv_timeout(Duration::from_millis(200)) {
            self.seen.push(line);
        }
        (self.seen, status)
    }
}

fn assert_all_json_rpc(lines: &[String]) {
    assert!(!lines.is_empty(), "the server wrote nothing");
    for line in lines {
        let value: Value = serde_json::from_str(line)
            .unwrap_or_else(|e| panic!("stdout line is not JSON ({e}): {line:?}"));
        assert_eq!(value["jsonrpc"], "2.0", "not a JSON-RPC message: {line:?}");
        assert!(
            value.get("method").is_some()
                || value.get("result").is_some()
                || value.get("error").is_some(),
            "not a request, response or notification: {line:?}"
        );
    }
}

fn handshake(server: &mut Server) {
    server.send(&json!({
        "jsonrpc": "2.0", "id": 1, "method": "initialize",
        "params": {
            "protocolVersion": "2025-11-25",
            "capabilities": {},
            "clientInfo": {"name": "binary-test", "version": "0"}
        }
    }));
    let init = server.response(1);
    assert!(init["result"]["instructions"].is_string(), "{init}");
    server.send(&json!({"jsonrpc": "2.0", "method": "notifications/initialized"}));
}

#[test]
fn stdout_carries_only_json_rpc() {
    let scratch = tempfile::tempdir().expect("tempdir");
    let home = scratch.path().join("home");
    std::fs::create_dir_all(&home).expect("mkdir");
    let mut cmd = command(scratch.path());
    cmd.arg("--home").arg(&home);
    let mut server = Server::start(cmd);
    handshake(&mut server);

    server.send(&json!({"jsonrpc": "2.0", "id": 2, "method": "tools/list"}));
    let list = server.response(2);
    assert_eq!(list["result"]["tools"].as_array().expect("tools").len(), 28);

    server.send(&json!({
        "jsonrpc": "2.0", "id": 3, "method": "tools/call",
        "params": {"name": "position_describe", "arguments": {"detail": "full"}}
    }));
    let call = server.response(3);
    assert_eq!(call["result"]["isError"], false, "{call}");
    assert_eq!(call["result"]["structuredContent"]["status"], "ongoing");

    server.send(&json!({
        "jsonrpc": "2.0", "id": 4, "method": "tools/call",
        "params": {"name": "moves_validate", "arguments": {"moves": ["e4", "e5", "Qh5", "Nc6"]}}
    }));
    let call = server.response(4);
    assert_eq!(call["result"]["structuredContent"]["valid"], true);

    let (lines, status) = server.finish();
    assert_all_json_rpc(&lines);
    assert!(status.success(), "{status:?}");
}

#[test]
fn garbage_input_and_a_missing_folder_still_keep_stdout_clean() {
    let scratch = tempfile::tempdir().expect("tempdir");
    let mut cmd = command(scratch.path());
    cmd.arg("--home")
        .arg(scratch.path().join("does-not-exist"))
        .arg("--allow-dir")
        .arg(scratch.path().join("neither-this"));
    let mut server = Server::start(cmd);
    server.send_raw("this is not json");
    server.send_raw("{\"jsonrpc\":\"2.0\",\"id\":7,\"method\":\"no/such/method\"}");
    let reply = server.response(7);
    assert!(reply.get("error").is_some(), "{reply}");
    handshake(&mut server);
    server.send(&json!({
        "jsonrpc": "2.0", "id": 8, "method": "tools/call",
        "params": {"name": "moves_validate", "arguments": {"moves": ["d4"]}}
    }));
    assert_eq!(
        server.response(8)["result"]["structuredContent"]["valid"],
        true
    );
    let (lines, _) = server.finish();
    assert_all_json_rpc(&lines);
}

#[test]
fn the_log_file_receives_one_line_per_call_and_stdout_stays_clean() {
    let scratch = tempfile::tempdir().expect("tempdir");
    let log = scratch.path().join("logs").join("mcp.log");
    let mut cmd = command(scratch.path());
    cmd.arg("--home")
        .arg(scratch.path())
        .arg("--log-file")
        .arg(&log);
    let mut server = Server::start(cmd);
    handshake(&mut server);
    server.send(&json!({
        "jsonrpc": "2.0", "id": 2, "method": "tools/call",
        "params": {"name": "moves_validate", "arguments": {"moves": ["e4"]}}
    }));
    server.response(2);
    let (lines, _) = server.finish();
    assert_all_json_rpc(&lines);
    let text = std::fs::read_to_string(&log).expect("log file");
    assert!(
        text.contains("tool call") && text.contains("moves_validate"),
        "{text}"
    );
}

#[test]
fn check_exits_one_when_the_folder_is_missing_and_zero_when_it_is_fine() {
    let scratch = tempfile::tempdir().expect("tempdir");
    let missing = command(scratch.path())
        .arg("--check")
        .arg("--home")
        .arg(scratch.path().join("nowhere"))
        .output()
        .expect("run");
    assert_eq!(missing.status.code(), Some(1));
    let text = String::from_utf8_lossy(&missing.stdout);
    assert!(
        text.contains("DOES NOT EXIST") && text.contains("PROBLEMS FOUND"),
        "{text}"
    );

    std::fs::create_dir_all(
        scratch
            .path()
            .join("home")
            .join("MyChess")
            .join("Databases"),
    )
    .expect("mkdir");
    let fine = command(scratch.path())
        .arg("--check")
        .arg("--home")
        .arg(scratch.path().join("home"))
        .output()
        .expect("run");
    let text = String::from_utf8_lossy(&fine.stdout);
    assert_eq!(fine.status.code(), Some(0), "{text}");
    assert!(text.contains("Result: OK"), "{text}");
    assert!(text.contains("position_describe"), "{text}");
}

#[test]
fn a_wrong_option_fails_without_touching_stdout() {
    let scratch = tempfile::tempdir().expect("tempdir");
    let out = command(scratch.path())
        .arg("--toolsets")
        .arg("bogus")
        .output()
        .expect("run");
    assert_eq!(out.status.code(), Some(2));
    assert!(
        out.stdout.is_empty(),
        "{:?}",
        String::from_utf8_lossy(&out.stdout)
    );
}

// ---------------------------------------------------------------------------
// The `opening_study` flow, end to end on the real binary (spec M10-1,
// acceptance: "the `opening_study` flow produces a study that opens in
// MyChess, with no illegal move and every evaluation with provenance").
// ---------------------------------------------------------------------------

/// The Najdorf, the line the flow is walked on.
const NAJDORF: [&str; 10] = [
    "e4", "c5", "Nf3", "d6", "d4", "cxd4", "Nxd4", "Nf6", "Nc3", "a6",
];

/// Two games of the base the flow explores, so `opening_explore` has
/// something to answer and `best_games` a game to name.
const GAMES: &str = "\
[Event \"Test\"]
[Site \"?\"]
[Date \"2020.01.01\"]
[Round \"1\"]
[White \"Alpha, A\"]
[Black \"Beta, B\"]
[Result \"1-0\"]
[WhiteElo \"2700\"]
[BlackElo \"2650\"]

1. e4 c5 2. Nf3 d6 3. d4 cxd4 4. Nxd4 Nf6 5. Nc3 a6 6. Be3 e5 7. Nb3 Be6 1-0

[Event \"Test\"]
[Site \"?\"]
[Date \"2020.01.02\"]
[Round \"2\"]
[White \"Gamma, G\"]
[Black \"Delta, D\"]
[Result \"0-1\"]
[WhiteElo \"2600\"]
[BlackElo \"2680\"]

1. e4 c5 2. Nf3 d6 3. d4 cxd4 4. Nxd4 Nf6 5. Nc3 a6 6. Bg5 e6 7. f4 Be7 0-1
";

/// The `mychess-fake-engine` binary next to this test executable, when it was
/// built (`cargo build -p mychess-engine --features testing`;
/// `cargo test --workspace` builds it too). With `MYCHESS_REQUIRE_FAKE_ENGINE`
/// set (`cargo xtask test` does) a missing binary fails instead of skipping.
fn fake_engine() -> Option<std::path::PathBuf> {
    let exe = std::env::current_exe().ok()?;
    let name = format!("mychess-fake-engine{}", std::env::consts::EXE_SUFFIX);
    let path = exe.parent()?.parent()?.join(name);
    let found = path.is_file().then_some(path);
    assert!(
        found.is_some() || std::env::var_os("MYCHESS_REQUIRE_FAKE_ENGINE").is_none(),
        "mychess-fake-engine is not built"
    );
    found
}

/// A MyChess folder with the base to explore and the fake engine under
/// `Engine/`, named after a known engine so the server finds it as a bundled
/// one (no executable path ever comes from the client).
fn home_for_the_flow(scratch: &Path, engine: &Path) -> std::path::PathBuf {
    let home = scratch.join("home");
    let root = home.join("MyChess");
    std::fs::create_dir_all(root.join("Databases")).expect("mkdir");
    std::fs::write(root.join("Databases").join("najdorf.pgn"), GAMES).expect("write pgn");
    let engines = root.join("Engine");
    std::fs::create_dir_all(&engines).expect("mkdir");
    let name = format!("stockfish{}", std::env::consts::EXE_SUFFIX);
    std::fs::copy(engine, engines.join(name)).expect("copy the fake engine");
    home
}

/// Calls a tool and returns the whole `result`, failing with the text of the
/// answer when the tool reported an error.
fn call_tool(server: &mut Server, id: i64, tool: &str, arguments: &Value) -> Value {
    server.send(&json!({
        "jsonrpc": "2.0", "id": id, "method": "tools/call",
        "params": {"name": tool, "arguments": arguments}
    }));
    let answer = server.response(id);
    let result = answer.get("result").unwrap_or_else(|| {
        panic!("{tool} answered no result: {answer}");
    });
    assert_ne!(
        result["isError"],
        json!(true),
        "{tool} failed: {}",
        result["content"]
    );
    result.clone()
}

fn revision_of(result: &Value) -> String {
    let revision = result["structuredContent"]["revision"]
        .as_str()
        .unwrap_or_else(|| panic!("no revision: {result}"));
    assert_eq!(revision.len(), 16, "FNV-1a in hex (D4713)");
    revision.to_owned()
}

/// Every `[%eval ...]` of the PGN carries the engine and the depth right
/// after it, as `docs/formatos/estudo-mychess.md` requires (D4723, D4806).
fn assert_every_eval_has_provenance(pgn: &str, engine: &str) {
    let marks = pgn.matches("[%eval ").count();
    assert!(marks > 0, "no evaluation was written: {pgn}");
    for (nth, piece) in pgn.split("[%eval ").skip(1).enumerate() {
        let comment = piece
            .split_once('}')
            .unwrap_or_else(|| panic!("evaluation {nth} is not inside a comment: {pgn}"))
            .0;
        let after = comment
            .split_once(']')
            .unwrap_or_else(|| panic!("evaluation {nth} has no closing bracket: {pgn}"))
            .1
            .trim();
        assert!(
            after.starts_with(engine) && after.contains(", depth ") && after.ends_with('.'),
            "evaluation {nth} has no provenance: {after:?} in {pgn}"
        );
    }
}

#[test]
#[allow(clippy::too_many_lines)] // one authoring flow, step by step, in order
fn the_opening_study_flow_writes_a_study_with_every_evaluation_sourced() {
    let Some(engine) = fake_engine() else {
        eprintln!("mychess-fake-engine not built: skipping");
        return;
    };
    let scratch = tempfile::tempdir().expect("tempdir");
    let home = home_for_the_flow(scratch.path(), &engine);
    let mut cmd = command(scratch.path());
    cmd.arg("--home").arg(&home);
    let mut server = Server::start(cmd);
    handshake(&mut server);

    // The engine of the folder is offered by name alone.
    let engines = call_tool(&mut server, 10, "engine_list", &json!({}));
    assert_eq!(
        engines["structuredContent"]["engines"][0]["name"], "stockfish",
        "{engines}"
    );

    // Step 1: the line is legal before anything is written.
    let checked = call_tool(
        &mut server,
        11,
        "moves_validate",
        &json!({"moves": NAJDORF.to_vec()}),
    );
    assert_eq!(
        checked["structuredContent"]["valid"], true,
        "the line was refused: {checked}"
    );

    // Step 2: the study.
    let created = call_tool(
        &mut server,
        12,
        "study_create",
        &json!({"name": "Najdorf", "language": "en"}),
    );
    let study_id = created["structuredContent"]["study_id"]
        .as_str()
        .expect("study_id")
        .to_owned();
    assert_eq!(study_id, "najdorf");
    let revision = revision_of(&created);

    // Step 3: what is actually played at the key position of the base.
    let tree = call_tool(
        &mut server,
        13,
        "opening_explore",
        &json!({"base": "najdorf", "moves": NAJDORF.to_vec(), "best_games": 2}),
    );
    let tree = &tree["structuredContent"];
    assert_eq!(tree["total"]["games"], 2, "{tree}");
    let played: Vec<&str> = tree["moves"]
        .as_array()
        .expect("moves")
        .iter()
        .map(|row| row["san"].as_str().expect("san"))
        .collect();
    assert!(played.contains(&"Be3") && played.contains(&"Bg5"), "{tree}");

    // Step 4: a chapter for the line, with the move the base plays most.
    let chapter = call_tool(
        &mut server,
        14,
        "chapter_create",
        &json!({
            "study_id": study_id,
            "name": "6.Be3 English attack",
            "expected_revision": revision,
            "from": {"moves": NAJDORF.to_vec()},
        }),
    );
    assert_eq!(chapter["structuredContent"]["chapter"], 1);
    let revision = revision_of(&chapter);
    let added = call_tool(
        &mut server,
        15,
        "chapter_add_moves",
        &json!({
            "study_id": study_id,
            "chapter": 1,
            "after": NAJDORF.to_vec(),
            "moves": ["Be3", "e5"],
            "as": "mainline",
            "expected_revision": revision,
        }),
    );
    assert_eq!(added["structuredContent"]["created"], 2, "{added}");
    let revision = revision_of(&added);

    // Step 5: the engine on the critical position, written in with `insert`,
    // so the evaluation and the engine's name go in together.
    let analysis = call_tool(
        &mut server,
        16,
        "engine_analyze",
        &json!({
            "engine": "stockfish",
            "node": {"study_id": study_id, "chapter": 1, "path": NAJDORF.to_vec()},
            "depth": 4,
            "multipv": 1,
            "insert": {"max_plies": 4, "expected_revision": revision},
        }),
    );
    let analysis = &analysis["structuredContent"];
    let engine_name = analysis["engine"]["name"]
        .as_str()
        .expect("the engine names itself")
        .to_owned();
    let inserted = &analysis["inserted"];
    assert!(!inserted.is_null(), "nothing was inserted: {analysis}");
    assert_eq!(inserted["paths"].as_array().expect("paths").len(), 1);
    let revision = inserted["revision"]
        .as_str()
        .expect("the insert answers the new revision")
        .to_owned();

    // Step 6: the plans come from the tool, not from memory.
    let described = call_tool(
        &mut server,
        17,
        "position_describe",
        &json!({
            "node": {"study_id": study_id, "chapter": 1, "path": NAJDORF.to_vec()},
            "detail": "full",
        }),
    );
    assert_eq!(described["structuredContent"]["status"], "ongoing");
    assert!(
        described["structuredContent"]["pawn_structure"].is_object()
            || described["structuredContent"]
                .as_object()
                .is_some_and(|o| o.len() > 3),
        "a full description is more than the status: {described}"
    );

    // Step 8: the prose, with the arrow as a field of its own.
    let annotated = call_tool(
        &mut server,
        18,
        "chapter_annotate",
        &json!({
            "study_id": study_id,
            "chapter": 1,
            "expected_revision": revision,
            "annotations": [{
                "path": NAJDORF.to_vec(),
                "comment": "White plays Be3 and castles long.",
                "nags": ["!"],
                "arrows": [{"from": "c1", "to": "e3", "color": "green"}],
            }],
        }),
    );
    drop(revision_of(&annotated));

    // Step 9: the study read back, from the protocol and from the file.
    let got = call_tool(
        &mut server,
        19,
        "study_get",
        &json!({"study_id": study_id, "chapter": 1}),
    );
    let tree = got["structuredContent"].to_string();
    assert!(
        tree.contains("White plays Be3 and castles long."),
        "the comment is not in the tree: {tree}"
    );
    assert!(
        !tree.contains("[%cal") && !tree.contains("[%eval"),
        "marks never go back as comment text: {tree}"
    );

    let (lines, status) = server.finish();
    assert_all_json_rpc(&lines);
    assert!(status.success(), "{status:?}");

    // The file a MyChess window would open: the line, the prose, the arrow,
    // and an evaluation that says where it came from.
    let pgn = std::fs::read_to_string(home.join("MyChess").join("Studies").join("najdorf.pgn"))
        .expect("the study is on disk");
    assert!(!pgn.contains('\r'), "LF endings only");
    // The export wraps at 80 columns, so the text is read without the breaks.
    let flat = pgn.split_whitespace().collect::<Vec<_>>().join(" ");
    assert!(
        flat.contains("1. e4 c5 2. Nf3 d6 3. d4 cxd4 4. Nxd4 Nf6 5. Nc3 a6"),
        "{pgn}"
    );
    assert!(
        flat.contains("6. Be3") && flat.contains("6... e5"),
        "the chapter's own line is not the main line: {pgn}"
    );
    assert!(
        flat.contains("White plays Be3 and castles long."),
        "the prose is not there: {pgn}"
    );
    assert!(
        flat.contains("[%cal Gc1e3]"),
        "the arrow is not there: {pgn}"
    );
    assert_every_eval_has_provenance(&flat, &engine_name);
}
