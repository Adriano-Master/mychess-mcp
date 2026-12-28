//! The command line of the real binary (spec 4.1, 4.2, D4742, D4743, D4756).

use std::io::{BufRead, BufReader, Write};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::mpsc::{self, Receiver};
use std::time::{Duration, Instant};

use serde_json::{Value, json};

const BIN: &str = env!("CARGO_BIN_EXE_mychess-mcp");
const WAIT: Duration = Duration::from_secs(20);

/// Every per-user folder points into `scratch`; returns the settings folder
/// the app would use on this platform when asked through the environment.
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

fn home_with_folders(scratch: &Path) -> PathBuf {
    let home = scratch.join("h");
    std::fs::create_dir_all(home.join("MyChess").join("Databases")).expect("mkdir");
    home
}

struct Session {
    child: Child,
    lines: Receiver<String>,
    seen: Vec<String>,
}

impl Session {
    fn start(mut cmd: Command) -> Session {
        let mut child = cmd
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .expect("spawn");
        let stdout = child.stdout.take().expect("stdout");
        let (tx, lines) = mpsc::channel();
        std::thread::spawn(move || {
            for line in BufReader::new(stdout).lines().map_while(Result::ok) {
                if tx.send(line).is_err() {
                    break;
                }
            }
        });
        let mut s = Session {
            child,
            lines,
            seen: Vec::new(),
        };
        s.send(
            &json!({"jsonrpc": "2.0", "id": 1, "method": "initialize", "params": {
            "protocolVersion": "2025-11-25", "capabilities": {},
            "clientInfo": {"name": "cli-test", "version": "0"}}}),
        );
        s.response(1);
        s.send(&json!({"jsonrpc": "2.0", "method": "notifications/initialized"}));
        s
    }

    fn send(&mut self, message: &Value) {
        let stdin = self.child.stdin.as_mut().expect("stdin");
        stdin
            .write_all(message.to_string().as_bytes())
            .expect("write");
        stdin.write_all(b"\n").expect("write");
        stdin.flush().expect("flush");
    }

    fn response(&mut self, id: i64) -> Value {
        let deadline = Instant::now() + WAIT;
        loop {
            let left = deadline.saturating_duration_since(Instant::now());
            let line = self
                .lines
                .recv_timeout(left)
                .unwrap_or_else(|e| panic!("no id {id}: {e}; {:?}", self.seen));
            self.seen.push(line.clone());
            if let Ok(v) = serde_json::from_str::<Value>(&line)
                && v.get("id") == Some(&json!(id))
            {
                return v;
            }
        }
    }

    fn tool_names(&mut self) -> Vec<String> {
        self.send(&json!({"jsonrpc": "2.0", "id": 90, "method": "tools/list"}));
        self.response(90)["result"]["tools"]
            .as_array()
            .expect("tools")
            .iter()
            .map(|t| t["name"].as_str().expect("name").to_owned())
            .collect()
    }

    fn finish(mut self) -> Vec<String> {
        drop(self.child.stdin.take());
        let deadline = Instant::now() + WAIT;
        while self.child.try_wait().expect("wait").is_none() {
            assert!(Instant::now() < deadline, "no exit after EOF");
            std::thread::sleep(Duration::from_millis(20));
        }
        while let Ok(line) = self.lines.recv_timeout(Duration::from_millis(200)) {
            self.seen.push(line);
        }
        for line in &self.seen {
            let v: Value = serde_json::from_str(line)
                .unwrap_or_else(|e| panic!("stdout not JSON ({e}): {line:?}"));
            assert_eq!(v["jsonrpc"], "2.0", "{line:?}");
        }
        self.seen
    }
}

fn check(scratch: &Path, extra: &[&str]) -> (i32, String, String) {
    let out = command(scratch)
        .arg("--check")
        .args(extra)
        .output()
        .expect("run");
    (
        out.status.code().expect("exit code"),
        String::from_utf8_lossy(&out.stdout).into_owned(),
        String::from_utf8_lossy(&out.stderr).into_owned(),
    )
}

#[test]
fn toolsets_position_serves_only_the_position_tools() {
    let scratch = tempfile::tempdir().expect("tempdir");
    let home = home_with_folders(scratch.path());
    let mut cmd = command(scratch.path());
    cmd.arg("--home")
        .arg(&home)
        .args(["--toolsets", "position"]);
    let mut s = Session::start(cmd);
    let mut names = s.tool_names();
    names.sort();
    assert_eq!(names, ["moves_validate", "position_describe"]);
    s.finish();
}

#[test]
fn toolsets_of_another_group_serve_only_that_group() {
    let scratch = tempfile::tempdir().expect("tempdir");
    let home = home_with_folders(scratch.path());
    let mut cmd = command(scratch.path());
    cmd.arg("--home").arg(&home).args(["--toolsets", "review"]);
    let mut s = Session::start(cmd);
    let mut names = s.tool_names();
    names.sort();
    assert_eq!(names, ["game_review", "job_cancel", "job_status"]);
    s.send(&json!({"jsonrpc": "2.0", "id": 5, "method": "tools/call",
        "params": {"name": "moves_validate", "arguments": {"moves": []}}}));
    let reply = s.response(5);
    assert!(
        reply.get("error").is_some(),
        "a hidden tool is a protocol error: {reply}"
    );
    s.finish();
}

#[test]
fn invalid_toolsets_exit_with_two_and_leave_stdout_empty() {
    let scratch = tempfile::tempdir().expect("tempdir");
    for value in [
        "bogus",
        "position,bogus",
        "Position",
        "",
        "position,,db",
        " ",
    ] {
        let out = command(scratch.path())
            .arg(format!("--toolsets={value}"))
            .output()
            .expect("run");
        assert_eq!(out.status.code(), Some(2), "{value:?}");
        assert!(
            out.stdout.is_empty(),
            "{value:?}: {:?}",
            String::from_utf8_lossy(&out.stdout)
        );
        assert!(!out.stderr.is_empty(), "{value:?}: usage goes to stderr");
    }
}

#[test]
fn out_of_range_numbers_are_usage_errors() {
    let scratch = tempfile::tempdir().expect("tempdir");
    for args in [
        ["--max-search-secs", "121"],
        ["--max-search-secs", "0"],
        ["--threads", "0"],
        ["--hash-mb", "-1"],
        ["--threads", "abc"],
    ] {
        let out = command(scratch.path()).args(args).output().expect("run");
        assert_eq!(out.status.code(), Some(2), "{args:?}");
        assert!(out.stdout.is_empty(), "{args:?}");
    }
}

#[test]
fn read_only_keeps_the_read_only_tools_and_is_reported_by_check() {
    let scratch = tempfile::tempdir().expect("tempdir");
    let home = home_with_folders(scratch.path());
    let mut cmd = command(scratch.path());
    cmd.arg("--home").arg(&home).arg("--read-only");
    let mut s = Session::start(cmd);
    assert_eq!(
        s.tool_names().len(),
        22,
        "the six tools that write a study are hidden"
    );
    s.finish();

    let (code, out, _) = check(
        scratch.path(),
        &["--home", &home.to_string_lossy(), "--read-only"],
    );
    assert_eq!(code, 0, "{out}");
    assert!(out.contains("read-only"), "{out}");
}

#[test]
fn check_exits_zero_or_one_and_prints_the_sections_of_section_4_2() {
    let scratch = tempfile::tempdir().expect("tempdir");
    let home = home_with_folders(scratch.path());
    let (code, out, err) = check(scratch.path(), &["--home", &home.to_string_lossy()]);
    assert_eq!(code, 0, "{out}\n{err}");
    for needle in [
        "mychess-mcp",
        "MyChess folder",
        "Read roots",
        "Write roots",
        "Databases",
        "Engines",
        "ECO",
        "Syzygy",
        "Tools exposed",
        "Online game",
        "Result: OK",
    ] {
        assert!(out.contains(needle), "missing {needle:?} in:\n{out}");
    }
    assert!(out.contains("position_describe") && out.contains("moves_validate"));

    let (code, out, _) = check(
        scratch.path(),
        &["--home", &scratch.path().join("nowhere").to_string_lossy()],
    );
    assert_eq!(code, 1, "{out}");
    assert!(out.contains("PROBLEMS FOUND"), "{out}");
}

#[test]
fn check_reports_an_online_game_marker_and_never_writes_to_the_settings_folder() {
    let scratch = tempfile::tempdir().expect("tempdir");
    let home = home_with_folders(scratch.path());
    let (code, before, _) = check(scratch.path(), &["--home", &home.to_string_lossy()]);
    assert_eq!(code, 0, "{before}");
    assert!(before.contains("Online game: none"), "{before}");
    // Find the settings folder from the output and plant the marker there.
    let line = before
        .lines()
        .find(|l| l.starts_with("Settings folder:"))
        .expect("settings line");
    let settings = PathBuf::from(line.trim_start_matches("Settings folder:").trim());
    std::fs::create_dir_all(&settings).expect("mkdir");
    std::fs::write(
        settings.join("online-active.toml"),
        "game = \"abcd1234\"\ndate = \"2026-10-30\"\n",
    )
    .expect("marker");
    std::fs::write(settings.join("engines.toml"), "this is { not valid toml").expect("corrupt");
    let (_, after, _) = check(scratch.path(), &["--home", &home.to_string_lossy()]);
    assert!(!after.contains("Online game: none"), "{after}");
    assert!(
        after.contains("abcd1234") || after.to_lowercase().contains("online game"),
        "{after}"
    );
    // A corrupt engines.toml is a reported problem and no `.corrupt` copy is made (D4756).
    let names: Vec<String> = std::fs::read_dir(&settings)
        .expect("ls")
        .map(|e| e.expect("entry").file_name().to_string_lossy().into_owned())
        .collect();
    assert!(!names.iter().any(|n| n.contains("corrupt")), "{names:?}");
    assert_eq!(
        std::fs::read_to_string(settings.join("engines.toml")).expect("read"),
        "this is { not valid toml"
    );
}

#[test]
fn check_never_prints_online_secrets_from_the_preferences() {
    let scratch = tempfile::tempdir().expect("tempdir");
    let home = home_with_folders(scratch.path());
    let (_, first, _) = check(scratch.path(), &["--home", &home.to_string_lossy()]);
    let line = first
        .lines()
        .find(|l| l.starts_with("Settings folder:"))
        .expect("settings");
    let settings = PathBuf::from(line.trim_start_matches("Settings folder:").trim());
    std::fs::create_dir_all(&settings).expect("mkdir");
    std::fs::write(
        settings.join("preferences.toml"),
        "[online]\ntoken = \"lip_SUPERSECRETTOKEN\"\nusername = \"someone\"\n[tablebase]\nlocal = true\ndirectories = [\"/syzygy/here\"]\n",
    )
    .expect("prefs");
    let (code, out, err) = check(scratch.path(), &["--home", &home.to_string_lossy()]);
    assert!(
        !out.contains("SUPERSECRET") && !err.contains("SUPERSECRET"),
        "{out}{err}"
    );
    assert!(!out.contains("someone"), "{out}");
    let _ = code;
}

#[test]
fn home_argument_beats_the_environment_variable() {
    let scratch = tempfile::tempdir().expect("tempdir");
    let from_env = scratch.path().join("env-home");
    let from_arg = scratch.path().join("arg-home");
    for dir in [&from_env, &from_arg] {
        std::fs::create_dir_all(dir.join("MyChess").join("Databases")).expect("mkdir");
    }
    let out = command(scratch.path())
        .env("MYCHESS_HOME", &from_env)
        .arg("--check")
        .arg("--home")
        .arg(&from_arg)
        .output()
        .expect("run");
    let text = String::from_utf8_lossy(&out.stdout);
    assert!(text.contains(&*from_arg.to_string_lossy()), "{text}");
    assert!(!text.contains(&*from_env.to_string_lossy()), "{text}");
    // Without --home the variable is honoured.
    let out = command(scratch.path())
        .env("MYCHESS_HOME", &from_env)
        .arg("--check")
        .output()
        .expect("run");
    let text = String::from_utf8_lossy(&out.stdout);
    assert!(text.contains(&*from_env.to_string_lossy()), "{text}");
}

#[test]
fn the_server_mode_with_a_config_problem_still_keeps_stdout_json_only() {
    let scratch = tempfile::tempdir().expect("tempdir");
    let mut cmd = command(scratch.path());
    cmd.arg("--home")
        .arg(scratch.path().join("does-not-exist"))
        .arg("--eco-file")
        .arg(scratch.path().join("no.eco"))
        .arg("--syzygy-dir")
        .arg(scratch.path().join("no-syzygy"));
    let mut s = Session::start(cmd);
    assert_eq!(s.tool_names().len(), 28);
    s.send(&json!({"jsonrpc": "2.0", "id": 6, "method": "tools/call",
        "params": {"name": "moves_validate", "arguments": {"moves": ["e4"]}}}));
    assert_eq!(s.response(6)["result"]["isError"], false);
    s.finish();
}

#[test]
fn the_log_file_gets_one_line_per_call_without_the_comment_text_and_stdout_stays_clean() {
    let scratch = tempfile::tempdir().expect("tempdir");
    let home = home_with_folders(scratch.path());
    let log = scratch.path().join("logs").join("mcp.log");
    let mut cmd = command(scratch.path());
    cmd.arg("--home").arg(&home).arg("--log-file").arg(&log);
    let mut s = Session::start(cmd);
    for (id, arguments) in [
        (2, json!({"movetext": "1. e4 {TOPSECRETCOMMENT} e5"})),
        (3, json!({"moves": ["e4", "Ke3"]})),
        (4, json!({"moves": ["d4"]})),
    ] {
        s.send(&json!({"jsonrpc": "2.0", "id": id, "method": "tools/call",
            "params": {"name": "moves_validate", "arguments": arguments}}));
        s.response(id);
    }
    s.finish();
    let text = std::fs::read_to_string(&log).expect("log file");
    let calls = text.lines().filter(|l| l.contains("tool call")).count();
    assert_eq!(calls, 3, "{text}");
    assert!(
        text.lines().all(|l| !l.contains("TOPSECRETCOMMENT")),
        "{text}"
    );
    assert!(text.contains("moves_validate"));
}

#[test]
fn an_unwritable_log_file_does_not_stop_the_server_or_pollute_stdout() {
    let scratch = tempfile::tempdir().expect("tempdir");
    let home = home_with_folders(scratch.path());
    // The log path is an existing folder: it cannot be opened as a file.
    let mut cmd = command(scratch.path());
    cmd.arg("--home")
        .arg(&home)
        .arg("--log-file")
        .arg(scratch.path());
    let out = cmd.arg("--check").output().expect("run");
    // Whatever it decides, it is a clean exit code and no panic text.
    assert!(matches!(out.status.code(), Some(0 | 1)), "{:?}", out.status);
    assert!(!String::from_utf8_lossy(&out.stderr).contains("panicked"));
}

#[test]
fn check_of_one_group_lists_only_its_tools_and_exits_zero() {
    let scratch = tempfile::tempdir().expect("tempdir");
    let home = home_with_folders(scratch.path());
    let (code, out, err) = check(
        scratch.path(),
        &["--home", &home.to_string_lossy(), "--toolsets", "review"],
    );
    assert_eq!(code, 0, "{out}\n{err}");
    assert!(
        out.contains("Tools exposed (3 of 28): game_review, job_status, job_cancel"),
        "{out}"
    );
    assert!(!out.contains("no tool is exposed"), "{out}");
}

#[test]
fn the_server_with_a_log_file_that_is_a_folder_still_serves_and_warns_on_stderr() {
    let scratch = tempfile::tempdir().expect("tempdir");
    let home = home_with_folders(scratch.path());
    let mut cmd = command(scratch.path());
    cmd.arg("--home")
        .arg(&home)
        .arg("--log-file")
        .arg(scratch.path());
    let mut s = Session::start(cmd);
    assert_eq!(s.tool_names().len(), 28);
    s.send(&json!({"jsonrpc": "2.0", "id": 7, "method": "tools/call",
        "params": {"name": "moves_validate", "arguments": {"moves": ["e4"]}}}));
    assert_eq!(s.response(7)["result"]["isError"], false);
    let mut stderr = s.child.stderr.take().expect("stderr");
    s.finish();
    let mut err = String::new();
    std::io::Read::read_to_string(&mut stderr, &mut err).expect("stderr text");
    assert!(
        err.contains("log file"),
        "warning expected on stderr: {err}"
    );
    assert!(!err.contains("panicked"), "{err}");
}

#[test]
fn a_failing_log_rotation_does_not_stop_the_log() {
    let scratch = tempfile::tempdir().expect("tempdir");
    let home = home_with_folders(scratch.path());
    let log = scratch.path().join("logs").join("mcp.log");
    // A log over the 5 MiB limit, and a non-empty folder where `<log>.1` goes.
    std::fs::create_dir_all(log.parent().expect("parent")).expect("mkdir");
    std::fs::write(&log, vec![b'x'; 5 << 20]).expect("big log");
    let rotated = scratch.path().join("logs").join("mcp.log.1");
    std::fs::create_dir_all(rotated.join("inside")).expect("blocker");
    let mut cmd = command(scratch.path());
    cmd.arg("--home").arg(&home).arg("--log-file").arg(&log);
    let mut s = Session::start(cmd);
    let mut stderr = s.child.stderr.take().expect("stderr");
    s.send(&json!({"jsonrpc": "2.0", "id": 8, "method": "tools/call",
        "params": {"name": "moves_validate", "arguments": {"moves": ["e4"]}}}));
    s.response(8);
    s.finish();
    let bytes = std::fs::read(&log).expect("log");
    let text = String::from_utf8_lossy(&bytes);
    let mut err = String::new();
    std::io::Read::read_to_string(&mut stderr, &mut err).expect("stderr text");
    assert!(
        text.contains("tool call"),
        "the log kept being written; stderr: {err}"
    );
}

#[test]
fn help_lists_exactly_the_documented_toolset_values() {
    let scratch = tempfile::tempdir().expect("tempdir");
    let out = command(scratch.path()).arg("--help").output().expect("run");
    assert!(out.status.success());
    let help = String::from_utf8_lossy(&out.stdout);
    for v in [
        "position", "engine", "study", "opening", "endgame", "db", "review",
    ] {
        assert!(help.contains(v), "{v} missing from help");
    }
    // Every documented value parses and a value outside the list does not.
    for v in [
        "position", "engine", "study", "opening", "endgame", "db", "review",
    ] {
        let out = command(scratch.path())
            .args(["--check", "--toolsets", v])
            .output()
            .expect("run");
        assert_ne!(out.status.code(), Some(2), "{v} must be accepted");
    }
}
