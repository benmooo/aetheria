//! Spawns a compiled Y-down blueprint level into ECS + `Rapier2dBackend`.

mod actors;
mod geometry;
#[cfg(test)]
mod tests;

pub use actors::spawn_pickup;

use aetheria_ecs::World;
use aetheria_math::canonicalize_f32;
use aetheria_physics::Rapier2dBackend;
use aetheria_spec::CompiledProject;

use crate::components::register_blueprint_components;
use crate::state::{BlueprintError, BlueprintState};
use actors::{spawn_enemy, spawn_key, spawn_player};
use geometry::{spawn_crate, spawn_door, spawn_merged_walls, spawn_rooms, spawn_spike};

/// Populates a fresh [`World`], [`Rapier2dBackend`], and [`BlueprintState`] from `level_id`.
pub fn spawn_level(
    project: &CompiledProject,
    level_id: &str,
    seed: u64,
) -> Result<(World, Rapier2dBackend, BlueprintState), BlueprintError> {
    let level = project
        .levels
        .get(level_id)
        .ok_or_else(|| BlueprintError::UnknownLevel(level_id.to_string()))?;

    let mut world = World::with_config(
        seed,
        project.manifest.simulation.tick_hz,
        project.manifest.simulation.entity_cap,
    );
    register_blueprint_components(&mut world);

    let mut physics = Rapier2dBackend::new();
    let tile_size = level.tile_size as f32;
    let level_w = level.width as f32 * tile_size;
    let level_h = level.height as f32 * tile_size;
    let mut state = BlueprintState::new(level.id.clone(), level_w, level_h);

    spawn_merged_walls(&mut world, &mut physics, level)?;
    spawn_rooms(&mut world, level);

    // Spawn entities in deterministic row-major Y-down order.
    for row in 0..level.height {
        for col in 0..level.width {
            let Some(tag) = level.tile_at(col, row) else {
                continue;
            };
            let cx = canonicalize_f32((col as f32 + 0.5) * tile_size);
            let cy = canonicalize_f32((row as f32 + 0.5) * tile_size);

            if tag == "spawn:player" {
                let id = spawn_player(&mut world, &mut physics, cx, cy)?;
                state.player_entity = Some(id);
            } else if let Some(enemy_id) = tag.strip_prefix("spawn:") {
                if let Some(enemy_def) = project.enemies.get(enemy_id) {
                    let id =
                        spawn_enemy(&mut world, &mut physics, enemy_id, enemy_def.hp_bp, cx, cy)?;
                    state.enemy_archetypes.insert(id, enemy_id.to_string());
                } else {
                    match enemy_id {
                        "crate_wood" => {
                            spawn_crate(&mut world, &mut physics, cx, cy)?;
                        }
                        "spike_hazard" => {
                            spawn_spike(&mut world, &mut physics, cx, cy)?;
                        }
                        key_id if key_id.starts_with("key_") => {
                            spawn_key(&mut world, &mut physics, key_id, cx, cy)?;
                        }
                        "coin_bronze" => {
                            spawn_pickup(&mut world, &mut physics, "coin_bronze", cx, cy)?;
                        }
                        "potion_small" => {
                            spawn_pickup(&mut world, &mut physics, "potion_small", cx, cy)?;
                        }
                        _ => {}
                    }
                }
            } else if let Some(req_key) = tag.strip_prefix("door_locked:") {
                let door_id = format!("door_{col}_{row}");
                spawn_door(
                    &mut world,
                    &mut physics,
                    door_id,
                    Some(req_key.to_string()),
                    None,
                    cx,
                    cy,
                    tile_size * 0.5,
                    false,
                )?;
            } else if tag == "door_exit" {
                let target_level = level
                    .connections
                    .iter()
                    .find(|c| c.door_id == level.exit)
                    .map(|c| c.target_level.clone());
                spawn_door(
                    &mut world,
                    &mut physics,
                    level.exit.clone(),
                    None,
                    target_level,
                    cx,
                    cy,
                    tile_size * 0.5,
                    true,
                )?;
            }
        }
    }

    Ok((world, physics, state))
}
