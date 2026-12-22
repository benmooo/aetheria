//! Deterministic top-down 2D kinematics: acceleration, friction, dash with i-frames,
//! knockback impulses, and raycast-assisted wall sliding.

use aetheria_math::{DT_SECS, Vec2, canonicalize_f32};
use aetheria_physics::{CollisionFilter, PhysicsBackend};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use crate::error::{GameplayError, ensure_non_negative, ensure_positive};

/// Tuning parameters for top-down character movement.
#[derive(Copy, Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct TopDownKinematicsConfig {
    /// Maximum normal walk/run speed (world units / sec).
    pub max_speed: f32,
    /// Acceleration toward target velocity when input is non-zero (units / sec^2).
    pub acceleration: f32,
    /// Deceleration (friction) when input is neutral (units / sec^2).
    pub friction: f32,
    /// Dash speed (world units / sec).
    pub dash_speed: f32,
    /// Active dash duration in simulation ticks.
    pub dash_ticks: u32,
    /// Invulnerability frames granted on dash activation.
    pub dash_invuln_ticks: u32,
    /// Cooldown ticks before another dash may trigger.
    pub dash_cooldown_ticks: u32,
    /// Knockback decay per second (world units / sec^2).
    pub knockback_friction: f32,
    /// Collider probe radius used for wall-sliding raycasts.
    pub wall_slide_radius: f32,
}

impl Default for TopDownKinematicsConfig {
    fn default() -> Self {
        Self {
            max_speed: 120.0,
            acceleration: 960.0,
            friction: 840.0,
            dash_speed: 300.0,
            dash_ticks: 10,
            dash_invuln_ticks: 12,
            dash_cooldown_ticks: 30,
            knockback_friction: 720.0,
            wall_slide_radius: 6.0,
        }
    }
}

impl TopDownKinematicsConfig {
    /// Validates all numeric tuning fields.
    pub fn validate(&self) -> Result<(), GameplayError> {
        ensure_positive(self.max_speed, "topdown.max_speed")?;
        ensure_positive(self.acceleration, "topdown.acceleration")?;
        ensure_non_negative(self.friction, "topdown.friction")?;
        ensure_positive(self.dash_speed, "topdown.dash_speed")?;
        ensure_non_negative(self.knockback_friction, "topdown.knockback_friction")?;
        ensure_positive(self.wall_slide_radius, "topdown.wall_slide_radius")?;
        Ok(())
    }

    /// Normalizes signed zeros in all float fields.
    pub fn canonicalize(&mut self) {
        self.max_speed = canonicalize_f32(self.max_speed);
        self.acceleration = canonicalize_f32(self.acceleration);
        self.friction = canonicalize_f32(self.friction);
        self.dash_speed = canonicalize_f32(self.dash_speed);
        self.knockback_friction = canonicalize_f32(self.knockback_friction);
        self.wall_slide_radius = canonicalize_f32(self.wall_slide_radius);
    }
}

/// Per-entity state for top-down kinematics (`postcard`-compatible).
#[derive(Copy, Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct TopDownBodyState {
    /// Current locomotion velocity (excluding transient knockback).
    pub velocity: Vec2,
    /// Transient knockback velocity decaying via `knockback_friction`.
    pub knockback: Vec2,
    /// Last non-zero facing/aim unit direction.
    pub facing: Vec2,
    /// Remaining active dash ticks.
    pub dash_ticks: u32,
    /// Remaining dash cooldown ticks.
    pub dash_cooldown_ticks: u32,
    /// Remaining invulnerability ticks granted by dashing.
    pub dash_invuln_ticks: u32,
    /// Unit direction locked in for the active dash.
    pub dash_dir: Vec2,
}

impl Default for TopDownBodyState {
    fn default() -> Self {
        Self {
            velocity: Vec2::ZERO,
            knockback: Vec2::ZERO,
            facing: Vec2::X,
            dash_ticks: 0,
            dash_cooldown_ticks: 0,
            dash_invuln_ticks: 0,
            dash_dir: Vec2::X,
        }
    }
}

impl TopDownBodyState {
    /// Returns `true` when the actor is currently in a dash.
    #[inline]
    #[must_use]
    pub const fn is_dashing(&self) -> bool {
        self.dash_ticks > 0
    }

    /// Returns `true` when dash invulnerability frames are active.
    #[inline]
    #[must_use]
    pub const fn is_dash_invulnerable(&self) -> bool {
        self.dash_invuln_ticks > 0
    }

    /// Adds a knockback impulse vector (ignored if non-finite).
    pub fn apply_knockback(&mut self, impulse: Vec2) {
        if !impulse.is_finite() {
            return;
        }
        self.knockback =
            Vec2::new(self.knockback.x + impulse.x, self.knockback.y + impulse.y).canonicalized();
    }

    /// Normalizes signed zeros across all vector fields.
    pub fn canonicalize(&mut self) {
        self.velocity = self.velocity.canonicalized();
        self.knockback = self.knockback.canonicalized();
        self.facing = self.facing.canonicalized();
        self.dash_dir = self.dash_dir.canonicalized();
    }
}

/// Output produced by [`step_topdown_body`].
#[derive(Copy, Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct TopDownStepOutput {
    /// Final desired linear velocity (locomotion + knockback), canonicalized.
    pub velocity: Vec2,
    /// `true` when a dash started on this tick.
    pub dash_started: bool,
    /// `true` when dash i-frames are active on this tick.
    pub invulnerable: bool,
}

/// Advances top-down locomotion, dash state, i-frames, and knockback decay by one fixed tick.
///
/// `move_input` is normalized internally if non-zero; `speed_multiplier_bp` scales `max_speed`
/// (`10_000` = `1.0x`).
#[must_use]
pub fn step_topdown_body(
    cfg: &TopDownKinematicsConfig,
    state: &mut TopDownBodyState,
    move_input: Vec2,
    dash_pressed: bool,
    speed_multiplier_bp: i64,
    dt_secs: f32,
) -> TopDownStepOutput {
    let dt = if dt_secs.is_finite() && dt_secs > 0.0 {
        dt_secs
    } else {
        DT_SECS
    };
    state.dash_cooldown_ticks = state.dash_cooldown_ticks.saturating_sub(1);
    state.dash_invuln_ticks = state.dash_invuln_ticks.saturating_sub(1);

    let input_dir = if move_input.is_finite() {
        move_input.try_normalize().unwrap_or(Vec2::ZERO)
    } else {
        Vec2::ZERO
    };
    if input_dir != Vec2::ZERO {
        state.facing = input_dir.canonicalized();
    }

    let mut dash_started = false;
    if dash_pressed && state.dash_ticks == 0 && state.dash_cooldown_ticks == 0 {
        dash_started = true;
        state.dash_ticks = cfg.dash_ticks;
        state.dash_cooldown_ticks = cfg.dash_cooldown_ticks;
        state.dash_invuln_ticks = state.dash_invuln_ticks.max(cfg.dash_invuln_ticks);
        state.dash_dir = if input_dir != Vec2::ZERO {
            input_dir
        } else {
            state.facing
        };
    }

    if state.dash_ticks > 0 {
        state.dash_ticks = state.dash_ticks.saturating_sub(1);
        state.velocity = Vec2::new(
            state.dash_dir.x * cfg.dash_speed,
            state.dash_dir.y * cfg.dash_speed,
        )
        .canonicalized();
    } else {
        let speed_scale = (speed_multiplier_bp.max(0) as f32) / 10_000.0;
        let max_spd = cfg.max_speed * speed_scale;
        let target = Vec2::new(input_dir.x * max_spd, input_dir.y * max_spd);
        let rate = if input_dir != Vec2::ZERO {
            cfg.acceleration
        } else {
            cfg.friction
        };
        state.velocity = move_towards_vec2(state.velocity, target, rate * dt).canonicalized();
    }

    // Decay transient knockback velocity linearly toward zero.
    state.knockback =
        move_towards_vec2(state.knockback, Vec2::ZERO, cfg.knockback_friction * dt).canonicalized();

    let combined = Vec2::new(
        state.velocity.x + state.knockback.x,
        state.velocity.y + state.knockback.y,
    )
    .canonicalized();
    let invulnerable = state.is_dash_invulnerable();
    TopDownStepOutput {
        velocity: combined,
        dash_started,
        invulnerable,
    }
}

/// Projects `velocity` along solid walls discovered via raycasts so dashes and knockback
/// slide smoothly along geometry without tunneling.
#[must_use]
pub fn slide_velocity_against_walls<
    P: PhysicsBackend<Vector = Vec2, RayHit = aetheria_physics::RayHit>,
>(
    physics: &P,
    origin: Vec2,
    mut velocity: Vec2,
    radius: f32,
    wall_filter: CollisionFilter,
    dt_secs: f32,
) -> Vec2 {
    if !origin.is_finite() || !velocity.is_finite() || !radius.is_finite() || radius <= 0.0 {
        return Vec2::ZERO;
    }
    let dt = if dt_secs.is_finite() && dt_secs > 0.0 {
        dt_secs
    } else {
        DT_SECS
    };

    // Project along up to 2 contacts (handles corners smoothly).
    for _ in 0..2 {
        let speed = velocity.length();
        if speed <= 0.001 {
            break;
        }
        let dir = Vec2::new(velocity.x / speed, velocity.y / speed);
        let probe = speed * dt + radius + 0.5;
        let Some(hit) = physics.raycast_first(origin, dir, probe, wall_filter, false) else {
            break;
        };
        let inward = velocity.dot(hit.normal);
        if inward < 0.0 {
            let max_step = (hit.distance - radius - 0.15).max(0.0);
            let allowed_normal_speed = -(max_step / dt);
            if inward < allowed_normal_speed {
                let remove = inward - allowed_normal_speed;
                velocity = Vec2::new(
                    velocity.x - hit.normal.x * remove,
                    velocity.y - hit.normal.y * remove,
                );
                continue;
            }
        }
        break;
    }

    // Axis-aligned guards for grazing corner contacts.
    let speed_x = velocity.x.abs();
    if speed_x > 0.001 {
        let dx = if velocity.x > 0.0 { 1.0 } else { -1.0 };
        let probe = speed_x * dt + radius + 0.5;
        if let Some(hit) =
            physics.raycast_first(origin, Vec2::new(dx, 0.0), probe, wall_filter, false)
        {
            let max_step = (hit.distance - radius - 0.15).max(0.0);
            let clamped = max_step / dt;
            if speed_x > clamped {
                velocity.x = dx * clamped;
            }
        }
    }
    let speed_y = velocity.y.abs();
    if speed_y > 0.001 {
        let dy = if velocity.y > 0.0 { 1.0 } else { -1.0 };
        let probe = speed_y * dt + radius + 0.5;
        if let Some(hit) =
            physics.raycast_first(origin, Vec2::new(0.0, dy), probe, wall_filter, false)
        {
            let max_step = (hit.distance - radius - 0.15).max(0.0);
            let clamped = max_step / dt;
            if speed_y > clamped {
                velocity.y = dy * clamped;
            }
        }
    }

    velocity.canonicalized()
}

/// Deterministic linear step toward `target` bounded by `max_delta`.
#[inline]
#[must_use]
pub fn move_towards_vec2(current: Vec2, target: Vec2, max_delta: f32) -> Vec2 {
    let delta = Vec2::new(target.x - current.x, target.y - current.y);
    let dist = delta.length();
    if dist <= max_delta || dist <= 1.0e-6 {
        return target.canonicalized();
    }
    let scale = max_delta / dist;
    Vec2::new(current.x + delta.x * scale, current.y + delta.y * scale).canonicalized()
}
