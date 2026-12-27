//! End-to-end protocol tests for `pcg.generate`, `verify.bisect`,
//! `verify.branch_compare`, and `scene.patch`.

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

fn player_cell() -> Value {
    json!({
        "player_id": 0,
        "move_x": 1,
        "move_y": 0,
        "aim_x": 32767,
        "aim_y": 0,
        "buttons": 4
    })
}

#[test]
fn new_commands_are_registered_with_metadata_and_schemas() {
    let cases = [
        (
            "pcg.generate",
            "pcg",
            "aetheria_pcg_generate",
            Capability::Read,
            false,
        ),
        (
            "verify.bisect",
            "verify",
            "aetheria_verify_bisect",
            Capability::Verify,
            false,
        ),
        (
            "verify.branch_compare",
            "verify",
            "aetheria_verify_branch_compare",
            Capability::Verify,
            false,
        ),
        (
            "scene.patch",
            "scene",
            "aetheria_scene_patch",
            Capability::Mutate,
            true,
        ),
    ];
    let schemas = command_schemas();
    for (name, namespace, mcp, capability, mutates) in cases {
        let meta = lookup_command(name).unwrap_or_else(|| panic!("{name} registered"));
        assert_eq!(meta.namespace, namespace);
        assert_eq!(meta.mcp_tool_name, mcp);
        assert_eq!(meta.required_capability, capability);
        assert_eq!(meta.mutates_world, mutates);
        let schema = schemas
            .get(name)
            .unwrap_or_else(|| panic!("{name} schema present"));
        assert!(schema["$schema"].as_str().unwrap_or("").contains("2020-12"));
    }
}

#[test]
fn pcg_generate_wfc_is_deterministic_and_validates_params() {
    let mut mgr = SessionManager::new();
    let caps = CapabilitySet::read_only();
    let params = json!({
        "algorithm": "wfc_2d",
        "seed": 7,
        "width": 6,
        "height": 4,
        "rules": [{
            "name": "floor",
            "north": ["floor"],
            "east": ["floor"],
            "south": ["floor"],
            "west": ["floor"],
            "weight": 1,
            "walkable": true
        }]
    });
    let first = ok(&mut mgr, &caps, "pcg.generate", params.clone());
    let second = ok(&mut mgr, &caps, "pcg.generate", params);
    assert_eq!(first, second, "pcg.generate must be deterministic");
    assert_eq!(first["algorithm"], "wfc_2d");
    assert_eq!(first["solved"], true);
    assert_eq!(first["width"], 6);
    assert_eq!(first["height"], 4);
    assert_eq!(first["tiles"].as_array().unwrap().len(), 24);
    assert_eq!(first["walkable"].as_array().unwrap().len(), 24);
    assert!(
        first["walkable"]
            .as_array()
            .unwrap()
            .iter()
            .all(|v| v == true)
    );
    assert_eq!(first["reachability"]["checked"], true);
    assert_eq!(first["reachability"]["reachable"], true);
    assert_eq!(first["reachability"]["walkable_tiles"], 24);
    assert_eq!(first["reachability"]["reachable_tiles"], 24);
    assert_eq!(first["reachability"]["entry_reachable_exit"], true);
    assert_eq!(first["reachability"]["isolated_walkable_tiles"], 0);
    assert_eq!(first["entry"], json!([0, 0]));
    assert_eq!(first["exit"], json!([5, 3]));
    assert_eq!(first["hash"].as_str().unwrap().len(), 64);

    let bad_algo = call(
        &mut mgr,
        &caps,
        "pcg.generate",
        json!({ "algorithm": "unknown" }),
    )
    .unwrap_err();
    assert_eq!(bad_algo.code, ErrorCode::ErrInvalidParams);

    let missing_rules = call(
        &mut mgr,
        &caps,
        "pcg.generate",
        json!({ "algorithm": "wfc_2d" }),
    )
    .unwrap_err();
    assert_eq!(missing_rules.code, ErrorCode::ErrInvalidParams);
}

#[test]
fn pcg_generate_bsp_dungeon_reports_rooms_and_connected_reachability() {
    let mut mgr = SessionManager::new();
    let caps = CapabilitySet::read_only();
    let params = json!({
        "algorithm": "bsp_dungeon",
        "seed": 42,
        "width": 32,
        "height": 24
    });
    let first = ok(&mut mgr, &caps, "pcg.generate", params.clone());
    let second = ok(&mut mgr, &caps, "pcg.generate", params);
    assert_eq!(first, second, "BSP generation must be deterministic");
    assert_eq!(first["algorithm"], "bsp_dungeon");
    assert_eq!(first["solved"], true);
    assert_eq!(first["tiles"].as_array().unwrap().len(), 32 * 24);
    assert_eq!(first["walkable"].as_array().unwrap().len(), 32 * 24);
    assert!(!first["rooms"].as_array().unwrap().is_empty());
    assert!(!first["corridors"].as_array().unwrap().is_empty());
    assert_eq!(
        first["metadata"]["room_count"].as_u64().unwrap() as usize,
        first["rooms"].as_array().unwrap().len()
    );
    assert_eq!(
        first["metadata"]["corridor_count"].as_u64().unwrap() as usize,
        first["corridors"].as_array().unwrap().len()
    );
    assert_eq!(first["reachability"]["checked"], true);
    assert_eq!(first["reachability"]["reachable"], true);
    assert_eq!(first["reachability"]["entry_reachable_exit"], true);
    assert_eq!(first["reachability"]["isolated_walkable_tiles"], 0);
    assert!(first["reachability"]["walkable_tiles"].as_u64().unwrap() > 0);
    assert!(first["entry"].is_array());
    assert!(first["exit"].is_array());
    assert_eq!(first["hash"].as_str().unwrap().len(), 64);

    let alias = ok(
        &mut mgr,
        &caps,
        "pcg.generate",
        json!({
            "algorithm": "bsp",
            "seed": 42,
            "width": 32,
            "height": 24
        }),
    );
    assert_eq!(first, alias, "bsp alias must match bsp_dungeon canonically");

    let unchecked = ok(
        &mut mgr,
        &caps,
        "pcg.generate",
        json!({
            "algorithm": "bsp_dungeon",
            "seed": 42,
            "width": 32,
            "height": 24,
            "verify_reachability": false
        }),
    );
    assert_eq!(unchecked["reachability"]["checked"], false);
    assert_eq!(unchecked["reachability"]["reachable"], true);
}

#[test]
fn verify_bisect_clean_hash_divergence_and_violation_modes() {
    let mut mgr = SessionManager::new();
    let caps = CapabilitySet::all();
    let (world_id, _) = load_embedded(&mut mgr, &caps);
    ok(
        &mut mgr,
        &caps,
        "world.step",
        json!({ "world_id": world_id, "ticks": 20 }),
    );

    let clean = ok(
        &mut mgr,
        &caps,
        "verify.bisect",
        json!({ "world_id": world_id, "start_tick": 0, "end_tick": 20 }),
    );
    assert_eq!(clean["report"]["kind"], "Clean");
    assert!(
        clean["report"]["probes_executed"].as_u64().unwrap() >= 1,
        "clean bisection must run probes: {clean}"
    );

    let zero_hash = "0".repeat(64);
    let divergent = ok(
        &mut mgr,
        &caps,
        "verify.bisect",
        json!({
            "world_id": world_id,
            "expected_checkpoints": [{ "tick": 5, "hash": zero_hash }]
        }),
    );
    assert_eq!(divergent["report"]["kind"], "FoundHashDivergence");
    assert_eq!(divergent["report"]["first_bad_tick"], 5);
    assert_eq!(divergent["report"]["expected_hash"], zero_hash);
    assert_eq!(
        divergent["report"]["actual_hash"].as_str().unwrap().len(),
        64
    );
    assert_ne!(divergent["report"]["actual_hash"], zero_hash);

    let unsorted = call(
        &mut mgr,
        &caps,
        "verify.bisect",
        json!({
            "world_id": world_id,
            "expected_checkpoints": [
                { "tick": 5, "hash": zero_hash },
                { "tick": 2, "hash": zero_hash }
            ]
        }),
    )
    .unwrap_err();
    assert_eq!(unsorted.code, ErrorCode::ErrInvalidParams);

    // One-shot mode without a loaded session uses the embedded blueprint default.
    let standalone = ok(
        &mut mgr,
        &caps,
        "verify.bisect",
        json!({ "level_id": "floor_01_benchmark", "max_ticks": 8 }),
    );
    assert_eq!(standalone["report"]["kind"], "Clean");

    // Session with an always-failing declarative invariant finds the first bad tick.
    let mut files = aetheria_blueprint::default_project_files();
    let existing = files
        .get("invariants/core.toml")
        .cloned()
        .unwrap_or_default();
    files.insert(
        "invariants/core.toml".to_string(),
        format!(
            "{existing}\n[[invariant]]\nid = \"hp_must_be_zero\"\nkind = \"field_range\"\nseverity = \"error\"\ncomponent = \"combat.health\"\nfield = \"hp_bp\"\nmax = 0\n"
        ),
    );
    let bad_load = ok(
        &mut mgr,
        &caps,
        "world.load",
        json!({ "files": files, "level_id": "floor_01_benchmark" }),
    );
    let bad_world = bad_load["world_id"].as_str().unwrap().to_string();
    let violation = ok(
        &mut mgr,
        &caps,
        "verify.bisect",
        json!({
            "world_id": bad_world,
            "start_tick": 0,
            "end_tick": 3
        }),
    );
    assert_eq!(violation["report"]["kind"], "FoundViolation");
    assert_eq!(violation["report"]["first_bad_tick"], 1);
    assert_eq!(violation["report"]["last_good_tick"], 0);
    let violations = violation["report"]["violations"].as_array().unwrap();
    assert!(
        violations.iter().any(|v| v["rule_id"] == "hp_must_be_zero"),
        "expected hp_must_be_zero violation in {violation}"
    );

    let filtered = ok(
        &mut mgr,
        &caps,
        "verify.bisect",
        json!({
            "world_id": bad_world,
            "start_tick": 0,
            "end_tick": 3,
            "rule_id": "no_such_rule"
        }),
    );
    assert_eq!(filtered["report"]["kind"], "Clean");
}

#[test]
fn verify_branch_compare_counterfactual_and_session_fork_modes() {
    let mut mgr = SessionManager::new();
    let caps = CapabilitySet::all();

    let identical = ok(
        &mut mgr,
        &caps,
        "verify.branch_compare",
        json!({ "fork_tick": 0, "horizon_ticks": 10 }),
    );
    assert_eq!(identical["report"]["fork_tick"], 0);
    assert_eq!(identical["report"]["end_tick"], 10);
    assert_eq!(identical["report"]["ticks_compared"], 10);
    assert_eq!(identical["report"]["diverged"], false);
    assert!(identical["report"]["first_divergence_tick"].is_null());
    assert_eq!(
        identical["report"]["baseline_final_hash"],
        identical["report"]["branch_final_hash"]
    );

    let diverged = ok(
        &mut mgr,
        &caps,
        "verify.branch_compare",
        json!({
            "fork_tick": 0,
            "horizon_ticks": 10,
            "baseline_inputs": [player_cell()],
            "branch_inputs": []
        }),
    );
    assert_eq!(diverged["report"]["diverged"], true);
    assert_eq!(diverged["report"]["first_divergence_tick"], 1);
    assert_ne!(
        diverged["report"]["baseline_final_hash"],
        diverged["report"]["branch_final_hash"]
    );

    let (world_id, _) = load_embedded(&mut mgr, &caps);
    ok(
        &mut mgr,
        &caps,
        "world.step",
        json!({
            "world_id": world_id,
            "ticks": 10,
            "inputs": [player_cell()]
        }),
    );
    let session_report = ok(
        &mut mgr,
        &caps,
        "verify.branch_compare",
        json!({
            "world_id": world_id,
            "fork_tick": 5,
            "horizon_ticks": 4,
            "baseline_inputs": [player_cell()],
            "branch_inputs": []
        }),
    );
    assert_eq!(session_report["report"]["fork_tick"], 5);
    assert_eq!(session_report["report"]["end_tick"], 9);
    assert_eq!(session_report["report"]["ticks_compared"], 4);
    assert_eq!(session_report["report"]["diverged"], true);
    assert_eq!(session_report["report"]["first_divergence_tick"], 6);

    let too_far = call(
        &mut mgr,
        &caps,
        "verify.branch_compare",
        json!({ "world_id": world_id, "fork_tick": 99, "horizon_ticks": 2 }),
    )
    .unwrap_err();
    assert_eq!(too_far.code, ErrorCode::ErrInvalidParams);
}

#[test]
fn scene_patch_dry_run_apply_reparent_and_rollback() {
    let mut mgr = SessionManager::new();
    let caps = CapabilitySet::all();
    let (world_id, loaded) = load_embedded(&mut mgr, &caps);
    let hash_before = loaded["hash"].as_str().unwrap().to_string();
    let entity_count_before = loaded["entity_count"].as_u64().unwrap();

    let player_query = ok(
        &mut mgr,
        &caps,
        "entity.query",
        json!({ "world_id": world_id, "tags": ["player"] }),
    );
    let player_id = player_query["page"]["items"][0]["entity_id"].clone();

    // 1. Dry-run spawn + modifications returns a diff preview and rolls back.
    let dry = ok(
        &mut mgr,
        &caps,
        "scene.patch",
        json!({
            "world_id": world_id,
            "dry_run": true,
            "ops": [
                {
                    "op": "spawn_prefab",
                    "prefab": "slime_basic",
                    "position": [64.0, 32.0],
                    "rotation": 0.25,
                    "components": { "combat.health": { "hp_bp": 2500 } }
                },
                {
                    "op": "patch_component",
                    "entity": player_id,
                    "component": "combat.health",
                    "patch": { "hp_bp": 5000 }
                },
                {
                    "op": "set_transform",
                    "entity": player_id,
                    "x": 100.0
                }
            ]
        }),
    );
    assert_eq!(dry["applied"], false);
    assert_eq!(dry["dry_run"], true);
    assert_eq!(dry["rolled_back"], true);
    assert_eq!(dry["operations_applied"], 3);
    assert_eq!(dry["spawned_entities"].as_array().unwrap().len(), 1);
    assert_eq!(dry["diff"]["spawned"].as_array().unwrap().len(), 1);
    assert_eq!(dry["diff"]["modified"].as_array().unwrap().len(), 2);
    assert_eq!(
        dry["diff"]["entity_count_after"].as_u64().unwrap(),
        entity_count_before + 1
    );
    assert_ne!(dry["diff"]["hash_after"], dry["diff"]["hash_before"]);
    assert_eq!(dry["hash_before"], hash_before);
    assert_eq!(dry["hash_after"], hash_before);
    assert_eq!(dry["preflight"]["checked"], true);
    assert_eq!(dry["preflight"]["passed"], true);
    assert!(dry["preflight"]["rules_checked"].as_u64().unwrap() > 0);

    let status_after_dry = ok(
        &mut mgr,
        &caps,
        "world.status",
        json!({ "world_id": world_id }),
    );
    assert_eq!(status_after_dry["hash"], hash_before);
    assert_eq!(
        status_after_dry["entity_count"].as_u64().unwrap(),
        entity_count_before
    );

    // 2. Real prefab spawn applies and exposes prefab + merged override components.
    let spawn = ok(
        &mut mgr,
        &caps,
        "scene.patch",
        json!({
            "world_id": world_id,
            "ops": [{
                "op": "spawn_prefab",
                "prefab": "slime_basic",
                "position": [64.0, 32.0],
                "rotation": 0.25,
                "components": { "combat.health": { "hp_bp": 2500 } }
            }]
        }),
    );
    assert_eq!(spawn["applied"], true);
    assert_eq!(spawn["rolled_back"], false);
    assert_eq!(spawn["spawned_entities"].as_array().unwrap().len(), 1);
    assert_ne!(spawn["hash_after"], spawn["hash_before"]);
    let slime_id = spawn["spawned_entities"][0].clone();

    let inspected = ok(
        &mut mgr,
        &caps,
        "entity.inspect",
        json!({ "world_id": world_id, "entity_id": slime_id }),
    );
    assert_eq!(inspected["prefab"], "slime_basic");
    assert_eq!(inspected["components"]["combat.health"]["hp_bp"], 2500);
    assert_eq!(inspected["components"]["combat.health"]["max_hp_bp"], 3000);
    assert_eq!(inspected["components"]["core.transform2d"]["x"], 64.0);
    assert_eq!(inspected["components"]["core.transform2d"]["y"], 32.0);
    assert_eq!(inspected["components"]["core.transform2d"]["rot"], 0.25);
    assert!(inspected["components"]["core.collider2d"].is_object());

    let spawn2 = ok(
        &mut mgr,
        &caps,
        "scene.patch",
        json!({
            "world_id": world_id,
            "ops": [{ "op": "spawn_prefab", "prefab": "crate_wood" }]
        }),
    );
    let crate_id = spawn2["spawned_entities"][0].clone();

    // 3. Reparent attaches, rejects cycles, and detaches.
    let reparent = ok(
        &mut mgr,
        &caps,
        "scene.patch",
        json!({
            "world_id": world_id,
            "ops": [{ "op": "reparent", "entity": crate_id, "parent": slime_id }]
        }),
    );
    assert_eq!(reparent["applied"], true);
    assert_eq!(reparent["reparented"][0]["entity"], crate_id);
    assert_eq!(reparent["reparented"][0]["new_parent"], slime_id);
    assert!(reparent["reparented"][0]["previous_parent"].is_null());

    let cycle = call(
        &mut mgr,
        &caps,
        "scene.patch",
        json!({
            "world_id": world_id,
            "ops": [{ "op": "reparent", "entity": slime_id, "parent": crate_id }]
        }),
    )
    .unwrap_err();
    assert_eq!(cycle.code, ErrorCode::ErrInvalidParams);

    let detach = ok(
        &mut mgr,
        &caps,
        "scene.patch",
        json!({
            "world_id": world_id,
            "ops": [{ "op": "reparent", "entity": crate_id, "parent": null }]
        }),
    );
    assert_eq!(detach["reparented"][0]["previous_parent"], slime_id);
    assert!(detach["reparented"][0]["new_parent"].is_null());

    // 4. Patch existing player transform + health.
    let patched = ok(
        &mut mgr,
        &caps,
        "scene.patch",
        json!({
            "world_id": world_id,
            "ops": [
                {
                    "op": "set_transform",
                    "entity": player_id,
                    "x": 100.0,
                    "y": 50.0,
                    "rot": 0.5
                },
                {
                    "op": "patch_component",
                    "entity": player_id,
                    "component": "combat.health",
                    "patch": { "hp_bp": 5000 }
                }
            ]
        }),
    );
    assert_eq!(patched["applied"], true);
    assert_eq!(patched["touched_entities"], json!([player_id]));
    assert_eq!(patched["diff"]["modified"].as_array().unwrap().len(), 2);
    let player = ok(
        &mut mgr,
        &caps,
        "entity.inspect",
        json!({ "world_id": world_id, "entity_id": player_id }),
    );
    assert_eq!(player["components"]["combat.health"]["hp_bp"], 5000);
    assert_eq!(player["components"]["core.transform2d"]["x"], 100.0);
    assert_eq!(player["components"]["core.transform2d"]["y"], 50.0);
    assert_eq!(player["components"]["core.transform2d"]["rot"], 0.5);

    // 5. Unknown component errors and rolls back earlier ops in the same patch.
    let before_fail = ok(
        &mut mgr,
        &caps,
        "world.status",
        json!({ "world_id": world_id }),
    );
    let bad_component = call(
        &mut mgr,
        &caps,
        "scene.patch",
        json!({
            "world_id": world_id,
            "ops": [
                { "op": "set_transform", "entity": player_id, "x": 999.0 },
                {
                    "op": "patch_component",
                    "entity": player_id,
                    "component": "no.such.component",
                    "patch": {}
                }
            ]
        }),
    )
    .unwrap_err();
    assert_eq!(bad_component.code, ErrorCode::ErrInvalidPatch);
    let after_fail = ok(
        &mut mgr,
        &caps,
        "world.status",
        json!({ "world_id": world_id }),
    );
    assert_eq!(after_fail["hash"], before_fail["hash"]);
    let player_after_fail = ok(
        &mut mgr,
        &caps,
        "entity.inspect",
        json!({ "world_id": world_id, "entity_id": player_id }),
    );
    assert_eq!(
        player_after_fail["components"]["core.transform2d"]["x"],
        100.0
    );

    let unknown_prefab = call(
        &mut mgr,
        &caps,
        "scene.patch",
        json!({
            "world_id": world_id,
            "ops": [{ "op": "spawn_prefab", "prefab": "does_not_exist" }]
        }),
    )
    .unwrap_err();
    assert_eq!(unknown_prefab.code, ErrorCode::ErrInvalidParams);
}

#[test]
fn scene_patch_invariant_preflight_blocks_commits_and_rolls_back() {
    let mut mgr = SessionManager::new();
    let caps = CapabilitySet::all();
    let (world_id, loaded) = load_embedded(&mut mgr, &caps);
    let hash_before = loaded["hash"].as_str().unwrap().to_string();
    let player_query = ok(
        &mut mgr,
        &caps,
        "entity.query",
        json!({ "world_id": world_id, "tags": ["player"] }),
    );
    let player_id = player_query["page"]["items"][0]["entity_id"].clone();

    let blocked = ok(
        &mut mgr,
        &caps,
        "scene.patch",
        json!({
            "world_id": world_id,
            "ops": [{
                "op": "patch_component",
                "entity": player_id,
                "component": "combat.health",
                "patch": { "hp_bp": 99999 }
            }]
        }),
    );
    assert_eq!(blocked["applied"], false);
    assert_eq!(blocked["rolled_back"], true);
    assert_eq!(blocked["preflight"]["checked"], true);
    assert_eq!(blocked["preflight"]["passed"], false);
    assert!(
        blocked["preflight"]["violations"]
            .as_array()
            .unwrap()
            .iter()
            .any(|v| v["rule_id"] == "hp_within_bounds"),
        "expected hp_within_bounds violation in {blocked}"
    );
    assert_eq!(blocked["hash_after"], hash_before);
    let status = ok(
        &mut mgr,
        &caps,
        "world.status",
        json!({ "world_id": world_id }),
    );
    assert_eq!(status["hash"], hash_before);

    // Disabling preflight allows the same candidate to commit.
    let allowed = ok(
        &mut mgr,
        &caps,
        "scene.patch",
        json!({
            "world_id": world_id,
            "preflight_invariants": false,
            "ops": [{
                "op": "patch_component",
                "entity": player_id,
                "component": "combat.health",
                "patch": { "hp_bp": 99999 }
            }]
        }),
    );
    assert_eq!(allowed["applied"], true);
    assert_eq!(allowed["rolled_back"], false);
    assert_eq!(allowed["preflight"]["checked"], false);
    assert_eq!(allowed["preflight"]["passed"], true);
}
