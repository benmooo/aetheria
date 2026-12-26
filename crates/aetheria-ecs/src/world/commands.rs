use super::World;
use crate::commands::{Command, CommandBuffer};
use crate::diff::{self, DiffMode, WorldDiff};
use crate::entity::{EntityAllocator, EntityId};
use crate::error::EcsError;
use crate::events::{
    ComponentObserver, DEFAULT_MAX_OBSERVER_DEPTH, EventBus, EventRecord, ObserverEvent,
    ObserverKind, ObserverRegistry,
};
use crate::schema::{Component, ComponentTypeId};
use crate::snapshot::{
    ColumnSnapshot, SNAPSHOT_FORMAT_VERSION, WorldSnapshot, WorldSnapshotPayload,
};
use crate::storage::AnyColumn;
use aetheria_math::{StateHash, Tick};
use serde_json::Value;
use std::collections::BTreeMap;

impl World {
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
                    let existed = col.contains(entity);
                    col.insert_postcard(entity, &bytes)?;
                    self.change_tracker
                        .record_changed(type_id, entity, self.tick);
                    let kind = if existed {
                        ObserverKind::OnReplace
                    } else {
                        ObserverKind::OnInsert
                    };
                    self.emit_observer(kind, entity, type_id);
                }
                Command::Remove { entity, type_id } => {
                    if !self.entities.is_current_generation(entity) {
                        return Err(EcsError::EntityNotAlive(entity));
                    }
                    if let Some(col) = self.columns.get_mut(&type_id)
                        && col.remove_entity(entity)
                    {
                        self.change_tracker
                            .record_removed(type_id, entity, self.tick);
                        self.emit_observer(ObserverKind::OnRemove, entity, type_id);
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
        col.apply_json_patch(id, patch, &meta)?;
        self.change_tracker
            .record_changed(meta.type_id, id, self.tick);
        self.emit_observer(ObserverKind::OnReplace, id, meta.type_id);
        Ok(())
    }

    /// Returns all entities whose component `T` changed at `tick >= since_tick`,
    /// sorted strictly ascending by [`EntityId`].
    #[must_use]
    pub fn changed_entities_since<T: Component>(&self, since_tick: Tick) -> Vec<EntityId> {
        let Some(type_id) = self.registry.type_id_of::<T>() else {
            return Vec::new();
        };
        self.change_tracker.changed_since(type_id, since_tick)
    }

    /// Returns all entities whose component `T` was removed at `tick >= since_tick`,
    /// sorted strictly ascending by [`EntityId`].
    #[must_use]
    pub fn removed_entities_since<T: Component>(&self, since_tick: Tick) -> Vec<EntityId> {
        let Some(type_id) = self.registry.type_id_of::<T>() else {
            return Vec::new();
        };
        self.change_tracker.removed_since(type_id, since_tick)
    }

    /// Returns the most recent [`Tick`] at which `entity`'s component `T` changed.
    #[must_use]
    pub fn component_changed_tick<T: Component>(&self, entity: EntityId) -> Option<Tick> {
        let type_id = self.registry.type_id_of::<T>()?;
        self.change_tracker.changed_tick(type_id, entity)
    }

    /// Drops recorded change and removal history strictly older than `before_tick`.
    pub fn clear_change_history_before(&mut self, before_tick: Tick) {
        self.change_tracker.clear_before(before_tick);
    }

    /// Returns a shared reference to the world's runtime [`EventBus`].
    #[must_use]
    pub const fn event_bus(&self) -> &EventBus {
        &self.event_bus
    }

    /// Returns a mutable reference to the world's runtime [`EventBus`].
    #[must_use]
    pub fn event_bus_mut(&mut self) -> &mut EventBus {
        &mut self.event_bus
    }

    /// Publishes an event onto the world's [`EventBus`] stamped with the current simulation tick.
    pub fn publish_event<E: 'static + Clone + Send + Sync>(&mut self, event: E) -> u64 {
        self.event_bus.publish(self.tick, event)
    }

    /// Reads all currently retained events of type `E` in `(tick, seq)` order.
    #[must_use]
    pub fn read_events<E: 'static>(&self) -> &[EventRecord<E>] {
        self.event_bus.read::<E>()
    }

    /// Drains all currently retained events of type `E` in `(tick, seq)` order.
    pub fn drain_events<E: 'static>(&mut self) -> Vec<EventRecord<E>> {
        self.event_bus.drain::<E>()
    }

    /// Returns a shared reference to the world's [`ObserverRegistry`].
    #[must_use]
    pub const fn observers(&self) -> &ObserverRegistry {
        &self.observers
    }

    /// Returns a mutable reference to the world's [`ObserverRegistry`].
    #[must_use]
    pub fn observers_mut(&mut self) -> &mut ObserverRegistry {
        &mut self.observers
    }

    /// Registers a component lifecycle observer on `T` for `kind` at `priority`.
    pub fn observe<T: Component>(
        &mut self,
        kind: ObserverKind,
        priority: i32,
        observer: impl ComponentObserver + 'static,
    ) -> u64 {
        self.observers.register::<T>(kind, priority, observer)
    }

    /// Flushes deferred commands queued by observers in deterministic cascade rounds
    /// up to [`DEFAULT_MAX_OBSERVER_DEPTH`].
    ///
    /// Returns the total number of flushed commands, or [`EcsError::ObserverDepthExceeded`]
    /// if cascading observer mutations exceed [`DEFAULT_MAX_OBSERVER_DEPTH`] rounds.
    pub fn flush_observers(&mut self) -> Result<usize, EcsError> {
        let mut total_flushed = 0usize;
        let mut depth = 0usize;
        while !self.observer_commands.is_empty() {
            if depth >= DEFAULT_MAX_OBSERVER_DEPTH {
                self.observer_commands.clear();
                return Err(EcsError::ObserverDepthExceeded {
                    max_depth: DEFAULT_MAX_OBSERVER_DEPTH,
                });
            }
            let mut batch = std::mem::take(&mut self.observer_commands);
            total_flushed += batch.len();
            self.flush_commands(&mut batch)?;
            depth += 1;
        }
        Ok(total_flushed)
    }

    pub(super) fn emit_observer(
        &mut self,
        kind: ObserverKind,
        entity: EntityId,
        type_id: ComponentTypeId,
    ) {
        if !self.observers.has_observers(type_id, kind) {
            return;
        }
        let seq = self.observer_seq;
        self.observer_seq = self.observer_seq.saturating_add(1);
        let event = ObserverEvent {
            kind,
            entity,
            type_id,
            tick: self.tick,
            seq,
        };
        self.observers
            .emit(event, &mut self.observer_commands, &mut self.event_bus);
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
        self.change_tracker.clear();
        self.event_bus.clear();
        self.observer_commands.clear();
        self.observer_seq = 0;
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
