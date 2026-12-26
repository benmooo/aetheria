use std::collections::BTreeMap;

use aetheria_ecs::{EntityId, World};
use aetheria_physics::{BodyKind, ColliderShape, CollisionFilter, PhysicsBackend, Rapier2dBackend};

use super::geometry::{make_body, make_collider};
use crate::components::{
    AiBrain, AiState, Collider2D, ColliderShapeKind, Cooldowns, Health, Inventory, KeyItem,
    PrefabRef, Stamina, StatusEffects, Tags, Transform2D, Velocity, WeaponLoadout,
};
use crate::state::{
    BlueprintError, LAYER_CRATE, LAYER_DOOR, LAYER_ENEMY, LAYER_HAZARD, LAYER_PICKUP, LAYER_PLAYER,
    LAYER_PROJECTILE_ENEMY, LAYER_PROJECTILE_PLAYER, LAYER_WORLD, entity_key,
};

pub(super) fn spawn_player(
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

pub(super) fn spawn_enemy(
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

pub(super) fn spawn_key(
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
