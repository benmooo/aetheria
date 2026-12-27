use aetheria_perception::LayerMask;
use aetheria_script::{DEFAULT_MAX_EVENT_BYTES, DEFAULT_MAX_QUERY_RESULTS};
use serde_json::{Value, json};

use crate::DEFAULT_MAX_PACKET_BYTES;
use crate::memory::with_state;
use crate::render_scene_types::MAX_SCENE_LIGHTS;
use crate::*;

fn read_result(len: usize) -> Value {
    let text =
        with_state(|s| String::from_utf8(s.result_buf[..len].to_vec()).expect("valid utf8 result"));
    serde_json::from_str(&text).expect("valid json result")
}

fn create_test_world(level: &str, seed: u64, checkpoint_every: u32) -> u32 {
    let bytes = level.as_bytes();
    aetheria_create_world(
        bytes.as_ptr(),
        bytes.len(),
        seed as u32,
        (seed >> 32) as u32,
        checkpoint_every,
    )
}

#[test]
fn multi_world_step_rewind_and_destroy() {
    let h_a = create_test_world("", 42, 5);
    let h_b = create_test_world("floor_01_hub", 42, 5);
    assert!(h_a >= 1 && h_b >= 1 && h_a != h_b);

    let len_a1 = aetheria_step(h_a, 1, 0, 32767, 0, 1, 10);
    let r_a1 = read_result(len_a1);
    assert_eq!(r_a1["tick"], 10);
    let hash_10 = r_a1["hash"].as_str().unwrap().to_string();

    let len_b1 = aetheria_step(h_b, 1, 0, 32767, 0, 1, 10);
    let r_b1 = read_result(len_b1);
    assert_eq!(r_b1["hash"], hash_10);

    let len_a2 = aetheria_step(h_a, 0, 1, 0, 32767, 4, 7);
    let r_a2 = read_result(len_a2);
    assert_eq!(r_a2["tick"], 17);
    assert_ne!(r_a2["hash"], hash_10);

    let rw_len = aetheria_rewind(h_a, 10);
    let rw = read_result(rw_len);
    assert_eq!(rw["tick"], 10);
    assert_eq!(rw["hash"], hash_10);

    let rgba_len = aetheria_render_rgba(h_a, 128, 96, LayerMask::DEFAULT_DEBUG.0);
    assert_eq!(rgba_len, 128 * 96 * 4);

    let digest_len = aetheria_get_digest(h_a, 600);
    let digest = read_result(digest_len);
    assert!(digest["estimated_tokens"].is_number());

    let dl_len = aetheria_get_draw_list(h_a, LayerMask::DEFAULT_DEBUG.0);
    let dl = read_result(dl_len);
    assert!(dl["commands"].is_array());

    let reach_len = aetheria_verify_reachability(h_a);
    let reach = read_result(reach_len);
    assert!(reach["reachable"].is_boolean());

    let replay_len = aetheria_export_replay(h_a);
    let replay = read_result(replay_len);
    assert_eq!(replay["format_version"], 1);
    assert_eq!(replay["total_ticks"], 10);

    aetheria_destroy_world(h_a);
    aetheria_destroy_world(h_b);
}

#[test]
fn knob_patch_diverges_variant_b_from_baseline() {
    let h_a = create_test_world("floor_01_hub", 99, 5);
    let h_b = create_test_world("floor_01_hub", 99, 5);

    let knobs_len = aetheria_get_knobs(h_b);
    let knobs = read_result(knobs_len);
    let orig_spec = knobs["spec_hash"].as_str().unwrap().to_string();

    let patch = r#"{"weapon_id":"pulse_carbine","damage_bp":2400,"cooldown_ticks":8,"knockback_impulse":260.0}"#;
    let patch_len = aetheria_patch_knob(h_b, patch.as_ptr(), patch.len());
    let patched = read_result(patch_len);
    assert_eq!(patched["weapons"]["pulse_carbine"]["damage_bp"], 2400);
    assert_eq!(patched["weapons"]["pulse_carbine"]["cooldown_ticks"], 8);
    assert_ne!(patched["spec_hash"].as_str().unwrap(), orig_spec);

    let r_a = read_result(aetheria_step(h_a, 1, 0, 32767, 0, 1, 15));
    let r_b = read_result(aetheria_step(h_b, 1, 0, 32767, 0, 1, 15));
    assert_ne!(r_a["hash"], r_b["hash"]);

    aetheria_destroy_world(h_a);
    aetheria_destroy_world(h_b);
}

#[test]
fn alloc_dealloc_round_trip() {
    let ptr = aetheria_alloc(64);
    assert!(!ptr.is_null());
    // SAFETY: `ptr` was just returned by `aetheria_alloc(64)`.
    unsafe { aetheria_dealloc(ptr, 64) };
}

#[test]
fn ui_validate_audio_inspect_and_hud_frame_work() {
    let ui_json = r#"{
            "screen_id": "hud",
            "viewport_w": 480,
            "viewport_h": 320,
            "safe_margin_px": 8,
            "center_zone_pct": 50,
            "max_center_occlusion_pct": 15.0,
            "widgets": [
                {"id": "hp", "kind": "bar", "x": 12, "y": 12, "w": 120, "h": 16},
                {"id": "oob", "kind": "label", "x": 450, "y": 12, "w": 80, "h": 12, "text": "LONG_OVERFLOW"},
                {"id": "btn_a", "kind": "button", "x": 200, "y": 120, "w": 60, "h": 24},
                {"id": "btn_b", "kind": "button", "x": 220, "y": 130, "w": 60, "h": 24}
            ]
        }"#;
    let ui_res = read_result(aetheria_ui_validate_json(ui_json.as_ptr(), ui_json.len()));
    assert_eq!(ui_res["ok"], false);
    assert_eq!(ui_res["out_of_bounds_widgets"], json!(["oob"]));
    assert_eq!(
        ui_res["overlapping_button_pairs"],
        json!([["btn_a", "btn_b"]])
    );
    assert!(ui_res["center_occlusion_pct"].as_f64().unwrap() > 0.0);

    let audio_json = r#"{
            "buses": {"master_gain": 1.0, "bgm_gain": 0.7, "sfx_gain": 0.9, "ui_gain": 0.8},
            "cue": {
                "sfx_pulse_fire": {"asset": "pulse", "gain": 0.8, "pitch_jitter": 0.05, "max_voices": 4, "spatial_falloff_radius": 320.0}
            },
            "bgm": {
                "bgm_hub": {"asset": "hub", "gain": 0.5}
            }
        }"#;
    let audio_res = read_result(aetheria_audio_inspect_json(
        audio_json.as_ptr(),
        audio_json.len(),
    ));
    assert_eq!(audio_res["ok"], true);
    assert_eq!(audio_res["cue_count"], 1);
    assert_eq!(audio_res["bgm_count"], 1);

    let h = create_test_world("floor_01_hub", 7, 5);
    let hud_json = r#"{
            "viewport_w": 128,
            "viewport_h": 96,
            "primitives": [
                {"kind": "panel", "x": 4, "y": 4, "w": 60, "h": 18, "fill_rgba": [15, 23, 42, 220]},
                {"kind": "bar", "x": 6, "y": 6, "w": 56, "h": 6, "ratio": 0.75},
                {"kind": "label", "x": 6, "y": 13, "w": 56, "h": 8, "text": "HP 75%"}
            ]
        }"#;
    let len = aetheria_render_hud_frame(
        h,
        128,
        96,
        LayerMask::DEFAULT_DEBUG.0,
        hud_json.as_ptr(),
        hud_json.len(),
    );
    assert_eq!(len, 128 * 96 * 4);
    aetheria_destroy_world(h);
}

#[test]
fn script_capabilities_and_intent_validator_exports_work() {
    let caps = read_result(aetheria_script_capabilities_json());
    assert_eq!(caps["wit_package"], "aetheria:sim@0.2.0");
    assert_eq!(caps["host_module"], "aetheria_host");
    assert_eq!(
        caps["limits"]["max_query_results"],
        DEFAULT_MAX_QUERY_RESULTS
    );
    assert_eq!(caps["limits"]["max_event_bytes"], DEFAULT_MAX_EVENT_BYTES);
    assert_eq!(caps["aliases"]["spawn"], "spawn_prefab");
    assert_eq!(caps["aliases"]["cues"], "emit_cue");
    assert_eq!(caps["aliases"]["ui_signals"], "emit_ui_signal");

    let valid_json = r#"{
            "capabilities": ["read_world", "apply_impulse", "spawn", "cues", "ui_signals"],
            "max_query_results": 500,
            "intents": [
                {"kind": "apply_impulse", "script_priority": 5, "invocation_order": 0, "entity_id": {"index": 1, "gen": 1}, "floats": {"dx": -0.0, "dy": 2.5}},
                {"kind": "query_tag", "script_priority": -1, "invocation_order": 0, "max_results": 250},
                {"kind": "emit_cue", "script_priority": 0, "invocation_order": 0, "floats": {"x": 4.0, "y": -0.0, "intensity": 1.0}},
                {"kind": "emit_ui_signal", "script_priority": 0, "invocation_order": 0, "payload_json": "{\"z\":1,\"a\":2}"}
            ]
        }"#;
    let ok_res = read_result(aetheria_script_validate_intent_json(
        valid_json.as_ptr(),
        valid_json.len(),
    ));
    assert_eq!(ok_res["ok"], true);
    assert_eq!(
        ok_res["clamped_max_query_results"],
        DEFAULT_MAX_QUERY_RESULTS
    );
    assert_eq!(ok_res["canonical_intents"][0]["kind"], "query_tag");
    assert_eq!(
        ok_res["canonical_intents"][0]["clamped_max_results"],
        DEFAULT_MAX_QUERY_RESULTS
    );
    assert_eq!(
        ok_res["canonical_intents"][2]["payload_json"],
        "{\"a\":2,\"z\":1}"
    );
    assert_eq!(ok_res["canonical_intents"][3]["kind"], "apply_impulse");
    let dx_f64 = ok_res["canonical_intents"][3]["floats"]["dx"]
        .as_f64()
        .unwrap();
    assert_eq!(dx_f64.to_bits(), 0.0_f64.to_bits());

    let err_json = r#"{
            "capabilities": ["emit_event"],
            "max_event_bytes": 16,
            "intents": [
                {"kind": "despawn", "entity_id": {"index": 1, "gen": 1}},
                {"kind": "emit_cue", "floats": {"intensity": "NaN"}},
                {"kind": "emit_event", "payload_json": "{\"msg\":\"exceeds 16 byte cap\"}"}
            ]
        }"#;
    let err_res = read_result(aetheria_script_validate_intent_json(
        err_json.as_ptr(),
        err_json.len(),
    ));
    assert_eq!(err_res["ok"], false);
    let codes: Vec<&str> = err_res["error_codes"]
        .as_array()
        .unwrap()
        .iter()
        .filter_map(Value::as_str)
        .collect();
    assert!(codes.contains(&"ERR_CAPABILITY_DENIED"));
    assert!(codes.contains(&"script_invalid_float"));
    assert!(codes.contains(&"ERR_PAYLOAD_TOO_LARGE"));
}

fn create_net_session(cfg: &Value) -> u32 {
    let text = serde_json::to_string(cfg).expect("encode net session config");
    net_session_create(text.as_ptr(), text.len())
}

fn relay_packets(from: u32, from_peer: u32, to: u32, to_peer: u32) -> usize {
    let drained = read_result(net_session_drain_send(from));
    let packets = drained["packets"].as_array().expect("packets array");
    let mut delivered = 0usize;
    for pkt in packets {
        let target = pkt["peer_id"].as_u64().expect("peer_id") as u32;
        if target != to_peer {
            continue;
        }
        let bytes: Vec<u8> = pkt["bytes"]
            .as_array()
            .expect("bytes array")
            .iter()
            .map(|v| v.as_u64().expect("byte") as u8)
            .collect();
        let push_res = read_result(net_session_push_recv(
            to,
            from_peer,
            bytes.as_ptr(),
            bytes.len(),
        ));
        assert_eq!(push_res["ok"], true);
        delivered += 1;
    }
    delivered
}

#[test]
fn net_session_two_peer_bridge_converges_and_rolls_back() {
    let h0 = create_net_session(&json!({
        "level_id": "floor_01_hub",
        "seed": 1234,
        "num_players": 2,
        "local_player_id": 0,
        "max_rollback_ticks": 8,
        "input_delay_ticks": 2,
        "input_redundancy_frames": 4,
        "sync_check_interval_ticks": 10,
        "max_prediction_stall_ticks": 12
    }));
    let h1 = create_net_session(&json!({
        "level_id": "floor_01_hub",
        "seed": 1234,
        "num_players": 2,
        "local_player_id": 1,
        "max_rollback_ticks": 8,
        "input_delay_ticks": 2,
        "input_redundancy_frames": 4,
        "sync_check_interval_ticks": 10,
        "max_prediction_stall_ticks": 12
    }));
    assert!(h0 >= 1 && h1 >= 1 && h0 != h1);

    let mut p0_saw_checksum_ok = false;
    let mut p1_saw_rollback = false;
    let mut delayed_from_0: Vec<(u32, Vec<u8>)> = Vec::new();

    for tick in 0..24u32 {
        let p0_mx = i32::from((3..12).contains(&tick));
        let p1_mx = if (5..15).contains(&tick) { -1 } else { 0 };
        let p0_btn = if tick % 6 == 0 { 1 } else { 0 };
        let _ = read_result(net_session_step(h0, p0_mx, 0, 32767, 0, p0_btn));
        let _ = read_result(net_session_step(h1, p1_mx, 0, -32767, 0, 0));

        // Deliver peer 1 -> peer 0 immediately every tick.
        let _ = relay_packets(h1, 1, h0, 0);

        // Hold peer 0 -> peer 1 packets for ticks 3..=6 to force a misprediction rollback.
        let drained0 = read_result(net_session_drain_send(h0));
        for pkt in drained0["packets"].as_array().expect("packets array") {
            let bytes: Vec<u8> = pkt["bytes"]
                .as_array()
                .expect("bytes")
                .iter()
                .map(|v| v.as_u64().expect("u8") as u8)
                .collect();
            if (3..=6).contains(&tick) {
                delayed_from_0.push((0, bytes));
            } else {
                let res = read_result(net_session_push_recv(h1, 0, bytes.as_ptr(), bytes.len()));
                assert_eq!(res["ok"], true);
            }
        }
        if tick == 7 {
            for (from_peer, bytes) in delayed_from_0.drain(..) {
                let res = read_result(net_session_push_recv(
                    h1,
                    from_peer,
                    bytes.as_ptr(),
                    bytes.len(),
                ));
                assert_eq!(res["ok"], true);
            }
        }

        let ev0 = read_result(net_session_poll_events(h0));
        let ev1 = read_result(net_session_poll_events(h1));
        for ev in ev0["events"].as_array().expect("events0") {
            if ev.get("ChecksumOk").is_some() {
                p0_saw_checksum_ok = true;
            }
            assert!(
                ev.get("DesyncDetected").is_none(),
                "unexpected desync on p0"
            );
        }
        for ev in ev1["events"].as_array().expect("events1") {
            if ev.get("RollbackExecuted").is_some() {
                p1_saw_rollback = true;
            }
            assert!(
                ev.get("DesyncDetected").is_none(),
                "unexpected desync on p1"
            );
        }
    }

    // Flush any remaining packets so both peers converge on identical hashes.
    for _ in 0..4 {
        let _ = relay_packets(h0, 0, h1, 1);
        let _ = relay_packets(h1, 1, h0, 0);
        let ev0 = read_result(net_session_poll_events(h0));
        let ev1 = read_result(net_session_poll_events(h1));
        for ev in ev0["events"].as_array().expect("events0") {
            if ev.get("ChecksumOk").is_some() {
                p0_saw_checksum_ok = true;
            }
            assert!(
                ev.get("DesyncDetected").is_none(),
                "unexpected desync on p0"
            );
        }
        for ev in ev1["events"].as_array().expect("events1") {
            assert!(
                ev.get("DesyncDetected").is_none(),
                "unexpected desync on p1"
            );
        }
    }

    let s0 = read_result(net_session_poll_events(h0));
    let s1 = read_result(net_session_poll_events(h1));
    assert!(
        p1_saw_rollback,
        "expected delayed input to trigger rollback on peer 1"
    );
    assert!(p0_saw_checksum_ok, "expected ChecksumOk on peer 0");
    assert_eq!(s0["tick"], s1["tick"]);
    assert_eq!(s0["hash"], s1["hash"]);

    net_session_destroy(h0);
    net_session_destroy(h1);
}

#[test]
fn net_session_validation_errors_are_structured() {
    let bad = create_net_session(&json!({ "num_players": 1 }));
    assert_eq!(bad, 0);
    let err = read_result(with_state(|s| s.result_buf.len()));
    assert!(err["error"].is_string());

    let h = create_net_session(&json!({ "num_players": 2, "local_player_id": 0 }));
    assert!(h >= 1);

    let oversized = vec![0u8; DEFAULT_MAX_PACKET_BYTES + 1];
    let ov_res = read_result(net_session_push_recv(
        h,
        1,
        oversized.as_ptr(),
        oversized.len(),
    ));
    assert!(
        ov_res["error"]
            .as_str()
            .unwrap()
            .contains("ERR_PACKET_TOO_LARGE")
    );

    let bad_peer = read_result(net_session_push_recv(h, 9, [1u8, 2].as_ptr(), 2));
    assert!(bad_peer["error"].is_string());

    net_session_destroy(h);
    let missing = read_result(net_session_drain_send(h));
    assert!(missing["error"].is_string());
}

#[test]
fn profiler_exports_preserve_hashes_and_emit_chrome_trace_and_summary() {
    let h_plain = create_test_world("floor_01_hub", 77, 5);
    let h_prof = create_test_world("floor_01_hub", 77, 5);

    let en = read_result(profiler_enable(h_prof));
    assert_eq!(en["ok"], true);
    assert_eq!(en["enabled"], true);

    let plain = read_result(aetheria_step(h_plain, 1, 0, 32767, 0, 1, 8));
    let prof = read_result(aetheria_step(h_prof, 1, 0, 32767, 0, 1, 8));
    assert_eq!(plain["hash"], prof["hash"]);

    let dis = read_result(profiler_disable(h_prof));
    assert_eq!(dis["ok"], true);
    assert_eq!(dis["enabled"], false);
    let captured_spans = dis["span_count"].as_u64().expect("span_count");
    assert_eq!(captured_spans, 8 * 7);

    // Further stepping while disabled must not append spans.
    let _ = read_result(aetheria_step(h_prof, 0, 1, 0, 32767, 0, 4));

    let trace = read_result(profiler_export_trace_json(h_prof));
    assert_eq!(trace["displayTimeUnit"], "us");
    let events = trace["traceEvents"].as_array().expect("traceEvents");
    assert!(events.len() >= 5 + 8 * 7);
    assert!(
        events
            .iter()
            .any(|e| e["name"] == "PhysicsStep" && e["ph"] == "X")
    );

    let summary = read_result(profiler_export_summary_json(h_prof));
    assert_eq!(summary["total_spans"], 8 * 7);
    let phases = summary["phases"].as_array().expect("phases");
    assert_eq!(phases.len(), 7);
    let physics = phases
        .iter()
        .find(|p| p["phase"] == "PhysicsStep")
        .expect("PhysicsStep summary");
    assert_eq!(physics["count"], 8);
    assert!(physics["p50_us"].is_number());
    assert!(physics["p95_us"].is_number());
    assert!(physics["p99_us"].is_number());
    assert!(physics["max_us"].is_number());

    aetheria_destroy_world(h_plain);
    aetheria_destroy_world(h_prof);
}

#[test]
fn export_render_scene_json_emits_full_scene_without_mutating_hash() {
    let h_a = create_test_world("floor_01_hub", 55, 5);
    let h_b = create_test_world("floor_01_hub", 55, 5);

    let r_a1 = read_result(aetheria_step(h_a, 1, 0, 32767, 0, 1, 10));
    let r_b1 = read_result(aetheria_step(h_b, 1, 0, 32767, 0, 1, 10));
    assert_eq!(r_a1["hash"], r_b1["hash"]);

    let scene_a = read_result(export_render_scene_json(
        h_a,
        640,
        360,
        LayerMask::DEFAULT_DEBUG.0,
    ));
    assert_eq!(scene_a["version"], 1);
    assert_eq!(scene_a["tick"], 10);
    assert_eq!(scene_a["viewport_w"], 640);
    assert_eq!(scene_a["viewport_h"], 360);
    assert!(scene_a["camera"]["x"].is_number());
    assert!(scene_a["camera"]["y"].is_number());
    assert_eq!(scene_a["parallax"].as_array().unwrap().len(), 2);
    assert!(!scene_a["instances"].as_array().unwrap().is_empty());
    assert!(!scene_a["lights"].as_array().unwrap().is_empty());
    assert!(scene_a["lights"].as_array().unwrap().len() <= MAX_SCENE_LIGHTS);
    assert!(scene_a["particles"].as_array().unwrap().len() >= 12);
    assert_eq!(scene_a["postfx"]["tonemap"], "agx");
    assert!(scene_a["postfx"]["bloom_intensity"].as_f64().unwrap() > 0.0);

    // Deterministic repeated export matches byte-for-byte.
    let scene_a2 = read_result(export_render_scene_json(
        h_a,
        640,
        360,
        LayerMask::DEFAULT_DEBUG.0,
    ));
    assert_eq!(scene_a, scene_a2);

    // Export must not mutate simulation state hash.
    let r_a2 = read_result(aetheria_step(h_a, 0, 1, 0, 32767, 4, 5));
    let r_b2 = read_result(aetheria_step(h_b, 0, 1, 0, 32767, 4, 5));
    assert_eq!(r_a2["hash"], r_b2["hash"]);

    // Invalid handle returns structured error.
    let err = read_result(export_render_scene_json(99999, 640, 360, LayerMask::ALL.0));
    assert!(err["error"].is_string());

    aetheria_destroy_world(h_a);
    aetheria_destroy_world(h_b);
}

fn test_asset_pack() -> aetheria_spec::AssetPack {
    let entries = vec![
        aetheria_spec::AssetSource::new("game.toml", b"[game]\nname = \"test\"\n".to_vec())
            .with_kind("config"),
        aetheria_spec::AssetSource::new("assets/readme.txt", b"hello".to_vec()),
        aetheria_spec::AssetSource::new("assets/copy.txt", b"hello".to_vec()),
    ];
    aetheria_spec::AssetPack::from_entries(entries).expect("build test asset pack")
}

fn load_apkg_via_wasm(bytes: &[u8]) -> Value {
    let ptr = aetheria_alloc(bytes.len());
    if !bytes.is_empty() {
        assert!(!ptr.is_null(), "aetheria_alloc returned null");
        // SAFETY: `ptr` points to a freshly allocated guest buffer of `bytes.len()` bytes.
        unsafe {
            std::ptr::copy_nonoverlapping(bytes.as_ptr(), ptr, bytes.len());
        }
    }
    let len = aetheria_load_apkg(ptr, bytes.len());
    // SAFETY: `ptr`/`bytes.len()` match the preceding `aetheria_alloc` call.
    unsafe {
        aetheria_dealloc(ptr, bytes.len());
    }
    read_result(len)
}

#[test]
fn load_apkg_decodes_pack_and_reports_metadata() {
    let pack = test_asset_pack();
    let bytes = pack.encode();
    let result = load_apkg_via_wasm(&bytes);
    assert_eq!(result["ok"], true);
    assert_eq!(result["entries"], pack.len());
    assert_eq!(result["blobs"], pack.blob_count());
    assert_eq!(result["bytes"], bytes.len());
    assert_eq!(result["pack_hash"], pack.pack_hash().to_hex());
    assert_eq!(result["reloaded"], false);
    assert_eq!(result["pack_hash"].as_str().unwrap().len(), 64);
    with_state(|state| {
        let stored = state
            .loaded_apkg
            .as_ref()
            .expect("decoded pack stored in state");
        assert_eq!(stored, &pack);
    });

    let again = load_apkg_via_wasm(&bytes);
    assert_eq!(again["ok"], true);
    assert_eq!(again["entries"], result["entries"]);
    assert_eq!(again["blobs"], result["blobs"]);
    assert_eq!(again["bytes"], result["bytes"]);
    assert_eq!(again["pack_hash"], result["pack_hash"]);
    assert_eq!(again["reloaded"], true);
}

#[test]
fn load_apkg_rejects_empty_corrupt_and_null_input() {
    let empty = load_apkg_via_wasm(&[]);
    assert!(empty["error"].is_string());
    assert!(empty.get("ok").is_none());

    let corrupt = load_apkg_via_wasm(b"not-an-apkg");
    assert!(corrupt["error"].is_string());
    assert!(
        corrupt["error"]
            .as_str()
            .unwrap()
            .contains("failed decoding .apkg")
    );

    let pack = test_asset_pack();
    let mut tampered = pack.encode();
    let last = tampered.len() - 1;
    tampered[last] ^= 0xff;
    let bad = load_apkg_via_wasm(&tampered);
    assert!(bad["error"].is_string());

    let null_len = aetheria_load_apkg(std::ptr::null(), 4);
    let null = read_result(null_len);
    assert!(null["error"].is_string());
}
