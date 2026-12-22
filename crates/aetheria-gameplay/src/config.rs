//! Declarative module composition (`GameplayModuleConfig` / `GameplayRuntime`)
//! and a ready-to-run deterministic `PlatformerHooks` (`aetheria_sim::SimHooks`) driver.

use std::collections::{BTreeMap, BTreeSet};

use aetheria_ecs::EntityId;
use aetheria_math::{DT_SECS, Vec2, canonicalize_f32};
use aetheria_physics::{EntityKey, PhysicsBackend};
use aetheria_sim::{
    BUTTON_DASH, BUTTON_INTERACT, InputFrame, InvariantViolation, PhaseContext, PresentationCue,
    Severity, SimError, SimHooks, TickPhase,
};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use crate::combat_core::{Aabb2D, CombatCoreConfig, DamageSpec, HitstopState, apply_damage_bp};
use crate::error::GameplayError;
use crate::inventory_economy::{BoundedInventory, InventoryEconomyConfig};
use crate::kinematics_platformer::{
    MovingPlatform, OneWayLedge, PlatformerBodyState, PlatformerConfig, PlatformerContacts,
    PlatformerInput, step_moving_platform, step_platformer_body,
};
use crate::kinematics_topdown::{TopDownBodyState, TopDownKinematicsConfig};
use crate::spatial_ai::{AiFsmStateData, SpatialAiConfig};
use crate::status_effects::{
    StatusContainer, StatusEffectsConfig, compute_stat_modifiers, tick_statuses,
};
use crate::world_flow::{LevelTransitionRequest, WorldFlowConfig, WorldFlowState};

/// Opt-in configuration declaring which reusable 2D gameplay modules are active.
///
/// Matches ADR-0010 §2.1: games opt into only the modules their genre requires.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct GameplayModuleConfig {
    /// Top-down locomotion, dash, knockback, and wall-sliding.
    pub kinematics_topdown: Option<TopDownKinematicsConfig>,
    /// Side-scrolling platformer locomotion (coyote time, jump buffer, wall-jump, ledges).
    pub kinematics_platformer: Option<PlatformerConfig>,
    /// Hitbox/hurtbox combat, hitstop, i-frames, projectiles.
    pub combat_core: Option<CombatCoreConfig>,
    /// Timed buffs/debuffs, DoT/HoT, stat modifiers (`_bp`).
    pub status_effects: Option<StatusEffectsConfig>,
    /// Bounded slots, currencies (`_bp`), key bitmasks, loot tables.
    pub inventory_economy: Option<InventoryEconomyConfig>,
    /// Grid BFS/A*, line-of-sight, and AI FSM helpers.
    pub spatial_ai: Option<SpatialAiConfig>,
    /// Transitions, doors, gates, switches, checkpoints, and dialogue FSM.
    pub world_flow: Option<WorldFlowConfig>,
}

impl GameplayModuleConfig {
    /// Preset enabling standard top-down action/roguelike modules.
    #[must_use]
    pub fn topdown_default() -> Self {
        Self {
            kinematics_topdown: Some(TopDownKinematicsConfig::default()),
            kinematics_platformer: None,
            combat_core: Some(CombatCoreConfig::default()),
            status_effects: Some(StatusEffectsConfig::default()),
            inventory_economy: Some(InventoryEconomyConfig::default()),
            spatial_ai: Some(SpatialAiConfig::default()),
            world_flow: Some(WorldFlowConfig::default()),
        }
    }

    /// Preset enabling precision 2D platformer modules.
    #[must_use]
    pub fn platformer_default() -> Self {
        Self {
            kinematics_topdown: None,
            kinematics_platformer: Some(PlatformerConfig::default()),
            combat_core: Some(CombatCoreConfig::default()),
            status_effects: Some(StatusEffectsConfig::default()),
            inventory_economy: Some(InventoryEconomyConfig::default()),
            spatial_ai: None,
            world_flow: Some(WorldFlowConfig::default()),
        }
    }

    /// Returns canonical names of enabled modules in deterministic order.
    #[must_use]
    pub fn enabled_modules(&self) -> Vec<&'static str> {
        let mut out = Vec::new();
        if self.kinematics_topdown.is_some() {
            out.push("kinematics_topdown");
        }
        if self.kinematics_platformer.is_some() {
            out.push("kinematics_platformer");
        }
        if self.combat_core.is_some() {
            out.push("combat_core");
        }
        if self.status_effects.is_some() {
            out.push("status_effects");
        }
        if self.inventory_economy.is_some() {
            out.push("inventory_economy");
        }
        if self.spatial_ai.is_some() {
            out.push("spatial_ai");
        }
        if self.world_flow.is_some() {
            out.push("world_flow");
        }
        out
    }

    /// Validates all enabled module configurations.
    pub fn validate(&self) -> Result<(), GameplayError> {
        if let Some(cfg) = &self.kinematics_topdown {
            cfg.validate()?;
        }
        if let Some(cfg) = &self.kinematics_platformer {
            cfg.validate()?;
        }
        if let Some(cfg) = &self.combat_core {
            cfg.validate()?;
        }
        if let Some(cfg) = &self.status_effects {
            cfg.validate()?;
        }
        if let Some(cfg) = &self.inventory_economy {
            cfg.validate()?;
        }
        if let Some(cfg) = &self.spatial_ai {
            cfg.validate()?;
        }
        if let Some(cfg) = &self.world_flow {
            cfg.validate()?;
        }
        Ok(())
    }

    /// Normalizes signed zeros in all enabled module configs.
    pub fn canonicalize(&mut self) {
        if let Some(cfg) = &mut self.kinematics_topdown {
            cfg.canonicalize();
        }
        if let Some(cfg) = &mut self.kinematics_platformer {
            cfg.canonicalize();
        }
    }
}

/// Composable runtime state bag holding per-entity states for opted-in gameplay modules.
///
/// Strictly `postcard`-compatible and sorted via `BTreeMap` for deterministic hashing.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct GameplayRuntime {
    /// Active module configuration.
    pub config: GameplayModuleConfig,
    /// Per-entity top-down kinematic states.
    pub topdown_bodies: BTreeMap<EntityId, TopDownBodyState>,
    /// Per-entity platformer kinematic states.
    pub platformer_bodies: BTreeMap<EntityId, PlatformerBodyState>,
    /// Per-entity status effect containers.
    pub statuses: BTreeMap<EntityId, StatusContainer>,
    /// Per-entity bounded inventories.
    pub inventories: BTreeMap<EntityId, BoundedInventory>,
    /// Per-entity AI FSM states.
    pub ai_fsms: BTreeMap<EntityId, AiFsmStateData>,
    /// Global hitstop freeze tracker.
    pub hitstop: HitstopState,
    /// World progression state (doors, gates, switches, checkpoints, dialogue).
    pub world_flow: WorldFlowState,
}

impl GameplayRuntime {
    /// Constructs a validated empty runtime from `config`.
    pub fn from_config(mut config: GameplayModuleConfig) -> Result<Self, GameplayError> {
        config.validate()?;
        config.canonicalize();
        Ok(Self {
            config,
            topdown_bodies: BTreeMap::new(),
            platformer_bodies: BTreeMap::new(),
            statuses: BTreeMap::new(),
            inventories: BTreeMap::new(),
            ai_fsms: BTreeMap::new(),
            hitstop: HitstopState::default(),
            world_flow: WorldFlowState::default(),
        })
    }

    /// Canonicalizes all floating-point fields prior to snapshot encoding.
    pub fn canonicalize(&mut self) {
        self.config.canonicalize();
        for b in self.topdown_bodies.values_mut() {
            b.canonicalize();
        }
        for b in self.platformer_bodies.values_mut() {
            b.canonicalize();
        }
        self.world_flow.canonicalize();
    }

    /// Encodes the full runtime state deterministically via `postcard`.
    pub fn to_snapshot_bytes(&self) -> Result<Vec<u8>, GameplayError> {
        let mut copy = self.clone();
        copy.canonicalize();
        postcard::to_allocvec(&copy).map_err(|e| GameplayError::Snapshot(e.to_string()))
    }

    /// Restores a runtime state previously encoded by [`Self::to_snapshot_bytes`].
    pub fn from_snapshot_bytes(bytes: &[u8]) -> Result<Self, GameplayError> {
        postcard::from_bytes(bytes).map_err(|e| GameplayError::Snapshot(e.to_string()))
    }

    /// Removes all per-entity entries associated with a despawned entity.
    pub fn remove_entity(&mut self, id: EntityId) {
        self.topdown_bodies.remove(&id);
        self.platformer_bodies.remove(&id);
        self.statuses.remove(&id);
        self.inventories.remove(&id);
        self.ai_fsms.remove(&id);
    }
}

/// Configurable button mapping from [`InputFrame`] to [`PlatformerInput`].
#[derive(Copy, Clone, Debug, Eq, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct PlatformerInputMapping {
    /// Button mask triggering jump (default: `BUTTON_INTERACT` = bit 3, matching `input.toml`).
    pub jump_button_mask: u16,
    /// Optional secondary jump mask (default: `BUTTON_DASH` for ergonomic testing).
    pub alt_jump_button_mask: u16,
    /// Allow holding Up (`move_y < 0`) to jump.
    pub allow_up_as_jump: bool,
    /// Allow holding Down (`move_y > 0`) to drop through one-way ledges.
    pub allow_down_drop_through: bool,
}

impl Default for PlatformerInputMapping {
    fn default() -> Self {
        Self {
            jump_button_mask: BUTTON_INTERACT,
            alt_jump_button_mask: BUTTON_DASH,
            allow_up_as_jump: true,
            allow_down_drop_through: true,
        }
    }
}

impl PlatformerInputMapping {
    /// Decodes a quantized [`InputFrame`] into a [`PlatformerInput`].
    #[must_use]
    pub fn decode(&self, frame: InputFrame) -> PlatformerInput {
        let jump_btn = (frame.buttons & (self.jump_button_mask | self.alt_jump_button_mask)) != 0;
        let jump_up = self.allow_up_as_jump && frame.move_y < 0;
        PlatformerInput {
            move_x: frame.move_x.clamp(-1, 1),
            jump_held: jump_btn || jump_up,
            jump_just_pressed: false,
            drop_through: self.allow_down_drop_through && frame.move_y > 0,
        }
    }
}

/// Collectible shard entry tracked inside [`PlatformerState`].
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct ShardPickup {
    /// World center position.
    pub position: Vec2,
    /// Pickup radius.
    pub radius: f32,
    /// Currency value credited in `_bp` when collected.
    pub value_bp: i64,
    /// True once collected.
    pub collected: bool,
}

/// Hazard zone entry (spikes, pits) tracked inside [`PlatformerState`].
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct HazardZone {
    /// World-space bounding box.
    pub bounds: Aabb2D,
    /// Damage inflicted in `_bp`.
    pub damage_bp: i64,
    /// If true, teleports player back to the active checkpoint after taking damage.
    pub respawn_on_hit: bool,
}

/// Serializable state for [`PlatformerHooks`] (`postcard`-compatible, hashed inside `SimSnapshot`).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct PlatformerState {
    /// Active level identifier.
    pub level_id: String,
    /// Level width (world units).
    pub level_width: f32,
    /// Level height (world units).
    pub level_height: f32,
    /// Out-of-bounds margin for invariant checks.
    pub bounds_margin: f32,
    /// Tuning parameters for platformer kinematics.
    pub config: PlatformerConfig,
    /// Input button mapping.
    pub input_mapping: PlatformerInputMapping,
    /// Optional ECS entity bound to the player.
    pub player_entity: Option<EntityId>,
    /// Player world center position (Y-down).
    pub player_pos: Vec2,
    /// Player AABB half-extents.
    pub player_half_extents: Vec2,
    /// Initial respawn position.
    pub spawn_pos: Vec2,
    /// Player kinematic state.
    pub player_body: PlatformerBodyState,
    /// Player health in `_bp`.
    pub player_hp_bp: i64,
    /// Player maximum health in `_bp`.
    pub player_max_hp_bp: i64,
    /// Player remaining invulnerability ticks.
    pub player_invuln_ticks: u32,
    /// Solid static geometry (floors, walls, ceilings).
    pub solid_aabbs: Vec<Aabb2D>,
    /// One-way ledges.
    pub one_way_ledges: Vec<OneWayLedge>,
    /// Waypoint-driven moving platforms.
    pub moving_platforms: Vec<MovingPlatform>,
    /// Spike / hazard zones keyed deterministically by ID.
    pub hazards: BTreeMap<String, HazardZone>,
    /// Collectible shard pickups keyed deterministically by ID.
    pub shards: BTreeMap<String, ShardPickup>,
    /// Goal gate `(bounds, target_level)`.
    pub goal_gate: Option<(Aabb2D, String)>,
    /// True once player entered the goal gate.
    pub goal_reached: bool,
    /// Total shards collected.
    pub shards_collected: u32,
    /// Total player deaths / pit falls.
    pub deaths: u32,
    /// Status effects attached to player.
    pub player_status: StatusContainer,
    /// Status effects config.
    pub status_config: StatusEffectsConfig,
    /// Bounded player inventory & currency ledger.
    pub player_inventory: BoundedInventory,
    /// Hitstop freeze tracker.
    pub hitstop: HitstopState,
    /// World-flow state (checkpoints, switches, gates, doors, dialogue).
    pub world_flow: WorldFlowState,
    /// Optional list of already-triggered checkpoint entity IDs.
    pub activated_checkpoints: BTreeSet<String>,
    /// When true, syncs player position/velocity to matching body in `Rapier2dBackend`.
    pub sync_physics_body: bool,
    /// ID of the moving platform the player is currently riding (if any).
    pub riding_platform: Option<String>,
}

impl PlatformerState {
    /// Creates a new platformer stage state with sensible defaults.
    #[must_use]
    pub fn new(
        level_id: impl Into<String>,
        level_width: f32,
        level_height: f32,
        spawn_pos: Vec2,
    ) -> Self {
        let spawn = spawn_pos.canonicalized();
        Self {
            level_id: level_id.into(),
            level_width: canonicalize_f32(level_width),
            level_height: canonicalize_f32(level_height),
            bounds_margin: 16.0,
            config: PlatformerConfig::default(),
            input_mapping: PlatformerInputMapping::default(),
            player_entity: None,
            player_pos: spawn,
            player_half_extents: Vec2::new(5.0, 7.0),
            spawn_pos: spawn,
            player_body: PlatformerBodyState::default(),
            player_hp_bp: 10_000,
            player_max_hp_bp: 10_000,
            player_invuln_ticks: 0,
            solid_aabbs: Vec::new(),
            one_way_ledges: Vec::new(),
            moving_platforms: Vec::new(),
            hazards: BTreeMap::new(),
            shards: BTreeMap::new(),
            goal_gate: None,
            goal_reached: false,
            shards_collected: 0,
            deaths: 0,
            player_status: StatusContainer::default(),
            status_config: StatusEffectsConfig::default(),
            player_inventory: BoundedInventory::new(&InventoryEconomyConfig::default()),
            hitstop: HitstopState::default(),
            world_flow: WorldFlowState::default(),
            activated_checkpoints: BTreeSet::new(),
            sync_physics_body: true,
            riding_platform: None,
        }
    }

    /// Returns the player's current world-space AABB.
    #[must_use]
    pub fn player_aabb(&self) -> Aabb2D {
        Aabb2D::from_center(
            self.player_pos,
            self.player_half_extents.x,
            self.player_half_extents.y,
        )
    }

    /// Normalizes all floating-point fields before snapshotting.
    pub fn canonicalize(&mut self) {
        self.level_width = canonicalize_f32(self.level_width);
        self.level_height = canonicalize_f32(self.level_height);
        self.bounds_margin = canonicalize_f32(self.bounds_margin);
        self.config.canonicalize();
        self.player_pos = self.player_pos.canonicalized();
        self.player_half_extents = self.player_half_extents.canonicalized();
        self.spawn_pos = self.spawn_pos.canonicalized();
        self.player_body.canonicalize();
        for a in &mut self.solid_aabbs {
            a.canonicalize();
        }
        for l in &mut self.one_way_ledges {
            l.canonicalize();
        }
        for p in &mut self.moving_platforms {
            p.canonicalize();
        }
        for h in self.hazards.values_mut() {
            h.bounds.canonicalize();
        }
        for s in self.shards.values_mut() {
            s.position = s.position.canonicalized();
            s.radius = canonicalize_f32(s.radius);
        }
        if let Some((b, _)) = &mut self.goal_gate {
            b.canonicalize();
        }
        self.world_flow.canonicalize();
    }
}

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
