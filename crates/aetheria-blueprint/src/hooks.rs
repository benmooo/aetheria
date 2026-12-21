//! `BlueprintHooks` implementing `aetheria-sim`'s 7-phase `SimHooks` seam.

use std::collections::{BTreeMap, BTreeSet};

use aetheria_ecs::{Command, EntityId};
use aetheria_math::{
    LOOT_WEIGHT_TOTAL, RngStream, RngSubsystem, Vec2, atan2_f32, canonicalize_f32, cos_f32, sin_f32,
};
use aetheria_physics::{
    BodyDesc, BodyKind, ColliderDesc, ColliderShape, CollisionEventKind, CollisionFilter,
    PhysicsBackend,
};
use aetheria_sim::{
    BUTTON_DASH, BUTTON_INTERACT, BUTTON_PRIMARY, BUTTON_SECONDARY, BUTTON_USE_ITEM, InputFrame,
    PhaseContext, PresentationCue, SimError, SimHooks, TickPhase,
};

use crate::components::{
    AiBrain, AiState, Collider2D, ColliderShapeKind, Cooldowns, Door, Health, Inventory, KeyItem,
    PrefabRef, Projectile, RoomBounds, RoomState, Stamina, Tags, Transform2D, Velocity,
    WeaponLoadout,
};
use crate::invariants::{DEFAULT_MAX_PENETRATION_DEPTH, evaluate_blueprint_invariants};
use crate::spawn::spawn_pickup;
use crate::state::{
    BlueprintState, LAYER_DOOR, LAYER_ENEMY, LAYER_PLAYER, LAYER_PROJECTILE_ENEMY,
    LAYER_PROJECTILE_PLAYER, LAYER_WORLD, PlayerState, entity_id, entity_key,
};

const PLAYER_MOVE_SPEED: f32 = 120.0;
const PLAYER_DASH_SPEED: f32 = 300.0;
const PLAYER_DASH_TICKS: u32 = 10;
const PLAYER_DASH_INVULN_TICKS: u32 = 12;
const PLAYER_DASH_COOLDOWN_TICKS: u32 = 30;
const PLAYER_DASH_STAMINA_COST_BP: i64 = 2_500;
const PLAYER_HURT_INVULN_TICKS: u32 = 30;
const PLAYER_BOLT_SPEED: f32 = 240.0;
const PLAYER_BOLT_TTL_TICKS: u32 = 90;
const ENEMY_BOLT_SPEED: f32 = 140.0;
const ENEMY_BOLT_TTL_TICKS: u32 = 110;
const HITSTOP_ON_HIT_TICKS: u32 = 2;
const POTION_HEAL_BP: i64 = 3_000;
const COIN_VALUE_BP: i64 = 1_000;
const SPIKE_DAMAGE_BP: i64 = 750;
const CRATE_BREAK_DAMAGE_LIMIT: i64 = 0;

/// Authoritative gameplay hook implementation for `aetheria-blueprint`.
pub struct BlueprintHooks {
    state: BlueprintState,
    max_penetration_depth: f32,
}

impl BlueprintHooks {
    /// Constructs hooks owning an initialized [`BlueprintState`].
    #[must_use]
    pub const fn new(state: BlueprintState) -> Self {
        Self {
            state,
            max_penetration_depth: DEFAULT_MAX_PENETRATION_DEPTH,
        }
    }

    /// Returns a shared reference to the internal [`BlueprintState`].
    #[must_use]
    pub const fn state(&self) -> &BlueprintState {
        &self.state
    }
}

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
            if hp.invuln_ticks > 0 {
                continue;
            }
            hp.hp_bp = (hp.hp_bp - dmg_bp).max(0);
            let new_hp = hp.hp_bp;
            let is_player = player_id == Some(target);
            let is_dead = new_hp <= CRATE_BREAK_DAMAGE_LIMIT;
            if is_player {
                hp.invuln_ticks = PLAYER_HURT_INVULN_TICKS;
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

struct PendingProjectile {
    owner: EntityId,
    is_player: bool,
    position: Vec2,
    dir: Vec2,
    speed: f32,
    damage_bp: i64,
    ttl_ticks: u32,
}

impl BlueprintHooks {
    fn update_player(
        &mut self,
        ctx: &mut PhaseContext<'_>,
        input: InputFrame,
        spawns: &mut Vec<PendingProjectile>,
    ) {
        let Some(pid) = self.state.player_entity else {
            return;
        };
        if !ctx.world.is_alive(pid) || self.state.player_state == PlayerState::Dead {
            let _ = ctx.physics.set_linear_velocity(entity_key(pid), Vec2::ZERO);
            return;
        }

        // Regenerate stamina when not dashing.
        if self.state.dash_ticks == 0
            && let Some(st) = ctx.world.get_mut::<Stamina>(pid)
        {
            st.stamina_bp = (st.stamina_bp + st.regen_per_tick_bp).min(st.max_stamina_bp);
        }

        // Consume potion on USE_ITEM if damaged.
        if input.has_button(BUTTON_USE_ITEM) {
            let has_potion = ctx
                .world
                .get::<Inventory>(pid)
                .and_then(|inv| inv.items.get("potion_small"))
                .is_some_and(|&c| c > 0);
            let needs_heal = ctx
                .world
                .get::<Health>(pid)
                .is_some_and(|hp| hp.hp_bp < hp.max_hp_bp);
            if has_potion && needs_heal {
                if let Some(inv) = ctx.world.get_mut::<Inventory>(pid)
                    && let Some(cnt) = inv.items.get_mut("potion_small")
                {
                    *cnt = cnt.saturating_sub(1);
                }
                if let Some(hp) = ctx.world.get_mut::<Health>(pid) {
                    hp.hp_bp = (hp.hp_bp + POTION_HEAL_BP).min(hp.max_hp_bp);
                }
                ctx.emit_event(
                    TickPhase::GameplayIntent,
                    Some(pid),
                    None,
                    "potion_used",
                    format!("{{\"heal_bp\":{POTION_HEAL_BP}}}"),
                );
            }
        }

        // Compute normalized move and aim vectors.
        let move_raw = Vec2::new(input.move_x as f32, input.move_y as f32);
        let move_dir = move_raw.try_normalize().unwrap_or(Vec2::ZERO);
        if input.aim_x != 0 || input.aim_y != 0 {
            let aim_raw = Vec2::new(input.aim_x as f32, input.aim_y as f32);
            if let Some(dir) = aim_raw.try_normalize() {
                self.state.last_aim_dir = dir.canonicalized();
            }
        } else if move_dir != Vec2::ZERO {
            self.state.last_aim_dir = move_dir.canonicalized();
        }
        let aim_dir = self.state.last_aim_dir;

        // Dash activation.
        let can_dash = self.state.dash_ticks == 0
            && input.has_button(BUTTON_DASH)
            && ctx
                .world
                .get::<Cooldowns>(pid)
                .is_some_and(|cd| cd.dash_ticks == 0)
            && ctx
                .world
                .get::<Stamina>(pid)
                .is_some_and(|st| st.stamina_bp >= PLAYER_DASH_STAMINA_COST_BP);
        if can_dash {
            self.state.dash_ticks = PLAYER_DASH_TICKS;
            self.state.dash_dir = if move_dir != Vec2::ZERO {
                move_dir
            } else {
                aim_dir
            };
            self.state.player_state = PlayerState::Dash;
            if let Some(st) = ctx.world.get_mut::<Stamina>(pid) {
                st.stamina_bp = (st.stamina_bp - PLAYER_DASH_STAMINA_COST_BP).max(0);
            }
            if let Some(hp) = ctx.world.get_mut::<Health>(pid) {
                hp.invuln_ticks = hp.invuln_ticks.max(PLAYER_DASH_INVULN_TICKS);
            }
            if let Some(cd) = ctx.world.get_mut::<Cooldowns>(pid) {
                cd.dash_ticks = PLAYER_DASH_COOLDOWN_TICKS;
                self.state.cooldown_resets.push(pid);
            }
            ctx.emit_event(
                TickPhase::GameplayIntent,
                Some(pid),
                None,
                "player_dash",
                "{}",
            );
            ctx.emit_cue(PresentationCue::new(
                ctx.tick,
                "sfx_dash",
                Some(pid),
                0.0,
                0.0,
                1.0,
            ));
        }

        // Velocity selection.
        let vel = if self.state.dash_ticks > 0 {
            self.state.dash_ticks = self.state.dash_ticks.saturating_sub(1);
            self.state.player_state = if self.state.dash_ticks > 0 {
                PlayerState::Dash
            } else if move_dir != Vec2::ZERO {
                PlayerState::Move
            } else {
                PlayerState::Idle
            };
            Vec2::new(
                self.state.dash_dir.x * PLAYER_DASH_SPEED,
                self.state.dash_dir.y * PLAYER_DASH_SPEED,
            )
        } else {
            if self.state.attack_ticks > 0 {
                self.state.attack_ticks = self.state.attack_ticks.saturating_sub(1);
            }
            self.state.player_state = if self.state.attack_ticks > 0 {
                PlayerState::Attack
            } else if move_dir != Vec2::ZERO {
                PlayerState::Move
            } else {
                PlayerState::Idle
            };
            Vec2::new(
                move_dir.x * PLAYER_MOVE_SPEED,
                move_dir.y * PLAYER_MOVE_SPEED,
            )
        };
        let safe_vel = slide_velocity_against_walls(ctx, pid, vel, 6.0);
        let _ = ctx
            .physics
            .set_linear_velocity(entity_key(pid), safe_vel.canonicalized());

        let player_pos = ctx
            .world
            .get::<Transform2D>(pid)
            .map(|t| Vec2::new(t.x, t.y))
            .unwrap_or(Vec2::ZERO);

        // Primary burst weapon.
        let weapon_id = ctx
            .world
            .get::<WeaponLoadout>(pid)
            .map(|w| w.weapon_id.clone())
            .unwrap_or_else(|| "pulse_carbine".to_string());
        if let Some(wdef) = ctx.project.weapons.get(&weapon_id).cloned() {
            let mut fire_now = false;
            let burst_left = ctx
                .world
                .get::<WeaponLoadout>(pid)
                .map(|w| w.burst_remaining)
                .unwrap_or(0);
            let (primary_cd, burst_cd) = ctx
                .world
                .get::<Cooldowns>(pid)
                .map(|c| (c.primary_ticks, c.burst_ticks))
                .unwrap_or((0, 0));

            if burst_left > 0 && burst_cd == 0 {
                fire_now = true;
                if let Some(w) = ctx.world.get_mut::<WeaponLoadout>(pid) {
                    w.burst_remaining = w.burst_remaining.saturating_sub(1);
                }
                if let Some(cd) = ctx.world.get_mut::<Cooldowns>(pid) {
                    cd.burst_ticks = wdef.burst_spacing_ticks;
                    self.state.cooldown_resets.push(pid);
                }
            } else if input.has_button(BUTTON_PRIMARY) && primary_cd == 0 {
                fire_now = true;
                self.state.attack_ticks = 6;
                self.state.player_state = PlayerState::Attack;
                if let Some(w) = ctx.world.get_mut::<WeaponLoadout>(pid) {
                    w.burst_remaining = wdef.burst_count.saturating_sub(1);
                }
                if let Some(cd) = ctx.world.get_mut::<Cooldowns>(pid) {
                    cd.primary_ticks = wdef.cooldown_ticks;
                    cd.burst_ticks = wdef.burst_spacing_ticks;
                    self.state.cooldown_resets.push(pid);
                }
            }
            if fire_now {
                let spawn_pos = Vec2::new(
                    player_pos.x + aim_dir.x * 11.0,
                    player_pos.y + aim_dir.y * 11.0,
                );
                spawns.push(PendingProjectile {
                    owner: pid,
                    is_player: true,
                    position: spawn_pos,
                    dir: aim_dir,
                    speed: PLAYER_BOLT_SPEED,
                    damage_bp: wdef.damage_bp,
                    ttl_ticks: PLAYER_BOLT_TTL_TICKS,
                });
                ctx.emit_cue(PresentationCue::new(
                    ctx.tick,
                    "sfx_pulse_fire",
                    Some(pid),
                    spawn_pos.x,
                    spawn_pos.y,
                    0.8,
                ));
            }
        }

        // Secondary 3-bolt fan skill.
        if input.has_button(BUTTON_SECONDARY)
            && ctx
                .world
                .get::<Cooldowns>(pid)
                .is_some_and(|c| c.secondary_ticks == 0)
        {
            if let Some(cd) = ctx.world.get_mut::<Cooldowns>(pid) {
                cd.secondary_ticks = 45;
                self.state.cooldown_resets.push(pid);
            }
            let base_angle = atan2_f32(aim_dir.y, aim_dir.x);
            for offset in [-0.22_f32, 0.0_f32, 0.22_f32] {
                let a = base_angle + offset;
                let d = Vec2::new(cos_f32(a), sin_f32(a));
                spawns.push(PendingProjectile {
                    owner: pid,
                    is_player: true,
                    position: Vec2::new(player_pos.x + d.x * 11.0, player_pos.y + d.y * 11.0),
                    dir: d,
                    speed: PLAYER_BOLT_SPEED,
                    damage_bp: 900,
                    ttl_ticks: PLAYER_BOLT_TTL_TICKS,
                });
            }
            ctx.emit_cue(PresentationCue::new(
                ctx.tick,
                "sfx_pulse_fire",
                Some(pid),
                player_pos.x,
                player_pos.y,
                1.0,
            ));
        }
    }

    fn update_enemies(&mut self, ctx: &mut PhaseContext<'_>, spawns: &mut Vec<PendingProjectile>) {
        let Some(pid) = self.state.player_entity else {
            return;
        };
        let Some(ptf) = ctx.world.get::<Transform2D>(pid).copied() else {
            return;
        };
        let player_pos = Vec2::new(ptf.x, ptf.y);
        let mut rng = RngStream::new(ctx.world_seed, RngSubsystem::Ai, ctx.tick);

        // Iterate in canonical ascending EntityId order via BTreeMap.
        let enemies: Vec<(EntityId, String)> = self
            .state
            .enemy_archetypes
            .iter()
            .map(|(&id, arch)| (id, arch.clone()))
            .collect();

        for (eid, arch) in enemies {
            if !ctx.world.is_alive(eid) {
                continue;
            }
            let Some(edef) = ctx.project.enemies.get(&arch).cloned() else {
                continue;
            };
            let Some(etf) = ctx.world.get::<Transform2D>(eid).copied() else {
                continue;
            };
            let Some(mut brain) = ctx.world.get::<AiBrain>(eid).copied() else {
                continue;
            };

            let to_player = Vec2::new(player_pos.x - etf.x, player_pos.y - etf.y);
            let dist = to_player.length();
            let dir = to_player.try_normalize().unwrap_or(Vec2::X);
            let mut desired_vel = Vec2::ZERO;

            brain.state_ticks = brain.state_ticks.saturating_add(1);
            match brain.state {
                AiState::Idle => {
                    if dist <= edef.aggro_radius {
                        brain.state = AiState::Chase;
                        brain.state_ticks = 0;
                        brain.target = Some(pid);
                    } else if brain.state_ticks >= 45 {
                        brain.state = AiState::Patrol;
                        brain.state_ticks = 0;
                    }
                }
                AiState::Patrol => {
                    if dist <= edef.aggro_radius {
                        brain.state = AiState::Chase;
                        brain.state_ticks = 0;
                        brain.target = Some(pid);
                    } else {
                        let angle_step =
                            rng.gen_range_u32(0..8) as f32 * core::f32::consts::FRAC_PI_4;
                        let pdir = Vec2::new(cos_f32(angle_step), sin_f32(angle_step));
                        desired_vel = Vec2::new(
                            pdir.x * edef.move_speed * 0.35,
                            pdir.y * edef.move_speed * 0.35,
                        );
                        if brain.state_ticks >= 30 {
                            brain.state = AiState::Idle;
                            brain.state_ticks = 0;
                        }
                    }
                }
                AiState::Chase => {
                    if dist > edef.aggro_radius * 1.35 {
                        brain.state = AiState::Idle;
                        brain.state_ticks = 0;
                        brain.target = None;
                    } else if arch == "turret_orb" || dist <= 40.0 {
                        brain.state = AiState::Telegraph;
                        brain.state_ticks = 0;
                    } else {
                        desired_vel = Vec2::new(dir.x * edef.move_speed, dir.y * edef.move_speed);
                    }
                }
                AiState::Telegraph => {
                    if brain.state_ticks >= edef.telegraph_ticks {
                        brain.state = AiState::Attack;
                        brain.state_ticks = 0;
                    }
                }
                AiState::Attack => {
                    if arch == "turret_orb" {
                        spawns.push(PendingProjectile {
                            owner: eid,
                            is_player: false,
                            position: Vec2::new(etf.x + dir.x * 11.0, etf.y + dir.y * 11.0),
                            dir,
                            speed: ENEMY_BOLT_SPEED,
                            damage_bp: edef.damage_bp,
                            ttl_ticks: ENEMY_BOLT_TTL_TICKS,
                        });
                    } else {
                        desired_vel =
                            Vec2::new(dir.x * edef.move_speed * 1.8, dir.y * edef.move_speed * 1.8);
                    }
                    brain.state = AiState::Recover;
                    brain.state_ticks = 0;
                }
                AiState::Recover => {
                    if brain.state_ticks >= edef.attack_cooldown_ticks {
                        brain.state = AiState::Chase;
                        brain.state_ticks = 0;
                    }
                }
                AiState::Stagger => {
                    if brain.state_ticks >= 8 {
                        brain.state = AiState::Chase;
                        brain.state_ticks = 0;
                    }
                }
                AiState::Dead => {}
            }

            if let Some(b) = ctx.world.get_mut::<AiBrain>(eid) {
                *b = brain;
            }
            if arch != "turret_orb" {
                let rad = ctx
                    .world
                    .get::<Collider2D>(eid)
                    .map(|c| c.radius)
                    .unwrap_or(6.0);
                let safe_vel = slide_velocity_against_walls(ctx, eid, desired_vel, rad);
                let _ = ctx
                    .physics
                    .set_linear_velocity(entity_key(eid), safe_vel.canonicalized());
            }
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn resolve_contact(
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

    fn resolve_player_sensor(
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

    fn update_rooms(&mut self, ctx: &mut PhaseContext<'_>) {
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

/// Projects actor velocity along solid walls/doors within one tick step so fast
/// dashes and lunges slide smoothly without violating `no_wall_tunneling`.
fn slide_velocity_against_walls(
    ctx: &PhaseContext<'_>,
    actor: EntityId,
    mut vel: Vec2,
    radius: f32,
) -> Vec2 {
    let Some(tf) = ctx.world.get::<Transform2D>(actor).copied() else {
        return vel;
    };
    let origin = Vec2::new(tf.x, tf.y);
    let wall_filter = CollisionFilter {
        memberships: u32::MAX,
        mask: LAYER_WORLD | LAYER_DOOR,
    };
    let dt = aetheria_math::DT_SECS;

    // Project along up to 2 contacts (handles corner slides cleanly).
    for _ in 0..2 {
        let speed = vel.length();
        if speed <= 0.001 {
            break;
        }
        let dir = Vec2::new(vel.x / speed, vel.y / speed);
        let probe = speed * dt + radius + 0.5;
        let Some(hit) = ctx
            .physics
            .raycast_first(origin, dir, probe, wall_filter, false)
        else {
            break;
        };
        let inward = vel.dot(hit.normal);
        if inward < 0.0 {
            let max_step = (hit.distance - radius - 0.15).max(0.0);
            let allowed_normal_speed = -(max_step / dt);
            if inward < allowed_normal_speed {
                let remove = inward - allowed_normal_speed;
                vel = Vec2::new(vel.x - hit.normal.x * remove, vel.y - hit.normal.y * remove);
                continue;
            }
        }
        break;
    }

    // Also guard pure X and Y axes for grazing corner contacts.
    let speed_x = vel.x.abs();
    if speed_x > 0.001 {
        let dx = if vel.x > 0.0 { 1.0 } else { -1.0 };
        let probe = speed_x * dt + radius + 0.5;
        if let Some(hit) =
            ctx.physics
                .raycast_first(origin, Vec2::new(dx, 0.0), probe, wall_filter, false)
        {
            let max_step = (hit.distance - radius - 0.15).max(0.0);
            let clamped = max_step / dt;
            if speed_x > clamped {
                vel.x = dx * clamped;
            }
        }
    }
    let speed_y = vel.y.abs();
    if speed_y > 0.001 {
        let dy = if vel.y > 0.0 { 1.0 } else { -1.0 };
        let probe = speed_y * dt + radius + 0.5;
        if let Some(hit) =
            ctx.physics
                .raycast_first(origin, Vec2::new(0.0, dy), probe, wall_filter, false)
        {
            let max_step = (hit.distance - radius - 0.15).max(0.0);
            let clamped = max_step / dt;
            if speed_y > clamped {
                vel.y = dy * clamped;
            }
        }
    }

    vel.canonicalized()
}

fn spawn_projectile(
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

fn roll_loot(ctx: &PhaseContext<'_>, table_id: &str) -> Option<String> {
    let table = ctx.project.loot_tables.get(table_id)?;
    let mut rng = RngStream::new(ctx.world_seed, RngSubsystem::Loot, ctx.tick);
    let roll = rng.gen_range_u32(0..LOOT_WEIGHT_TOTAL as u32) as i64;
    let mut acc = 0i64;
    for entry in &table.entries {
        acc = acc.saturating_add(entry.weight_bp);
        if roll < acc {
            return if entry.item == "none" {
                None
            } else {
                Some(entry.item.clone())
            };
        }
    }
    None
}
