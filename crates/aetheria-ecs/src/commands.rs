//! Deferred structural command buffer flushed deterministically in submission order.

use crate::entity::EntityId;
use crate::error::EcsError;
use crate::schema::{Component, ComponentTypeId};
use serde::{Deserialize, Serialize};

/// A single deferred structural mutation queued in a [`CommandBuffer`].
///
/// Strictly `postcard`-compatible (externally tagged enum, flat fields).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Command {
    /// Activates an entity handle reserved from the allocator.
    Spawn {
        /// Reserved entity handle to activate.
        entity: EntityId,
    },
    /// Despawns an entity and removes all of its components.
    Despawn {
        /// Entity handle to despawn.
        entity: EntityId,
    },
    /// Inserts or replaces a `postcard`-encoded component on `entity`.
    Insert {
        /// Target entity handle (alive or reserved in the same batch).
        entity: EntityId,
        /// Deterministic component identifier.
        type_id: ComponentTypeId,
        /// Canonical `postcard` payload bytes for the component.
        bytes: Vec<u8>,
    },
    /// Removes a component from `entity`.
    Remove {
        /// Target entity handle.
        entity: EntityId,
        /// Deterministic component identifier.
        type_id: ComponentTypeId,
    },
}

/// Per-phase queue of structural mutations flushed in exact submission order.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct CommandBuffer {
    commands: Vec<Command>,
}

impl CommandBuffer {
    /// Creates an empty [`CommandBuffer`].
    #[must_use]
    pub const fn new() -> Self {
        Self {
            commands: Vec::new(),
        }
    }

    /// Returns the number of queued commands.
    #[must_use]
    pub fn len(&self) -> usize {
        self.commands.len()
    }

    /// Returns `true` when no commands are queued.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.commands.is_empty()
    }

    /// Borrows queued commands in submission order.
    #[must_use]
    pub fn commands(&self) -> &[Command] {
        &self.commands
    }

    /// Consumes the buffer and returns queued commands in submission order.
    #[must_use]
    pub fn into_commands(self) -> Vec<Command> {
        self.commands
    }

    /// Pushes a pre-built [`Command`] onto the buffer.
    pub fn push(&mut self, command: Command) {
        self.commands.push(command);
    }

    /// Clears all queued commands without executing them.
    pub fn clear(&mut self) {
        self.commands.clear();
    }

    /// Queues activation of a pre-reserved entity handle.
    pub fn record_spawn(&mut self, entity: EntityId) {
        self.commands.push(Command::Spawn { entity });
    }

    /// Queues despawning `entity` and removing all attached components.
    pub fn despawn(&mut self, entity: EntityId) {
        self.commands.push(Command::Despawn { entity });
    }

    /// Queues inserting `component` onto `entity`.
    pub fn insert<T: Component>(
        &mut self,
        entity: EntityId,
        mut component: T,
    ) -> Result<(), EcsError> {
        component.canonicalize();
        let bytes =
            postcard::to_allocvec(&component).map_err(|e| EcsError::Postcard(e.to_string()))?;
        self.commands.push(Command::Insert {
            entity,
            type_id: T::type_id(),
            bytes,
        });
        Ok(())
    }

    /// Queues removing component `T` from `entity`.
    pub fn remove<T: Component>(&mut self, entity: EntityId) {
        self.commands.push(Command::Remove {
            entity,
            type_id: T::type_id(),
        });
    }

    /// Drains all queued commands in exact submission order.
    pub fn drain_all(&mut self) -> Vec<Command> {
        std::mem::take(&mut self.commands)
    }
}
