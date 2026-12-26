use std::collections::BTreeMap;

use aetheria_math::{DT_SECS, Vec2, canonicalize_f32};
use aetheria_physics::{EntityKey, PhysicsBackend};
use aetheria_sim::{
    InvariantViolation, PhaseContext, PresentationCue, Severity, SimError, SimHooks, TickPhase,
};

use crate::combat_core::{Aabb2D, DamageSpec, apply_damage_bp};
use crate::kinematics_platformer::{
    MovingPlatform, OneWayLedge, PlatformerContacts, step_moving_platform, step_platformer_body,
};
use crate::status_effects::{compute_stat_modifiers, tick_statuses};
use crate::world_flow::LevelTransitionRequest;

use super::platformer_state::PlatformerState;

/// Ready-to-run [`SimHooks`] driver implementing a deterministic 2D precision platformer.
///
/// External games (e.g., `games/skybound_platformer/`) can mount this directly onto
/// `aetheria_sim::SimWorld` with zero modifications to core engine crates.
pub struct PlatformerHooks {
    state: PlatformerState,
}

impl PlatformerHooks {
    /// Constructs platformer hooks owning `state`.
    #[must_use]
    pub const fn new(state: PlatformerState) -> Self {
        Self { state }
    }

    /// Returns a shared reference to the internal [`PlatformerState`].
    #[must_use]
    pub const fn state(&self) -> &PlatformerState {
        &self.state
    }

    /// Returns a mutable reference to the internal [`PlatformerState`].
    pub fn state_mut(&mut self) -> &mut PlatformerState {
        &mut self.state
    }

    fn respawn_player(&mut self, ctx: &mut PhaseContext<'_>, reason: &str) {
        let target = self
            .state
            .world_flow
            .active_spawn_pos()
            .unwrap_or(self.state.spawn_pos);
        self.state.player_pos = target.canonicalized();
        self.state.player_body.velocity = Vec2::ZERO;
        self.state.player_body.coyote_ticks = 0;
        self.state.player_body.jump_buffer_ticks = 0;
        self.state.riding_platform = None;
        ctx.emit_event(
            TickPhase::CombatAndState,
            self.state.player_entity,
            None,
            "checkpoint_respawn",
            format!("{{\"reason\":\"{reason}\"}}"),
        );
    }
}

impl SimHooks for PlatformerHooks {
    fn on_gameplay_intent(&mut self, ctx: &mut PhaseContext<'_>) {
        // Tick down invulnerability frames even during hitstop.
        self.state.player_invuln_ticks = self.state.player_invuln_ticks.saturating_sub(1);

        // Advance status effects (DoT/HoT) monotonically.
        let status_report = tick_statuses(&mut self.state.player_status);
        if status_report.net_hp_delta_bp != 0 {
            self.state.player_hp_bp = (self.state.player_hp_bp + status_report.net_hp_delta_bp)
                .clamp(0, self.state.player_max_hp_bp);
        }

        // Freeze gameplay kinematics during hitstop.
        if self.state.hitstop.tick_down() {
            return;
        }

        let dt = DT_SECS;

        // 1. Advance moving platforms and track delta for rider carry.
        let mut platform_deltas: BTreeMap<String, Vec2> = BTreeMap::new();
        for plat in &mut self.state.moving_platforms {
            let delta = step_moving_platform(plat, dt);
            platform_deltas.insert(plat.id.clone(), delta);
        }
        if let Some(pid) = &self.state.riding_platform
            && let Some(delta) = platform_deltas.get(pid)
        {
            self.state.player_pos = Vec2::new(
                self.state.player_pos.x + delta.x,
                self.state.player_pos.y + delta.y,
            )
            .canonicalized();
        }

        // 2. Decode player input and compute stat-modified platformer config.
        let frame = ctx
            .inputs
            .iter()
            .find(|f| f.player_id == 0)
            .copied()
            .unwrap_or_default();
        let input = self.state.input_mapping.decode(frame);
        let mods = compute_stat_modifiers(&self.state.status_config, &self.state.player_status);
        let mut eff_cfg = self.state.config;
        eff_cfg.max_run_speed =
            canonicalize_f32(eff_cfg.max_run_speed * (mods.move_speed_mult_bp as f32 / 10_000.0));
        eff_cfg.jump_speed =
            canonicalize_f32(eff_cfg.jump_speed * (mods.jump_mult_bp as f32 / 10_000.0));
        eff_cfg.gravity =
            canonicalize_f32(eff_cfg.gravity * (mods.gravity_mult_bp as f32 / 10_000.0));

        // 3. Probe pre-step contacts (ground, ceiling, walls) against solid AABBs + ledges + platforms.
        let prev_box = self.state.player_aabb();
        let contacts = sample_contacts(
            &prev_box,
            &self.state.solid_aabbs,
            &self.state.one_way_ledges,
            &self.state.moving_platforms,
            self.state.player_body.drop_through_ticks > 0,
        );

        let step_out =
            step_platformer_body(&eff_cfg, &mut self.state.player_body, input, contacts, dt);

        // Emit presentation cues / authoritative events for jumps and landings.
        if step_out.jumped {
            ctx.emit_event(
                TickPhase::GameplayIntent,
                self.state.player_entity,
                None,
                "player_jump",
                "{}",
            );
            ctx.emit_cue(PresentationCue::new(
                ctx.tick,
                "sfx_jump",
                self.state.player_entity,
                self.state.player_pos.x,
                self.state.player_pos.y,
                0.9,
            ));
        }
        if step_out.wall_jumped {
            ctx.emit_event(
                TickPhase::GameplayIntent,
                self.state.player_entity,
                None,
                "player_wall_jump",
                "{}",
            );
            ctx.emit_cue(PresentationCue::new(
                ctx.tick,
                "sfx_wall_jump",
                self.state.player_entity,
                self.state.player_pos.x,
                self.state.player_pos.y,
                1.0,
            ));
        }
        if step_out.landed {
            ctx.emit_cue(PresentationCue::new(
                ctx.tick,
                "sfx_land",
                self.state.player_entity,
                self.state.player_pos.x,
                self.state.player_pos.y,
                0.6,
            ));
        }

        // 4. Integrate X then Y deterministically against solids, one-way ledges, and moving platforms.
        let hw = self.state.player_half_extents.x;
        let hh = self.state.player_half_extents.y;
        let mut next_x = self.state.player_pos.x + step_out.velocity.x * dt;
        let mut next_y = self.state.player_pos.y;

        // Horizontal solid resolution.
        for solid in &self.state.solid_aabbs {
            let candidate = Aabb2D::from_center(Vec2::new(next_x, next_y), hw, hh);
            if candidate.overlaps(solid) {
                if step_out.velocity.x > 0.0 {
                    next_x = solid.min_x - hw;
                    self.state.player_body.velocity.x = 0.0;
                } else if step_out.velocity.x < 0.0 {
                    next_x = solid.max_x + hw;
                    self.state.player_body.velocity.x = 0.0;
                }
            }
        }

        // Vertical solid + one-way + moving platform resolution.
        let prev_bottom = next_y + hh;
        next_y += step_out.velocity.y * dt;
        let mut new_riding: Option<String> = None;
        let drop_active = self.state.player_body.drop_through_ticks > 0;

        for solid in &self.state.solid_aabbs {
            let candidate = Aabb2D::from_center(Vec2::new(next_x, next_y), hw, hh);
            if candidate.overlaps(solid) {
                if step_out.velocity.y >= 0.0 {
                    next_y = solid.min_y - hh;
                    self.state.player_body.velocity.y = 0.0;
                    self.state.player_body.grounded = true;
                } else {
                    next_y = solid.max_y + hh;
                    self.state.player_body.velocity.y = 0.0;
                }
            }
        }

        let actor_left = next_x - hw;
        let actor_right = next_x + hw;
        let next_bottom = next_y + hh;
        for ledge in &self.state.one_way_ledges {
            if let Some(snap_y) = ledge.check_landing(
                actor_left,
                actor_right,
                prev_bottom,
                next_bottom,
                drop_active,
                2.0,
            ) {
                next_y = snap_y - hh;
                self.state.player_body.velocity.y = 0.0;
                self.state.player_body.grounded = true;
            }
        }
        for plat in &self.state.moving_platforms {
            let top = plat.top_y();
            let ledge_view = OneWayLedge {
                id: plat.id.clone(),
                x: plat.left_x(),
                y: top,
                width: plat.half_width * 2.0,
            };
            if let Some(snap_y) = ledge_view.check_landing(
                actor_left,
                actor_right,
                prev_bottom,
                next_bottom,
                drop_active,
                3.0,
            ) {
                next_y = snap_y - hh;
                self.state.player_body.velocity.y = 0.0;
                self.state.player_body.grounded = true;
                new_riding = Some(plat.id.clone());
            } else if !plat.one_way {
                let pbox = Aabb2D::from_center(plat.position, plat.half_width, plat.half_height);
                let cbox = Aabb2D::from_center(Vec2::new(next_x, next_y), hw, hh);
                if cbox.overlaps(&pbox) && step_out.velocity.y < 0.0 {
                    next_y = pbox.max_y + hh;
                    self.state.player_body.velocity.y = 0.0;
                }
            }
        }

        self.state.riding_platform = new_riding;
        self.state.player_pos = Vec2::new(next_x, next_y).canonicalized();
        self.state.player_body.canonicalize();

        // 5. Sync body state into Rapier2dBackend if attached.
        if self.state.sync_physics_body
            && let Some(pid) = self.state.player_entity
        {
            let key = EntityKey::from_parts(pid.index, pid.r#gen);
            let _ = ctx
                .physics
                .set_linear_velocity(key, self.state.player_body.velocity);
            let _ = ctx.physics.set_position(key, self.state.player_pos);
        }
    }

    fn on_combat_and_state(&mut self, ctx: &mut PhaseContext<'_>) {
        let pbox = self.state.player_aabb();
        let ppos = self.state.player_pos;

        // 1. Collect shards (sorted by ID via BTreeMap).
        let mut collected_ids = Vec::new();
        for (id, shard) in &mut self.state.shards {
            if shard.collected {
                continue;
            }
            let dist = Vec2::new(shard.position.x - ppos.x, shard.position.y - ppos.y).length();
            if dist
                <= shard.radius
                    + self
                        .state
                        .player_half_extents
                        .x
                        .max(self.state.player_half_extents.y)
            {
                shard.collected = true;
                self.state.shards_collected = self.state.shards_collected.saturating_add(1);
                let _ = self
                    .state
                    .player_inventory
                    .currencies
                    .credit("shards", shard.value_bp);
                collected_ids.push(id.clone());
            }
        }
        for id in collected_ids {
            ctx.emit_event(
                TickPhase::CombatAndState,
                self.state.player_entity,
                None,
                "shard_collected",
                format!("{{\"id\":\"{id}\"}}"),
            );
            ctx.emit_cue(PresentationCue::new(
                ctx.tick,
                "sfx_shard",
                self.state.player_entity,
                ppos.x,
                ppos.y,
                0.85,
            ));
        }

        // 2. Activate checkpoints on proximity.
        let mut cp_activated = Vec::new();
        for (id, cp) in &self.state.world_flow.checkpoints {
            if self.state.activated_checkpoints.contains(id) {
                continue;
            }
            let dist = Vec2::new(cp.spawn_pos.x - ppos.x, cp.spawn_pos.y - ppos.y).length();
            if dist <= 18.0 {
                cp_activated.push(id.clone());
            }
        }
        for id in cp_activated {
            if self.state.world_flow.activate_checkpoint(&id).is_ok() {
                self.state.activated_checkpoints.insert(id.clone());
                ctx.emit_event(
                    TickPhase::CombatAndState,
                    self.state.player_entity,
                    None,
                    "checkpoint_activated",
                    format!("{{\"id\":\"{id}\"}}"),
                );
            }
        }

        // 3. Check hazard overlaps.
        let mut hazard_hit: Option<(String, i64, bool)> = None;
        for (id, haz) in &self.state.hazards {
            if pbox.overlaps(&haz.bounds) {
                hazard_hit = Some((id.clone(), haz.damage_bp, haz.respawn_on_hit));
                break;
            }
        }
        if let Some((hid, dmg_bp, respawn)) = hazard_hit {
            let res = apply_damage_bp(
                self.state.player_hp_bp,
                self.state.player_max_hp_bp,
                self.state.player_invuln_ticks,
                &DamageSpec::simple(dmg_bp, 30, 3),
            );
            if res.applied {
                self.state.player_hp_bp = res.new_hp_bp;
                self.state.player_invuln_ticks = res.new_invuln_ticks;
                self.state.hitstop.trigger(res.hitstop_ticks);
                ctx.emit_event(
                    TickPhase::CombatAndState,
                    self.state.player_entity,
                    None,
                    "damage_applied",
                    format!(
                        "{{\"hazard\":\"{hid}\",\"damage_bp\":{},\"hp_bp\":{}}}",
                        res.damage_dealt_bp, res.new_hp_bp
                    ),
                );
                if res.killed {
                    self.state.deaths = self.state.deaths.saturating_add(1);
                    self.state.player_hp_bp = self.state.player_max_hp_bp;
                    self.respawn_player(ctx, "hazard_lethal");
                } else if respawn {
                    self.respawn_player(ctx, "hazard_respawn");
                }
            }
        }

        // 4. Pit-fall respawn below level bottom.
        if self.state.player_pos.y > self.state.level_height + self.state.bounds_margin {
            self.state.deaths = self.state.deaths.saturating_add(1);
            self.respawn_player(ctx, "pit_fall");
        }

        // 5. Goal gate transition.
        if !self.state.goal_reached
            && let Some((bounds, target_level)) = self.state.goal_gate.clone()
            && pbox.overlaps(&bounds)
        {
            self.state.goal_reached = true;
            self.state
                .world_flow
                .request_transition(LevelTransitionRequest {
                    target_level: target_level.clone(),
                    entry_spawn: "start".to_string(),
                    reason: "goal_gate".to_string(),
                });
            ctx.emit_event(
                TickPhase::CombatAndState,
                self.state.player_entity,
                None,
                "goal_reached",
                format!("{{\"target_level\":\"{target_level}\"}}"),
            );
        }
    }

    fn on_invariant_check(&mut self, ctx: &mut PhaseContext<'_>) {
        let tick = ctx.tick;
        let p = self.state.player_pos;
        let v = self.state.player_body.velocity;
        if !p.is_finite() || !v.is_finite() {
            ctx.violations.push(InvariantViolation {
                rule_id: "finite_transforms".to_string(),
                severity: Severity::Fatal,
                tick,
                phase: TickPhase::InvariantCheck,
                entities: self.state.player_entity.into_iter().collect(),
                detail: format!(
                    "Non-finite player state pos=({},{}) vel=({},{})",
                    p.x, p.y, v.x, v.y
                ),
            });
        }
        if self.state.player_hp_bp < 0 || self.state.player_hp_bp > self.state.player_max_hp_bp {
            ctx.violations.push(InvariantViolation {
                rule_id: "hp_within_bounds".to_string(),
                severity: Severity::Error,
                tick,
                phase: TickPhase::InvariantCheck,
                entities: self.state.player_entity.into_iter().collect(),
                detail: format!(
                    "player_hp_bp={} outside [0, {}]",
                    self.state.player_hp_bp, self.state.player_max_hp_bp
                ),
            });
        }
    }

    fn snapshot_hooks(&self) -> Option<Vec<u8>> {
        let mut s = self.state.clone();
        s.canonicalize();
        postcard::to_allocvec(&s).ok()
    }

    fn restore_hooks(&mut self, bytes: &[u8]) -> Result<(), SimError> {
        let decoded: PlatformerState =
            postcard::from_bytes(bytes).map_err(|e| SimError::Snapshot(e.to_string()))?;
        self.state = decoded;
        Ok(())
    }
}

fn sample_contacts(
    player_box: &Aabb2D,
    solids: &[Aabb2D],
    ledges: &[OneWayLedge],
    platforms: &[MovingPlatform],
    drop_through_active: bool,
) -> PlatformerContacts {
    let eps = 1.5;
    let mut c = PlatformerContacts::default();

    for s in solids {
        let horiz_overlap = player_box.max_x > s.min_x + 0.5 && player_box.min_x < s.max_x - 0.5;
        let vert_overlap = player_box.max_y > s.min_y + 0.5 && player_box.min_y < s.max_y - 0.5;
        if horiz_overlap && (player_box.max_y - s.min_y).abs() <= eps {
            c.on_ground = true;
        }
        if horiz_overlap && (player_box.min_y - s.max_y).abs() <= eps {
            c.on_ceiling = true;
        }
        if vert_overlap && (player_box.min_x - s.max_x).abs() <= eps {
            c.on_wall_left = true;
        }
        if vert_overlap && (player_box.max_x - s.min_x).abs() <= eps {
            c.on_wall_right = true;
        }
    }

    if !drop_through_active {
        for ledge in ledges {
            let horiz_overlap =
                player_box.max_x > ledge.x + 0.5 && player_box.min_x < ledge.x + ledge.width - 0.5;
            if horiz_overlap && (player_box.max_y - ledge.y).abs() <= eps {
                c.on_ground = true;
            }
        }
        for plat in platforms {
            let horiz_overlap =
                player_box.max_x > plat.left_x() + 0.5 && player_box.min_x < plat.right_x() - 0.5;
            if horiz_overlap && (player_box.max_y - plat.top_y()).abs() <= eps + 1.0 {
                c.on_ground = true;
            }
        }
    }

    c
}
