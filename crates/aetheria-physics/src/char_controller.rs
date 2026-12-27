//! Deterministic 2D kinematic character controller built on [`PhysicsBackend::cast_shape`].

use core::f32::consts::{FRAC_PI_4, PI};

use aetheria_math::{Vec2, canonicalize_f32, cos_f32};
use serde::{Deserialize, Serialize};

use crate::backend::PhysicsBackend;
use crate::joint_types::ShapeCastHit;
use crate::types::{ColliderShape, CollisionFilter, EntityKey, PhysicsError};

const MIN_MOTION_EPS: f32 = 1e-6;
const MIN_DEPENETRATION_STEP: f32 = 1e-3;
const MAX_ONE_WAY_RECASTS: usize = 32;

/// Configuration for [`KinematicCharacterController2D::move_and_slide`].
#[derive(Copy, Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct MoveAndSlideConfig {
    /// Non-zero up direction in world space (defaults to `(0.0, -1.0)` for Y-down 2D).
    pub up_direction: Vec2,
    /// Maximum walkable slope angle from `up_direction` in radians (`0.0..=PI`).
    pub max_slope: f32,
    /// Minimum separation margin kept from hit surfaces along contact normals (`>= 0.0`).
    pub skin_width: f32,
    /// Maximum iterative slide passes per `move_and_slide` call (`>= 1`).
    pub max_slides: u32,
    /// Displacement step used per depenetration iteration when initially overlapping (`>= 0.0`).
    pub depenetration_step: f32,
    /// Maximum depenetration iterations attempted before sliding.
    pub max_depenetration_iters: u32,
    /// Collision filter applied to shape-cast queries.
    pub filter: CollisionFilter,
    /// Whether sensor colliders block movement.
    pub include_sensors: bool,
}

impl Default for MoveAndSlideConfig {
    fn default() -> Self {
        Self {
            up_direction: Vec2::new(0.0, -1.0),
            max_slope: FRAC_PI_4,
            skin_width: 0.02,
            max_slides: 4,
            depenetration_step: 0.05,
            max_depenetration_iters: 4,
            filter: CollisionFilter::ALL,
            include_sensors: false,
        }
    }
}

impl MoveAndSlideConfig {
    /// Sets the maximum walkable slope angle in radians (`0.0..=PI`).
    #[inline]
    pub const fn with_max_slope(mut self, max_slope: f32) -> Self {
        self.max_slope = max_slope;
        self
    }

    /// Validates all numeric configuration fields.
    pub fn validate(&self) -> Result<(), PhysicsError> {
        if !self.up_direction.is_finite() {
            return Err(PhysicsError::NonFiniteInput {
                context: "char_controller.up_direction",
            });
        }
        if self.up_direction.try_normalize().is_none() {
            return Err(PhysicsError::InvalidDimension {
                context: "char_controller.up_direction",
            });
        }
        if !self.max_slope.is_finite() {
            return Err(PhysicsError::NonFiniteInput {
                context: "char_controller.max_slope",
            });
        }
        if self.max_slope < 0.0 || self.max_slope > PI {
            return Err(PhysicsError::InvalidDimension {
                context: "char_controller.max_slope",
            });
        }
        if !self.skin_width.is_finite() {
            return Err(PhysicsError::NonFiniteInput {
                context: "char_controller.skin_width",
            });
        }
        if self.skin_width < 0.0 {
            return Err(PhysicsError::InvalidDimension {
                context: "char_controller.skin_width",
            });
        }
        if !self.depenetration_step.is_finite() {
            return Err(PhysicsError::NonFiniteInput {
                context: "char_controller.depenetration_step",
            });
        }
        if self.depenetration_step < 0.0 {
            return Err(PhysicsError::InvalidDimension {
                context: "char_controller.depenetration_step",
            });
        }
        if self.max_slides == 0 {
            return Err(PhysicsError::InvalidDimension {
                context: "char_controller.max_slides",
            });
        }
        Ok(())
    }

    /// Returns a copy with signed zeros normalized (`-0.0` -> `+0.0`).
    #[inline]
    pub fn canonicalized(self) -> Self {
        Self {
            up_direction: self.up_direction.canonicalized(),
            max_slope: canonicalize_f32(self.max_slope),
            skin_width: canonicalize_f32(self.skin_width),
            max_slides: self.max_slides,
            depenetration_step: canonicalize_f32(self.depenetration_step),
            max_depenetration_iters: self.max_depenetration_iters,
            filter: self.filter,
            include_sensors: self.include_sensors,
        }
    }
}

/// Output produced by [`KinematicCharacterController2D::move_and_slide`].
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct MoveAndSlideResult {
    /// Final canonicalized world position after depenetration and sliding.
    pub position: Vec2,
    /// Net world displacement applied (`position - initial_position`), canonicalized.
    pub applied_motion: Vec2,
    /// Unconsumed motion remaining when slide budget exhausted or corner-blocked, canonicalized.
    pub remaining_motion: Vec2,
    /// `true` if a walkable floor contact (`normal.dot(up) >= cos(max_slope)`) occurred.
    pub grounded: bool,
    /// `true` if a ceiling contact (`normal.dot(up) <= -cos(max_slope)`) occurred.
    pub hit_ceiling: bool,
    /// `true` if a wall or overly steep slope contact occurred.
    pub hit_wall: bool,
    /// Number of slide iterations executed.
    pub slides_used: u32,
    /// Number of depenetration iterations executed.
    pub depenetration_iters: u32,
    /// Ordered shape-cast hits encountered during depenetration and sliding.
    pub hits: Vec<ShapeCastHit>,
}

/// Deterministic iterative move-and-slide 2D character controller.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct KinematicCharacterController2D {
    /// Character collider shape swept via [`PhysicsBackend::cast_shape`].
    pub shape: ColliderShape,
    /// Slope, skin width, slide budget, and filtering configuration.
    pub config: MoveAndSlideConfig,
}

impl KinematicCharacterController2D {
    /// Creates a character controller with `shape` and `config`.
    #[inline]
    pub const fn new(shape: ColliderShape, config: MoveAndSlideConfig) -> Self {
        Self { shape, config }
    }

    /// Creates a character controller with `shape` and default [`MoveAndSlideConfig`].
    #[inline]
    pub fn with_shape(shape: ColliderShape) -> Self {
        Self {
            shape,
            config: MoveAndSlideConfig::default(),
        }
    }

    /// Validates both shape and controller configuration.
    pub fn validate(&self) -> Result<(), PhysicsError> {
        self.shape.validate()?;
        self.config.validate()
    }

    /// Returns a copy with signed zeros normalized (`-0.0` -> `+0.0`).
    #[inline]
    pub fn canonicalized(self) -> Self {
        Self {
            shape: self.shape.canonicalized(),
            config: self.config.canonicalized(),
        }
    }

    /// Sweeps the character shape from `position` by `desired_motion`, resolving initial
    /// penetration and sliding iteratively across up to `config.max_slides` surfaces.
    pub fn move_and_slide<B>(
        &self,
        backend: &B,
        position: Vec2,
        rotation: f32,
        desired_motion: Vec2,
    ) -> Result<MoveAndSlideResult, PhysicsError>
    where
        B: PhysicsBackend<
                Vector = Vec2,
                Rotation = f32,
                Shape = ColliderShape,
                ShapeCastHit = ShapeCastHit,
            >,
    {
        if !position.is_finite() {
            return Err(PhysicsError::NonFiniteInput {
                context: "char_controller.position",
            });
        }
        if !rotation.is_finite() {
            return Err(PhysicsError::NonFiniteInput {
                context: "char_controller.rotation",
            });
        }
        if !desired_motion.is_finite() {
            return Err(PhysicsError::NonFiniteInput {
                context: "char_controller.desired_motion",
            });
        }
        self.validate()?;

        let shape = self.shape.canonicalized();
        let cfg = self.config.canonicalized();
        let up = cfg
            .up_direction
            .try_normalize()
            .ok_or(PhysicsError::InvalidDimension {
                context: "char_controller.up_direction",
            })?
            .canonicalized();
        let min_floor_dot = cos_f32(cfg.max_slope);

        let start_pos = position.canonicalized();
        let rot = canonicalize_f32(rotation);
        let motion = desired_motion.canonicalized();

        let mut pos = start_pos;
        let mut grounded = false;
        let mut hit_ceiling = false;
        let mut hit_wall = false;
        let mut hits = Vec::new();
        let mut depenetration_iters = 0u32;

        // 1. Depenetration pass when starting embedded in solid geometry.
        if cfg.max_depenetration_iters > 0 && cfg.depenetration_step > 0.0 {
            let probe_dir = motion.try_normalize().unwrap_or(up).canonicalized();
            let probe_dist = cfg.skin_width.max(MIN_DEPENETRATION_STEP);
            let push_step = cfg.depenetration_step.max(MIN_DEPENETRATION_STEP);
            for _ in 0..cfg.max_depenetration_iters {
                let Some(hit) = cast_ignoring_one_way(
                    backend,
                    pos,
                    rot,
                    probe_dir,
                    &shape,
                    probe_dist,
                    &cfg,
                    up,
                    min_floor_dot,
                    motion,
                ) else {
                    break;
                };
                if hit.distance > 0.0 {
                    break;
                }
                let n = hit.normal.try_normalize().unwrap_or(up).canonicalized();
                classify_contact(
                    n,
                    up,
                    min_floor_dot,
                    &mut grounded,
                    &mut hit_ceiling,
                    &mut hit_wall,
                );
                hits.push(hit);
                pos = (pos + n * push_step).canonicalized();
                depenetration_iters += 1;
            }
        }

        // 2. Iterative sweep-and-slide pass.
        let mut remaining = motion;
        let mut slides_used = 0u32;
        for _ in 0..cfg.max_slides {
            let dist = remaining.length();
            if dist <= MIN_MOTION_EPS {
                remaining = Vec2::ZERO;
                break;
            }
            let Some(dir) = remaining.try_normalize() else {
                remaining = Vec2::ZERO;
                break;
            };
            let cast_dist = canonicalize_f32(dist + cfg.skin_width);
            let Some(hit) = cast_ignoring_one_way(
                backend,
                pos,
                rot,
                dir,
                &shape,
                cast_dist,
                &cfg,
                up,
                min_floor_dot,
                remaining,
            ) else {
                pos = (pos + remaining).canonicalized();
                remaining = Vec2::ZERO;
                break;
            };

            slides_used += 1;
            let n = hit
                .normal
                .try_normalize()
                .unwrap_or_else(|| Vec2::new(-dir.x, -dir.y))
                .canonicalized();
            classify_contact(
                n,
                up,
                min_floor_dot,
                &mut grounded,
                &mut hit_ceiling,
                &mut hit_wall,
            );
            hits.push(hit);

            let travel = (hit.distance - cfg.skin_width).max(0.0).min(dist);
            let step = dir * travel;
            pos = (pos + step).canonicalized();
            remaining = (remaining - step).canonicalized();

            let into_surface = remaining.dot(n);
            if into_surface < 0.0 {
                remaining = (remaining - n * into_surface).canonicalized();
            }

            // Prevent horizontal push from climbing slopes steeper than `max_slope`.
            let n_dot_up = n.dot(up);
            if n_dot_up > 0.0
                && n_dot_up < min_floor_dot
                && motion.dot(up) <= 0.0
                && remaining.dot(up) > 0.0
            {
                remaining = Vec2::ZERO;
                break;
            }

            if remaining.dot(motion) <= 0.0 {
                remaining = Vec2::ZERO;
                break;
            }
        }

        let applied_motion = (pos - start_pos).canonicalized();
        Ok(MoveAndSlideResult {
            position: pos.canonicalized(),
            applied_motion,
            remaining_motion: remaining.canonicalized(),
            grounded,
            hit_ceiling,
            hit_wall,
            slides_used,
            depenetration_iters,
            hits,
        })
    }
}

fn classify_contact(
    normal: Vec2,
    up: Vec2,
    min_floor_dot: f32,
    grounded: &mut bool,
    hit_ceiling: &mut bool,
    hit_wall: &mut bool,
) {
    let n_dot_up = normal.dot(up);
    if n_dot_up >= min_floor_dot {
        *grounded = true;
    } else if n_dot_up <= -min_floor_dot {
        *hit_ceiling = true;
    } else {
        *hit_wall = true;
    }
}

/// Returns `true` when a shape-cast hit against a one-way platform should act as
/// solid: the contact normal aligns with `up` within `min_floor_dot` and the
/// approach direction is moving against `up` (falling from above in Y-down).
fn one_way_hit_is_solid(normal: Vec2, up: Vec2, min_floor_dot: f32, approach: Vec2) -> bool {
    let n = normal.try_normalize().unwrap_or(Vec2::ZERO);
    n.dot(up) >= min_floor_dot && approach.dot(up) < 0.0
}

/// Casts `shape`, skipping one-way platforms that the current approach cannot
/// solidly land on. Excluded one-way entities are filtered by the backend so
/// the sweep continues strictly past them without skipping other geometry.
#[allow(clippy::too_many_arguments)]
fn cast_ignoring_one_way<B>(
    backend: &B,
    pos: Vec2,
    rot: f32,
    dir: Vec2,
    shape: &ColliderShape,
    max_distance: f32,
    cfg: &MoveAndSlideConfig,
    up: Vec2,
    min_floor_dot: f32,
    approach: Vec2,
) -> Option<ShapeCastHit>
where
    B: PhysicsBackend<
            Vector = Vec2,
            Rotation = f32,
            Shape = ColliderShape,
            ShapeCastHit = ShapeCastHit,
        >,
{
    let mut ignored: Vec<EntityKey> = Vec::new();
    for _ in 0..=MAX_ONE_WAY_RECASTS {
        let hit = backend.cast_shape_excluding_entities(
            pos,
            rot,
            dir,
            shape,
            max_distance,
            cfg.filter,
            cfg.include_sensors,
            &ignored,
        )?;
        if backend.is_one_way_platform(hit.entity)
            && !one_way_hit_is_solid(hit.normal, up, min_floor_dot, approach)
        {
            if !ignored.contains(&hit.entity) {
                ignored.push(hit.entity);
            }
            continue;
        }
        return Some(hit);
    }
    None
}
