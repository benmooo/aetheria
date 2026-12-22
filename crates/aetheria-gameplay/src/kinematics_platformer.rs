//! Deterministic Y-down 2D precision platformer kinematics:
//! gravity, variable jump height, coyote time (default 6 ticks), jump buffering (default 6 ticks),
//! wall-slide / wall-jump, one-way ledges, and waypoint moving platforms.

use aetheria_math::{DT_SECS, Vec2, canonicalize_f32};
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

/// Quantized per-tick input fed to [`step_platformer_body`].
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

/// Output events and resulting velocity from [`step_platformer_body`].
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

/// Advances Y-down 2D platformer kinematics by one fixed tick.
///
/// Handles gravity, variable jump height, coyote time, jump buffering, wall-sliding,
/// and wall-jumping.
#[must_use]
pub fn step_platformer_body(
    cfg: &PlatformerConfig,
    state: &mut PlatformerBodyState,
    input: PlatformerInput,
    contacts: PlatformerContacts,
    dt_secs: f32,
) -> PlatformerStepOutput {
    let dt = if dt_secs.is_finite() && dt_secs > 0.0 {
        dt_secs
    } else {
        DT_SECS
    };
    let move_x = input.move_x.clamp(-1, 1);
    if move_x != 0 {
        state.facing_x = move_x;
    }

    let was_grounded = state.grounded;
    let landed = !was_grounded && contacts.on_ground && state.velocity.y >= 0.0;
    state.grounded = contacts.on_ground;

    // Update coyote timer.
    if contacts.on_ground {
        state.coyote_ticks = cfg.coyote_ticks;
        if state.velocity.y > 0.0 {
            state.velocity.y = 0.0;
        }
        state.jump_cut_available = false;
    } else {
        state.coyote_ticks = state.coyote_ticks.saturating_sub(1);
    }

    // Update ceiling bounce/clamp.
    if contacts.on_ceiling && state.velocity.y < 0.0 {
        state.velocity.y = 0.0;
    }

    // Jump edge detection & buffer timer.
    let just_pressed = input.jump_just_pressed || (input.jump_held && !state.prev_jump_held);
    let just_released = !input.jump_held && state.prev_jump_held;
    state.prev_jump_held = input.jump_held;

    if just_pressed {
        state.jump_buffer_ticks = cfg.jump_buffer_ticks;
    } else {
        state.jump_buffer_ticks = state.jump_buffer_ticks.saturating_sub(1);
    }

    // One-way ledge drop-through timer.
    if input.drop_through && contacts.on_ground {
        state.drop_through_ticks = 8;
        state.grounded = false;
        state.coyote_ticks = 0;
    } else {
        state.drop_through_ticks = state.drop_through_ticks.saturating_sub(1);
    }

    // Wall-jump lock timer.
    state.wall_jump_lock_ticks = state.wall_jump_lock_ticks.saturating_sub(1);

    // Wall-slide detection: airborne, descending or neutral, pushing toward wall.
    state.wall_sliding = false;
    state.wall_slide_dir = 0;
    if !contacts.on_ground && state.velocity.y >= 0.0 {
        if contacts.on_wall_left && move_x <= 0 {
            state.wall_sliding = true;
            state.wall_slide_dir = -1;
        } else if contacts.on_wall_right && move_x >= 0 {
            state.wall_sliding = true;
            state.wall_slide_dir = 1;
        }
    }

    // Horizontal acceleration / friction.
    if state.wall_jump_lock_ticks == 0 {
        let target_vx = (move_x as f32) * cfg.max_run_speed;
        let accel = if contacts.on_ground {
            if move_x != 0 {
                cfg.ground_accel
            } else {
                cfg.ground_friction
            }
        } else if move_x != 0 {
            cfg.air_accel
        } else {
            cfg.air_drag
        };
        state.velocity.x = approach_f32(state.velocity.x, target_vx, accel * dt);
    }

    // Apply gravity (clamped tighter when wall-sliding).
    let max_fall = if state.wall_sliding {
        cfg.wall_slide_max_speed
    } else {
        cfg.max_fall_speed
    };
    if !contacts.on_ground {
        state.velocity.y = (state.velocity.y + cfg.gravity * dt).min(max_fall);
    }

    // Variable jump height cut when jump is released early while ascending.
    let mut jump_cut = false;
    if just_released && state.jump_cut_available && state.velocity.y < 0.0 {
        state.velocity.y = canonicalize_f32(state.velocity.y * cfg.jump_cut_multiplier);
        state.jump_cut_available = false;
        jump_cut = true;
    }

    // Execute buffered jump (ground/coyote first, else wall-jump).
    let mut jumped = false;
    let mut wall_jumped = false;
    if state.jump_buffer_ticks > 0 {
        if state.coyote_ticks > 0 {
            state.velocity.y = -cfg.jump_speed;
            state.coyote_ticks = 0;
            state.jump_buffer_ticks = 0;
            state.grounded = false;
            state.jump_cut_available = true;
            jumped = true;
        } else if !contacts.on_ground && (contacts.on_wall_left || contacts.on_wall_right) {
            let away_dir: f32 = if contacts.on_wall_left { 1.0 } else { -1.0 };
            state.velocity.x = away_dir * cfg.wall_jump_vx;
            state.velocity.y = -cfg.wall_jump_vy;
            state.facing_x = if contacts.on_wall_left { 1 } else { -1 };
            state.wall_jump_lock_ticks = cfg.wall_jump_lock_ticks;
            state.jump_buffer_ticks = 0;
            state.wall_sliding = false;
            state.wall_slide_dir = 0;
            state.jump_cut_available = true;
            wall_jumped = true;
        }
    }

    state.canonicalize();
    PlatformerStepOutput {
        velocity: state.velocity,
        jumped,
        wall_jumped,
        jump_cut,
        landed,
    }
}

/// One-way platform ledge (blocks entities descending from above its top surface `y`).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct OneWayLedge {
    /// Stable ledge identifier.
    pub id: String,
    /// Left edge X coordinate.
    pub x: f32,
    /// Top surface Y coordinate (Y-down).
    pub y: f32,
    /// Horizontal width of the ledge.
    pub width: f32,
}

impl OneWayLedge {
    /// Returns `Some(snap_y)` when an actor moving from `prev_bottom_y` to `next_bottom_y`
    /// lands cleanly on top of this ledge within `epsilon`.
    #[must_use]
    pub fn check_landing(
        &self,
        actor_left_x: f32,
        actor_right_x: f32,
        prev_bottom_y: f32,
        next_bottom_y: f32,
        drop_through_active: bool,
        epsilon: f32,
    ) -> Option<f32> {
        if drop_through_active || next_bottom_y < prev_bottom_y {
            return None;
        }
        let overlaps_x = actor_right_x > self.x && actor_left_x < self.x + self.width;
        if !overlaps_x {
            return None;
        }
        let eps = epsilon.max(0.0);
        if prev_bottom_y <= self.y + eps && next_bottom_y >= self.y - eps {
            Some(canonicalize_f32(self.y))
        } else {
            None
        }
    }

    /// Normalizes signed zeros.
    pub fn canonicalize(&mut self) {
        self.x = canonicalize_f32(self.x);
        self.y = canonicalize_f32(self.y);
        self.width = canonicalize_f32(self.width);
    }
}

/// Kinematic waypoint for a [`MovingPlatform`].
#[derive(Copy, Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct PlatformWaypoint {
    /// World center X coordinate.
    pub x: f32,
    /// World center Y coordinate.
    pub y: f32,
    /// Pause duration in ticks upon reaching this waypoint.
    pub wait_ticks: u32,
}

/// Deterministic waypoint-driven kinematic moving platform.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct MovingPlatform {
    /// Stable platform identifier.
    pub id: String,
    /// Current center world position.
    pub position: Vec2,
    /// Half-width of the platform surface.
    pub half_width: f32,
    /// Half-height of the platform slab.
    pub half_height: f32,
    /// Ordered waypoints traversed cyclically (ping-pong or loop).
    pub waypoints: Vec<PlatformWaypoint>,
    /// Current target waypoint index.
    pub target_index: usize,
    /// Direction (`1` forward, `-1` backward) used when `ping_pong` is true.
    pub direction: i8,
    /// If true, reverses direction at endpoints; otherwise wraps around to 0.
    pub ping_pong: bool,
    /// Linear travel speed (world units / sec).
    pub speed: f32,
    /// Remaining wait ticks at the current waypoint.
    pub wait_ticks_left: u32,
    /// Displacement `(dx, dy)` applied during the most recent step (for carrying riders).
    pub last_delta: Vec2,
    /// True if riders can jump up through the underside (acts as one-way top).
    pub one_way: bool,
}

impl MovingPlatform {
    /// Creates a new moving platform starting at `waypoints[0]` (or origin if empty).
    #[must_use]
    pub fn new(
        id: impl Into<String>,
        half_width: f32,
        half_height: f32,
        waypoints: Vec<PlatformWaypoint>,
        speed: f32,
        ping_pong: bool,
        one_way: bool,
    ) -> Self {
        let pos = waypoints
            .first()
            .map_or(Vec2::ZERO, |w| Vec2::new(w.x, w.y))
            .canonicalized();
        let target_index = if waypoints.len() > 1 { 1 } else { 0 };
        Self {
            id: id.into(),
            position: pos,
            half_width: canonicalize_f32(half_width),
            half_height: canonicalize_f32(half_height),
            waypoints,
            target_index,
            direction: 1,
            ping_pong,
            speed: canonicalize_f32(speed),
            wait_ticks_left: 0,
            last_delta: Vec2::ZERO,
            one_way,
        }
    }

    /// Top Y coordinate of the platform surface.
    #[inline]
    #[must_use]
    pub fn top_y(&self) -> f32 {
        canonicalize_f32(self.position.y - self.half_height)
    }

    /// Left X coordinate of the platform surface.
    #[inline]
    #[must_use]
    pub fn left_x(&self) -> f32 {
        canonicalize_f32(self.position.x - self.half_width)
    }

    /// Right X coordinate of the platform surface.
    #[inline]
    #[must_use]
    pub fn right_x(&self) -> f32 {
        canonicalize_f32(self.position.x + self.half_width)
    }

    /// Normalizes signed zeros in all float fields.
    pub fn canonicalize(&mut self) {
        self.position = self.position.canonicalized();
        self.half_width = canonicalize_f32(self.half_width);
        self.half_height = canonicalize_f32(self.half_height);
        self.speed = canonicalize_f32(self.speed);
        self.last_delta = self.last_delta.canonicalized();
        for wp in &mut self.waypoints {
            wp.x = canonicalize_f32(wp.x);
            wp.y = canonicalize_f32(wp.y);
        }
    }
}

/// Advances a [`MovingPlatform`] by one fixed step and returns its displacement delta.
pub fn step_moving_platform(platform: &mut MovingPlatform, dt_secs: f32) -> Vec2 {
    if platform.waypoints.len() < 2 || platform.speed <= 0.0 || !platform.speed.is_finite() {
        platform.last_delta = Vec2::ZERO;
        return Vec2::ZERO;
    }
    if platform.wait_ticks_left > 0 {
        platform.wait_ticks_left = platform.wait_ticks_left.saturating_sub(1);
        platform.last_delta = Vec2::ZERO;
        return Vec2::ZERO;
    }
    let dt = if dt_secs.is_finite() && dt_secs > 0.0 {
        dt_secs
    } else {
        DT_SECS
    };
    let idx = platform.target_index.min(platform.waypoints.len() - 1);
    let target_wp = platform.waypoints[idx];
    let target = Vec2::new(target_wp.x, target_wp.y);
    let to_target = Vec2::new(
        target.x - platform.position.x,
        target.y - platform.position.y,
    );
    let dist = to_target.length();
    let max_step = platform.speed * dt;
    let prev = platform.position;

    if dist <= max_step || dist <= 1.0e-5 {
        platform.position = target.canonicalized();
        platform.wait_ticks_left = target_wp.wait_ticks;
        advance_platform_target(platform);
    } else {
        let dir = Vec2::new(to_target.x / dist, to_target.y / dist);
        platform.position = Vec2::new(
            platform.position.x + dir.x * max_step,
            platform.position.y + dir.y * max_step,
        )
        .canonicalized();
    }

    let delta =
        Vec2::new(platform.position.x - prev.x, platform.position.y - prev.y).canonicalized();
    platform.last_delta = delta;
    delta
}

fn advance_platform_target(platform: &mut MovingPlatform) {
    let len = platform.waypoints.len();
    if len <= 1 {
        platform.target_index = 0;
        return;
    }
    if platform.ping_pong {
        if platform.direction >= 0 {
            if platform.target_index + 1 >= len {
                platform.direction = -1;
                platform.target_index = len - 2;
            } else {
                platform.target_index += 1;
            }
        } else if platform.target_index == 0 {
            platform.direction = 1;
            platform.target_index = 1;
        } else {
            platform.target_index -= 1;
        }
    } else {
        platform.target_index = (platform.target_index + 1) % len;
    }
}

#[inline]
fn approach_f32(current: f32, target: f32, max_delta: f32) -> f32 {
    if current < target {
        canonicalize_f32((current + max_delta).min(target))
    } else if current > target {
        canonicalize_f32((current - max_delta).max(target))
    } else {
        canonicalize_f32(target)
    }
}
