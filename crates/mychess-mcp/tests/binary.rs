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
