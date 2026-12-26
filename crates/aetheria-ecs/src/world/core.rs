use super::World;
use crate::change_tracker::ChangeTracker;
use crate::commands::CommandBuffer;
use crate::entity::{DEFAULT_ENTITY_CAP, EntityAllocator, EntityId};
use crate::error::EcsError;
use crate::events::{EventBus, ObserverEvent, ObserverKind, ObserverRegistry};
use crate::schema::{Component, ComponentTypeId, SchemaRegistry};
use crate::storage::SparseColumn;
use aetheria_math::{TICK_HZ, Tick};
use std::collections::BTreeMap;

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
            change_tracker: ChangeTracker::new(),
            event_bus: EventBus::new(),
            observers: ObserverRegistry::new(),
            observer_seq: 0,
            observer_commands: CommandBuffer::new(),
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
        let tick = self.tick;
        for (&type_id, col) in &mut self.columns {
            if col.remove_entity(id) {
                self.change_tracker.record_removed(type_id, id, tick);
                if self
                    .observers
                    .has_observers(type_id, ObserverKind::OnRemove)
                {
                    let seq = self.observer_seq;
                    self.observer_seq = self.observer_seq.saturating_add(1);
                    self.observers.emit(
                        ObserverEvent {
                            kind: ObserverKind::OnRemove,
                            entity: id,
                            type_id,
                            tick,
                            seq,
                        },
                        &mut self.observer_commands,
                        &mut self.event_bus,
                    );
                }
            }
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
        let prev = typed.insert(id, value);
        self.change_tracker.record_changed(type_id, id, self.tick);
        let kind = if prev.is_none() {
            ObserverKind::OnInsert
        } else {
            ObserverKind::OnReplace
        };
        self.emit_observer(kind, id, type_id);
        Ok(prev)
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
        let removed = typed.remove(id);
        if removed.is_some() {
            self.change_tracker.record_removed(type_id, id, self.tick);
            self.emit_observer(ObserverKind::OnRemove, id, type_id);
        }
        Ok(removed)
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
}
