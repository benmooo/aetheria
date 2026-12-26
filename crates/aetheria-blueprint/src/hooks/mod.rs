//! `BlueprintHooks` implementing `aetheria-sim`'s 7-phase `SimHooks` seam.

mod actors;
mod combat_rooms;
mod sim_hooks;

use aetheria_ecs::EntityId;
use aetheria_math::Vec2;

use crate::invariants::DEFAULT_MAX_PENETRATION_DEPTH;
use crate::state::BlueprintState;

pub(super) const PLAYER_MOVE_SPEED: f32 = 120.0;
pub(super) const PLAYER_DASH_SPEED: f32 = 300.0;
pub(super) const PLAYER_DASH_TICKS: u32 = 10;
pub(super) const PLAYER_DASH_INVULN_TICKS: u32 = 12;
pub(super) const PLAYER_DASH_COOLDOWN_TICKS: u32 = 30;
pub(super) const PLAYER_DASH_STAMINA_COST_BP: i64 = 2_500;
pub(super) const PLAYER_HURT_INVULN_TICKS: u32 = 30;
pub(super) const PLAYER_BOLT_SPEED: f32 = 240.0;
pub(super) const PLAYER_BOLT_TTL_TICKS: u32 = 90;
pub(super) const ENEMY_BOLT_SPEED: f32 = 140.0;
pub(super) const ENEMY_BOLT_TTL_TICKS: u32 = 110;
pub(super) const HITSTOP_ON_HIT_TICKS: u32 = 2;
pub(super) const POTION_HEAL_BP: i64 = 3_000;
pub(super) const COIN_VALUE_BP: i64 = 1_000;
pub(super) const SPIKE_DAMAGE_BP: i64 = 750;

/// Authoritative gameplay hook implementation for `aetheria-blueprint`.
pub struct BlueprintHooks {
    pub(super) state: BlueprintState,
    pub(super) max_penetration_depth: f32,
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

pub(super) struct PendingProjectile {
    pub(super) owner: EntityId,
    pub(super) is_player: bool,
    pub(super) position: Vec2,
    pub(super) dir: Vec2,
    pub(super) speed: f32,
    pub(super) damage_bp: i64,
    pub(super) ttl_ticks: u32,
}
