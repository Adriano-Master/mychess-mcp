#![allow(clippy::assert_is_empty)]
//! `engine_list` and `engine_analyze` of `llm_tools` against the scripted
//! engine of `mychess-engine` (spec M10-3 section 11, D5000-D5004). No real
//! process; the clock of `tokio` is paused.

use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::Duration;

use mychess_app::llm_tools::{
    AllowedEngine, CallError, EngineLimits, EnginePool, ErrorCode, ToolContext, ToolOutput,
    call_async,
};
use mychess_engine::EngineConfig;
use mychess_engine::testing::{ScriptedEngine, ScriptedEngineBuilder};
use serde_json::{Value, json};

struct Rig {
    ctx: ToolContext,
    pool: EnginePool,
    starts: Arc<AtomicUsize>,
    scripted: Vec<(String, ScriptedEngine)>,
}

fn rig_with(engines: Vec<(&str, ScriptedEngineBuilder)>, limits: EngineLimits) -> Rig {
    let starts = Arc::new(AtomicUsize::new(0));
    let scripted: Vec<(String, ScriptedEngine)> = engines
        .into_iter()
        .map(|(name, builder)| (name.to_owned(), builder.name(name).build()))
        .collect();
    let table = scripted.clone();
    let counter = Arc::clone(&starts);
    let pool = EnginePool::with_launcher(Arc::new(move |config: EngineConfig| {
        counter.fetch_add(1, Ordering::SeqCst);
        let found = table
            .iter()
            .find(|(name, _)| *name == config.name)
            .map(|(_, e)| e.clone());
        Box::pin(async move {
            match found {
                Some(engine) => engine.start(config).await,
                None => Err(mychess_engine::EngineError::Closed),
            }
        })
    }));
    let allowed = scripted
        .iter()
        .map(|(name, _)| {
            AllowedEngine::new(
                name.clone(),
                EngineConfig::new(name).with_name(name.clone()),
            )
            .with_available(true)
        })
        .collect();
    Rig {
        ctx: ToolContext::new(allowed, None, limits, pool.clone()),
        pool,
        starts,
        scripted,
    }
}

fn rig() -> Rig {
    rig_with(
        vec![("Fake", ScriptedEngine::builder())],
        EngineLimits::new(1, 2, 64),
    )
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

#[tokio::test(start_paused = true)]
async fn the_list_shows_names_default_and_running() {
    let r = rig_with(
        vec![
            ("Alpha", ScriptedEngine::builder()),
            ("Beta", ScriptedEngine::builder()),
        ],
        EngineLimits::new(30, 2, 64),
    );
    let out = run(&r.ctx, "engine_list", json!({})).await.expect("list");
    let engines = out.structured["engines"].as_array().expect("array").clone();
    assert_eq!(engines.len(), 2);
    assert_eq!(engines[0]["name"], "Alpha");
    assert_eq!(engines[0]["default"], true);
    assert_eq!(engines[1]["default"], false);
    assert_eq!(engines[0]["running"], false);
    assert_eq!(engines[0]["protocol"], "uci");
    assert_eq!(out.structured["limits"]["max_seconds"], 30);
    assert_eq!(out.structured["limits"]["max_multipv"], 5);
    ok(&r.ctx, json!({"depth": 2})).await;
    let out = run(&r.ctx, "engine_list", json!({})).await.expect("list");
    assert_eq!(out.structured["engines"][0]["running"], true);
    assert_eq!(out.structured["engines"][1]["running"], false);
}

#[tokio::test(start_paused = true)]
async fn limits_are_refused_before_an_engine_starts() {
    let r = rig();
    for args in [
        json!({"seconds": 2}),
        json!({"depth": 41}),
        json!({"nodes": 1_000_000_001_u64}),
        json!({"multipv": 6}),
    ] {
        assert_eq!(
            code(&r.ctx, args.clone()).await,
            ErrorCode::LimitExceeded,
            "{args}"
        );
    }
    for args in [
        json!({"seconds": 0}),
        json!({"seconds": -1}),
        json!({"depth": 0}),
        json!({"multipv": 0}),
        json!({"candidates": []}),
        json!({"insert": {"lines": 1}}),
        json!({"node": [1]}),
    ] {
        assert_eq!(
            code(&r.ctx, args.clone()).await,
            ErrorCode::InvalidArguments,
            "{args}"
        );
    }
    assert_eq!(
        code(&r.ctx, json!({"fen": "nonsense"})).await,
        ErrorCode::InvalidPosition
    );
    assert_eq!(
        code(&r.ctx, json!({"moves": ["e5"]})).await,
        ErrorCode::IllegalMove
    );
    assert_eq!(
        code(&r.ctx, json!({"candidates": ["Ke5"]})).await,
        ErrorCode::IllegalMove
    );
    assert_eq!(r.starts.load(Ordering::SeqCst), 0, "nothing was started");
}

#[tokio::test(start_paused = true)]
async fn an_unknown_engine_lists_the_valid_names() {
    let r = rig();
    let Err(CallError::Tool(error)) =
        run(&r.ctx, "engine_analyze", json!({"engine": "/bin/sh"})).await
    else {
        panic!("expected an error");
    };
    assert_eq!(error.code(), ErrorCode::EngineUnavailable);
    assert!(error.hint().is_some_and(|h| h.contains("Fake")));
    // The name is matched without regard to case.
    ok(&r.ctx, json!({"engine": "fake", "depth": 1})).await;
}

#[tokio::test(start_paused = true)]
async fn a_finished_game_is_answered_without_an_engine() {
    let r = rig();
    // Fool's mate: White is mated.
    let mated = ok(&r.ctx, json!({"moves": ["f3", "e5", "g4", "Qh4"]})).await;
    assert_eq!(mated["status"], "checkmate");
    assert_eq!(mated["lines"], json!([]));
    let stale = ok(&r.ctx, json!({"fen": "7k/5Q2/6K1/8/8/8/8/8 b - - 0 1"})).await;
    assert_eq!(stale["status"], "stalemate");
    assert_eq!(r.starts.load(Ordering::SeqCst), 0);
}

#[tokio::test(start_paused = true)]
async fn lines_carry_san_uci_and_white_scores() {
    let r = rig();
    let out = ok(&r.ctx, json!({"depth": 3, "multipv": 2})).await;
    assert_eq!(out["engine"]["id"], "Fake");
    assert_eq!(out["engine"]["name"], "Fake");
    assert_eq!(out["status"], "ongoing");
    assert_eq!(out["partial"], false);
    let lines = out["lines"].as_array().expect("lines");
    assert_eq!(lines.len(), 2);
    assert_eq!(lines[0]["rank"], 1);
    let san = lines[0]["pv_san"].as_array().expect("pv");
    let uci = lines[0]["pv_uci"].as_array().expect("pv");
    assert!(!san.is_empty() && san.len() == uci.len());
    assert_eq!(out["depth"], 3);
    // The fake line is valid from the start position.
    let check =
        mychess_app::llm_tools::call("moves_validate", &json!({"moves": lines[0]["pv_uci"]}))
            .expect("validate");
    assert_eq!(check.structured["valid"], true);
    let first = lines[0]["score"].clone();
    assert_eq!(
        first["text"], first["side_to_move"],
        "White to move: same text"
    );
}

#[tokio::test(start_paused = true)]
async fn black_to_move_flips_only_the_side_to_move_text() {
    let r = rig();
    let out = ok(&r.ctx, json!({"moves": ["e4"], "depth": 2, "multipv": 1})).await;
    let score = &out["lines"][0]["score"];
    let cp = score["cp"].as_i64().expect("cp");
    let (white, side) = (
        score["text"].as_str().expect("text"),
        score["side_to_move"].as_str().expect("text"),
    );
    // White's point of view is the value reported; Black's text is negated.
    assert_eq!(
        white,
        format!(
            "{}{}.{:02}",
            if cp < 0 { '-' } else { '+' },
            cp.abs() / 100,
            cp.abs() % 100
        )
    );
    if cp != 0 {
        assert_ne!(white, side);
        assert_eq!(
            white.trim_start_matches(['+', '-']),
            side.trim_start_matches(['+', '-'])
        );
    }
}

#[tokio::test(start_paused = true)]
async fn candidates_restrict_the_search() {
    let r = rig();
    let out = ok(
        &r.ctx,
        json!({"depth": 2, "multipv": 1, "candidates": ["a3", "h3"]}),
    )
    .await;
    let first = out["lines"][0]["pv_san"][0].as_str().expect("move");
    assert!(first == "a3" || first == "h3", "{first}");
    let sent = r.scripted[0].1.received().join("\n");
    assert!(sent.contains("searchmoves"), "{sent}");
}

#[tokio::test(start_paused = true)]
async fn the_engine_is_reused_between_calls() {
    let r = rig();
    ok(&r.ctx, json!({"depth": 1})).await;
    ok(&r.ctx, json!({"depth": 1, "multipv": 1})).await;
    assert_eq!(r.starts.load(Ordering::SeqCst), 1);
    assert_eq!(r.pool.alive_count(), 1);
}

#[tokio::test(start_paused = true)]
async fn dropping_a_search_stops_the_engine_and_keeps_the_pool_usable() {
    let r = rig_with(
        vec![("Fake", ScriptedEngine::builder())],
        EngineLimits::new(30, 2, 64),
    );
    let call = run(&r.ctx, "engine_analyze", json!({"seconds": 20}));
    let abandoned = tokio::time::timeout(Duration::from_millis(500), call).await;
    assert!(abandoned.is_err(), "the search was still running");
    let again = ok(&r.ctx, json!({"depth": 2, "multipv": 1})).await;
    assert_eq!(again["partial"], false);
    assert!(
        !again["lines"][0]["pv_san"]
            .as_array()
            .expect("pv")
            .is_empty()
    );
    assert_eq!(r.starts.load(Ordering::SeqCst), 1, "same process");
    let sent = r.scripted[0].1.received();
    assert!(sent.iter().any(|l| l == "stop"), "{sent:?}");
}

#[tokio::test(start_paused = true)]
async fn a_search_past_the_deadline_is_partial_and_the_engine_stays_ready() {
    let r = rig();
    // The fake ignores `nodes`: it searches until stopped.
    let out = ok(&r.ctx, json!({"nodes": 1000, "multipv": 1})).await;
    assert_eq!(out["partial"], true);
    assert!(!out["lines"].as_array().expect("lines").is_empty());
    let next = ok(&r.ctx, json!({"depth": 2, "multipv": 1})).await;
    assert_eq!(next["partial"], false);
    assert_eq!(r.starts.load(Ordering::SeqCst), 1);
}

#[tokio::test(start_paused = true)]
async fn an_engine_that_dies_is_engine_failed_and_leaves_the_pool() {
    let r = rig_with(
        vec![("Fake", ScriptedEngine::builder().crash_after_go())],
        EngineLimits::new(1, 2, 64),
    );
    assert_eq!(
        code(&r.ctx, json!({"depth": 2})).await,
        ErrorCode::EngineFailed
    );
    assert_eq!(r.pool.alive_count(), 0);
    assert!(!r.pool.is_running("fake"));
}

#[tokio::test(start_paused = true)]
async fn an_engine_that_does_not_start_is_unavailable() {
    let r = rig_with(
        vec![("Fake", ScriptedEngine::builder().silent())],
        EngineLimits::new(1, 2, 64),
    );
    assert_eq!(
        code(&r.ctx, json!({"depth": 2})).await,
        ErrorCode::EngineUnavailable
    );
    assert_eq!(r.pool.alive_count(), 0);
}

#[tokio::test(start_paused = true)]
async fn searches_on_one_engine_queue_up() {
    let r = rig();
    let a = ok(&r.ctx, json!({"depth": 2, "multipv": 1}));
    let b = ok(&r.ctx, json!({"depth": 3, "multipv": 1}));
    let (a, b) = tokio::join!(a, b);
    assert_eq!(a["depth"], 2);
    assert_eq!(b["depth"], 3);
    assert_eq!(r.starts.load(Ordering::SeqCst), 1);
}

#[tokio::test(start_paused = true)]
async fn at_most_two_engines_live_and_the_oldest_idle_one_ends() {
    let r = rig_with(
        vec![
            ("A", ScriptedEngine::builder()),
            ("B", ScriptedEngine::builder()),
            ("C", ScriptedEngine::builder()),
        ],
        EngineLimits::new(1, 2, 64),
    );
    for name in ["A", "B"] {
        ok(&r.ctx, json!({"engine": name, "depth": 1})).await;
        tokio::time::advance(Duration::from_secs(1)).await;
    }
    assert_eq!(r.pool.alive_count(), 2);
    ok(&r.ctx, json!({"engine": "C", "depth": 1})).await;
    assert_eq!(r.pool.alive_count(), 2);
    assert!(!r.pool.is_running("A"), "the oldest idle engine ended");
    assert!(r.pool.is_running("B") && r.pool.is_running("C"));
}

#[tokio::test(start_paused = true)]
async fn an_idle_engine_ends_after_five_minutes() {
    let r = rig();
    ok(&r.ctx, json!({"depth": 1})).await;
    assert!(r.pool.is_running("Fake"));
    tokio::time::advance(Duration::from_secs(299)).await;
    tokio::task::yield_now().await;
    assert!(r.pool.is_running("Fake"), "not yet");
    tokio::time::advance(Duration::from_secs(2)).await;
    for _ in 0..20 {
        tokio::task::yield_now().await;
    }
    assert!(!r.pool.is_running("Fake"));
    // A later call starts it again.
    ok(&r.ctx, json!({"depth": 1})).await;
    assert_eq!(r.starts.load(Ordering::SeqCst), 2);
}

#[tokio::test(start_paused = true)]
async fn shutdown_ends_every_engine_and_the_pool_can_start_again() {
    let r = rig();
    ok(&r.ctx, json!({"depth": 1})).await;
    r.pool.shutdown().await;
    assert_eq!(r.pool.alive_count(), 0);
    ok(&r.ctx, json!({"depth": 1})).await;
    assert_eq!(r.pool.alive_count(), 1);
}

#[tokio::test(start_paused = true)]
async fn the_pure_tools_still_answer_through_call_async() {
    let r = rig();
    let out = run(&r.ctx, "position_describe", json!({}))
        .await
        .expect("describe");
    assert_eq!(out.structured["side_to_move"], "white");
    // The synchronous entry refuses the engine tools with a hint.
    let sync = mychess_app::llm_tools::call("engine_list", &json!({}));
    assert!(matches!(sync, Err(CallError::Tool(e)) if e.code() == ErrorCode::NotAvailable));
}

/// Real engine: `MYCHESS_TEST_ENGINE=/path/to/stockfish cargo test ... -- --ignored`.
#[tokio::test]
#[ignore = "needs a real engine in MYCHESS_TEST_ENGINE"]
async fn a_real_engine_analyzes_the_start_position() {
    let Some(path) = std::env::var_os("MYCHESS_TEST_ENGINE") else {
        return;
    };
    let config = EngineConfig::new(path);
    let engine = AllowedEngine::new("real", config);
    let ctx = ToolContext::new(
        vec![engine],
        None,
        EngineLimits::default(),
        EnginePool::new(),
    );
    let out = ok(&ctx, json!({"seconds": 1, "multipv": 2})).await;
    assert!(!out["lines"].as_array().expect("lines").is_empty());
    ctx.pool().shutdown().await;
}

#[tokio::test(start_paused = true)]
async fn a_different_configuration_restarts_the_reused_process() {
    let r = rig();
    ok(&r.ctx, json!({"depth": 1})).await;
    let with_threads = |n: i64| {
        let mut config = EngineConfig::new("Fake").with_name("Fake");
        config.options = vec![("Threads".to_owned(), mychess_engine::OptionValue::Int(n))];
        ToolContext::new(
            vec![AllowedEngine::new("Fake", config).with_available(true)],
            None,
            EngineLimits::new(1, 8, 64),
            r.pool.clone(),
        )
    };
    ok(&with_threads(2), json!({"depth": 1})).await;
    assert_eq!(r.starts.load(Ordering::SeqCst), 2);
    ok(&with_threads(2), json!({"depth": 1})).await;
    assert_eq!(r.starts.load(Ordering::SeqCst), 2, "same configuration");
    ok(&with_threads(4), json!({"depth": 1})).await;
    assert_eq!(r.starts.load(Ordering::SeqCst), 3);
    assert_eq!(r.pool.alive_count(), 1);
}

#[tokio::test(start_paused = true)]
async fn a_search_shorter_than_a_millisecond_is_refused() {
    let r = rig();
    assert_eq!(
        code(&r.ctx, json!({"seconds": 0.0004})).await,
        ErrorCode::InvalidArguments
    );
    assert_eq!(r.starts.load(Ordering::SeqCst), 0);
}
