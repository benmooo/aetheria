//! Spawns a compiled Y-down blueprint level into ECS + `Rapier2dBackend`.

use std::collections::BTreeMap;

use aetheria_ecs::{EntityId, World};
use aetheria_math::{Vec2, canonicalize_f32};
use aetheria_physics::{
    BodyDesc, BodyKind, ColliderDesc, ColliderShape, CollisionFilter, PhysicsBackend,
    Rapier2dBackend,
};
use aetheria_spec::{CompiledLevel, CompiledProject};

use crate::components::{
    AiBrain, AiState, Collider2D, ColliderShapeKind, Cooldowns, Door, Health, Inventory, KeyItem,
    PrefabRef, RoomBounds, RoomState, Stamina, StatusEffects, Tags, Transform2D, Velocity,
    WeaponLoadout, register_blueprint_components,
};
use crate::state::{
    BlueprintError, BlueprintState, LAYER_CRATE, LAYER_DOOR, LAYER_ENEMY, LAYER_HAZARD,
    LAYER_PICKUP, LAYER_PLAYER, LAYER_PROJECTILE_ENEMY, LAYER_PROJECTILE_PLAYER, LAYER_WORLD,
    entity_key,
};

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

fn make_body(kind: BodyKind, x: f32, y: f32, linear_damping: f32, ccd_enabled: bool) -> BodyDesc {
    BodyDesc {
        kind,
        position: Vec2::new(x, y),
        rotation: 0.0,
        linear_velocity: Vec2::ZERO,
        angular_velocity: 0.0,
        linear_damping,
        angular_damping: 0.0,
        lock_rotation: true,
        ccd_enabled,
        can_sleep: false,
    }
}

fn make_collider(shape: ColliderShape, filter: CollisionFilter, is_sensor: bool) -> ColliderDesc {
    ColliderDesc {
        shape,
        offset: Vec2::ZERO,
        filter,
        is_sensor,
        friction: 0.0,
        restitution: 0.0,
        density: 1.0,
        active_events: true,
    }
}

/// Merges contiguous horizontal wall tiles (`wall_solid`) into single fixed `Cuboid` colliders
/// for better solver stability and high headless throughput.
fn spawn_merged_walls(
    world: &mut World,
    physics: &mut Rapier2dBackend,
    level: &CompiledLevel,
) -> Result<(), BlueprintError> {
    let ts = level.tile_size as f32;
    for row in 0..level.height {
        let mut col = 0u32;
        while col < level.width {
            if level.tile_at(col, row) != Some("wall_solid") {
                col += 1;
                continue;
            }
            let start = col;
            while col < level.width && level.tile_at(col, row) == Some("wall_solid") {
                col += 1;
            }
            let run_len = (col - start) as f32;
            let half_w = canonicalize_f32(run_len * ts * 0.5);
            let half_h = canonicalize_f32(ts * 0.5);
            let cx = canonicalize_f32(start as f32 * ts + half_w);
            let cy = canonicalize_f32(row as f32 * ts + half_h);

            let id = world.spawn()?;
            world.insert(id, Transform2D::new(cx, cy, 0.0))?;
            world.insert(id, Tags::from_items(["wall_solid"]))?;
            world.insert(
                id,
                Collider2D {
                    shape: ColliderShapeKind::Cuboid,
                    radius: 0.0,
                    half_width: half_w,
                    half_height: half_h,
                    layer: "world".to_string(),
                    mask: vec![
                        "player".to_string(),
                        "enemy".to_string(),
                        "projectile_player".to_string(),
                        "projectile_enemy".to_string(),
                    ],
                    is_sensor: false,
                },
            )?;
            let body = make_body(BodyKind::Fixed, cx, cy, 0.0, false);
            let collider = make_collider(
                ColliderShape::Cuboid {
                    half_width: half_w,
                    half_height: half_h,
                },
                CollisionFilter {
                    memberships: LAYER_WORLD,
                    mask: LAYER_PLAYER
                        | LAYER_ENEMY
                        | LAYER_PROJECTILE_PLAYER
                        | LAYER_PROJECTILE_ENEMY
                        | LAYER_CRATE,
                },
                false,
            );
            physics.add_body(entity_key(id), body, collider)?;
        }
    }
    Ok(())
}

/// Spawns `world.room_bounds` entities (4 quadrants for `floor_01_benchmark`, 1 room otherwise).
fn spawn_rooms(world: &mut World, level: &CompiledLevel) {
    let ts = level.tile_size as f32;
    let w = level.width as f32 * ts;
    let h = level.height as f32 * ts;

    if level.width >= 32 && level.height >= 20 {
        let mid_x = canonicalize_f32((level.width / 2) as f32 * ts);
        let mid_y = canonicalize_f32((level.height / 2) as f32 * ts);
        let quads = [
            ("room_nw", 0.0, 0.0, mid_x, mid_y),
            ("room_ne", mid_x, 0.0, w - mid_x, mid_y),
            ("room_sw", 0.0, mid_y, mid_x, h - mid_y),
            ("room_se", mid_x, mid_y, w - mid_x, h - mid_y),
        ];
        for (room_id, x, y, rw, rh) in quads {
            if let Ok(id) = world.spawn() {
                let _ = world.insert(
                    id,
                    RoomBounds {
                        room_id: room_id.to_string(),
                        x,
                        y,
                        w: rw,
                        h: rh,
                        state: RoomState::Unvisited,
                    },
                );
            }
        }
    } else if let Ok(id) = world.spawn() {
        let _ = world.insert(
            id,
            RoomBounds {
                room_id: "room_main".to_string(),
                x: 0.0,
                y: 0.0,
                w,
                h,
                state: RoomState::Unvisited,
            },
        );
    }
}

fn spawn_player(
    world: &mut World,
    physics: &mut Rapier2dBackend,
    x: f32,
    y: f32,
) -> Result<EntityId, BlueprintError> {
    let id = world.spawn()?;
    world.insert(id, Transform2D::new(x, y, 0.0))?;
    world.insert(id, Velocity::ZERO)?;
    world.insert(id, Tags::from_items(["actor", "player"]))?;
    world.insert(
        id,
        PrefabRef {
            prefab_id: "player".to_string(),
        },
    )?;
    world.insert(
        id,
        Collider2D {
            shape: ColliderShapeKind::Circle,
            radius: 6.0,
            half_width: 0.0,
            half_height: 0.0,
            layer: "player".to_string(),
            mask: vec![
                "world".to_string(),
                "enemy".to_string(),
                "pickup".to_string(),
                "door".to_string(),
                "hazard".to_string(),
                "crate".to_string(),
            ],
            is_sensor: false,
        },
    )?;
    world.insert(id, Health::full(10_000))?;
    world.insert(
        id,
        Stamina {
            stamina_bp: 10_000,
            max_stamina_bp: 10_000,
            regen_per_tick_bp: 120,
        },
    )?;
    world.insert(
        id,
        WeaponLoadout {
            weapon_id: "pulse_carbine".to_string(),
            burst_remaining: 0,
        },
    )?;
    world.insert(id, Cooldowns::default())?;
    world.insert(id, StatusEffects::default())?;
    let mut items = BTreeMap::new();
    items.insert("potion_small".to_string(), 2);
    world.insert(
        id,
        Inventory {
            gold_bp: 0,
            keys: std::collections::BTreeSet::new(),
            items,
        },
    )?;

    let body = make_body(BodyKind::Dynamic, x, y, 0.0, true);
    let collider = make_collider(
        ColliderShape::Circle { radius: 6.0 },
        CollisionFilter {
            memberships: LAYER_PLAYER,
            mask: LAYER_WORLD
                | LAYER_ENEMY
                | LAYER_PROJECTILE_ENEMY
                | LAYER_PICKUP
                | LAYER_DOOR
                | LAYER_HAZARD
                | LAYER_CRATE,
        },
        false,
    );
    physics.add_body(entity_key(id), body, collider)?;
    Ok(id)
}

fn spawn_enemy(
    world: &mut World,
    physics: &mut Rapier2dBackend,
    archetype_id: &str,
    hp_bp: i64,
    x: f32,
    y: f32,
) -> Result<EntityId, BlueprintError> {
    let radius = match archetype_id {
        "dasher_mite" => 5.0,
        "turret_orb" => 7.0,
        _ => 6.0,
    };
    let kind = if archetype_id == "turret_orb" {
        BodyKind::Fixed
    } else {
        BodyKind::Dynamic
    };
    let id = world.spawn()?;
    world.insert(id, Transform2D::new(x, y, 0.0))?;
    world.insert(id, Velocity::ZERO)?;
    world.insert(id, Tags::from_items(["actor", "enemy", archetype_id]))?;
    world.insert(
        id,
        PrefabRef {
            prefab_id: archetype_id.to_string(),
        },
    )?;
    world.insert(
        id,
        Collider2D {
            shape: ColliderShapeKind::Circle,
            radius,
            half_width: 0.0,
            half_height: 0.0,
            layer: "enemy".to_string(),
            mask: vec![
                "world".to_string(),
                "player".to_string(),
                "projectile_player".to_string(),
                "door".to_string(),
                "crate".to_string(),
            ],
            is_sensor: false,
        },
    )?;
    world.insert(id, Health::full(hp_bp))?;
    world.insert(id, Cooldowns::default())?;
    world.insert(id, StatusEffects::default())?;
    world.insert(
        id,
        AiBrain {
            state: AiState::Idle,
            state_ticks: 0,
            target: None,
        },
    )?;

    let body = make_body(kind, x, y, 2.0, kind == BodyKind::Dynamic);
    let collider = make_collider(
        ColliderShape::Circle { radius },
        CollisionFilter {
            memberships: LAYER_ENEMY,
            mask: LAYER_WORLD | LAYER_PLAYER | LAYER_PROJECTILE_PLAYER | LAYER_DOOR | LAYER_CRATE,
        },
        false,
    );
    physics.add_body(entity_key(id), body, collider)?;
    Ok(id)
}

fn spawn_crate(
    world: &mut World,
    physics: &mut Rapier2dBackend,
    x: f32,
    y: f32,
) -> Result<EntityId, BlueprintError> {
    let id = world.spawn()?;
    world.insert(id, Transform2D::new(x, y, 0.0))?;
    world.insert(id, Tags::from_items(["crate", "destructible"]))?;
    world.insert(
        id,
        PrefabRef {
            prefab_id: "crate_wood".to_string(),
        },
    )?;
    world.insert(id, Health::full(1_200))?;
    world.insert(
        id,
        Collider2D {
            shape: ColliderShapeKind::Cuboid,
            radius: 0.0,
            half_width: 6.0,
            half_height: 6.0,
            layer: "crate".to_string(),
            mask: vec![
                "world".to_string(),
                "player".to_string(),
                "enemy".to_string(),
                "projectile_player".to_string(),
            ],
            is_sensor: false,
        },
    )?;

    let body = make_body(BodyKind::Fixed, x, y, 0.0, false);
    let collider = make_collider(
        ColliderShape::Cuboid {
            half_width: 6.0,
            half_height: 6.0,
        },
        CollisionFilter {
            memberships: LAYER_CRATE,
            mask: LAYER_WORLD | LAYER_PLAYER | LAYER_ENEMY | LAYER_PROJECTILE_PLAYER,
        },
        false,
    );
    physics.add_body(entity_key(id), body, collider)?;
    Ok(id)
}

fn spawn_spike(
    world: &mut World,
    physics: &mut Rapier2dBackend,
    x: f32,
    y: f32,
) -> Result<EntityId, BlueprintError> {
    let id = world.spawn()?;
    world.insert(id, Transform2D::new(x, y, 0.0))?;
    world.insert(id, Tags::from_items(["hazard", "spike"]))?;
    world.insert(
        id,
        PrefabRef {
            prefab_id: "spike_hazard".to_string(),
        },
    )?;
    world.insert(
        id,
        Collider2D {
            shape: ColliderShapeKind::Cuboid,
            radius: 0.0,
            half_width: 6.0,
            half_height: 6.0,
            layer: "hazard".to_string(),
            mask: vec!["player".to_string()],
            is_sensor: true,
        },
    )?;

    let body = make_body(BodyKind::Fixed, x, y, 0.0, false);
    let collider = make_collider(
        ColliderShape::Cuboid {
            half_width: 6.0,
            half_height: 6.0,
        },
        CollisionFilter {
            memberships: LAYER_HAZARD,
            mask: LAYER_PLAYER,
        },
        true,
    );
    physics.add_body(entity_key(id), body, collider)?;
    Ok(id)
}

fn spawn_key(
    world: &mut World,
    physics: &mut Rapier2dBackend,
    key_id: &str,
    x: f32,
    y: f32,
) -> Result<EntityId, BlueprintError> {
    let id = world.spawn()?;
    world.insert(id, Transform2D::new(x, y, 0.0))?;
    world.insert(id, Tags::from_items(["pickup", "key"]))?;
    world.insert(
        id,
        PrefabRef {
            prefab_id: key_id.to_string(),
        },
    )?;
    world.insert(
        id,
        KeyItem {
            key_id: key_id.to_string(),
        },
    )?;
    world.insert(
        id,
        Collider2D {
            shape: ColliderShapeKind::Circle,
            radius: 5.0,
            half_width: 0.0,
            half_height: 0.0,
            layer: "pickup".to_string(),
            mask: vec!["player".to_string()],
            is_sensor: true,
        },
    )?;

    let body = make_body(BodyKind::Fixed, x, y, 0.0, false);
    let collider = make_collider(
        ColliderShape::Circle { radius: 5.0 },
        CollisionFilter {
            memberships: LAYER_PICKUP,
            mask: LAYER_PLAYER,
        },
        true,
    );
    physics.add_body(entity_key(id), body, collider)?;
    Ok(id)
}

/// Spawns a collectible pickup (`coin_bronze` or `potion_small`) into both ECS and physics.
pub fn spawn_pickup(
    world: &mut World,
    physics: &mut Rapier2dBackend,
    item_id: &str,
    x: f32,
    y: f32,
) -> Result<EntityId, BlueprintError> {
    let radius = if item_id == "potion_small" { 5.0 } else { 4.0 };
    let tag = if item_id == "potion_small" {
        "potion"
    } else {
        "coin"
    };
    let id = world.spawn()?;
    world.insert(id, Transform2D::new(x, y, 0.0))?;
    world.insert(id, Tags::from_items(["pickup", tag]))?;
    world.insert(
        id,
        PrefabRef {
            prefab_id: item_id.to_string(),
        },
    )?;
    world.insert(
        id,
        Collider2D {
            shape: ColliderShapeKind::Circle,
            radius,
            half_width: 0.0,
            half_height: 0.0,
            layer: "pickup".to_string(),
            mask: vec!["player".to_string()],
            is_sensor: true,
        },
    )?;

    let body = make_body(BodyKind::Fixed, x, y, 0.0, false);
    let collider = make_collider(
        ColliderShape::Circle { radius },
        CollisionFilter {
            memberships: LAYER_PICKUP,
            mask: LAYER_PLAYER,
        },
        true,
    );
    physics.add_body(entity_key(id), body, collider)?;
    Ok(id)
}

#[allow(clippy::too_many_arguments)]
fn spawn_door(
    world: &mut World,
    physics: &mut Rapier2dBackend,
    door_id: String,
    required_key: Option<String>,
    target_level: Option<String>,
    x: f32,
    y: f32,
    half_extent: f32,
    is_sensor: bool,
) -> Result<EntityId, BlueprintError> {
    let id = world.spawn()?;
    world.insert(id, Transform2D::new(x, y, 0.0))?;
    world.insert(id, Tags::from_items(["door"]))?;
    world.insert(
        id,
        Door {
            door_id,
            required_key,
            is_open: false,
            target_level,
        },
    )?;
    world.insert(
        id,
        Collider2D {
            shape: ColliderShapeKind::Cuboid,
            radius: 0.0,
            half_width: half_extent,
            half_height: half_extent,
            layer: "door".to_string(),
            mask: vec![
                "player".to_string(),
                "enemy".to_string(),
                "projectile_player".to_string(),
                "projectile_enemy".to_string(),
            ],
            is_sensor,
        },
    )?;

    let body = make_body(BodyKind::Fixed, x, y, 0.0, false);
    let collider = make_collider(
        ColliderShape::Cuboid {
            half_width: half_extent,
            half_height: half_extent,
        },
        CollisionFilter {
            memberships: LAYER_DOOR,
            mask: LAYER_PLAYER | LAYER_ENEMY | LAYER_PROJECTILE_PLAYER | LAYER_PROJECTILE_ENEMY,
        },
        is_sensor,
    );
    physics.add_body(entity_key(id), body, collider)?;
    Ok(id)
}
