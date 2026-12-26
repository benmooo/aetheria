//! World handle table, lifecycle, stepping, rewind, digest, draw-list, and knob inspection.

use std::collections::BTreeMap;

use aetheria_blueprint::build_blueprint_sim;
use aetheria_math::{Tick, canonicalize_f32};
use aetheria_perception::{
    DigestConfig, DigestMode, LayerMask, build_draw_list, build_semantic_digest,
};
use aetheria_sim::{
    InputFrame, InvariantViolation, PresentationCue, ReplayInputEntry, SimRunner, SimWorld,
};
use serde_json::{Value, json};

use crate::DEFAULT_LEVEL_ID;
use crate::memory::{read_utf8_slice, with_state};

pub(crate) struct WasmWorld {
    pub(crate) sim: SimWorld,
    pub(crate) level_id: String,
    pub(crate) seed: u64,
    pub(crate) checkpoint_ticks: Vec<u64>,
    pub(crate) last_violations: Vec<InvariantViolation>,
    pub(crate) last_events: Vec<aetheria_sim::SimEvent>,
    pub(crate) last_cues: Vec<PresentationCue>,
    pub(crate) recorded_entries: Vec<ReplayInputEntry>,
    pub(crate) last_input: Option<InputFrame>,
    pub(crate) last_applied_knobs: BTreeMap<String, Value>,
}

impl WasmWorld {
    fn record_checkpoint_tick(&mut self, tick: u64) {
        if self.checkpoint_ticks.binary_search(&tick).is_err() {
            self.checkpoint_ticks.push(tick);
            self.checkpoint_ticks.sort_unstable();
        }
    }

    fn player_hp(&self) -> (Option<i64>, Option<i64>) {
        let world = self.sim.world();
        for eid in world.alive_entities() {
            let Ok(Some(tags)) = world.get_component_json(eid, "core.tags") else {
                continue;
            };
            let is_player = match tags {
                Value::Array(arr) => arr.iter().any(|v| v.as_str() == Some("player")),
                Value::Object(map) => map
                    .get("value")
                    .and_then(Value::as_array)
                    .is_some_and(|arr| arr.iter().any(|v| v.as_str() == Some("player"))),
                _ => false,
            };
            if !is_player {
                continue;
            }
            if let Ok(Some(health)) = world.get_component_json(eid, "combat.health") {
                let hp = health.get("hp_bp").and_then(Value::as_i64);
                let max_hp = health.get("max_hp_bp").and_then(Value::as_i64);
                return (hp, max_hp);
            }
        }
        (None, None)
    }

    pub(crate) fn knobs_json(&self) -> Value {
        let project = self.sim.project();
        let mut weapons = BTreeMap::new();
        for (id, def) in &project.weapons {
            weapons.insert(
                id.clone(),
                json!({
                    "display_name": def.display_name,
                    "damage_bp": def.damage_bp,
                    "cooldown_ticks": def.cooldown_ticks,
                    "burst_count": def.burst_count,
                    "burst_spacing_ticks": def.burst_spacing_ticks,
                    "stamina_cost_bp": def.stamina_cost_bp,
                    "knockback_impulse": canonicalize_f32(def.knockback_impulse),
                }),
            );
        }
        let mut enemies = BTreeMap::new();
        for (id, def) in &project.enemies {
            enemies.insert(
                id.clone(),
                json!({
                    "hp_bp": def.hp_bp,
                    "move_speed": canonicalize_f32(def.move_speed),
                    "aggro_radius": canonicalize_f32(def.aggro_radius),
                    "telegraph_ticks": def.telegraph_ticks,
                    "attack_cooldown_ticks": def.attack_cooldown_ticks,
                    "damage_bp": def.damage_bp,
                }),
            );
        }
        json!({
            "spec_hash": project.spec_hash.to_hex(),
            "weapons": weapons,
            "enemies": enemies,
            "overrides": self.last_applied_knobs,
        })
    }
}

/// Creates a new simulation world handle (`>= 1`), or returns `0` with error JSON on failure.
#[unsafe(no_mangle)]
pub extern "C" fn aetheria_create_world(
    level_ptr: *const u8,
    level_len: usize,
    seed_lo: u32,
    seed_hi: u32,
    checkpoint_every: u32,
) -> u32 {
    let raw_level = match read_utf8_slice(level_ptr, level_len) {
        Ok(s) => s,
        Err(msg) => {
            with_state(|s| {
                s.set_error(msg);
            });
            return 0;
        }
    };
    let level_id = if raw_level.trim().is_empty() {
        DEFAULT_LEVEL_ID.to_string()
    } else {
        raw_level.trim().to_string()
    };
    let seed = u64::from(seed_lo) | (u64::from(seed_hi) << 32);
    let stride = u64::from(checkpoint_every.max(1));

    let sim = match build_blueprint_sim(&level_id, seed, stride, 256) {
        Ok(s) => s,
        Err(err) => {
            with_state(|s| {
                s.set_error(&err.to_string());
            });
            return 0;
        }
    };

    with_state(|s| {
        let handle = s.alloc_handle();
        let initial_tick = sim.tick().as_u64();
        let initial_hash = sim.last_hash().to_hex();
        let entity_count = sim.world().entity_count();
        let ww = WasmWorld {
            sim,
            level_id: level_id.clone(),
            seed,
            checkpoint_ticks: vec![initial_tick],
            last_violations: Vec::new(),
            last_events: Vec::new(),
            last_cues: Vec::new(),
            recorded_entries: Vec::new(),
            last_input: None,
            last_applied_knobs: BTreeMap::new(),
        };
        s.worlds.insert(handle, ww);
        s.set_result_json(&json!({
            "handle": handle,
            "level_id": level_id,
            "seed": seed,
            "tick": initial_tick,
            "hash": initial_hash,
            "entity_count": entity_count,
        }));
        handle
    })
}

/// Destroys a simulation world handle.
#[unsafe(no_mangle)]
pub extern "C" fn aetheria_destroy_world(handle: u32) {
    with_state(|s| {
        s.worlds.remove(&handle);
    });
}

/// Advances `handle` by `ticks` fixed timesteps using the supplied quantized input frame.
#[unsafe(no_mangle)]
pub extern "C" fn aetheria_step(
    handle: u32,
    move_x: i32,
    move_y: i32,
    aim_x: i32,
    aim_y: i32,
    buttons: u32,
    ticks: u32,
) -> usize {
    let frame = InputFrame::new(
        0,
        move_x.clamp(-1, 1) as i8,
        move_y.clamp(-1, 1) as i8,
        aim_x.clamp(-32767, 32767) as i16,
        aim_y.clamp(-32767, 32767) as i16,
        (buttons & 0xFFFF) as u16,
    );
    let step_count = ticks.max(1);

    with_state(|s| {
        let Some(ww) = s.worlds.get_mut(&handle) else {
            return s.set_error(&format!("unknown world handle {handle}"));
        };

        let mut all_violations: Vec<InvariantViolation> = Vec::new();
        let mut all_cues: Vec<PresentationCue> = Vec::new();
        let mut events_count = 0usize;
        let mut last_events = Vec::new();

        for _ in 0..step_count {
            let cur_tick = ww.sim.tick();
            if ww.last_input != Some(frame) {
                ww.recorded_entries
                    .push(ReplayInputEntry::from_frame(cur_tick, frame));
                ww.last_input = Some(frame);
            }
            let report = ww.sim.step(&[frame]);
            if ww.sim.ring_buffer().should_checkpoint(report.tick) {
                ww.record_checkpoint_tick(report.tick.as_u64());
            }
            events_count += report.events.len();
            last_events = report.events;
            all_violations.extend(report.violations);
            all_cues.extend(report.presentation_cues);
        }

        ww.last_violations = all_violations.clone();
        ww.last_events = last_events;
        ww.last_cues = all_cues.clone();

        let tick = ww.sim.tick().as_u64();
        let hash = ww.sim.last_hash().to_hex();
        let entity_count = ww.sim.world().entity_count();
        let (player_hp_bp, player_max_hp_bp) = ww.player_hp();
        let checkpoint_ticks = ww.checkpoint_ticks.clone();

        s.set_result_json(&json!({
            "tick": tick,
            "hash": hash,
            "entity_count": entity_count,
            "violations": all_violations,
            "events_count": events_count,
            "presentation_cues": all_cues,
            "checkpoint_ticks": checkpoint_ticks,
            "player_hp_bp": player_hp_bp,
            "player_max_hp_bp": player_max_hp_bp,
        }))
    })
}

/// Rewinds `handle` deterministically to `target_tick` using ring-buffer seek + replay.
#[unsafe(no_mangle)]
pub extern "C" fn aetheria_rewind(handle: u32, target_tick: u32) -> usize {
    with_state(|s| {
        let Some(ww) = s.worlds.get_mut(&handle) else {
            return s.set_error(&format!("unknown world handle {handle}"));
        };
        let target = Tick::new(u64::from(target_tick));
        match ww.sim.rewind(target) {
            Ok(report) => {
                ww.checkpoint_ticks.retain(|&t| t <= report.tick.as_u64());
                ww.recorded_entries
                    .retain(|e| e.tick < report.tick.as_u64());
                ww.last_input = ww.recorded_entries.last().map(|e| e.to_frame());
                ww.last_violations.clear();
                ww.last_cues.clear();
                s.set_result_json(&json!({
                    "tick": report.tick.as_u64(),
                    "hash": report.hash.to_hex(),
                    "restored_from_checkpoint": report.restored_from_checkpoint.as_u64(),
                    "replayed_ticks": report.replayed_ticks,
                }))
            }
            Err(err) => s.set_error(&err.to_string()),
        }
    })
}

/// Emits a Tier-0 semantic JSON digest targeting `max_tokens`.
#[unsafe(no_mangle)]
pub extern "C" fn aetheria_get_digest(handle: u32, max_tokens: u32) -> usize {
    with_state(|s| {
        let Some(ww) = s.worlds.get(&handle) else {
            return s.set_error(&format!("unknown world handle {handle}"));
        };
        let cfg = DigestConfig {
            max_tokens: max_tokens.max(64) as usize,
            ..DigestConfig::default()
        };
        let digest = build_semantic_digest(
            ww.sim.world(),
            ww.sim.last_hash(),
            &ww.last_events,
            &ww.last_violations,
            DigestMode::Full,
            &cfg,
        );
        let val =
            serde_json::to_value(digest).unwrap_or_else(|e| json!({ "error": e.to_string() }));
        s.set_result_json(&val)
    })
}

/// Emits the live backend-agnostic `DrawList` IR as JSON.
#[unsafe(no_mangle)]
pub extern "C" fn aetheria_get_draw_list(handle: u32, layer_mask: u32) -> usize {
    with_state(|s| {
        let Some(ww) = s.worlds.get(&handle) else {
            return s.set_error(&format!("unknown world handle {handle}"));
        };
        let level = ww.sim.project().levels.get(&ww.level_id);
        let draw_list = build_draw_list(
            ww.sim.world(),
            level,
            &ww.last_violations,
            LayerMask(layer_mask),
            None,
        );
        let val =
            serde_json::to_value(draw_list).unwrap_or_else(|e| json!({ "error": e.to_string() }));
        s.set_result_json(&val)
    })
}

/// Emits the world's current weapon and enemy tuning knobs for the Director Console.
#[unsafe(no_mangle)]
pub extern "C" fn aetheria_get_knobs(handle: u32) -> usize {
    with_state(|s| {
        let Some(ww) = s.worlds.get(&handle) else {
            return s.set_error(&format!("unknown world handle {handle}"));
        };
        let val = ww.knobs_json();
        s.set_result_json(&val)
    })
}
