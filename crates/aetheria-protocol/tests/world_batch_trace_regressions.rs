use aetheria_protocol::{CapabilitySet, ErrorCode, JsonRpcRequest, SessionManager};
use serde_json::{Value, json};

#[test]
fn regression_world_batch_atomic_and_dry_run_rollback_must_restore_checkpoints() {
    let mut mgr = SessionManager::new();
    let all_caps = CapabilitySet::all();

    let load = mgr.dispatch(
        &JsonRpcRequest::new(
            json!(1),
            "world.load",
            json!({
                "project_path": "embedded://blueprint",
                "level_id": "floor_01_hub",
                "seed": 77,
                "checkpoint_every": 2,
                "max_retained": 3
            }),
        ),
        &all_caps,
    );
    assert!(load.error.is_none(), "{:?}", load.error);
    let world_id = load.result.as_ref().unwrap()["world_id"]
        .as_str()
        .unwrap()
        .to_string();
    let hash_t0 = load.result.as_ref().unwrap()["hash"]
        .as_str()
        .unwrap()
        .to_string();

    let status_before = mgr
        .dispatch(
            &JsonRpcRequest::new(json!(2), "world.status", json!({ "world_id": world_id })),
            &all_caps,
        )
        .result
        .unwrap();
    assert_eq!(status_before["tick"], 0);
    assert_eq!(status_before["checkpoint_count"], 1);
    assert_eq!(status_before["oldest_checkpoint"], 0);

    // Find player entity so we can mutate it inside the batch.
    let q = mgr
        .dispatch(
            &JsonRpcRequest::new(
                json!(3),
                "entity.query",
                json!({ "world_id": world_id, "tags": ["player"] }),
            ),
            &all_caps,
        )
        .result
        .unwrap();
    let player_id = q["page"]["items"][0]["entity_id"].clone();

    // Atomic batch: step 6 ticks (pushing checkpoints 2, 4, 6 -> evicting 0 if not rolled back),
    // patch player health, then fail on invalid patch.
    let batch_resp = mgr.dispatch(
        &JsonRpcRequest::new(
            json!(4),
            "world.batch",
            json!({
                "world_id": world_id,
                "atomic": true,
                "commands": [
                    {
                        "method": "world.step",
                        "params": {
                            "ticks": 6,
                            "inputs": [{
                                "player_id": 0,
                                "move_x": 1,
                                "move_y": 0,
                                "aim_x": 32767,
                                "aim_y": 0,
                                "buttons": 1
                            }]
                        }
                    },
                    {
                        "method": "entity.patch_component",
                        "params": {
                            "entity_id": player_id,
                            "component": "combat.health",
                            "patch": { "hp_bp": 1234 }
                        }
                    },
                    {
                        "method": "entity.patch_component",
                        "params": {
                            "entity_id": player_id,
                            "component": "combat.health",
                            "patch": { "nonexistent_field": 1 }
                        }
                    }
                ]
            }),
        ),
        &all_caps,
    );
    assert!(batch_resp.error.is_none(), "{:?}", batch_resp.error);
    let b_res = batch_resp.result.unwrap();
    assert_eq!(b_res["ok"], false);
    assert_eq!(b_res["rolled_back"], true);

    let status_after = mgr
        .dispatch(
            &JsonRpcRequest::new(json!(5), "world.status", json!({ "world_id": world_id })),
            &all_caps,
        )
        .result
        .unwrap();
    assert_eq!(status_after["tick"], 0);
    assert_eq!(status_after["hash"], hash_t0);
    assert_eq!(
        status_after["checkpoint_count"], status_before["checkpoint_count"],
        "checkpoint_count must roll back identically (before={status_before}, after={status_after})"
    );
    assert_eq!(
        status_after["oldest_checkpoint"], status_before["oldest_checkpoint"],
        "oldest_checkpoint must not be evicted by rolled-back batch (after={status_after})"
    );

    // Tick 0 checkpoint must still be rewindable after atomic rollback.
    let rew = mgr.dispatch(
        &JsonRpcRequest::new(
            json!(6),
            "world.rewind",
            json!({ "world_id": world_id, "target_tick": 0 }),
        ),
        &all_caps,
    );
    assert!(
        rew.error.is_none(),
        "world.rewind to tick 0 failed after batch rollback: {:?}",
        rew.error
    );
}

#[test]
fn regression_world_batch_dry_run_rollback_must_restore_checkpoints_and_entity_state() {
    let mut mgr = SessionManager::new();
    let all_caps = CapabilitySet::all();

    let load = mgr.dispatch(
        &JsonRpcRequest::new(
            json!(1),
            "world.load",
            json!({
                "project_path": "embedded://blueprint",
                "level_id": "floor_01_hub",
                "seed": 77,
                "checkpoint_every": 2,
                "max_retained": 3
            }),
        ),
        &all_caps,
    );
    let world_id = load.result.as_ref().unwrap()["world_id"]
        .as_str()
        .unwrap()
        .to_string();
    let hash_t0 = load.result.as_ref().unwrap()["hash"]
        .as_str()
        .unwrap()
        .to_string();

    let q = mgr
        .dispatch(
            &JsonRpcRequest::new(
                json!(2),
                "entity.query",
                json!({ "world_id": world_id, "tags": ["player"] }),
            ),
            &all_caps,
        )
        .result
        .unwrap();
    let player_id = q["page"]["items"][0]["entity_id"].clone();
    let hp_before = mgr
        .dispatch(
            &JsonRpcRequest::new(
                json!(3),
                "entity.inspect",
                json!({ "world_id": world_id, "entity_id": player_id }),
            ),
            &all_caps,
        )
        .result
        .unwrap()["components"]["combat.health"]["hp_bp"]
        .clone();

    let dry_resp = mgr.dispatch(
        &JsonRpcRequest::new(
            json!(4),
            "world.batch",
            json!({
                "world_id": world_id,
                "dry_run": true,
                "commands": [
                    { "method": "world.step", "params": { "ticks": 6 } },
                    {
                        "method": "entity.patch_component",
                        "params": {
                            "entity_id": player_id,
                            "component": "combat.health",
                            "patch": { "hp_bp": 1111 }
                        }
                    }
                ]
            }),
        ),
        &all_caps,
    );
    assert!(dry_resp.error.is_none(), "{:?}", dry_resp.error);
    let d_res = dry_resp.result.unwrap();
    assert_eq!(d_res["ok"], true);
    assert_eq!(d_res["dry_run"], true);
    assert_eq!(d_res["rolled_back"], true);

    let status_after = mgr
        .dispatch(
            &JsonRpcRequest::new(json!(5), "world.status", json!({ "world_id": world_id })),
            &all_caps,
        )
        .result
        .unwrap();
    assert_eq!(status_after["tick"], 0);
    assert_eq!(status_after["hash"], hash_t0);
    assert_eq!(status_after["checkpoint_count"], 1);
    assert_eq!(status_after["oldest_checkpoint"], 0);

    let hp_after = mgr
        .dispatch(
            &JsonRpcRequest::new(
                json!(6),
                "entity.inspect",
                json!({ "world_id": world_id, "entity_id": player_id }),
            ),
            &all_caps,
        )
        .result
        .unwrap()["components"]["combat.health"]["hp_bp"]
        .clone();
    assert_eq!(hp_after, hp_before);
}

#[test]
fn regression_world_trace_after_rewind_handles_non_checkpoint_tick() {
    let mut mgr = SessionManager::new();
    let all_caps = CapabilitySet::all();

    let load = mgr.dispatch(
        &JsonRpcRequest::new(
            json!(1),
            "world.load",
            json!({
                "project_path": "embedded://blueprint",
                "level_id": "floor_01_hub",
                "seed": 42,
                "checkpoint_every": 10,
                "max_retained": 64
            }),
        ),
        &all_caps,
    );
    let world_id = load.result.unwrap()["world_id"]
        .as_str()
        .unwrap()
        .to_string();

    let step = mgr.dispatch(
        &JsonRpcRequest::new(
            json!(2),
            "world.step",
            json!({
                "world_id": world_id,
                "ticks": 10,
                "inputs": [{
                    "player_id": 0,
                    "move_x": 1,
                    "move_y": 0,
                    "aim_x": 32767,
                    "aim_y": 0,
                    "buttons": 1
                }]
            }),
        ),
        &all_caps,
    );
    assert!(step.error.is_none());

    // Rewind to non-checkpoint tick 3.
    let rew_mid = mgr.dispatch(
        &JsonRpcRequest::new(
            json!(3),
            "world.rewind",
            json!({ "world_id": world_id, "target_tick": 3 }),
        ),
        &all_caps,
    );
    assert!(rew_mid.error.is_none(), "{:?}", rew_mid.error);

    let trace_mid = mgr.dispatch(
        &JsonRpcRequest::new(json!(4), "world.trace", json!({ "world_id": world_id })),
        &all_caps,
    );
    assert!(
        trace_mid.error.is_none(),
        "world.trace after rewind to non-checkpoint tick 3 must not fail: {:?}",
        trace_mid.error
    );
}

#[test]
fn regression_world_trace_after_rewind_to_zero_clears_future_events() {
    let mut mgr = SessionManager::new();
    let all_caps = CapabilitySet::all();

    let load = mgr.dispatch(
        &JsonRpcRequest::new(
            json!(1),
            "world.load",
            json!({
                "project_path": "embedded://blueprint",
                "level_id": "floor_01_hub",
                "seed": 42,
                "checkpoint_every": 10,
                "max_retained": 64
            }),
        ),
        &all_caps,
    );
    let world_id = load.result.unwrap()["world_id"]
        .as_str()
        .unwrap()
        .to_string();

    // Step 10 ticks firing primary weapon so events are emitted.
    let step = mgr.dispatch(
        &JsonRpcRequest::new(
            json!(2),
            "world.step",
            json!({
                "world_id": world_id,
                "ticks": 10,
                "inputs": [{
                    "player_id": 0,
                    "move_x": 1,
                    "move_y": 0,
                    "aim_x": 32767,
                    "aim_y": 0,
                    "buttons": 1
                }]
            }),
        ),
        &all_caps,
    );
    assert!(step.error.is_none());
    let emitted = step.result.unwrap()["events"].as_array().unwrap().len();
    assert!(emitted > 0, "expected step to emit events");

    // Rewind back to tick 0: world.trace must not attribute future ticks' events to tick 0.
    let rew_zero = mgr.dispatch(
        &JsonRpcRequest::new(
            json!(3),
            "world.rewind",
            json!({ "world_id": world_id, "target_tick": 0 }),
        ),
        &all_caps,
    );
    assert!(rew_zero.error.is_none());

    let trace_zero = mgr.dispatch(
        &JsonRpcRequest::new(json!(4), "world.trace", json!({ "world_id": world_id })),
        &all_caps,
    );
    assert!(trace_zero.error.is_none(), "{:?}", trace_zero.error);
    let rep = &trace_zero.result.unwrap()["report"];
    assert_eq!(rep["to_tick"], 0);
    assert_eq!(
        rep["events"].as_array().unwrap().len(),
        0,
        "world.trace at tick 0 after rewind must not leak stale events from future ticks: {rep}"
    );
}

#[test]
fn world_batch_capability_escalation_mutate_caller_cannot_run_script_reload() {
    let mut mgr = SessionManager::new();
    let all_caps = CapabilitySet::all();
    let mutate_only = CapabilitySet::parse_csv("read,mutate").unwrap();

    let load = mgr.dispatch(
        &JsonRpcRequest::new(
            json!(1),
            "world.load",
            json!({ "project_path": "embedded://blueprint", "level_id": "floor_01_hub", "seed": 11 }),
        ),
        &all_caps,
    );
    let world_id = load.result.as_ref().unwrap()["world_id"]
        .as_str()
        .unwrap()
        .to_string();
    let hash_t0 = load.result.as_ref().unwrap()["hash"]
        .as_str()
        .unwrap()
        .to_string();

    let esc = mgr.dispatch(
        &JsonRpcRequest::new(
            json!(2),
            "world.batch",
            json!({
                "world_id": world_id,
                "atomic": true,
                "commands": [
                    { "method": "world.step", "params": { "ticks": 3 } },
                    { "method": "script.reload", "params": { "module_id": "enemy_ai" } }
                ]
            }),
        ),
        &mutate_only,
    );
    assert!(esc.error.is_none(), "{:?}", esc.error);
    let res = esc.result.unwrap();
    assert_eq!(res["ok"], false);
    assert_eq!(res["rolled_back"], true);
    assert_eq!(res["committed"], false);
    assert_eq!(res["outcomes"][1]["ok"], false);
    assert_eq!(
        res["outcomes"][1]["error"]["code"],
        Value::String(ErrorCode::ErrCapabilityDenied.as_str().to_string())
    );

    let status = mgr
        .dispatch(
            &JsonRpcRequest::new(json!(3), "world.status", json!({ "world_id": world_id })),
            &all_caps,
        )
        .result
        .unwrap();
    assert_eq!(status["tick"], 0);
    assert_eq!(status["hash"], hash_t0);
}
