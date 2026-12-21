//! Deterministic Sparse-Set ECS with stable `EntityId(index, gen)`, min-index
//! recycling, `BLAKE3`-derived `ComponentTypeId`, canonical snapshots, and diffing.

pub mod commands;
pub mod diff;
pub mod entity;
pub mod error;
pub mod schema;
pub mod snapshot;
pub mod storage;
pub mod world;

pub use commands::{Command, CommandBuffer};
pub use diff::{DiffMode, ModifiedEntry, WorldDiff, diff_snapshots};
pub use entity::{DEFAULT_ENTITY_CAP, EntityAllocator, EntityAllocatorState, EntityId};
pub use error::EcsError;
pub use schema::{
    COMPONENT_TYPE_ID_DOMAIN, Component, ComponentMeta, ComponentTypeId, FieldDiff, SchemaRegistry,
    canonicalize_json, diff_json_values, sort_json_keys,
};
pub use snapshot::{
    ColumnSnapshot, SNAPSHOT_FORMAT_VERSION, SNAPSHOT_MAGIC, SNAPSHOT_MIN_LEN, WorldSnapshot,
    WorldSnapshotPayload,
};
pub use storage::{AnyColumn, SparseColumn};
pub use world::World;

/// Returns this crate's canonical workspace name.
#[must_use]
pub const fn crate_name() -> &'static str {
    "aetheria-ecs"
}

#[cfg(test)]
mod tests;
