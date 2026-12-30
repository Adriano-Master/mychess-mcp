//! Server and `rmcp` client talking through an in-memory pipe (spec 13).

use mychess_app::llm_tools::{Exposure, Group};
use mychess_mcp::text::INSTRUCTIONS;
use mychess_mcp::{Config, MyChessServer};
use rmcp::model::{
    CallToolRequestParams, CallToolResult, ClientCapabilities, ClientConfig, Implementation,
    ProtocolVersion,
};
use rmcp::service::RunningService;
use rmcp::{ClientHandler, ClientLifecycleMode, ClientServiceExt, RoleClient, ServiceExt};
use serde_json::{Value, json};

#[derive(Clone, Default)]
struct TestClient;

impl ClientHandler for TestClient {
    fn get_info(&self) -> ClientConfig {
        ClientConfig::new(
            ClientCapabilities::default(),
            Implementation::new("test-client", "0.0.0"),
        )
    }
}

type Client = RunningService<RoleClient, TestClient>;

async fn connect(config: &Config, discover: bool) -> Client {
    let (server_end, client_end) = tokio::io::duplex(1 << 20);
    let server = MyChessServer::new(config);
    tokio::spawn(async move {
        if let Ok(running) = server.serve(server_end).await {
            drop(running.waiting().await);
        }
    });
    if discover {
        TestClient
            .serve_with_lifecycle(
                client_end,
                ClientLifecycleMode::Discover {
                    preferred_versions: vec![ProtocolVersion::V_2026_07_28],
                },
            )
            .await
            .expect("client connects with server/discover")
    } else {
        TestClient
            .serve(client_end)
            .await
            .expect("client connects with initialize")
    }
}

fn args(value: &Value) -> serde_json::Map<String, Value> {
    value.as_object().cloned().expect("object")
}

async fn call(client: &Client, tool: &'static str, arguments: &Value) -> CallToolResult {
    client
        .call_tool(CallToolRequestParams::new(tool).with_arguments(args(arguments)))
        .await
        .expect("the call returns a result")
}

fn text(result: &CallToolResult) -> String {
    result
        .content
        .iter()
        .filter_map(|c| c.as_text().map(|t| t.text.clone()))
        .collect::<Vec<_>>()
        .join("\n")
}

fn structured(result: &CallToolResult) -> &Value {
    result
        .structured_content
        .as_ref()
        .expect("structuredContent")
}

#[tokio::test]
async fn discover_gives_instructions_and_the_tool_list() {
    let client = connect(&Config::default(), true).await;
    let info = client.peer_info().expect("peer info");
    assert_eq!(info.protocol_version, ProtocolVersion::V_2026_07_28);
    assert_eq!(info.instructions.as_deref(), Some(INSTRUCTIONS));
    assert!(
        info.instructions
            .as_deref()
            .is_some_and(|i| i.len() <= 2048)
    );
    assert!(info.capabilities.tools.is_some());
    let name = info.server_info.as_ref().map(|i| i.name.as_str());
    assert_eq!(name, Some("mychess-mcp"));

    let tools = client.list_all_tools().await.expect("tools/list");
    let names: Vec<&str> = tools.iter().map(|t| t.name.as_ref()).collect();
    // The rmcp router lists tools in alphabetical order (D4753).
    assert_eq!(
        names,
        [
            "chapter_add_moves",
            "chapter_annotate",
            "chapter_create",
            "chapter_edit",
            "db_get_game",
            "db_info",
            "db_list",
            "db_results",
            "db_search_header",
            "db_search_moves",
            "db_search_pattern",
            "db_search_position",
            "endgame_probe",
            "engine_analyze",
            "engine_list",
            "game_review",
            "job_cancel",
            "job_status",
            "moves_validate",
            "opening_explore",
            "opening_identify",
            "opening_novelty",
            "player_profile",
            "position_describe",
            "study_create",
            "study_export",
            "study_get",
            "study_list"
        ]
    );
    for tool in &tools {
        let description = tool.description.as_deref().expect("description");
        assert!(description.chars().count() <= 600, "{}", tool.name);
        let annotations = tool.annotations.as_ref().expect("annotations");
        // The tools that write a study or a file are not read-only (6.2).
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
            // `game_review` writes with `write` (D4724), as
            // `engine_analyze` does with `insert`; `job_cancel` stops work.
            "game_review",
            "job_cancel",
        ];
        assert_eq!(
            annotations.read_only_hint,
            Some(!writes.contains(&tool.name.as_ref())),
            "{}",
            tool.name
        );
        // Table 6.2 marks `engine_analyze` and the searches of a base RO
        // only: one searches, the others store a new result set every time.
        // Of the tools that write, only `chapter_annotate` is idempotent.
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
            // A review starts a new job every time, and `job_status` answers
            // whatever the job has got to by then.
            "game_review",
            "job_status",
        ];
        assert_eq!(
            annotations.idempotent_hint,
            Some(!not_idempotent.contains(&tool.name.as_ref())),
            "{}",
            tool.name
        );
        assert_ne!(annotations.open_world_hint, Some(true), "{}", tool.name);
        assert!(
            tool.output_schema.is_some(),
            "{} has an outputSchema",
            tool.name
        );
        assert_eq!(
            tool.input_schema.get("type").and_then(Value::as_str),
            Some("object")
        );
    }
    client.cancel().await.expect("cancel");
}

#[tokio::test]
async fn a_legacy_client_initializes_and_lists_the_same_tools() {
    let modern = connect(&Config::default(), true).await;
    let legacy = connect(&Config::default(), false).await;
    let info = legacy.peer_info().expect("peer info");
    assert_eq!(info.instructions.as_deref(), Some(INSTRUCTIONS));
    let a = modern.list_all_tools().await.expect("modern list");
    let b = legacy.list_all_tools().await.expect("legacy list");
    assert_eq!(
        a.iter().map(|t| t.name.to_string()).collect::<Vec<_>>(),
        b.iter().map(|t| t.name.to_string()).collect::<Vec<_>>()
    );
    modern.cancel().await.expect("cancel");
    legacy.cancel().await.expect("cancel");
}

#[tokio::test]
async fn position_describe_returns_structured_content_and_a_short_text() {
    let client = connect(&Config::default(), true).await;
    let result = call(&client, "position_describe", &json!({})).await;
    assert_eq!(result.is_error, Some(false));
    let value = structured(&result);
    assert_eq!(value["side_to_move"], "white");
    assert_eq!(value["status"], "ongoing");
    assert_eq!(value["legal_moves"].as_array().expect("array").len(), 20);
    assert!(value.get("motifs").is_none(), "basic detail has no motifs");
    let summary = text(&result);
    assert!(
        summary.len() <= 2048 && summary.contains("20 legal moves"),
        "{summary}"
    );
    client.cancel().await.expect("cancel");
}

#[tokio::test]
async fn position_describe_full_finds_the_fork_and_passed_pawns() {
    let client = connect(&Config::default(), true).await;
    let result = call(
        &client,
        "position_describe",
        &json!({"fen": "r3k3/2N5/8/8/8/8/8/4K3 b - - 1 1", "detail": "full"}),
    )
    .await;
    assert_eq!(result.is_error, Some(false), "{}", text(&result));
    let forks = structured(&result)["motifs"]["forks"]
        .as_array()
        .expect("forks");
    assert_eq!(forks.len(), 1);
    assert_eq!(forks[0]["involved"][0]["square"], "c7");

    let result = call(
        &client,
        "position_describe",
        &json!({"fen": "4k3/8/8/3P4/8/8/6p1/4K3 w - - 0 1", "detail": "full"}),
    )
    .await;
    let passed = &structured(&result)["structure"]["passed_pawns"];
    assert_eq!(passed["white"], json!(["d5"]));
    assert_eq!(passed["black"], json!(["g2"]));
    client.cancel().await.expect("cancel");
}

#[tokio::test]
async fn an_invalid_fen_is_a_tool_error_not_a_protocol_error() {
    let client = connect(&Config::default(), true).await;
    let result = call(&client, "position_describe", &json!({"fen": "nonsense"})).await;
    assert_eq!(result.is_error, Some(true));
    assert_eq!(structured(&result)["code"], "invalid_position");
    assert!(structured(&result)["hint"].is_string());
    assert!(text(&result).starts_with("Error invalid_position"));
    client.cancel().await.expect("cancel");
}

#[tokio::test]
async fn moves_validate_accepts_tolerant_input_and_explains_bad_moves() {
    let client = connect(&Config::default(), true).await;
    let ok = call(
        &client,
        "moves_validate",
        &json!({"moves": ["e4", "e7e5", "Nf3", "Nc6", "Bb5", "a6", "Bxc6", "dxc6", "0-0"]}),
    )
    .await;
    assert_eq!(ok.is_error, Some(false));
    let value = structured(&ok);
    assert_eq!(value["valid"], true);
    assert_eq!(value["moves"][8]["san"], "O-O");
    assert_eq!(value["moves"][1]["uci"], "e7e5");

    let bad = call(
        &client,
        "moves_validate",
        &json!({"movetext": "1.e4 e5 2.Nf6"}),
    )
    .await;
    assert_eq!(
        bad.is_error,
        Some(false),
        "an invalid move is the answer, not an error"
    );
    let value = structured(&bad);
    assert_eq!(value["valid"], false);
    assert_eq!(value["error"]["index"], 2);
    assert_eq!(value["error"]["reason"], "illegal");
    assert!(
        value["error"]["legal_moves"]
            .as_array()
            .expect("legal")
            .len()
            > 10
    );
    assert_eq!(value["moves"].as_array().expect("moves").len(), 2);
    client.cancel().await.expect("cancel");
}

#[tokio::test]
async fn malformed_arguments_are_protocol_errors() {
    let client = connect(&Config::default(), true).await;
    // Neither `moves` nor `movetext`.
    let neither = call(&client, "moves_validate", &json!({})).await;
    assert_eq!(neither.is_error, Some(true));
    assert_eq!(structured(&neither)["code"], "invalid_arguments");
    // A field the schema does not know: rmcp answers with an `isError` result
    // that carries only a text message (D4754).
    let unknown = client
        .call_tool(
            CallToolRequestParams::new("position_describe")
                .with_arguments(args(&json!({"fen_string": "x"}))),
        )
        .await
        .expect("a result");
    assert_eq!(unknown.is_error, Some(true));
    assert!(
        text(&unknown).contains("unknown field `fen_string`"),
        "{}",
        text(&unknown)
    );
    // An unknown tool.
    let error = client.call_tool(CallToolRequestParams::new("nope")).await;
    assert!(error.is_err(), "{error:?}");
    client.cancel().await.expect("cancel");
}

fn write_marker(dir: &std::path::Path) {
    std::fs::write(
        dir.join(mychess_app::online::MARKER_FILE),
        "game = \"abcd1234\"\ndate = \"2026-10-30\"\n",
    )
    .expect("marker");
}

#[tokio::test]
async fn the_online_lock_blocks_full_detail_on_every_call() {
    let dir = tempfile::tempdir().expect("tempdir");
    let config = Config {
        config_dir: Some(dir.path().to_path_buf()),
        ..Config::default()
    };
    let client = connect(&config, true).await;
    let full = json!({"detail": "full"});

    // No marker: allowed.
    assert_eq!(
        call(&client, "position_describe", &full).await.is_error,
        Some(false)
    );
    // The marker appears while the server runs: the very next call is locked.
    write_marker(dir.path());
    let locked = call(&client, "position_describe", &full).await;
    assert_eq!(locked.is_error, Some(true));
    assert_eq!(structured(&locked)["code"], "online_lock");
    // Basic detail and move validation stay free.
    assert_eq!(
        call(&client, "position_describe", &json!({}))
            .await
            .is_error,
        Some(false)
    );
    let basic = call(&client, "position_describe", &json!({"detail": "basic"})).await;
    assert_eq!(basic.is_error, Some(false));
    assert_eq!(
        call(&client, "moves_validate", &json!({"moves": ["e4"]}))
            .await
            .is_error,
        Some(false)
    );
    // The marker goes away: unlocked again.
    std::fs::remove_file(dir.path().join(mychess_app::online::MARKER_FILE)).expect("remove");
    assert_eq!(
        call(&client, "position_describe", &full).await.is_error,
        Some(false)
    );
    client.cancel().await.expect("cancel");
}

#[tokio::test]
async fn toolsets_and_read_only_filter_the_list_and_the_calls() {
    let only_position = Config {
        exposure: Exposure {
            toolsets: vec![Group::Position],
            read_only: false,
        },
        ..Config::default()
    };
    let client = connect(&only_position, true).await;
    assert_eq!(client.list_all_tools().await.expect("list").len(), 2);
    client.cancel().await.expect("cancel");

    let db_group = Config {
        exposure: Exposure {
            toolsets: vec![Group::Db],
            read_only: false,
        },
        ..Config::default()
    };
    let client = connect(&db_group, true).await;
    assert_eq!(client.list_all_tools().await.expect("list").len(), 9);
    client.cancel().await.expect("cancel");

    // Another group serves its own tools and nothing else.
    let other_group = Config {
        exposure: Exposure {
            toolsets: vec![Group::Review],
            read_only: false,
        },
        ..Config::default()
    };
    let client = connect(&other_group, true).await;
    let mut names: Vec<String> = client
        .list_all_tools()
        .await
        .expect("list")
        .into_iter()
        .map(|tool| tool.name.into_owned())
        .collect();
    names.sort();
    assert_eq!(names, ["game_review", "job_cancel", "job_status"]);
    let error = client
        .call_tool(
            CallToolRequestParams::new("moves_validate")
                .with_arguments(args(&json!({"moves": []}))),
        )
        .await;
    assert!(error.is_err(), "a hidden tool cannot be called: {error:?}");
    client.cancel().await.expect("cancel");

    // `--read-only` hides the six tools that write a study or a file.
    let read_only = Config {
        exposure: Exposure {
            toolsets: vec![],
            read_only: true,
        },
        ..Config::default()
    };
    let client = connect(&read_only, true).await;
    let names: Vec<String> = client
        .list_all_tools()
        .await
        .expect("list")
        .iter()
        .map(|t| t.name.to_string())
        .collect();
    assert_eq!(names.len(), 22);
    for hidden in [
        "study_create",
        "chapter_create",
        "chapter_add_moves",
        "chapter_annotate",
        "chapter_edit",
        "study_export",
    ] {
        assert!(!names.contains(&hidden.to_owned()), "{hidden} is listed");
    }
    assert!(names.contains(&"study_list".to_owned()));
    assert!(names.contains(&"study_get".to_owned()));
    client.cancel().await.expect("cancel");
}

#[test]
fn the_router_and_the_catalog_agree() {
    let server = MyChessServer::new(&Config::default());
    // The window group needs a window, which this host has not (D5171).
    let mut catalog: Vec<String> = mychess_app::llm_tools::CATALOG
        .iter()
        .filter(|t| t.group != Group::Window)
        .map(|t| t.name.to_owned())
        .collect();
    catalog.sort();
    let mut routed = server.tool_names();
    routed.sort();
    assert_eq!(routed, catalog);
}

/// A host with a window routes the five tools of the live mode as well
/// (spec M10-2, D5170).
#[test]
fn a_server_with_a_window_routes_the_window_group() {
    let hub = std::sync::Arc::new(mychess_app::live::LiveHub::new());
    let server = MyChessServer::with_window(&Config::default(), hub);
    let mut routed = server.tool_names();
    routed.sort();
    let mut catalog: Vec<String> = mychess_app::llm_tools::CATALOG
        .iter()
        .map(|t| t.name.to_owned())
        .collect();
    catalog.sort();
    assert_eq!(routed, catalog);
}

/// `llm_tools::specs` (used by hosts without the `rmcp` macros) publishes the
/// same name, description and input schema as `tools/list` (D4906).
#[tokio::test]
async fn llm_tools_specs_equal_what_tools_list_publishes() {
    let client = connect(&Config::default(), true).await;
    let listed = client.list_all_tools().await.expect("list");
    client.cancel().await.expect("cancel");
    let specs = mychess_app::llm_tools::specs(&Exposure::default());
    assert_eq!(specs.len(), listed.len());
    // The set of listed names is the catalog exposed by default.
    let mut listed_names: Vec<String> = listed.iter().map(|t| t.name.to_string()).collect();
    listed_names.sort();
    let mut expected: Vec<String> = Exposure::default()
        .names()
        .into_iter()
        .map(str::to_owned)
        .collect();
    expected.sort();
    assert_eq!(listed_names, expected, "tools/list differs from CATALOG");
    // `tools/list` sorts by name; `specs` keeps the catalog order.
    for spec in &specs {
        let tool = listed
            .iter()
            .map(|tool| serde_json::to_value(tool).expect("json"))
            .find(|tool| tool["name"] == spec.name)
            .expect("listed");
        assert_eq!(tool["description"], spec.description);
        assert_eq!(tool["inputSchema"], spec.input_schema, "{}", spec.name);
    }
}
