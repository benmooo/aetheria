//! Trait-wrapped deterministic physics backend (`rapier2d` with
//! `enhanced-determinism` and `serde-serialize`, forbidding `simd-stable`,
//! `simd-nightly`, and `simd8`).

mod backend;
mod rapier2d_backend;
mod types;

pub use backend::PhysicsBackend;
pub use rapier2d_backend::{Rapier2dBackend, SNAPSHOT_MAGIC, SNAPSHOT_VERSION};
pub use types::{
    BodyDesc, BodyKind, BodyState, ColliderDesc, ColliderShape, CollisionEventKind,
    CollisionFilter, EntityKey, OverlapHit, PhysicsError, PhysicsEvent, RayHit,
};

/// Returns this crate's canonical workspace name.
pub const fn crate_name() -> &'static str {
    "aetheria-physics"
}
