//! CLI integration tests for `pcg.generate`, `verify.bisect`, and `verify.branch_compare`.

use std::process::Command;

use serde_json::{Value, json};

fn bin() -> &'static str {
    env!("CARGO_BIN_EXE_aetheria")
}

fn run_json(args: &[&str]) -> (i32, Value) {
    let output = Command::new(bin())
        .args(args)
        .output()
        .expect("run aetheria CLI");
    let code = output.status.code().unwrap_or(-1);
    let stdout = String::from_utf8_lossy(&output.stdout);
    let stderr = String::from_utf8_lossy(&output.stderr);
    let value: Value = serde_json::from_str(stdout.trim()).unwrap_or_else(|err| {
        panic!("invalid JSON stdout (code={code}, err={err}): stdout={stdout} stderr={stderr}")
    });
    (code, value)
}

#[test]
fn cli_pcg_generate_bsp_deterministic_and_generic_call() {
    let (code, first) = run_json(&[
        "--json",
        "pcg",
        "generate",
        "--algorithm",
        "bsp_dungeon",
        "--seed",
        "42",
        "--width",
        "32",
        "--height",
        "24",
    ]);
    assert_eq!(code, 0, "result: {first}");
    assert_eq!(first["algorithm"], "bsp_dungeon");
    assert_eq!(first["seed"], 42);
    assert_eq!(first["solved"], true);
    assert_eq!(first["tiles"].as_array().unwrap().len(), 32 * 24);
    assert!(!first["rooms"].as_array().unwrap().is_empty());
    assert_eq!(first["reachability"]["checked"], true);
    assert_eq!(first["reachability"]["reachable"], true);
    assert_eq!(first["reachability"]["entry_reachable_exit"], true);

    let (code2, second) = run_json(&[
        "--json",
        "pcg",
        "generate",
        "--algorithm",
        "bsp_dungeon",
        "--seed",
        "42",
        "--width",
        "32",
        "--height",
        "24",
    ]);
    assert_eq!(code2, 0);
    assert_eq!(first, second, "CLI pcg generation must be deterministic");

    let (code3, via_call) = run_json(&[
        "--json",
        "call",
        "pcg.generate",
        "--params",
        r#"{"algorithm":"bsp_dungeon","seed":42,"width":32,"height":24}"#,
    ]);
    assert_eq!(code3, 0, "result: {via_call}");
    assert_eq!(first, via_call);
}

#[test]
fn cli_pcg_generate_wfc_with_json_rules() {
    let params = json!({
        "rules": [{
            "name": "floor",
            "north": ["floor"],
            "east": ["floor"],
            "south": ["floor"],
            "west": ["floor"],
            "walkable": true
        }],
        "seed": 9
    })
    .to_string();
    let (code, result) = run_json(&[
        "--json",
        "pcg",
        "generate",
        "--algorithm",
        "wfc_2d",
        "--width",
        "4",
        "--height",
        "3",
        "--params",
        &params,
    ]);
    assert_eq!(code, 0, "result: {result}");
    assert_eq!(result["algorithm"], "wfc_2d");
    assert_eq!(result["seed"], 9);
    assert_eq!(result["solved"], true);
    assert_eq!(result["tiles"].as_array().unwrap().len(), 12);
    assert_eq!(result["reachability"]["reachable"], true);
    assert_eq!(result["entry"], json!([0, 0]));
    assert_eq!(result["exit"], json!([3, 2]));
}

#[test]
fn cli_verify_bisect_clean_and_hash_divergence() {
    let (code, clean) = run_json(&[
        "--json",
        "verify",
        "bisect",
        "--level",
        "floor_01_benchmark",
        "--max-ticks",
        "8",
        "--params",
        "{}",
    ]);
    assert_eq!(code, 0, "result: {clean}");
    assert_eq!(clean["report"]["kind"], "Clean");

    let (code2, generic) = run_json(&[
        "--json",
        "call",
        "verify.bisect",
        "--params",
        r#"{"level_id":"floor_01_benchmark","ticks":8}"#,
    ]);
    assert_eq!(code2, 0, "result: {generic}");
    assert_eq!(generic["report"]["kind"], "Clean");

    let zero = "0".repeat(64);
    let params = json!({
        "level_id": "floor_01_benchmark",
        "expected_checkpoints": [{ "tick": 5, "hash": zero }]
    })
    .to_string();
    let (code3, divergent) = run_json(&["--json", "verify", "bisect", "--params", &params]);
    assert_eq!(code3, 0, "result: {divergent}");
    assert_eq!(divergent["report"]["kind"], "FoundHashDivergence");
    assert_eq!(divergent["report"]["first_bad_tick"], 5);
}

#[test]
fn cli_verify_branch_compare_divergence_is_deterministic() {
    let params = json!({
        "fork_tick": 0,
        "ticks": 6,
        "baseline_inputs": [{
            "player_id": 0,
            "move_x": 1,
            "move_y": 0,
            "aim_x": 32767,
            "aim_y": 0,
            "buttons": 4
        }],
        "branch_inputs": []
    })
    .to_string();
    let (code, result) = run_json(&["--json", "verify", "branch_compare", "--params", &params]);
    assert_eq!(code, 0, "result: {result}");
    assert_eq!(result["report"]["fork_tick"], 0);
    assert_eq!(result["report"]["ticks_compared"], 6);
    assert_eq!(result["report"]["diverged"], true);
    assert_eq!(result["report"]["first_divergence_tick"], 1);

    let (code2, generic) = run_json(&[
        "--json",
        "call",
        "verify.branch_compare",
        "--params",
        r#"{"fork_tick":0,"horizon_ticks":4}"#,
    ]);
    assert_eq!(code2, 0, "result: {generic}");
    assert_eq!(generic["report"]["diverged"], false);
    assert_eq!(generic["report"]["ticks_compared"], 4);
}
