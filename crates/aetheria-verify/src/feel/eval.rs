use std::collections::BTreeMap;
use std::path::Path;

use aetheria_blueprint::{
    Health, Tags, Transform2D, Velocity, blueprint_schema_registry, compile_default_project,
};
use aetheria_math::{RngStream, RngSubsystem, hypot_f32};
use aetheria_sim::{
    BUTTON_DASH, BUTTON_INTERACT, BUTTON_PRIMARY, BUTTON_SECONDARY, BUTTON_USE_ITEM, InputFrame,
    SimRunner,
};
use aetheria_spec::{CompiledProject, compile_project};

use crate::blueprint_bots::build_sim_from_project;
use crate::error::VerifyError;
use crate::playtest::{BotClass, derive_worker_seed};

use super::metrics::{
    compute_feel_report, compute_palette_contrast_from_files, count_reachable_walkable_tiles,
    wcag_contrast_ratio,
};
use super::platformer_eval::evaluate_platformer_project_feel;
use super::types::{
    ContrastBreakdown, FeelBands, FeelConfig, FeelReport, FeelTickSample, load_feel_bands,
};

/// Action bits monitored for input-to-cue latency (excludes neutral movement).
const ACTION_BUTTON_MASK: u16 =
    BUTTON_PRIMARY | BUTTON_SECONDARY | BUTTON_DASH | BUTTON_INTERACT | BUTTON_USE_ITEM;

/// Default combat/interaction event kinds counted in `pacing_intensity_curve`.
const DEFAULT_COMBAT_EVENTS: &[&str] = &[
    "damage_applied",
    "enemy_killed",
    "crate_broken",
    "player_dash",
    "key_picked",
    "door_unlocked",
    "shard_picked",
    "exit_reached",
    "jump",
    "land",
];

/// Default presentation cue IDs counted as active feedback/hitstop/shake.
const DEFAULT_SHAKE_CUE_IDS: &[&str] = &["camera_shake", "hitstop", "screen_shake"];

/// Loads all `.toml` files under `project_dir` into a canonically sorted `BTreeMap`.
pub fn load_project_toml_files(
    project_dir: &Path,
) -> Result<BTreeMap<String, String>, VerifyError> {
    let mut out = BTreeMap::new();
    collect_toml_recursive(project_dir, project_dir, &mut out)?;
    Ok(out)
}

fn collect_toml_recursive(
    root: &Path,
    dir: &Path,
    out: &mut BTreeMap<String, String>,
) -> Result<(), VerifyError> {
    let mut entries: Vec<_> = std::fs::read_dir(dir)
        .map_err(|e| VerifyError::InvalidArgs(format!("failed to read {}: {e}", dir.display())))?
        .collect::<Result<Vec<_>, _>>()
        .map_err(|e| {
            VerifyError::InvalidArgs(format!("failed to iterate {}: {e}", dir.display()))
        })?;
    entries.sort_by_key(|e| e.path());

    for entry in entries {
        let path = entry.path();
        if path.is_dir() {
            collect_toml_recursive(root, &path, out)?;
        } else if path.extension().and_then(|s| s.to_str()) == Some("toml") {
            let rel = path
                .strip_prefix(root)
                .map_err(|e| VerifyError::InvalidArgs(e.to_string()))?
                .to_string_lossy()
                .replace('\\', "/");
            let content = std::fs::read_to_string(&path).map_err(|e| {
                VerifyError::InvalidArgs(format!("failed to read {}: {e}", path.display()))
            })?;
            out.insert(rel, content);
        }
    }
    Ok(())
}

/// Evaluates deterministic game-feel telemetry on a project directory
/// (`games/crypt_roguelike` or `games/skybound_platformer`).
pub fn evaluate_project_feel(
    project_dir: &Path,
    config: &FeelConfig,
) -> Result<FeelReport, VerifyError> {
    let files = load_project_toml_files(project_dir)?;
    let bands = match &config.bands_override {
        Some(b) => b.clone(),
        None => load_feel_bands(project_dir)?,
    };
    let contrast = compute_palette_contrast_from_files(&files);
    let registry = blueprint_schema_registry();
    let project = compile_project(&files, Some(&registry)).map_err(|r| {
        VerifyError::PlaytestFailed(format!(
            "spec compile failed for {}: {:?}",
            project_dir.display(),
            r.diagnostics
        ))
    })?;

    let is_platformer = project.manifest.project.blueprint.contains("gameplay")
        || project.manifest.project.id.contains("platformer")
        || project.levels.values().any(|l| {
            l.tiles
                .iter()
                .any(|t| t == "one_way_platform" || t == "air")
        });

    if is_platformer {
        evaluate_platformer_project_feel(&project, config, contrast, &bands)
    } else {
        evaluate_roguelike_project_feel(&project, config, contrast, &bands)
    }
}

/// Evaluates deterministic feel telemetry for a top-down roguelike [`CompiledProject`].
pub fn evaluate_roguelike_project_feel(
    project: &CompiledProject,
    config: &FeelConfig,
    contrast: ContrastBreakdown,
    bands: &FeelBands,
) -> Result<FeelReport, VerifyError> {
    if config.seed_count == 0 {
        return Err(VerifyError::InvalidArgs(
            "seed_count must be >= 1".to_string(),
        ));
    }
    let level_id = config
        .level_id
        .clone()
        .or_else(|| {
            if project.levels.contains_key("floor_01_hub") {
                Some("floor_01_hub".to_string())
            } else {
                project.levels.keys().next().cloned()
            }
        })
        .ok_or_else(|| VerifyError::InvalidArgs("project contains no levels".to_string()))?;
    let level = project
        .levels
        .get(&level_id)
        .ok_or_else(|| VerifyError::InvalidArgs(format!("unknown level `{level_id}`")))?;
    let tile_size = f64::from(level.tile_size.max(1));
    let reachable_tiles = count_reachable_walkable_tiles(level);

    let mut sessions_samples = Vec::with_capacity(config.seed_count as usize);
    let mut ttk_samples = Vec::new();

    for worker_idx in 0..config.seed_count {
        let seed = derive_worker_seed(config.base_seed, BotClass::Search, worker_idx);
        let mut sim = build_sim_from_project(project, &level_id, seed)?;
        let mut samples = Vec::with_capacity(config.max_ticks as usize);
        let mut enemy_first_dmg: BTreeMap<u32, u64> = BTreeMap::new();
        let mut prev_pos: Option<(f32, f32)> = None;
        let mut prev_vel: Option<(f32, f32)> = None;
        let mut stuck_streak: u32 = 0;
        let mut evade_ticks: u32 = 0;
        let mut evade_dir: (i8, i8) = (0, 0);
        let mut evade_count: u32 = 0;

        for _ in 0..config.max_ticks {
            let tick = sim.tick();
            let mut rng = RngStream::new(seed, RngSubsystem::Ai, tick);
            let mut frame = choose_feel_roguelike_input(&sim, tick.as_u64(), &mut rng);
            if evade_ticks > 0 {
                frame.move_x = evade_dir.0;
                frame.move_y = evade_dir.1;
                evade_ticks -= 1;
            }

            let (p_before, v_before) = find_player_kinematics(&sim);
            if prev_pos.is_none() {
                prev_pos = p_before;
            }
            if prev_vel.is_none() {
                prev_vel = v_before;
            }

            let report = sim.step(&[frame]);
            let (p_after, v_after) = find_player_kinematics(&sim);

            let displacement = match (prev_pos, p_after) {
                (Some((x0, y0)), Some((x1, y1))) => f64::from(hypot_f32(x1 - x0, y1 - y0)),
                _ => 0.0,
            };
            let vel_delta = match (prev_vel, v_after) {
                (Some((vx0, vy0)), Some((vx1, vy1))) => f64::from(hypot_f32(vx1 - vx0, vy1 - vy0)),
                _ => 0.0,
            };
            prev_pos = p_after;
            prev_vel = v_after;

            let movement_held = frame.move_x != 0 || frame.move_y != 0;
            if movement_held && displacement < bands.stuck_displacement_epsilon {
                stuck_streak = stuck_streak.saturating_add(1);
                if stuck_streak >= 4 {
                    const ESCAPE_DIRS: [(i8, i8); 8] = [
                        (0, 1),
                        (-1, 1),
                        (-1, 0),
                        (-1, -1),
                        (0, -1),
                        (1, -1),
                        (1, 0),
                        (1, 1),
                    ];
                    let base_idx = (worker_idx as usize
                        + evade_count as usize
                        + (tick.as_u64() as usize / 16))
                        % ESCAPE_DIRS.len();
                    let mut chosen = ESCAPE_DIRS[base_idx];
                    if chosen == (frame.move_x, frame.move_y) {
                        chosen = ESCAPE_DIRS[(base_idx + 2) % ESCAPE_DIRS.len()];
                    }
                    evade_dir = chosen;
                    evade_ticks = 18;
                    evade_count = evade_count.saturating_add(1);
                    stuck_streak = 0;
                }
            } else {
                stuck_streak = 0;
            }

            let visited_tile = p_after.map(|(px, py)| {
                (
                    ((f64::from(px) / tile_size).floor().max(0.0)) as u32,
                    ((f64::from(py) / tile_size).floor().max(0.0)) as u32,
                )
            });

            let mut combat_interaction_events = 0u32;
            for ev in &report.events {
                if DEFAULT_COMBAT_EVENTS.contains(&ev.kind.as_str()) {
                    combat_interaction_events += 1;
                }
                if ev.kind == "damage_applied"
                    && let Some(target) = ev.target_entity
                {
                    let is_enemy = sim
                        .world()
                        .get::<Tags>(target)
                        .is_some_and(|t| t.0.contains("enemy"));
                    if is_enemy {
                        enemy_first_dmg
                            .entry(target.index)
                            .or_insert(report.tick.as_u64());
                    }
                }
                if ev.kind == "enemy_killed"
                    && let Some(target) = ev.target_entity
                    && let Some(start) = enemy_first_dmg.remove(&target.index)
                {
                    ttk_samples.push(report.tick.as_u64().saturating_sub(start).max(1));
                }
            }

            let hitstop_shake_events = report
                .presentation_cues
                .iter()
                .filter(|c| DEFAULT_SHAKE_CUE_IDS.contains(&c.cue_id.as_str()))
                .count() as u32;

            samples.push(FeelTickSample {
                tick: report.tick.as_u64(),
                action_input_pressed: (frame.buttons & ACTION_BUTTON_MASK) != 0,
                movement_input_held: frame.move_x != 0 || frame.move_y != 0,
                displacement,
                velocity_responded: vel_delta >= 0.1 || displacement >= 0.1,
                cue_emitted: !report.presentation_cues.is_empty(),
                hitstop_shake_events,
                combat_interaction_events,
                visited_tile,
            });
        }
        sessions_samples.push(samples);
    }

    Ok(compute_feel_report(
        &project.manifest.project.id,
        &level_id,
        config.base_seed,
        &sessions_samples,
        &ttk_samples,
        reachable_tiles,
        contrast,
        bands,
    ))
}

/// Evaluates deterministic feel telemetry for the embedded default roguelike blueprint.
pub fn evaluate_default_roguelike_feel(config: &FeelConfig) -> Result<FeelReport, VerifyError> {
    let project = compile_default_project()
        .map_err(|r| VerifyError::PlaytestFailed(format!("{:?}", r.diagnostics)))?;
    let bands = config.bands_override.clone().unwrap_or_default();
    let contrast = ContrastBreakdown {
        hud_median: wcag_contrast_ratio((226, 232, 240), (15, 23, 42)),
        actor_median: wcag_contrast_ratio((56, 189, 248), (15, 23, 42)),
        source: "spec_palette".to_string(),
    };
    evaluate_roguelike_project_feel(&project, config, contrast, &bands)
}

type PlayerKinematics = (Option<(f32, f32)>, Option<(f32, f32)>);

fn find_player_kinematics(sim: &aetheria_sim::SimWorld) -> PlayerKinematics {
    let world = sim.world();
    for eid in world.alive_entities() {
        let Some(tags) = world.get::<Tags>(eid) else {
            continue;
        };
        if !tags.0.contains("player") {
            continue;
        }
        let pos = world.get::<Transform2D>(eid).map(|tf| (tf.x, tf.y));
        let vel = world.get::<Velocity>(eid).map(|v| (v.vx, v.vy));
        return (pos, vel);
    }
    (None, None)
}

fn choose_feel_roguelike_input(
    sim: &aetheria_sim::SimWorld,
    tick: u64,
    rng: &mut RngStream,
) -> InputFrame {
    let world = sim.world();
    let mut player_pos: Option<(f32, f32)> = None;
    let mut player_hp = 10_000i64;
    let mut player_max_hp = 10_000i64;
    for eid in world.alive_entities() {
        if world
            .get::<Tags>(eid)
            .is_some_and(|t| t.0.contains("player"))
        {
            player_pos = world.get::<Transform2D>(eid).map(|tf| (tf.x, tf.y));
            if let Some(h) = world.get::<Health>(eid) {
                player_hp = h.hp_bp;
                player_max_hp = h.max_hp_bp.max(1);
            }
            break;
        }
    }
    let Some((px, py)) = player_pos else {
        return InputFrame::neutral(0);
    };

    let mut nearest_enemy: Option<(f32, f32, f32)> = None;
    for eid in world.alive_entities() {
        let Some(tf) = world.get::<Transform2D>(eid) else {
            continue;
        };
        if world
            .get::<Tags>(eid)
            .is_some_and(|t| t.0.contains("enemy"))
            && world.get::<Health>(eid).is_some_and(|h| h.hp_bp > 0)
        {
            let d = hypot_f32(tf.x - px, tf.y - py);
            if nearest_enemy.is_none_or(|(best, _, _)| d < best) {
                nearest_enemy = Some((d, tf.x, tf.y));
            }
        }
    }

    let (dx, dy, has_enemy) = match nearest_enemy {
        Some((_, ex, ey)) => (ex - px, ey - py, true),
        None => {
            let phase = (tick / 90) % 4;
            match phase {
                0 => (32.0, 0.0, false),
                1 => (0.0, 32.0, false),
                2 => (-32.0, 0.0, false),
                _ => (0.0, -32.0, false),
            }
        }
    };
    let len = hypot_f32(dx, dy).max(1e-4);
    let ax = ((dx / len) * 32767.0).clamp(-32767.0, 32767.0) as i16;
    let ay = ((dy / len) * 32767.0).clamp(-32767.0, 32767.0) as i16;
    let mx = if dx > 6.0 {
        1
    } else if dx < -6.0 {
        -1
    } else {
        0
    };
    let my = if dy > 6.0 {
        1
    } else if dy < -6.0 {
        -1
    } else {
        0
    };
    let _ = rng.gen_range_u32(0..2);

    let mut buttons = BUTTON_INTERACT;
    if (has_enemy && tick.is_multiple_of(8)) || tick.is_multiple_of(24) {
        buttons |= BUTTON_PRIMARY;
    }
    if tick.is_multiple_of(45) {
        buttons |= BUTTON_DASH;
    }
    if player_hp * 2 < player_max_hp && tick.is_multiple_of(30) {
        buttons |= BUTTON_USE_ITEM;
    }
    InputFrame::new(0, mx, my, ax, ay, buttons)
}
