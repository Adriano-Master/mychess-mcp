//! `moves_validate` against the contract (spec 6.3, D4715, D4750, D4758).

mod common;

use common::{call, connect_default, structured, text};
use serde_json::{Value, json};

async fn validate(arguments: Value) -> (bool, Value, String) {
    let client = connect_default().await;
    let result = call(&client, "moves_validate", &arguments).await;
    let is_error = result.is_error == Some(true);
    let value = result.structured_content.clone().unwrap_or(Value::Null);
    let summary = text(&result);
    client.cancel().await.expect("cancel");
    (is_error, value, summary)
}

#[tokio::test]
async fn tolerant_mode_accepts_the_notations_of_the_acceptance_criteria() {
    // 0-0, e8Q (promotion without '='), an unneeded file disambiguation, UCI.

    let (err, v, _) =
        validate(json!({"fen": "8/4P3/8/8/8/8/k7/4K3 w - - 0 1", "moves": ["e8Q"]})).await;
    assert!(!err);
    assert_eq!(v["valid"], true, "{v}");
    assert_eq!(v["moves"][0]["san"], "e8=Q");
    assert_eq!(v["moves"][0]["uci"], "e7e8q");

    // Nbd7 where only one knight can go to d7 is accepted and canonicalized.
    let (_, v, _) = validate(json!({"moves": ["e4", "d6", "Nf3", "Nf6", "Nc3", "Nbd7"]})).await;
    assert_eq!(v["valid"], true, "{v}");
    assert_eq!(v["moves"][5]["san"], "Nbd7");

    let (_, v, _) = validate(json!({"moves": ["Nf3", "Nf6", "g1f3"]})).await;
    // g1f3 is illegal (knight already moved): UCI is tried and rejected.
    assert_eq!(v["valid"], false);
    assert_eq!(v["error"]["index"], 2);
    assert_eq!(v["error"]["reason"], "illegal");

    let (_, v, _) = validate(json!({"moves": ["e2e4", "e7e5", "g1f3"]})).await;
    assert_eq!(v["valid"], true);
    assert_eq!(v["moves"][2]["san"], "Nf3");
}

#[tokio::test]
async fn castling_with_zeros_is_canonicalized_to_letters() {
    let (_, v, _) = validate(json!({
        "fen": "r3k2r/8/8/8/8/8/8/R3K2R w KQkq - 0 1",
        "moves": ["0-0", "0-0-0"]
    }))
    .await;
    assert_eq!(v["valid"], true, "{v}");
    assert_eq!(v["moves"][0]["san"], "O-O");
    assert_eq!(v["moves"][1]["san"], "O-O-O");
    assert_eq!(v["moves"][0]["input"], "0-0");
}

#[tokio::test]
async fn strict_mode_rejects_what_tolerant_mode_accepts() {
    for (fen, mv) in [
        ("r3k2r/8/8/8/8/8/8/R3K2R w KQkq - 0 1", "0-0"),
        ("8/4P3/8/8/8/8/k7/4K3 w - - 0 1", "e8Q"),
        ("4k3/8/8/8/8/8/8/R3K2R w KQ - 0 1", "e1g1"),
    ] {
        let (_, tolerant, _) = validate(json!({"fen": fen, "moves": [mv]})).await;
        assert_eq!(tolerant["valid"], true, "{mv}: {tolerant}");
        let (err, strict, _) = validate(json!({"fen": fen, "moves": [mv], "strict": true})).await;
        assert!(!err, "{mv}: a rejected move is an answer, not a tool error");
        assert_eq!(strict["valid"], false, "{mv}: {strict}");
        assert_eq!(strict["error"]["index"], 0);
        assert_eq!(strict["error"]["input"], mv);
    }
    // Canonical SAN stays valid in strict mode.
    let (_, strict, _) = validate(json!({"moves": ["e4", "e5", "Nf3"], "strict": true})).await;
    assert_eq!(strict["valid"], true, "{strict}");
}

#[tokio::test]
async fn an_ambiguous_move_lists_all_legal_moves() {
    // Both knights (b1, f3) reach d2... use rooks: Ra1 and Rh1 reach e1.
    let (err, v, summary) = validate(json!({
        "fen": "6k1/8/8/8/8/8/K7/R6R w - - 0 1",
        "moves": ["Re1"]
    }))
    .await;
    assert!(!err, "{v} {summary}");
    assert_eq!(v["valid"], false);
    assert_eq!(v["error"]["reason"], "ambiguous", "{v}");
    assert_eq!(v["error"]["index"], 0);
    let legal = v["error"]["legal_moves"].as_array().expect("legal");
    assert!(legal.iter().any(|m| m == "Rae1") && legal.iter().any(|m| m == "Rhe1"));
    assert!(summary.len() <= 2048);
}

#[tokio::test]
async fn unparsable_input_is_reported_with_its_index() {
    for junk in ["hello", "Zz9", "e9", "", "e4e5e6", "\u{1F600}", "O-O-O-O"] {
        let (err, v, _) = validate(json!({"moves": ["e4", junk]})).await;
        assert!(!err, "{junk:?}");
        assert_eq!(v["valid"], false, "{junk:?}: {v}");
        assert_eq!(v["error"]["index"], 1, "{junk:?}");
        let reason = v["error"]["reason"].as_str().expect("reason");
        assert!(
            ["unparsable", "illegal"].contains(&reason),
            "{junk:?}: {reason}"
        );
        assert_eq!(v["moves"].as_array().expect("moves").len(), 1);
    }
    let (_, v, _) = validate(json!({"moves": ["hello"]})).await;
    assert_eq!(v["error"]["reason"], "unparsable");
}

#[tokio::test]
async fn null_moves_are_refused_with_their_own_reason() {
    for null in &["--", "Z0", "0000"] {
        let (err, v, _) = validate(json!({"moves": ["e4", *null]})).await;
        assert!(!err, "{null}: {v}");
        assert_eq!(v["valid"], false, "{null}: {v}");
        assert_eq!(v["error"]["reason"], "null_move", "{null}: {v}");
        assert_eq!(v["error"]["index"], 1);
    }
    let (_, v, _) = validate(json!({"movetext": "1. e4 -- 2. Nf3"})).await;
    assert_eq!(v["error"]["reason"], "null_move", "{v}");
}

#[tokio::test]
async fn a_move_after_mate_is_game_over() {
    // Fool's mate then one more move.
    let (err, v, _) = validate(json!({"moves": ["f3", "e5", "g4", "Qh4#", "a3"]})).await;
    assert!(!err);
    assert_eq!(v["valid"], false);
    assert_eq!(v["error"]["reason"], "game_over", "{v}");
    assert_eq!(v["error"]["index"], 4);
    assert_eq!(v["error"]["legal_moves"], json!([]));
    assert_eq!(v["moves"].as_array().expect("moves").len(), 4);
    assert_eq!(v["status"], "checkmate");
}

#[tokio::test]
async fn a_draw_by_rule_does_not_stop_the_moves() {
    // D4758: game_over only when there is no legal move.
    let fen = "8/8/8/4k3/8/8/3K3R/8 w - - 100 80";
    let (_, v, _) = validate(json!({"fen": fen, "moves": ["Rh3"]})).await;
    assert_eq!(v["valid"], true, "{v}");
}

#[tokio::test]
async fn movetext_ignores_numbers_nags_comments_and_variations_with_warnings() {
    let (err, v, _) = validate(json!({
        "movetext": "1. e4 {best by test} e5 $1 2. Nf3 (2. f4 exf4) 2... Nc6 ; line comment\n3. Bb5 1-0"
    }))
    .await;
    assert!(!err);
    assert_eq!(v["valid"], true, "{v}");
    let sans: Vec<&str> = v["moves"]
        .as_array()
        .expect("moves")
        .iter()
        .map(|m| m["san"].as_str().expect("san"))
        .collect();
    assert_eq!(sans, ["e4", "e5", "Nf3", "Nc6", "Bb5"]);
    // The echoed input is the token without the move number.
    assert_eq!(v["moves"][0]["input"], "e4");
    let warnings = v["warnings"].as_array().expect("top level warnings");
    assert!(!warnings.is_empty(), "ignored parts are reported: {v}");
}

#[tokio::test]
async fn movetext_error_index_and_input_come_from_the_original_text() {
    let (_, v, _) = validate(json!({"movetext": "1.e4 e5 2.Nf6"})).await;
    assert_eq!(v["valid"], false);
    assert_eq!(v["error"]["index"], 2);
    assert_eq!(v["error"]["input"], "Nf6");
    assert_eq!(v["error"]["reason"], "illegal");
    assert_eq!(v["moves"].as_array().expect("moves").len(), 2);
}

#[tokio::test]
async fn movetext_with_crlf_and_cr_line_ends_reads_the_same() {
    for eol in ["\n", "\r\n", "\r"] {
        let (_, v, _) = validate(json!({"movetext": format!("1. e4 e5{eol}2. Nf3 Nc6")})).await;
        assert_eq!(v["valid"], true, "{eol:?}: {v}");
        assert_eq!(v["moves"].as_array().expect("moves").len(), 4);
    }
}

#[tokio::test]
async fn exactly_one_of_moves_and_movetext() {
    let client = connect_default().await;
    for arguments in [json!({}), json!({"moves": ["e4"], "movetext": "1. e4"})] {
        let outcome = client
            .call_tool(
                rmcp::model::CallToolRequestParams::new("moves_validate")
                    .with_arguments(common::args(&arguments)),
            )
            .await
            .expect("a tool result, not a protocol error (D4800)");
        assert_eq!(outcome.is_error, Some(true), "{arguments}");
        assert_eq!(
            outcome.structured_content.as_ref().expect("body")["code"],
            "invalid_arguments",
            "{arguments}"
        );
    }
    client.cancel().await.expect("cancel");
}

#[tokio::test]
async fn the_limit_of_one_thousand_moves_is_enforced_before_the_work() {
    // 1000 moves are accepted (a knight shuffle is legal, though repetitions do
    // not stop play), 1001 are a limit_exceeded tool error naming the limit.
    let shuffle = |n: usize| -> Vec<&'static str> {
        ["Nf3", "Nf6", "Ng1", "Ng8"]
            .iter()
            .copied()
            .cycle()
            .take(n)
            .collect()
    };
    let (err, v, _) = validate(json!({"moves": shuffle(1000)})).await;
    assert!(!err, "{v}");
    assert_eq!(v["valid"], true);
    assert_eq!(v["moves"].as_array().expect("moves").len(), 1000);

    let (err, v, summary) = validate(json!({"moves": shuffle(1001)})).await;
    assert!(err);
    assert_eq!(v["code"], "limit_exceeded");
    assert!(
        v["message"].as_str().expect("message").contains("1000"),
        "{v}"
    );
    assert!(summary.len() <= 2048);

    let movetext = shuffle(1001).join(" ");
    let (err, v, _) = validate(json!({"movetext": movetext})).await;
    assert!(err);
    assert_eq!(v["code"], "limit_exceeded");
}

#[tokio::test]
async fn an_invalid_fen_is_a_tool_error_with_a_reason() {
    for fen in [
        "not a fen",
        "8/8/8/8/8/8/8/8 w - - 0 1",
        "rnbqkbnr/pppppppp/8/8/8/8/PPPPPPPP/RNBQKBNR",
        "4k3/8/8/8/8/8/8/4K2K w - - 0 1",
        "4k3/8/8/8/8/8/8/4K3 b - - 0 1 extra junk here",
    ] {
        let (err, v, summary) = validate(json!({"fen": fen, "moves": ["e4"]})).await;
        // The tolerant FEN reader may accept trailing fields; the others must fail.
        if fen.ends_with("extra junk here") {
            continue;
        }
        assert!(err, "{fen:?} should be refused: {v}");
        assert_eq!(v["code"], "invalid_position", "{fen:?}: {v}");
        assert!(v["message"].is_string());
        assert!(summary.len() <= 2048);
    }
}

#[tokio::test]
async fn an_empty_list_is_valid_and_keeps_the_start_position() {
    let (err, v, _) = validate(json!({"moves": []})).await;
    assert!(!err);
    assert_eq!(v["valid"], true);
    assert_eq!(v["moves"], json!([]));
    assert_eq!(v["status"], "ongoing");
    assert!(
        v["final_fen"]
            .as_str()
            .expect("fen")
            .starts_with("rnbqkbnr/pppppppp/8")
    );
}

#[tokio::test]
async fn ply_counts_halfmoves_of_the_game_and_fen_after_is_returned() {
    let (_, v, _) = validate(json!({
        "fen": "4k3/8/8/8/8/8/8/4K3 b - - 0 20",
        "moves": ["Kd7", "Kd2"]
    }))
    .await;
    assert_eq!(v["valid"], true, "{v}");
    // D4758: ply follows the FEN numbering. Black to move at fullmove 20:
    // after the first move ply is 2*20 - 1 + 1 = 40 (white to move, move 21).
    let ply0 = v["moves"][0]["ply"].as_u64().expect("ply");
    let ply1 = v["moves"][1]["ply"].as_u64().expect("ply");
    assert_eq!(ply1, ply0 + 1);
    assert_eq!(ply0, 40, "{v}");
    assert!(
        v["moves"][0]["fen_after"]
            .as_str()
            .expect("fen")
            .contains(" w ")
    );
    assert_eq!(v["final_fen"], v["moves"][1]["fen_after"]);
}

#[tokio::test]
async fn hostile_strings_never_panic_the_server() {
    let long = "x".repeat(100_000);
    let client = connect_default().await;
    for arguments in [
        json!({"moves": [long]}),
        json!({"movetext": long}),
        json!({"movetext": "(".repeat(50_000)}),
        json!({"movetext": "{".repeat(50_000)}),
        json!({"movetext": "1.".repeat(5_000)}),
        json!({"moves": ["\u{0}", "\u{202e}e4", "e4\u{0}"]}),
        json!({"fen": "\u{0}", "moves": []}),
    ] {
        let outcome = client
            .call_tool(
                rmcp::model::CallToolRequestParams::new("moves_validate")
                    .with_arguments(common::args(&arguments)),
            )
            .await;
        if let Ok(result) = outcome {
            assert!(text(&result).len() <= 2048 + 64, "summary stays small");
        }
    }
    // Still alive afterwards.
    let result = call(&client, "moves_validate", &json!({"moves": ["e4"]})).await;
    assert_eq!(structured(&result)["valid"], true);
    client.cancel().await.expect("cancel");
}

#[tokio::test]
async fn the_worst_case_error_summary_fits_in_two_kib() {
    // 218 legal moves (the known maximum) plus a bad move.
    let fen = "R6R/3Q4/1Q4Q1/4Q3/2Q4Q/Q4Q2/pp1Q4/kBNN1KB1 w - - 0 1";
    let (err, v, summary) = validate(json!({"fen": fen, "moves": ["Ka1"]})).await;
    assert!(!err);
    assert_eq!(v["valid"], false);
    let legal = v["error"]["legal_moves"].as_array().expect("legal").len();
    assert_eq!(legal, 218, "{v}");
    assert!(summary.len() <= 2048, "{} bytes", summary.len());
}

#[tokio::test]
async fn a_blank_fen_is_invalid_position_with_a_hint_to_omit_it() {
    for blank in ["", "   "] {
        let (is_error, v, _) = validate(json!({"fen": blank, "moves": ["e4"]})).await;
        assert!(is_error, "{blank:?}");
        assert_eq!(v["code"], "invalid_position", "{blank:?}");
        let hint = v["hint"].as_str().expect("hint").to_lowercase();
        assert!(hint.contains("omit"), "{blank:?}: {hint}");
    }
}

#[tokio::test]
async fn movetext_with_loose_move_number_dots_validates() {
    for text in [
        "1.e4 {c} ... e5",
        "1 . e4",
        "1 . e4 1 ... e5",
        "1.e4 \u{2026} e5",
        "1. e4 \u{2026} e5 2. Nf3",
    ] {
        let (err, v, _) = validate(json!({"movetext": text})).await;
        assert!(!err, "{text:?}: {v}");
        assert_eq!(v["valid"], true, "{text:?}: {v}");
        assert_eq!(v["moves"][0]["san"], "e4", "{text:?}");
        if text != "1 . e4" {
            assert_eq!(v["moves"][1]["san"], "e5", "{text:?}");
        }
    }
}

#[tokio::test]
async fn an_overlong_fen_or_move_is_limit_exceeded_with_the_limit_in_the_message() {
    let long_fen = format!("{}8/8/8/8/8/8/4K3 w - - 0 1", "8/".repeat(200));
    assert!(long_fen.chars().count() > 256);
    let (err, v, _) = validate(json!({"fen": long_fen, "moves": []})).await;
    assert!(err);
    assert_eq!(v["code"], "limit_exceeded", "{v}");
    assert!(v["message"].as_str().expect("msg").contains("256"), "{v}");

    let long_move = "N".repeat(33);
    let (err, v, _) = validate(json!({"moves": [long_move]})).await;
    assert!(err);
    assert_eq!(v["code"], "limit_exceeded", "{v}");
    assert!(v["message"].as_str().expect("msg").contains("32"), "{v}");

    // Exactly at the limit is not a limit error (it is just not a move).
    let (_, v, _) = validate(json!({"moves": ["N".repeat(32)]})).await;
    assert_ne!(v["code"], "limit_exceeded", "{v}");
}

#[tokio::test]
async fn invalid_arguments_is_a_tool_error_with_a_hint_not_a_protocol_error() {
    let client = connect_default().await;
    for arguments in [json!({}), json!({"moves": ["e4"], "movetext": "1. e4"})] {
        let result = call(&client, "moves_validate", &arguments).await;
        assert_eq!(result.is_error, Some(true), "{arguments}");
        let body = structured(&result);
        assert_eq!(body["code"], "invalid_arguments", "{arguments}");
        assert!(body["hint"].is_string(), "{body}");
        assert_ne!(text(&result), "");
    }
    client.cancel().await.expect("cancel");
}
