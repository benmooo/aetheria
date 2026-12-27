//! Integration tests for `aetheria-protocol` (`AKA-190`).

use std::collections::BTreeSet;

use aetheria_protocol::{
    CapabilitySet, ErrorCode, JsonRpcRequest, PageParams, SessionManager, command_catalog,
    command_schemas, paginate, validate_scoped_path,
};
use serde_json::{Value, json};

#[test]
fn command_catalog_and_json_schema_2020_12_are_complete() {
    let catalog = command_catalog();
    assert_eq!(
        catalog.len(),
        57,
        "all 19 namespace tables must be registered"
    );

    let namespaces: BTreeSet<&str> = catalog.iter().map(|c| c.namespace).collect();
    assert_eq!(
        namespaces,
        BTreeSet::from([
            "world", "entity", "spec", "script", "replay", "verify", "perceive", "slice", "studio",
            "audio", "ui", "pcg", "scene", "asset", "bench", "net", "build", "profile", "qa"
        ])
    );

    let schemas = command_schemas();
    assert_eq!(schemas.len(), catalog.len());
    for meta in catalog {
        let schema = schemas
            .get(meta.name)
            .unwrap_or_else(|| panic!("missing schema for {}", meta.name));
        let dollar_schema = schema.get("$schema").and_then(Value::as_str).unwrap_or("");
        assert!(
            dollar_schema.contains("2020-12"),
            "schema for {} must target JSON Schema 2020-12, got `{dollar_schema}`",
            meta.name
        );
        assert!(meta.mcp_tool_name.starts_with("aetheria_"));
    }
}

#[test]
fn error_code_taxonomy_matches_spec_table() {
    assert_eq!(ErrorCode::ALL.len(), 18);
    let expected = [
        (ErrorCode::ErrInternal, "ERR_INTERNAL", -32603, 1, false),
        (
            ErrorCode::ErrInvalidParams,
            "ERR_INVALID_PARAMS",
            -32602,
            1,
            false,
        ),
        (
            ErrorCode::ErrUnknownWorld,
            "ERR_UNKNOWN_WORLD",
            -32001,
            1,
            false,
        ),
        (ErrorCode::ErrWorldBusy, "ERR_WORLD_BUSY", -32002, 1, true),
        (
            ErrorCode::ErrCheckpointEvicted,
            "ERR_CHECKPOINT_EVICTED",
            -32003,
            1,
            false,
        ),
        (
            ErrorCode::ErrSpecValidation,
            "ERR_SPEC_VALIDATION",
            -32010,
            2,
            false,
        ),
        (
            ErrorCode::ErrPrefabCycle,
            "ERR_PREFAB_CYCLE",
            -32011,
            2,
            false,
        ),
        (
            ErrorCode::ErrSchemaMismatch,
            "ERR_SCHEMA_MISMATCH",
            -32012,
            2,
            false,
        ),
        (
            ErrorCode::ErrInvalidPatch,
            "ERR_INVALID_PATCH",
            -32013,
            2,
            false,
        ),
        (
            ErrorCode::ErrSnapshotCorrupt,
            "ERR_SNAPSHOT_CORRUPT",
            -32014,
            2,
            false,
        ),
        (
            ErrorCode::ErrInvariantFailed,
            "ERR_INVARIANT_FAILED",
            -32020,
            3,
            false,
        ),
        (
            ErrorCode::ErrUnreachableLevel,
            "ERR_UNREACHABLE_LEVEL",
            -32021,
            3,
            false,
        ),
        (
            ErrorCode::ErrSolverLimit,
            "ERR_SOLVER_LIMIT",
            -32022,
            3,
            false,
        ),
        (
            ErrorCode::ErrScriptTrap,
            "ERR_SCRIPT_TRAP",
            -32023,
            3,
            false,
        ),
        (
            ErrorCode::ErrGoldenDiff,
            "ERR_GOLDEN_DIFF",
            -32024,
            3,
            false,
        ),
        (
            ErrorCode::ErrHashMismatch,
            "ERR_HASH_MISMATCH",
            -32030,
            4,
            false,
        ),
        (
            ErrorCode::ErrPathEscape,
            "ERR_PATH_ESCAPE",
            -32040,
            5,
            false,
        ),
        (
            ErrorCode::ErrCapabilityDenied,
            "ERR_CAPABILITY_DENIED",
            -32041,
            5,
            false,
        ),
    ];
    for (code, name, rpc, exit, retry) in expected {
        assert_eq!(code.as_str(), name);
        assert_eq!(code.jsonrpc_code(), rpc);
        assert_eq!(code.cli_exit_code(), exit);
        assert_eq!(code.retryable(), retry);
        assert_eq!(ErrorCode::parse_str(name), Some(code));
    }
}

#[test]
fn capability_enforcement_denies_unauthorized_mutations() {
    let mut mgr = SessionManager::new();
    let read_only = CapabilitySet::read_only();

    let resp = mgr.dispatch(
        &JsonRpcRequest::new(json!(1), "world.load", json!({})),
        &read_only,
    );
    let err = resp.error.expect("read_only must not invoke world.load");
    assert_eq!(err.code, -32041);
    assert_eq!(err.data.code, ErrorCode::ErrCapabilityDenied);
    assert_eq!(err.data.cli_exit_code, 5);

    let admin_resp = mgr.dispatch(
        &JsonRpcRequest::new(
            json!(2),
            "script.reload",
            json!({"world_id": "w_0001", "module_id": "m"}),
        ),
        &read_only,
    );
    assert_eq!(
        admin_resp.error.unwrap().data.code,
        ErrorCode::ErrCapabilityDenied
    );
}

#[test]
fn path_sandbox_rejects_traversal_and_escaping_symlink() {
    let base = std::env::temp_dir().join(format!("aetheria_proto_sandbox_{}", std::process::id()));
    let root = base.join("project");
    let outside = base.join("outside.txt");
    let _ = std::fs::remove_dir_all(&base);
    std::fs::create_dir_all(&root).unwrap();
    use std::io::Write;
    let mut f = std::fs::File::create(&outside).unwrap();
    f.write_all(b"secret").unwrap();

    // Traversal `..` rejected immediately.
    let err = validate_scoped_path(&root, std::path::Path::new("../outside.txt"))
        .expect_err("traversal must fail");
    assert_eq!(err.code, ErrorCode::ErrPathEscape);
    assert_eq!(err.cli_exit_code, 5);

    // Valid nested non-existent output path resolves safely inside root.
    let ok = validate_scoped_path(&root, std::path::Path::new("replays/out.replay.json"))
        .expect("inside root must succeed");
    assert!(ok.starts_with(std::fs::canonicalize(&root).unwrap()));

    #[cfg(unix)]
    {
        let link = root.join("escape_link");
        std::os::unix::fs::symlink(&outside, &link).unwrap();
        let sym_err = validate_scoped_path(&root, std::path::Path::new("escape_link"))
            .expect_err("escaping symlink must fail");
        assert_eq!(sym_err.code, ErrorCode::ErrPathEscape);
    }

    let _ = std::fs::remove_dir_all(&base);
}

#[test]
fn pagination_is_stable_across_pages() {
    let items: Vec<u32> = (0..12).collect();
    let p1 = paginate(
        items.clone(),
        &PageParams {
            limit: 5,
            cursor: None,
            max_tokens: None,
        },
    )
    .unwrap();
    assert_eq!(p1.items, vec![0, 1, 2, 3, 4]);
    assert_eq!(p1.total_count, 12);
    assert!(p1.truncated);
    assert_eq!(p1.next_cursor.as_deref(), Some("5"));

    let p2 = paginate(
        items.clone(),
        &PageParams {
            limit: 5,
            cursor: p1.next_cursor,
            max_tokens: None,
        },
    )
    .unwrap();
    assert_eq!(p2.items, vec![5, 6, 7, 8, 9]);
    assert!(p2.truncated);

    let p3 = paginate(
        items,
        &PageParams {
            limit: 5,
            cursor: p2.next_cursor,
            max_tokens: None,
        },
    )
    .unwrap();
    assert_eq!(p3.items, vec![10, 11]);
    assert!(!p3.truncated);
    assert!(p3.next_cursor.is_none());
}

#[test]
fn end_to_end_jsonrpc_session_workflow() {
    let mut mgr = SessionManager::new();
    let caps = CapabilitySet::all();

    let call = |mgr: &mut SessionManager, id: u64, method: &str, params: Value| -> Value {
        let resp = mgr.dispatch(&JsonRpcRequest::new(json!(id), method, params), &caps);
        assert!(
            resp.error.is_none(),
            "{method} failed unexpectedly: {:?}",
            resp.error
        );
        resp.result.expect("result present")
    };

    // 1. world.load (embedded blueprint, checkpoint_every = 10)
    let loaded = call(
        &mut mgr,
        1,
        "world.load",
        json!({
            "project_path": "embedded://blueprint",
            "level_id": "floor_01_hub",
            "seed": 42,
            "checkpoint_every": 10,
            "max_retained": 64
        }),
    );
    let world_id = loaded["world_id"].as_str().unwrap().to_string();
    let hash_t0 = loaded["hash"].as_str().unwrap().to_string();

    // 2. world.step (30 ticks moving East + firing primary)
    let stepped = call(
        &mut mgr,
        2,
        "world.step",
        json!({
            "world_id": world_id,
            "ticks": 30,
            "inputs": [{
                "player_id": 0,
                "move_x": 1,
                "move_y": 0,
                "aim_x": 32767,
                "aim_y": 0,
                "buttons": 1
            }]
        }),
    );
    assert_eq!(stepped["tick"], 30);
    let hash_t30 = stepped["hash"].as_str().unwrap().to_string();
    assert_ne!(hash_t0, hash_t30);

    // 3. entity.query (paginated, player tag filter)
    let queried = call(
        &mut mgr,
        3,
        "entity.query",
        json!({
            "world_id": world_id,
            "tags": ["player"],
            "page": { "limit": 10 }
        }),
    );
    let player_entry = &queried["page"]["items"][0];
    let player_id = player_entry["entity_id"].clone();

    // 4. entity.inspect
    let inspected = call(
        &mut mgr,
        4,
        "entity.inspect",
        json!({ "world_id": world_id, "entity_id": player_id }),
    );
    assert!(inspected["components"].get("combat.health").is_some());

    // 5. perceive.digest + perceive.frame
    let digest = call(
        &mut mgr,
        5,
        "perceive.digest",
        json!({ "world_id": world_id, "max_tokens": 600 }),
    );
    assert!(digest["digest"]["player"].is_object());
    assert!(digest["digest"]["nearby_entities"].as_array().is_some());

    let frame = call(
        &mut mgr,
        6,
        "perceive.frame",
        json!({ "world_id": world_id, "width": 160, "height": 120 }),
    );
    assert!(frame["png_bytes"].as_u64().unwrap() > 100);
    assert_eq!(frame["png_blake3"].as_str().unwrap().len(), 64);

    // 6. verify.invariants + verify.reachability
    let inv = call(
        &mut mgr,
        7,
        "verify.invariants",
        json!({ "world_id": world_id, "fail_fast": false }),
    );
    assert_eq!(inv["passed"], true);

    let reach = call(
        &mut mgr,
        8,
        "verify.reachability",
        json!({ "world_id": world_id, "level_id": "floor_01_hub" }),
    );
    assert_eq!(reach["report"]["reachable"], true);

    // 7. world.diff (tick 0 vs tick 30)
    let diff = call(
        &mut mgr,
        9,
        "world.diff",
        json!({ "world_id": world_id, "tick_a": 0, "tick_b": 30 }),
    );
    assert!(diff["diff"]["modified"].as_array().is_some());

    // 8. replay.record -> replay.inspect -> replay.verify
    let rec = call(
        &mut mgr,
        10,
        "replay.record",
        json!({ "world_id": world_id, "checkpoint_every": 10 }),
    );
    let replay_json = rec["replay_json"].as_str().unwrap().to_string();
    let r_insp = call(
        &mut mgr,
        11,
        "replay.inspect",
        json!({ "replay_json": replay_json }),
    );
    assert_eq!(r_insp["total_ticks"], 30);

    let r_ver = call(
        &mut mgr,
        12,
        "replay.verify",
        json!({ "replay_json": replay_json, "strict": true }),
    );
    assert_eq!(r_ver["passed"], true, "replay.verify failed: {r_ver:?}");

    // 9. world.rewind back to tick 0 restores exact initial hash
    let rew = call(
        &mut mgr,
        13,
        "world.rewind",
        json!({ "world_id": world_id, "target_tick": 0 }),
    );
    assert_eq!(rew["hash"], hash_t0);

    // 10. entity.patch_component validates bad patch and applies valid patch
    let bad_patch = mgr.dispatch(
        &JsonRpcRequest::new(
            json!(14),
            "entity.patch_component",
            json!({
                "world_id": world_id,
                "entity_id": player_id,
                "component": "combat.health",
                "patch": { "nonexistent_field": 123 }
            }),
        ),
        &caps,
    );
    assert_eq!(
        bad_patch.error.unwrap().data.code,
        ErrorCode::ErrInvalidPatch
    );

    let ok_patch = call(
        &mut mgr,
        15,
        "entity.patch_component",
        json!({
            "world_id": world_id,
            "entity_id": player_id,
            "component": "combat.health",
            "patch": { "hp_bp": 5000 }
        }),
    );
    assert_eq!(ok_patch["current"]["hp_bp"], 5000);

    // 11. spec.schema + world.unload
    let schemas = call(&mut mgr, 16, "spec.schema", json!({ "kind": "all" }));
    assert_eq!(schemas["component_schemas"].as_object().unwrap().len(), 16);
    assert_eq!(schemas["command_schemas"].as_object().unwrap().len(), 57);

    let unloaded = call(
        &mut mgr,
        17,
        "world.unload",
        json!({ "world_id": world_id }),
    );
    assert_eq!(unloaded["unloaded"], true);
    assert_eq!(mgr.session_count(), 0);
}

#[test]
fn horizon2_commands_round_trip() {
    let mut sessions = SessionManager::new();
    let caps = CapabilitySet::all();

    // 1. spec.guardrails (embedded project, clean empty asset map)
    let gr = sessions.dispatch(
        &JsonRpcRequest::new(json!(1), "spec.guardrails", json!({})),
        &caps,
    );
    assert!(gr.error.is_none(), "spec.guardrails failed: {:?}", gr.error);
    assert_eq!(gr.result.as_ref().unwrap()["passed"], true);
    assert_eq!(gr.result.as_ref().unwrap()["total_asset_bytes"], 0);

    // Bad base64 rejected with ERR_INVALID_PARAMS.
    let bad_gr = sessions.dispatch(
        &JsonRpcRequest::new(
            json!(2),
            "spec.guardrails",
            json!({ "asset_bytes_b64": { "assets/bad.png": "!!!not-base64!!!" } }),
        ),
        &caps,
    );
    assert!(bad_gr.error.is_some());

    // 2. verify.sweep (small 2-variant grid, fast runtime)
    let sweep = sessions.dispatch(
        &JsonRpcRequest::new(
            json!(3),
            "verify.sweep",
            json!({
                "level_id": "floor_01_hub",
                "base_seed": 42,
                "seeds_per_variant": 1,
                "max_ticks": 10,
                "bot_class": "Search",
                "axes": [
                    { "target": "weapon.pulse_carbine", "field": "damage_bp", "values": [1000, 1500] }
                ]
            }),
        ),
        &caps,
    );
    assert!(
        sweep.error.is_none(),
        "verify.sweep failed: {:?}",
        sweep.error
    );
    assert_eq!(
        sweep.result.as_ref().unwrap()["report"]["total_variants"],
        2
    );
    assert_eq!(
        sweep.result.as_ref().unwrap()["report"]["total_sessions"],
        2
    );

    // 3. verify.farm_shard -> verify.farm_merge round-trip
    let s0 = sessions.dispatch(
        &JsonRpcRequest::new(
            json!(4),
            "verify.farm_shard",
            json!({
                "job_id": "job_1",
                "shard_id": 0,
                "total_shards": 2,
                "level_id": "floor_01_hub",
                "base_seed": 99,
                "total_sessions": 4,
                "max_ticks": 10,
                "bot_class": "Fuzz"
            }),
        ),
        &caps,
    );
    let s1 = sessions.dispatch(
        &JsonRpcRequest::new(
            json!(5),
            "verify.farm_shard",
            json!({
                "job_id": "job_1",
                "shard_id": 1,
                "total_shards": 2,
                "level_id": "floor_01_hub",
                "base_seed": 99,
                "total_sessions": 4,
                "max_ticks": 10,
                "bot_class": "Fuzz"
            }),
        ),
        &caps,
    );
    assert!(s0.error.is_none() && s1.error.is_none());
    let shard0 = s0.result.unwrap()["shard"].clone();
    let shard1 = s1.result.unwrap()["shard"].clone();

    let merged = sessions.dispatch(
        &JsonRpcRequest::new(
            json!(6),
            "verify.farm_merge",
            json!({ "shards": [shard1.clone(), shard0] }),
        ),
        &caps,
    );
    assert!(
        merged.error.is_none(),
        "farm_merge failed: {:?}",
        merged.error
    );
    assert_eq!(
        merged.result.as_ref().unwrap()["report"]["total_sessions"],
        4
    );

    // Missing shard rejected cleanly.
    let bad_merge = sessions.dispatch(
        &JsonRpcRequest::new(json!(7), "verify.farm_merge", json!({ "shards": [shard1] })),
        &caps,
    );
    assert!(bad_merge.error.is_some());

    // 4. studio.audit_worktree: pass, forbidden violation, and schema_hash escalation
    let ok_audit = sessions.dispatch(
        &JsonRpcRequest::new(
            json!(8),
            "studio.audit_worktree",
            json!({
                "role": "level_design",
                "changed_files": ["levels/floor_01_hub.toml"]
            }),
        ),
        &caps,
    );
    assert!(ok_audit.error.is_none());
    assert_eq!(ok_audit.result.as_ref().unwrap()["report"]["passed"], true);

    let bad_audit = sessions.dispatch(
        &JsonRpcRequest::new(
            json!(9),
            "studio.audit_worktree",
            json!({
                "role": "level_design",
                "changed_files": ["crates/aetheria-ecs/src/world.rs"]
            }),
        ),
        &caps,
    );
    assert_eq!(
        bad_audit.result.as_ref().unwrap()["report"]["passed"],
        false
    );

    let esc_audit = sessions.dispatch(
        &JsonRpcRequest::new(
            json!(10),
            "studio.audit_worktree",
            json!({
                "role": "systems",
                "changed_files": ["crates/aetheria-ecs/src/schema.rs"]
            }),
        ),
        &caps,
    );
    assert!(
        !esc_audit.result.as_ref().unwrap()["report"]["escalations"]
            .as_array()
            .unwrap()
            .is_empty()
    );
}

#[test]
fn perceive_frame_backend_selection_and_wgpu_feature() {
    let mut sessions = SessionManager::new();
    let caps = CapabilitySet::all();

    let load = sessions.dispatch(
        &JsonRpcRequest::new(
            json!(1),
            "world.load",
            json!({ "project_path": "embedded://blueprint", "level_id": "floor_01_hub" }),
        ),
        &caps,
    );
    let world_id = load.result.unwrap()["world_id"]
        .as_str()
        .unwrap()
        .to_string();

    // Default CPU backend.
    let cpu_frame = sessions.dispatch(
        &JsonRpcRequest::new(
            json!(2),
            "perceive.frame",
            json!({ "world_id": world_id, "width": 160, "height": 120 }),
        ),
        &caps,
    );
    assert!(cpu_frame.error.is_none());
    assert_eq!(cpu_frame.result.unwrap()["backend_used"], "cpu_tiny_skia");

    // Requested wgpu backend with optional base64 PNG output.
    let wgpu_frame = sessions.dispatch(
        &JsonRpcRequest::new(
            json!(3),
            "perceive.frame",
            json!({
                "world_id": world_id,
                "width": 160,
                "height": 120,
                "backend": "wgpu",
                "postfx_preset": "cinematic_dungeon",
                "include_png_base64": true
            }),
        ),
        &caps,
    );
    assert!(
        wgpu_frame.error.is_none(),
        "wgpu frame error: {:?}",
        wgpu_frame.error
    );
    let res = wgpu_frame.result.unwrap();
    let b64 = res["png_base64"].as_str().expect("png_base64 present");
    assert!(b64.starts_with("iVBORw0KGgo"), "expected PNG base64");
    let backend_used = res["backend_used"].as_str().expect("backend_used string");
    #[cfg(feature = "wgpu-backend")]
    assert!(
        backend_used.starts_with("wgpu:") || backend_used == "cpu_tiny_skia",
        "unexpected backend_used: {backend_used}"
    );
    #[cfg(not(feature = "wgpu-backend"))]
    assert_eq!(
        backend_used,
        "cpu_tiny_skia (wgpu-backend feature disabled)"
    );
}

#[test]
fn horizon4_audio_inspect_inline_manifest_dry_run_and_sandbox() {
    use aetheria_protocol::{Capability, lookup_command};

    let meta = lookup_command("audio.inspect").expect("audio.inspect registered");
    assert_eq!(meta.required_capability, Capability::Read);
    assert!(!meta.mutates_world);
    assert_eq!(meta.mcp_tool_name, "aetheria_audio_inspect");

    let mut sessions = SessionManager::new();
    let read_only = CapabilitySet::read_only();

    let table_toml = r#"
[buses]
master_gain = 1.0
bgm_gain = 0.7
sfx_gain = 0.9
ui_gain = 0.8

[cue.sfx_pulse_fire]
asset = "audio_pulse_fire"
bus = "sfx"
gain = 0.85
pitch_jitter = 0.05
min_interval_ms = 50
max_voices = 2
spatial_falloff_radius = 240.0

[bgm.crypt_theme]
asset = "audio_bgm_crypt"
bus = "bgm"
gain = 0.65
looping = true
crossfade_ms = 600
"#;

    let valid_manifest = r#"
[[asset]]
id = "audio_pulse_fire"
path = "assets/audio/pulse.wav"
kind = "audio"
blake3 = "0000000000000000000000000000000000000000000000000000000000000000"
width_px = 0
height_px = 0
bytes = 128

[[asset]]
id = "audio_bgm_crypt"
path = "assets/audio/crypt.wav"
kind = "audio"
blake3 = "0000000000000000000000000000000000000000000000000000000000000000"
width_px = 0
height_px = 0
bytes = 256
"#;

    // 1. Valid inline TOML + manifest + dry_run works under read_only capability.
    let resp = sessions.dispatch(
        &JsonRpcRequest::new(
            json!(1),
            "audio.inspect",
            json!({
                "table_toml": table_toml,
                "manifest_toml": valid_manifest,
                "dry_run": true
            }),
        ),
        &read_only,
    );
    assert!(resp.error.is_none(), "unexpected error: {:?}", resp.error);
    let res = resp.result.unwrap();
    assert_eq!(res["ok"], true);
    assert_eq!(res["cues"].as_array().unwrap().len(), 1);
    assert_eq!(res["bgm"].as_array().unwrap().len(), 1);
    let events = res["dry_run_events"].as_array().expect("dry_run_events");
    assert_eq!(events.len(), 2, "expected 1 SfxPlayed + 1 BgmChanged");
    assert!(events[0].get("SfxPlayed").is_some());
    assert!(events[1].get("BgmChanged").is_some());

    // 2. Retrigger within min_interval_ms emits drop warning diagnostic.
    let debounce = sessions.dispatch(
        &JsonRpcRequest::new(
            json!(2),
            "audio.inspect",
            json!({
                "table_toml": table_toml,
                "dry_run": true,
                "dry_run_cues": ["sfx_pulse_fire", "sfx_pulse_fire"]
            }),
        ),
        &read_only,
    );
    let db_res = debounce.result.unwrap();
    assert_eq!(db_res["ok"], true);
    assert!(
        db_res["diagnostics"]
            .as_array()
            .unwrap()
            .iter()
            .any(|d| d["rule_id"] == "audio_dry_run_dropped")
    );

    // 3. Missing manifest asset ref produces ok: false and unknown_audio_asset.
    let bad_ref = sessions.dispatch(
        &JsonRpcRequest::new(
            json!(3),
            "audio.inspect",
            json!({
                "table_toml": table_toml,
                "manifest_toml": ""
            }),
        ),
        &read_only,
    );
    let br_res = bad_ref.result.unwrap();
    assert_eq!(br_res["ok"], false);
    assert!(
        br_res["diagnostics"]
            .as_array()
            .unwrap()
            .iter()
            .any(|d| d["rule_id"] == "unknown_audio_asset")
    );

    // 4. Parse error returns ok: false with audio_toml_parse diagnostic.
    let bad_toml = sessions.dispatch(
        &JsonRpcRequest::new(
            json!(4),
            "audio.inspect",
            json!({ "table_toml": "[unknown_section]\nfoo = 1\n" }),
        ),
        &read_only,
    );
    let bt_res = bad_toml.result.unwrap();
    assert_eq!(bt_res["ok"], false);
    assert!(
        bt_res["diagnostics"]
            .as_array()
            .unwrap()
            .iter()
            .any(|d| d["rule_id"] == "audio_toml_parse")
    );

    // 5. Disk loading + path-escape rejection (traversal + escaping symlink).
    let base = std::env::temp_dir().join(format!("aetheria_audio_inspect_{}", std::process::id()));
    let proj = base.join("proj");
    let _ = std::fs::remove_dir_all(&base);
    std::fs::create_dir_all(proj.join("tables")).unwrap();
    std::fs::create_dir_all(proj.join("assets")).unwrap();
    write_fixture(&proj.join("tables/audio.toml"), table_toml);
    write_fixture(&proj.join("assets/manifest.toml"), valid_manifest);
    write_fixture(&base.join("secret.toml"), table_toml);

    let disk_ok = sessions.dispatch(
        &JsonRpcRequest::new(
            json!(5),
            "audio.inspect",
            json!({ "project_path": proj.to_str().unwrap(), "dry_run": true }),
        ),
        &read_only,
    );
    assert!(disk_ok.error.is_none());
    assert_eq!(disk_ok.result.unwrap()["ok"], true);

    let traversal = sessions.dispatch(
        &JsonRpcRequest::new(
            json!(6),
            "audio.inspect",
            json!({
                "project_path": proj.to_str().unwrap(),
                "table_path": "../secret.toml"
            }),
        ),
        &read_only,
    );
    let terr = traversal.error.expect("traversal must be rejected");
    assert_eq!(terr.code, -32040);
    assert_eq!(terr.data.code, ErrorCode::ErrPathEscape);
    assert_eq!(terr.data.cli_exit_code, 5);

    let no_root = sessions.dispatch(
        &JsonRpcRequest::new(
            json!(7),
            "audio.inspect",
            json!({ "table_path": "tables/audio.toml" }),
        ),
        &read_only,
    );
    assert_eq!(
        no_root.error.expect("table_path without root").data.code,
        ErrorCode::ErrPathEscape
    );

    #[cfg(unix)]
    {
        let link = proj.join("tables/escape.toml");
        std::os::unix::fs::symlink(base.join("secret.toml"), &link).unwrap();
        let sym = sessions.dispatch(
            &JsonRpcRequest::new(
                json!(8),
                "audio.inspect",
                json!({
                    "project_path": proj.to_str().unwrap(),
                    "table_path": "tables/escape.toml"
                }),
            ),
            &read_only,
        );
        assert_eq!(
            sym.error.expect("symlink escape must fail").data.code,
            ErrorCode::ErrPathEscape
        );
    }

    let _ = std::fs::remove_dir_all(&base);
}

#[test]
fn horizon4_ui_validate_inline_locale_context_and_sandbox() {
    use aetheria_protocol::{Capability, lookup_command};

    let meta = lookup_command("ui.validate").expect("ui.validate registered");
    assert_eq!(meta.required_capability, Capability::Read);
    assert!(!meta.mutates_world);
    assert_eq!(meta.mcp_tool_name, "aetheria_ui_validate");

    let mut sessions = SessionManager::new();
    let read_only = CapabilitySet::read_only();

    let hud_toml = r##"
[screen]
id = "hud"
layer = "hud"
safe_margin_px = 12
blocks_gameplay_input = false

[[widget]]
id = "hp_bar"
kind = "bar"
anchor = "top_left"
offset = [12, 12]
size = [160, 16]
bind_value = "player.hp_bp"
bind_max = "player.max_hp_bp"
label_key = "hud.hp"
fg_hex = "#EF4444"
bg_hex = "#1E293B"

[[widget]]
id = "status_lbl"
kind = "label"
anchor = "top_right"
offset = [-12, 12]
size = [60, 16]
bind_text = "player.status"
text_key = "hud.status"
font_size_px = 12
"##;

    let en_locale = r#"
[hud]
hp = "HP"
status = "OK"
"#;

    // 1. Valid inline screen + locale + viewport.
    let ok_resp = sessions.dispatch(
        &JsonRpcRequest::new(
            json!(1),
            "ui.validate",
            json!({
                "screen_toml": hud_toml,
                "locale_toml": en_locale,
                "viewport_w": 640,
                "viewport_h": 360
            }),
        ),
        &read_only,
    );
    assert!(
        ok_resp.error.is_none(),
        "unexpected error: {:?}",
        ok_resp.error
    );
    let ok_res = ok_resp.result.unwrap();
    assert_eq!(ok_res["ok"], true);
    assert_eq!(ok_res["screens"].as_array().unwrap().len(), 1);
    assert_eq!(ok_res["center_occlusion_pct"], 0.0);

    // 2. Missing i18n key fails validation.
    let miss_i18n = sessions.dispatch(
        &JsonRpcRequest::new(
            json!(2),
            "ui.validate",
            json!({
                "screen_toml": hud_toml,
                "locale_toml": "[hud]\nhp = \"HP\"\n",
                "viewport_w": 640,
                "viewport_h": 360
            }),
        ),
        &read_only,
    );
    let mi_res = miss_i18n.result.unwrap();
    assert_eq!(mi_res["ok"], false);
    assert_eq!(
        mi_res["screens"][0]["missing_i18n_keys"],
        json!(["hud.status"])
    );

    // 3. Center occlusion + context_json clipping detection.
    let clip_resp = sessions.dispatch(
        &JsonRpcRequest::new(
            json!(3),
            "ui.validate",
            json!({
                "screen_toml": hud_toml,
                "locale_toml": en_locale,
                "viewport_w": 640,
                "viewport_h": 360,
                "context_json": "{\"player\":{\"hp_bp\":8000,\"max_hp_bp\":10000,\"status\":\"A_VERY_LONG_STATUS_TEXT_THAT_OVERFLOWS\"}}"
            }),
        ),
        &read_only,
    );
    assert!(clip_resp.error.is_none());
    let clip_res = clip_resp.result.unwrap();
    assert_eq!(clip_res["ok"], true);
    assert!(
        clip_res["diagnostics"]
            .as_array()
            .unwrap()
            .iter()
            .any(|d| d["code"] == "clipped_text")
    );

    // 4. Malformed context_json rejected with ERR_INVALID_PARAMS.
    let bad_ctx = sessions.dispatch(
        &JsonRpcRequest::new(
            json!(4),
            "ui.validate",
            json!({ "screen_toml": hud_toml, "context_json": "{not json" }),
        ),
        &read_only,
    );
    assert_eq!(
        bad_ctx.error.expect("invalid context_json").data.code,
        ErrorCode::ErrInvalidParams
    );

    // 5. Disk project scanning + path-escape rejection.
    let base = std::env::temp_dir().join(format!("aetheria_ui_validate_{}", std::process::id()));
    let proj = base.join("proj");
    let _ = std::fs::remove_dir_all(&base);
    std::fs::create_dir_all(proj.join("ui")).unwrap();
    std::fs::create_dir_all(proj.join("i18n")).unwrap();
    write_fixture(&proj.join("ui/hud.toml"), hud_toml);
    write_fixture(&proj.join("i18n/en.toml"), en_locale);
    write_fixture(&base.join("escape.toml"), hud_toml);

    let disk_ok = sessions.dispatch(
        &JsonRpcRequest::new(
            json!(5),
            "ui.validate",
            json!({ "project_path": proj.to_str().unwrap() }),
        ),
        &read_only,
    );
    assert!(disk_ok.error.is_none());
    assert_eq!(disk_ok.result.unwrap()["ok"], true);

    for bad_params in [
        json!({ "project_path": proj.to_str().unwrap(), "screen_path": "../escape.toml" }),
        json!({ "project_path": proj.to_str().unwrap(), "ui_dir": ".." }),
        json!({ "project_path": proj.to_str().unwrap(), "locale_path": "../escape.toml" }),
        json!({ "screen_path": "ui/hud.toml" }),
    ] {
        let resp = sessions.dispatch(
            &JsonRpcRequest::new(json!(6), "ui.validate", bad_params),
            &read_only,
        );
        let err = resp.error.expect("escape must be rejected");
        assert_eq!(err.code, -32040);
        assert_eq!(err.data.code, ErrorCode::ErrPathEscape);
        assert_eq!(err.data.cli_exit_code, 5);
    }

    #[cfg(unix)]
    {
        let link = proj.join("ui/zzz_escape.toml");
        std::os::unix::fs::symlink(base.join("escape.toml"), &link).unwrap();
        let sym = sessions.dispatch(
            &JsonRpcRequest::new(
                json!(7),
                "ui.validate",
                json!({ "project_path": proj.to_str().unwrap() }),
            ),
            &read_only,
        );
        assert_eq!(
            sym.error
                .expect("symlink escape in ui_dir must fail")
                .data
                .code,
            ErrorCode::ErrPathEscape
        );
    }

    let _ = std::fs::remove_dir_all(&base);
}

fn write_fixture(path: &std::path::Path, contents: &str) {
    use std::io::Write;
    let mut file = std::fs::File::create(path).expect("create fixture file");
    file.write_all(contents.as_bytes())
        .expect("write fixture contents");
}

#[test]
fn horizon6_and_horizon7_protocol_commands_round_trip() {
    let mut sessions = SessionManager::new();
    let caps = CapabilitySet::all();

    // 1. asset.ingest: deterministic double-run with inline 2x2 RGBA PNG + path escape check.
    let img = aetheria_spec::guardrails::RgbaImage {
        width: 2,
        height: 2,
        rgba: vec![
            255, 0, 0, 255, 0, 255, 0, 255, //
            0, 0, 255, 255, 255, 255, 255, 255,
        ],
    };
    let png_bytes = aetheria_spec::ingest::encode_png_rgba(&img).expect("encode png");
    let png_b64 = encode_base64_test(&png_bytes);
    let ingest_params = json!({
        "inline_files": [{
            "id": "hero",
            "path": "assets/sprites/hero.png",
            "kind": "spritesheet",
            "bytes_b64": png_b64
        }],
        "mode": "report",
        "dither": "none",
        "generate_normals": true,
        "dry_run": true
    });
    let r1 = sessions.dispatch(
        &JsonRpcRequest::new(json!(1), "asset.ingest", ingest_params.clone()),
        &caps,
    );
    let r2 = sessions.dispatch(
        &JsonRpcRequest::new(json!(2), "asset.ingest", ingest_params),
        &caps,
    );
    assert!(r1.error.is_none(), "asset.ingest failed: {:?}", r1.error);
    let v1 = r1.result.unwrap();
    let v2 = r2.result.unwrap();
    assert_eq!(v1["manifest_hash"], v2["manifest_hash"]);
    assert!(!v1["processed"].as_array().unwrap().is_empty());

    let esc = sessions.dispatch(
        &JsonRpcRequest::new(
            json!(3),
            "asset.ingest",
            json!({
                "inline_files": [{
                    "path": "../evil.png",
                    "bytes_b64": png_b64
                }],
                "dry_run": true
            }),
        ),
        &caps,
    );
    assert_eq!(esc.error.unwrap().data.code, ErrorCode::ErrPathEscape);

    // 2. bench.agent: list all 12 tasks from workspace benchmarks/agent_tasks.
    let bench_dir =
        std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../benchmarks/agent_tasks");
    let listed = sessions.dispatch(
        &JsonRpcRequest::new(
            json!(4),
            "bench.agent",
            json!({
                "suite_dir": bench_dir.to_str().unwrap(),
                "list": true
            }),
        ),
        &caps,
    );
    assert!(
        listed.error.is_none(),
        "bench.agent list failed: {:?}",
        listed.error
    );
    assert_eq!(listed.result.unwrap()["total_tasks"], 12);

    // 3. verify.feel: deterministic FeelReport across repeated calls.
    let feel1 = sessions.dispatch(
        &JsonRpcRequest::new(
            json!(5),
            "verify.feel",
            json!({ "base_seed": 42, "seed_count": 1, "max_ticks": 120 }),
        ),
        &caps,
    );
    let feel2 = sessions.dispatch(
        &JsonRpcRequest::new(
            json!(6),
            "verify.feel",
            json!({ "base_seed": 42, "seed_count": 1, "max_ticks": 120 }),
        ),
        &caps,
    );
    assert!(
        feel1.error.is_none(),
        "verify.feel failed: {:?}",
        feel1.error
    );
    assert_eq!(feel1.result, feel2.result);

    // 4. net.session: start -> step -> inspect -> teardown.
    let started = sessions.dispatch(
        &JsonRpcRequest::new(
            json!(7),
            "net.session",
            json!({
                "action": "start",
                "num_players": 2,
                "seed": 123,
                "profile": "lan_clean"
            }),
        ),
        &caps,
    );
    assert!(
        started.error.is_none(),
        "net.session start failed: {:?}",
        started.error
    );
    let sid = started.result.unwrap()["session_id"]
        .as_str()
        .unwrap()
        .to_string();

    let stepped = sessions.dispatch(
        &JsonRpcRequest::new(
            json!(8),
            "net.session",
            json!({ "action": "step", "session_id": sid, "ticks": 15 }),
        ),
        &caps,
    );
    assert!(
        stepped.error.is_none(),
        "net.session step failed: {:?}",
        stepped.error
    );
    assert_eq!(stepped.result.unwrap()["tick"], 15);

    let inspected = sessions.dispatch(
        &JsonRpcRequest::new(
            json!(9),
            "net.session",
            json!({ "action": "inspect", "session_id": sid }),
        ),
        &caps,
    );
    assert!(inspected.error.is_none());
    assert_eq!(inspected.result.unwrap()["status"], "active");

    let closed = sessions.dispatch(
        &JsonRpcRequest::new(
            json!(10),
            "net.session",
            json!({ "action": "teardown", "session_id": sid }),
        ),
        &caps,
    );
    assert!(closed.error.is_none());
    assert_eq!(closed.result.unwrap()["status"], "closed");

    // 5. verify.net_fuzz: clean pass under mobile_poor + desync detection emits .netrepro.json.
    let fuzz_ok = sessions.dispatch(
        &JsonRpcRequest::new(
            json!(11),
            "verify.net_fuzz",
            json!({
                "profile": "mobile_poor",
                "ticks": 90,
                "num_players": 2,
                "seed": 777
            }),
        ),
        &caps,
    );
    assert!(
        fuzz_ok.error.is_none(),
        "verify.net_fuzz failed: {:?}",
        fuzz_ok.error
    );
    assert_eq!(fuzz_ok.result.as_ref().unwrap()["passed"], true);
    assert!(fuzz_ok.result.unwrap()["peer_ticks"].as_u64().unwrap() >= 150);

    let tmp_base = std::env::temp_dir().join(format!("aetheria_h7_proto_{}", std::process::id()));
    let repro_dir = tmp_base.join("repros");
    let _ = std::fs::remove_dir_all(&tmp_base);
    let fuzz_bad = sessions.dispatch(
        &JsonRpcRequest::new(
            json!(12),
            "verify.net_fuzz",
            json!({
                "profile": "perfect",
                "ticks": 90,
                "num_players": 2,
                "seed": 777,
                "inject_desync_tick": 10,
                "repro_dir": repro_dir.to_str().unwrap()
            }),
        ),
        &caps,
    );
    assert!(fuzz_bad.error.is_none());
    let bad_val = fuzz_bad.result.unwrap();
    assert_eq!(bad_val["passed"], false);
    assert!(!bad_val["desyncs"].as_array().unwrap().is_empty());
    let repro_paths = bad_val["repro_paths"].as_array().unwrap();
    assert!(!repro_paths.is_empty());
    assert!(std::path::Path::new(repro_paths[0].as_str().unwrap()).is_file());

    // 6. build.package: release web bundle + gzipped WASM budget pass & over-budget failure.
    let fake_wasm = tmp_base.join("fake_player.wasm");
    std::fs::create_dir_all(&tmp_base).unwrap();
    write_fixture(&fake_wasm, "\0asm\x01\x00\x00\x00hello-aetheria-wasm");
    let out_dir = tmp_base.join("dist_web");
    let pkg_ok = sessions.dispatch(
        &JsonRpcRequest::new(
            json!(13),
            "build.package",
            json!({
                "project_path": "embedded://blueprint",
                "target": "web",
                "profile": "release",
                "out_dir": out_dir.to_str().unwrap(),
                "wasm_path": fake_wasm.to_str().unwrap()
            }),
        ),
        &caps,
    );
    assert!(
        pkg_ok.error.is_none(),
        "build.package failed: {:?}",
        pkg_ok.error
    );
    let pkg_val = pkg_ok.result.unwrap();
    assert_eq!(pkg_val["size_budget_passed"], true);
    assert_eq!(pkg_val["release_manifest"]["dev_chrome_included"], false);
    assert!(pkg_val["runtime_gzip_bytes"].as_u64().unwrap() > 0);
    assert!(out_dir.join("release_manifest.json").is_file());
    assert!(out_dir.join("index.html").is_file());

    let pkg_over = sessions.dispatch(
        &JsonRpcRequest::new(
            json!(14),
            "build.package",
            json!({
                "project_path": "embedded://blueprint",
                "target": "web",
                "profile": "release",
                "out_dir": tmp_base.join("dist_over").to_str().unwrap(),
                "wasm_path": fake_wasm.to_str().unwrap(),
                "max_runtime_gzip_bytes": 1
            }),
        ),
        &caps,
    );
    assert!(pkg_over.error.is_some(), "over-budget WASM must fail");

    // 7. profile.capture: Chrome Trace JSON + summary + determinism verification.
    let trace_path = tmp_base.join("capture.trace.json");
    let sum_path = tmp_base.join("capture.summary.json");
    let prof = sessions.dispatch(
        &JsonRpcRequest::new(
            json!(15),
            "profile.capture",
            json!({
                "ticks": 20,
                "render_frames": 2,
                "out_trace": trace_path.to_str().unwrap(),
                "out_summary": sum_path.to_str().unwrap()
            }),
        ),
        &caps,
    );
    assert!(
        prof.error.is_none(),
        "profile.capture failed: {:?}",
        prof.error
    );
    let prof_val = prof.result.unwrap();
    assert_eq!(prof_val["determinism_verified"], true);
    assert!(prof_val["trace_event_count"].as_u64().unwrap() > 20);
    assert!(trace_path.is_file());
    assert!(sum_path.is_file());

    let _ = std::fs::remove_dir_all(&tmp_base);
}

#[test]
fn spec_validate_loads_disk_project_directories_and_rejects_traversal() {
    let mut mgr = SessionManager::new();
    let caps = CapabilitySet::read_only();
    let manifest_dir = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    let repo_root = manifest_dir
        .parent()
        .and_then(|p| p.parent())
        .expect("workspace root");

    for rel in ["games/crypt_roguelike", "games/skybound_platformer"] {
        let proj = repo_root.join(rel);
        let resp = mgr.dispatch(
            &JsonRpcRequest::new(
                json!(101),
                "spec.validate",
                json!({ "project_path": proj.to_str().unwrap() }),
            ),
            &caps,
        );
        assert!(
            resp.error.is_none(),
            "spec.validate failed for {rel}: {:?}",
            resp.error
        );
        let result = resp.result.unwrap();
        assert_eq!(result["ok"], true, "diagnostics for {rel}: {result}");
        assert!(result["spec_hash"].as_str().is_some_and(|h| h.len() == 64));
    }

    let trav = mgr.dispatch(
        &JsonRpcRequest::new(
            json!(102),
            "spec.validate",
            json!({ "project_path": "../games/crypt_roguelike" }),
        ),
        &caps,
    );
    let err = trav.error.expect("parent traversal must be rejected");
    assert_eq!(err.data.code, ErrorCode::ErrPathEscape);
    assert_eq!(err.data.cli_exit_code, 5);
}

fn encode_base64_test(input: &[u8]) -> String {
    const TABLE: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::with_capacity(input.len().div_ceil(3) * 4);
    for chunk in input.chunks(3) {
        let b0 = u32::from(chunk[0]);
        let b1 = if chunk.len() > 1 {
            u32::from(chunk[1])
        } else {
            0
        };
        let b2 = if chunk.len() > 2 {
            u32::from(chunk[2])
        } else {
            0
        };
        let n = (b0 << 16) | (b1 << 8) | b2;
        out.push(TABLE[((n >> 18) & 0x3f) as usize] as char);
        out.push(TABLE[((n >> 12) & 0x3f) as usize] as char);
        if chunk.len() > 1 {
            out.push(TABLE[((n >> 6) & 0x3f) as usize] as char);
        } else {
            out.push('=');
        }
        if chunk.len() > 2 {
            out.push(TABLE[(n & 0x3f) as usize] as char);
        } else {
            out.push('=');
        }
    }
    out
}

#[test]
fn world_trace_tracks_last_step_and_explicit_windows() {
    use aetheria_protocol::{Capability, lookup_command};

    let meta = lookup_command("world.trace").expect("world.trace registered");
    assert_eq!(meta.required_capability, Capability::Read);
    assert!(!meta.mutates_world);
    assert_eq!(meta.mcp_tool_name, "aetheria_world_trace");

    let mut mgr = SessionManager::new();
    let all_caps = CapabilitySet::all();
    let read_only = CapabilitySet::read_only();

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

    // Immediately after world.load (tick 0 -> 0), read-only world.trace works.
    let t0 = mgr.dispatch(
        &JsonRpcRequest::new(json!(2), "world.trace", json!({ "world_id": world_id })),
        &read_only,
    );
    assert!(t0.error.is_none(), "tick 0 trace failed: {:?}", t0.error);
    let r0 = &t0.result.unwrap()["report"];
    assert_eq!(r0["from_tick"], 0);
    assert_eq!(r0["to_tick"], 0);
    assert_eq!(r0["hash_before"], r0["hash_after"]);

    // Step 3 ticks (non-checkpoint tick 3): prev_snapshot tracks 0 -> 3 automatically.
    let step = mgr.dispatch(
        &JsonRpcRequest::new(
            json!(3),
            "world.step",
            json!({
                "world_id": world_id,
                "ticks": 3,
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

    let t_auto = mgr.dispatch(
        &JsonRpcRequest::new(json!(4), "world.trace", json!({ "world_id": world_id })),
        &read_only,
    );
    assert!(
        t_auto.error.is_none(),
        "auto step trace failed: {:?}",
        t_auto.error
    );
    let r_auto = &t_auto.result.unwrap()["report"];
    assert_eq!(r_auto["from_tick"], 0);
    assert_eq!(r_auto["to_tick"], 3);
    assert_ne!(r_auto["hash_before"], r_auto["hash_after"]);
    assert!(!r_auto["entity_deltas"].as_array().unwrap().is_empty());
    assert!(r_auto["summary"].as_str().unwrap().contains("tick 0->3"));

    // Step 7 more ticks to reach checkpoint tick 10, then trace explicit window 0 -> 10.
    let _ = mgr.dispatch(
        &JsonRpcRequest::new(
            json!(5),
            "world.step",
            json!({ "world_id": world_id, "ticks": 7 }),
        ),
        &all_caps,
    );
    let t_win = mgr.dispatch(
        &JsonRpcRequest::new(
            json!(6),
            "world.trace",
            json!({ "world_id": world_id, "from_tick": 0, "to_tick": 10 }),
        ),
        &read_only,
    );
    assert!(t_win.error.is_none());
    let r_win = &t_win.result.unwrap()["report"];
    assert_eq!(r_win["from_tick"], 0);
    assert_eq!(r_win["to_tick"], 10);

    // Rewind clears prev_snapshot; tracing at tick 0 falls back cleanly to 0 -> 0 window.
    let rew = mgr.dispatch(
        &JsonRpcRequest::new(
            json!(7),
            "world.rewind",
            json!({ "world_id": world_id, "target_tick": 0 }),
        ),
        &all_caps,
    );
    assert!(rew.error.is_none());
    let t_after_rew = mgr.dispatch(
        &JsonRpcRequest::new(json!(8), "world.trace", json!({ "world_id": world_id })),
        &read_only,
    );
    assert!(t_after_rew.error.is_none());
    assert_eq!(t_after_rew.result.unwrap()["report"]["to_tick"], 0);
}

#[test]
fn world_batch_commit_atomic_rollback_dry_run_and_capability_denial() {
    use aetheria_protocol::{Capability, lookup_command};

    let meta = lookup_command("world.batch").expect("world.batch registered");
    assert_eq!(meta.required_capability, Capability::Mutate);
    assert!(meta.mutates_world);
    assert_eq!(meta.mcp_tool_name, "aetheria_world_batch");

    let mut mgr = SessionManager::new();
    let all_caps = CapabilitySet::all();

    let load = mgr.dispatch(
        &JsonRpcRequest::new(
            json!(1),
            "world.load",
            json!({
                "project_path": "embedded://blueprint",
                "level_id": "floor_01_hub",
                "seed": 77
            }),
        ),
        &all_caps,
    );
    let load_res = load.result.unwrap();
    let world_id = load_res["world_id"].as_str().unwrap().to_string();
    let hash_t0 = load_res["hash"].as_str().unwrap().to_string();

    // 1. Committed batch with world_id auto-injection.
    let commit_resp = mgr.dispatch(
        &JsonRpcRequest::new(
            json!(2),
            "world.batch",
            json!({
                "world_id": world_id,
                "commands": [
                    { "method": "world.step", "params": { "ticks": 2 } },
                    { "method": "entity.query", "params": { "tags": ["player"] } },
                    { "method": "world.trace", "params": {} }
                ]
            }),
        ),
        &all_caps,
    );
    assert!(commit_resp.error.is_none(), "{:?}", commit_resp.error);
    let c_res = commit_resp.result.unwrap();
    assert_eq!(c_res["ok"], true);
    assert_eq!(c_res["committed"], true);
    assert_eq!(c_res["rolled_back"], false);
    assert_eq!(c_res["executed_count"], 3);
    assert_eq!(c_res["outcomes"][0]["result"]["tick"], 2);
    assert_eq!(c_res["outcomes"][2]["result"]["report"]["to_tick"], 2);

    let status_after_commit = mgr
        .dispatch(
            &JsonRpcRequest::new(json!(3), "world.status", json!({ "world_id": world_id })),
            &all_caps,
        )
        .result
        .unwrap();
    assert_eq!(status_after_commit["tick"], 2);
    let hash_t2 = status_after_commit["hash"].as_str().unwrap().to_string();
    assert_ne!(hash_t2, hash_t0);

    // 2. dry_run executes and rolls back cleanly.
    let dry_resp = mgr.dispatch(
        &JsonRpcRequest::new(
            json!(4),
            "world.batch",
            json!({
                "world_id": world_id,
                "dry_run": true,
                "commands": [
                    { "method": "world.step", "params": { "ticks": 5 } },
                    { "method": "world.trace", "params": {} }
                ]
            }),
        ),
        &all_caps,
    );
    assert!(dry_resp.error.is_none(), "{:?}", dry_resp.error);
    let d_res = dry_resp.result.unwrap();
    assert_eq!(d_res["ok"], true);
    assert_eq!(d_res["dry_run"], true);
    assert_eq!(d_res["committed"], false);
    assert_eq!(d_res["rolled_back"], true);
    assert_eq!(d_res["executed_count"], 2);
    assert_eq!(d_res["outcomes"][0]["result"]["tick"], 7);

    let status_after_dry = mgr
        .dispatch(
            &JsonRpcRequest::new(json!(5), "world.status", json!({ "world_id": world_id })),
            &all_caps,
        )
        .result
        .unwrap();
    assert_eq!(status_after_dry["tick"], 2);
    assert_eq!(status_after_dry["hash"], hash_t2);

    // 3. Atomic rollback on item error.
    let err_resp = mgr.dispatch(
        &JsonRpcRequest::new(
            json!(6),
            "world.batch",
            json!({
                "world_id": world_id,
                "atomic": true,
                "commands": [
                    { "method": "world.step", "params": { "ticks": 4 } },
                    { "method": "world.step", "params": { "world_id": "w_nonexistent", "ticks": 1 } },
                    { "method": "world.status", "params": {} }
                ]
            }),
        ),
        &all_caps,
    );
    assert!(err_resp.error.is_none(), "{:?}", err_resp.error);
    let e_res = err_resp.result.unwrap();
    assert_eq!(e_res["ok"], false);
    assert_eq!(e_res["committed"], false);
    assert_eq!(e_res["rolled_back"], true);
    assert_eq!(e_res["executed_count"], 2);
    assert_eq!(e_res["outcomes"][0]["ok"], true);
    assert_eq!(e_res["outcomes"][1]["ok"], false);
    assert_eq!(e_res["outcomes"][1]["error"]["code"], "ERR_UNKNOWN_WORLD");

    let status_after_err = mgr
        .dispatch(
            &JsonRpcRequest::new(json!(7), "world.status", json!({ "world_id": world_id })),
            &all_caps,
        )
        .result
        .unwrap();
    assert_eq!(status_after_err["tick"], 2);
    assert_eq!(status_after_err["hash"], hash_t2);

    // 4. Capability denial inside world.batch (read,mutate lacks admin/export) aborts & rolls back.
    let limited_caps = CapabilitySet::parse_csv("read,mutate").unwrap();
    let cap_resp = mgr.dispatch(
        &JsonRpcRequest::new(
            json!(8),
            "world.batch",
            json!({
                "world_id": world_id,
                "atomic": true,
                "commands": [
                    { "method": "world.step", "params": { "ticks": 3 } },
                    { "method": "world.snapshot", "params": {} }
                ]
            }),
        ),
        &limited_caps,
    );
    assert!(cap_resp.error.is_none(), "{:?}", cap_resp.error);
    let cap_res = cap_resp.result.unwrap();
    assert_eq!(cap_res["ok"], false);
    assert_eq!(cap_res["rolled_back"], true);
    assert_eq!(cap_res["committed"], false);
    assert_eq!(cap_res["outcomes"][1]["ok"], false);
    assert_eq!(
        cap_res["outcomes"][1]["error"]["code"],
        "ERR_CAPABILITY_DENIED"
    );

    let status_after_cap = mgr
        .dispatch(
            &JsonRpcRequest::new(json!(9), "world.status", json!({ "world_id": world_id })),
            &all_caps,
        )
        .result
        .unwrap();
    assert_eq!(status_after_cap["tick"], 2);
    assert_eq!(status_after_cap["hash"], hash_t2);

    // 5. Nested world.batch and world.load inside atomic batch are rejected.
    let nested = mgr.dispatch(
        &JsonRpcRequest::new(
            json!(10),
            "world.batch",
            json!({
                "commands": [{ "method": "world.batch", "params": { "commands": [] } }]
            }),
        ),
        &all_caps,
    );
    assert_eq!(nested.error.unwrap().data.code, ErrorCode::ErrInvalidParams);

    let load_in_atomic = mgr.dispatch(
        &JsonRpcRequest::new(
            json!(11),
            "world.batch",
            json!({
                "atomic": true,
                "commands": [{ "method": "world.load", "params": {} }]
            }),
        ),
        &all_caps,
    );
    assert_eq!(
        load_in_atomic.error.unwrap().data.code,
        ErrorCode::ErrInvalidParams
    );
}
