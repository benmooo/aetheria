//! Integration tests for `perceive.graph` and `verify.auto_repair`.

use std::collections::BTreeSet;

use aetheria_protocol::{
    Capability, CapabilitySet, ErrorCode, JsonRpcRequest, ProtocolError, SessionManager,
    command_schemas, lookup_command,
};
use serde_json::{Value, json};

fn call(
    mgr: &mut SessionManager,
    caps: &CapabilitySet,
    method: &str,
    params: Value,
) -> Result<Value, ProtocolError> {
    let resp = mgr.dispatch(&JsonRpcRequest::new(json!(1), method, params), caps);
    match resp.result {
        Some(value) => Ok(value),
        None => Err(resp
            .error
            .map(|err| err.data)
            .unwrap_or_else(|| ProtocolError::invalid_params("missing error payload"))),
    }
}

fn ok(mgr: &mut SessionManager, caps: &CapabilitySet, method: &str, params: Value) -> Value {
    call(mgr, caps, method, params).unwrap_or_else(|err| panic!("{method} failed: {err}"))
}

fn load_embedded(mgr: &mut SessionManager, caps: &CapabilitySet) -> (String, Value) {
    let loaded = ok(
        mgr,
        caps,
        "world.load",
        json!({ "project_path": "embedded://blueprint" }),
    );
    let world_id = loaded["world_id"].as_str().expect("world_id").to_string();
    (world_id, loaded)
}

fn edge_kind(edge: &Value) -> &str {
    edge.get("kind")
        .or_else(|| edge.get("edge_kind"))
        .and_then(Value::as_str)
        .unwrap_or("")
}

#[test]
fn graph_and_auto_repair_commands_registered_with_metadata_and_schema() {
    let cases = [
        (
            "perceive.graph",
            "perceive",
            "aetheria_perceive_graph",
            Capability::Read,
            false,
        ),
        (
            "verify.auto_repair",
            "verify",
            "aetheria_verify_auto_repair",
            Capability::Mutate,
            true,
        ),
    ];
    let schemas = command_schemas();
    for (name, namespace, mcp, cap, mutates) in cases {
        let meta = lookup_command(name).unwrap_or_else(|| panic!("missing command {name}"));
        assert_eq!(meta.namespace, namespace);
        assert_eq!(meta.mcp_tool_name, mcp);
        assert_eq!(meta.required_capability, cap);
        assert_eq!(meta.mutates_world, mutates);
        assert!(!meta.summary.is_empty());
        let schema = schemas
            .get(name)
            .unwrap_or_else(|| panic!("missing schema for {name}"));
        let dollar_schema = schema.get("$schema").and_then(Value::as_str).unwrap_or("");
        assert!(dollar_schema.contains("2020-12"));
    }
    let graph_props = schemas["perceive.graph"]["properties"]
        .as_object()
        .expect("graph properties");
    for key in [
        "world_id",
        "max_tokens",
        "proximity_radius",
        "los_radius",
        "max_proximity_neighbors",
        "max_edges",
        "reachability_cell_size",
        "max_reachability_cells",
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
        "max_proposals_per_issue",
        "max_total_proposals",
    ] {
        assert!(
            repair_props.contains_key(key),
            "missing auto_repair param {key}"
        );
    }
}

#[test]
fn perceive_graph_is_deterministic_budgeted_and_validated() {
    let mut mgr = SessionManager::new();
    let caps = CapabilitySet::all();
    let (world_id, _) = load_embedded(&mut mgr, &caps);

    let first = ok(
        &mut mgr,
        &caps,
        "perceive.graph",
        json!({ "world_id": world_id }),
    );
    let second = ok(
        &mut mgr,
        &caps,
        "perceive.graph",
        json!({ "world_id": world_id }),
    );
    assert_eq!(first, second, "perceive.graph must be deterministic");

    let graph = &first["graph"];
    let nodes = graph["nodes"].as_array().expect("nodes array");
    let edges = graph["edges"].as_array().expect("edges array");
    assert!(!nodes.is_empty(), "graph must contain nodes: {graph}");
    assert!(graph["total_nodes"].as_u64().unwrap() >= nodes.len() as u64);
    assert!(graph["total_edges"].as_u64().unwrap() >= edges.len() as u64);
    assert_eq!(
        graph["omitted_nodes"].as_u64().unwrap_or(0) + nodes.len() as u64,
        graph["total_nodes"].as_u64().unwrap()
    );
    assert_eq!(
        graph["omitted_edges"].as_u64().unwrap_or(0) + edges.len() as u64,
        graph["total_edges"].as_u64().unwrap()
    );
    assert!(graph["estimated_tokens"].as_u64().unwrap() > 0);
    assert!(
        graph["estimated_tokens"].as_u64().unwrap() <= 600,
        "default token budget exceeded: {}",
        graph["estimated_tokens"]
    );

    let full = ok(
        &mut mgr,
        &caps,
        "perceive.graph",
        json!({ "world_id": world_id, "max_tokens": 100_000 }),
    );
    let full_graph = &full["graph"];
    let full_nodes = full_graph["nodes"].as_array().expect("full nodes");
    let full_edges = full_graph["edges"].as_array().expect("full edges");
    assert_eq!(
        full_nodes.len() as u64,
        full_graph["total_nodes"].as_u64().unwrap()
    );
    assert!(!full_edges.is_empty(), "unbounded graph must contain edges");
    let kinds: BTreeSet<&str> = full_edges.iter().map(edge_kind).collect();
    assert!(
        kinds.len() >= 2,
        "expected multiple semantic edge kinds, got {kinds:?}"
    );
    assert!(
        kinds.iter().any(|k| *k == "proximity" || *k == "spatial"),
        "expected spatial/proximity edge kinds, got {kinds:?}"
    );
    assert!(
        kinds
            .iter()
            .any(|k| *k == "line_of_sight" || *k == "reachability"),
        "expected line-of-sight or reachability edge kinds, got {kinds:?}"
    );

    let small = ok(
        &mut mgr,
        &caps,
        "perceive.graph",
        json!({ "world_id": world_id, "max_tokens": 120 }),
    );
    let small_graph = &small["graph"];
    let small_nodes = small_graph["nodes"].as_array().expect("small nodes");
    let small_edges = small_graph["edges"].as_array().expect("small edges");
    assert!(small_graph["estimated_tokens"].as_u64().unwrap() <= 120);
    assert!(small_nodes.len() <= nodes.len());
    assert!(small_edges.len() <= full_edges.len());
    let omitted = small_graph["omitted_nodes"].as_u64().unwrap_or(0)
        + small_graph["omitted_edges"].as_u64().unwrap_or(0);
    assert!(omitted > 0, "small token budget must omit nodes/edges");

    for params in [
        json!({ "world_id": world_id, "max_tokens": 0 }),
        json!({ "world_id": world_id, "max_proximity_neighbors": 0 }),
        json!({ "world_id": world_id, "max_edges": 0 }),
        json!({ "world_id": world_id, "max_reachability_cells": 0 }),
        json!({ "world_id": world_id, "proximity_radius": 0.0 }),
        json!({ "world_id": world_id, "los_radius": -5.0 }),
        json!({ "world_id": world_id, "reachability_cell_size": 0.0 }),
    ] {
        let err = call(&mut mgr, &caps, "perceive.graph", params.clone())
            .expect_err("invalid graph params must fail");
        assert_eq!(err.code, ErrorCode::ErrInvalidParams, "params: {params}");
    }
    let missing = call(
        &mut mgr,
        &caps,
        "perceive.graph",
        json!({ "world_id": "missing_world" }),
    )
    .expect_err("missing world must fail");
    assert_eq!(missing.code, ErrorCode::ErrUnknownWorld);
}

#[test]
fn verify_auto_repair_dry_run_then_apply_restores_hp_within_bounds() {
    let mut mgr = SessionManager::new();
    let caps = CapabilitySet::all();
    let (world_id, loaded) = load_embedded(&mut mgr, &caps);
    let hash_initial = loaded["hash"].as_str().expect("hash").to_string();

    let player_query = ok(
        &mut mgr,
        &caps,
        "entity.query",
        json!({ "world_id": world_id, "tags": ["player"] }),
    );
    let player_id = player_query["page"]["items"][0]["entity_id"].clone();

    let patched = ok(
        &mut mgr,
        &caps,
        "entity.patch_component",
        json!({
            "world_id": world_id,
            "entity_id": player_id,
            "component": "combat.health",
            "patch": { "hp_bp": 99999 }
        }),
    );
    assert_eq!(patched["current"]["hp_bp"], 99999);
    let world_hash_corrupt = patched["hash"].as_str().expect("hash").to_string();
    assert_ne!(world_hash_corrupt, hash_initial);

    let invariants = ok(
        &mut mgr,
        &caps,
        "verify.invariants",
        json!({ "world_id": world_id }),
    );
    assert_eq!(invariants["passed"], false);
    assert!(
        invariants["violations"]
            .as_array()
            .expect("violations")
            .iter()
            .any(|v| v["rule_id"] == "hp_within_bounds"),
        "expected hp_within_bounds violation: {invariants}"
    );

    let dry = ok(
        &mut mgr,
        &caps,
        "verify.auto_repair",
        json!({ "world_id": world_id }),
    );
    assert_eq!(dry["applied"], false);
    assert_eq!(dry["hash_before"], world_hash_corrupt);
    assert_eq!(dry["hash_after"], world_hash_corrupt);
    let report = &dry["report"];
    assert!(report["issues_considered"].as_u64().unwrap() >= 1);
    assert!(!report["passing"].as_array().expect("passing").is_empty());
    assert_eq!(
        report["selected"]["proposal"]["rule_id"],
        json!("hp_within_bounds")
    );
    assert_eq!(report["selected"]["preflight_passed"], true);
    assert_eq!(report["selected"]["dry_run"]["resolved"], true);
    assert_eq!(report["reachability_before"], true);
    assert_eq!(report["reachability_after"], true);
    assert_eq!(report["unresolved_issues"], 0);
    match &report["selected"]["proposal"]["action"] {
        Value::Object(actions) => assert!(
            actions.contains_key("PatchComponent"),
            "expected PatchComponent action, got {actions:?}"
        ),
        other => panic!("expected externally tagged action object, got {other:?}"),
    }

    let dry_again = ok(
        &mut mgr,
        &caps,
        "verify.auto_repair",
        json!({ "world_id": world_id }),
    );
    assert_eq!(dry, dry_again, "dry-run repair must be deterministic");

    let after_dry_inv = ok(
        &mut mgr,
        &caps,
        "verify.invariants",
        json!({ "world_id": world_id }),
    );
    assert_eq!(after_dry_inv["passed"], false);
    let after_dry_player = ok(
        &mut mgr,
        &caps,
        "entity.inspect",
        json!({ "world_id": world_id, "entity_id": player_id }),
    );
    assert_eq!(
        after_dry_player["components"]["combat.health"]["hp_bp"],
        99999
    );

    let applied = ok(
        &mut mgr,
        &caps,
        "verify.auto_repair",
        json!({ "world_id": world_id, "apply": true }),
    );
    assert_eq!(applied["applied"], true);
    assert_eq!(applied["hash_before"], world_hash_corrupt);
    assert_ne!(applied["hash_after"], world_hash_corrupt);
    assert_eq!(applied["report"], dry["report"]);

    let fixed_inv = ok(
        &mut mgr,
        &caps,
        "verify.invariants",
        json!({ "world_id": world_id }),
    );
    assert_eq!(fixed_inv["passed"], true, "repair should resolve invariant");
    let fixed_player = ok(
        &mut mgr,
        &caps,
        "entity.inspect",
        json!({ "world_id": world_id, "entity_id": player_id }),
    );
    let hp = fixed_player["components"]["combat.health"]["hp_bp"]
        .as_i64()
        .expect("hp_bp");
    let max_hp = fixed_player["components"]["combat.health"]["max_hp_bp"]
        .as_i64()
        .expect("max_hp_bp");
    assert!(hp >= 0 && hp <= max_hp, "hp {hp} not within 0..={max_hp}");
}

#[test]
fn verify_auto_repair_clean_world_and_invalid_params() {
    let mut mgr = SessionManager::new();
    let caps = CapabilitySet::all();
    let (world_id, loaded) = load_embedded(&mut mgr, &caps);
    let hash = loaded["hash"].as_str().expect("hash").to_string();

    let clean = ok(
        &mut mgr,
        &caps,
        "verify.auto_repair",
        json!({ "world_id": world_id }),
    );
    assert_eq!(clean["applied"], false);
    assert_eq!(clean["hash_before"], hash);
    assert_eq!(clean["hash_after"], hash);
    assert_eq!(clean["report"]["issues_considered"], 0);
    assert_eq!(clean["report"]["proposals_tested"], 0);
    assert!(clean["report"]["selected"].is_null());
    assert_eq!(clean["report"]["reachability_before"], true);

    let no_reach = ok(
        &mut mgr,
        &caps,
        "verify.auto_repair",
        json!({
            "world_id": world_id,
            "include_reachability": false,
            "player_diameter": 8.0
        }),
    );
    assert_eq!(no_reach["applied"], false);
    assert!(no_reach["report"]["reachability_before"].is_null());

    for params in [
        json!({ "world_id": world_id, "player_diameter": 0.0 }),
        json!({ "world_id": world_id, "player_diameter": -2.0 }),
        json!({ "world_id": world_id, "max_proposals_per_issue": 0 }),
        json!({ "world_id": world_id, "max_total_proposals": 0 }),
    ] {
        let err = call(&mut mgr, &caps, "verify.auto_repair", params.clone())
            .expect_err("invalid auto_repair params must fail");
        assert_eq!(err.code, ErrorCode::ErrInvalidParams, "params: {params}");
    }
    let missing = call(
        &mut mgr,
        &caps,
        "verify.auto_repair",
        json!({ "world_id": "missing_world" }),
    )
    .expect_err("missing world must fail");
    assert_eq!(missing.code, ErrorCode::ErrUnknownWorld);
}
