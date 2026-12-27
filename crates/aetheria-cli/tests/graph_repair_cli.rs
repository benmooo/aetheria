//! CLI integration tests for `perceive.graph` and `verify.auto_repair` exposure.

use std::process::Command;

use serde_json::Value;

fn bin() -> &'static str {
    env!("CARGO_BIN_EXE_aetheria")
}

#[test]
fn cli_spec_schema_exposes_graph_and_auto_repair_commands() {
    let output = Command::new(bin())
        .args(["--json", "spec", "schema"])
        .output()
        .expect("run aetheria spec schema");
    assert_eq!(output.status.code(), Some(0));
    let body: Value = serde_json::from_slice(&output.stdout).expect("valid JSON on stdout");
    let schemas = body
        .get("command_schemas")
        .and_then(Value::as_object)
        .expect("command_schemas object");
    assert_eq!(schemas.len(), 57);
    for name in ["perceive.graph", "verify.auto_repair"] {
        let schema = schemas
            .get(name)
            .unwrap_or_else(|| panic!("missing schema for {name}"));
        assert!(
            schema
                .get("$schema")
                .and_then(Value::as_str)
                .is_some_and(|s| s.contains("2020-12")),
            "schema for {name} must target JSON Schema 2020-12: {schema}"
        );
        assert!(
            schema.get("properties").is_some_and(Value::is_object),
            "schema for {name} must expose properties"
        );
    }
    let graph_props = schemas["perceive.graph"]["properties"]
        .as_object()
        .expect("graph properties");
    for key in [
        "world_id",
        "max_tokens",
        "proximity_radius",
        "los_radius",
        "reachability_cell_size",
    ] {
        assert!(graph_props.contains_key(key), "missing graph param {key}");
    }
    let repair_props = schemas["verify.auto_repair"]["properties"]
        .as_object()
        .expect("repair properties");
    for key in [
        "world_id",
        "apply",
        "include_reachability",
        "player_diameter",
        "max_total_proposals",
    ] {
        assert!(
            repair_props.contains_key(key),
            "missing auto_repair param {key}"
        );
    }
}

#[test]
fn cli_routes_graph_and_auto_repair_actions_to_protocol_dispatch() {
    for (args, expected_code) in [
        (
            vec![
                "--json",
                "perceive",
                "graph",
                "--params",
                r#"{"world_id":"missing_world"}"#,
            ],
            "ERR_UNKNOWN_WORLD",
        ),
        (
            vec![
                "--json",
                "verify",
                "auto_repair",
                "--params",
                r#"{"world_id":"missing_world"}"#,
            ],
            "ERR_UNKNOWN_WORLD",
        ),
    ] {
        let output = Command::new(bin()).args(&args).output().expect("run CLI");
        assert_eq!(output.status.code(), Some(1), "args: {args:?}");
        let err: Value = serde_json::from_slice(&output.stdout).expect("structured error JSON");
        assert_eq!(err.get("code").and_then(Value::as_str), Some(expected_code));
    }
}
