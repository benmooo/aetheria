//! Deterministic tick-indexed component change and removal tracker.
//!
//! Tracks the most recent simulation [`Tick`] at which each `(ComponentTypeId, EntityId)`
//! entry was inserted/patched or removed. Strictly excluded from `WorldSnapshotPayload` v1
//! and `state_hash` so snapshot wire formats and `BLAKE3` determinism hashes remain unchanged.

use crate::entity::EntityId;
use crate::schema::ComponentTypeId;
use aetheria_math::Tick;
use std::collections::BTreeMap;

/// Deterministic per-component change and removal log backed by nested [`BTreeMap`]s.
///
/// All query outputs are ordered strictly ascending by [`EntityId`].
#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct ChangeTracker {
    changed: BTreeMap<ComponentTypeId, BTreeMap<EntityId, Tick>>,
    removed: BTreeMap<ComponentTypeId, BTreeMap<EntityId, Tick>>,
}

impl ChangeTracker {
    /// Creates an empty [`ChangeTracker`].
    #[must_use]
    pub const fn new() -> Self {
        Self {
            changed: BTreeMap::new(),
            removed: BTreeMap::new(),
        }
    }

    /// Records that `entity`'s component `type_id` was inserted or modified at `tick`.
    pub fn record_changed(&mut self, type_id: ComponentTypeId, entity: EntityId, tick: Tick) {
        self.changed
            .entry(type_id)
            .or_default()
            .insert(entity, tick);
    }

    /// Records that component `type_id` was removed from `entity` at `tick`.
    pub fn record_removed(&mut self, type_id: ComponentTypeId, entity: EntityId, tick: Tick) {
        self.removed
            .entry(type_id)
            .or_default()
            .insert(entity, tick);
    }

    /// Returns all entities whose component `type_id` changed at `tick >= since_tick`,
    /// sorted strictly ascending by [`EntityId`].
    #[must_use]
    pub fn changed_since(&self, type_id: ComponentTypeId, since_tick: Tick) -> Vec<EntityId> {
        let Some(entries) = self.changed.get(&type_id) else {
            return Vec::new();
        };
        entries
            .iter()
            .filter_map(|(&entity, &tick)| (tick >= since_tick).then_some(entity))
            .collect()
    }

    /// Returns all entities whose component `type_id` was removed at `tick >= since_tick`,
    /// sorted strictly ascending by [`EntityId`].
    #[must_use]
    pub fn removed_since(&self, type_id: ComponentTypeId, since_tick: Tick) -> Vec<EntityId> {
        let Some(entries) = self.removed.get(&type_id) else {
            return Vec::new();
        };
        entries
            .iter()
            .filter_map(|(&entity, &tick)| (tick >= since_tick).then_some(entity))
            .collect()
    }

    /// Returns the most recent [`Tick`] at which `entity`'s component `type_id` changed.
    #[must_use]
    pub fn changed_tick(&self, type_id: ComponentTypeId, entity: EntityId) -> Option<Tick> {
        self.changed.get(&type_id)?.get(&entity).copied()
    }

    /// Returns the most recent [`Tick`] at which `entity`'s component `type_id` was removed.
    #[must_use]
    pub fn removed_tick(&self, type_id: ComponentTypeId, entity: EntityId) -> Option<Tick> {
        self.removed.get(&type_id)?.get(&entity).copied()
    }

    /// Drops all recorded change and removal entries strictly older than `before_tick`
    /// (`tick < before_tick`), removing empty component maps.
    pub fn clear_before(&mut self, before_tick: Tick) {
        prune_map_before(&mut self.changed, before_tick);
        prune_map_before(&mut self.removed, before_tick);
    }

    /// Clears all recorded change and removal history.
    pub fn clear(&mut self) {
        self.changed.clear();
        self.removed.clear();
    }

    /// Returns `true` when neither changed nor removed history contains any entries.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.changed.is_empty() && self.removed.is_empty()
    }
}

fn prune_map_before(
    map: &mut BTreeMap<ComponentTypeId, BTreeMap<EntityId, Tick>>,
    before_tick: Tick,
) {
    map.retain(|_, entries| {
        entries.retain(|_, &mut tick| tick >= before_tick);
        !entries.is_empty()
    });
}
