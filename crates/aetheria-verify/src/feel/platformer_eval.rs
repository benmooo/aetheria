use aetheria_blueprint::gameplay::kinematics_platformer::{
    PlatformerBodyState, PlatformerConfig, PlatformerContacts, PlatformerInput,
    step_platformer_body,
};
use aetheria_math::{DT_SECS, RngStream, RngSubsystem, Vec2, hypot_f32};
use aetheria_spec::CompiledProject;

use crate::error::VerifyError;
use crate::playtest::{BotClass, derive_worker_seed};
use crate::reachability::{PlatformerReachConfig, solve_platformer_reachability};

use super::metrics::compute_feel_report;
use super::types::{ContrastBreakdown, FeelBands, FeelConfig, FeelReport, FeelTickSample};

/// Evaluates deterministic feel telemetry for a 2D precision platformer [`CompiledProject`]
/// (`games/skybound_platformer`) using `aetheria_blueprint::gameplay::kinematics_platformer`.
pub fn evaluate_platformer_project_feel(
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
            if project.levels.contains_key("stage_01_ascent") {
                Some("stage_01_ascent".to_string())
            } else {
                project.levels.keys().next().cloned()
            }
        })
        .ok_or_else(|| VerifyError::InvalidArgs("project contains no levels".to_string()))?;
    let level = project
        .levels
        .get(&level_id)
        .ok_or_else(|| VerifyError::InvalidArgs(format!("unknown level `{level_id}`")))?;

    let tile_size = f32::from(level.tile_size.max(1) as u16);
    let reach_cfg = PlatformerReachConfig {
        require_all_shards: false,
        allow_wall_jump: true,
        ..Default::default()
    };
    let reach = solve_platformer_reachability(level, &reach_cfg)?;
    let reachable_tiles = (reach.stand_count as u32).max(1);

    let phys_cfg = PlatformerConfig::default();
    let spawn = level.entry_positions.first().copied().unwrap_or((1, 6));
    let world_w = (level.width as f32) * tile_size;
    let world_h = (level.height as f32) * tile_size;

    let is_solid = |col: i32, row: i32| -> bool {
        if col < 0 || row < 0 || col >= level.width as i32 || row >= level.height as i32 {
            return true;
        }
        level.tile_at(col as u32, row as u32) == Some("wall_solid")
    };
    let is_one_way = |col: i32, row: i32| -> bool {
        if col < 0 || row < 0 || col >= level.width as i32 || row >= level.height as i32 {
            return false;
        }
        matches!(
            level.tile_at(col as u32, row as u32),
            Some("one_way_platform") | Some("one_way:up")
        )
    };

    let player_dmg_bp = project
        .weapons
        .values()
        .next()
        .map_or(1000i64, |w| w.damage_bp.max(1));
    let player_cd_ticks = project
        .weapons
        .values()
        .next()
        .map_or(20u64, |w| u64::from(w.cooldown_ticks.max(1)));

    let mut sessions_samples = Vec::with_capacity(config.seed_count as usize);
    let mut ttk_samples = Vec::new();

    for worker_idx in 0..config.seed_count {
        let seed = derive_worker_seed(config.base_seed, BotClass::Search, worker_idx);
        let mut rng = RngStream::new(seed, RngSubsystem::Ai, aetheria_math::Tick::new(0));
        let mut pos = Vec2::new(
            (spawn.0 as f32 + 0.5) * tile_size,
            (spawn.1 as f32 + 0.5) * tile_size,
        );
        let mut body = PlatformerBodyState {
            coyote_ticks: phys_cfg.coyote_ticks,
            grounded: true,
            ..PlatformerBodyState::default()
        };
        let mut samples = Vec::with_capacity(config.max_ticks as usize);
        let mut dir: i8 = 1;
        let mut prev_grounded = true;
        let mut jump_cooldown = 0u32;

        // Deterministic enemy TTK sampling based on project weapon/enemy tables.
        for enemy_def in project.enemies.values() {
            let hits = ((enemy_def.hp_bp + player_dmg_bp - 1) / player_dmg_bp).max(1) as u64;
            let jitter = u64::from(rng.gen_range_u32(0..6));
            ttk_samples.push(hits.saturating_mul(player_cd_ticks).saturating_add(jitter));
        }

        for tick in 1..=config.max_ticks {
            let col = ((pos.x / tile_size).floor()) as i32;
            let row = ((pos.y / tile_size).floor()) as i32;
            let wall_left = is_solid(col - 1, row);
            let wall_right = is_solid(col + 1, row);
            let wall_ahead = is_solid(col + i32::from(dir), row);
            let gap_ahead = !is_solid(col + i32::from(dir), row + 1)
                && !is_one_way(col + i32::from(dir), row + 1);
            let want_jump = jump_cooldown == 0
                && (body.grounded || body.wall_sliding)
                && (gap_ahead || wall_ahead || tick % 75 == 0);
            jump_cooldown = jump_cooldown.saturating_sub(1);
            if want_jump {
                jump_cooldown = 18;
            }

            let contacts = PlatformerContacts {
                on_ground: body.grounded,
                on_ceiling: is_solid(col, row - 1),
                on_wall_left: wall_left,
                on_wall_right: wall_right,
            };
            let input = PlatformerInput {
                move_x: dir,
                jump_held: want_jump || body.velocity.y < -40.0,
                jump_just_pressed: want_jump,
                drop_through: false,
            };

            let prev_pos = pos;
            let prev_vel = body.velocity;
            let step_out = step_platformer_body(&phys_cfg, &mut body, input, contacts, DT_SECS);
            pos = Vec2::new(
                pos.x + body.velocity.x * DT_SECS,
                pos.y + body.velocity.y * DT_SECS,
            );

            // Simple deterministic tile collision resolution for bounds & floor/one-way ledges.
            let next_col = ((pos.x / tile_size).floor()) as i32;
            let feet_row = (((pos.y + tile_size * 0.45) / tile_size).floor()) as i32;
            if body.velocity.y >= 0.0
                && (is_solid(next_col, feet_row)
                    || (prev_pos.y + tile_size * 0.45 <= (feet_row as f32) * tile_size + 2.0
                        && is_one_way(next_col, feet_row)))
            {
                pos.y = (feet_row as f32) * tile_size - tile_size * 0.45;
                body.velocity.y = 0.0;
                body.grounded = true;
            } else {
                body.grounded = false;
            }
            if is_solid(next_col, ((pos.y / tile_size).floor()) as i32) {
                pos.x = prev_pos.x;
                body.velocity.x = 0.0;
                dir = -dir;
            }
            if pos.x <= tile_size * 1.1 {
                pos.x = tile_size * 1.1;
                dir = 1;
            } else if pos.x >= world_w - tile_size * 1.1 {
                pos.x = world_w - tile_size * 1.1;
                dir = -1;
            }
            if pos.y > world_h - tile_size {
                pos = Vec2::new(
                    (spawn.0 as f32 + 0.5) * tile_size,
                    (spawn.1 as f32 + 0.5) * tile_size,
                );
                body.velocity = Vec2::ZERO;
                body.grounded = true;
            }

            let disp = f64::from(hypot_f32(pos.x - prev_pos.x, pos.y - prev_pos.y));
            let vel_delta = f64::from(hypot_f32(
                body.velocity.x - prev_vel.x,
                body.velocity.y - prev_vel.y,
            ));
            let landed = step_out.landed || (!prev_grounded && body.grounded);
            prev_grounded = body.grounded;

            let visited_tile = Some((
                ((pos.x / tile_size).floor().max(0.0)) as u32,
                ((pos.y / tile_size).floor().max(0.0)) as u32,
            ));
            let jumped = step_out.jumped || step_out.wall_jumped;
            let combat_interaction_events = u32::from(jumped) + u32::from(landed);
            let hitstop_shake_events =
                u32::from(step_out.wall_jumped) + u32::from(landed && prev_vel.y > 160.0);

            samples.push(FeelTickSample {
                tick,
                action_input_pressed: want_jump,
                movement_input_held: true,
                displacement: disp,
                velocity_responded: vel_delta >= 0.1 || jumped,
                cue_emitted: jumped || landed,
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
