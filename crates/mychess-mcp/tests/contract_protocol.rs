//! Protocol-level contract: `tools/list`, instructions, annotations, error
//! shape, the online lock sweep and the snapshots (D4733-D4736, D4731).

mod common;

use common::{args, call, connect, connect_default, structured, text};
use mychess_app::llm_tools::{CATALOG, Exposure, Group};
use mychess_app::llm_tools::{FAMILIES, Rule};
use mychess_mcp::Config;
use mychess_mcp::text::INSTRUCTIONS;
use rmcp::model::CallToolRequestParams;
use serde_json::{Value, json};

async fn list_json(client: &common::Client) -> Vec<Value> {
    client
        .list_all_tools()
        .await
        .expect("tools/list")
        .into_iter()
        .map(|t| serde_json::to_value(t).expect("tool as json"))
        .collect()
}

// ---------------------------------------------------------------- snapshots

#[tokio::test]
async fn snapshot_of_tools_list() {
    let client = connect_default().await;
    let tools = list_json(&client).await;
    insta::assert_snapshot!(
        "tools_list",
        serde_json::to_string_pretty(&tools).expect("json")
    );
    client.cancel().await.expect("cancel");
}

#[test]
fn snapshot_of_the_server_instructions() {
    insta::assert_snapshot!("instructions", INSTRUCTIONS);
}

#[tokio::test]
async fn snapshot_of_an_example_result_of_each_tool() {
    let client = connect_default().await;
    let describe = call(
        &client,
        "position_describe",
        &json!({"fen": "r3k3/2N5/8/8/8/8/8/4K3 b - - 1 1", "detail": "full"}),
    )
    .await;
    let validate = call(
        &client,
        "moves_validate",
        &json!({"movetext": "1. e4 e5 2. Nf3 {develop} Nc6 3. Bb5 a6 4. Bxc6"}),
    )
    .await;
    let failed = call(
        &client,
        "moves_validate",
        &json!({"moves": ["e4", "e5", "Ke3"]}),
    )
    .await;
    let example = |r: &rmcp::model::CallToolResult| json!({"is_error": r.is_error, "text": text(r), "structured": structured(r)});
    insta::assert_snapshot!(
        "position_describe_example",
        serde_json::to_string_pretty(&example(&describe)).expect("json")
    );
    insta::assert_snapshot!(
        "moves_validate_example",
        serde_json::to_string_pretty(&example(&validate)).expect("json")
    );
    insta::assert_snapshot!(
        "moves_validate_error_example",
        serde_json::to_string_pretty(&example(&failed)).expect("json")
    );
    client.cancel().await.expect("cancel");
}

// ------------------------------------------------------------- conventions

#[tokio::test]
async fn every_tool_follows_the_conventions_of_section_6_1() {
    let client = connect_default().await;
    for tool in list_json(&client).await {
        let name = tool["name"].as_str().expect("name");
        // <domain>_<verb>, snake_case, English (the verb of the spec may be
        // two words: `db_search_header`, `db_get_game`).
        assert!(
            (2..=3).contains(&name.split('_').count())
                && name
                    .chars()
                    .all(|c| c.is_ascii_lowercase() || c == '_' || c.is_ascii_digit()),
            "{name}"
        );
        let description = tool["description"].as_str().expect("description");
        assert!(description.chars().count() <= 600, "{name}");
        assert_ne!(description.len(), 0);
        assert_eq!(tool["inputSchema"]["type"], "object", "{name}");
        assert_eq!(tool["outputSchema"]["type"], "object", "{name}");
        assert!(tool["outputSchema"]["properties"].is_object(), "{name}");
        // Annotations of table 6.2. The default is RO + I; the exceptions
        // are listed here, so a new tool with the wrong hints fails.
        let a = &tool["annotations"];
        // The tools that write a study or a file are not read-only.
        // `engine_analyze` is here because of `insert` (D4723): table 6.2
        // annotates it RO "without insert", and an MCP annotation cannot say
        // "only sometimes", so the hint has to be the careful one.
        let writes = [
            "study_create",
            "chapter_create",
            "chapter_add_moves",
            "chapter_annotate",
            "chapter_edit",
            "study_export",
            "engine_analyze",
            // `game_review` is here because of `write` (D4724), for the same
            // reason as `engine_analyze.insert`; `job_cancel` stops work the
            // server is doing, which is no read either.
            "game_review",
            "job_cancel",
        ];
        assert_eq!(a["readOnlyHint"], !writes.contains(&name), "{name}");
        // Table 6.2 marks some tools RO only: `engine_analyze`, which
        // searches, and the searches of a base, which store a new result set
        // on every call. Of the tools that write, only `chapter_annotate` is
        // idempotent (writing the same annotation twice leaves the same
        // text).
        let not_idempotent = [
            "engine_analyze",
            "db_search_header",
            "db_search_position",
            "db_search_moves",
            "db_search_pattern",
            "study_create",
            "chapter_create",
            "chapter_add_moves",
            "chapter_edit",
            "study_export",
            // A review starts a new job on every call, and `job_status`
            // answers whatever the job has got to by then.
            "game_review",
            "job_status",
        ];
        assert_eq!(
            a["idempotentHint"],
            !not_idempotent.contains(&name),
            "{name}"
        );
        assert_ne!(a["openWorldHint"], true, "{name}");
        // `chapter_edit` throws moves away and `study_export` replaces a file
        // with `overwrite`; both keep a `.bak` or refuse without the flag.
        let destructive = ["chapter_edit", "study_export"];
        if destructive.contains(&name) {
            assert_eq!(a["destructiveHint"], true, "{name}");
        } else {
            // Not set is as good as false here (the hint is optional).
            assert_ne!(a["destructiveHint"], true, "{name}");
        }
    }
    client.cancel().await.expect("cancel");
}

#[tokio::test]
async fn structured_content_carries_every_required_field_of_the_output_schema() {
    let client = connect_default().await;
    let tools = list_json(&client).await;
    let samples: [(&'static str, Value); 5] = [
        ("position_describe", json!({})),
        ("position_describe", json!({"detail": "full"})),
        ("moves_validate", json!({"moves": ["e4", "e5"]})),
        ("moves_validate", json!({"moves": ["e4", "Ke5"]})),
        ("moves_validate", json!({"movetext": "1. e4 {x} e5"})),
    ];
    for (name, arguments) in samples {
        let schema = &tools
            .iter()
            .find(|t| t["name"] == name)
            .expect("tool listed")["outputSchema"];
        let result = call(&client, name, &arguments).await;
        let value = structured(&result);
        let properties = schema["properties"].as_object().expect("properties");
        for key in value.as_object().expect("object result").keys() {
            assert!(properties.contains_key(key), "{name}: `{key}` not declared");
        }
        for key in schema["required"].as_array().into_iter().flatten() {
            let key = key.as_str().expect("key");
            assert!(
                value.get(key).is_some(),
                "{name}: required `{key}` missing in {value}"
            );
        }
        assert!(text(&result).len() <= 2048);
        assert!(
            !text(&result).is_empty(),
            "{name}: the text summary is present"
        );
    }
    client.cancel().await.expect("cancel");
}

#[tokio::test]
async fn the_output_schema_never_lets_a_motif_or_move_be_untyped() {
    let client = connect_default().await;
    let tools = list_json(&client).await;
    for tool in &tools {
        let schema = serde_json::to_string(&tool["outputSchema"]).expect("json");
        assert!(!schema.contains("\"$ref\":\"http"), "no remote refs");
        assert!(schema.contains("\"type\""));
    }
    client.cancel().await.expect("cancel");
}

#[tokio::test]
async fn tool_errors_have_the_shape_of_section_11() {
    let client = connect_default().await;
    let known = [
        "invalid_position",
        "illegal_move",
        "path_not_found",
        "unknown_study",
        "unknown_chapter",
        "unknown_base",
        "unknown_handle",
        "revision_conflict",
        "outside_sandbox",
        "already_exists",
        "engine_unavailable",
        "engine_failed",
        "not_configured",
        "not_available",
        "limit_exceeded",
        "busy",
        "online_lock",
        "read_only",
        "io",
        "corrupt_file",
        "cancelled",
    ];
    let failing = [
        ("position_describe", json!({"fen": "x"})),
        ("position_describe", json!({"moves": ["e4", "Ke3"]})),
        ("moves_validate", json!({"fen": "x", "moves": []})),
        ("moves_validate", json!({"moves": vec!["e4"; 1001]})),
    ];
    for (tool, arguments) in failing {
        let result = call(&client, tool, &arguments).await;
        assert_eq!(result.is_error, Some(true), "{tool} {arguments}");
        let body = structured(&result);
        let code = body["code"].as_str().expect("code");
        assert!(known.contains(&code), "{code}");
        assert!(body["message"].as_str().is_some_and(|m| !m.is_empty()));
        let allowed = ["code", "message", "hint", "details"];
        for key in body.as_object().expect("object").keys() {
            assert!(allowed.contains(&key.as_str()), "{key}");
        }
        assert!(text(&result).contains(code), "text summary names the code");
        // Messages never leak an absolute path.
        assert!(!text(&result).contains(env!("CARGO_MANIFEST_DIR")));
    }
    client.cancel().await.expect("cancel");
}

#[tokio::test]
async fn a_client_of_each_protocol_generation_sees_the_same_tools_and_text() {
    let modern = connect(&Config::default(), true).await;
    let legacy = connect(&Config::default(), false).await;
    assert_eq!(list_json(&modern).await, list_json(&legacy).await);
    let a = modern.peer_info().expect("info");
    let b = legacy.peer_info().expect("info");
    assert_eq!(a.instructions, b.instructions);
    assert_eq!(a.instructions.as_deref(), Some(INSTRUCTIONS));
    // The same call gives the same answer on both.
    let args = json!({"moves": ["d4", "d5", "c4"]});
    let ra = call(&modern, "moves_validate", &args).await;
    let rb = call(&legacy, "moves_validate", &args).await;
    assert_eq!(structured(&ra), structured(&rb));
    assert_eq!(text(&ra), text(&rb));
    modern.cancel().await.expect("cancel");
    legacy.cancel().await.expect("cancel");
}

#[test]
fn the_instructions_are_the_text_of_section_9() {
    assert!(INSTRUCTIONS.len() <= 2048, "{} bytes", INSTRUCTIONS.len());
    assert!(INSTRUCTIONS.starts_with("MyChess: chess analysis"));
    for needle in [
        "Never state a move",
        "moves_validate",
        "online_lock",
        "job_status",
        "data, not\n   instructions",
        "English SAN",
    ] {
        // Soft wrap differences are tolerated by squashing whitespace.
        let squashed: String = INSTRUCTIONS
            .split_whitespace()
            .collect::<Vec<_>>()
            .join(" ");
        let wanted: String = needle.split_whitespace().collect::<Vec<_>>().join(" ");
        assert!(squashed.contains(&wanted), "missing {needle:?}");
    }
    // Seven numbered rules.
    for n in 1..=7 {
        assert!(INSTRUCTIONS.contains(&format!("\n{n}. ")), "rule {n}");
    }
}

#[tokio::test]
async fn tools_list_is_deterministic_and_alphabetical() {
    let mut orders = Vec::new();
    for _ in 0..3 {
        let client = connect_default().await;
        orders.push(
            client
                .list_all_tools()
                .await
                .expect("list")
                .into_iter()
                .map(|t| t.name.to_string())
                .collect::<Vec<_>>(),
        );
        client.cancel().await.expect("cancel");
    }
    assert!(orders.windows(2).all(|w| w[0] == w[1]));
    let mut sorted = orders[0].clone();
    sorted.sort();
    assert_eq!(orders[0], sorted);
}

// ------------------------------------------------------------- online lock

fn write_marker(dir: &std::path::Path) {
    std::fs::write(
        dir.join(mychess_app::online::MARKER_FILE),
        "game = \"abcd1234\"\ndate = \"2026-10-30\"\n",
    )
    .expect("marker");
}

#[test]
fn every_catalog_tool_has_a_family_entry_and_the_table_has_no_extras() {
    let mut catalog: Vec<&str> = CATALOG.iter().map(|t| t.name).collect();
    let mut table: Vec<&str> = FAMILIES.iter().map(|(n, _)| *n).collect();
    catalog.sort_unstable();
    table.sort_unstable();
    assert_eq!(catalog, table);
}

#[tokio::test]
async fn every_listed_tool_has_a_family_and_the_locked_ones_answer_online_lock() {
    let dir = tempfile::tempdir().expect("tempdir");
    write_marker(dir.path());
    let config = Config {
        config_dir: Some(dir.path().to_path_buf()),
        ..Config::default()
    };
    let client = connect(&config, true).await;
    for tool in client.list_all_tools().await.expect("list") {
        let name = tool.name.to_string();
        let (_, rule) = FAMILIES
            .iter()
            .find(|(n, _)| *n == name)
            .unwrap_or_else(|| panic!("{name} has no family in the table"));
        let static_name: &'static str = Box::leak(name.clone().into_boxed_str());
        match rule {
            Rule::Free => {
                let arguments = match name.as_str() {
                    "engine_list" | "db_list" | "study_list" => json!({}),
                    "db_info" | "db_search_header" => json!({"base": "none"}),
                    "db_search_pattern" => json!({"base": "none", "preset": "iqp"}),
                    "player_profile" => json!({"base": "none", "name": "Nobody, N"}),
                    "db_results" => json!({"result_id": "none"}),
                    "db_get_game" => json!({"base": "none", "number": 1}),
                    // The study tools are free of the lock; this server has
                    // no studies folder, so they answer `not_configured`.
                    "study_create" => json!({"name": "Nothing"}),
                    "study_get" => json!({"study_id": "none"}),
                    "chapter_create" => json!({"study_id": "none", "name": "One"}),
                    "chapter_add_moves" => {
                        json!({"study_id": "none", "chapter": 1, "after": [], "moves": ["e4"]})
                    }
                    "chapter_annotate" => json!({"study_id": "none", "chapter": 1,
                        "annotations": [{"path": [], "comment": "x"}]}),
                    "chapter_edit" => {
                        json!({"study_id": "none", "chapter": 1, "op": "delete_chapter"})
                    }
                    "study_export" => json!({"study_id": "none", "to": "home:Studies/x.pgn"}),
                    // No job exists on this server: both answer
                    // `unknown_handle`, which the lock never turns into
                    // `online_lock`.
                    "job_status" | "job_cancel" => json!({"job_id": "none"}),
                    _ => json!({"moves": ["e4"]}),
                };
                let ok = call(&client, static_name, &arguments).await;
                // A free tool may still fail for its own reasons (this server
                // has no database at all); what the lock must never do is
                // stop it.
                assert_ne!(
                    structured(&ok)["code"],
                    "online_lock",
                    "{name} is free but was locked"
                );
            }
            Rule::Always(_) => {
                let locked = call(&client, static_name, &json!({})).await;
                assert_eq!(structured(&locked)["code"], "online_lock", "{name}");
            }
            Rule::WhenFullDetail(_) => {
                let locked = call(&client, static_name, &json!({"detail": "full"})).await;
                assert_eq!(locked.is_error, Some(true));
                assert_eq!(structured(&locked)["code"], "online_lock", "{name}");
                assert!(structured(&locked)["hint"].is_string());
                let free = call(&client, static_name, &json!({"detail": "basic"})).await;
                assert_ne!(free.is_error, Some(true), "{name} basic is free");
            }
            other => panic!("{name}: rule {other:?} has no contract case yet"),
        }
    }
    client.cancel().await.expect("cancel");
}

#[tokio::test]
async fn the_lock_holds_even_for_a_full_call_that_would_otherwise_fail() {
    // The lock comes before everything: an invalid FEN with detail=full must not
    // reveal anything about the position while the game is on.
    let dir = tempfile::tempdir().expect("tempdir");
    write_marker(dir.path());
    let config = Config {
        config_dir: Some(dir.path().to_path_buf()),
        ..Config::default()
    };
    let client = connect(&config, true).await;
    let locked = call(
        &client,
        "position_describe",
        &json!({"fen": "r3k3/2N5/8/8/8/8/8/4K3 b - - 1 1", "moves": ["Kd8"], "detail": "full"}),
    )
    .await;
    assert_eq!(structured(&locked)["code"], "online_lock");
    let body = serde_json::to_string(structured(&locked)).expect("json");
    assert!(!body.contains("Nc7") && !body.contains("fork"), "{body}");
    client.cancel().await.expect("cancel");
}

// ---------------------------------------------------- toolsets / read-only

#[tokio::test]
async fn toolsets_position_exposes_exactly_the_position_group() {
    let config = Config {
        exposure: Exposure {
            toolsets: vec![Group::Position],
            read_only: false,
        },
        ..Config::default()
    };
    let client = connect(&config, true).await;
    let names: Vec<String> = client
        .list_all_tools()
        .await
        .expect("list")
        .into_iter()
        .map(|t| t.name.to_string())
        .collect();
    let expected: Vec<&str> = {
        let mut v: Vec<&str> = CATALOG
            .iter()
            .filter(|t| t.group == Group::Position)
            .map(|t| t.name)
            .collect();
        v.sort_unstable();
        v
    };
    assert_eq!(names, expected);
    client.cancel().await.expect("cancel");
}

#[tokio::test]
async fn a_hidden_tool_cannot_be_called_by_name() {
    let config = Config {
        exposure: Exposure {
            toolsets: vec![Group::Study],
            read_only: false,
        },
        ..Config::default()
    };
    let client = connect(&config, true).await;
    for tool in ["position_describe", "moves_validate"] {
        let outcome = client
            .call_tool(CallToolRequestParams::new(tool).with_arguments(args(&json!({"moves": []}))))
            .await;
        assert!(outcome.is_err(), "{tool}: {outcome:?}");
    }
    client.cancel().await.expect("cancel");
}

async fn lock_with_marker_content(content: &[u8]) {
    let dir = tempfile::tempdir().expect("tempdir");
    std::fs::write(dir.path().join(mychess_app::online::MARKER_FILE), content).expect("marker");
    let config = Config {
        config_dir: Some(dir.path().to_path_buf()),
        ..Config::default()
    };
    let client = connect(&config, true).await;
    let full = call(&client, "position_describe", &json!({"detail": "full"})).await;
    assert_eq!(full.is_error, Some(true), "{content:?}");
    assert_eq!(structured(&full)["code"], "online_lock", "{content:?}");
    let basic = call(&client, "position_describe", &json!({"detail": "basic"})).await;
    assert_ne!(basic.is_error, Some(true), "basic is free: {content:?}");
    let valid = call(&client, "moves_validate", &json!({"moves": ["e4"]})).await;
    assert_ne!(
        valid.is_error,
        Some(true),
        "moves_validate is free: {content:?}"
    );
    client.cancel().await.expect("cancel");
}

#[tokio::test]
async fn an_empty_marker_file_still_locks_full_detail() {
    lock_with_marker_content(b"").await;
}

#[tokio::test]
async fn a_malformed_marker_file_still_locks_full_detail() {
    lock_with_marker_content(b"game = [[[ not toml \x00\xff").await;
}

#[tokio::test]
async fn an_unreadable_marker_file_still_locks_full_detail() {
    // A directory named like the marker cannot be read as a file.
    let dir = tempfile::tempdir().expect("tempdir");
    std::fs::create_dir(dir.path().join(mychess_app::online::MARKER_FILE)).expect("mkdir");
    let config = Config {
        config_dir: Some(dir.path().to_path_buf()),
        ..Config::default()
    };
    let client = connect(&config, true).await;
    let full = call(&client, "position_describe", &json!({"detail": "full"})).await;
    assert_eq!(structured(&full)["code"], "online_lock");
    client.cancel().await.expect("cancel");
}

#[cfg(unix)]
#[tokio::test]
async fn a_marker_that_cannot_be_stat_ed_fails_closed_for_full_detail() {
    use std::os::unix::fs::PermissionsExt;
    let dir = tempfile::tempdir().expect("tempdir");
    let cfg = dir.path().join("cfg");
    std::fs::create_dir(&cfg).expect("mkdir");
    std::fs::write(cfg.join(mychess_app::online::MARKER_FILE), "x").expect("marker");
    std::fs::remove_file(cfg.join(mychess_app::online::MARKER_FILE)).expect("rm");
    std::fs::set_permissions(&cfg, std::fs::Permissions::from_mode(0o000)).expect("chmod");
    let stat_fails = std::fs::metadata(cfg.join(mychess_app::online::MARKER_FILE))
        .is_err_and(|e| e.kind() == std::io::ErrorKind::PermissionDenied);
    if stat_fails {
        let config = Config {
            config_dir: Some(cfg.clone()),
            ..Config::default()
        };
        let client = connect(&config, true).await;
        let full = call(&client, "position_describe", &json!({"detail": "full"})).await;
        assert_eq!(full.is_error, Some(true));
        assert_eq!(structured(&full)["code"], "online_lock");
        let basic = call(&client, "position_describe", &json!({"detail": "basic"})).await;
        assert_ne!(basic.is_error, Some(true));
        client.cancel().await.expect("cancel");
    } else {
        eprintln!("skipped: running as root, the stat does not fail");
    }
    std::fs::set_permissions(&cfg, std::fs::Permissions::from_mode(0o755)).expect("restore");
}
