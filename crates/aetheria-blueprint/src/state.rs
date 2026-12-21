//! Authoritative blueprint simulation state and collision layer constants.

use std::collections::BTreeMap;

use aetheria_ecs::EntityId;
use aetheria_math::{Vec2, canonicalize_f32};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use thiserror::Error;

use crate::components::Cooldowns;

/// Collision layer bitmask: solid static walls.
pub const LAYER_WORLD: u32 = 1 << 0;
/// Collision layer bitmask: player actor.
pub const LAYER_PLAYER: u32 = 1 << 1;
/// Collision layer bitmask: enemy actors.
pub const LAYER_ENEMY: u32 = 1 << 2;
/// Collision layer bitmask: player-owned projectiles.
pub const LAYER_PROJECTILE_PLAYER: u32 = 1 << 3;
/// Collision layer bitmask: enemy-owned projectiles.
pub const LAYER_PROJECTILE_ENEMY: u32 = 1 << 4;
/// Collision layer bitmask: collectible pickups (coins, potions, keys).
pub const LAYER_PICKUP: u32 = 1 << 5;
/// Collision layer bitmask: locked and exit doors.
pub const LAYER_DOOR: u32 = 1 << 6;
/// Collision layer bitmask: spike hazards.
pub const LAYER_HAZARD: u32 = 1 << 7;
/// Collision layer bitmask: destructible crates.
pub const LAYER_CRATE: u32 = 1 << 8;

/// Errors returned by `aetheria-blueprint` setup and scenario helpers.
#[derive(Clone, Debug, Error)]
pub enum BlueprintError {
    /// Default embedded project failed spec validation.
    #[error("blueprint spec compilation failed ({} diagnostics)", .0.len())]
    SpecValidation(Vec<aetheria_spec::Diagnostic>),
    /// Requested level ID does not exist in the compiled project.
    #[error("unknown blueprint level: {0}")]
    UnknownLevel(String),
    /// Physics backend rejected entity/collider creation.
    #[error("physics error: {0}")]
    Physics(#[from] aetheria_physics::PhysicsError),
    /// ECS operation failed.
    #[error("ecs error: {0}")]
    Ecs(#[from] aetheria_ecs::EcsError),
}

/// Authoritative player state machine (`docs/specs/blueprint-roguelike.md` §4).
#[derive(
    Copy, Clone, Debug, Eq, PartialEq, Ord, PartialOrd, Hash, Serialize, Deserialize, JsonSchema,
)]
pub enum PlayerState {
    /// Standing still awaiting movement or actions.
    Idle,
    /// Moving under player input.
    Move,
    /// Executing a CCD dash with invulnerability frames.
    Dash,
    /// Active attack recovery window.
    Attack,
    /// Brief authoritative hitstop freeze-frame.
    Hitstop,
    /// Player HP reached zero.
    Dead,
}

/// Persisted blueprint hook state (`postcard`-safe, included in `SimSnapshot`).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct BlueprintState {
    /// Currently loaded level identifier.
    pub level_id: String,
    /// Level width in world units.
    pub level_width: f32,
    /// Level height in world units.
    pub level_height: f32,
    /// Active authoritative player entity.
    pub player_entity: Option<EntityId>,
    /// Player state machine state.
    pub player_state: PlayerState,
    /// Authoritative freeze-frame ticks remaining (inside state hash).
    pub hitstop_ticks: u32,
    /// Remaining ticks in active dash.
    pub dash_ticks: u32,
    /// Normalized dash direction vector.
    pub dash_dir: Vec2,
    /// Remaining ticks in active attack animation/lock.
    pub attack_ticks: u32,
    /// Last aim direction used when firing with zero aim input.
    pub last_aim_dir: Vec2,
    /// Previous tick cooldowns per entity for `cooldowns_monotonic` checking.
    pub prev_cooldowns: BTreeMap<EntityId, Cooldowns>,
    /// Entities whose cooldowns were legitimately reset/increased this tick.
    pub cooldown_resets: Vec<EntityId>,
    /// Previous tick projectile TTL values for `no_orphan_projectiles` checking.
    pub prev_projectiles: BTreeMap<EntityId, u32>,
    /// Enemy archetype ID per live enemy entity.
    pub enemy_archetypes: BTreeMap<EntityId, String>,
    /// Entities marked for removal from both ECS and physics at end of tick.
    pub pending_physics_removals: Vec<EntityId>,
    /// True once player has touched the exit portal.
    pub exit_reached: bool,
    /// Total enemies defeated this run.
    pub enemies_killed: u32,
    /// Total crates broken this run.
    pub crates_broken: u32,
    /// Total keys collected this run.
    pub keys_picked: u32,
    /// Total doors unlocked this run.
    pub doors_unlocked: u32,
    /// Total rooms transitioned to `Cleared` or `ExitOpen`.
    pub rooms_cleared: u32,
    /// Total pickups collected (coins + potions).
    pub pickups_collected: u32,
    /// Total projectiles spawned.
    pub projectiles_spawned: u32,
}

impl BlueprintState {
    /// Creates an empty initialized state for `level_id`.
    #[must_use]
    pub fn new(level_id: String, level_width: f32, level_height: f32) -> Self {
        Self {
            level_id,
            level_width: canonicalize_f32(level_width),
            level_height: canonicalize_f32(level_height),
            player_entity: None,
            player_state: PlayerState::Idle,
            hitstop_ticks: 0,
            dash_ticks: 0,
            dash_dir: Vec2::X,
            attack_ticks: 0,
            last_aim_dir: Vec2::X,
            prev_cooldowns: BTreeMap::new(),
            cooldown_resets: Vec::new(),
            prev_projectiles: BTreeMap::new(),
            enemy_archetypes: BTreeMap::new(),
            pending_physics_removals: Vec::new(),
            exit_reached: false,
            enemies_killed: 0,
            crates_broken: 0,
            keys_picked: 0,
            doors_unlocked: 0,
            rooms_cleared: 0,
            pickups_collected: 0,
            projectiles_spawned: 0,
        }
    }

    /// Normalizes all float fields before snapshotting.
    pub fn canonicalize(&mut self) {
        self.level_width = canonicalize_f32(self.level_width);
        self.level_height = canonicalize_f32(self.level_height);
        self.dash_dir = self.dash_dir.canonicalized();
        self.last_aim_dir = self.last_aim_dir.canonicalized();
    }
}

/// Converts an ECS [`EntityId`] into a physics [`aetheria_physics::EntityKey`].
#[inline]
#[must_use]
pub const fn entity_key(id: EntityId) -> aetheria_physics::EntityKey {
    aetheria_physics::EntityKey::from_parts(id.index, id.r#gen)
}

/// Converts a physics [`aetheria_physics::EntityKey`] back into an ECS [`EntityId`].
#[inline]
#[must_use]
pub const fn entity_id(key: aetheria_physics::EntityKey) -> EntityId {
    EntityId::new(key.index(), key.generation())
}
