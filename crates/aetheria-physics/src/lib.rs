//! Trait-wrapped deterministic physics backend (`rapier2d` with
//! `enhanced-determinism` and `serde-serialize`, forbidding `simd-stable`,
//! `simd-nightly`, and `simd8`).

mod backend;
mod char_controller;
mod joint_types;
mod rapier2d_backend;
mod sensors;
mod shape;
mod types;
mod visibility;

pub use backend::PhysicsBackend;
pub use char_controller::{KinematicCharacterController2D, MoveAndSlideConfig, MoveAndSlideResult};
pub use joint_types::{JointDesc, JointId, JointMotorDesc, ShapeCastHit};
pub use rapier2d_backend::{Rapier2dBackend, SNAPSHOT_MAGIC, SNAPSHOT_VERSION};
pub use sensors::{
    CollisionLayerMatrix, LayerError, MAX_COLLISION_LAYERS, SensorEvent, SensorVolume, SensorZone,
};
pub use types::{
    BodyDesc, BodyKind, BodyState, ColliderDesc, ColliderShape, CollisionEventKind,
    CollisionFilter, CompoundPart, CompoundPrimitive, EntityKey, MAX_COMPOUND_PARTS, OverlapHit,
    PhysicsError, PhysicsEvent, RayHit,
};
pub use visibility::{
    OccluderSegment2D, VisibilityBounds2D, VisibilityPolygon2D, compute_visibility_2d,
};

/// Returns this crate's canonical workspace name.
pub const fn crate_name() -> &'static str {
    "aetheria-physics"
}
