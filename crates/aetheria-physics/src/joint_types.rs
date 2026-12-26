//! Joint descriptors, joint identifiers, and shape-cast query result types.

use core::fmt;

use aetheria_math::{Vec2, canonicalize_f32};
use serde::{Deserialize, Serialize};

use crate::types::{EntityKey, PhysicsError};

/// Deterministic identifier for an impulse joint (`((index as u64) << 32) | (generation as u64)`).
#[derive(Copy, Clone, Debug, Eq, PartialEq, Ord, PartialOrd, Hash, Serialize, Deserialize)]
pub struct JointId(pub u64);

impl JointId {
    /// Wraps a raw 64-bit joint identifier.
    pub const fn new(raw: u64) -> Self {
        Self(raw)
    }

    /// Packs `(index, generation)` from `ImpulseJointHandle::into_raw_parts`.
    pub const fn from_parts(index: u32, generation: u32) -> Self {
        Self(((index as u64) << 32) | (generation as u64))
    }

    /// Returns the raw 64-bit identifier value.
    pub const fn raw(self) -> u64 {
        self.0
    }

    /// Returns the packed 32-bit slot index.
    pub const fn index(self) -> u32 {
        (self.0 >> 32) as u32
    }

    /// Returns the packed 32-bit generation counter.
    pub const fn generation(self) -> u32 {
        self.0 as u32
    }
}

impl fmt::Display for JointId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "j{}@{}", self.index(), self.generation())
    }
}

/// Closest hit returned by a swept shape-cast query (`cast_shape`).
#[derive(Copy, Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct ShapeCastHit {
    /// Entity owning the hit collider.
    pub entity: EntityKey,
    /// Distance (time of impact) along the normalized cast direction.
    pub distance: f32,
    /// World-space witness point on the hit collider.
    pub point: Vec2,
    /// World-space outward normal on the hit collider.
    pub normal: Vec2,
    /// Whether the hit collider is a sensor.
    pub is_sensor: bool,
}

/// 2D impulse-joint creation descriptor (externally tagged for `postcard` compatibility).
#[derive(Copy, Clone, Debug, PartialEq, Serialize, Deserialize)]
pub enum JointDesc {
    /// Locks all relative translation and rotation between two bodies.
    Fixed {
        local_anchor_a: Vec2,
        local_anchor_b: Vec2,
    },
    /// Hinge joint allowing relative rotation around the shared anchor, with optional `[min, max]` limits.
    Revolute {
        local_anchor_a: Vec2,
        local_anchor_b: Vec2,
        limits: Option<[f32; 2]>,
    },
    /// Slider joint allowing translation along a finite non-zero local `axis`, with optional `[min, max]` limits.
    Prismatic {
        local_anchor_a: Vec2,
        local_anchor_b: Vec2,
        axis: Vec2,
        limits: Option<[f32; 2]>,
    },
    /// Inelastic tether limiting maximum separation between anchors (`max_distance >= 0.0`).
    Rope {
        local_anchor_a: Vec2,
        local_anchor_b: Vec2,
        max_distance: f32,
    },
    /// Damped spring pulling anchors toward `rest_length >= 0.0` (`stiffness >= 0.0`, `damping >= 0.0`).
    Spring {
        local_anchor_a: Vec2,
        local_anchor_b: Vec2,
        rest_length: f32,
        stiffness: f32,
        damping: f32,
    },
}

impl JointDesc {
    /// Validates that all anchors, axes, limits, and scalar parameters are finite
    /// and within physically valid bounds.
    pub fn validate(&self) -> Result<(), PhysicsError> {
        match *self {
            Self::Fixed {
                local_anchor_a: a,
                local_anchor_b: b,
            } => validate_anchors(a, b),
            Self::Revolute {
                local_anchor_a: a,
                local_anchor_b: b,
                limits,
            } => {
                validate_anchors(a, b)?;
                validate_limits(limits)
            }
            Self::Prismatic {
                local_anchor_a: a,
                local_anchor_b: b,
                axis,
                limits,
            } => {
                validate_anchors(a, b)?;
                if !axis.is_finite() {
                    return non_finite("joint.axis");
                }
                if axis.try_normalize().is_none() {
                    return joint_err("prismatic joint axis must be non-zero");
                }
                validate_limits(limits)
            }
            Self::Rope {
                local_anchor_a: a,
                local_anchor_b: b,
                max_distance,
            } => {
                validate_anchors(a, b)?;
                validate_non_neg(max_distance, "joint.max_distance")
            }
            Self::Spring {
                local_anchor_a: a,
                local_anchor_b: b,
                rest_length: r,
                stiffness: k,
                damping: d,
            } => {
                validate_anchors(a, b)?;
                validate_non_neg(r, "joint.rest_length")?;
                validate_non_neg(k, "joint.stiffness")?;
                validate_non_neg(d, "joint.damping")
            }
        }
    }

    /// Returns a copy with signed zeros normalized (`-0.0` -> `+0.0`).
    pub fn canonicalized(mut self) -> Self {
        let canon_pair = |a: &mut Vec2, b: &mut Vec2| {
            *a = a.canonicalized();
            *b = b.canonicalized();
        };
        let canon_limits = |lim: &mut Option<[f32; 2]>| {
            *lim = lim.map(|[min, max]| [canonicalize_f32(min), canonicalize_f32(max)]);
        };
        match &mut self {
            Self::Fixed {
                local_anchor_a: a,
                local_anchor_b: b,
            } => canon_pair(a, b),
            Self::Revolute {
                local_anchor_a: a,
                local_anchor_b: b,
                limits,
            } => {
                canon_pair(a, b);
                canon_limits(limits);
            }
            Self::Prismatic {
                local_anchor_a: a,
                local_anchor_b: b,
                axis,
                limits,
            } => {
                canon_pair(a, b);
                *axis = axis.canonicalized();
                canon_limits(limits);
            }
            Self::Rope {
                local_anchor_a: a,
                local_anchor_b: b,
                max_distance,
            } => {
                canon_pair(a, b);
                *max_distance = canonicalize_f32(*max_distance);
            }
            Self::Spring {
                local_anchor_a: a,
                local_anchor_b: b,
                rest_length: r,
                stiffness: k,
                damping: d,
            } => {
                canon_pair(a, b);
                *r = canonicalize_f32(*r);
                *k = canonicalize_f32(*k);
                *d = canonicalize_f32(*d);
            }
        }
        self
    }
}

/// Motor configuration applied to a revolute (angular) or prismatic (linear) impulse joint.
#[derive(Copy, Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct JointMotorDesc {
    /// Target joint position (radians for revolute, world units for prismatic).
    pub target_pos: f32,
    /// Target joint velocity (rad/s for revolute, world units/s for prismatic).
    pub target_vel: f32,
    /// Spring stiffness pulling toward `target_pos` (`>= 0.0`).
    pub stiffness: f32,
    /// Damping coefficient resisting velocity error (`>= 0.0`).
    pub damping: f32,
    /// Maximum force/torque deliverable by the motor (`>= 0.0`).
    pub max_force: f32,
}

impl Default for JointMotorDesc {
    fn default() -> Self {
        Self {
            target_pos: 0.0,
            target_vel: 0.0,
            stiffness: 0.0,
            damping: 0.0,
            max_force: f32::MAX,
        }
    }
}

impl JointMotorDesc {
    /// Constructs a joint motor descriptor from explicit position/velocity/spring parameters.
    #[inline]
    pub const fn new(
        target_pos: f32,
        target_vel: f32,
        stiffness: f32,
        damping: f32,
        max_force: f32,
    ) -> Self {
        Self {
            target_pos,
            target_vel,
            stiffness,
            damping,
            max_force,
        }
    }

    /// Constructs a velocity-control motor descriptor (`stiffness = 0.0`).
    #[inline]
    pub const fn velocity(target_vel: f32, damping: f32, max_force: f32) -> Self {
        Self {
            target_pos: 0.0,
            target_vel,
            stiffness: 0.0,
            damping,
            max_force,
        }
    }

    /// Constructs a position-control motor descriptor (`target_vel = 0.0`).
    #[inline]
    pub const fn position(target_pos: f32, stiffness: f32, damping: f32, max_force: f32) -> Self {
        Self {
            target_pos,
            target_vel: 0.0,
            stiffness,
            damping,
            max_force,
        }
    }

    /// Validates that all motor parameters are finite and non-negative where required.
    pub fn validate(&self) -> Result<(), PhysicsError> {
        if !self.target_pos.is_finite() {
            return non_finite("joint.motor.target_pos");
        }
        if !self.target_vel.is_finite() {
            return non_finite("joint.motor.target_vel");
        }
        validate_non_neg(self.stiffness, "joint.motor.stiffness")?;
        validate_non_neg(self.damping, "joint.motor.damping")?;
        validate_non_neg(self.max_force, "joint.motor.max_force")
    }

    /// Returns a copy with signed zeros normalized (`-0.0` -> `+0.0`).
    #[inline]
    pub fn canonicalized(self) -> Self {
        Self {
            target_pos: canonicalize_f32(self.target_pos),
            target_vel: canonicalize_f32(self.target_vel),
            stiffness: canonicalize_f32(self.stiffness),
            damping: canonicalize_f32(self.damping),
            max_force: canonicalize_f32(self.max_force),
        }
    }
}

fn non_finite<T>(context: &'static str) -> Result<T, PhysicsError> {
    Err(PhysicsError::NonFiniteInput { context })
}

fn joint_err<T>(msg: impl Into<String>) -> Result<T, PhysicsError> {
    Err(PhysicsError::JointError(msg.into()))
}

fn validate_anchors(a: Vec2, b: Vec2) -> Result<(), PhysicsError> {
    match (a.is_finite(), b.is_finite()) {
        (false, _) => non_finite("joint.local_anchor_a"),
        (_, false) => non_finite("joint.local_anchor_b"),
        _ => Ok(()),
    }
}

fn validate_limits(limits: Option<[f32; 2]>) -> Result<(), PhysicsError> {
    let Some([min, max]) = limits else {
        return Ok(());
    };
    if !min.is_finite() || !max.is_finite() {
        non_finite("joint.limits")
    } else if min > max {
        joint_err("joint limits min must be <= max")
    } else {
        Ok(())
    }
}

fn validate_non_neg(value: f32, context: &'static str) -> Result<(), PhysicsError> {
    if !value.is_finite() {
        non_finite(context)
    } else if value < 0.0 {
        joint_err(format!("{context} must be >= 0.0"))
    } else {
        Ok(())
    }
}
