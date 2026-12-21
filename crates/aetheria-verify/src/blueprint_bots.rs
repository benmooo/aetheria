//! Real `BotPolicy` implementations running against live `aetheria-blueprint` worlds.

use std::collections::BTreeSet;

use aetheria_blueprint::{
    BlueprintHooks, Door, Health, Inventory, KeyItem, Tags, Transform2D, compile_default_project,
    spawn_level,
};
use aetheria_math::{RngStream, RngSubsystem, StateHash, Tick, canonicalize_f32, hypot_f32};
use aetheria_script::ScriptRegistry;
use aetheria_sim::{
    BUTTON_DASH, BUTTON_INTERACT, BUTTON_PRIMARY, BUTTON_SECONDARY, BUTTON_USE_ITEM, InputFrame,
    InputScript, InvariantViolation, SimRunner, SimWorld,
};
use aetheria_spec::CompiledProject;
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use crate::error::VerifyError;
use crate::playtest::{BotClass, BotPolicy, CoverageBucket, SessionResult};

/// Detailed telemetry returned alongside [`SessionResult`] for blueprint runs.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct BlueprintSessionStats {
    /// Whether the bot cleared/won the floor (reached exit or cleared all enemies).
    pub won: bool,
    /// Tick on which the win condition was first met, if any.
    pub clear_ticks: Option<u64>,
    /// Cumulative HP lost by the player in basis points.
    pub damage_taken_bp: i64,
    /// Total ticks executed.
    pub ticks_run: u64,
    /// Total invariant violations emitted.
    pub violations_count: usize,
    /// Final simulation state hash.
    pub final_hash: StateHash,
    /// Unique coverage bucket fingerprints visited.
    pub coverage_buckets: BTreeSet<String>,
}

/// Builds a live [`SimWorld`] from an explicit [`CompiledProject`] and `level_id`.
pub fn build_sim_from_project(
    project: &CompiledProject,
    level_id: &str,
    seed: u64,
) -> Result<SimWorld, VerifyError> {
    let (world, physics, state) = spawn_level(project, level_id, seed)
        .map_err(|err| VerifyError::PlaytestFailed(err.to_string()))?;
    let sim = SimWorld::new(project.clone(), world, physics, ScriptRegistry::new(), 0, 2)
        .with_hooks(Box::new(BlueprintHooks::new(state)));
    Ok(sim)
}

/// Computes a quantized aim vector `(-32767..=32767)` toward `(dx, dy)`.
#[inline]
fn quantized_aim(dx: f32, dy: f32) -> (i16, i16) {
    let len = hypot_f32(dx, dy);
    if !len.is_finite() || len <= 1e-4 {
        return (32767, 0);
    }
    let ax = (dx / len * 32767.0).clamp(-32767.0, 32767.0) as i16;
    let ay = (dy / len * 32767.0).clamp(-32767.0, 32767.0) as i16;
    (ax, ay)
}

#[inline]
fn sign_axis(delta: f32, deadzone: f32) -> i8 {
    if delta > deadzone {
        1
    } else if delta < -deadzone {
        -1
    } else {
        0
    }
}

fn find_player_info(sim: &SimWorld) -> (Option<(f32, f32)>, i64, i64, BTreeSet<String>) {
    let world = sim.world();
    for eid in world.alive_entities() {
        let Some(tags) = world.get::<Tags>(eid) else {
            continue;
        };
        if !tags.0.contains("player") {
            continue;
        }
        let pos = world.get::<Transform2D>(eid).map(|tf| (tf.x, tf.y));
        let (hp, max_hp) = world
            .get::<Health>(eid)
            .map_or((0, 10_000), |h| (h.hp_bp, h.max_hp_bp.max(1)));
        let keys = world
            .get::<Inventory>(eid)
            .map(|inv| inv.keys.clone())
            .unwrap_or_default();
        return (pos, hp, max_hp, keys);
    }
    (None, 0, 10_000, BTreeSet::new())
}

fn choose_search_input(sim: &SimWorld, tick: Tick, rng: &mut RngStream) -> InputFrame {
    let (Some((px, py)), hp, max_hp, keys) = find_player_info(sim) else {
        return InputFrame::neutral(0);
    };
    let world = sim.world();

    let mut nearest_key: Option<(f32, f32, f32)> = None;
    let mut nearest_door: Option<(f32, f32, f32)> = None;
    let mut nearest_enemy: Option<(f32, f32, f32)> = None;
    let mut nearest_exit: Option<(f32, f32, f32)> = None;

    for eid in world.alive_entities() {
        let Some(tf) = world.get::<Transform2D>(eid) else {
            continue;
        };
        let dx = tf.x - px;
        let dy = tf.y - py;
        let dist = hypot_f32(dx, dy);

        if world.get::<KeyItem>(eid).is_some() {
            if nearest_key.is_none_or(|(d, _, _)| dist < d) {
                nearest_key = Some((dist, tf.x, tf.y));
            }
            continue;
        }
        if let Some(door) = world.get::<Door>(eid) {
            if door.target_level.is_some() {
                if nearest_exit.is_none_or(|(d, _, _)| dist < d) {
                    nearest_exit = Some((dist, tf.x, tf.y));
                }
            } else if !door.is_open
                && door.required_key.as_ref().is_none_or(|k| keys.contains(k))
                && nearest_door.is_none_or(|(d, _, _)| dist < d)
            {
                nearest_door = Some((dist, tf.x, tf.y));
            }
            continue;
        }
        if let Some(tags) = world.get::<Tags>(eid)
            && tags.0.contains("enemy")
            && world.get::<Health>(eid).is_some_and(|h| h.hp_bp > 0)
            && nearest_enemy.is_none_or(|(d, _, _)| dist < d)
        {
            nearest_enemy = Some((dist, tf.x, tf.y));
        }
    }

    // Priority: uncollected key -> unlockable door -> nearby enemy -> exit portal.
    let (target_x, target_y, is_enemy, dist) = if let Some((d, x, y)) = nearest_key {
        (x, y, false, d)
    } else if let Some((d, x, y)) = nearest_door {
        (x, y, false, d)
    } else if let Some((d, x, y)) = nearest_enemy {
        (x, y, true, d)
    } else if let Some((d, x, y)) = nearest_exit {
        (x, y, false, d)
    } else {
        let jx = (rng.gen_range_i64(-1..2)) as f32 * 32.0;
        let jy = (rng.gen_range_i64(-1..2)) as f32 * 32.0;
        (px + jx, py + jy, false, 32.0)
    };

    let dx = canonicalize_f32(target_x - px);
    let dy = canonicalize_f32(target_y - py);
    let (aim_x, aim_y) = quantized_aim(dx, dy);

    let mut move_x = sign_axis(dx, 6.0);
    let mut move_y = sign_axis(dy, 6.0);
    // Strafe gently when close to an enemy while firing.
    if is_enemy && dist < 44.0 && tick.as_u64().is_multiple_of(20) {
        let strafe = if (tick.as_u64() / 20).is_multiple_of(2) {
            1
        } else {
            -1
        };
        if move_x.abs() > move_y.abs() {
            move_y = strafe;
        } else {
            move_x = strafe;
        }
    }

    let mut buttons = BUTTON_INTERACT;
    if is_enemy || tick.as_u64().is_multiple_of(12) {
        buttons |= BUTTON_PRIMARY;
    }
    if is_enemy && dist < 96.0 && tick.as_u64().is_multiple_of(90) {
        buttons |= BUTTON_SECONDARY;
    }
    if tick.as_u64().is_multiple_of(45) {
        buttons |= BUTTON_DASH;
    }
    if hp * 2 < max_hp && tick.as_u64().is_multiple_of(30) {
        buttons |= BUTTON_USE_ITEM;
    }

    InputFrame::new(0, move_x, move_y, aim_x, aim_y, buttons)
}

fn choose_fuzz_input(rng: &mut RngStream, current: &mut (InputFrame, u32)) -> InputFrame {
    if current.1 == 0 {
        let mx = rng.gen_range_i64(-1..2) as i8;
        let my = rng.gen_range_i64(-1..2) as i8;
        let ax = rng.gen_range_i64(-32767..32768) as i16;
        let ay = rng.gen_range_i64(-32767..32768) as i16;
        let mut buttons = 0u16;
        if rng.gen_range_u32(0..2) == 0 {
            buttons |= BUTTON_PRIMARY;
        }
        if rng.gen_range_u32(0..5) == 0 {
            buttons |= BUTTON_SECONDARY;
        }
        if rng.gen_range_u32(0..4) == 0 {
            buttons |= BUTTON_DASH;
        }
        if rng.gen_range_u32(0..3) == 0 {
            buttons |= BUTTON_INTERACT;
        }
        if rng.gen_range_u32(0..12) == 0 {
            buttons |= BUTTON_USE_ITEM;
        }
        let duration = rng.gen_range_u32(4..24);
        *current = (InputFrame::new(0, mx, my, ax, ay, buttons), duration);
    }
    current.1 -= 1;
    current.0
}

fn has_alive_enemies(sim: &SimWorld) -> bool {
    let world = sim.world();
    for eid in world.alive_entities() {
        if let Some(tags) = world.get::<Tags>(eid)
            && tags.0.contains("enemy")
            && world.get::<Health>(eid).is_some_and(|h| h.hp_bp > 0)
        {
            return true;
        }
    }
    false
}

fn sample_coverage(
    sim: &SimWorld,
    tile_size: f32,
    state_tag: &str,
    recent_event_kind: &str,
) -> Option<String> {
    let (Some((px, py)), hp, max_hp, _) = find_player_info(sim) else {
        return None;
    };
    let tx = (px / tile_size.max(1.0)) as i32;
    let ty = (py / tile_size.max(1.0)) as i32;
    let q = ((hp.max(0) * 4) / max_hp.max(1)).clamp(0, 3) as u8;
    let bucket = CoverageBucket::from_tile(0, tx, ty, q, state_tag, recent_event_kind);
    Some(bucket.fingerprint().to_hex())
}

/// Executes a single live `aetheria-blueprint` session and returns structured metrics.
pub fn run_blueprint_session(
    project_override: Option<&CompiledProject>,
    level_id: &str,
    seed: u64,
    worker_idx: u32,
    max_ticks: u64,
    bot_class: BotClass,
    scripted_inputs: Option<&InputScript>,
) -> Result<(SessionResult, BlueprintSessionStats), VerifyError> {
    let owned_default;
    let project = match project_override {
        Some(p) => p,
        None => {
            owned_default = compile_default_project()
                .map_err(|r| VerifyError::PlaytestFailed(format!("{:?}", r.diagnostics)))?;
            &owned_default
        }
    };
    let tile_size = project
        .levels
        .get(level_id)
        .map_or(16.0, |l| l.tile_size as f32);

    let mut sim = build_sim_from_project(project, level_id, seed)?;
    let (_, mut prev_hp, _, _) = find_player_info(&sim);

    let mut damage_taken_bp = 0i64;
    let mut violations: Vec<InvariantViolation> = Vec::new();
    let mut first_violation_tick: Option<Tick> = None;
    let mut coverage: BTreeSet<String> = BTreeSet::new();
    let mut won = false;
    let mut clear_ticks: Option<u64> = None;
    let mut fuzz_state = (InputFrame::neutral(0), 0u32);
    let mut ticks_run = 0u64;

    for _ in 0..max_ticks {
        let cur_tick = sim.tick();
        let mut rng = RngStream::new(seed, RngSubsystem::Ai, cur_tick);
        let frame = match bot_class {
            BotClass::Scripted => scripted_inputs
                .and_then(|s| s.frames_at(cur_tick).into_iter().next())
                .unwrap_or_else(|| InputFrame::neutral(0)),
            BotClass::Fuzz => choose_fuzz_input(&mut rng, &mut fuzz_state),
            BotClass::Search => choose_search_input(&sim, cur_tick, &mut rng),
        };

        let report = sim.step(&[frame]);
        ticks_run += 1;

        if !report.violations.is_empty() && first_violation_tick.is_none() {
            first_violation_tick = Some(report.tick);
        }
        violations.extend(report.violations);

        let recent_ev = report.events.last().map_or("none", |e| e.kind.as_str());
        let state_tag = if won { "cleared" } else { "active" };
        if let Some(fp) = sample_coverage(&sim, tile_size, state_tag, recent_ev) {
            coverage.insert(fp);
        }

        let (_, cur_hp, _, _) = find_player_info(&sim);
        if cur_hp < prev_hp {
            damage_taken_bp += prev_hp - cur_hp;
        }
        prev_hp = cur_hp;

        if !won && !has_alive_enemies(&sim) {
            won = true;
            clear_ticks = Some(report.tick.as_u64());
        }
        if cur_hp <= 0 || won {
            break;
        }
    }

    let final_hash = sim.last_hash();
    let violations_count = violations.len();

    let session = SessionResult {
        bot_class,
        worker_idx,
        seed,
        ticks_run,
        final_hash,
        first_violation_tick,
        violations,
        coverage_buckets: coverage.clone(),
        failures: Vec::new(),
        won,
    };
    let stats = BlueprintSessionStats {
        won,
        clear_ticks,
        damage_taken_bp,
        ticks_run,
        violations_count,
        final_hash,
        coverage_buckets: coverage,
    };
    Ok((session, stats))
}

/// Scripted regression bot replaying an [`InputScript`] against `aetheria-blueprint`.
pub struct ScriptedBlueprintBot {
    /// Target level ID.
    pub level_id: String,
    /// Input script to replay.
    pub script: InputScript,
}

impl BotPolicy for ScriptedBlueprintBot {
    fn run_session(&mut self, seed: u64, worker_idx: u32, max_ticks: u64) -> SessionResult {
        run_blueprint_session(
            None,
            &self.level_id,
            seed,
            worker_idx,
            max_ticks,
            BotClass::Scripted,
            Some(&self.script),
        )
        .map(|(s, _)| s)
        .unwrap_or_else(|_| empty_failed_session(BotClass::Scripted, worker_idx, seed))
    }
}

/// Coverage-guided fuzz bot driven by deterministic per-worker [`RngStream`].
pub struct FuzzBlueprintBot {
    /// Target level ID.
    pub level_id: String,
}

impl BotPolicy for FuzzBlueprintBot {
    fn run_session(&mut self, seed: u64, worker_idx: u32, max_ticks: u64) -> SessionResult {
        run_blueprint_session(
            None,
            &self.level_id,
            seed,
            worker_idx,
            max_ticks,
            BotClass::Fuzz,
            None,
        )
        .map(|(s, _)| s)
        .unwrap_or_else(|_| empty_failed_session(BotClass::Fuzz, worker_idx, seed))
    }
}

/// Goal-directed tactical search bot steering toward keys, doors, enemies, and exit.
pub struct SearchBlueprintBot {
    /// Target level ID.
    pub level_id: String,
}

impl BotPolicy for SearchBlueprintBot {
    fn run_session(&mut self, seed: u64, worker_idx: u32, max_ticks: u64) -> SessionResult {
        run_blueprint_session(
            None,
            &self.level_id,
            seed,
            worker_idx,
            max_ticks,
            BotClass::Search,
            None,
        )
        .map(|(s, _)| s)
        .unwrap_or_else(|_| empty_failed_session(BotClass::Search, worker_idx, seed))
    }
}

fn empty_failed_session(bot_class: BotClass, worker_idx: u32, seed: u64) -> SessionResult {
    SessionResult {
        bot_class,
        worker_idx,
        seed,
        ticks_run: 0,
        final_hash: StateHash::ZERO,
        first_violation_tick: None,
        violations: Vec::new(),
        coverage_buckets: BTreeSet::new(),
        failures: Vec::new(),
        won: false,
    }
}
