//! Zero-glue `extern "C"` WebAssembly slice export for Aetheria (`AKA-184` + `AKA-192`).
//!
//! Compiles directly via `cargo build --target wasm32-unknown-unknown --release -p aetheria-wasm`
//! with zero `wasm-bindgen-cli` runtime glue. Supports multiple concurrent world handles
//! (enabling side-by-side Variant A vs Variant B comparison in the Director Console).

use std::alloc::{Layout, alloc, dealloc};
use std::cell::RefCell;
use std::collections::{BTreeMap, VecDeque};
use std::ptr;
use std::slice;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};

use aetheria_blueprint::{
    BENCHMARK_CHECKPOINT_STRIDE, BENCHMARK_LEVEL_ID, BENCHMARK_SEED, build_blueprint_sim,
    canonical_benchmark_input_script,
};
use aetheria_ecs::{EntityId, World};
use aetheria_math::{StateHash, StateHasher, Tick, canonicalize_f32, cos_f32, sin_f32};
use aetheria_net::{NetError, NetTransport, RollbackConfig, RollbackEvent, RollbackSession};
use aetheria_perception::{
    DigestConfig, DigestMode, DrawCmd, DrawLayer, DrawShape, FONT_ADVANCE, FONT_HEIGHT, LayerMask,
    RectF32, Rgba8, build_draw_list, build_semantic_digest, render_frame,
};
use aetheria_physics::Rapier2dBackend;
use aetheria_script::{
    DEFAULT_FUEL_PER_TICK, DEFAULT_MAX_CUES_PER_TICK, DEFAULT_MAX_EVENT_BYTES,
    DEFAULT_MAX_EVENTS_PER_TICK, DEFAULT_MAX_LINEAR_MEMORY_BYTES, DEFAULT_MAX_PATCHES_PER_TICK,
    DEFAULT_MAX_QUERY_RESULTS, DEFAULT_MAX_UI_SIGNALS_PER_TICK, ScriptCapability, ScriptRegistry,
};
use aetheria_sim::{
    HoldMode, InputFrame, InvariantViolation, PresentationCue, Profiler, ReplayCheckpoint,
    ReplayInputEntry, ReplayLog, SimRunner, SimWorld,
};
use aetheria_spec::CompiledProject;
use aetheria_verify::solve_level_reachability;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

const DEFAULT_LEVEL_ID: &str = "floor_01_hub";
const DEFAULT_PLAYER_DIAMETER: f32 = 12.0;
const MAX_RENDER_DIM: u32 = 2048;
/// Matches `viewer/src/engine/webrtcTransport.ts` `DEFAULT_MAX_PACKET_BYTES`.
const DEFAULT_MAX_PACKET_BYTES: usize = 1200;
/// Matches `viewer/src/engine/webrtcTransport.ts` `DEFAULT_MAX_RECV_QUEUE`.
const DEFAULT_MAX_RECV_QUEUE: usize = 1024;
const DEFAULT_MAX_SEND_QUEUE: usize = 1024;

#[derive(Default)]
struct QueueTransportState {
    recv_queue: VecDeque<(u8, Vec<u8>)>,
    send_queue: VecDeque<(u8, Vec<u8>)>,
    rtt_ms: BTreeMap<u8, u32>,
    dropped_recv_overflow: u64,
    dropped_send_overflow: u64,
}

/// Minimal in-memory [`NetTransport`] bridge between `aetheria_net::RollbackSession`
/// and the browser `WebRtcTransport` (`viewer/src/engine/webrtcTransport.ts`).
#[derive(Clone, Default)]
struct QueueTransport {
    num_players: u8,
    inner: Arc<Mutex<QueueTransportState>>,
}

impl QueueTransport {
    fn new(num_players: u8) -> Self {
        Self {
            num_players,
            inner: Arc::new(Mutex::new(QueueTransportState::default())),
        }
    }

    fn push_recv(&self, from_peer: u8, packet: Vec<u8>) -> Result<usize, NetError> {
        if from_peer >= self.num_players {
            return Err(NetError::InvalidPeer {
                peer_id: from_peer,
                num_players: self.num_players,
            });
        }
        let mut guard = self
            .inner
            .lock()
            .map_err(|_| NetError::Transport("QueueTransport mutex poisoned".to_string()))?;
        if guard.recv_queue.len() >= DEFAULT_MAX_RECV_QUEUE {
            guard.recv_queue.pop_front();
            guard.dropped_recv_overflow = guard.dropped_recv_overflow.saturating_add(1);
        }
        guard.recv_queue.push_back((from_peer, packet));
        Ok(guard.recv_queue.len())
    }

    fn drain_send(&self) -> (Vec<(u8, Vec<u8>)>, u64) {
        self.inner.lock().map_or_else(
            |_| (Vec::new(), 0),
            |mut guard| {
                let packets = guard.send_queue.drain(..).collect();
                (packets, guard.dropped_send_overflow)
            },
        )
    }

    fn outbound_len(&self) -> usize {
        self.inner.lock().map_or(0, |guard| guard.send_queue.len())
    }
}

impl NetTransport for QueueTransport {
    fn send(&mut self, peer_id: u8, packet: &[u8]) -> Result<(), NetError> {
        if peer_id >= self.num_players {
            return Err(NetError::InvalidPeer {
                peer_id,
                num_players: self.num_players,
            });
        }
        let mut guard = self
            .inner
            .lock()
            .map_err(|_| NetError::Transport("QueueTransport mutex poisoned".to_string()))?;
        if guard.send_queue.len() >= DEFAULT_MAX_SEND_QUEUE {
            guard.send_queue.pop_front();
            guard.dropped_send_overflow = guard.dropped_send_overflow.saturating_add(1);
        }
        guard.send_queue.push_back((peer_id, packet.to_vec()));
        Ok(())
    }

    fn poll_recv(&mut self) -> Vec<(u8, Vec<u8>)> {
        self.inner.lock().map_or_else(
            |_| Vec::new(),
            |mut guard| guard.recv_queue.drain(..).collect(),
        )
    }

    fn estimated_rtt_ms(&self, peer_id: u8) -> u32 {
        self.inner
            .lock()
            .map_or(0, |guard| guard.rtt_ms.get(&peer_id).copied().unwrap_or(0))
    }
}

struct WasmNetSession {
    session: RollbackSession<SimWorld, QueueTransport>,
    transport: QueueTransport,
    pending_events: Vec<RollbackEvent>,
}

impl WasmNetSession {
    fn record_events(&mut self, events: Vec<RollbackEvent>) {
        if let Some(profiler) = self.session.sim_mut().profiler_mut()
            && profiler.is_enabled()
        {
            for ev in &events {
                if let RollbackEvent::RollbackExecuted {
                    from_tick, depth, ..
                } = ev
                {
                    let start_us = profiler.now_us();
                    let end_us = profiler.now_us();
                    profiler.record_rollback_depth(Tick::new(*from_tick), *depth, start_us, end_us);
                }
            }
        }
        self.pending_events.extend(events);
    }
}

struct WasmWorld {
    sim: SimWorld,
    level_id: String,
    seed: u64,
    checkpoint_ticks: Vec<u64>,
    last_violations: Vec<InvariantViolation>,
    last_events: Vec<aetheria_sim::SimEvent>,
    last_cues: Vec<PresentationCue>,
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
    net_sessions: BTreeMap<u32, WasmNetSession>,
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

    fn set_result_bytes(&mut self, bytes: Vec<u8>) -> usize {
        let len = bytes.len();
        self.result_buf = bytes;
        len
    }

    fn set_result_json(&mut self, value: &Value) -> usize {
        let bytes = serde_json::to_vec(value)
            .unwrap_or_else(|e| format!(r#"{{"error":"json encode failed: {e}"}}"#).into_bytes());
        self.set_result_bytes(bytes)
    }

    fn set_error(&mut self, message: &str) -> usize {
        let val = json!({ "error": message });
        self.set_result_json(&val)
    }

    fn sim_mut_for_handle(&mut self, handle: u32) -> Option<&mut SimWorld> {
        if let Some(ww) = self.worlds.get_mut(&handle) {
            return Some(&mut ww.sim);
        }
        self.net_sessions
            .get_mut(&handle)
            .map(|ns| ns.session.sim_mut())
    }

    fn sim_for_handle(&self, handle: u32) -> Option<&SimWorld> {
        if let Some(ww) = self.worlds.get(&handle) {
            return Some(&ww.sim);
        }
        self.net_sessions.get(&handle).map(|ns| ns.session.sim())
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

fn read_bytes_slice(ptr: *const u8, len: usize) -> Result<Vec<u8>, &'static str> {
    if len == 0 {
        return Ok(Vec::new());
    }
    if ptr.is_null() {
        return Err("null input pointer");
    }
    // SAFETY: Caller supplies a valid guest/host linear-memory range of length `len`.
    let bytes = unsafe { slice::from_raw_parts(ptr, len) };
    Ok(bytes.to_vec())
}

fn read_utf8_slice(ptr: *const u8, len: usize) -> Result<String, &'static str> {
    let bytes = read_bytes_slice(ptr, len)?;
    String::from_utf8(bytes).map_err(|_| "invalid UTF-8 input")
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

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
struct IntRect {
    x: i32,
    y: i32,
    w: i32,
    h: i32,
}

impl IntRect {
    const fn right(self) -> i32 {
        self.x.saturating_add(self.w)
    }

    const fn bottom(self) -> i32 {
        self.y.saturating_add(self.h)
    }

    const fn is_non_empty(self) -> bool {
        self.w > 0 && self.h > 0
    }

    const fn is_contained_in(self, outer: Self) -> bool {
        self.x >= outer.x
            && self.y >= outer.y
            && self.right() <= outer.right()
            && self.bottom() <= outer.bottom()
    }

    fn intersect(self, other: Self) -> Option<Self> {
        let x0 = self.x.max(other.x);
        let y0 = self.y.max(other.y);
        let x1 = self.right().min(other.right());
        let y1 = self.bottom().min(other.bottom());
        if x1 > x0 && y1 > y0 {
            Some(Self {
                x: x0,
                y: y0,
                w: x1 - x0,
                h: y1 - y0,
            })
        } else {
            None
        }
    }

    fn overlaps(self, other: Self) -> bool {
        self.intersect(other).is_some()
    }
}

fn rect_union_area(rects: &[IntRect]) -> u64 {
    if rects.is_empty() {
        return 0;
    }
    let mut xs = Vec::with_capacity(rects.len().saturating_mul(2));
    for r in rects {
        if r.is_non_empty() {
            xs.push(r.x);
            xs.push(r.right());
        }
    }
    xs.sort_unstable();
    xs.dedup();

    let mut total: u64 = 0;
    let mut y_intervals: Vec<(i32, i32)> = Vec::new();
    for pair in xs.windows(2) {
        let (x0, x1) = (pair[0], pair[1]);
        if x1 <= x0 {
            continue;
        }
        y_intervals.clear();
        for r in rects {
            if r.x <= x0 && r.right() >= x1 && r.h > 0 {
                y_intervals.push((r.y, r.bottom()));
            }
        }
        if y_intervals.is_empty() {
            continue;
        }
        y_intervals.sort_unstable();
        let mut covered_y: u64 = 0;
        let (mut cur_start, mut cur_end) = y_intervals[0];
        for &(sy, ey) in &y_intervals[1..] {
            if sy <= cur_end {
                cur_end = cur_end.max(ey);
            } else {
                covered_y = covered_y.saturating_add((cur_end - cur_start) as u64);
                cur_start = sy;
                cur_end = ey;
            }
        }
        covered_y = covered_y.saturating_add((cur_end - cur_start) as u64);
        total = total.saturating_add(((x1 - x0) as u64).saturating_mul(covered_y));
    }
    total
}

fn default_true() -> bool {
    true
}

fn default_screen_id() -> String {
    "hud".to_string()
}

fn default_center_zone_pct() -> u8 {
    50
}

fn default_max_center_occlusion_pct() -> f32 {
    15.0
}

#[derive(Debug, Default, Deserialize)]
struct UiNavInput {
    up: Option<String>,
    down: Option<String>,
    left: Option<String>,
    right: Option<String>,
}

#[derive(Debug, Deserialize)]
struct UiWidgetInput {
    id: String,
    kind: String,
    x: i32,
    y: i32,
    w: i32,
    h: i32,
    #[serde(default = "default_true")]
    visible: bool,
    #[serde(default = "default_true")]
    enabled: bool,
    text: Option<String>,
    font_size_px: Option<u32>,
    nav: Option<UiNavInput>,
}

#[derive(Debug, Deserialize)]
struct UiScreenValidateInput {
    #[serde(default = "default_screen_id")]
    screen_id: String,
    viewport_w: u32,
    viewport_h: u32,
    #[serde(default)]
    safe_margin_px: i32,
    #[serde(default = "default_center_zone_pct")]
    center_zone_pct: u8,
    #[serde(default = "default_max_center_occlusion_pct")]
    max_center_occlusion_pct: f32,
    #[serde(default)]
    widgets: Vec<UiWidgetInput>,
}

/// Validates a declarative UI screen layout JSON payload deterministically (zero sim mutation).
#[unsafe(no_mangle)]
pub extern "C" fn aetheria_ui_validate_json(json_ptr: *const u8, json_len: usize) -> usize {
    let raw = match read_utf8_slice(json_ptr, json_len) {
        Ok(s) => s,
        Err(msg) => return with_state(|s| s.set_error(msg)),
    };
    let input: UiScreenValidateInput = match serde_json::from_str(&raw) {
        Ok(v) => v,
        Err(err) => {
            return with_state(|s| s.set_error(&format!("invalid UI validation JSON: {err}")));
        }
    };

    let viewport = IntRect {
        x: 0,
        y: 0,
        w: input.viewport_w as i32,
        h: input.viewport_h as i32,
    };
    let margin = input.safe_margin_px.max(0);
    let safe_rect = IntRect {
        x: margin,
        y: margin,
        w: viewport.w.saturating_sub(margin.saturating_mul(2)).max(0),
        h: viewport.h.saturating_sub(margin.saturating_mul(2)).max(0),
    };

    let mut seen_ids = std::collections::BTreeSet::new();
    let mut diagnostics: Vec<Value> = Vec::new();
    let mut out_of_bounds_widgets: Vec<String> = Vec::new();
    let mut clipped_text_widgets: Vec<String> = Vec::new();
    let mut overlapping_button_pairs: Vec<[String; 2]> = Vec::new();
    let mut has_error = false;

    for w in &input.widgets {
        if !seen_ids.insert(w.id.as_str()) {
            has_error = true;
            diagnostics.push(json!({
                "severity": "error",
                "code": "duplicate_widget_id",
                "widget_id": w.id,
                "message": format!("duplicate widget id `{}`", w.id),
            }));
        }
    }

    for w in &input.widgets {
        let rect = IntRect {
            x: w.x,
            y: w.y,
            w: w.w,
            h: w.h,
        };
        if let Some(nav) = &w.nav {
            for (dir, target) in [
                ("up", nav.up.as_deref()),
                ("down", nav.down.as_deref()),
                ("left", nav.left.as_deref()),
                ("right", nav.right.as_deref()),
            ] {
                if let Some(tid) = target
                    && !seen_ids.contains(tid)
                {
                    has_error = true;
                    diagnostics.push(json!({
                        "severity": "error",
                        "code": "invalid_nav_target",
                        "widget_id": w.id,
                        "message": format!("widget `{}` nav.{dir} references missing target `{tid}`", w.id),
                    }));
                }
            }
        }
        if !w.visible {
            continue;
        }
        if w.w <= 0 || w.h <= 0 {
            has_error = true;
            diagnostics.push(json!({
                "severity": "error",
                "code": "invalid_size",
                "widget_id": w.id,
                "message": format!("widget `{}` has non-positive size {}x{}", w.id, w.w, w.h),
            }));
        }
        if !rect.is_contained_in(viewport) {
            has_error = true;
            out_of_bounds_widgets.push(w.id.clone());
            diagnostics.push(json!({
                "severity": "error",
                "code": "out_of_bounds",
                "widget_id": w.id,
                "message": format!("widget `{}` extends outside viewport {}x{}", w.id, viewport.w, viewport.h),
            }));
        } else if margin > 0 && !rect.is_contained_in(safe_rect) {
            diagnostics.push(json!({
                "severity": "warning",
                "code": "outside_safe_margin",
                "widget_id": w.id,
                "message": format!("widget `{}` violates safe_margin_px={margin}", w.id),
            }));
        }

        if let Some(text) = w.text.as_deref()
            && !text.is_empty()
        {
            let font_px = w.font_size_px.unwrap_or(7).max(1);
            let chars = text.chars().count() as u32;
            let text_w = (chars.saturating_mul(FONT_ADVANCE).saturating_mul(font_px)) / FONT_HEIGHT;
            let text_h = font_px;
            if (text_w as i32) > w.w || (text_h as i32) > w.h {
                clipped_text_widgets.push(w.id.clone());
                diagnostics.push(json!({
                    "severity": "warning",
                    "code": "clipped_text",
                    "widget_id": w.id,
                    "message": format!("widget `{}` text ({text_w}x{text_h}px) clips inside {}x{}px", w.id, w.w, w.h),
                }));
            }
        }
    }

    let buttons: Vec<(&str, IntRect)> = input
        .widgets
        .iter()
        .filter(|w| w.kind == "button" && w.visible && w.enabled)
        .map(|w| {
            (
                w.id.as_str(),
                IntRect {
                    x: w.x,
                    y: w.y,
                    w: w.w,
                    h: w.h,
                },
            )
        })
        .collect();
    for i in 0..buttons.len() {
        for j in (i + 1)..buttons.len() {
            if buttons[i].1.overlaps(buttons[j].1) {
                has_error = true;
                let a = buttons[i].0.to_string();
                let b = buttons[j].0.to_string();
                diagnostics.push(json!({
                    "severity": "error",
                    "code": "overlapping_buttons",
                    "widget_id": a,
                    "message": format!("interactive buttons `{}` and `{}` overlap", buttons[i].0, buttons[j].0),
                }));
                overlapping_button_pairs.push([a, b]);
            }
        }
    }

    let pct = u32::from(input.center_zone_pct.clamp(1, 100));
    let cz_w = (input.viewport_w.saturating_mul(pct) / 100) as i32;
    let cz_h = (input.viewport_h.saturating_mul(pct) / 100) as i32;
    let center_safe_zone = IntRect {
        x: (viewport.w.saturating_sub(cz_w)) / 2,
        y: (viewport.h.saturating_sub(cz_h)) / 2,
        w: cz_w,
        h: cz_h,
    };
    let clipped_rects: Vec<IntRect> = input
        .widgets
        .iter()
        .filter(|w| w.visible && w.w > 0 && w.h > 0)
        .filter_map(|w| {
            IntRect {
                x: w.x,
                y: w.y,
                w: w.w,
                h: w.h,
            }
            .intersect(center_safe_zone)
        })
        .collect();
    let covered_area = rect_union_area(&clipped_rects);
    let safe_area = (center_safe_zone.w.max(0) as u64) * (center_safe_zone.h.max(0) as u64);
    let center_occlusion_pct = if safe_area == 0 {
        0.0
    } else {
        canonicalize_f32(((covered_area as f64 / safe_area as f64) * 100.0) as f32)
    };
    if center_occlusion_pct > input.max_center_occlusion_pct {
        diagnostics.push(json!({
            "severity": "warning",
            "code": "center_occlusion_exceeded",
            "message": format!(
                "center safe zone occlusion {center_occlusion_pct:.2}% exceeds {:.2}%",
                input.max_center_occlusion_pct
            ),
        }));
    }

    out_of_bounds_widgets.sort();
    out_of_bounds_widgets.dedup();
    clipped_text_widgets.sort();
    clipped_text_widgets.dedup();

    let report = json!({
        "ok": !has_error,
        "screen_id": input.screen_id,
        "center_occlusion_pct": center_occlusion_pct,
        "center_safe_zone": {
            "x": center_safe_zone.x,
            "y": center_safe_zone.y,
            "w": center_safe_zone.w,
            "h": center_safe_zone.h,
        },
        "out_of_bounds_widgets": out_of_bounds_widgets,
        "clipped_text_widgets": clipped_text_widgets,
        "overlapping_button_pairs": overlapping_button_pairs,
        "diagnostics": diagnostics,
    });
    with_state(|s| s.set_result_json(&report))
}

fn default_master_gain() -> f32 {
    1.0
}
fn default_bgm_gain() -> f32 {
    0.7
}
fn default_sfx_gain() -> f32 {
    0.9
}
fn default_ui_gain() -> f32 {
    0.8
}
fn default_unit_gain() -> f32 {
    1.0
}
fn default_max_voices() -> u32 {
    4
}

#[derive(Debug, Deserialize)]
struct AudioBusesInput {
    #[serde(default = "default_master_gain")]
    master_gain: f32,
    #[serde(default = "default_bgm_gain")]
    bgm_gain: f32,
    #[serde(default = "default_sfx_gain")]
    sfx_gain: f32,
    #[serde(default = "default_ui_gain")]
    ui_gain: f32,
}

impl Default for AudioBusesInput {
    fn default() -> Self {
        Self {
            master_gain: default_master_gain(),
            bgm_gain: default_bgm_gain(),
            sfx_gain: default_sfx_gain(),
            ui_gain: default_ui_gain(),
        }
    }
}

#[derive(Debug, Deserialize)]
struct AudioCueInput {
    asset: String,
    #[serde(default = "default_unit_gain")]
    gain: f32,
    #[serde(default)]
    pitch_jitter: f32,
    #[serde(default = "default_max_voices")]
    max_voices: u32,
    #[serde(default)]
    spatial_falloff_radius: f32,
}

#[derive(Debug, Deserialize)]
struct AudioBgmInput {
    asset: String,
    #[serde(default = "default_bgm_gain")]
    gain: f32,
}

#[derive(Debug, Default, Deserialize)]
struct AudioTableInput {
    #[serde(default)]
    buses: AudioBusesInput,
    #[serde(default)]
    cue: BTreeMap<String, AudioCueInput>,
    #[serde(default)]
    bgm: BTreeMap<String, AudioBgmInput>,
}

fn check_audio_gain(label: &str, gain: f32, diags: &mut Vec<Value>, has_error: &mut bool) {
    if !gain.is_finite() || !(0.0..=2.0).contains(&gain) {
        *has_error = true;
        diags.push(json!({
            "severity": "error",
            "code": "invalid_audio_gain",
            "message": format!("{label} `{gain}` must be finite and in [0.0, 2.0]"),
        }));
    } else if gain > 1.0 {
        diags.push(json!({
            "severity": "warning",
            "code": "audio_gain_above_unity",
            "message": format!("{label} `{gain}` exceeds 1.0 and may clip"),
        }));
    }
}

/// Validates a `tables/audio.toml`-shaped JSON table deterministically (zero sim mutation).
#[unsafe(no_mangle)]
pub extern "C" fn aetheria_audio_inspect_json(json_ptr: *const u8, json_len: usize) -> usize {
    let raw = match read_utf8_slice(json_ptr, json_len) {
        Ok(s) => s,
        Err(msg) => return with_state(|s| s.set_error(msg)),
    };
    let table: AudioTableInput = match serde_json::from_str(&raw) {
        Ok(v) => v,
        Err(err) => {
            return with_state(|s| s.set_error(&format!("invalid audio table JSON: {err}")));
        }
    };

    let mut diags = Vec::new();
    let mut has_error = false;
    check_audio_gain(
        "buses.master_gain",
        table.buses.master_gain,
        &mut diags,
        &mut has_error,
    );
    check_audio_gain(
        "buses.bgm_gain",
        table.buses.bgm_gain,
        &mut diags,
        &mut has_error,
    );
    check_audio_gain(
        "buses.sfx_gain",
        table.buses.sfx_gain,
        &mut diags,
        &mut has_error,
    );
    check_audio_gain(
        "buses.ui_gain",
        table.buses.ui_gain,
        &mut diags,
        &mut has_error,
    );

    for (id, cue) in &table.cue {
        if id.trim().is_empty() || cue.asset.trim().is_empty() {
            has_error = true;
            diags.push(json!({
                "severity": "error",
                "code": "empty_audio_asset_ref",
                "message": format!("cue `{id}` must have non-empty id and asset"),
            }));
        }
        check_audio_gain(
            &format!("cue.{id}.gain"),
            cue.gain,
            &mut diags,
            &mut has_error,
        );
        if !cue.pitch_jitter.is_finite() || cue.pitch_jitter < 0.0 || cue.pitch_jitter >= 1.0 {
            has_error = true;
            diags.push(json!({
                "severity": "error",
                "code": "invalid_pitch_jitter",
                "message": format!("cue `{id}` pitch_jitter `{}` must be in [0.0, 1.0)", cue.pitch_jitter),
            }));
        } else if cue.pitch_jitter > 0.5 {
            diags.push(json!({
                "severity": "warning",
                "code": "extreme_pitch_jitter",
                "message": format!("cue `{id}` pitch_jitter `{}` exceeds 0.5", cue.pitch_jitter),
            }));
        }
        if cue.max_voices == 0 {
            has_error = true;
            diags.push(json!({
                "severity": "error",
                "code": "invalid_max_voices",
                "message": format!("cue `{id}` max_voices must be >= 1"),
            }));
        }
        if !cue.spatial_falloff_radius.is_finite() || cue.spatial_falloff_radius < 0.0 {
            has_error = true;
            diags.push(json!({
                "severity": "error",
                "code": "invalid_spatial_falloff",
                "message": format!("cue `{id}` spatial_falloff_radius must be finite and >= 0"),
            }));
        }
    }

    for (id, track) in &table.bgm {
        if id.trim().is_empty() || track.asset.trim().is_empty() {
            has_error = true;
            diags.push(json!({
                "severity": "error",
                "code": "empty_audio_asset_ref",
                "message": format!("bgm `{id}` must have non-empty id and asset"),
            }));
        }
        check_audio_gain(
            &format!("bgm.{id}.gain"),
            track.gain,
            &mut diags,
            &mut has_error,
        );
    }

    let report = json!({
        "ok": !has_error,
        "cue_count": table.cue.len(),
        "bgm_count": table.bgm.len(),
        "bus_gains": {
            "master": canonicalize_f32(table.buses.master_gain),
            "bgm": canonicalize_f32(table.buses.bgm_gain),
            "sfx": canonicalize_f32(table.buses.sfx_gain),
            "ui": canonicalize_f32(table.buses.ui_gain),
        },
        "diagnostics": diags,
    });
    with_state(|s| s.set_result_json(&report))
}

#[derive(Debug, Deserialize)]
struct HudPrimitiveInput {
    kind: String,
    x: f32,
    y: f32,
    w: f32,
    h: f32,
    fill_rgba: Option<[u8; 4]>,
    fg_rgba: Option<[u8; 4]>,
    ratio: Option<f32>,
    text: Option<String>,
}

#[derive(Debug, Deserialize)]
struct HudOverlayInput {
    viewport_w: f32,
    viewport_h: f32,
    #[serde(default)]
    primitives: Vec<HudPrimitiveInput>,
}

/// Renders the live world's `DrawList` plus an optional declarative HUD overlay into the RGBA buffer.
#[unsafe(no_mangle)]
pub extern "C" fn aetheria_render_hud_frame(
    handle: u32,
    width: u32,
    height: u32,
    layer_mask: u32,
    hud_ptr: *const u8,
    hud_len: usize,
) -> usize {
    if width == 0 || height == 0 || width > MAX_RENDER_DIM || height > MAX_RENDER_DIM {
        return 0;
    }
    let overlay: Option<HudOverlayInput> = if hud_len == 0 {
        None
    } else {
        let Ok(raw) = read_utf8_slice(hud_ptr, hud_len) else {
            return 0;
        };
        serde_json::from_str(&raw).ok()
    };

    with_state(|s| {
        let Some(ww) = s.worlds.get(&handle) else {
            return 0;
        };
        let level = ww.sim.project().levels.get(&ww.level_id);
        let mut draw_list = build_draw_list(
            ww.sim.world(),
            level,
            &ww.last_violations,
            LayerMask(layer_mask),
            None,
        );

        if let Some(hud) = overlay
            && hud.viewport_w > 0.0
            && hud.viewport_h > 0.0
        {
            let bx = draw_list.viewport.x;
            let by = draw_list.viewport.y;
            let sx = draw_list.viewport.w / hud.viewport_w;
            let sy = draw_list.viewport.h / hud.viewport_h;
            let mut next_seq = draw_list
                .commands
                .last()
                .map_or(1, |c| c.seq.saturating_add(1));

            for p in hud.primitives {
                let rect = RectF32::new(bx + p.x * sx, by + p.y * sy, p.w * sx, p.h * sy);
                match p.kind.as_str() {
                    "panel" => {
                        let [r, g, b, a] = p.fill_rgba.unwrap_or([15, 23, 42, 210]);
                        draw_list.commands.push(DrawCmd {
                            layer: DrawLayer::Ids,
                            z_order: 100,
                            entity_id: None,
                            seq: next_seq,
                            shape: DrawShape::FillRect {
                                rect,
                                color: Rgba8::new(r, g, b, a),
                            },
                        });
                        next_seq = next_seq.saturating_add(1);
                    }
                    "bar" => {
                        let [br, bg, bb, ba] = p.fill_rgba.unwrap_or([30, 41, 59, 255]);
                        draw_list.commands.push(DrawCmd {
                            layer: DrawLayer::Ids,
                            z_order: 101,
                            entity_id: None,
                            seq: next_seq,
                            shape: DrawShape::FillRect {
                                rect,
                                color: Rgba8::new(br, bg, bb, ba),
                            },
                        });
                        next_seq = next_seq.saturating_add(1);
                        let ratio = p.ratio.unwrap_or(1.0).clamp(0.0, 1.0);
                        if ratio > 0.0 {
                            let [fr, fg, fb, fa] = p.fg_rgba.unwrap_or([239, 68, 68, 255]);
                            draw_list.commands.push(DrawCmd {
                                layer: DrawLayer::Ids,
                                z_order: 102,
                                entity_id: None,
                                seq: next_seq,
                                shape: DrawShape::FillRect {
                                    rect: RectF32::new(rect.x, rect.y, rect.w * ratio, rect.h),
                                    color: Rgba8::new(fr, fg, fb, fa),
                                },
                            });
                            next_seq = next_seq.saturating_add(1);
                        }
                    }
                    "label" => {
                        if let Some(text) = p.text {
                            let [fr, fg, fb, fa] = p.fg_rgba.unwrap_or([226, 232, 240, 255]);
                            draw_list.commands.push(DrawCmd {
                                layer: DrawLayer::Ids,
                                z_order: 103,
                                entity_id: None,
                                seq: next_seq,
                                shape: DrawShape::Label {
                                    x: rect.x,
                                    y: rect.y,
                                    text,
                                    color: Rgba8::new(fr, fg, fb, fa),
                                    bg: None,
                                },
                            });
                            next_seq = next_seq.saturating_add(1);
                        }
                    }
                    _ => {}
                }
            }
        }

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

fn default_max_event_bytes() -> usize {
    DEFAULT_MAX_EVENT_BYTES
}

fn default_max_query_results() -> u32 {
    DEFAULT_MAX_QUERY_RESULTS
}

#[derive(Debug, Deserialize)]
struct ScriptEntityIdInput {
    index: u32,
    #[serde(rename = "gen")]
    generation: u32,
}

#[derive(Debug, Deserialize)]
struct ScriptIntentCandidateInput {
    kind: String,
    #[serde(default)]
    script_priority: i32,
    invocation_order: Option<u32>,
    entity_id: Option<ScriptEntityIdInput>,
    #[serde(default)]
    floats: BTreeMap<String, Value>,
    payload_json: Option<String>,
    max_results: Option<u32>,
    level_id: Option<String>,
}

#[derive(Debug, Deserialize)]
struct ScriptIntentValidateInput {
    #[serde(default)]
    capabilities: Vec<String>,
    #[serde(default = "default_max_event_bytes")]
    max_event_bytes: usize,
    #[serde(default = "default_max_query_results")]
    max_query_results: u32,
    #[serde(default)]
    intents: Vec<ScriptIntentCandidateInput>,
}

fn required_capability_for_intent_kind(kind: &str) -> Option<ScriptCapability> {
    match kind {
        "get_pos" | "get_hp_bp" | "get_input" | "get_component_json" | "query_radius"
        | "query_aabb" | "query_tag" => Some(ScriptCapability::ReadWorld),
        "patch_component_json" => Some(ScriptCapability::MutateWorld),
        "apply_impulse" => Some(ScriptCapability::ApplyImpulse),
        "spawn_prefab" => Some(ScriptCapability::SpawnPrefab),
        "despawn" => Some(ScriptCapability::Despawn),
        "request_level_transition" => Some(ScriptCapability::LevelFlow),
        "emit_event" => Some(ScriptCapability::EmitEvent),
        "emit_cue" | "emit_cue_at" => Some(ScriptCapability::EmitCue),
        "emit_ui_signal" => Some(ScriptCapability::EmitUiSignal),
        "rng_next_u32" => Some(ScriptCapability::Rng),
        _ => None,
    }
}

fn parse_intent_f32(val: &Value) -> Result<f32, &'static str> {
    match val {
        Value::Number(num) => num
            .as_f64()
            .map(|v| v as f32)
            .ok_or("number is not representable as f32"),
        Value::String(s) => match s.as_str() {
            "NaN" | "nan" => Ok(f32::NAN),
            "Infinity" | "+Infinity" | "inf" | "+inf" => Ok(f32::INFINITY),
            "-Infinity" | "-inf" => Ok(f32::NEG_INFINITY),
            other => other.parse::<f32>().map_err(|_| "invalid float string"),
        },
        _ => Err("expected number or float literal string"),
    }
}

/// Emits the canonical `aetheria:sim@0.2.0` script capability allowlist and host limits JSON.
#[unsafe(no_mangle)]
pub extern "C" fn aetheria_script_capabilities_json() -> usize {
    let report = json!({
        "wit_package": "aetheria:sim@0.2.0",
        "host_module": "aetheria_host",
        "capabilities": [
            ScriptCapability::ReadWorld.as_str(),
            ScriptCapability::MutateWorld.as_str(),
            ScriptCapability::ApplyImpulse.as_str(),
            ScriptCapability::SpawnPrefab.as_str(),
            ScriptCapability::Despawn.as_str(),
            ScriptCapability::LevelFlow.as_str(),
            ScriptCapability::EmitEvent.as_str(),
            ScriptCapability::EmitCue.as_str(),
            ScriptCapability::EmitUiSignal.as_str(),
            ScriptCapability::Rng.as_str(),
        ],
        "aliases": {
            "spawn": ScriptCapability::SpawnPrefab.as_str(),
            "cues": ScriptCapability::EmitCue.as_str(),
            "ui_signals": ScriptCapability::EmitUiSignal.as_str(),
        },
        "limits": {
            "max_query_results": DEFAULT_MAX_QUERY_RESULTS,
            "max_event_bytes": DEFAULT_MAX_EVENT_BYTES,
            "max_events_per_tick": DEFAULT_MAX_EVENTS_PER_TICK,
            "max_cues_per_tick": DEFAULT_MAX_CUES_PER_TICK,
            "max_ui_signals_per_tick": DEFAULT_MAX_UI_SIGNALS_PER_TICK,
            "max_patches_per_tick": DEFAULT_MAX_PATCHES_PER_TICK,
            "default_fuel_per_tick": DEFAULT_FUEL_PER_TICK,
            "max_linear_memory_bytes": DEFAULT_MAX_LINEAR_MEMORY_BYTES,
        },
        "intent_sort_key": [
            "script_priority",
            "invocation_order",
            "entity_id.index",
            "entity_id.gen",
        ],
    });
    with_state(|s| s.set_result_json(&report))
}

/// Validates a batch of script intents against ADR-0010 §3 capabilities, finite-float
/// canonicalization, bounded caps, and canonical `(script_priority, invocation_order, EntityId)`
/// sorting without mutating simulation state.
#[unsafe(no_mangle)]
pub extern "C" fn aetheria_script_validate_intent_json(
    json_ptr: *const u8,
    json_len: usize,
) -> usize {
    let raw = match read_utf8_slice(json_ptr, json_len) {
        Ok(s) => s,
        Err(msg) => return with_state(|s| s.set_error(msg)),
    };
    let input: ScriptIntentValidateInput = match serde_json::from_str(&raw) {
        Ok(v) => v,
        Err(err) => {
            return with_state(|s| {
                s.set_error(&format!("invalid script intent validation JSON: {err}"))
            });
        }
    };

    let effective_max_query = input.max_query_results.min(DEFAULT_MAX_QUERY_RESULTS);
    let effective_max_event_bytes = if input.max_event_bytes == 0 {
        DEFAULT_MAX_EVENT_BYTES
    } else {
        input.max_event_bytes.min(DEFAULT_MAX_EVENT_BYTES)
    };

    let mut allowed = std::collections::BTreeSet::new();
    let mut diagnostics: Vec<Value> = Vec::new();
    let mut error_codes: Vec<String> = Vec::new();
    let mut push_error = |code: &str, diag: Value| {
        if !error_codes.iter().any(|c| c == code) {
            error_codes.push(code.to_string());
        }
        diagnostics.push(diag);
    };

    for cap_name in &input.capabilities {
        if let Some(cap) = ScriptCapability::parse(cap_name) {
            allowed.insert(cap);
        } else {
            push_error(
                "ERR_INVALID_SCRIPT",
                json!({
                    "severity": "error",
                    "code": "ERR_INVALID_SCRIPT",
                    "capability": cap_name,
                    "message": format!("unknown script capability `{cap_name}`"),
                }),
            );
        }
    }

    let mut accepted: Vec<((i32, u32, EntityId), Value)> = Vec::new();

    for (idx, item) in input.intents.iter().enumerate() {
        let mut item_ok = true;
        let invocation_order = item.invocation_order.unwrap_or(idx as u32);
        let entity_id = item
            .entity_id
            .as_ref()
            .map_or(EntityId::INVALID, |e| EntityId::new(e.index, e.generation));

        match required_capability_for_intent_kind(&item.kind) {
            Some(req_cap) => {
                if !allowed.contains(&req_cap) {
                    item_ok = false;
                    push_error(
                        "ERR_CAPABILITY_DENIED",
                        json!({
                            "severity": "error",
                            "code": "ERR_CAPABILITY_DENIED",
                            "index": idx,
                            "capability": req_cap.as_str(),
                            "message": format!(
                                "ERR_CAPABILITY_DENIED: intent `{}` requires capability `{}`",
                                item.kind,
                                req_cap.as_str()
                            ),
                        }),
                    );
                }
            }
            None => {
                item_ok = false;
                push_error(
                    "ERR_INVALID_SCRIPT",
                    json!({
                        "severity": "error",
                        "code": "ERR_INVALID_SCRIPT",
                        "index": idx,
                        "message": format!("unknown intent kind `{}`", item.kind),
                    }),
                );
            }
        }

        let mut normalized_floats = serde_json::Map::new();
        for (field, raw_val) in &item.floats {
            match parse_intent_f32(raw_val) {
                Ok(v) if !v.is_finite() => {
                    item_ok = false;
                    let bits = format!("0x{:08x}", v.to_bits());
                    push_error(
                        "script_invalid_float",
                        json!({
                            "severity": "error",
                            "code": "script_invalid_float",
                            "index": idx,
                            "field": field,
                            "value_bits": bits,
                            "message": format!(
                                "script_invalid_float: non-finite float in `{field}` (bits {bits})"
                            ),
                        }),
                    );
                }
                Ok(v) => {
                    let norm = canonicalize_f32(v);
                    normalized_floats.insert(field.clone(), json!(norm));
                }
                Err(msg) => {
                    item_ok = false;
                    push_error(
                        "ERR_INVALID_SCRIPT",
                        json!({
                            "severity": "error",
                            "code": "ERR_INVALID_SCRIPT",
                            "index": idx,
                            "field": field,
                            "message": format!("invalid float field `{field}`: {msg}"),
                        }),
                    );
                }
            }
        }

        if item.kind == "query_radius"
            && let Some(r) = normalized_floats.get("radius").and_then(Value::as_f64)
            && r < 0.0
        {
            item_ok = false;
            push_error(
                "ERR_INVALID_SCRIPT",
                json!({
                    "severity": "error",
                    "code": "ERR_INVALID_SCRIPT",
                    "index": idx,
                    "field": "radius",
                    "message": "query_radius radius must be non-negative",
                }),
            );
        }

        if item.kind == "query_aabb"
            && let (Some(min_x), Some(min_y), Some(max_x), Some(max_y)) = (
                normalized_floats.get("min_x").and_then(Value::as_f64),
                normalized_floats.get("min_y").and_then(Value::as_f64),
                normalized_floats.get("max_x").and_then(Value::as_f64),
                normalized_floats.get("max_y").and_then(Value::as_f64),
            )
            && (min_x > max_x || min_y > max_y)
        {
            item_ok = false;
            push_error(
                "ERR_INVALID_SCRIPT",
                json!({
                    "severity": "error",
                    "code": "ERR_INVALID_SCRIPT",
                    "index": idx,
                    "message": format!("query_aabb has inverted bounds ({min_x},{min_y})..({max_x},{max_y})"),
                }),
            );
        }

        if item.kind == "request_level_transition"
            && item.level_id.as_deref().unwrap_or("").is_empty()
        {
            item_ok = false;
            push_error(
                "ERR_INVALID_SCRIPT",
                json!({
                    "severity": "error",
                    "code": "ERR_INVALID_SCRIPT",
                    "index": idx,
                    "field": "level_id",
                    "message": "request_level_transition level_id must be non-empty",
                }),
            );
        }

        let mut canonical_payload: Option<String> = None;
        if let Some(payload) = item.payload_json.as_deref() {
            if payload.len() > effective_max_event_bytes {
                item_ok = false;
                push_error(
                    "ERR_PAYLOAD_TOO_LARGE",
                    json!({
                        "severity": "error",
                        "code": "ERR_PAYLOAD_TOO_LARGE",
                        "index": idx,
                        "message": format!(
                            "ERR_PAYLOAD_TOO_LARGE: payload {} bytes exceeds limit {effective_max_event_bytes}",
                            payload.len()
                        ),
                    }),
                );
            } else if matches!(
                item.kind.as_str(),
                "patch_component_json" | "emit_ui_signal"
            ) {
                match serde_json::from_str::<Value>(payload) {
                    Ok(parsed) => {
                        let canon = aetheria_ecs::schema::canonicalize_json(&parsed);
                        canonical_payload = serde_json::to_string(&canon).ok();
                    }
                    Err(err) => {
                        item_ok = false;
                        push_error(
                            "ERR_INVALID_SCRIPT",
                            json!({
                                "severity": "error",
                                "code": "ERR_INVALID_SCRIPT",
                                "index": idx,
                                "field": "payload_json",
                                "message": format!("invalid JSON payload for `{}`: {err}", item.kind),
                            }),
                        );
                    }
                }
            } else {
                canonical_payload = Some(payload.to_string());
            }
        }

        if item_ok {
            let mut entry = json!({
                "script_priority": item.script_priority,
                "invocation_order": invocation_order,
                "entity_id": {
                    "index": entity_id.index,
                    "gen": entity_id.r#gen,
                },
                "kind": item.kind,
                "floats": normalized_floats,
            });
            if let Some(max_res) = item.max_results {
                entry["clamped_max_results"] = json!(max_res.min(effective_max_query));
            }
            if let Some(payload) = canonical_payload {
                entry["payload_json"] = json!(payload);
            }
            accepted.push(((item.script_priority, invocation_order, entity_id), entry));
        }
    }

    accepted.sort_by_key(|(key, _)| *key);
    let canonical_intents: Vec<Value> = accepted.into_iter().map(|(_, v)| v).collect();

    let report = json!({
        "ok": error_codes.is_empty(),
        "error_codes": error_codes,
        "diagnostics": diagnostics,
        "canonical_intents": canonical_intents,
        "clamped_max_query_results": effective_max_query,
        "max_event_bytes": effective_max_event_bytes,
    });
    with_state(|s| s.set_result_json(&report))
}

#[derive(Debug, Default, Deserialize)]
struct NetSessionCreateInput {
    level_id: Option<String>,
    seed: Option<u64>,
    num_players: Option<u8>,
    local_player_id: Option<u8>,
    max_rollback_ticks: Option<u32>,
    input_delay_ticks: Option<u32>,
    input_redundancy_frames: Option<u8>,
    sync_check_interval_ticks: Option<u32>,
    max_prediction_stall_ticks: Option<u32>,
    checkpoint_every: Option<u64>,
    max_retained: Option<usize>,
}

/// Creates a browser WebRTC rollback session handle (`>= 1`) backed by
/// [`aetheria_net::RollbackSession`] and an in-memory [`QueueTransport`].
///
/// Returns `0` with error JSON written to the result buffer on failure.
#[unsafe(no_mangle)]
pub extern "C" fn net_session_create(config_ptr: *const u8, config_len: usize) -> u32 {
    let raw = match read_utf8_slice(config_ptr, config_len) {
        Ok(s) => s,
        Err(msg) => {
            with_state(|s| s.set_error(msg));
            return 0;
        }
    };
    let input: NetSessionCreateInput = if raw.trim().is_empty() {
        NetSessionCreateInput::default()
    } else {
        match serde_json::from_str(&raw) {
            Ok(cfg) => cfg,
            Err(err) => {
                with_state(|s| s.set_error(&format!("invalid net_session config JSON: {err}")));
                return 0;
            }
        }
    };

    let defaults = RollbackConfig::default();
    let config = RollbackConfig {
        num_players: input.num_players.unwrap_or(defaults.num_players),
        local_player_id: input.local_player_id.unwrap_or(defaults.local_player_id),
        max_rollback_ticks: input
            .max_rollback_ticks
            .unwrap_or(defaults.max_rollback_ticks),
        input_delay_ticks: input
            .input_delay_ticks
            .unwrap_or(defaults.input_delay_ticks),
        input_redundancy_frames: input
            .input_redundancy_frames
            .unwrap_or(defaults.input_redundancy_frames),
        sync_check_interval_ticks: input
            .sync_check_interval_ticks
            .unwrap_or(defaults.sync_check_interval_ticks),
        max_prediction_stall_ticks: input
            .max_prediction_stall_ticks
            .unwrap_or(defaults.max_prediction_stall_ticks),
    };
    if let Err(err) = config.validate() {
        with_state(|s| s.set_error(&err.to_string()));
        return 0;
    }

    let level_id = input
        .level_id
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .unwrap_or(DEFAULT_LEVEL_ID)
        .to_string();
    let seed = input.seed.unwrap_or(0);
    let checkpoint_every = input.checkpoint_every.unwrap_or(1).max(1);
    let min_retained = (config.max_prediction_stall_ticks as usize)
        .saturating_add(config.max_rollback_ticks as usize)
        .saturating_add(16)
        .max(64);
    let max_retained = input.max_retained.unwrap_or(min_retained).max(min_retained);

    let sim = match build_blueprint_sim(&level_id, seed, checkpoint_every, max_retained) {
        Ok(s) => s,
        Err(err) => {
            with_state(|s| s.set_error(&err.to_string()));
            return 0;
        }
    };
    let spec_hash = sim.project().spec_hash.to_hex();
    let transport = QueueTransport::new(config.num_players);
    let session = match RollbackSession::new(sim, transport.clone(), config.clone()) {
        Ok(s) => s.with_seed(seed).with_spec_hash(spec_hash.clone()),
        Err(err) => {
            with_state(|s| s.set_error(&err.to_string()));
            return 0;
        }
    };

    with_state(|s| {
        let handle = s.alloc_handle();
        let tick = session.tick().as_u64();
        let hash = session.sim().last_hash().to_hex();
        let confirmed_state_tick = session.confirmed_state_tick().as_u64();
        let is_stalled = session.is_stalled();
        s.net_sessions.insert(
            handle,
            WasmNetSession {
                session,
                transport,
                pending_events: Vec::new(),
            },
        );
        s.set_result_json(&json!({
            "handle": handle,
            "level_id": level_id,
            "seed": seed,
            "spec_hash": spec_hash,
            "num_players": config.num_players,
            "local_player_id": config.local_player_id,
            "tick": tick,
            "hash": hash,
            "confirmed_state_tick": confirmed_state_tick,
            "is_stalled": is_stalled,
            "max_rollback_ticks": config.max_rollback_ticks,
            "input_delay_ticks": config.input_delay_ticks,
            "sync_check_interval_ticks": config.sync_check_interval_ticks,
        }));
        handle
    })
}

/// Advances rollback session `handle` by one fixed tick with the supplied local input.
#[unsafe(no_mangle)]
pub extern "C" fn net_session_step(
    handle: u32,
    move_x: i32,
    move_y: i32,
    aim_x: i32,
    aim_y: i32,
    buttons: u32,
) -> usize {
    with_state(|s| {
        let Some(ns) = s.net_sessions.get_mut(&handle) else {
            return s.set_error(&format!("unknown net session handle {handle}"));
        };
        let local_id = ns.session.config().local_player_id;
        let frame = InputFrame::new(
            local_id,
            move_x.clamp(-1, 1) as i8,
            move_y.clamp(-1, 1) as i8,
            aim_x.clamp(-32767, 32767) as i16,
            aim_y.clamp(-32767, 32767) as i16,
            (buttons & 0xFFFF) as u16,
        );
        match ns.session.advance_tick(frame) {
            Ok(events) => {
                let events_emitted = events.len();
                ns.record_events(events);
                let cues = ns.session.drain_presentation_cues();
                let tick = ns.session.tick().as_u64();
                let hash = ns.session.sim().last_hash().to_hex();
                let confirmed_state_tick = ns.session.confirmed_state_tick().as_u64();
                let is_stalled = ns.session.is_stalled();
                let outbound_packets = ns.transport.outbound_len();
                let events_pending = ns.pending_events.len();
                let stats = ns.session.stats();
                s.set_result_json(&json!({
                    "tick": tick,
                    "hash": hash,
                    "confirmed_state_tick": confirmed_state_tick,
                    "is_stalled": is_stalled,
                    "events_emitted": events_emitted,
                    "events_pending": events_pending,
                    "outbound_packets": outbound_packets,
                    "presentation_cues": cues,
                    "stats": stats,
                }))
            }
            Err(err) => s.set_error(&err.to_string()),
        }
    })
}

/// Enqueues an inbound binary datagram from `peer_id` into rollback session `handle`'s
/// transport queue (matching `WebRtcTransport.pollRecv()`).
#[unsafe(no_mangle)]
pub extern "C" fn net_session_push_recv(
    handle: u32,
    peer_id: u32,
    packet_ptr: *const u8,
    packet_len: usize,
) -> usize {
    if peer_id > u32::from(u8::MAX) {
        return with_state(|s| s.set_error(&format!("invalid peer_id {peer_id}")));
    }
    if packet_len == 0 {
        return with_state(|s| s.set_error("empty packet payload"));
    }
    if packet_len > DEFAULT_MAX_PACKET_BYTES {
        return with_state(|s| {
            s.set_error(&format!(
                "ERR_PACKET_TOO_LARGE: packet size {packet_len} exceeds {DEFAULT_MAX_PACKET_BYTES}"
            ))
        });
    }
    let bytes = match read_bytes_slice(packet_ptr, packet_len) {
        Ok(b) => b,
        Err(msg) => return with_state(|s| s.set_error(msg)),
    };
    with_state(|s| {
        let Some(ns) = s.net_sessions.get_mut(&handle) else {
            return s.set_error(&format!("unknown net session handle {handle}"));
        };
        let from_peer = peer_id as u8;
        match ns.transport.push_recv(from_peer, bytes) {
            Ok(queued_recv) => s.set_result_json(&json!({
                "ok": true,
                "peer_id": from_peer,
                "bytes": packet_len,
                "queued_recv": queued_recv,
            })),
            Err(err) => s.set_error(&err.to_string()),
        }
    })
}

/// Drains all outbound `(peer_id, bytes)` packets queued by rollback session `handle`
/// for transmission over the browser `WebRtcTransport`.
#[unsafe(no_mangle)]
pub extern "C" fn net_session_drain_send(handle: u32) -> usize {
    with_state(|s| {
        let Some(ns) = s.net_sessions.get(&handle) else {
            return s.set_error(&format!("unknown net session handle {handle}"));
        };
        let (drained, dropped_send_overflow) = ns.transport.drain_send();
        let packets: Vec<Value> = drained
            .into_iter()
            .map(|(peer_id, bytes)| {
                json!({
                    "peer_id": peer_id,
                    "bytes": bytes,
                })
            })
            .collect();
        let count = packets.len();
        s.set_result_json(&json!({
            "count": count,
            "packets": packets,
            "dropped_send_overflow": dropped_send_overflow,
        }))
    })
}

/// Polls incoming packets (triggering any needed rollback/checksum processing) and drains
/// all pending [`RollbackEvent`]s and deduplicated [`PresentationCue`]s.
#[unsafe(no_mangle)]
pub extern "C" fn net_session_poll_events(handle: u32) -> usize {
    with_state(|s| {
        let Some(ns) = s.net_sessions.get_mut(&handle) else {
            return s.set_error(&format!("unknown net session handle {handle}"));
        };
        if let Err(err) = ns.session.poll_network().map(|ev| ns.record_events(ev)) {
            return s.set_error(&err.to_string());
        }
        let events: Vec<RollbackEvent> = std::mem::take(&mut ns.pending_events);
        let cues = ns.session.drain_presentation_cues();
        let tick = ns.session.tick().as_u64();
        let hash = ns.session.sim().last_hash().to_hex();
        let confirmed_state_tick = ns.session.confirmed_state_tick().as_u64();
        let is_stalled = ns.session.is_stalled();
        let stats = ns.session.stats();
        s.set_result_json(&json!({
            "tick": tick,
            "hash": hash,
            "confirmed_state_tick": confirmed_state_tick,
            "is_stalled": is_stalled,
            "events": events,
            "presentation_cues": cues,
            "stats": stats,
        }))
    })
}

/// Destroys rollback session handle `handle`.
#[unsafe(no_mangle)]
pub extern "C" fn net_session_destroy(handle: u32) {
    with_state(|s| {
        s.net_sessions.remove(&handle);
    });
}

/// Enables opt-in `aetheria_sim::Profiler` collection on a world or net session handle.
///
/// Uses a deterministic monotonic counter clock (zero `std::time::Instant`, `wasm32`-safe)
/// and never affects simulation `BLAKE3` state hashes.
#[unsafe(no_mangle)]
pub extern "C" fn profiler_enable(handle: u32) -> usize {
    with_state(|s| {
        let Some(sim) = s.sim_mut_for_handle(handle) else {
            return s.set_error(&format!("unknown handle {handle}"));
        };
        if let Some(profiler) = sim.profiler_mut() {
            profiler.set_enabled(true);
        } else {
            let clock = Arc::new(AtomicU64::new(0));
            let clock_ref = Arc::clone(&clock);
            sim.enable_profiler(Profiler::new(move || {
                clock_ref.fetch_add(1, Ordering::Relaxed)
            }));
        }
        let span_count = sim.profiler().map_or(0, |p| p.spans().len());
        let counter_count = sim.profiler().map_or(0, |p| p.counters().len());
        s.set_result_json(&json!({
            "ok": true,
            "handle": handle,
            "enabled": true,
            "span_count": span_count,
            "counter_count": counter_count,
        }))
    })
}

/// Disables opt-in `aetheria_sim::Profiler` collection on `handle` without discarding
/// previously captured spans.
#[unsafe(no_mangle)]
pub extern "C" fn profiler_disable(handle: u32) -> usize {
    with_state(|s| {
        let Some(sim) = s.sim_mut_for_handle(handle) else {
            return s.set_error(&format!("unknown handle {handle}"));
        };
        if let Some(profiler) = sim.profiler_mut() {
            profiler.set_enabled(false);
        }
        let span_count = sim.profiler().map_or(0, |p| p.spans().len());
        let counter_count = sim.profiler().map_or(0, |p| p.counters().len());
        s.set_result_json(&json!({
            "ok": true,
            "handle": handle,
            "enabled": false,
            "span_count": span_count,
            "counter_count": counter_count,
        }))
    })
}

/// Exports captured profiler spans and counters as Chrome Trace Event Format JSON
/// (compatible with Perfetto and `speedscope`).
#[unsafe(no_mangle)]
pub extern "C" fn profiler_export_trace_json(handle: u32) -> usize {
    with_state(|s| {
        let Some(sim) = s.sim_for_handle(handle) else {
            return s.set_error(&format!("unknown handle {handle}"));
        };
        let trace = sim
            .profiler()
            .map_or_else(|| Profiler::disabled().to_chrome_trace(), Profiler::to_chrome_trace);
        match trace.to_json() {
            Ok(text) => s.set_result_bytes(text.into_bytes()),
            Err(err) => s.set_error(&err.to_string()),
        }
    })
}

/// Exports captured profiler spans as a deterministic JSON percentile summary
/// (`p50`/`p95`/`p99`/`max` microseconds per phase).
#[unsafe(no_mangle)]
pub extern "C" fn profiler_export_summary_json(handle: u32) -> usize {
    with_state(|s| {
        let Some(sim) = s.sim_for_handle(handle) else {
            return s.set_error(&format!("unknown handle {handle}"));
        };
        let summary = sim
            .profiler()
            .map_or_else(|| Profiler::disabled().summary(), Profiler::summary);
        match summary.to_json() {
            Ok(text) => s.set_result_bytes(text.into_bytes()),
            Err(err) => s.set_error(&err.to_string()),
        }
    })
}

const MAX_SCENE_LIGHTS: usize = 32;
const MAX_SCENE_PARTICLES: usize = 96;

#[derive(Debug, Clone, Serialize)]
struct RenderCameraJson {
    x: f32,
    y: f32,
    zoom: f32,
    width: f32,
    height: f32,
    bounds: [f32; 4],
    shake: f32,
}

#[derive(Debug, Clone, Serialize)]
struct ParallaxHintJson {
    id: &'static str,
    scroll_x: f32,
    scroll_y: f32,
    z_depth: f32,
    tint: [f32; 4],
    wrap_x: bool,
    wrap_y: bool,
    density: f32,
}

#[derive(Debug, Clone, Serialize)]
struct RenderInstanceJson {
    shape: &'static str,
    x: f32,
    y: f32,
    w: f32,
    h: f32,
    z: f32,
    color: [f32; 4],
    emissive: f32,
    corner_radius: f32,
    stroke_width: f32,
    hit_flash: f32,
    outline_px: f32,
    outline_color: [f32; 4],
    dissolve: f32,
    blend_mode: &'static str,
    entity_id: Option<u32>,
}

#[derive(Debug, Clone, Serialize)]
struct PointLightJson {
    x: f32,
    y: f32,
    radius: f32,
    color: [f32; 3],
    intensity: f32,
}

#[derive(Debug, Clone, Serialize)]
struct RenderParticleJson {
    x: f32,
    y: f32,
    vx: f32,
    vy: f32,
    size: f32,
    life: f32,
    max_life: f32,
    color: [f32; 4],
    emissive: f32,
}

#[derive(Debug, Clone, Serialize)]
struct PostFxConfigJson {
    exposure: f32,
    bloom_threshold: f32,
    bloom_intensity: f32,
    bloom_radius: f32,
    ambient_color: [f32; 3],
    ambient_intensity: f32,
    vignette: f32,
    tonemap: &'static str,
    hitstop_active: bool,
}

#[derive(Debug, Clone, Serialize)]
struct RenderSceneJson {
    version: u32,
    tick: u64,
    viewport_w: u32,
    viewport_h: u32,
    clear_color: [f32; 4],
    camera: RenderCameraJson,
    parallax: Vec<ParallaxHintJson>,
    instances: Vec<RenderInstanceJson>,
    lights: Vec<PointLightJson>,
    particles: Vec<RenderParticleJson>,
    postfx: PostFxConfigJson,
}

#[inline]
fn rgba8_to_norm(c: Rgba8) -> [f32; 4] {
    [
        canonicalize_f32(f32::from(c.r) / 255.0),
        canonicalize_f32(f32::from(c.g) / 255.0),
        canonicalize_f32(f32::from(c.b) / 255.0),
        canonicalize_f32(f32::from(c.a) / 255.0),
    ]
}

fn entity_has_tag(world: &World, eid: EntityId, target: &str) -> bool {
    let Ok(Some(tags)) = world.get_component_json(eid, "core.tags") else {
        return false;
    };
    match tags {
        Value::Array(arr) => arr.iter().any(|v| v.as_str() == Some(target)),
        Value::Object(map) => map
            .get("value")
            .and_then(Value::as_array)
            .is_some_and(|arr| arr.iter().any(|v| v.as_str() == Some(target))),
        _ => false,
    }
}

struct RenderSceneInput<'a> {
    sim: &'a SimWorld,
    level_id: &'a str,
    seed: u64,
    violations: &'a [InvariantViolation],
    cues: &'a [PresentationCue],
    req_w: u32,
    req_h: u32,
    layer_mask: LayerMask,
}

fn build_render_scene(input: RenderSceneInput<'_>) -> RenderSceneJson {
    let RenderSceneInput {
        sim,
        level_id,
        seed,
        violations,
        cues,
        req_w,
        req_h,
        layer_mask,
    } = input;
    let level = sim.project().levels.get(level_id);
    let draw_list = build_draw_list(sim.world(), level, violations, layer_mask, None);
    let vp = draw_list.viewport;
    let tick = sim.tick().as_u64();
    let tick_f = tick as f32;

    let viewport_w = if req_w > 0 {
        req_w.min(MAX_RENDER_DIM)
    } else {
        (vp.w.max(64.0) as u32).clamp(64, MAX_RENDER_DIM)
    };
    let viewport_h = if req_h > 0 {
        req_h.min(MAX_RENDER_DIM)
    } else {
        (vp.h.max(64.0) as u32).clamp(64, MAX_RENDER_DIM)
    };

    // Determine player position and entity tags/violated ids for material/light hints.
    let mut violated_ids = std::collections::BTreeSet::new();
    for v in violations {
        for &eid in &v.entities {
            violated_ids.insert(eid.index);
        }
    }

    let mut hit_flash_ids = std::collections::BTreeSet::new();
    let mut camera_shake = 0.0_f32;
    let mut hitstop_active = false;
    for cue in cues {
        let id_low = cue.cue_id.as_str();
        if id_low == "camera_shake" {
            let amp = if cue.intensity.is_finite() {
                cue.intensity.clamp(0.0, 12.0)
            } else {
                3.0
            };
            camera_shake = camera_shake.max(amp);
        } else if id_low.contains("hitstop") {
            hitstop_active = true;
        }
        if (id_low.contains("hit") || id_low.contains("damage") || id_low.contains("flash"))
            && let Some(eid) = cue.entity_id
        {
            hit_flash_ids.insert(eid.index);
        }
    }

    let world = sim.world();
    let mut player_pos: Option<(f32, f32)> = None;
    let mut lights: Vec<PointLightJson> = Vec::new();
    let mut enemy_lights: Vec<PointLightJson> = Vec::new();
    let mut proj_lights: Vec<PointLightJson> = Vec::new();
    let mut pickup_lights: Vec<PointLightJson> = Vec::new();

    for eid in world.alive_entities() {
        let Ok(Some(tf)) = world.get_component_json(eid, "core.transform2d") else {
            continue;
        };
        let (Some(ex), Some(ey)) = (
            tf.get("x").and_then(Value::as_f64).map(|v| v as f32),
            tf.get("y").and_then(Value::as_f64).map(|v| v as f32),
        ) else {
            continue;
        };
        if !ex.is_finite() || !ey.is_finite() {
            continue;
        }
        let ex = canonicalize_f32(ex);
        let ey = canonicalize_f32(ey);

        if player_pos.is_none() && entity_has_tag(world, eid, "player") {
            player_pos = Some((ex, ey));
        } else if entity_has_tag(world, eid, "projectile") && proj_lights.len() < 12 {
            proj_lights.push(PointLightJson {
                x: ex,
                y: ey,
                radius: 48.0,
                color: [1.0, 0.82, 0.25],
                intensity: 0.95,
            });
        } else if (entity_has_tag(world, eid, "pickup") || entity_has_tag(world, eid, "key"))
            && pickup_lights.len() < 8
        {
            pickup_lights.push(PointLightJson {
                x: ex,
                y: ey,
                radius: 56.0,
                color: [0.32, 0.96, 0.56],
                intensity: 0.72,
            });
        } else if entity_has_tag(world, eid, "enemy") && enemy_lights.len() < 8 {
            enemy_lights.push(PointLightJson {
                x: ex,
                y: ey,
                radius: 44.0,
                color: [0.96, 0.28, 0.42],
                intensity: 0.48,
            });
        }
    }

    let (cam_x, cam_y) = player_pos.unwrap_or_else(|| vp.center());
    let flicker = 1.0 + 0.06 * sin_f32(tick_f * 0.17 + (seed & 0xff) as f32);
    lights.push(PointLightJson {
        x: canonicalize_f32(cam_x),
        y: canonicalize_f32(cam_y),
        radius: 156.0,
        color: [1.0, 0.86, 0.62],
        intensity: canonicalize_f32(1.15 * flicker),
    });
    for list in [proj_lights, pickup_lights, enemy_lights] {
        for l in list {
            if lights.len() >= MAX_SCENE_LIGHTS {
                break;
            }
            lights.push(l);
        }
    }

    let mut instances: Vec<RenderInstanceJson> = Vec::with_capacity(draw_list.commands.len());
    let mut hazard_lights = 0usize;
    for cmd in &draw_list.commands {
        let entity_index = cmd.entity_id.map(|e| e.index);
        let is_violated = entity_index.is_some_and(|idx| violated_ids.contains(&idx));
        let is_flashing =
            cmd.layer == DrawLayer::Sprites && entity_index.is_some_and(|idx| hit_flash_ids.contains(&idx));
        let base_z = (cmd.layer as i32 as f32) * 0.1 + (cmd.z_order as f32) * 0.005;

        match &cmd.shape {
            DrawShape::FillRect { rect, color } => {
                let is_hazard_tile =
                    cmd.layer == DrawLayer::Tiles && *color == Rgba8::HAZARD;
                if is_hazard_tile && hazard_lights < 6 && lights.len() < MAX_SCENE_LIGHTS {
                    let (cx, cy) = rect.center();
                    lights.push(PointLightJson {
                        x: cx,
                        y: cy,
                        radius: 64.0,
                        color: [0.95, 0.2, 0.16],
                        intensity: 0.6,
                    });
                    hazard_lights += 1;
                }
                let is_wall = cmd.layer == DrawLayer::Tiles && *color == Rgba8::WALL;
                let emissive = if is_hazard_tile {
                    0.55
                } else if cmd.layer == DrawLayer::Sprites {
                    0.2
                } else {
                    0.0
                };
                instances.push(RenderInstanceJson {
                    shape: "rect",
                    x: rect.x,
                    y: rect.y,
                    w: rect.w,
                    h: rect.h,
                    z: canonicalize_f32(base_z),
                    color: rgba8_to_norm(*color),
                    emissive: canonicalize_f32(emissive),
                    corner_radius: if is_wall { 1.0 } else { 0.0 },
                    stroke_width: 0.0,
                    hit_flash: if is_flashing { 1.0 } else { 0.0 },
                    outline_px: if is_violated { 2.0 } else if is_wall { 0.5 } else { 0.0 },
                    outline_color: if is_violated {
                        [1.0, 0.0, 0.5, 1.0]
                    } else {
                        [0.06, 0.09, 0.16, 0.65]
                    },
                    dissolve: 0.0,
                    blend_mode: "alpha",
                    entity_id: entity_index,
                });
            }
            DrawShape::StrokeRect { rect, color, width } => {
                instances.push(RenderInstanceJson {
                    shape: "rect_stroke",
                    x: rect.x,
                    y: rect.y,
                    w: rect.w,
                    h: rect.h,
                    z: canonicalize_f32(base_z),
                    color: rgba8_to_norm(*color),
                    emissive: 0.35,
                    corner_radius: 0.0,
                    stroke_width: canonicalize_f32(*width),
                    hit_flash: 0.0,
                    outline_px: 0.0,
                    outline_color: [0.0, 0.0, 0.0, 0.0],
                    dissolve: 0.0,
                    blend_mode: "alpha",
                    entity_id: entity_index,
                });
            }
            DrawShape::FillCircle {
                cx,
                cy,
                radius,
                color,
            } => {
                let is_proj = *color == Rgba8::PROJECTILE && cmd.layer == DrawLayer::Sprites;
                let is_actor = cmd.layer == DrawLayer::Sprites
                    && (*color == Rgba8::PLAYER || *color == Rgba8::PICKUP);
                let emissive = if is_proj {
                    1.65
                } else if is_actor {
                    0.35
                } else if cmd.layer == DrawLayer::Sprites {
                    0.12
                } else {
                    0.0
                };
                let d = canonicalize_f32((*radius) * 2.0);
                instances.push(RenderInstanceJson {
                    shape: "circle",
                    x: canonicalize_f32(*cx - *radius),
                    y: canonicalize_f32(*cy - *radius),
                    w: d,
                    h: d,
                    z: canonicalize_f32(base_z),
                    color: rgba8_to_norm(*color),
                    emissive: canonicalize_f32(emissive),
                    corner_radius: 0.0,
                    stroke_width: 0.0,
                    hit_flash: if is_flashing { 1.0 } else { 0.0 },
                    outline_px: if is_violated {
                        2.0
                    } else if is_actor {
                        1.0
                    } else {
                        0.0
                    },
                    outline_color: if is_violated {
                        [1.0, 0.0, 0.5, 1.0]
                    } else {
                        [0.04, 0.07, 0.14, 0.9]
                    },
                    dissolve: 0.0,
                    blend_mode: if is_proj { "additive" } else { "alpha" },
                    entity_id: entity_index,
                });
            }
            DrawShape::StrokeCircle {
                cx,
                cy,
                radius,
                color,
                width,
            } => {
                let d = canonicalize_f32((*radius) * 2.0);
                instances.push(RenderInstanceJson {
                    shape: "ring",
                    x: canonicalize_f32(*cx - *radius),
                    y: canonicalize_f32(*cy - *radius),
                    w: d,
                    h: d,
                    z: canonicalize_f32(base_z),
                    color: rgba8_to_norm(*color),
                    emissive: if cmd.layer == DrawLayer::Violations {
                        1.1
                    } else {
                        0.25
                    },
                    corner_radius: 0.0,
                    stroke_width: canonicalize_f32(*width),
                    hit_flash: 0.0,
                    outline_px: 0.0,
                    outline_color: [0.0, 0.0, 0.0, 0.0],
                    dissolve: 0.0,
                    blend_mode: if cmd.layer == DrawLayer::Violations {
                        "additive"
                    } else {
                        "alpha"
                    },
                    entity_id: entity_index,
                });
            }
            DrawShape::Line {
                x0,
                y0,
                x1,
                y1,
                color,
                width,
            }
            | DrawShape::Arrow {
                x0,
                y0,
                x1,
                y1,
                color,
                width,
            } => {
                instances.push(RenderInstanceJson {
                    shape: "line",
                    x: *x0,
                    y: *y0,
                    w: *x1,
                    h: *y1,
                    z: canonicalize_f32(base_z),
                    color: rgba8_to_norm(*color),
                    emissive: 0.25,
                    corner_radius: 0.0,
                    stroke_width: canonicalize_f32(*width),
                    hit_flash: 0.0,
                    outline_px: 0.0,
                    outline_color: [0.0, 0.0, 0.0, 0.0],
                    dissolve: 0.0,
                    blend_mode: "alpha",
                    entity_id: entity_index,
                });
            }
            DrawShape::Label { .. } => {}
        }
    }

    // Deterministic particles from active presentation cues + ambient dust motes.
    let mut particles: Vec<RenderParticleJson> = Vec::new();
    for (ci, cue) in cues.iter().enumerate() {
        if cue.cue_id == "camera_shake" || particles.len() >= MAX_SCENE_PARTICLES - 12 {
            continue;
        }
        let color = if cue.cue_id.contains("hit") {
            [1.0, 0.35, 0.42, 0.95]
        } else if cue.cue_id.contains("fire") {
            [1.0, 0.85, 0.25, 0.95]
        } else if cue.cue_id.contains("dash") {
            [0.35, 0.85, 1.0, 0.85]
        } else {
            [0.5, 0.98, 0.65, 0.9]
        };
        for s in 0..4usize {
            let angle = (ci as f32 * 1.1) + (s as f32 * 1.570_796_4) + tick_f * 0.05;
            let spd = 22.0 + (s as f32) * 14.0;
            particles.push(RenderParticleJson {
                x: canonicalize_f32(cue.x + cos_f32(angle) * 3.0),
                y: canonicalize_f32(cue.y + sin_f32(angle) * 3.0),
                vx: canonicalize_f32(cos_f32(angle) * spd),
                vy: canonicalize_f32(sin_f32(angle) * spd),
                size: 3.0,
                life: 0.32,
                max_life: 0.35,
                color,
                emissive: 1.4,
            });
        }
    }

    // 12 ambient cavern dust motes drifting deterministically across the viewport.
    for i in 0..12usize {
        if particles.len() >= MAX_SCENE_PARTICLES {
            break;
        }
        let phase = (i as f32) * std::f32::consts::FRAC_PI_6 + ((seed & 0x3ff) as f32) * 0.01;
        let mx = vp.x + ((sin_f32(phase + tick_f * 0.008) * 0.5 + 0.5) * vp.w.max(64.0));
        let my = vp.y + ((cos_f32(phase * 1.3 + tick_f * 0.006) * 0.5 + 0.5) * vp.h.max(64.0));
        let alpha = 0.16 + 0.14 * (sin_f32(tick_f * 0.03 + phase) * 0.5 + 0.5);
        particles.push(RenderParticleJson {
            x: canonicalize_f32(mx),
            y: canonicalize_f32(my),
            vx: canonicalize_f32(cos_f32(phase) * 4.0),
            vy: canonicalize_f32(-3.0 - (i % 3) as f32),
            size: 1.5 + (i % 2) as f32,
            life: 1.0,
            max_life: 1.0,
            color: [0.68, 0.84, 1.0, canonicalize_f32(alpha)],
            emissive: 0.55,
        });
    }

    let parallax = vec![
        ParallaxHintJson {
            id: "far_cavern",
            scroll_x: 0.15,
            scroll_y: 0.12,
            z_depth: -2.0,
            tint: [0.05, 0.08, 0.15, 0.9],
            wrap_x: true,
            wrap_y: true,
            density: 0.35,
        },
        ParallaxHintJson {
            id: "mid_pillars",
            scroll_x: 0.42,
            scroll_y: 0.35,
            z_depth: -1.0,
            tint: [0.09, 0.14, 0.24, 0.55],
            wrap_x: true,
            wrap_y: true,
            density: 0.5,
        },
    ];

    RenderSceneJson {
        version: 1,
        tick,
        viewport_w,
        viewport_h,
        clear_color: rgba8_to_norm(draw_list.background),
        camera: RenderCameraJson {
            x: canonicalize_f32(cam_x),
            y: canonicalize_f32(cam_y),
            zoom: 1.0,
            width: vp.w,
            height: vp.h,
            bounds: [vp.x, vp.y, vp.x + vp.w, vp.y + vp.h],
            shake: canonicalize_f32(camera_shake),
        },
        parallax,
        instances,
        lights,
        particles,
        postfx: PostFxConfigJson {
            exposure: 1.08,
            bloom_threshold: 0.85,
            bloom_intensity: 0.42,
            bloom_radius: 1.25,
            ambient_color: [0.18, 0.24, 0.38],
            ambient_intensity: 0.42,
            vignette: 0.28,
            tonemap: "agx",
            hitstop_active,
        },
    }
}

/// Exports the active frame's GPU-ready render scene JSON (camera, parallax hints,
/// instanced sprites/primitives, 2D point lights, particles, and postfx config)
/// without mutating simulation state or `BLAKE3` hashes.
#[unsafe(no_mangle)]
pub extern "C" fn export_render_scene_json(
    handle: u32,
    width: u32,
    height: u32,
    layer_mask: u32,
) -> usize {
    with_state(|s| {
        let mask = LayerMask(layer_mask);
        let scene = if let Some(ww) = s.worlds.get(&handle) {
            build_render_scene(RenderSceneInput {
                sim: &ww.sim,
                level_id: &ww.level_id,
                seed: ww.seed,
                violations: &ww.last_violations,
                cues: &ww.last_cues,
                req_w: width,
                req_h: height,
                layer_mask: mask,
            })
        } else if let Some(ns) = s.net_sessions.get(&handle) {
            build_render_scene(RenderSceneInput {
                sim: ns.session.sim(),
                level_id: DEFAULT_LEVEL_ID,
                seed: 0,
                violations: &[],
                cues: &[],
                req_w: width,
                req_h: height,
                layer_mask: mask,
            })
        } else {
            return s.set_error(&format!("unknown handle {handle}"));
        };
        match serde_json::to_vec(&scene) {
            Ok(bytes) => s.set_result_bytes(bytes),
            Err(err) => s.set_error(&err.to_string()),
        }
    })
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
                assert!(ev.get("DesyncDetected").is_none(), "unexpected desync on p0");
            }
            for ev in ev1["events"].as_array().expect("events1") {
                if ev.get("RollbackExecuted").is_some() {
                    p1_saw_rollback = true;
                }
                assert!(ev.get("DesyncDetected").is_none(), "unexpected desync on p1");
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
                assert!(ev.get("DesyncDetected").is_none(), "unexpected desync on p0");
            }
            for ev in ev1["events"].as_array().expect("events1") {
                assert!(ev.get("DesyncDetected").is_none(), "unexpected desync on p1");
            }
        }

        let s0 = read_result(net_session_poll_events(h0));
        let s1 = read_result(net_session_poll_events(h1));
        assert!(p1_saw_rollback, "expected delayed input to trigger rollback on peer 1");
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
        assert!(ov_res["error"].as_str().unwrap().contains("ERR_PACKET_TOO_LARGE"));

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
        assert!(events.iter().any(|e| e["name"] == "PhysicsStep" && e["ph"] == "X"));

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
}
