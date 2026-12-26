use std::collections::{BTreeMap, BTreeSet};

use aetheria_ecs::{Command, EntityId};
use aetheria_gameplay::{DamageSpec, apply_damage_bp};
use aetheria_math::{Vec2, canonicalize_f32};
use aetheria_physics::{CollisionEventKind, CollisionFilter, PhysicsBackend};
use aetheria_sim::{BUTTON_INTERACT, PhaseContext, PresentationCue, SimError, SimHooks, TickPhase};

use crate::components::{
    Cooldowns, Door, Health, Inventory, KeyItem, Projectile, Tags, Transform2D, Velocity,
};
use crate::invariants::evaluate_blueprint_invariants;
use crate::spawn::spawn_pickup;
use crate::state::{BlueprintState, LAYER_DOOR, LAYER_WORLD, PlayerState, entity_id, entity_key};

use super::combat_rooms::{roll_loot, spawn_projectile};
use super::{
    BlueprintHooks, COIN_VALUE_BP, HITSTOP_ON_HIT_TICKS, PLAYER_HURT_INVULN_TICKS,
    PendingProjectile,
};

impl SimHooks for BlueprintHooks {
    fn on_input_ingest(&mut self, ctx: &mut PhaseContext<'_>) {
        // Record previous-tick baselines for monotonicity invariants before mutation.
        self.state.cooldown_resets.clear();
        self.state.prev_cooldowns.clear();
        for (id, cd) in ctx.world.iter::<Cooldowns>() {
            self.state.prev_cooldowns.insert(id, *cd);
        }
        self.state.prev_projectiles.clear();
        for (id, proj) in ctx.world.iter::<Projectile>() {
            self.state.prev_projectiles.insert(id, proj.ttl_ticks);
        }
    }

    fn on_gameplay_intent(&mut self, ctx: &mut PhaseContext<'_>) {
        // Tick down all cooldowns monotonically every tick (even during hitstop).
        let cd_ids: Vec<EntityId> = ctx
            .world
            .iter::<Cooldowns>()
            .into_iter()
            .map(|(id, _)| id)
            .collect();
        for id in cd_ids {
            if let Some(cd) = ctx.world.get_mut::<Cooldowns>(id) {
                cd.primary_ticks = cd.primary_ticks.saturating_sub(1);
                cd.secondary_ticks = cd.secondary_ticks.saturating_sub(1);
                cd.dash_ticks = cd.dash_ticks.saturating_sub(1);
                cd.burst_ticks = cd.burst_ticks.saturating_sub(1);
            }
        }

        // Tick down invulnerability frames on all actors.
        let hp_ids: Vec<EntityId> = ctx
            .world
            .iter::<Health>()
            .into_iter()
            .map(|(id, _)| id)
            .collect();
        for id in hp_ids {
            if let Some(hp) = ctx.world.get_mut::<Health>(id) {
                hp.invuln_ticks = hp.invuln_ticks.saturating_sub(1);
            }
        }

        // Authoritative hitstop freeze-frame.
        if self.state.hitstop_ticks > 0 {
            self.state.hitstop_ticks = self.state.hitstop_ticks.saturating_sub(1);
            self.state.player_state = PlayerState::Hitstop;
            if let Some(pid) = self.state.player_entity {
                let _ = ctx.physics.set_linear_velocity(entity_key(pid), Vec2::ZERO);
            }
            for &eid in self.state.enemy_archetypes.keys() {
                let _ = ctx.physics.set_linear_velocity(entity_key(eid), Vec2::ZERO);
            }
            return;
        }

        let player_input = ctx
            .inputs
            .iter()
            .find(|f| f.player_id == 0)
            .copied()
            .unwrap_or_default();

        let mut spawns: Vec<PendingProjectile> = Vec::new();
        self.update_player(ctx, player_input, &mut spawns);
        self.update_enemies(ctx, &mut spawns);

        // Spawn queued projectiles deterministically in collection order.
        for req in spawns {
            spawn_projectile(ctx, &mut self.state, req);
        }

        self.state.cooldown_resets.sort();
        self.state.cooldown_resets.dedup();
    }

    fn on_after_physics_step(&mut self, ctx: &mut PhaseContext<'_>) {
        // Sync ECS Transform2D & Velocity back from Rapier2dBackend (canonicalized).
        let ids: Vec<EntityId> = ctx
            .world
            .iter::<Transform2D>()
            .into_iter()
            .map(|(id, _)| id)
            .collect();
        for id in ids {
            if let Some(body_state) = ctx.physics.body_state(entity_key(id)) {
                if let Some(tf) = ctx.world.get_mut::<Transform2D>(id) {
                    tf.x = canonicalize_f32(body_state.position.x);
                    tf.y = canonicalize_f32(body_state.position.y);
                    tf.rot = canonicalize_f32(body_state.rotation);
                }
                if let Some(vel) = ctx.world.get_mut::<Velocity>(id) {
                    vel.vx = canonicalize_f32(body_state.linear_velocity.x);
                    vel.vy = canonicalize_f32(body_state.linear_velocity.y);
                }
            }
        }
    }

    fn on_combat_and_state(&mut self, ctx: &mut PhaseContext<'_>) {
        let mut to_despawn: BTreeSet<EntityId> = BTreeSet::new();
        let mut damage_queue: BTreeMap<EntityId, (i64, Vec2)> = BTreeMap::new();
        let mut pickup_queue: Vec<EntityId> = Vec::new();
        let mut door_unlock_queue: Vec<EntityId> = Vec::new();
        let player_id = self.state.player_entity;

        // 1. Collect physics events in canonical sorted order.
        let events: Vec<_> = ctx.physics.events().to_vec();
        for ev in events {
            let a = entity_id(ev.entity_a);
            let b = entity_id(ev.entity_b);
            match ev.kind {
                CollisionEventKind::ContactStarted | CollisionEventKind::ContactActive => {
                    self.resolve_contact(
                        ctx,
                        a,
                        b,
                        ev.normal,
                        &mut to_despawn,
                        &mut damage_queue,
                        &mut door_unlock_queue,
                    );
                }
                CollisionEventKind::SensorEntered => {
                    if let Some(pid) = player_id {
                        let other = if a == pid {
                            Some(b)
                        } else if b == pid {
                            Some(a)
                        } else {
                            None
                        };
                        if let Some(oid) = other {
                            self.resolve_player_sensor(
                                ctx,
                                pid,
                                oid,
                                &mut damage_queue,
                                &mut pickup_queue,
                            );
                        }
                    }
                }
                CollisionEventKind::ContactStopped | CollisionEventKind::SensorExited => {}
            }
        }

        // 2. Also allow INTERACT button near a locked door when carrying its key.
        if let Some(pid) = player_id
            && ctx
                .inputs
                .iter()
                .any(|f| f.player_id == 0 && f.has_button(BUTTON_INTERACT))
            && let Some(ptf) = ctx.world.get::<Transform2D>(pid).copied()
            && let Some(inv) = ctx.world.get::<Inventory>(pid)
        {
            for (did, door) in ctx.world.iter::<Door>() {
                if !door.is_open
                    && let Some(req_key) = door.required_key.as_ref()
                    && inv.keys.contains(req_key)
                    && let Some(dtf) = ctx.world.get::<Transform2D>(did)
                {
                    let d = Vec2::new(dtf.x - ptf.x, dtf.y - ptf.y).length();
                    if d <= 28.0 {
                        door_unlock_queue.push(did);
                    }
                }
            }
        }

        // 3. Apply door unlocks.
        door_unlock_queue.sort();
        door_unlock_queue.dedup();
        if let Some(pid) = player_id {
            for did in door_unlock_queue {
                let req_key = ctx
                    .world
                    .get::<Door>(did)
                    .filter(|d| !d.is_open)
                    .and_then(|d| d.required_key.clone());
                if let Some(key_id) = req_key {
                    let has_key = ctx
                        .world
                        .get::<Inventory>(pid)
                        .is_some_and(|inv| inv.keys.contains(&key_id));
                    if has_key {
                        if let Some(door) = ctx.world.get_mut::<Door>(did) {
                            door.is_open = true;
                        }
                        let _ = ctx.physics.remove_body(entity_key(did));
                        self.state.doors_unlocked = self.state.doors_unlocked.saturating_add(1);
                        ctx.emit_event(
                            TickPhase::CombatAndState,
                            Some(pid),
                            Some(did),
                            "door_unlocked",
                            format!("{{\"key_id\":\"{key_id}\"}}"),
                        );
                        ctx.emit_cue(PresentationCue::new(
                            ctx.tick,
                            "sfx_door_open",
                            Some(did),
                            0.0,
                            0.0,
                            1.0,
                        ));
                    }
                }
            }
        }

        // 4. Process pickups.
        pickup_queue.sort();
        pickup_queue.dedup();
        if let Some(pid) = player_id {
            for oid in pickup_queue {
                if to_despawn.contains(&oid) {
                    continue;
                }
                if let Some(key_item) = ctx.world.get::<KeyItem>(oid).cloned() {
                    if let Some(inv) = ctx.world.get_mut::<Inventory>(pid) {
                        inv.keys.insert(key_item.key_id.clone());
                    }
                    self.state.keys_picked = self.state.keys_picked.saturating_add(1);
                    ctx.emit_event(
                        TickPhase::CombatAndState,
                        Some(pid),
                        Some(oid),
                        "key_picked",
                        format!("{{\"key_id\":\"{}\"}}", key_item.key_id),
                    );
                    ctx.emit_cue(PresentationCue::new(
                        ctx.tick,
                        "sfx_key_pickup",
                        Some(oid),
                        0.0,
                        0.0,
                        1.0,
                    ));
                    to_despawn.insert(oid);
                } else if let Some(tags) = ctx.world.get::<Tags>(oid) {
                    if tags.contains("coin") {
                        if let Some(inv) = ctx.world.get_mut::<Inventory>(pid) {
                            inv.gold_bp = inv.gold_bp.saturating_add(COIN_VALUE_BP);
                        }
                        self.state.pickups_collected =
                            self.state.pickups_collected.saturating_add(1);
                        ctx.emit_event(
                            TickPhase::CombatAndState,
                            Some(pid),
                            Some(oid),
                            "coin_picked",
                            format!("{{\"gold_bp\":{COIN_VALUE_BP}}}"),
                        );
                        to_despawn.insert(oid);
                    } else if tags.contains("potion") {
                        if let Some(inv) = ctx.world.get_mut::<Inventory>(pid) {
                            let count = inv.items.entry("potion_small".to_string()).or_insert(0);
                            *count = count.saturating_add(1);
                        }
                        self.state.pickups_collected =
                            self.state.pickups_collected.saturating_add(1);
                        ctx.emit_event(
                            TickPhase::CombatAndState,
                            Some(pid),
                            Some(oid),
                            "potion_picked",
                            "{\"item\":\"potion_small\"}",
                        );
                        to_despawn.insert(oid);
                    }
                }
            }
        }

        // 5. Apply queued damage (respecting i-frames) and trigger loot drops on death.
        let mut loot_spawns: Vec<(String, f32, f32)> = Vec::new();
        let mut hit_triggered = false;
        for (target, (dmg_bp, knock_dir)) in damage_queue {
            if dmg_bp <= 0 || to_despawn.contains(&target) {
                continue;
            }
            let Some(hp) = ctx.world.get_mut::<Health>(target) else {
                continue;
            };
            let is_player = player_id == Some(target);
            let grant_invuln = if is_player {
                PLAYER_HURT_INVULN_TICKS
            } else {
                0
            };
            let (new_hp, is_dead) = if hp.hp_bp > 0 {
                let spec = DamageSpec::simple(dmg_bp, grant_invuln, HITSTOP_ON_HIT_TICKS);
                let dmg_res = apply_damage_bp(hp.hp_bp, hp.max_hp_bp, hp.invuln_ticks, &spec);
                if !dmg_res.applied {
                    continue;
                }
                hp.hp_bp = dmg_res.new_hp_bp;
                hp.invuln_ticks = dmg_res.new_invuln_ticks;
                (dmg_res.new_hp_bp, dmg_res.killed)
            } else {
                if hp.invuln_ticks > 0 {
                    continue;
                }
                if is_player {
                    hp.invuln_ticks = PLAYER_HURT_INVULN_TICKS;
                }
                (0, true)
            };
            if is_player {
                if is_dead {
                    self.state.player_state = PlayerState::Dead;
                }
            } else {
                hit_triggered = true;
            }
            let target_pos = ctx
                .world
                .get::<Transform2D>(target)
                .map(|t| Vec2::new(t.x, t.y));
            if let Some(tp) = target_pos
                && let Some(kdir_norm) = knock_dir.try_normalize()
            {
                let wall_filter = CollisionFilter {
                    memberships: u32::MAX,
                    mask: LAYER_WORLD | LAYER_DOOR,
                };
                if ctx
                    .physics
                    .raycast_first(tp, kdir_norm, 10.0, wall_filter, false)
                    .is_none()
                {
                    let _ = ctx.physics.apply_impulse(
                        entity_key(target),
                        Vec2::new(knock_dir.x * 16.0, knock_dir.y * 16.0),
                    );
                }
            }
            ctx.emit_event(
                TickPhase::CombatAndState,
                None,
                Some(target),
                "damage_applied",
                format!("{{\"damage_bp\":{dmg_bp},\"hp_bp\":{new_hp}}}"),
            );
            ctx.emit_cue(PresentationCue::new(
                ctx.tick,
                "sfx_slime_hit",
                Some(target),
                0.0,
                0.0,
                0.75,
            ));
            ctx.emit_cue(PresentationCue::new(
                ctx.tick,
                "camera_shake",
                Some(target),
                0.0,
                0.0,
                0.35,
            ));

            if is_dead && !is_player {
                let pos = ctx
                    .world
                    .get::<Transform2D>(target)
                    .map(|t| (t.x, t.y))
                    .unwrap_or((0.0, 0.0));
                if let Some(arch) = self.state.enemy_archetypes.get(&target).cloned() {
                    self.state.enemies_killed = self.state.enemies_killed.saturating_add(1);
                    if let Some(edef) = ctx.project.enemies.get(&arch)
                        && let Some(item) = roll_loot(ctx, &edef.loot_table)
                    {
                        loot_spawns.push((item, pos.0, pos.1));
                    }
                    ctx.emit_event(
                        TickPhase::CombatAndState,
                        None,
                        Some(target),
                        "enemy_killed",
                        format!("{{\"archetype\":\"{arch}\"}}"),
                    );
                } else {
                    self.state.crates_broken = self.state.crates_broken.saturating_add(1);
                    if let Some(item) = roll_loot(ctx, "crate_drop") {
                        loot_spawns.push((item, pos.0, pos.1));
                    }
                    ctx.emit_event(
                        TickPhase::CombatAndState,
                        None,
                        Some(target),
                        "crate_broken",
                        "{}",
                    );
                }
                to_despawn.insert(target);
            }
        }
        if hit_triggered {
            self.state.hitstop_ticks = HITSTOP_ON_HIT_TICKS;
        }

        // 6. Decrement projectile TTLs and expire orphans.
        let proj_ids: Vec<EntityId> = ctx
            .world
            .iter::<Projectile>()
            .into_iter()
            .map(|(id, _)| id)
            .collect();
        for id in proj_ids {
            if to_despawn.contains(&id) {
                continue;
            }
            if let Some(proj) = ctx.world.get_mut::<Projectile>(id) {
                proj.ttl_ticks = proj.ttl_ticks.saturating_sub(1);
                if proj.ttl_ticks == 0 {
                    to_despawn.insert(id);
                }
            }
        }

        // 7. Despawn marked entities cleanly from both physics and ECS.
        for id in to_despawn {
            let _ = ctx.physics.remove_body(entity_key(id));
            self.state.enemy_archetypes.remove(&id);
            self.state.prev_cooldowns.remove(&id);
            self.state.prev_projectiles.remove(&id);
            ctx.commands.push(Command::Despawn { entity: id });
        }

        // 8. Spawn loot pickups from deterministic RNG rolls.
        for (item_id, x, y) in loot_spawns {
            let _ = spawn_pickup(ctx.world, ctx.physics, &item_id, x, y);
        }

        // 9. Update room progression state machines.
        self.update_rooms(ctx);
    }

    fn on_invariant_check(&mut self, ctx: &mut PhaseContext<'_>) {
        evaluate_blueprint_invariants(ctx, &self.state, self.max_penetration_depth);
    }

    fn snapshot_hooks(&self) -> Option<Vec<u8>> {
        let mut s = self.state.clone();
        s.canonicalize();
        postcard::to_allocvec(&s).ok()
    }

    fn restore_hooks(&mut self, bytes: &[u8]) -> Result<(), SimError> {
        let decoded: BlueprintState =
            postcard::from_bytes(bytes).map_err(|e| SimError::Snapshot(e.to_string()))?;
        self.state = decoded;
        Ok(())
    }
}
