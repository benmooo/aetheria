use std::collections::{BTreeMap, BTreeSet};

use aetheria_ecs::EntityId;
use aetheria_math::{Vec2, canonicalize_f32};
use aetheria_sim::{BUTTON_DASH, BUTTON_INTERACT, InputFrame};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use crate::combat_core::{Aabb2D, HitstopState};
use crate::inventory_economy::{BoundedInventory, InventoryEconomyConfig};
use crate::kinematics_platformer::{
    MovingPlatform, OneWayLedge, PlatformerBodyState, PlatformerConfig, PlatformerInput,
};
use crate::status_effects::{StatusContainer, StatusEffectsConfig};
use crate::world_flow::WorldFlowState;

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

/// Serializable state for [`super::PlatformerHooks`] (`postcard`-compatible, hashed inside `SimSnapshot`).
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
