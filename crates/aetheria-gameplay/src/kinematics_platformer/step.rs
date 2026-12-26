use aetheria_math::{DT_SECS, Vec2, canonicalize_f32};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use super::config::{
    PlatformerBodyState, PlatformerConfig, PlatformerContacts, PlatformerInput,
    PlatformerStepOutput,
};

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
