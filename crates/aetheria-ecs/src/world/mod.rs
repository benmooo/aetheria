//! Top-level deterministic [`World`] owning entities, component columns, schema registry,
//! deferred command execution, canonical snapshots, and structural diffing.

mod commands;
mod core;
#[cfg(test)]
mod tests;

use crate::change_tracker::ChangeTracker;
use crate::commands::{Command, CommandBuffer};
use crate::entity::EntityAllocator;
use crate::events::{EventBus, ObserverRegistry};
use crate::schema::{ComponentTypeId, SchemaRegistry};
use crate::storage::AnyColumn;
use aetheria_math::Tick;
use std::collections::BTreeMap;

/// Deterministic Sparse-Set ECS world.
pub struct World {
    entities: EntityAllocator,
    registry: SchemaRegistry,
    columns: BTreeMap<ComponentTypeId, Box<dyn AnyColumn>>,
    tick: Tick,
    world_seed: u64,
    tick_hz: u32,
    event_cursor: u64,
    pending_commands: Vec<Command>,
    change_tracker: ChangeTracker,
    event_bus: EventBus,
    observers: ObserverRegistry,
    observer_seq: u64,
    observer_commands: CommandBuffer,
}

impl Default for World {
    fn default() -> Self {
        Self::new()
    }
}
