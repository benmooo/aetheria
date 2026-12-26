use aetheria_ecs::EntityId;
use aetheria_gameplay::slide_velocity_against_walls as gameplay_slide_velocity;
use aetheria_math::{RngStream, RngSubsystem, Vec2, atan2_f32, cos_f32, sin_f32};
use aetheria_physics::{CollisionFilter, PhysicsBackend};
use aetheria_sim::{
    BUTTON_DASH, BUTTON_PRIMARY, BUTTON_SECONDARY, BUTTON_USE_ITEM, InputFrame, PhaseContext,
    PresentationCue, TickPhase,
};

use crate::components::{
    AiBrain, AiState, Collider2D, Cooldowns, Health, Inventory, Stamina, Transform2D, WeaponLoadout,
};
use crate::state::{LAYER_DOOR, LAYER_WORLD, PlayerState, entity_key};

use super::{
    BlueprintHooks, ENEMY_BOLT_SPEED, ENEMY_BOLT_TTL_TICKS, PLAYER_BOLT_SPEED,
    PLAYER_BOLT_TTL_TICKS, PLAYER_DASH_COOLDOWN_TICKS, PLAYER_DASH_INVULN_TICKS, PLAYER_DASH_SPEED,
    PLAYER_DASH_STAMINA_COST_BP, PLAYER_DASH_TICKS, PLAYER_MOVE_SPEED, POTION_HEAL_BP,
    PendingProjectile,
};

impl BlueprintHooks {
    pub(super) fn update_player(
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

    pub(super) fn update_enemies(
        &mut self,
        ctx: &mut PhaseContext<'_>,
        spawns: &mut Vec<PendingProjectile>,
    ) {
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
}

/// Projects actor velocity along solid walls/doors within one tick step so fast
/// dashes and lunges slide smoothly without violating `no_wall_tunneling`.
fn slide_velocity_against_walls(
    ctx: &PhaseContext<'_>,
    actor: EntityId,
    vel: Vec2,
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
    gameplay_slide_velocity(
        ctx.physics,
        origin,
        vel,
        radius,
        wall_filter,
        aetheria_math::DT_SECS,
    )
}
