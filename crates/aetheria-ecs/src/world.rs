//! Top-level deterministic [`World`] owning entities, component columns, schema registry,
//! deferred command execution, canonical snapshots, and structural diffing.

use crate::commands::{Command, CommandBuffer};
use crate::diff::{self, DiffMode, WorldDiff};
use crate::entity::{DEFAULT_ENTITY_CAP, EntityAllocator, EntityId};
use crate::error::EcsError;
use crate::schema::{Component, ComponentTypeId, SchemaRegistry};
use crate::snapshot::{
    ColumnSnapshot, SNAPSHOT_FORMAT_VERSION, WorldSnapshot, WorldSnapshotPayload,
};
use crate::storage::{AnyColumn, SparseColumn};
use aetheria_math::{StateHash, TICK_HZ, Tick};
use serde_json::Value;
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
}

impl Default for World {
    fn default() -> Self {
        Self::new()
    }
}

impl World {
    /// Creates an empty [`World`] with default settings (`seed = 0`, `tick_hz = 60`,
    /// `entity_cap = 65_536`).
    #[must_use]
    pub fn new() -> Self {
        Self::with_config(0, TICK_HZ, DEFAULT_ENTITY_CAP)
    }

    /// Creates an empty [`World`] with explicit seed, tick rate, and entity slot cap.
    #[must_use]
    pub fn with_config(world_seed: u64, tick_hz: u32, entity_cap: u32) -> Self {
        Self {
            entities: EntityAllocator::new(entity_cap),
            registry: SchemaRegistry::new(),
            columns: BTreeMap::new(),
            tick: Tick::ZERO,
            world_seed,
            tick_hz,
            event_cursor: 0,
            pending_commands: Vec::new(),
        }
    }

    /// Registers component type `T` in the world's [`SchemaRegistry`] and initializes its column.
    ///
    /// # Panics
    ///
    /// Panics immediately on a [`ComponentTypeId`] hash collision.
    pub fn register<T: Component>(&mut self) -> ComponentTypeId {
        let type_id = self.registry.register::<T>();
        self.columns
            .entry(type_id)
            .or_insert_with(|| Box::new(SparseColumn::<T>::new()));
        type_id
    }

    /// Returns a reference to the world's [`SchemaRegistry`].
    #[must_use]
    pub const fn registry(&self) -> &SchemaRegistry {
        &self.registry
    }

    /// Returns the deterministic `BLAKE3` schema hash of all registered components.
    #[must_use]
    pub const fn schema_hash(&self) -> [u8; 32] {
        self.registry.schema_hash()
    }

    /// Returns the current simulation tick.
    #[must_use]
    pub const fn tick(&self) -> Tick {
        self.tick
    }

    /// Sets the current simulation tick.
    pub fn set_tick(&mut self, tick: Tick) {
        self.tick = tick;
    }

    /// Returns the deterministic world seed.
    #[must_use]
    pub const fn world_seed(&self) -> u64 {
        self.world_seed
    }

    /// Returns the configured fixed tick rate (Hz).
    #[must_use]
    pub const fn tick_hz(&self) -> u32 {
        self.tick_hz
    }

    /// Returns the current event cursor.
    #[must_use]
    pub const fn event_cursor(&self) -> u64 {
        self.event_cursor
    }

    /// Sets the current event cursor.
    pub fn set_event_cursor(&mut self, cursor: u64) {
        self.event_cursor = cursor;
    }

    /// Returns the configured entity slot cap.
    #[must_use]
    pub const fn entity_cap(&self) -> u32 {
        self.entities.entity_cap()
    }

    /// Returns the number of currently alive entities.
    #[must_use]
    pub const fn entity_count(&self) -> u32 {
        self.entities.live_count()
    }

    /// Returns the number of permanently retired entity slots.
    #[must_use]
    pub fn retired_entity_count(&self) -> usize {
        self.entities.retired_count()
    }

    /// Allocates and immediately activates the lowest-index available entity slot.
    pub fn spawn(&mut self) -> Result<EntityId, EcsError> {
        self.entities.spawn()
    }

    /// Reserves an entity handle for deferred activation inside a [`CommandBuffer`].
    ///
    /// Also records `Command::Spawn { entity }` into `buffer` so flushing activates it
    /// in exact submission order.
    pub fn spawn_deferred(&mut self, buffer: &mut CommandBuffer) -> Result<EntityId, EcsError> {
        let entity = self.entities.reserve()?;
        buffer.record_spawn(entity);
        Ok(entity)
    }

    /// Despawns `id`, removes all attached components, increments generation, and recycles
    /// its slot index unless permanently retired at `u32::MAX`.
    pub fn despawn(&mut self, id: EntityId) -> Result<(), EcsError> {
        self.entities.despawn(id)?;
        for col in self.columns.values_mut() {
            col.remove_entity(id);
        }
        Ok(())
    }

    /// Returns `true` when `id` is alive and matches the current slot generation.
    #[must_use]
    pub fn is_alive(&self, id: EntityId) -> bool {
        self.entities.is_alive(id)
    }

    /// Returns all currently alive entities in canonical ascending [`EntityId`] order.
    #[must_use]
    pub fn alive_entities(&self) -> Vec<EntityId> {
        self.entities.alive_entities()
    }

    /// Inserts or replaces component `T` on alive entity `id`.
    ///
    /// Normalizes float fields via [`Component::canonicalize`] before storing.
    pub fn insert<T: Component>(
        &mut self,
        id: EntityId,
        mut value: T,
    ) -> Result<Option<T>, EcsError> {
        if !self.entities.is_alive(id) {
            return Err(EcsError::EntityNotAlive(id));
        }
        let type_id = self
            .registry
            .type_id_of::<T>()
            .ok_or_else(|| EcsError::ComponentNotRegistered(T::NAME.to_string()))?;
        value.canonicalize();
        let col = self
            .columns
            .get_mut(&type_id)
            .ok_or_else(|| EcsError::ComponentNotRegistered(T::NAME.to_string()))?;
        let typed = col
            .as_any_mut()
            .downcast_mut::<SparseColumn<T>>()
            .ok_or_else(|| EcsError::ComponentNotRegistered(T::NAME.to_string()))?;
        Ok(typed.insert(id, value))
    }

    /// Removes component `T` from alive entity `id`, returning the previous value if present.
    pub fn remove<T: Component>(&mut self, id: EntityId) -> Result<Option<T>, EcsError> {
        if !self.entities.is_alive(id) {
            return Err(EcsError::EntityNotAlive(id));
        }
        let type_id = self
            .registry
            .type_id_of::<T>()
            .ok_or_else(|| EcsError::ComponentNotRegistered(T::NAME.to_string()))?;
        let Some(col) = self.columns.get_mut(&type_id) else {
            return Ok(None);
        };
        let Some(typed) = col.as_any_mut().downcast_mut::<SparseColumn<T>>() else {
            return Ok(None);
        };
        Ok(typed.remove(id))
    }

    /// Returns a shared reference to component `T` on alive entity `id`.
    #[must_use]
    pub fn get<T: Component>(&self, id: EntityId) -> Option<&T> {
        if !self.entities.is_alive(id) {
            return None;
        }
        let type_id = self.registry.type_id_of::<T>()?;
        let col = self.columns.get(&type_id)?;
        col.as_any().downcast_ref::<SparseColumn<T>>()?.get(id)
    }

    /// Returns a mutable reference to component `T` on alive entity `id`.
    #[must_use]
    pub fn get_mut<T: Component>(&mut self, id: EntityId) -> Option<&mut T> {
        if !self.entities.is_alive(id) {
            return None;
        }
        let type_id = self.registry.type_id_of::<T>()?;
        let col = self.columns.get_mut(&type_id)?;
        col.as_any_mut()
            .downcast_mut::<SparseColumn<T>>()?
            .get_mut(id)
    }

    /// Returns `true` if alive entity `id` has component `T`.
    #[must_use]
    pub fn has<T: Component>(&self, id: EntityId) -> bool {
        if !self.entities.is_alive(id) {
            return false;
        }
        let Some(type_id) = self.registry.type_id_of::<T>() else {
            return false;
        };
        self.columns
            .get(&type_id)
            .is_some_and(|col| col.contains(id))
    }

    /// Returns all `(EntityId, &T)` entries in canonical ascending [`EntityId`] order.
    #[must_use]
    pub fn iter<T: Component>(&self) -> Vec<(EntityId, &T)> {
        let Some(type_id) = self.registry.type_id_of::<T>() else {
            return Vec::new();
        };
        let Some(col) = self.columns.get(&type_id) else {
            return Vec::new();
        };
        let Some(typed) = col.as_any().downcast_ref::<SparseColumn<T>>() else {
            return Vec::new();
        };
        typed.iter_sorted()
    }

    /// Iterates mutably over all `(EntityId, &mut T)` entries in canonical ascending [`EntityId`] order.
    pub fn iter_mut<T: Component>(&mut self) -> impl Iterator<Item = (EntityId, &mut T)> {
        let iter_opt = self
            .registry
            .type_id_of::<T>()
            .and_then(|type_id| self.columns.get_mut(&type_id))
            .and_then(|col| col.as_any_mut().downcast_mut::<SparseColumn<T>>())
            .map(SparseColumn::iter_sorted_mut);
        iter_opt.into_iter().flatten()
    }

    /// Borrows the underlying [`SparseColumn<T>`] if registered.
    #[must_use]
    pub fn column<T: Component>(&self) -> Option<&SparseColumn<T>> {
        let type_id = self.registry.type_id_of::<T>()?;
        self.columns
            .get(&type_id)?
            .as_any()
            .downcast_ref::<SparseColumn<T>>()
    }

    /// Mutably borrows the underlying [`SparseColumn<T>`] if registered.
    #[must_use]
    pub fn column_mut<T: Component>(&mut self) -> Option<&mut SparseColumn<T>> {
        let type_id = self.registry.type_id_of::<T>()?;
        self.columns
            .get_mut(&type_id)?
            .as_any_mut()
            .downcast_mut::<SparseColumn<T>>()
    }

    /// Flushes all commands in `buffer` deterministically in exact submission order.
    pub fn flush_commands(&mut self, buffer: &mut CommandBuffer) -> Result<(), EcsError> {
        let commands = buffer.drain_all();
        for cmd in commands {
            match cmd {
                Command::Spawn { entity } => {
                    self.entities.activate(entity)?;
                }
                Command::Despawn { entity } => {
                    self.despawn(entity)?;
                }
                Command::Insert {
                    entity,
                    type_id,
                    bytes,
                } => {
                    if !self.entities.is_current_generation(entity) {
                        return Err(EcsError::EntityNotAlive(entity));
                    }
                    let col = self
                        .columns
                        .get_mut(&type_id)
                        .ok_or(EcsError::ComponentTypeIdNotRegistered(type_id))?;
                    col.insert_postcard(entity, &bytes)?;
                }
                Command::Remove { entity, type_id } => {
                    if !self.entities.is_current_generation(entity) {
                        return Err(EcsError::EntityNotAlive(entity));
                    }
                    if let Some(col) = self.columns.get_mut(&type_id) {
                        col.remove_entity(entity);
                    }
                }
            }
        }
        Ok(())
    }

    /// Exports a single component on `id` as canonical key-sorted JSON.
    pub fn get_component_json(
        &self,
        id: EntityId,
        component_name: &str,
    ) -> Result<Option<Value>, EcsError> {
        if !self.entities.is_alive(id) {
            return Err(EcsError::EntityNotAlive(id));
        }
        let meta = self
            .registry
            .get_by_name(component_name)
            .ok_or_else(|| EcsError::ComponentNotRegistered(component_name.to_string()))?;
        let Some(col) = self.columns.get(&meta.type_id) else {
            return Ok(None);
        };
        col.get_canonical_json(id)
    }

    /// Applies a schema-validated JSON patch to component `component_name` on alive entity `id`.
    ///
    /// Rejects invalid types, unknown fields, missing required fields, and non-finite floats
    /// with [`EcsError::InvalidPatch`] (`ERR_INVALID_PATCH`).
    pub fn patch_component(
        &mut self,
        id: EntityId,
        component_name: &str,
        patch: &Value,
    ) -> Result<(), EcsError> {
        if !self.entities.is_alive(id) {
            return Err(EcsError::EntityNotAlive(id));
        }
        let meta = self
            .registry
            .get_by_name(component_name)
            .ok_or_else(|| EcsError::ComponentNotRegistered(component_name.to_string()))?
            .clone();
        let col = self
            .columns
            .get_mut(&meta.type_id)
            .ok_or_else(|| EcsError::ComponentNotRegistered(component_name.to_string()))?;
        col.apply_json_patch(id, patch, &meta)
    }

    /// Captures a canonical [`WorldSnapshot`] of the current world state.
    pub fn snapshot(&self) -> Result<WorldSnapshot, EcsError> {
        // `self.columns` is a `BTreeMap`, so columns are strictly sorted by `ComponentTypeId`.
        let mut columns = Vec::with_capacity(self.columns.len());
        for (&type_id, col) in &self.columns {
            let entries = col.export_postcard_entries()?;
            columns.push(ColumnSnapshot { type_id, entries });
        }

        Ok(WorldSnapshot {
            format_version: SNAPSHOT_FORMAT_VERSION,
            schema_hash: self.registry.schema_hash(),
            payload: WorldSnapshotPayload {
                tick: self.tick,
                world_seed: self.world_seed,
                tick_hz: self.tick_hz,
                allocator: self.entities.to_state(),
                columns,
                pending_commands: self.pending_commands.clone(),
                event_cursor: self.event_cursor,
            },
        })
    }

    /// Captures and encodes the current world state into its canonical binary envelope.
    pub fn snapshot_bytes(&self) -> Result<Vec<u8>, EcsError> {
        self.snapshot()?.encode()
    }

    /// Restores world state from a decoded [`WorldSnapshot`], enforcing exact `schema_hash` match.
    pub fn restore(&mut self, snapshot: &WorldSnapshot) -> Result<(), EcsError> {
        if snapshot.format_version != SNAPSHOT_FORMAT_VERSION {
            return Err(EcsError::SnapshotCorrupt(format!(
                "unsupported format_version {} (expected {SNAPSHOT_FORMAT_VERSION})",
                snapshot.format_version
            )));
        }
        let expected_hash = self.registry.schema_hash();
        if snapshot.schema_hash != expected_hash {
            return Err(EcsError::schema_mismatch(
                expected_hash,
                snapshot.schema_hash,
            ));
        }

        let new_entities = EntityAllocator::from_state(&snapshot.payload.allocator)?;

        // Build fresh columns for every registered component so nothing leaks from prior state.
        let mut new_columns: BTreeMap<ComponentTypeId, Box<dyn AnyColumn>> = BTreeMap::new();
        for meta in self.registry.iter() {
            new_columns.insert(meta.type_id, (meta.make_column)());
        }

        for col_snap in &snapshot.payload.columns {
            let col = new_columns
                .get_mut(&col_snap.type_id)
                .ok_or(EcsError::ComponentTypeIdNotRegistered(col_snap.type_id))?;
            col.import_postcard_entries(&col_snap.entries)?;
        }

        self.entities = new_entities;
        self.columns = new_columns;
        self.tick = snapshot.payload.tick;
        self.world_seed = snapshot.payload.world_seed;
        self.tick_hz = snapshot.payload.tick_hz;
        self.event_cursor = snapshot.payload.event_cursor;
        self.pending_commands = snapshot.payload.pending_commands.clone();
        Ok(())
    }

    /// Decodes, verifies checksum + `schema_hash`, and restores world state from binary bytes.
    pub fn restore_bytes(&mut self, bytes: &[u8]) -> Result<(), EcsError> {
        let snap = WorldSnapshot::decode_checked(bytes, self.registry.schema_hash())?;
        self.restore(&snap)
    }

    /// Computes the canonical `BLAKE3` [`StateHash`] matching [`WorldSnapshot::state_hash`].
    pub fn state_hash(&self) -> Result<StateHash, EcsError> {
        self.snapshot()?.state_hash()
    }

    /// Computes a full structural diff between `snap_a` and `snap_b`.
    pub fn diff(
        &self,
        snap_a: &WorldSnapshot,
        snap_b: &WorldSnapshot,
        mode: DiffMode,
    ) -> Result<WorldDiff, EcsError> {
        diff::diff_snapshots(&self.registry, snap_a, snap_b, mode, None)
    }

    /// Computes a structural diff between `snap_a` and `snap_b` capped at `max_entries`.
    pub fn diff_truncated(
        &self,
        snap_a: &WorldSnapshot,
        snap_b: &WorldSnapshot,
        mode: DiffMode,
        max_entries: Option<usize>,
    ) -> Result<WorldDiff, EcsError> {
        diff::diff_snapshots(&self.registry, snap_a, snap_b, mode, max_entries)
    }

    /// Test helper exposing allocator generation override for overflow retirement tests.
    #[cfg(test)]
    pub(crate) fn set_entity_generation_for_test(&mut self, index: u32, generation: u32) {
        self.entities.set_generation_for_test(index, generation);
    }
}
