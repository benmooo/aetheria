use aetheria_math::{Vec2, canonicalize_f32};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use crate::error::{GameplayError, ensure_finite, ensure_non_negative, ensure_positive};

/// Default coyote-time forgiveness window in ticks (100 ms @ 60 Hz).
pub const DEFAULT_COYOTE_TICKS: u32 = 6;
/// Default jump-buffer forgiveness window in ticks (100 ms @ 60 Hz).
pub const DEFAULT_JUMP_BUFFER_TICKS: u32 = 6;

/// Tuning parameters for 2D precision platformer movement (Y-down: `+Y` is down).
#[derive(Copy, Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct PlatformerConfig {
    /// Maximum horizontal run speed (world units / sec).
    pub max_run_speed: f32,
    /// Horizontal acceleration while grounded (units / sec^2).
    pub ground_accel: f32,
    /// Horizontal deceleration while grounded with neutral input (units / sec^2).
    pub ground_friction: f32,
    /// Horizontal acceleration while airborne (units / sec^2).
    pub air_accel: f32,
    /// Horizontal deceleration while airborne with neutral input (units / sec^2).
    pub air_drag: f32,
    /// Downward gravitational acceleration (`> 0.0`, units / sec^2).
    pub gravity: f32,
    /// Terminal downward falling speed (`> 0.0`, units / sec).
    pub max_fall_speed: f32,
    /// Upward jump speed magnitude (`> 0.0`, applied as `-jump_speed` in Y-down).
    pub jump_speed: f32,
    /// Multiplier (`0.0..=1.0`) applied to upward `vy` when jump is released early.
    pub jump_cut_multiplier: f32,
    /// Forgiveness ticks after walking off a ledge during which jumping is still allowed.
    pub coyote_ticks: u32,
    /// Forgiveness ticks before landing during which a jump press is remembered.
    pub jump_buffer_ticks: u32,
    /// Maximum downward speed while sliding against a wall (units / sec).
    pub wall_slide_max_speed: f32,
    /// Horizontal kick speed away from the wall on wall-jump (units / sec).
    pub wall_jump_vx: f32,
    /// Upward speed magnitude on wall-jump (`> 0.0`, applied as `-wall_jump_vy`).
    pub wall_jump_vy: f32,
    /// Ticks after a wall-jump during which horizontal steering toward the wall is locked out.
    pub wall_jump_lock_ticks: u32,
}

impl Default for PlatformerConfig {
    fn default() -> Self {
        Self {
            max_run_speed: 135.0,
            ground_accel: 1400.0,
            ground_friction: 1200.0,
            air_accel: 900.0,
            air_drag: 260.0,
            gravity: 620.0,
            max_fall_speed: 320.0,
            jump_speed: 245.0,
            jump_cut_multiplier: 0.45,
            coyote_ticks: DEFAULT_COYOTE_TICKS,
            jump_buffer_ticks: DEFAULT_JUMP_BUFFER_TICKS,
            wall_slide_max_speed: 75.0,
            wall_jump_vx: 165.0,
            wall_jump_vy: 230.0,
            wall_jump_lock_ticks: 8,
        }
    }
}

impl PlatformerConfig {
    /// Validates all numeric tuning fields.
    pub fn validate(&self) -> Result<(), GameplayError> {
        ensure_positive(self.max_run_speed, "platformer.max_run_speed")?;
        ensure_positive(self.ground_accel, "platformer.ground_accel")?;
        ensure_non_negative(self.ground_friction, "platformer.ground_friction")?;
        ensure_positive(self.air_accel, "platformer.air_accel")?;
        ensure_non_negative(self.air_drag, "platformer.air_drag")?;
        ensure_positive(self.gravity, "platformer.gravity")?;
        ensure_positive(self.max_fall_speed, "platformer.max_fall_speed")?;
        ensure_positive(self.jump_speed, "platformer.jump_speed")?;
        let cut = ensure_finite(self.jump_cut_multiplier, "platformer.jump_cut_multiplier")?;
        if !(0.0..=1.0).contains(&cut) {
            return Err(GameplayError::InvalidConfig {
                field: "platformer.jump_cut_multiplier".to_string(),
                reason: "must be in 0.0..=1.0".to_string(),
            });
        }
        ensure_positive(self.wall_slide_max_speed, "platformer.wall_slide_max_speed")?;
        ensure_positive(self.wall_jump_vx, "platformer.wall_jump_vx")?;
        ensure_positive(self.wall_jump_vy, "platformer.wall_jump_vy")?;
        Ok(())
    }

    /// Normalizes signed zeros across all float fields.
    pub fn canonicalize(&mut self) {
        self.max_run_speed = canonicalize_f32(self.max_run_speed);
        self.ground_accel = canonicalize_f32(self.ground_accel);
        self.ground_friction = canonicalize_f32(self.ground_friction);
        self.air_accel = canonicalize_f32(self.air_accel);
        self.air_drag = canonicalize_f32(self.air_drag);
        self.gravity = canonicalize_f32(self.gravity);
        self.max_fall_speed = canonicalize_f32(self.max_fall_speed);
        self.jump_speed = canonicalize_f32(self.jump_speed);
        self.jump_cut_multiplier = canonicalize_f32(self.jump_cut_multiplier);
        self.wall_slide_max_speed = canonicalize_f32(self.wall_slide_max_speed);
        self.wall_jump_vx = canonicalize_f32(self.wall_jump_vx);
        self.wall_jump_vy = canonicalize_f32(self.wall_jump_vy);
    }

    /// Derives the theoretical max jump apex height (world units) for reachability proofs.
    #[must_use]
    pub fn max_jump_height(&self) -> f32 {
        if self.gravity <= 0.0 {
            return 0.0;
        }
        canonicalize_f32((self.jump_speed * self.jump_speed) / (2.0 * self.gravity))
    }

    /// Derives the theoretical max flat-ground horizontal jump span (world units).
    #[must_use]
    pub fn max_jump_distance(&self) -> f32 {
        if self.gravity <= 0.0 {
            return 0.0;
        }
        let air_time = (2.0 * self.jump_speed) / self.gravity;
        canonicalize_f32(self.max_run_speed * air_time)
    }
}

/// Quantized per-tick input fed to [`super::step_platformer_body`].
#[derive(Copy, Clone, Debug, Default, Eq, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct PlatformerInput {
    /// Horizontal movement axis (`-1`, `0`, or `+1`).
    pub move_x: i8,
    /// `true` while the jump button is held down this tick.
    pub jump_held: bool,
    /// `true` when the jump button transitioned from up to down this tick.
    pub jump_just_pressed: bool,
    /// `true` when the player requests dropping through a one-way ledge.
    pub drop_through: bool,
}

/// Environment contact flags sampled before stepping platformer kinematics.
#[derive(Copy, Clone, Debug, Default, Eq, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct PlatformerContacts {
    /// Standing on solid ground or a one-way ledge.
    pub on_ground: bool,
    /// Touching a solid ceiling above.
    pub on_ceiling: bool,
    /// Touching a climbable wall on the left (`-X`).
    pub on_wall_left: bool,
    /// Touching a climbable wall on the right (`+X`).
    pub on_wall_right: bool,
}

/// Persistent per-actor platformer kinematics state (`postcard`-compatible).
#[derive(Copy, Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct PlatformerBodyState {
    /// Current velocity in world units / sec (Y-down).
    pub velocity: Vec2,
    /// Facing direction (`-1` = left, `+1` = right).
    pub facing_x: i8,
    /// Remaining coyote-time ticks.
    pub coyote_ticks: u32,
    /// Remaining jump-buffer ticks.
    pub jump_buffer_ticks: u32,
    /// Remaining ticks of horizontal lock after a wall-jump.
    pub wall_jump_lock_ticks: u32,
    /// True when the actor was standing on ground last tick.
    pub grounded: bool,
    /// True when the actor is currently sliding down a wall.
    pub wall_sliding: bool,
    /// Wall contact side while sliding (`-1` left, `+1` right, `0` none).
    pub wall_slide_dir: i8,
    /// True when jump was held on the previous tick (for edge detection).
    pub prev_jump_held: bool,
    /// True when the current upward jump can still be cut by releasing jump.
    pub jump_cut_available: bool,
    /// Remaining ticks to ignore one-way ledges after pressing drop-through.
    pub drop_through_ticks: u32,
}

impl Default for PlatformerBodyState {
    fn default() -> Self {
        Self {
            velocity: Vec2::ZERO,
            facing_x: 1,
            coyote_ticks: 0,
            jump_buffer_ticks: 0,
            wall_jump_lock_ticks: 0,
            grounded: false,
            wall_sliding: false,
            wall_slide_dir: 0,
            prev_jump_held: false,
            jump_cut_available: false,
            drop_through_ticks: 0,
        }
    }
}

impl PlatformerBodyState {
    /// Normalizes signed zeros in velocity.
    pub fn canonicalize(&mut self) {
        self.velocity = self.velocity.canonicalized();
    }
}

/// Output events and resulting velocity from [`super::step_platformer_body`].
#[derive(Copy, Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct PlatformerStepOutput {
    /// New actor linear velocity (Y-down, canonicalized).
    pub velocity: Vec2,
    /// True if a normal or coyote-time jump fired this tick.
    pub jumped: bool,
    /// True if a wall-jump fired this tick.
    pub wall_jumped: bool,
    /// True if variable jump cut truncated upward velocity this tick.
    pub jump_cut: bool,
    /// True if actor landed on ground from airborne state this tick.
    pub landed: bool,
}
