use std::collections::{BTreeMap, BTreeSet};

use aetheria_ecs::EntityId;
use aetheria_gameplay::{
    LootEntry as GameplayLootEntry, LootTable as GameplayLootTable, roll_loot as gameplay_roll_loot,
};
use aetheria_math::{Vec2, atan2_f32, canonicalize_f32};
use aetheria_physics::{
    BodyDesc, BodyKind, ColliderDesc, ColliderShape, CollisionFilter, PhysicsBackend,
};
use aetheria_sim::{PhaseContext, TickPhase};

use crate::components::{
    Collider2D, ColliderShapeKind, Door, Health, PrefabRef, Projectile, RoomBounds, RoomState,
    Tags, Transform2D, Velocity,
};
use crate::state::{
    BlueprintState, LAYER_DOOR, LAYER_ENEMY, LAYER_PLAYER, LAYER_PROJECTILE_ENEMY,
    LAYER_PROJECTILE_PLAYER, LAYER_WORLD, entity_key,
};

use super::{BlueprintHooks, PendingProjectile, SPIKE_DAMAGE_BP};

impl BlueprintHooks {
    #[allow(clippy::too_many_arguments)]
    pub(super) fn resolve_contact(
        &mut self,
        ctx: &PhaseContext<'_>,
        a: EntityId,
        b: EntityId,
        normal: Vec2,
        to_despawn: &mut BTreeSet<EntityId>,
        damage_queue: &mut BTreeMap<EntityId, (i64, Vec2)>,
        door_unlock_queue: &mut Vec<EntityId>,
    ) {
        let a_proj = ctx.world.get::<Projectile>(a).copied();
        let b_proj = ctx.world.get::<Projectile>(b).copied();

        if let Some(proj) = a_proj {
            self.handle_projectile_hit(ctx, a, proj, b, normal, to_despawn, damage_queue);
            return;
        }
        if let Some(proj) = b_proj {
            self.handle_projectile_hit(
                ctx,
                b,
                proj,
                a,
                Vec2::new(-normal.x, -normal.y),
                to_despawn,
                damage_queue,
            );
            return;
        }

        // Player touching enemy body -> contact damage.
        if let Some(pid) = self.state.player_entity {
            let enemy = if a == pid && self.state.enemy_archetypes.contains_key(&b) {
                Some((b, Vec2::new(-normal.x, -normal.y)))
            } else if b == pid && self.state.enemy_archetypes.contains_key(&a) {
                Some((a, normal))
            } else {
                None
            };
            if let Some((eid, kdir)) = enemy
                && let Some(arch) = self.state.enemy_archetypes.get(&eid)
                && let Some(edef) = ctx.project.enemies.get(arch)
            {
                let entry = damage_queue.entry(pid).or_insert((0, kdir));
                entry.0 = entry.0.saturating_add(edef.damage_bp);
            }

            // Player touching locked door -> attempt unlock.
            let door = if a == pid && ctx.world.has::<Door>(b) {
                Some(b)
            } else if b == pid && ctx.world.has::<Door>(a) {
                Some(a)
            } else {
                None
            };
            if let Some(did) = door {
                door_unlock_queue.push(did);
            }
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn handle_projectile_hit(
        &self,
        ctx: &PhaseContext<'_>,
        proj_id: EntityId,
        proj: Projectile,
        other: EntityId,
        normal: Vec2,
        to_despawn: &mut BTreeSet<EntityId>,
        damage_queue: &mut BTreeMap<EntityId, (i64, Vec2)>,
    ) {
        if other == proj.owner || to_despawn.contains(&proj_id) {
            return;
        }
        let other_is_wall = ctx
            .world
            .get::<Tags>(other)
            .is_some_and(|t| t.contains("wall_solid") || t.contains("door"));
        if other_is_wall {
            to_despawn.insert(proj_id);
            return;
        }
        if ctx.world.has::<Health>(other) {
            let entry = damage_queue
                .entry(other)
                .or_insert((0, Vec2::new(normal.x, normal.y)));
            entry.0 = entry.0.saturating_add(proj.damage_bp);
            to_despawn.insert(proj_id);
        }
    }

    pub(super) fn resolve_player_sensor(
        &mut self,
        ctx: &mut PhaseContext<'_>,
        player_id: EntityId,
        other: EntityId,
        damage_queue: &mut BTreeMap<EntityId, (i64, Vec2)>,
        pickup_queue: &mut Vec<EntityId>,
    ) {
        if let Some(tags) = ctx.world.get::<Tags>(other) {
            if tags.contains("hazard") {
                let entry = damage_queue.entry(player_id).or_insert((0, Vec2::ZERO));
                entry.0 = entry.0.saturating_add(SPIKE_DAMAGE_BP);
            } else if tags.contains("pickup") {
                pickup_queue.push(other);
            }
        }
        if let Some(door) = ctx.world.get::<Door>(other)
            && door.target_level.is_some()
            && !self.state.exit_reached
        {
            self.state.exit_reached = true;
            ctx.emit_event(
                TickPhase::CombatAndState,
                Some(player_id),
                Some(other),
                "exit_reached",
                format!("{{\"door_id\":\"{}\"}}", door.door_id),
            );
        }
    }

    pub(super) fn update_rooms(&mut self, ctx: &mut PhaseContext<'_>) {
        let Some(pid) = self.state.player_entity else {
            return;
        };
        let Some(ptf) = ctx.world.get::<Transform2D>(pid).copied() else {
            return;
        };
        let enemy_positions: Vec<Vec2> = self
            .state
            .enemy_archetypes
            .keys()
            .filter_map(|&eid| {
                ctx.world
                    .get::<Transform2D>(eid)
                    .map(|t| Vec2::new(t.x, t.y))
            })
            .collect();

        let room_ids: Vec<EntityId> = ctx
            .world
            .iter::<RoomBounds>()
            .into_iter()
            .map(|(id, _)| id)
            .collect();
        for rid in room_ids {
            let Some(room) = ctx.world.get_mut::<RoomBounds>(rid) else {
                continue;
            };
            let player_inside = room.contains_point(ptf.x, ptf.y);
            let live_enemies = enemy_positions
                .iter()
                .filter(|p| room.contains_point(p.x, p.y))
                .count();
            let prev = room.state;
            room.state = match prev {
                RoomState::Unvisited => {
                    if player_inside && live_enemies > 0 {
                        RoomState::LockedCombat
                    } else if player_inside {
                        RoomState::Cleared
                    } else {
                        RoomState::Unvisited
                    }
                }
                RoomState::LockedCombat => {
                    if live_enemies == 0 {
                        self.state.rooms_cleared = self.state.rooms_cleared.saturating_add(1);
                        if self.state.exit_reached {
                            RoomState::ExitOpen
                        } else {
                            RoomState::Cleared
                        }
                    } else {
                        RoomState::LockedCombat
                    }
                }
                RoomState::Cleared => {
                    if self.state.exit_reached {
                        RoomState::ExitOpen
                    } else {
                        RoomState::Cleared
                    }
                }
                RoomState::ExitOpen => RoomState::ExitOpen,
            };
            if room.state != prev {
                let rname = room.room_id.clone();
                let new_state = format!("{:?}", room.state);
                ctx.emit_event(
                    TickPhase::CombatAndState,
                    Some(rid),
                    None,
                    "room_state_changed",
                    format!("{{\"room_id\":\"{rname}\",\"state\":\"{new_state}\"}}"),
                );
            }
        }
    }
}

pub(super) fn spawn_projectile(
    ctx: &mut PhaseContext<'_>,
    state: &mut BlueprintState,
    req: PendingProjectile,
) {
    let pos = req.position.canonicalized();
    let dir = req.dir.try_normalize().unwrap_or(Vec2::X).canonicalized();
    let vel = Vec2::new(dir.x * req.speed, dir.y * req.speed).canonicalized();
    let rot = canonicalize_f32(atan2_f32(dir.y, dir.x));

    // Prevent muzzle-spawning projectiles inside solid walls or doors when the
    // shooter is pressed flush against geometry (preserves `no_wall_tunneling`).
    let owner_pos = ctx
        .world
        .get::<Transform2D>(req.owner)
        .map(|t| Vec2::new(t.x, t.y))
        .unwrap_or(pos);
    let wall_filter = CollisionFilter {
        memberships: u32::MAX,
        mask: LAYER_WORLD | LAYER_DOOR,
    };
    let muzzle_dist = Vec2::new(pos.x - owner_pos.x, pos.y - owner_pos.y).length();
    if let Some(hit) =
        ctx.physics
            .raycast_first(owner_pos, dir, muzzle_dist + 3.5, wall_filter, false)
    {
        let _ = hit;
        return;
    }
    let overlaps = ctx.physics.overlap_shape(
        pos,
        rot,
        &ColliderShape::Circle { radius: 3.0 },
        wall_filter,
        false,
    );
    if !overlaps.is_empty() {
        return;
    }

    let Ok(id) = ctx.world.spawn() else {
        return;
    };

    let (layer_name, memberships, mask) = if req.is_player {
        (
            "projectile_player",
            LAYER_PROJECTILE_PLAYER,
            LAYER_WORLD | LAYER_ENEMY | LAYER_DOOR | crate::state::LAYER_CRATE,
        )
    } else {
        (
            "projectile_enemy",
            LAYER_PROJECTILE_ENEMY,
            LAYER_WORLD | LAYER_PLAYER | LAYER_DOOR,
        )
    };

    let _ = ctx.world.insert(id, Transform2D::new(pos.x, pos.y, rot));
    let _ = ctx.world.insert(id, Velocity::new(vel.x, vel.y));
    let _ = ctx
        .world
        .insert(id, Tags::from_items(["projectile", layer_name]));
    let _ = ctx.world.insert(
        id,
        PrefabRef {
            prefab_id: if req.is_player {
                "bolt_energy".to_string()
            } else {
                "bolt_enemy".to_string()
            },
        },
    );
    let _ = ctx.world.insert(
        id,
        Collider2D {
            shape: ColliderShapeKind::Circle,
            radius: 3.0,
            half_width: 0.0,
            half_height: 0.0,
            layer: layer_name.to_string(),
            mask: vec!["world".to_string()],
            is_sensor: false,
        },
    );
    let _ = ctx.world.insert(
        id,
        Projectile {
            owner: req.owner,
            damage_bp: req.damage_bp,
            ttl_ticks: req.ttl_ticks,
            pierce_left: 0,
        },
    );

    let body = BodyDesc {
        kind: BodyKind::Dynamic,
        position: pos,
        rotation: rot,
        linear_velocity: vel,
        angular_velocity: 0.0,
        linear_damping: 0.0,
        angular_damping: 0.0,
        lock_rotation: true,
        ccd_enabled: true,
        can_sleep: false,
    };
    let collider = ColliderDesc {
        shape: ColliderShape::Circle { radius: 3.0 },
        offset: Vec2::ZERO,
        filter: CollisionFilter { memberships, mask },
        is_sensor: false,
        friction: 0.0,
        restitution: 0.0,
        density: 0.25,
        active_events: true,
    };
    if ctx.physics.add_body(entity_key(id), body, collider).is_ok() {
        state.projectiles_spawned = state.projectiles_spawned.saturating_add(1);
    }
}

pub(super) fn roll_loot(ctx: &PhaseContext<'_>, table_id: &str) -> Option<String> {
    let spec_table = ctx.project.loot_tables.get(table_id)?;
    let table = GameplayLootTable {
        table_id: table_id.to_string(),
        entries: spec_table
            .entries
            .iter()
            .map(|entry| GameplayLootEntry {
                item_id: entry.item.clone(),
                quantity: 1,
                weight_bp: entry.weight_bp,
            })
            .collect(),
    };
    gameplay_roll_loot(&table, ctx.world_seed, ctx.tick, 0)
        .ok()
        .flatten()
        .map(|(item_id, _qty)| item_id)
}
