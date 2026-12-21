//! Zero-glue `extern "C"` WebAssembly slice export for Aetheria (`AKA-184` + `AKA-192`).
//!
//! Compiles directly via `cargo build --target wasm32-unknown-unknown --release -p aetheria-wasm`
//! with zero `wasm-bindgen-cli` runtime glue. Supports multiple concurrent world handles
//! (enabling side-by-side Variant A vs Variant B comparison in the Director Console).

use std::alloc::{Layout, alloc, dealloc};
use std::cell::RefCell;
use std::collections::BTreeMap;
use std::ptr;
use std::slice;

use aetheria_blueprint::{
    BENCHMARK_CHECKPOINT_STRIDE, BENCHMARK_LEVEL_ID, BENCHMARK_SEED, build_blueprint_sim,
    canonical_benchmark_input_script,
};
use aetheria_ecs::World;
use aetheria_math::{StateHash, StateHasher, Tick, canonicalize_f32};
use aetheria_perception::{
    DigestConfig, DigestMode, LayerMask, build_draw_list, build_semantic_digest, render_frame,
};
use aetheria_physics::Rapier2dBackend;
use aetheria_script::ScriptRegistry;
use aetheria_sim::{
    HoldMode, InputFrame, InvariantViolation, PresentationCue, ReplayCheckpoint, ReplayInputEntry,
    ReplayLog, SimRunner, SimWorld,
};
use aetheria_spec::CompiledProject;
use aetheria_verify::solve_level_reachability;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

const DEFAULT_LEVEL_ID: &str = "floor_01_hub";
const DEFAULT_PLAYER_DIAMETER: f32 = 12.0;
const MAX_RENDER_DIM: u32 = 2048;

struct WasmWorld {
    sim: SimWorld,
    level_id: String,
    seed: u64,
    checkpoint_ticks: Vec<u64>,
    last_violations: Vec<InvariantViolation>,
    last_events: Vec<aetheria_sim::SimEvent>,
    recorded_entries: Vec<ReplayInputEntry>,
    last_input: Option<InputFrame>,
    last_applied_knobs: BTreeMap<String, Value>,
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

    fn knobs_json(&self) -> Value {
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

#[derive(Default)]
struct RuntimeState {
    next_handle: u32,
    worlds: BTreeMap<u32, WasmWorld>,
    result_buf: Vec<u8>,
    rgba_buf: Vec<u8>,
}

impl RuntimeState {
    fn alloc_handle(&mut self) -> u32 {
        if self.next_handle == 0 {
            self.next_handle = 1;
        }
        let h = self.next_handle;
        self.next_handle = self.next_handle.wrapping_add(1).max(1);
        h
    }

    fn set_result_json(&mut self, value: &Value) -> usize {
        let bytes = serde_json::to_vec(value)
            .unwrap_or_else(|e| format!(r#"{{"error":"json encode failed: {e}"}}"#).into_bytes());
        let len = bytes.len();
        self.result_buf = bytes;
        len
    }

    fn set_error(&mut self, message: &str) -> usize {
        let val = json!({ "error": message });
        self.set_result_json(&val)
    }
}

thread_local! {
    static STATE: RefCell<RuntimeState> = RefCell::new(RuntimeState::default());
}

fn with_state<R>(f: impl FnOnce(&mut RuntimeState) -> R) -> R {
    STATE.with(|cell| {
        let mut guard = cell.borrow_mut();
        f(&mut guard)
    })
}

fn read_utf8_slice(ptr: *const u8, len: usize) -> Result<String, &'static str> {
    if len == 0 {
        return Ok(String::new());
    }
    if ptr.is_null() {
        return Err("null input pointer");
    }
    // SAFETY: Caller supplies a valid guest/host linear-memory range of length `len`.
    let bytes = unsafe { slice::from_raw_parts(ptr, len) };
    std::str::from_utf8(bytes)
        .map(ToOwned::to_owned)
        .map_err(|_| "invalid UTF-8 input")
}

/// Allocates `len` bytes in guest linear memory for passing string/JSON inputs.
#[unsafe(no_mangle)]
pub extern "C" fn aetheria_alloc(len: usize) -> *mut u8 {
    let size = len.max(1);
    let Ok(layout) = Layout::from_size_align(size, 1) else {
        return ptr::null_mut();
    };
    // SAFETY: `layout` has non-zero size and alignment 1.
    unsafe { alloc(layout) }
}

/// Frees a buffer previously allocated by [`aetheria_alloc`].
///
/// # Safety
///
/// `ptr` must be null or a pointer previously returned by [`aetheria_alloc`] with the same `len`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn aetheria_dealloc(ptr: *mut u8, len: usize) {
    if ptr.is_null() {
        return;
    }
    let size = len.max(1);
    if let Ok(layout) = Layout::from_size_align(size, 1) {
        // SAFETY: Matches the layout allocated by `aetheria_alloc`.
        unsafe { dealloc(ptr, layout) };
    }
}

/// Returns a pointer to the most recent UTF-8 JSON result buffer.
#[unsafe(no_mangle)]
pub extern "C" fn aetheria_result_ptr() -> *const u8 {
    with_state(|s| s.result_buf.as_ptr())
}

/// Returns a pointer to the most recent RGBA8 render output buffer.
#[unsafe(no_mangle)]
pub extern "C" fn aetheria_rgba_ptr() -> *const u8 {
    with_state(|s| s.rgba_buf.as_ptr())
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

/// Renders the live world's `DrawList` via CPU `tiny-skia` into the RGBA output buffer.
#[unsafe(no_mangle)]
pub extern "C" fn aetheria_render_rgba(
    handle: u32,
    width: u32,
    height: u32,
    layer_mask: u32,
) -> usize {
    if width == 0 || height == 0 || width > MAX_RENDER_DIM || height > MAX_RENDER_DIM {
        return 0;
    }
    with_state(|s| {
        let Some(ww) = s.worlds.get(&handle) else {
            return 0;
        };
        let level = ww.sim.project().levels.get(&ww.level_id);
        let draw_list = build_draw_list(
            ww.sim.world(),
            level,
            &ww.last_violations,
            LayerMask(layer_mask),
            None,
        );
        match render_frame(&draw_list, width, height) {
            Ok(fb) => {
                let len = fb.rgba.len();
                s.rgba_buf = fb.rgba;
                len
            }
            Err(_) => 0,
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

#[cfg(test)]
mod tests {
    use super::*;

    fn read_result(len: usize) -> Value {
        let text = with_state(|s| {
            String::from_utf8(s.result_buf[..len].to_vec()).expect("valid utf8 result")
        });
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
}
