#![allow(
    clippy::assert_is_empty,
    clippy::too_many_lines,
    clippy::needless_pass_by_value // test helper signatures take their arguments by value
)]
//! Contract tests of the engine tools (spec M10-3 section 11, D5000-D5004 and
//! D5013-D5019; spec M10-1 6.5), the gaps the first suite left: limits before
//! any start, score signs, PV conversion, partial answers, cancellation and
//! the pool. Engines are played by hand (`ManualEngine`) or scripted; no real
//! process, and the clock of `tokio` is paused.

use std::collections::VecDeque;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::Duration;

use mychess_app::llm_tools::{
    AllowedEngine, CallError, EngineLimits, EnginePool, ErrorCode, ToolContext, ToolOutput,
    call_async,
};
use mychess_engine::testing::{ManualEngine, ScriptedEngine};
use mychess_engine::{EngineConfig, OptionValue};
use serde_json::{Value, json};

const BLACK_FEN: &str = "rnbqkbnr/pppppppp/8/8/4P3/8/PPPP1PPP/RNBQKBNR b KQkq - 0 1";

// ---------------------------------------------------------------------------
// A hand-played engine
// ---------------------------------------------------------------------------

#[derive(Clone, Copy, PartialEq, Eq)]
enum End {
    /// Finishes the search with a `bestmove`.
    Done,
    /// Searches until `stop`.
    Hang,
    /// Dies.
    Die,
}

struct Answer {
    lines: Vec<String>,
    end: End,
}

/// What a manual engine says to each `go`, in order, and what it received.
#[derive(Default)]
struct Script {
    answers: Mutex<VecDeque<Answer>>,
    received: Mutex<Vec<String>>,
    launches: AtomicUsize,
    ignore_stop: bool,
}

impl Script {
    fn new() -> Arc<Script> {
        Arc::new(Script::default())
    }

    fn deaf() -> Arc<Script> {
        Arc::new(Script {
            ignore_stop: true,
            ..Script::default()
        })
    }

    fn then(self: &Arc<Self>, lines: &[&str], end: End) -> Arc<Self> {
        self.answers
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .push_back(Answer {
                lines: lines.iter().map(|l| (*l).to_owned()).collect(),
                end,
            });
        Arc::clone(self)
    }

    fn received(&self) -> Vec<String> {
        self.received
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .clone()
    }

    fn saw(&self, line: &str) -> bool {
        self.received().iter().any(|l| l == line)
    }

    fn record(&self, line: String) {
        self.received
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .push(line);
    }
}

async fn play(
    script: Arc<Script>,
    mut manual: ManualEngine,
    ready: tokio::sync::oneshot::Sender<()>,
) {
    let seen = manual
        .handshake(
            "Manual",
            &[
                "option name MultiPV type spin default 1 min 1 max 8",
                "option name UCI_ShowWDL type check default false",
            ],
        )
        .await;
    for line in seen {
        script.record(line);
    }
    ready.send(()).ok();
    let mut searching = false;
    while let Some(line) = manual.next_line().await {
        script.record(line.clone());
        if line.starts_with("go") {
            let answer = script
                .answers
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .pop_front();
            let (lines, end) = answer.map_or((Vec::new(), End::Hang), |a| (a.lines, a.end));
            for l in &lines {
                manual.say(l).await;
            }
            match end {
                End::Done => manual.say("bestmove (none)").await,
                End::Hang => searching = true,
                End::Die => {
                    manual.close().await;
                    break;
                }
            }
        } else if line == "stop" && searching && !script.ignore_stop {
            manual.say("bestmove (none)").await;
            searching = false;
        } else if line == "isready" && !(script.ignore_stop && searching) {
            manual.say("readyok").await;
        } else if line == "quit" {
            break;
        }
    }
}

enum Source {
    Scripted(ScriptedEngine),
    Manual(Arc<Script>),
}

struct Rig {
    ctx: ToolContext,
    pool: EnginePool,
    starts: Arc<AtomicUsize>,
    configs: Arc<Mutex<Vec<EngineConfig>>>,
}

fn rig_full(
    engines: Vec<(&str, Source, bool)>,
    default: Option<&str>,
    limits: EngineLimits,
    options: Vec<(String, OptionValue)>,
) -> Rig {
    let starts = Arc::new(AtomicUsize::new(0));
    let configs: Arc<Mutex<Vec<EngineConfig>>> = Arc::default();
    let table: Vec<(String, Arc<Source>, bool)> = engines
        .into_iter()
        .map(|(n, s, available)| (n.to_owned(), Arc::new(s), available))
        .collect();
    let lookup = table.clone();
    let counter = Arc::clone(&starts);
    let seen = Arc::clone(&configs);
    let pool = EnginePool::with_launcher(Arc::new(move |config: EngineConfig| {
        counter.fetch_add(1, Ordering::SeqCst);
        seen.lock()
            .unwrap_or_else(PoisonError::into_inner)
            .push(config.clone());
        let source = lookup
            .iter()
            .find(|(n, _, _)| *n == config.name)
            .map(|(_, s, _)| Arc::clone(s));
        Box::pin(async move {
            match source.as_deref() {
                Some(Source::Scripted(engine)) => engine.start(config).await,
                Some(Source::Manual(script)) => {
                    script.launches.fetch_add(1, Ordering::SeqCst);
                    let (manual, engine, events) = ManualEngine::launch(config);
                    let (tx, rx) = tokio::sync::oneshot::channel();
                    tokio::spawn(play(Arc::clone(script), manual, tx));
                    rx.await.map_err(|_| mychess_engine::EngineError::Closed)?;
                    // Lets the session read the handshake.
                    tokio::time::sleep(Duration::from_millis(5)).await;
                    Ok((engine, events))
                }
                None => Err(mychess_engine::EngineError::Closed),
            }
        })
    }));
    let allowed = table
        .iter()
        .map(|(name, _, available)| {
            AllowedEngine::new(
                name.clone(),
                EngineConfig::new(name)
                    .with_name(name.clone())
                    .with_options(options.clone()),
            )
            .with_available(*available)
        })
        .collect();
    Rig {
        ctx: ToolContext::new(allowed, default.map(str::to_owned), limits, pool.clone()),
        pool,
        starts,
        configs,
    }
}

fn manual_rig(script: &Arc<Script>, max_seconds: u32) -> Rig {
    rig_full(
        vec![("Man", Source::Manual(Arc::clone(script)), true)],
        None,
        EngineLimits::new(max_seconds, 2, 64),
        Vec::new(),
    )
}

fn scripted_rig(names: &[&str], max_seconds: u32) -> (Rig, Vec<ScriptedEngine>) {
    let engines: Vec<ScriptedEngine> = names
        .iter()
        .map(|n| ScriptedEngine::builder().name(n).build())
        .collect();
    let rig = rig_full(
        names
            .iter()
            .zip(&engines)
            .map(|(n, e)| (*n, Source::Scripted(e.clone()), true))
            .collect(),
        None,
        EngineLimits::new(max_seconds, 2, 64),
        Vec::new(),
    );
    (rig, engines)
}

async fn run(ctx: &ToolContext, name: &str, args: Value) -> Result<ToolOutput, CallError> {
    call_async(ctx, name, &args).await
}

async fn ok(ctx: &ToolContext, args: Value) -> Value {
    run(ctx, "engine_analyze", args)
        .await
        .unwrap_or_else(|e| panic!("engine_analyze failed: {e}"))
        .structured
}

async fn code(ctx: &ToolContext, args: Value) -> ErrorCode {
    match run(ctx, "engine_analyze", args).await {
        Err(CallError::Tool(error)) => error.code(),
        other => panic!("expected an error, got {other:?}"),
    }
}

async fn settle() {
    for _ in 0..30 {
        tokio::task::yield_now().await;
    }
}

fn info(depth: u32, multipv: u32, score: &str, pv: &str) -> String {
    format!(
        "info depth {depth} seldepth {depth} multipv {multipv} score {score} nodes 1000 time 10 pv {pv}"
    )
}

/// One manual answer with one line, and the result of analyzing `fen`.
async fn single(fen: &str, score: &str, pv: &str) -> Value {
    let line = info(10, 1, score, pv);
    let script = Script::new().then(&[&line], End::Done);
    let rig = manual_rig(&script, 30);
    ok(&rig.ctx, json!({"fen": fen, "multipv": 1, "depth": 10})).await
}

// ---------------------------------------------------------------------------
// 1. Limits before any start
// ---------------------------------------------------------------------------

#[tokio::test(start_paused = true)]
async fn limits_are_refused_before_the_launcher_runs_with_a_ceiling_of_30() {
    let script = Script::new();
    let rig = manual_rig(&script, 30);
    let many: Vec<&str> = vec!["e4"; 65];
    let cases = [
        (json!({"seconds": 31}), ErrorCode::LimitExceeded),
        (json!({"seconds": 30.5}), ErrorCode::LimitExceeded),
        (json!({"seconds": 121}), ErrorCode::LimitExceeded),
        (json!({"seconds": 0}), ErrorCode::InvalidArguments),
        (json!({"seconds": 0.0}), ErrorCode::InvalidArguments),
        (json!({"seconds": -3}), ErrorCode::InvalidArguments),
        (json!({"seconds": "3"}), ErrorCode::InvalidArguments),
        (json!({"depth": 41}), ErrorCode::LimitExceeded),
        (json!({"depth": 0}), ErrorCode::InvalidArguments),
        (json!({"depth": -1}), ErrorCode::InvalidArguments),
        (json!({"depth": 1.5}), ErrorCode::InvalidArguments),
        (
            json!({"nodes": 1_000_000_001_u64}),
            ErrorCode::LimitExceeded,
        ),
        (json!({"nodes": 0}), ErrorCode::InvalidArguments),
        (json!({"multipv": 6}), ErrorCode::LimitExceeded),
        (json!({"multipv": 0}), ErrorCode::InvalidArguments),
        (json!({"multipv": "2"}), ErrorCode::InvalidArguments),
        (json!({"candidates": ["Ke5"]}), ErrorCode::IllegalMove),
        (json!({"candidates": ["zz9"]}), ErrorCode::IllegalMove),
        (json!({"candidates": []}), ErrorCode::InvalidArguments),
        (json!({"candidates": many}), ErrorCode::LimitExceeded),
        // No argument names a program, a path or an option (D4719).
        (json!({"command": "/bin/sh"}), ErrorCode::InvalidArguments),
        (json!({"path": "/bin/sh"}), ErrorCode::InvalidArguments),
        (json!({"args": ["-c", "id"]}), ErrorCode::InvalidArguments),
        (
            json!({"options": {"Hash": 99999}}),
            ErrorCode::InvalidArguments,
        ),
        (json!({"threads": 64}), ErrorCode::InvalidArguments),
    ];
    for (args, expected) in cases {
        assert_eq!(code(&rig.ctx, args.clone()).await, expected, "{args}");
    }
    assert_eq!(rig.starts.load(Ordering::SeqCst), 0, "no engine started");
}

#[tokio::test(start_paused = true)]
async fn the_ceiling_follows_the_context_up_to_120_seconds() {
    let script = Script::new();
    let rig = manual_rig(&script, 120);
    assert_eq!(
        code(&rig.ctx, json!({"seconds": 121})).await,
        ErrorCode::LimitExceeded
    );
    assert_eq!(rig.starts.load(Ordering::SeqCst), 0);
    let line = info(5, 1, "cp 10", "e2e4");
    script.then(&[&line], End::Done);
    let out = ok(&rig.ctx, json!({"seconds": 120, "multipv": 1})).await;
    assert_eq!(out["partial"], false);
    let listing = run(&rig.ctx, "engine_list", json!({})).await.expect("list");
    assert_eq!(listing.structured["limits"]["max_seconds"], 120);
    // A context asking for more than 120 s is clamped to 120.
    let over = manual_rig(&script, 9999);
    let listing = run(&over.ctx, "engine_list", json!({}))
        .await
        .expect("list");
    assert_eq!(listing.structured["limits"]["max_seconds"], 120);
}

#[tokio::test(start_paused = true)]
async fn the_limits_themselves_are_accepted() {
    let script = Script::new();
    let line = info(5, 1, "cp 10", "e2e4");
    for _ in 0..4 {
        script.then(&[&line], End::Done);
    }
    let rig = manual_rig(&script, 30);
    for args in [
        json!({"seconds": 30, "multipv": 1}),
        json!({"depth": 40, "multipv": 1}),
        json!({"nodes": 1_000_000_000_u64, "multipv": 1}),
        json!({"multipv": 5, "depth": 1}),
    ] {
        let out = ok(&rig.ctx, args.clone()).await;
        assert_eq!(out["partial"], false, "{args}");
    }
    let sent = script.received().join("\n");
    assert!(sent.contains("go depth 40"), "{sent}");
    assert!(sent.contains("nodes 1000000000"), "{sent}");
    assert!(sent.contains("MultiPV value 5"), "{sent}");
}

// ---------------------------------------------------------------------------
// 2. Score and point of view
// ---------------------------------------------------------------------------

#[tokio::test(start_paused = true)]
async fn black_to_move_cp_is_negated_for_white_and_the_text_for_the_mover_agrees() {
    // UCI scores are from the side to move; the tool reports White's view.
    let out = single(BLACK_FEN, "cp 150", "e7e5").await;
    let score = &out["lines"][0]["score"];
    assert_eq!(score["cp"], -150);
    assert_eq!(score["text"], "-1.50");
    assert_eq!(score["side_to_move"], "+1.50");
    assert!(score.get("mate").is_none_or(Value::is_null));

    let out = single(BLACK_FEN, "cp -30", "e7e5").await;
    let score = &out["lines"][0]["score"];
    assert_eq!(score["cp"], 30);
    assert_eq!(score["text"], "+0.30");
    assert_eq!(score["side_to_move"], "-0.30");

    let out = single(BLACK_FEN, "cp 0", "e7e5").await;
    assert_eq!(out["lines"][0]["score"]["cp"], 0);
    assert_eq!(out["lines"][0]["score"]["text"], "+0.00");
    assert_eq!(out["lines"][0]["score"]["side_to_move"], "+0.00");
}

#[tokio::test(start_paused = true)]
async fn white_to_move_cp_is_kept() {
    let start = "rnbqkbnr/pppppppp/8/8/8/8/PPPPPPPP/RNBQKBNR w KQkq - 0 1";
    let out = single(start, "cp 35", "e2e4").await;
    let score = &out["lines"][0]["score"];
    assert_eq!(score["cp"], 35);
    assert_eq!(score["text"], "+0.35");
    assert_eq!(score["side_to_move"], "+0.35");
}

#[tokio::test(start_paused = true)]
async fn mate_scores_have_the_sign_of_the_winner() {
    // Black to move and mating in 3: White's view is mate -3.
    let out = single(BLACK_FEN, "mate 3", "e7e5").await;
    let score = &out["lines"][0]["score"];
    assert_eq!(score["mate"], -3);
    assert!(score.get("cp").is_none_or(Value::is_null));
    assert_eq!(score["text"], "#-3");
    assert_eq!(score["side_to_move"], "#3");
    // Black to move and being mated: White mates.
    let out = single(BLACK_FEN, "mate -2", "e7e5").await;
    let score = &out["lines"][0]["score"];
    assert_eq!(score["mate"], 2);
    assert_eq!(score["text"], "#2");
    assert_eq!(score["side_to_move"], "#-2");
    // White to move and mating.
    let start = "rnbqkbnr/pppppppp/8/8/8/8/PPPPPPPP/RNBQKBNR w KQkq - 0 1";
    let out = single(start, "mate 1", "e2e4").await;
    assert_eq!(out["lines"][0]["score"]["mate"], 1);
    assert_eq!(out["lines"][0]["score"]["text"], "#1");
    let out = single(start, "mate -4", "e2e4").await;
    assert_eq!(out["lines"][0]["score"]["text"], "#-4");
    assert_eq!(out["lines"][0]["score"]["side_to_move"], "#-4");
}

#[tokio::test(start_paused = true)]
async fn wdl_is_from_whites_point_of_view() {
    let start = "rnbqkbnr/pppppppp/8/8/8/8/PPPPPPPP/RNBQKBNR w KQkq - 0 1";
    let white = single(start, "cp 20 wdl 500 300 200", "e2e4").await;
    assert_eq!(
        white["lines"][0]["wdl"],
        json!({"win": 500, "draw": 300, "loss": 200})
    );
    // The mover (Black) wins 700 and loses 100: White wins 100 and loses 700.
    let black = single(BLACK_FEN, "cp 90 wdl 700 200 100", "e7e5").await;
    assert_eq!(
        black["lines"][0]["wdl"],
        json!({"win": 100, "draw": 200, "loss": 700})
    );
    let none = single(start, "cp 20", "e2e4").await;
    assert!(none["lines"][0].get("wdl").is_none_or(Value::is_null));
}

// ---------------------------------------------------------------------------
// 3. PV conversion
// ---------------------------------------------------------------------------

#[tokio::test(start_paused = true)]
async fn an_illegal_move_in_the_pv_cuts_the_line_and_never_becomes_san() {
    let out = single(BLACK_FEN, "cp 10", "e7e5 e7e5 d2d4").await;
    assert_eq!(out["lines"][0]["pv_san"], json!(["e5"]));
    assert_eq!(out["lines"][0]["pv_uci"], json!(["e7e5"]));
    // The first move illegal: an error, or a line whose moves all validate.
    for pv in ["e2e5", "e7e9", "zzzz", "e7e5 a1a1"] {
        let line = info(10, 1, "cp 10", pv);
        let script = Script::new().then(&[&line], End::Done);
        let rig = manual_rig(&script, 30);
        match run(
            &rig.ctx,
            "engine_analyze",
            json!({"fen": BLACK_FEN, "multipv": 1, "depth": 10}),
        )
        .await
        {
            Err(CallError::Tool(e)) => assert_eq!(e.code(), ErrorCode::EngineFailed, "{pv}"),
            Err(other) => panic!("{pv}: {other:?}"),
            Ok(out) => {
                let uci = out.structured["lines"][0]["pv_uci"].clone();
                let check = mychess_app::llm_tools::call(
                    "moves_validate",
                    &json!({"fen": BLACK_FEN, "moves": uci}),
                )
                .expect("validate");
                assert_eq!(check.structured["valid"], true, "{pv}: {uci}");
            }
        }
    }
}

#[tokio::test(start_paused = true)]
async fn special_moves_come_out_as_correct_san() {
    let cases: [(&str, &str, Value, Value); 7] = [
        (
            "8/P6k/8/8/8/8/8/K7 w - - 0 1",
            "a7a8q h7g6",
            json!(["a8=Q", "Kg6"]),
            json!(["a7a8q", "h7g6"]),
        ),
        (
            "8/P6k/8/8/8/8/8/K7 w - - 0 1",
            "a7a8n",
            json!(["a8=N"]),
            json!(["a7a8n"]),
        ),
        (
            "1r5k/P7/8/8/8/8/8/K7 w - - 0 1",
            "a7b8q",
            json!(["axb8=Q+"]),
            json!(["a7b8q"]),
        ),
        (
            "7k/8/8/8/8/8/p7/7K b - - 0 1",
            "a2a1q",
            json!(["a1=Q+"]),
            json!(["a2a1q"]),
        ),
        (
            "r3k2r/8/8/8/8/8/8/R3K2R w KQkq - 0 1",
            "e1g1 e8c8",
            json!(["O-O", "O-O-O"]),
            json!(["e1g1", "e8c8"]),
        ),
        (
            "r3k2r/8/8/8/8/8/8/R3K2R w KQkq - 0 1",
            "e1c1 e8g8",
            json!(["O-O-O", "O-O"]),
            json!(["e1c1", "e8g8"]),
        ),
        (
            "4k3/8/8/3pP3/8/8/8/4K3 w - d6 0 1",
            "e5d6",
            json!(["exd6"]),
            json!(["e5d6"]),
        ),
    ];
    for (fen, pv, san, uci) in cases {
        let out = single(fen, "cp 100", pv).await;
        assert_eq!(out["lines"][0]["pv_san"], san, "{fen} {pv}");
        assert_eq!(out["lines"][0]["pv_uci"], uci, "{fen} {pv}");
    }
}

// ---------------------------------------------------------------------------
// 4. Terminal positions
// ---------------------------------------------------------------------------

#[tokio::test(start_paused = true)]
async fn terminal_positions_do_not_start_an_engine() {
    let script = Script::new();
    let rig = manual_rig(&script, 30);
    let cases = [
        ("7k/6Q1/6K1/8/8/8/8/8 b - - 0 1", "checkmate"),
        ("7k/5Q2/6K1/8/8/8/8/8 b - - 0 1", "stalemate"),
    ];
    for (fen, status) in cases {
        let out = ok(&rig.ctx, json!({"fen": fen})).await;
        assert_eq!(out["status"], status, "{fen}");
        assert_eq!(out["lines"], json!([]));
        assert_eq!(out["partial"], false);
    }
    let bare = ok(&rig.ctx, json!({"fen": "8/8/8/4k3/8/8/8/4K3 w - - 0 1"})).await;
    assert_eq!(bare["lines"], json!([]));
    assert_ne!(bare["status"], "ongoing");
    assert_eq!(rig.starts.load(Ordering::SeqCst), 0);
    assert_eq!(rig.pool.alive_count(), 0);
}

// ---------------------------------------------------------------------------
// 5. Partial answers and silent engines
// ---------------------------------------------------------------------------

#[tokio::test(start_paused = true)]
async fn the_deadline_returns_the_last_complete_multipv_as_partial() {
    let complete: Vec<String> = (1..=3)
        .map(|k| info(8, k, &format!("cp {}", 50 - 10 * k), "e2e4 e7e5"))
        .collect();
    let incomplete = info(9, 1, "cp 99", "d2d4 d7d5");
    let mut lines: Vec<&str> = complete.iter().map(String::as_str).collect();
    lines.push(&incomplete);
    let script = Script::new().then(&lines, End::Hang);
    let rig = manual_rig(&script, 30);
    let out = ok(&rig.ctx, json!({"seconds": 1, "multipv": 3})).await;
    assert_eq!(out["partial"], true);
    let got = out["lines"].as_array().expect("lines");
    assert_eq!(got.len(), 3, "the depth-8 batch, not the lone depth-9 line");
    assert_eq!(got[0]["score"]["cp"], 40);
    assert_eq!(out["depth"], 8);
    assert!(script.saw("stop"));
}

#[tokio::test(start_paused = true)]
async fn bounds_are_not_lines() {
    let exact = info(8, 1, "cp 20", "e2e4");
    let lower = info(9, 1, "cp 400 lowerbound", "d2d4");
    let script = Script::new().then(&[&exact, &lower], End::Done);
    let rig = manual_rig(&script, 30);
    let out = ok(&rig.ctx, json!({"depth": 9, "multipv": 1})).await;
    assert_eq!(out["lines"][0]["score"]["cp"], 20);
    assert_eq!(out["depth"], 8);
}

#[tokio::test(start_paused = true)]
async fn a_search_without_any_report_is_engine_failed() {
    // Finishes at once with no `info`.
    let script = Script::new().then(&[], End::Done);
    let rig = manual_rig(&script, 30);
    assert_eq!(
        code(&rig.ctx, json!({"depth": 3})).await,
        ErrorCode::EngineFailed
    );
    // Silent until the deadline.
    let script = Script::new().then(&[], End::Hang);
    let rig = manual_rig(&script, 30);
    assert_eq!(
        code(&rig.ctx, json!({"seconds": 1})).await,
        ErrorCode::EngineFailed
    );
    assert!(script.saw("stop"));
}

#[tokio::test(start_paused = true)]
async fn an_engine_deaf_to_stop_gives_the_partial_answer_and_leaves_the_pool() {
    let line = info(6, 1, "cp 12", "e2e4");
    let script = Script::deaf().then(&[&line], End::Hang);
    let rig = manual_rig(&script, 30);
    let out = ok(&rig.ctx, json!({"seconds": 1, "multipv": 1})).await;
    assert_eq!(out["partial"], true);
    assert_eq!(out["lines"].as_array().expect("lines").len(), 1);
    settle().await;
    assert_eq!(rig.pool.alive_count(), 0, "a hung engine is not reused");
}

// ---------------------------------------------------------------------------
// 6. Death, restart and cancellation
// ---------------------------------------------------------------------------

#[tokio::test(start_paused = true)]
async fn an_engine_that_dies_mid_search_is_restarted_by_the_next_call() {
    let line = info(4, 1, "cp 5", "e2e4");
    let good = info(4, 1, "cp 7", "d2d4");
    let script = Script::new()
        .then(&[&line], End::Die)
        .then(&[&good], End::Done);
    let rig = manual_rig(&script, 30);
    assert_eq!(
        code(&rig.ctx, json!({"depth": 4, "multipv": 1})).await,
        ErrorCode::EngineFailed
    );
    assert_eq!(rig.pool.alive_count(), 0);
    assert!(!rig.pool.is_running("Man"));
    let again = ok(&rig.ctx, json!({"depth": 4, "multipv": 1})).await;
    assert_eq!(again["lines"][0]["pv_san"], json!(["d4"]));
    assert_eq!(rig.starts.load(Ordering::SeqCst), 2);
    assert_eq!(rig.pool.alive_count(), 1);
}

#[tokio::test(start_paused = true)]
async fn dropping_a_search_sends_stop_and_the_same_engine_answers_next() {
    let live = info(3, 1, "cp 5", "e2e4");
    let good = info(4, 1, "cp 7", "d2d4");
    let script = Script::new()
        .then(&[&live], End::Hang)
        .then(&[&good], End::Done);
    let rig = manual_rig(&script, 30);
    let abandoned = tokio::time::timeout(
        Duration::from_millis(500),
        run(&rig.ctx, "engine_analyze", json!({"seconds": 20})),
    )
    .await;
    assert!(abandoned.is_err());
    settle().await;
    assert!(script.saw("stop"), "{:?}", script.received());
    let next = ok(&rig.ctx, json!({"depth": 4, "multipv": 1})).await;
    assert_eq!(next["lines"][0]["pv_san"], json!(["d4"]));
    assert_eq!(next["partial"], false);
    assert_eq!(rig.starts.load(Ordering::SeqCst), 1, "no restart needed");
}

#[tokio::test(start_paused = true)]
async fn dropping_a_search_of_an_engine_that_ignores_stop_keeps_the_pool_usable() {
    let engine = ScriptedEngine::builder()
        .name("Stuck")
        .hang_on_stop()
        .build();
    let rig = rig_full(
        vec![("Stuck", Source::Scripted(engine), true)],
        None,
        EngineLimits::new(30, 2, 64),
        Vec::new(),
    );
    let abandoned = tokio::time::timeout(
        Duration::from_millis(500),
        run(&rig.ctx, "engine_analyze", json!({"seconds": 20})),
    )
    .await;
    assert!(abandoned.is_err());
    // The next call must not wait forever: it reads up to the grace period and
    // restarts the engine.
    let next = tokio::time::timeout(
        Duration::from_secs(60),
        run(
            &rig.ctx,
            "engine_analyze",
            json!({"depth": 2, "multipv": 1}),
        ),
    )
    .await
    .expect("the call returned");
    let out = next.expect("the next search works").structured;
    assert_eq!(out["partial"], false);
    assert_eq!(rig.pool.alive_count(), 1);
}

#[tokio::test(start_paused = true)]
async fn dropping_a_queued_call_does_not_disturb_the_one_running() {
    let (rig, _engines) = scripted_rig(&["Fake"], 30);
    let first = ok(&rig.ctx, json!({"seconds": 5, "multipv": 1}));
    let second = tokio::time::timeout(
        Duration::from_secs(1),
        run(&rig.ctx, "engine_analyze", json!({"seconds": 5})),
    );
    let (first, second) = tokio::join!(first, second);
    assert_eq!(first["partial"], false);
    assert!(second.is_err(), "the queued call was dropped");
    let third = ok(&rig.ctx, json!({"depth": 1, "multipv": 1})).await;
    assert_eq!(third["partial"], false);
    assert_eq!(rig.starts.load(Ordering::SeqCst), 1);
}

// ---------------------------------------------------------------------------
// 7. The pool
// ---------------------------------------------------------------------------

#[tokio::test(start_paused = true)]
async fn a_third_engine_is_busy_when_the_two_running_ones_are_searching() {
    let (rig, _engines) = scripted_rig(&["A", "B", "C"], 30);
    let a = ok(
        &rig.ctx,
        json!({"engine": "A", "seconds": 20, "multipv": 1}),
    );
    let b = ok(
        &rig.ctx,
        json!({"engine": "B", "seconds": 20, "multipv": 1}),
    );
    let c = async {
        tokio::time::sleep(Duration::from_millis(500)).await;
        code(&rig.ctx, json!({"engine": "C", "depth": 1})).await
    };
    let (a, b, c) = tokio::join!(a, b, c);
    assert_eq!(c, ErrorCode::Busy);
    assert_eq!(a["partial"], false);
    assert_eq!(b["partial"], false);
    assert_eq!(rig.starts.load(Ordering::SeqCst), 2, "C was never launched");
    assert_eq!(rig.pool.alive_count(), 2);
}

#[tokio::test(start_paused = true)]
async fn the_idle_engine_goes_when_the_other_one_is_searching() {
    let (rig, _engines) = scripted_rig(&["A", "B", "C"], 30);
    // B idle (older), then A searching and C arriving meanwhile.
    ok(&rig.ctx, json!({"engine": "B", "depth": 1})).await;
    tokio::time::advance(Duration::from_secs(1)).await;
    ok(&rig.ctx, json!({"engine": "A", "depth": 1})).await;
    tokio::time::advance(Duration::from_secs(1)).await;
    let a = ok(
        &rig.ctx,
        json!({"engine": "A", "seconds": 20, "multipv": 1}),
    );
    let c = async {
        tokio::time::sleep(Duration::from_millis(500)).await;
        ok(&rig.ctx, json!({"engine": "C", "depth": 1})).await
    };
    let (a, c) = tokio::join!(a, c);
    assert_eq!(a["partial"], false);
    assert_eq!(c["partial"], false);
    assert!(!rig.pool.is_running("B"), "the idle one was ended");
    assert!(rig.pool.is_running("A") && rig.pool.is_running("C"));
}

#[tokio::test(start_paused = true)]
async fn using_an_engine_restarts_its_five_minutes() {
    let (rig, engines) = scripted_rig(&["Fake"], 30);
    ok(&rig.ctx, json!({"depth": 1})).await;
    tokio::time::advance(Duration::from_secs(200)).await;
    settle().await;
    ok(&rig.ctx, json!({"depth": 1})).await;
    tokio::time::advance(Duration::from_secs(200)).await;
    settle().await;
    assert!(rig.pool.is_running("Fake"), "200 s since the last use");
    tokio::time::advance(Duration::from_secs(101)).await;
    settle().await;
    assert!(!rig.pool.is_running("Fake"), "301 s since the last use");
    assert_eq!(rig.starts.load(Ordering::SeqCst), 1);
    assert!(engines[0].received().iter().any(|l| l == "quit"));
}

#[tokio::test(start_paused = true)]
async fn shutdown_sends_quit_to_every_engine() {
    let (rig, engines) = scripted_rig(&["A", "B"], 30);
    ok(&rig.ctx, json!({"engine": "A", "depth": 1})).await;
    ok(&rig.ctx, json!({"engine": "B", "depth": 1})).await;
    assert_eq!(rig.pool.alive_count(), 2);
    rig.pool.shutdown().await;
    settle().await;
    assert_eq!(rig.pool.alive_count(), 0);
    for engine in &engines {
        assert!(engine.received().iter().any(|l| l == "quit"));
    }
    let listing = run(&rig.ctx, "engine_list", json!({})).await.expect("list");
    assert_eq!(listing.structured["engines"][0]["running"], false);
}

#[tokio::test(start_paused = true)]
async fn shutdown_during_a_search_fails_that_call_and_the_pool_recovers() {
    let (rig, _engines) = scripted_rig(&["Fake"], 30);
    let search = run(&rig.ctx, "engine_analyze", json!({"seconds": 20}));
    let killer = async {
        tokio::time::sleep(Duration::from_secs(1)).await;
        rig.pool.shutdown().await;
    };
    let (result, ()) = tokio::join!(search, killer);
    match result {
        Err(CallError::Tool(e)) => assert_eq!(e.code(), ErrorCode::EngineFailed),
        Ok(out) => assert_eq!(out.structured["partial"], true),
        Err(other) => panic!("{other:?}"),
    }
    settle().await;
    let next = ok(&rig.ctx, json!({"depth": 1, "multipv": 1})).await;
    assert_eq!(next["partial"], false);
}

// ---------------------------------------------------------------------------
// 8. Names, the default engine and the settings
// ---------------------------------------------------------------------------

#[tokio::test(start_paused = true)]
async fn the_default_engine_and_names_ignoring_case() {
    let alpha = ScriptedEngine::builder().name("Alpha").build();
    let beta = ScriptedEngine::builder().name("Beta").build();
    let rig = rig_full(
        vec![
            ("Alpha", Source::Scripted(alpha.clone()), true),
            ("Beta", Source::Scripted(beta.clone()), true),
        ],
        Some("beta"),
        EngineLimits::new(5, 2, 64),
        Vec::new(),
    );
    let list = run(&rig.ctx, "engine_list", json!({})).await.expect("list");
    assert_eq!(list.structured["engines"][0]["default"], false);
    assert_eq!(list.structured["engines"][1]["default"], true);
    let out = ok(&rig.ctx, json!({"depth": 1})).await;
    assert_eq!(out["engine"]["id"], "Beta");
    assert!(beta.received().iter().any(|l| l.starts_with("go")));
    assert!(!alpha.received().iter().any(|l| l.starts_with("go")));
    let out = ok(&rig.ctx, json!({"engine": "ALPHA", "depth": 1})).await;
    assert_eq!(out["engine"]["id"], "Alpha");
    // A default that is not in the list falls back to the first engine.
    let fallback = rig_full(
        vec![("Alpha", Source::Scripted(alpha), true)],
        Some("Gone"),
        EngineLimits::new(5, 2, 64),
        Vec::new(),
    );
    let out = ok(&fallback.ctx, json!({"depth": 1})).await;
    assert_eq!(out["engine"]["id"], "Alpha");
}

#[tokio::test(start_paused = true)]
async fn an_engine_whose_program_is_missing_is_unavailable_without_starting() {
    let ghost = ScriptedEngine::builder().name("Ghost").build();
    let rig = rig_full(
        vec![
            ("Ghost", Source::Scripted(ghost), false),
            (
                "Real",
                Source::Scripted(ScriptedEngine::builder().build()),
                true,
            ),
        ],
        Some("Ghost"),
        EngineLimits::new(5, 2, 64),
        Vec::new(),
    );
    let Err(CallError::Tool(error)) = run(&rig.ctx, "engine_analyze", json!({"depth": 1})).await
    else {
        panic!("expected an error");
    };
    assert_eq!(error.code(), ErrorCode::EngineUnavailable);
    assert!(error.hint().is_some_and(|h| h.contains("Real")));
    assert_eq!(rig.starts.load(Ordering::SeqCst), 0);
    let list = run(&rig.ctx, "engine_list", json!({})).await.expect("list");
    assert_eq!(list.structured["engines"][0]["available"], false);
    assert_eq!(list.structured["engines"][1]["available"], true);
    assert_eq!(list.structured["engines"][0]["running"], false);
}

#[tokio::test(start_paused = true)]
async fn an_empty_list_answers_with_a_clear_error_and_an_empty_listing() {
    let rig = rig_full(Vec::new(), None, EngineLimits::new(5, 2, 64), Vec::new());
    let list = run(&rig.ctx, "engine_list", json!({})).await.expect("list");
    assert_eq!(list.structured["engines"], json!([]));
    assert_eq!(
        code(&rig.ctx, json!({"depth": 1})).await,
        ErrorCode::EngineUnavailable
    );
    assert_eq!(
        code(&rig.ctx, json!({"engine": ""})).await,
        ErrorCode::EngineUnavailable
    );
}

#[tokio::test(start_paused = true)]
async fn saved_threads_and_hash_are_limited_by_the_ceilings_in_the_list_and_at_launch() {
    let engine = ScriptedEngine::builder().name("Big").build();
    let rig = rig_full(
        vec![("Big", Source::Scripted(engine), true)],
        None,
        EngineLimits::new(5, 2, 64),
        vec![
            ("Threads".to_owned(), OptionValue::Int(64)),
            ("Hash".to_owned(), OptionValue::Int(100_000)),
            ("Style".to_owned(), OptionValue::Text("wild".to_owned())),
        ],
    );
    let list = run(&rig.ctx, "engine_list", json!({})).await.expect("list");
    assert_eq!(list.structured["engines"][0]["threads"], 2);
    assert_eq!(list.structured["engines"][0]["hash_mb"], 64);
    ok(&rig.ctx, json!({"depth": 1})).await;
    let configs = rig.configs.lock().expect("lock");
    let options = &configs[0].options;
    let find = |name: &str| {
        options
            .iter()
            .find(|(n, _)| n == name)
            .map(|(_, v)| v.clone())
    };
    assert_eq!(find("Threads"), Some(OptionValue::Int(2)));
    assert_eq!(find("Hash"), Some(OptionValue::Int(64)));
    assert_eq!(find("Style"), Some(OptionValue::Text("wild".to_owned())));
}
