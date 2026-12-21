//! Core domain types for the trait-wrapped physics layer.
//!
//! All persisted and hashed types are flat structs or externally tagged enums
//! with strict `postcard` compatibility (no `#[serde(flatten)]`, no untagged
//! or internally tagged enums).

use core::fmt;

use aetheria_math::{Vec2, canonicalize_f32};
use serde::{Deserialize, Serialize};
use thiserror::Error;

/// Deterministic entity identifier used across the physics boundary.
///
/// Matches `aetheria-ecs::EntityId { index: u32, gen: u32 }` when constructed
/// via [`EntityKey::from_parts`], packing `index` in the high 32 bits and `gen`
/// in the low 32 bits so [`Ord`] matches lexicographic `(index, gen)` order.
#[derive(Copy, Clone, Debug, Eq, PartialEq, Ord, PartialOrd, Hash, Serialize, Deserialize)]
pub struct EntityKey(pub u64);

impl EntityKey {
    /// Wraps a raw 64-bit entity key.
    #[inline]
    pub const fn new(raw: u64) -> Self {
        Self(raw)
    }

    /// Packs `(index, generation)` so integer ordering equals lexicographic
    /// `(index, generation)` ordering.
    #[inline]
    pub const fn from_parts(index: u32, generation: u32) -> Self {
        Self(((index as u64) << 32) | (generation as u64))
    }

    /// Returns the raw 64-bit key value.
    #[inline]
    pub const fn raw(self) -> u64 {
        self.0
    }

    /// Returns the packed 32-bit slot index.
    #[inline]
    pub const fn index(self) -> u32 {
        (self.0 >> 32) as u32
    }

    /// Returns the packed 32-bit generation counter.
    #[inline]
    pub const fn generation(self) -> u32 {
        self.0 as u32
    }
}

impl From<u64> for EntityKey {
    #[inline]
    fn from(raw: u64) -> Self {
        Self(raw)
    }
}

impl From<EntityKey> for u64 {
    #[inline]
    fn from(key: EntityKey) -> Self {
        key.0
    }
}

impl fmt::Display for EntityKey {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "e{}@{}", self.index(), self.generation())
    }
}

/// Errors returned by physics backend operations and snapshotting.
#[derive(Clone, Debug, Eq, PartialEq, Error)]
pub enum PhysicsError {
    /// A `NaN` or infinite floating-point value was rejected at the boundary.
    #[error("non-finite float input for {context}")]
    NonFiniteInput {
        /// Human-readable name of the offending parameter or field.
        context: &'static str,
    },
    /// A collider or physical dimension was non-positive.
    #[error("invalid positive dimension for {context}")]
    InvalidDimension {
        /// Human-readable name of the offending parameter or field.
        context: &'static str,
    },
    /// An entity with this key already exists in the physics world.
    #[error("duplicate entity in physics world: {0}")]
    DuplicateEntity(EntityKey),
    /// The requested entity does not exist in the physics world.
    #[error("unknown entity in physics world: {0}")]
    UnknownEntity(EntityKey),
    /// A joint operation referenced invalid entities or incompatible bodies.
    #[error("joint error: {0}")]
    JointError(String),
    /// Failed to serialize physics state to `postcard`.
    #[error("physics snapshot encode error: {0}")]
    SnapshotEncode(String),
    /// Failed to deserialize physics state from `postcard`.
    #[error("physics snapshot decode error: {0}")]
    SnapshotDecode(String),
    /// Snapshot envelope failed magic, length, version, or BLAKE3 checksum validation.
    #[error("physics snapshot is corrupt: {0}")]
    SnapshotCorrupt(&'static str),
    /// Snapshot envelope format version is unsupported by this build.
    #[error("unsupported physics snapshot format version: {0}")]
    UnsupportedSnapshotVersion(u16),
}

/// Rigid-body motion class.
#[derive(Copy, Clone, Debug, Eq, PartialEq, Ord, PartialOrd, Hash, Serialize, Deserialize)]
pub enum BodyKind {
    /// Fully simulated dynamic body responding to impulses and collisions.
    Dynamic,
    /// Position-driven kinematic body (e.g., moving platforms or doors).
    Kinematic,
    /// Immovable static geometry (e.g., walls and obstacles).
    Fixed,
}

/// 2D collider primitive shape in Y-down world units (`1 tile = 16.0` units).
#[derive(Copy, Clone, Debug, PartialEq, Serialize, Deserialize)]
pub enum ColliderShape {
    /// Circle centered at the collider pose with the given radius.
    Circle {
        /// Radius in world units (must be finite and `> 0.0`).
        radius: f32,
    },
    /// Axis-aligned rectangle (before body rotation) given by half-extents.
    Cuboid {
        /// Half-width along `+X` in world units (must be finite and `> 0.0`).
        half_width: f32,
        /// Half-height along `+Y` in world units (must be finite and `> 0.0`).
        half_height: f32,
    },
}

impl ColliderShape {
    /// Validates that all shape dimensions are finite and strictly positive.
    pub fn validate(&self) -> Result<(), PhysicsError> {
        match *self {
            Self::Circle { radius } => {
                if !radius.is_finite() {
                    return Err(PhysicsError::NonFiniteInput {
                        context: "collider.radius",
                    });
                }
                if radius <= 0.0 {
                    return Err(PhysicsError::InvalidDimension {
                        context: "collider.radius",
                    });
                }
            }
            Self::Cuboid {
                half_width,
                half_height,
            } => {
                if !half_width.is_finite() || !half_height.is_finite() {
                    return Err(PhysicsError::NonFiniteInput {
                        context: "collider.half_extents",
                    });
                }
                if half_width <= 0.0 || half_height <= 0.0 {
                    return Err(PhysicsError::InvalidDimension {
                        context: "collider.half_extents",
                    });
                }
            }
        }
        Ok(())
    }

    /// Returns a copy with signed zeros normalized (`-0.0` -> `+0.0`).
    #[inline]
    pub fn canonicalized(self) -> Self {
        match self {
            Self::Circle { radius } => Self::Circle {
                radius: canonicalize_f32(radius),
            },
            Self::Cuboid {
                half_width,
                half_height,
            } => Self::Cuboid {
                half_width: canonicalize_f32(half_width),
                half_height: canonicalize_f32(half_height),
            },
        }
    }
}

/// Bitmask collision filtering (`memberships` vs `mask`, AND test mode).
#[derive(Copy, Clone, Debug, Eq, PartialEq, Hash, Serialize, Deserialize)]
pub struct CollisionFilter {
    /// Layers this collider or query belongs to.
    pub memberships: u32,
    /// Layers this collider or query interacts with.
    pub mask: u32,
}

impl CollisionFilter {
    /// Interacts with all 32 collision layers.
    pub const ALL: Self = Self {
        memberships: u32::MAX,
        mask: u32::MAX,
    };

    /// Interacts with no collision layers.
    pub const NONE: Self = Self {
        memberships: 0,
        mask: 0,
    };

    /// Constructs a new collision filter.
    #[inline]
    pub const fn new(memberships: u32, mask: u32) -> Self {
        Self { memberships, mask }
    }
}

impl Default for CollisionFilter {
    #[inline]
    fn default() -> Self {
        Self::ALL
    }
}

/// Rigid-body creation descriptor (2D, Y-down, zero-gravity world).
#[derive(Copy, Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct BodyDesc {
    /// Motion class (`Dynamic`, `Kinematic`, `Fixed`).
    pub kind: BodyKind,
    /// Initial world position `(x, y)`.
    pub position: Vec2,
    /// Initial clockwise rotation in radians.
    pub rotation: f32,
    /// Initial linear velocity in world units per second.
    pub linear_velocity: Vec2,
    /// Initial angular velocity in radians per second.
    pub angular_velocity: f32,
    /// Linear damping factor (`>= 0.0`).
    pub linear_damping: f32,
    /// Angular damping factor (`>= 0.0`).
    pub angular_damping: f32,
    /// Locks body rotation (standard for top-down roguelike actors).
    pub lock_rotation: bool,
    /// Enables Continuous Collision Detection (recommended for dashes & projectiles).
    pub ccd_enabled: bool,
    /// Allows the body to enter Rapier sleep islands when at rest.
    pub can_sleep: bool,
}

impl BodyDesc {
    /// Creates a dynamic body descriptor at `(0, 0)`.
    pub const fn dynamic() -> Self {
        Self {
            kind: BodyKind::Dynamic,
            position: Vec2::ZERO,
            rotation: 0.0,
            linear_velocity: Vec2::ZERO,
            angular_velocity: 0.0,
            linear_damping: 0.0,
            angular_damping: 0.0,
            lock_rotation: true,
            ccd_enabled: false,
            can_sleep: true,
        }
    }

    /// Creates a position-based kinematic body descriptor at `(0, 0)`.
    pub const fn kinematic() -> Self {
        Self {
            kind: BodyKind::Kinematic,
            ..Self::dynamic()
        }
    }

    /// Creates a fixed (static) body descriptor at `(0, 0)`.
    pub const fn fixed() -> Self {
        Self {
            kind: BodyKind::Fixed,
            ..Self::dynamic()
        }
    }

    /// Sets the initial world position.
    #[inline]
    pub const fn with_position(mut self, position: Vec2) -> Self {
        self.position = position;
        self
    }

    /// Sets the initial clockwise rotation in radians.
    #[inline]
    pub const fn with_rotation(mut self, rotation: f32) -> Self {
        self.rotation = rotation;
        self
    }

    /// Sets the initial linear velocity.
    #[inline]
    pub const fn with_velocity(mut self, velocity: Vec2) -> Self {
        self.linear_velocity = velocity;
        self
    }

    /// Sets the initial angular velocity in radians per second.
    #[inline]
    pub const fn with_angular_velocity(mut self, angular_velocity: f32) -> Self {
        self.angular_velocity = angular_velocity;
        self
    }

    /// Sets linear damping.
    #[inline]
    pub const fn with_linear_damping(mut self, damping: f32) -> Self {
        self.linear_damping = damping;
        self
    }

    /// Sets angular damping.
    #[inline]
    pub const fn with_angular_damping(mut self, damping: f32) -> Self {
        self.angular_damping = damping;
        self
    }

    /// Sets whether rotation is locked.
    #[inline]
    pub const fn with_lock_rotation(mut self, lock_rotation: bool) -> Self {
        self.lock_rotation = lock_rotation;
        self
    }

    /// Enables or disables continuous collision detection.
    #[inline]
    pub const fn with_ccd(mut self, enabled: bool) -> Self {
        self.ccd_enabled = enabled;
        self
    }

    /// Sets whether the body may sleep inside islands.
    #[inline]
    pub const fn with_can_sleep(mut self, can_sleep: bool) -> Self {
        self.can_sleep = can_sleep;
        self
    }

    /// Validates finite numeric fields.
    pub fn validate(&self) -> Result<(), PhysicsError> {
        if !self.position.is_finite() {
            return Err(PhysicsError::NonFiniteInput {
                context: "body.position",
            });
        }
        if !self.rotation.is_finite() {
            return Err(PhysicsError::NonFiniteInput {
                context: "body.rotation",
            });
        }
        if !self.linear_velocity.is_finite() {
            return Err(PhysicsError::NonFiniteInput {
                context: "body.linear_velocity",
            });
        }
        if !self.angular_velocity.is_finite() {
            return Err(PhysicsError::NonFiniteInput {
                context: "body.angular_velocity",
            });
        }
        if !self.linear_damping.is_finite() || self.linear_damping < 0.0 {
            return Err(PhysicsError::NonFiniteInput {
                context: "body.linear_damping",
            });
        }
        if !self.angular_damping.is_finite() || self.angular_damping < 0.0 {
            return Err(PhysicsError::NonFiniteInput {
                context: "body.angular_damping",
            });
        }
        Ok(())
    }
}

/// Collider creation descriptor attached to a rigid body.
#[derive(Copy, Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct ColliderDesc {
    /// Geometry primitive.
    pub shape: ColliderShape,
    /// Local offset relative to the owning body's origin.
    pub offset: Vec2,
    /// Collision layers and interaction mask.
    pub filter: CollisionFilter,
    /// Whether this collider is a sensor (emits enter/exit events without solid response).
    pub is_sensor: bool,
    /// Friction coefficient (`>= 0.0`).
    pub friction: f32,
    /// Restitution (bounciness) coefficient (`>= 0.0`).
    pub restitution: f32,
    /// Mass density (`>= 0.0`).
    pub density: f32,
    /// Whether collision/sensor events are enabled for this collider.
    pub active_events: bool,
}

impl ColliderDesc {
    /// Creates a circle collider descriptor with default physics material.
    pub const fn circle(radius: f32) -> Self {
        Self {
            shape: ColliderShape::Circle { radius },
            offset: Vec2::ZERO,
            filter: CollisionFilter::ALL,
            is_sensor: false,
            friction: 0.0,
            restitution: 0.0,
            density: 1.0,
            active_events: true,
        }
    }

    /// Creates a cuboid collider descriptor with default physics material.
    pub const fn cuboid(half_width: f32, half_height: f32) -> Self {
        Self {
            shape: ColliderShape::Cuboid {
                half_width,
                half_height,
            },
            offset: Vec2::ZERO,
            filter: CollisionFilter::ALL,
            is_sensor: false,
            friction: 0.0,
            restitution: 0.0,
            density: 1.0,
            active_events: true,
        }
    }

    /// Sets the local collider offset relative to the parent body.
    #[inline]
    pub const fn with_offset(mut self, offset: Vec2) -> Self {
        self.offset = offset;
        self
    }

    /// Sets collision layer memberships and interaction mask.
    #[inline]
    pub const fn with_filter(mut self, filter: CollisionFilter) -> Self {
        self.filter = filter;
        self
    }

    /// Marks whether this collider is a sensor.
    #[inline]
    pub const fn sensor(mut self, is_sensor: bool) -> Self {
        self.is_sensor = is_sensor;
        self
    }

    /// Sets friction coefficient.
    #[inline]
    pub const fn with_friction(mut self, friction: f32) -> Self {
        self.friction = friction;
        self
    }

    /// Sets restitution coefficient.
    #[inline]
    pub const fn with_restitution(mut self, restitution: f32) -> Self {
        self.restitution = restitution;
        self
    }

    /// Sets mass density.
    #[inline]
    pub const fn with_density(mut self, density: f32) -> Self {
        self.density = density;
        self
    }

    /// Enables or disables collision event emission for this collider.
    #[inline]
    pub const fn with_active_events(mut self, active_events: bool) -> Self {
        self.active_events = active_events;
        self
    }

    /// Validates all collider shape and material fields.
    pub fn validate(&self) -> Result<(), PhysicsError> {
        self.shape.validate()?;
        if !self.offset.is_finite() {
            return Err(PhysicsError::NonFiniteInput {
                context: "collider.offset",
            });
        }
        if !self.friction.is_finite() || self.friction < 0.0 {
            return Err(PhysicsError::NonFiniteInput {
                context: "collider.friction",
            });
        }
        if !self.restitution.is_finite() || self.restitution < 0.0 {
            return Err(PhysicsError::NonFiniteInput {
                context: "collider.restitution",
            });
        }
        if !self.density.is_finite() || self.density < 0.0 {
            return Err(PhysicsError::NonFiniteInput {
                context: "collider.density",
            });
        }
        Ok(())
    }
}

/// Snapshot of a rigid body's authoritative kinematic state (signed-zero normalized).
#[derive(Copy, Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct BodyState {
    /// World position `(x, y)` in Y-down units.
    pub position: Vec2,
    /// Clockwise rotation angle in radians.
    pub rotation: f32,
    /// Linear velocity in world units per second.
    pub linear_velocity: Vec2,
    /// Angular velocity in radians per second.
    pub angular_velocity: f32,
    /// Whether the body is currently asleep in its solver island.
    pub sleeping: bool,
}

/// Result of a raycast query, sorted canonically by `(distance.to_bits(), entity)`.
#[derive(Copy, Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct RayHit {
    /// Entity owning the hit collider.
    pub entity: EntityKey,
    /// Distance (time of impact) along the normalized ray direction.
    pub distance: f32,
    /// World-space impact point.
    pub point: Vec2,
    /// World-space surface normal at the impact point.
    pub normal: Vec2,
    /// Whether the hit collider is a sensor.
    pub is_sensor: bool,
}

/// Result of a shape overlap query, sorted canonically by `(distance.to_bits(), entity)`.
#[derive(Copy, Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct OverlapHit {
    /// Entity owning the overlapping collider.
    pub entity: EntityKey,
    /// Euclidean distance from the query shape origin to the collider origin.
    pub distance: f32,
    /// Whether the overlapping collider is a sensor.
    pub is_sensor: bool,
}

/// Canonical kind discriminant for buffered physics events.
///
/// Variant ordering defines the deterministic tie-breaker in
/// `(entity_a, entity_b, kind, seq)` event sorting.
#[derive(Copy, Clone, Debug, Eq, PartialEq, Ord, PartialOrd, Hash, Serialize, Deserialize)]
pub enum CollisionEventKind {
    /// Two solid colliders began touching this tick.
    ContactStarted,
    /// Two solid colliders remain in active contact this tick (carries deepest penetration).
    ContactActive,
    /// Two solid colliders stopped touching this tick.
    ContactStopped,
    /// A collider entered a sensor volume this tick.
    SensorEntered,
    /// A collider exited a sensor volume this tick.
    SensorExited,
}

/// Deterministic collision or sensor event emitted by a physics step.
///
/// `entity_a <= entity_b` is always maintained; when swapped relative to the
/// underlying solver pair order, `normal` is negated so it points consistently
/// from `entity_a` toward `entity_b`.
#[derive(Copy, Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct PhysicsEvent {
    /// Smaller entity key of the interacting pair.
    pub entity_a: EntityKey,
    /// Larger entity key of the interacting pair.
    pub entity_b: EntityKey,
    /// Event kind (`ContactStarted`, `ContactActive`, `ContactStopped`, `SensorEntered`, `SensorExited`).
    pub kind: CollisionEventKind,
    /// Monotonic deterministic sequence number assigned during the step.
    pub seq: u64,
    /// Deepest penetration depth (`>= 0.0`, `0.0` for sensors/stopped events).
    /// Used directly by the `no_wall_tunneling` invariant.
    pub penetration_depth: f32,
    /// Contact normal oriented from `entity_a` toward `entity_b` (`Vec2::ZERO` for sensors).
    pub normal: Vec2,
    /// Total scalar impulse magnitude across solver manifolds (`0.0` for sensors/stopped events).
    pub total_impulse: f32,
}

impl PhysicsEvent {
    /// Returns the canonical sort key `(entity_a, entity_b, kind, seq)`.
    #[inline]
    pub const fn sort_key(&self) -> (EntityKey, EntityKey, CollisionEventKind, u64) {
        (self.entity_a, self.entity_b, self.kind, self.seq)
    }
}
