//! Live knob patching, static reachability verification, replay export, and benchmark exports.

use aetheria_blueprint::{
    BENCHMARK_CHECKPOINT_STRIDE, BENCHMARK_LEVEL_ID, BENCHMARK_SEED, build_blueprint_sim,
    canonical_benchmark_input_script,
};
use aetheria_ecs::World;
use aetheria_math::{StateHash, StateHasher, Tick, canonicalize_f32};
use aetheria_physics::Rapier2dBackend;
use aetheria_script::ScriptRegistry;
use aetheria_sim::{HoldMode, ReplayCheckpoint, ReplayLog, SimRunner, SimWorld};
use aetheria_spec::CompiledProject;
use aetheria_verify::solve_level_reachability;
use serde::{Deserialize, Serialize};
use serde_json::json;

use crate::DEFAULT_PLAYER_DIAMETER;
use crate::memory::{read_utf8_slice, with_state};

#[derive(Debug, Default, Deserialize)]
struct KnobPatch {
    weapon_id: Option<String>,
    enemy_id: Option<String>,
    damage_bp: Option<i64>,
    cooldown_ticks: Option<u32>,
    burst_count: Option<u32>,
    knockback_impulse: Option<f32>,
    move_speed: Option<f32>,
    telegraph_ticks: Option<u32>,
    hp_bp: Option<i64>,
}

fn recompute_patched_spec_hash(project: &CompiledProject) -> StateHash {
    let mut hasher = StateHasher::new();
    hasher.update_bytes(b"aetheria:spec:patched:v1:");
    hasher.update_hash(project.spec_hash);
    for (id, w) in &project.weapons {
        hasher.update_str(id);
        hasher.update_i64(w.damage_bp);
        hasher.update_u32(w.cooldown_ticks);
        hasher.update_u32(u32::from(w.burst_count));
        hasher.update_f32(w.knockback_impulse);
    }
    for (id, e) in &project.enemies {
        hasher.update_str(id);
        hasher.update_i64(e.hp_bp);
        hasher.update_f32(e.move_speed);
        hasher.update_u32(e.telegraph_ticks);
        hasher.update_i64(e.damage_bp);
    }
    hasher.finalize()
}

/// Applies a live JSON knob patch to `handle`'s compiled specs without losing world state.
#[unsafe(no_mangle)]
pub extern "C" fn aetheria_patch_knob(handle: u32, json_ptr: *const u8, json_len: usize) -> usize {
    let raw = match read_utf8_slice(json_ptr, json_len) {
        Ok(s) => s,
        Err(msg) => return with_state(|s| s.set_error(msg)),
    };
    let patch: KnobPatch = match serde_json::from_str(&raw) {
        Ok(p) => p,
        Err(err) => return with_state(|s| s.set_error(&format!("invalid knob patch: {err}"))),
    };

    if let Some(kb) = patch.knockback_impulse
        && (!kb.is_finite() || kb < 0.0)
    {
        return with_state(|s| s.set_error("knockback_impulse must be finite and >= 0"));
    }
    if let Some(ms) = patch.move_speed
        && (!ms.is_finite() || ms < 0.0)
    {
        return with_state(|s| s.set_error("move_speed must be finite and >= 0"));
    }

    with_state(|s| {
        let Some(ww) = s.worlds.get_mut(&handle) else {
            return s.set_error(&format!("unknown world handle {handle}"));
        };

        let mut project = ww.sim.project().clone();
        let target_weapon = patch.weapon_id.as_deref().unwrap_or("pulse_carbine");
        let target_enemy = patch.enemy_id.as_deref().unwrap_or("slime_basic");
        let mut changed = false;

        if let Some(w) = project.weapons.get_mut(target_weapon) {
            if let Some(v) = patch.damage_bp {
                w.damage_bp = v.max(0);
                ww.last_applied_knobs.insert(
                    format!("weapon.{target_weapon}.damage_bp"),
                    json!(w.damage_bp),
                );
                changed = true;
            }
            if let Some(v) = patch.cooldown_ticks {
                w.cooldown_ticks = v.max(1);
                ww.last_applied_knobs.insert(
                    format!("weapon.{target_weapon}.cooldown_ticks"),
                    json!(w.cooldown_ticks),
                );
                changed = true;
            }
            if let Some(v) = patch.burst_count {
                w.burst_count = v.clamp(1, 16) as u8;
                ww.last_applied_knobs.insert(
                    format!("weapon.{target_weapon}.burst_count"),
                    json!(w.burst_count),
                );
                changed = true;
            }
            if let Some(v) = patch.knockback_impulse {
                w.knockback_impulse = canonicalize_f32(v);
                ww.last_applied_knobs.insert(
                    format!("weapon.{target_weapon}.knockback_impulse"),
                    json!(w.knockback_impulse),
                );
                changed = true;
            }
        } else if patch.weapon_id.is_some() {
            return s.set_error(&format!("unknown weapon_id '{target_weapon}'"));
        }

        if let Some(e) = project.enemies.get_mut(target_enemy) {
            if let Some(v) = patch.move_speed {
                e.move_speed = canonicalize_f32(v);
                ww.last_applied_knobs.insert(
                    format!("enemy.{target_enemy}.move_speed"),
                    json!(e.move_speed),
                );
                changed = true;
            }
            if let Some(v) = patch.telegraph_ticks {
                e.telegraph_ticks = v.max(1);
                ww.last_applied_knobs.insert(
                    format!("enemy.{target_enemy}.telegraph_ticks"),
                    json!(e.telegraph_ticks),
                );
                changed = true;
            }
            if let Some(v) = patch.hp_bp {
                e.hp_bp = v.max(1);
                ww.last_applied_knobs
                    .insert(format!("enemy.{target_enemy}.hp_bp"), json!(e.hp_bp));
                changed = true;
            }
            if patch.enemy_id.is_some()
                && let Some(v) = patch.damage_bp
            {
                e.damage_bp = v.max(0);
                ww.last_applied_knobs.insert(
                    format!("enemy.{target_enemy}.damage_bp"),
                    json!(e.damage_bp),
                );
                changed = true;
            }
        } else if patch.enemy_id.is_some() {
            return s.set_error(&format!("unknown enemy_id '{target_enemy}'"));
        }

        if !changed {
            return s.set_error("no recognized knob fields supplied");
        }

        project.spec_hash = recompute_patched_spec_hash(&project);

        // Preserve live ECS, physics, hooks, and checkpoint stride inside a rebuilt SimWorld.
        let snap = match ww.sim.capture_snapshot() {
            Ok(sn) => sn,
            Err(err) => return s.set_error(&err.to_string()),
        };
        let stride = ww.sim.ring_buffer().checkpoint_every();
        let max_retained = ww.sim.ring_buffer().max_retained();

        let mut fresh_world = World::with_config(
            ww.seed,
            project.manifest.simulation.tick_hz,
            project.manifest.simulation.entity_cap,
        );
        aetheria_blueprint::register_blueprint_components(&mut fresh_world);
        let fresh_physics = Rapier2dBackend::new();
        let initial_state =
            aetheria_blueprint::BlueprintState::new(ww.level_id.clone(), 256.0, 256.0);
        let mut rebuilt = SimWorld::new(
            project,
            fresh_world,
            fresh_physics,
            ScriptRegistry::new(),
            stride,
            max_retained,
        )
        .with_hooks(Box::new(aetheria_blueprint::BlueprintHooks::new(
            initial_state,
        )));

        if let Err(err) = rebuilt.restore_snapshot(&snap) {
            return s.set_error(&err.to_string());
        }
        rebuilt.refresh_initial_checkpoint();
        ww.sim = rebuilt;

        let mut response = ww.knobs_json();
        if let Some(obj) = response.as_object_mut() {
            obj.insert("state_hash".to_string(), json!(ww.sim.last_hash().to_hex()));
            obj.insert("tick".to_string(), json!(ww.sim.tick().as_u64()));
        }
        s.set_result_json(&response)
    })
}

/// Runs the static key-lock BFS reachability solver on `handle`'s active level.
#[unsafe(no_mangle)]
pub extern "C" fn aetheria_verify_reachability(handle: u32) -> usize {
    with_state(|s| {
        let Some(ww) = s.worlds.get(&handle) else {
            return s.set_error(&format!("unknown world handle {handle}"));
        };
        let Some(level) = ww.sim.project().levels.get(&ww.level_id) else {
            return s.set_error(&format!("level '{}' not found", ww.level_id));
        };
        match solve_level_reachability(level, DEFAULT_PLAYER_DIAMETER) {
            Ok(report) => {
                let val = serde_json::to_value(report)
                    .unwrap_or_else(|e| json!({ "error": e.to_string() }));
                s.set_result_json(&val)
            }
            Err(err) => s.set_error(&err.to_string()),
        }
    })
}

/// Exports the recorded session as canonical `.replay.json`.
#[unsafe(no_mangle)]
pub extern "C" fn aetheria_export_replay(handle: u32) -> usize {
    with_state(|s| {
        let Some(ww) = s.worlds.get(&handle) else {
            return s.set_error(&format!("unknown world handle {handle}"));
        };
        let mut checkpoints = Vec::new();
        for &t in &ww.checkpoint_ticks {
            if let Some(snap) = ww.sim.snapshot_at(Tick::new(t)) {
                checkpoints.push(ReplayCheckpoint {
                    tick: t,
                    hash: snap.hash.to_hex(),
                });
            }
        }
        let cur_tick = ww.sim.tick().as_u64();
        if checkpoints.last().map(|c| c.tick) != Some(cur_tick) {
            checkpoints.push(ReplayCheckpoint {
                tick: cur_tick,
                hash: ww.sim.last_hash().to_hex(),
            });
        }

        let log = ReplayLog {
            spec_hash: ww.sim.project().spec_hash.to_hex(),
            level_id: ww.level_id.clone(),
            seed: ww.seed,
            tick_hz: ww.sim.project().manifest.simulation.tick_hz,
            total_ticks: cur_tick,
            hold_mode: HoldMode::HoldLast,
            inputs: ww.recorded_entries.clone(),
            expected_checkpoints: checkpoints,
            expected_violations: ww
                .last_violations
                .iter()
                .map(|v| v.rule_id.clone())
                .collect(),
            ..ReplayLog::default()
        };
        match log.to_canonical_json() {
            Ok(text) => {
                let bytes = text.into_bytes();
                let len = bytes.len();
                s.result_buf = bytes;
                len
            }
            Err(err) => s.set_error(&err.to_string()),
        }
    })
}

#[derive(Serialize)]
struct BenchCheckpoint {
    tick: u64,
    hash: String,
}

/// Runs the canonical `floor_01_benchmark` determinism scenario for `ticks` ticks.
#[unsafe(no_mangle)]
pub extern "C" fn aetheria_run_benchmark(ticks: u32) -> usize {
    let total_ticks = u64::from(ticks);
    let mut sim = match build_blueprint_sim(
        BENCHMARK_LEVEL_ID,
        BENCHMARK_SEED,
        BENCHMARK_CHECKPOINT_STRIDE,
        16,
    ) {
        Ok(s) => s,
        Err(err) => return with_state(|s| s.set_error(&err.to_string())),
    };

    let script = canonical_benchmark_input_script();
    let mut checkpoints = vec![BenchCheckpoint {
        tick: sim.tick().as_u64(),
        hash: sim.last_hash().to_hex(),
    }];
    let mut violations_count = 0usize;

    for _ in 0..total_ticks {
        let cur = sim.tick();
        let frames = script.frames_at(cur);
        let report = sim.step(&frames);
        violations_count += report.violations.len();
        if report
            .tick
            .as_u64()
            .is_multiple_of(BENCHMARK_CHECKPOINT_STRIDE)
            || report.tick.as_u64() == total_ticks
        {
            checkpoints.push(BenchCheckpoint {
                tick: report.tick.as_u64(),
                hash: report.hash.to_hex(),
            });
        }
    }

    let final_hash = sim.last_hash().to_hex();
    let out = json!({
        "ticks": total_ticks,
        "seed": format!("{BENCHMARK_SEED:#018x}"),
        "level_id": BENCHMARK_LEVEL_ID,
        "final_hash": final_hash,
        "checkpoints": checkpoints,
        "violations_count": violations_count,
    });
    with_state(|s| s.set_result_json(&out))
}
