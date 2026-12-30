//! Public contract of `mychess_app::llm_tools` (spec m10-3 section 3, D4905-D4907;
//! M10-1 sections of the tools and error codes).

use mychess_app::llm_tools::{
    self, CATALOG, CallError, ErrorCode, Exposure, FAMILIES, Group, MAX_DESCRIPTION_CHARS,
    MAX_SUMMARY_BYTES, Rule, ToolOutput, family_for, position,
};
use mychess_app::online::Family;
use proptest::prelude::*;
use serde_json::{Value, json};

fn err_code(result: Result<ToolOutput, CallError>) -> ErrorCode {
    match result {
        Err(CallError::Tool(e)) => e.code(),
        Err(other) => panic!("unexpected error kind: {other:?}"),
        Ok(_) => panic!("expected an error"),
    }
}

fn ok(name: &str, args: &Value) -> ToolOutput {
    llm_tools::call(name, args).unwrap_or_else(|e| panic!("{name} failed: {e}"))
}

const KIWIPETE: &str = "r3k2r/p1ppqpb1/bn2pnp1/3PN3/1p2P3/2N2Q1p/PPPBBPPP/R3K2R w KQkq - 0 1";

// ---- call == direct function ----

#[test]
fn describe_call_matches_the_direct_function() {
    for args in [
        json!({}),
        json!(null),
        json!({"fen": KIWIPETE}),
        json!({"fen": KIWIPETE, "detail": "full"}),
        json!({"moves": ["e4", "e5", "Nf3"], "detail": "basic"}),
        json!({"moves": ["e2e4", "e7e5"], "detail": "full"}),
    ] {
        let out = ok("position_describe", &args);
        let params =
            serde_json::from_value(if args.is_null() { json!({}) } else { args }).expect("params");
        let direct = position::describe(&params).expect("direct");
        assert_eq!(out.structured, serde_json::to_value(&direct).expect("json"));
        assert!(out.summary.len() <= MAX_SUMMARY_BYTES);
        assert_ne!(out.summary, "");
    }
}

#[test]
fn validate_call_matches_the_direct_function() {
    for args in [
        json!({"moves": ["e4", "e5", "Nf3", "Nc6"]}),
        json!({"movetext": "1.e4 e5 2.Nf3 Nc6"}),
        json!({"moves": ["e4", "Ke5"]}),
        json!({"moves": ["0-0"], "fen": KIWIPETE, "strict": false}),
        json!({"moves": ["0-0"], "fen": KIWIPETE, "strict": true}),
        json!({"movetext": "1.e4 {c} e5 $1 (1...c5) 2.Nf3"}),
    ] {
        let out = ok("moves_validate", &args);
        let params = serde_json::from_value(args).expect("params");
        let direct = position::validate(&params).expect("direct");
        assert_eq!(out.structured, serde_json::to_value(&direct).expect("json"));
        assert!(out.summary.len() <= MAX_SUMMARY_BYTES);
    }
}

#[test]
fn an_illegal_move_is_a_normal_result_with_valid_false() {
    let out = ok("moves_validate", &json!({"moves": ["e4", "e4"]}));
    assert_eq!(out.structured["valid"], json!(false));
}

#[test]
fn summary_is_bounded_even_for_a_long_valid_line() {
    let moves: Vec<&str> = ["Nf3", "Nf6", "Ng1", "Ng8"]
        .iter()
        .cycle()
        .take(400)
        .copied()
        .collect();
    let out = ok("moves_validate", &json!({"moves": moves}));
    assert!(out.summary.len() <= MAX_SUMMARY_BYTES);
}

// ---- errors ----

#[test]
fn unknown_tool_name_is_invalid_arguments_with_the_valid_names_in_the_hint() {
    for name in [
        "",
        "nope",
        "POSITION_DESCRIBE",
        "position_describe ",
        &"x".repeat(10_000),
        "é\u{0}",
    ] {
        match llm_tools::call(name, &json!({})) {
            Err(CallError::Tool(e)) => {
                assert_eq!(e.code(), ErrorCode::InvalidArguments, "{name:?}");
                let hint = e.hint().expect("hint");
                assert!(hint.contains("position_describe") && hint.contains("moves_validate"));
                assert!(e.summary().len() <= MAX_SUMMARY_BYTES);
            }
            Ok(_) => panic!("{name:?} must fail"),
            Err(other) => panic!("unexpected error kind: {other:?}"),
        }
    }
}

#[test]
fn non_object_arguments_are_invalid_arguments() {
    for tool in ["position_describe", "moves_validate"] {
        for args in [
            json!([]),
            json!([1, 2]),
            json!("fen"),
            json!(42),
            json!(true),
            json!(1.5),
        ] {
            assert_eq!(
                err_code(llm_tools::call(tool, &args)),
                ErrorCode::InvalidArguments,
                "{tool} {args}"
            );
        }
    }
}

#[test]
fn null_counts_as_an_empty_object() {
    let a = ok("position_describe", &json!(null));
    let b = ok("position_describe", &json!({}));
    assert_eq!(a, b);
    assert_eq!(
        err_code(llm_tools::call("moves_validate", &Value::Null)),
        ErrorCode::InvalidArguments
    );
}

#[test]
fn unknown_fields_and_wrong_types_are_invalid_arguments() {
    let cases = [
        ("position_describe", json!({"bogus": 1})),
        ("position_describe", json!({"fen": 5})),
        ("position_describe", json!({"fen": null, "moves": "e4"})),
        ("position_describe", json!({"moves": [1, 2]})),
        ("position_describe", json!({"detail": "huge"})),
        ("position_describe", json!({"detail": 1})),
        ("moves_validate", json!({"moves": ["e4"], "strict": "yes"})),
        ("moves_validate", json!({"moves": ["e4"], "extra": true})),
        ("moves_validate", json!({"movetext": 3})),
    ];
    for (tool, args) in cases {
        match llm_tools::call(tool, &args) {
            Err(CallError::Tool(e)) => {
                assert_eq!(e.code(), ErrorCode::InvalidArguments, "{tool} {args}");
                assert!(e.body().message.chars().count() < 600, "message is cut");
            }
            Ok(_) => panic!("{tool} {args} must fail"),
            Err(other) => panic!("unexpected error kind: {other:?}"),
        }
    }
}

#[test]
fn moves_validate_needs_exactly_one_of_moves_and_movetext() {
    for args in [
        json!({}),
        json!({"fen": KIWIPETE}),
        json!({"moves": ["e4"], "movetext": "1.e4"}),
        json!({"moves": [], "movetext": ""}),
    ] {
        assert_eq!(
            err_code(llm_tools::call("moves_validate", &args)),
            ErrorCode::InvalidArguments,
            "{args}"
        );
    }
}

#[test]
fn hostile_inputs_give_the_documented_codes() {
    let huge_fen = "a".repeat(100_000);
    assert_eq!(
        err_code(llm_tools::call(
            "position_describe",
            &json!({"fen": huge_fen})
        )),
        ErrorCode::LimitExceeded
    );
    for fen in [
        "",
        "   ",
        "not a fen",
        "8/8/8/8/8/8/8/8 w - - 0 1",
        "ÿ\u{1F600}",
    ] {
        assert_eq!(
            err_code(llm_tools::call("position_describe", &json!({"fen": fen}))),
            ErrorCode::InvalidPosition,
            "{fen:?}"
        );
    }
    let many: Vec<&str> = vec!["Nf3"; position::MAX_MOVES + 1];
    assert_eq!(
        err_code(llm_tools::call("moves_validate", &json!({"moves": many}))),
        ErrorCode::LimitExceeded
    );
    assert_eq!(
        err_code(llm_tools::call(
            "position_describe",
            &json!({"moves": vec!["Nf3"; position::MAX_MOVES + 1]})
        )),
        ErrorCode::LimitExceeded
    );
    let long_move = "N".repeat(1000);
    assert_eq!(
        err_code(llm_tools::call(
            "moves_validate",
            &json!({"moves": [long_move]})
        )),
        ErrorCode::LimitExceeded
    );
    assert_eq!(
        err_code(llm_tools::call(
            "position_describe",
            &json!({"moves": ["Ke5"]})
        )),
        ErrorCode::IllegalMove
    );
}

#[test]
fn empty_and_unicode_moves_are_a_result_not_a_panic() {
    for mv in ["", " ", "♞f3", "e4\u{0}", "\u{202e}e4", "ｅ４"] {
        let out = llm_tools::call("moves_validate", &json!({"moves": [mv]}));
        if let Ok(o) = out {
            assert_eq!(o.structured["valid"], json!(false), "{mv:?}");
        }
    }
    drop(llm_tools::call(
        "moves_validate",
        &json!({"movetext": "\u{1F600}".repeat(5000)}),
    ));
    drop(llm_tools::call("moves_validate", &json!({"movetext": ""})));
    drop(llm_tools::call(
        "moves_validate",
        &json!({"movetext": "(((((((((("}),
    ));
}

fn json_strategy() -> impl Strategy<Value = Value> {
    let leaf = prop_oneof![
        Just(Value::Null),
        any::<bool>().prop_map(Value::Bool),
        any::<i64>().prop_map(|n| json!(n)),
        any::<f64>().prop_map(|n| json!(n)),
        ".{0,40}".prop_map(Value::String),
    ];
    leaf.prop_recursive(4, 64, 8, |inner| {
        prop_oneof![
            prop::collection::vec(inner.clone(), 0..6).prop_map(Value::Array),
            prop::collection::btree_map(
                prop_oneof![
                    Just("fen".to_owned()),
                    Just("moves".to_owned()),
                    Just("movetext".to_owned()),
                    Just("detail".to_owned()),
                    Just("strict".to_owned()),
                    "[a-z]{1,6}",
                ],
                inner,
                0..6
            )
            .prop_map(|m| Value::Object(m.into_iter().collect())),
        ]
    })
}

proptest! {
    #![proptest_config(ProptestConfig::with_cases(256))]

    #[test]
    fn call_never_panics_on_arbitrary_json(
        args in json_strategy(),
        name in prop_oneof![
            Just("position_describe".to_owned()),
            Just("moves_validate".to_owned()),
            ".{0,20}",
        ],
    ) {
        match llm_tools::call(&name, &args) {
            Ok(out) => prop_assert!(out.summary.len() <= MAX_SUMMARY_BYTES),
            Err(CallError::Tool(e)) => prop_assert!(e.summary().len() <= MAX_SUMMARY_BYTES),
            Err(other) => prop_assert!(false, "unexpected error kind: {other:?}"),
        }
    }

    #[test]
    fn describe_with_arbitrary_move_strings_never_panics(
        moves in prop::collection::vec(".{0,12}", 0..8),
        fen in prop::option::of(".{0,90}"),
    ) {
        drop(llm_tools::call("position_describe", &json!({"moves": moves, "fen": fen})));
        drop(llm_tools::call("moves_validate", &json!({"moves": moves, "fen": fen})));
    }
}

// ---- specs ----

#[test]
fn specs_list_every_catalog_tool_in_catalog_order() {
    // The window group needs a window: an empty `toolsets` leaves it out
    // (spec M10-2, D5171).
    let specs = llm_tools::specs(&Exposure::default().with_window());
    let names: Vec<&str> = specs.iter().map(|s| s.name.as_str()).collect();
    let expected: Vec<&str> = CATALOG.iter().map(|t| t.name).collect();
    assert_eq!(names, expected);
}

#[test]
fn specs_follow_exposure_allows() {
    let exposures = [
        Exposure::default(),
        Exposure {
            toolsets: vec![Group::Position],
            read_only: false,
        },
        Exposure {
            toolsets: vec![Group::Position],
            read_only: true,
        },
        Exposure {
            toolsets: vec![Group::Study, Group::Db],
            read_only: false,
        },
        Exposure {
            toolsets: vec![],
            read_only: true,
        },
    ];
    for exposure in exposures {
        let got: Vec<String> = llm_tools::specs(&exposure)
            .into_iter()
            .map(|s| s.name)
            .collect();
        let want: Vec<String> = CATALOG
            .iter()
            .filter(|t| exposure.allows(t))
            .map(|t| t.name.to_owned())
            .collect();
        assert_eq!(got, want, "{exposure:?}");
    }
    // The review group of slice e: the three tools of D4724 and D4725.
    let review = Exposure {
        toolsets: vec![Group::Review],
        read_only: false,
    };
    let names: Vec<String> = llm_tools::specs(&review)
        .into_iter()
        .map(|spec| spec.name)
        .collect();
    assert_eq!(names, ["game_review", "job_status", "job_cancel"]);
}

#[test]
fn spec_descriptions_and_schemas_are_well_formed() {
    for spec in llm_tools::specs(&Exposure::default()) {
        assert_ne!(spec.description, "");
        assert!(
            spec.description.chars().count() <= MAX_DESCRIPTION_CHARS,
            "{}",
            spec.name
        );
        let schema = spec.input_schema.as_object().expect("object schema");
        assert_eq!(schema.get("type"), Some(&json!("object")), "{}", spec.name);
        assert!(schema.get("properties").is_some_and(Value::is_object));
        assert!(!schema.contains_key("title") && !schema.contains_key("description"));
        assert_eq!(
            schema.get("additionalProperties"),
            Some(&json!(false)),
            "{}: params use deny_unknown_fields",
            spec.name
        );
    }
}

#[test]
fn every_spec_property_is_accepted_by_call() {
    // Each declared property name must not be rejected as an unknown field.
    for spec in llm_tools::specs(&Exposure::default()) {
        let props = spec.input_schema["properties"].as_object().expect("props");
        for key in props.keys() {
            let r = llm_tools::call(&spec.name, &json!({ key.as_str(): null }));
            if let Err(CallError::Tool(e)) = r {
                assert!(
                    !e.body().message.contains("unknown field"),
                    "{} {key}",
                    spec.name
                );
            }
        }
    }
}

// ---- families ----

#[test]
fn every_catalog_tool_has_a_family_rule() {
    for tool in CATALOG {
        assert!(
            FAMILIES.iter().any(|(n, _)| *n == tool.name),
            "{}",
            tool.name
        );
    }
    for (name, _) in FAMILIES {
        assert!(CATALOG.iter().any(|t| t.name == *name), "{name}");
    }
}

#[test]
fn describe_full_is_evaluation_and_the_rest_is_free() {
    let obj = |v: Value| v.as_object().cloned().expect("object");
    assert_eq!(
        family_for("position_describe", Some(&obj(json!({"detail": "full"})))),
        Some(Family::Evaluation)
    );
    for args in [
        json!({"detail": "basic"}),
        json!({}),
        json!({"detail": "FULL"}),
        json!({"detail": 1}),
        json!({"detail": null}),
    ] {
        assert_eq!(family_for("position_describe", Some(&obj(args))), None);
    }
    assert_eq!(family_for("position_describe", None), None);
    assert_eq!(
        family_for("moves_validate", Some(&obj(json!({"detail": "full"})))),
        None
    );
    assert_eq!(family_for("moves_validate", None), None);
    assert_eq!(family_for("no_such_tool", None), None);
    assert!(
        FAMILIES
            .iter()
            .any(|(n, r)| *n == "position_describe"
                && *r == Rule::WhenFullDetail(Family::Evaluation))
    );
    assert!(
        FAMILIES
            .iter()
            .any(|(n, r)| *n == "moves_validate" && *r == Rule::Free)
    );
}

// ---- Group ----

#[test]
fn group_round_trips_and_rejects_unknown_text() {
    assert_eq!(Group::ALL.len(), 8);
    for g in Group::ALL {
        assert_eq!(g.to_string(), g.as_str());
        if g == Group::Window {
            // No command line names the window group: having a window is
            // what turns it on (spec M10-2, D5171).
            assert_eq!(
                g.as_str().parse::<Group>(),
                Err(llm_tools::UnknownGroup("window".to_owned()))
            );
        } else {
            assert_eq!(g.as_str().parse::<Group>(), Ok(g));
        }
    }
    let names: Vec<&str> = Group::ALL.iter().map(|g| g.as_str()).collect();
    assert_eq!(
        names,
        [
            "position", "engine", "study", "opening", "endgame", "db", "review", "window"
        ]
    );
    for bad in [
        "",
        "Position",
        " position",
        "position ",
        "positions",
        "all",
        "é",
    ] {
        assert!(bad.parse::<Group>().is_err(), "{bad:?}");
    }
}
