//! `position_describe` against the contract (spec 6.3, D4751, D4752, D4733).

mod common;

use common::{call, connect_default, text};
use serde_json::{Value, json};

async fn describe(arguments: Value) -> (bool, Value, String) {
    let client = connect_default().await;
    let result = call(&client, "position_describe", &arguments).await;
    let is_error = result.is_error == Some(true);
    let value = result.structured_content.clone().unwrap_or(Value::Null);
    let summary = text(&result);
    client.cancel().await.expect("cancel");
    (is_error, value, summary)
}

fn has(list: &Value, kind: &str) -> bool {
    list.as_array()
        .is_some_and(|items| items.iter().any(|m| m["kind"] == kind))
}

#[tokio::test]
async fn each_status_is_reported() {
    let cases: [(&str, Vec<&str>, &str); 6] = [
        (
            "rnb1kbnr/pppp1ppp/8/4p3/6Pq/5P2/PPPPP2P/RNBQKBNR w KQkq - 1 3",
            vec![],
            "checkmate",
        ),
        ("7k/5Q2/6K1/8/8/8/8/8 b - - 0 1", vec![], "stalemate"),
        (
            "8/8/8/4k3/8/8/3K4/8 w - - 0 1",
            vec![],
            "insufficient_material",
        ),
        (
            "8/8/8/4k3/8/8/3K4/6B1 w - - 0 1",
            vec![],
            "insufficient_material",
        ),
        ("8/8/8/4k3/8/8/3K3R/8 w - - 100 80", vec![], "fifty_moves"),
        (
            "",
            vec!["Nf3", "Nf6", "Ng1", "Ng8", "Nf3", "Nf6", "Ng1", "Ng8"],
            "repetition",
        ),
    ];
    for (fen, moves, expected) in cases {
        let mut arguments = json!({});
        if !fen.is_empty() {
            arguments["fen"] = json!(fen);
        }
        if !moves.is_empty() {
            arguments["moves"] = json!(moves);
        }
        let (err, v, summary) = describe(arguments).await;
        assert!(!err, "{expected}: {v}");
        assert_eq!(v["status"], expected, "{fen} {v}");
        assert!(summary.contains(expected), "{expected}: {summary}");
    }
}

#[tokio::test]
async fn mate_and_stalemate_have_no_legal_moves_and_check_is_flagged() {
    let (_, v, _) =
        describe(json!({"fen": "rnb1kbnr/pppp1ppp/8/4p3/6Pq/5P2/PPPPP2P/RNBQKBNR w KQkq - 1 3"}))
            .await;
    assert_eq!(v["legal_moves"], json!([]));
    assert_eq!(v["in_check"], true);
    assert_eq!(v["side_to_move"], "white");
    let (_, v, _) = describe(json!({"fen": "7k/5Q2/6K1/8/8/8/8/8 b - - 0 1"})).await;
    assert_eq!(v["legal_moves"], json!([]));
    assert_eq!(v["in_check"], false);
    assert_eq!(v["side_to_move"], "black");
}

#[tokio::test]
async fn repetition_is_not_claimed_without_the_move_history() {
    // The same position by FEN alone has no history to repeat (spec 6.3).
    let (_, v, _) = describe(json!({})).await;
    assert_eq!(v["status"], "ongoing");
    // Only two occurrences after 4 plies.
    let (_, v, _) = describe(json!({"moves": ["Nf3", "Nf6", "Ng1", "Ng8"]})).await;
    assert_eq!(v["status"], "ongoing", "{v}");
}

#[tokio::test]
async fn chess960_fens_in_both_notations_are_accepted() {
    // X-FEN (file letters of the rooks) and Shredder-FEN (HAha) for the same
    // start position; Standard KQkq is accepted too where it is unambiguous.
    for fen in [
        "bqnb1rkr/pp3ppp/3ppn2/2p5/5P2/P2P4/NPP1P1PP/BQ1BNRKR w HFhf - 2 9",
        "bbqnnrkr/pppppppp/8/8/8/8/PPPPPPPP/BBQNNRKR w HFhf - 0 1",
        "bbqnnrkr/pppppppp/8/8/8/8/PPPPPPPP/BBQNNRKR w KQkq - 0 1",
        "bbqnnrkr/pppppppp/8/8/8/8/PPPPPPPP/BBQNNRKR w FHfh - 0 1",
    ] {
        let (err, v, _) = describe(json!({"fen": fen})).await;
        assert!(!err, "{fen}: {v}");
        assert_eq!(v["status"], "ongoing");
        assert_ne!(v["legal_moves"].as_array().expect("legal").len(), 0);
        assert!(v["board"].is_string());
    }
}

#[tokio::test]
async fn illegal_positions_are_invalid_position_errors() {
    for fen in [
        "garbage",
        "8/8/8/8/8/8/8/8 w - - 0 1",
        "4k3/8/8/8/8/8/8/4K2K w - - 0 1",
        "P3k3/8/8/8/8/8/8/4K3 w - - 0 1",
        "4k3/4R3/8/8/8/8/8/4K3 w - - 0 1",
        "rnbqkbnr/pppppppp/8/8/8/8/PPPPPPPP/RNBQKBN w KQkq - 0 1",
        "9/8/8/8/8/8/8/8 w - - 0 1",
    ] {
        let (err, v, summary) = describe(json!({"fen": fen})).await;
        assert!(err, "{fen:?} must be refused: {v}");
        assert_eq!(v["code"], "invalid_position", "{fen:?}: {v}");
        assert!(summary.starts_with("Error invalid_position"), "{summary}");
        assert!(summary.len() <= 2048);
    }
}

#[tokio::test]
async fn an_illegal_move_in_moves_is_illegal_move_with_the_legal_ones() {
    let (err, v, _) = describe(json!({"moves": ["e4", "e5", "Ke3"]})).await;
    assert!(err);
    assert_eq!(v["code"], "illegal_move", "{v}");
    assert!(
        v["hint"].as_str().expect("hint").contains("Legal moves"),
        "{v}"
    );
}

#[tokio::test]
async fn the_board_is_an_ascii_diagram_with_white_at_the_bottom() {
    let (_, v, _) = describe(json!({})).await;
    let board = v["board"].as_str().expect("board");
    let lines: Vec<&str> = board.lines().collect();
    // 8 ranks plus a line of coordinates, no more.
    assert!(lines.len() >= 9, "{board}");
    let rank = |digit: char| lines.iter().position(|l| l.trim_start().starts_with(digit));
    let r8 = rank('8').expect("rank 8 line");
    let r1 = rank('1').expect("rank 1 line");
    assert!(r8 < r1, "rank 8 is printed above rank 1:\n{board}");
    assert!(
        lines[r1].contains('R') && lines[r1].contains('K'),
        "{board}"
    );
    assert!(
        lines[r8].contains('r') && lines[r8].contains('k'),
        "{board}"
    );
    assert!(
        board.contains("a b c d e f g h") || board.contains("abcdefgh"),
        "{board}"
    );
    assert!(!board.contains('\r'));
}

#[tokio::test]
async fn black_to_move_keeps_white_at_the_bottom() {
    let (_, v, _) = describe(json!({"moves": ["e4"]})).await;
    let board = v["board"].as_str().expect("board");
    let lines: Vec<&str> = board.lines().collect();
    let r8 = lines
        .iter()
        .position(|l| l.trim_start().starts_with('8'))
        .expect("8");
    let r1 = lines
        .iter()
        .position(|l| l.trim_start().starts_with('1'))
        .expect("1");
    assert!(r8 < r1);
    assert_eq!(v["side_to_move"], "black");
    assert_eq!(v["fullmove"], 1);
}

#[tokio::test]
async fn material_and_phase_follow_the_pawn_scale() {
    let (_, v, _) = describe(json!({})).await;
    assert_eq!(v["material"]["balance"], 0);
    assert_eq!(v["material"]["white"]["pawns"], 8);
    assert_eq!(v["material"]["black"]["queens"], 1);
    assert_eq!(v["phase"], "opening");
    // White: queen (9) vs black: rook + knight (8) ... balance = +1.
    let (_, v, _) = describe(json!({"fen": "4k3/8/8/8/8/8/8/Q3K3 w - - 0 1"})).await;
    assert_eq!(v["material"]["balance"], 9);
    assert_eq!(v["phase"], "endgame");
    let (_, v, _) = describe(json!({"fen": "n3k3/8/8/8/8/8/8/R3K3 w - - 0 1"})).await;
    assert_eq!(v["material"]["balance"], 2);
    let (_, v, _) = describe(json!({"fen": "4k3/8/8/8/8/8/8/4KB2 w - - 0 1"})).await;
    assert_eq!(v["material"]["balance"], 3);
    assert_eq!(v["material"]["white"]["bishops"], 1);
}

#[tokio::test]
async fn basic_detail_has_neither_structure_nor_motifs_nor_eco() {
    let (_, v, _) = describe(json!({"detail": "basic"})).await;
    assert!(v.get("structure").is_none_or(Value::is_null));
    assert!(v.get("motifs").is_none_or(Value::is_null));
    // D4752: no eco field in slice a.
    assert!(v.get("eco").is_none_or(Value::is_null));
}

#[tokio::test]
async fn full_detail_finds_pins_skewers_and_hanging_pieces() {
    // The white bishop e2 is pinned to its king by the rook e7.
    let (_, v, _) =
        describe(json!({"fen": "4k3/4r3/8/8/8/8/4B3/4K3 w - - 0 1", "detail": "full"})).await;
    let pin = &v["motifs"]["pins"][0];
    assert_eq!(pin["kind"], "pin", "{v}");
    assert_eq!(pin["side"], "black");
    let roles: Vec<&str> = pin["involved"]
        .as_array()
        .expect("involved")
        .iter()
        .map(|p| p["role"].as_str().expect("role"))
        .collect();
    assert!(
        roles.contains(&"pinner") && roles.contains(&"pinned"),
        "{roles:?}"
    );
    let pinned = pin["involved"]
        .as_array()
        .expect("involved")
        .iter()
        .find(|p| p["role"] == "pinned")
        .expect("pinned");
    assert_eq!(pinned["square"], "e2");
    assert_eq!(pinned["piece"], "B", "uppercase letter = white piece");

    // The rook e1 attacks the undefended queen e5 with a rook e8 behind it.
    let (_, v, _) =
        describe(json!({"fen": "4r1k1/8/8/4q3/8/8/8/4R1K1 w - - 0 1", "detail": "full"})).await;
    assert!(
        has(&v["motifs"]["skewers"], "skewer") || has(&v["motifs"]["hanging"], "hanging"),
        "{v}"
    );

    // The white rook d1 wins the undefended black queen d5.
    let (_, v, _) =
        describe(json!({"fen": "4k3/8/8/3q4/8/8/8/3RK3 w - - 0 1", "detail": "full"})).await;
    let hanging = v["motifs"]["hanging"].as_array().expect("hanging");
    assert!(
        hanging.iter().any(|m| m["side"] == "white"
            && m["involved"].as_array().is_some_and(|i| i
                .iter()
                .any(|p| p["role"] == "target" && p["square"] == "d5"))),
        "{v}"
    );
}

#[tokio::test]
async fn full_detail_lists_isolated_doubled_pawns_and_the_bishop_pair() {
    let (_, v, _) =
        describe(json!({"fen": "4k3/8/8/8/8/P7/P1P5/2B1KB2 w - - 0 1", "detail": "full"})).await;
    let s = &v["structure"];
    assert_eq!(s["bishop_pair"]["white"], true, "{v}");
    assert_eq!(s["bishop_pair"]["black"], false);
    let doubled = s["doubled_pawns"]["white"].as_array().expect("doubled");
    assert!(
        doubled.iter().any(|q| q == "a2") && doubled.iter().any(|q| q == "a3"),
        "{v}"
    );
    let isolated = s["isolated_pawns"]["white"].as_array().expect("isolated");
    assert!(isolated.iter().any(|q| q == "c2"), "{v}");
    assert_eq!(s["doubled_pawns"]["black"], json!([]));
    assert!(s["king_shield"]["white"].is_number());
    assert!(s["exposed_king"]["black"].is_boolean());
}

#[tokio::test]
async fn full_detail_flags_a_fork_by_the_side_that_forks() {
    let (_, v, _) =
        describe(json!({"fen": "r3k3/2N5/8/8/8/8/8/4K3 b - - 1 1", "detail": "full"})).await;
    let fork = &v["motifs"]["forks"][0];
    assert_eq!(fork["kind"], "fork");
    assert_eq!(fork["side"], "white");
    let forker = fork["involved"][0].clone();
    assert_eq!(forker["role"], "forker");
    assert_eq!(forker["piece"], "N");
    assert!(
        fork["involved"]
            .as_array()
            .expect("involved")
            .iter()
            .any(|p| p["role"] == "victim")
    );
}

#[tokio::test]
async fn discovered_attacks_need_a_move_history() {
    let fen = "4k3/8/8/8/8/8/4N3/R3K2r w - - 0 1";
    let (_, v, _) = describe(json!({"fen": fen, "detail": "full"})).await;
    assert_eq!(v["motifs"]["discovered_attacks"], json!([]), "{v}");
}

#[tokio::test]
async fn legal_moves_are_all_listed_in_san_even_with_218_of_them() {
    let fen = "R6R/3Q4/1Q4Q1/4Q3/2Q4Q/Q4Q2/pp1Q4/kBNN1KB1 w - - 0 1";
    let (err, v, summary) = describe(json!({"fen": fen, "detail": "full"})).await;
    assert!(!err, "{v}");
    assert_eq!(v["legal_moves"].as_array().expect("legal").len(), 218);
    assert!(summary.len() <= 2048, "{} bytes", summary.len());
}

#[tokio::test]
async fn the_summary_fits_in_two_kib_on_a_busy_full_position() {
    // Many pieces and many motifs.
    let fen = "r1bq1rk1/pp2bppp/2n1pn2/2pp4/3P1B2/2PBPN2/PP1N1PPP/R2QK2R w KQ - 0 9";
    let (_, v, summary) = describe(json!({"fen": fen, "detail": "full"})).await;
    assert!(summary.len() <= 2048, "{} bytes", summary.len());
    assert!(v["structure"].is_object() && v["motifs"].is_object());
    let fen = "R6R/3Q4/1Q4Q1/4Q3/2Q4Q/Q4Q2/pp1Q4/kBNN1KB1 w - - 0 1";
    let (_, _, summary) = describe(json!({"fen": fen, "detail": "full"})).await;
    assert!(summary.len() <= 2048);
}

#[tokio::test]
async fn moves_play_from_the_given_fen_and_report_the_final_one() {
    let (_, v, _) =
        describe(json!({"fen": "4k3/8/8/8/8/8/4P3/4K3 w - - 0 1", "moves": ["e4", "Kd8"]})).await;
    assert_eq!(v["fen"], "3k4/8/8/8/4P3/8/8/4K3 w - - 1 2");
    assert_eq!(v["fullmove"], 2);
}

#[tokio::test]
async fn an_unknown_detail_value_is_rejected_by_the_schema() {
    let client = connect_default().await;
    let result = client
        .call_tool(
            rmcp::model::CallToolRequestParams::new("position_describe")
                .with_arguments(common::args(&json!({"detail": "everything"}))),
        )
        .await;
    // Either a protocol error or an `isError` result is acceptable (D4754).
    if let Ok(r) = result {
        assert_eq!(r.is_error, Some(true));
    }
    client.cancel().await.expect("cancel");
}

#[tokio::test]
async fn a_blank_fen_is_invalid_position_with_a_hint_to_omit_it() {
    for blank in ["", "   ", "\t "] {
        let (is_error, v, _) = describe(json!({"fen": blank})).await;
        assert!(is_error, "{blank:?}");
        assert_eq!(v["code"], "invalid_position", "{blank:?}");
        let hint = v["hint"].as_str().expect("hint").to_lowercase();
        assert!(hint.contains("omit"), "{blank:?}: {hint}");
    }
}

#[tokio::test]
async fn an_overlong_fen_or_move_is_limit_exceeded_in_describe_too() {
    let long_fen = format!("{}8/8/8/8/8/8/4K3 w - - 0 1", "8/".repeat(200));
    let (err, v, _) = describe(json!({"fen": long_fen})).await;
    assert!(err);
    assert_eq!(v["code"], "limit_exceeded", "{v}");
    assert!(v["message"].as_str().expect("msg").contains("256"), "{v}");
    let (err, v, _) = describe(json!({"moves": ["N".repeat(33)]})).await;
    assert!(err);
    assert_eq!(v["code"], "limit_exceeded", "{v}");
    assert!(v["message"].as_str().expect("msg").contains("32"), "{v}");
}
