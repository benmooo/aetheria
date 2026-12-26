use aetheria_ecs::{EntityId, World};
use aetheria_math::{Vec2, canonicalize_f32};
use aetheria_physics::{
    BodyDesc, BodyKind, ColliderDesc, ColliderShape, CollisionFilter, PhysicsBackend,
    Rapier2dBackend,
};
use aetheria_spec::CompiledLevel;

use crate::components::{
    Collider2D, ColliderShapeKind, Door, Health, PrefabRef, RoomBounds, RoomState, Tags,
    Transform2D,
};
use crate::state::{
    BlueprintError, LAYER_CRATE, LAYER_DOOR, LAYER_ENEMY, LAYER_HAZARD, LAYER_PLAYER,
    LAYER_PROJECTILE_ENEMY, LAYER_PROJECTILE_PLAYER, LAYER_WORLD, entity_key,
};

pub(super) fn make_body(
    kind: BodyKind,
    x: f32,
    y: f32,
    linear_damping: f32,
    ccd_enabled: bool,
) -> BodyDesc {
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

pub(super) fn make_collider(
    shape: ColliderShape,
    filter: CollisionFilter,
    is_sensor: bool,
) -> ColliderDesc {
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
pub(super) fn spawn_merged_walls(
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
pub(super) fn spawn_rooms(world: &mut World, level: &CompiledLevel) {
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

pub(super) fn spawn_crate(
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

pub(super) fn spawn_spike(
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

#[allow(clippy::too_many_arguments)]
pub(super) fn spawn_door(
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
