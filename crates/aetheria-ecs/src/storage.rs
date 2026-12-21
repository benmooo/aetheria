//! Deterministic Sparse-Set dense component columns with canonical `EntityId` iteration.

use crate::entity::EntityId;
use crate::error::EcsError;
use crate::schema::{Component, ComponentMeta};
use std::any::Any;

/// Sparse-Set dense storage for a single component type `T`.
///
/// Mutations (`get`, `insert`, `remove`) are `O(1)` via swap-remove inside
/// the dense arrays. Read iteration and snapshot export always yield entries
/// in canonical ascending [`EntityId`] order regardless of prior swap-removes.
#[derive(Clone, Debug)]
pub struct SparseColumn<T> {
    sparse: Vec<Option<u32>>,
    dense_entities: Vec<EntityId>,
    dense_values: Vec<T>,
    sorted_dirty: bool,
}

impl<T> Default for SparseColumn<T> {
    fn default() -> Self {
        Self::new()
    }
}

impl<T> SparseColumn<T> {
    /// Creates an empty sparse-set column.
    #[must_use]
    pub const fn new() -> Self {
        Self {
            sparse: Vec::new(),
            dense_entities: Vec::new(),
            dense_values: Vec::new(),
            sorted_dirty: false,
        }
    }

    /// Returns the number of component instances stored in this column.
    #[must_use]
    pub fn len(&self) -> usize {
        self.dense_entities.len()
    }

    /// Returns `true` when this column contains no components.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.dense_entities.is_empty()
    }

    /// Removes all entries from this column.
    pub fn clear(&mut self) {
        self.sparse.clear();
        self.dense_entities.clear();
        self.dense_values.clear();
        self.sorted_dirty = false;
    }

    fn dense_index(&self, id: EntityId) -> Option<usize> {
        if !id.is_valid() {
            return None;
        }
        let raw = self.sparse.get(id.index as usize).copied().flatten()?;
        let dense_idx = raw as usize;
        if self.dense_entities.get(dense_idx).copied() == Some(id) {
            Some(dense_idx)
        } else {
            None
        }
    }

    /// Returns `true` if the exact handle `id` has a component in this column.
    #[must_use]
    pub fn contains(&self, id: EntityId) -> bool {
        self.dense_index(id).is_some()
    }

    /// Looks up the component for `id` in `O(1)`.
    #[must_use]
    pub fn get(&self, id: EntityId) -> Option<&T> {
        let dense_idx = self.dense_index(id)?;
        self.dense_values.get(dense_idx)
    }

    /// Mutably looks up the component for `id` in `O(1)`.
    #[must_use]
    pub fn get_mut(&mut self, id: EntityId) -> Option<&mut T> {
        let dense_idx = self.dense_index(id)?;
        self.dense_values.get_mut(dense_idx)
    }

    /// Inserts or replaces the component for `id` in `O(1)`.
    ///
    /// Returns the previous value if `id` already had an entry.
    pub fn insert(&mut self, id: EntityId, value: T) -> Option<T> {
        debug_assert!(
            id.is_valid(),
            "cannot insert component for invalid EntityId"
        );
        let slot = id.index as usize;
        if slot >= self.sparse.len() {
            self.sparse.resize(slot + 1, None);
        }

        if let Some(existing_raw) = self.sparse[slot] {
            let dense_idx = existing_raw as usize;
            if self.dense_entities[dense_idx] == id {
                return Some(std::mem::replace(&mut self.dense_values[dense_idx], value));
            }
            // Slot held a stale generation; replace it in place.
            self.dense_entities[dense_idx] = id;
            self.dense_values[dense_idx] = value;
            self.sorted_dirty = true;
            return None;
        }

        let new_dense_idx = self.dense_entities.len();
        debug_assert!(u32::try_from(new_dense_idx).is_ok());
        if let Some(&prev) = self.dense_entities.last()
            && id < prev
        {
            self.sorted_dirty = true;
        }
        self.dense_entities.push(id);
        self.dense_values.push(value);
        self.sparse[slot] = Some(new_dense_idx as u32);
        None
    }

    /// Removes the component for `id` in `O(1)` using swap-remove.
    ///
    /// Marks the column dirty when internal dense order may no longer be sorted.
    pub fn remove(&mut self, id: EntityId) -> Option<T> {
        let dense_idx = self.dense_index(id)?;
        let last_idx = self.dense_entities.len() - 1;
        self.sparse[id.index as usize] = None;
        let _removed_entity = self.dense_entities.swap_remove(dense_idx);
        let removed_value = self.dense_values.swap_remove(dense_idx);

        if dense_idx < last_idx {
            let moved_entity = self.dense_entities[dense_idx];
            self.sparse[moved_entity.index as usize] = Some(dense_idx as u32);
            self.sorted_dirty = true;
        }
        Some(removed_value)
    }

    /// Re-sorts dense arrays into canonical ascending [`EntityId`] order if dirty.
    pub fn ensure_sorted(&mut self) {
        if !self.sorted_dirty {
            return;
        }
        let len = self.dense_entities.len();
        if len <= 1 {
            self.sorted_dirty = false;
            return;
        }

        let mut order: Vec<usize> = (0..len).collect();
        order.sort_unstable_by_key(|&i| self.dense_entities[i]);

        let old_entities = std::mem::take(&mut self.dense_entities);
        let mut old_values: Vec<Option<T>> = std::mem::take(&mut self.dense_values)
            .into_iter()
            .map(Some)
            .collect();

        self.dense_entities.reserve(len);
        self.dense_values.reserve(len);
        for (new_pos, old_pos) in order.into_iter().enumerate() {
            let entity = old_entities[old_pos];
            self.dense_entities.push(entity);
            if let Some(val) = old_values[old_pos].take() {
                self.dense_values.push(val);
            }
            self.sparse[entity.index as usize] = Some(new_pos as u32);
        }
        self.sorted_dirty = false;
    }

    /// Computes dense indices ordered by ascending [`EntityId`] without mutating `self`.
    #[must_use]
    pub fn sorted_dense_indices(&self) -> Vec<usize> {
        let mut indices: Vec<usize> = (0..self.dense_entities.len()).collect();
        if self.sorted_dirty {
            indices.sort_unstable_by_key(|&i| self.dense_entities[i]);
        }
        indices
    }

    /// Returns all `(EntityId, &T)` pairs in canonical ascending [`EntityId`] order.
    #[must_use]
    pub fn iter_sorted(&self) -> Vec<(EntityId, &T)> {
        if !self.sorted_dirty {
            return self
                .dense_entities
                .iter()
                .copied()
                .zip(self.dense_values.iter())
                .collect();
        }
        self.sorted_dense_indices()
            .into_iter()
            .map(|i| (self.dense_entities[i], &self.dense_values[i]))
            .collect()
    }

    /// Returns a mutable iterator over `(EntityId, &mut T)` in canonical ascending [`EntityId`] order.
    pub fn iter_sorted_mut(&mut self) -> impl Iterator<Item = (EntityId, &mut T)> {
        self.ensure_sorted();
        self.dense_entities
            .iter()
            .copied()
            .zip(self.dense_values.iter_mut())
    }

    /// Returns all entities stored in this column in canonical ascending [`EntityId`] order.
    #[must_use]
    pub fn entities_sorted(&self) -> Vec<EntityId> {
        if !self.sorted_dirty {
            return self.dense_entities.clone();
        }
        let mut out = self.dense_entities.clone();
        out.sort_unstable();
        out
    }
}

/// Object-safe type-erased interface over [`SparseColumn<T>`].
pub trait AnyColumn: Send + Sync {
    /// Removes the entry for `id` if present.
    fn remove_entity(&mut self, id: EntityId) -> bool;

    /// Returns `true` if `id` is present.
    fn contains(&self, id: EntityId) -> bool;

    /// Returns entry count.
    fn len(&self) -> usize;

    /// Returns `true` if empty.
    fn is_empty(&self) -> bool {
        self.len() == 0
    }

    /// Removes all entries.
    fn clear(&mut self);

    /// Lazily sorts dense arrays into ascending [`EntityId`] order.
    fn ensure_sorted(&mut self);

    /// Returns all stored entities in canonical ascending [`EntityId`] order.
    fn entities_sorted(&self) -> Vec<EntityId>;

    /// Exports all `(EntityId, postcard_bytes)` entries sorted by ascending [`EntityId`].
    fn export_postcard_entries(&self) -> Result<Vec<(EntityId, Vec<u8>)>, EcsError>;

    /// Replaces column contents from canonical snapshot entries.
    fn import_postcard_entries(&mut self, entries: &[(EntityId, Vec<u8>)]) -> Result<(), EcsError>;

    /// Inserts a single component encoded as `postcard` bytes (canonicalizing floats).
    fn insert_postcard(&mut self, id: EntityId, bytes: &[u8]) -> Result<(), EcsError>;

    /// Exports the component for `id` as canonical key-sorted JSON.
    fn get_canonical_json(&self, id: EntityId) -> Result<Option<serde_json::Value>, EcsError>;

    /// Applies a schema-validated JSON patch to the existing component for `id`.
    fn apply_json_patch(
        &mut self,
        id: EntityId,
        patch: &serde_json::Value,
        meta: &ComponentMeta,
    ) -> Result<(), EcsError>;

    /// Returns `&dyn Any` for downcasting to `&SparseColumn<T>`.
    fn as_any(&self) -> &dyn Any;

    /// Returns `&mut dyn Any` for downcasting to `&mut SparseColumn<T>`.
    fn as_any_mut(&mut self) -> &mut dyn Any;
}

impl<T: Component> AnyColumn for SparseColumn<T> {
    fn remove_entity(&mut self, id: EntityId) -> bool {
        self.remove(id).is_some()
    }

    fn contains(&self, id: EntityId) -> bool {
        SparseColumn::contains(self, id)
    }

    fn len(&self) -> usize {
        SparseColumn::len(self)
    }

    fn clear(&mut self) {
        SparseColumn::clear(self);
    }

    fn ensure_sorted(&mut self) {
        SparseColumn::ensure_sorted(self);
    }

    fn entities_sorted(&self) -> Vec<EntityId> {
        SparseColumn::entities_sorted(self)
    }

    fn export_postcard_entries(&self) -> Result<Vec<(EntityId, Vec<u8>)>, EcsError> {
        let mut out = Vec::with_capacity(self.dense_entities.len());
        for (entity, value) in self.iter_sorted() {
            let mut canonical = value.clone();
            canonical.canonicalize();
            let bytes =
                postcard::to_allocvec(&canonical).map_err(|e| EcsError::Postcard(e.to_string()))?;
            out.push((entity, bytes));
        }
        Ok(out)
    }

    fn import_postcard_entries(&mut self, entries: &[(EntityId, Vec<u8>)]) -> Result<(), EcsError> {
        self.clear();
        let mut prev: Option<EntityId> = None;
        for (entity, bytes) in entries {
            if !entity.is_valid() {
                return Err(EcsError::SnapshotCorrupt(
                    "snapshot component entry contains invalid EntityId".to_string(),
                ));
            }
            if let Some(p) = prev
                && *entity <= p
            {
                return Err(EcsError::SnapshotCorrupt(format!(
                    "snapshot column entries not strictly sorted: {p} >= {entity}"
                )));
            }
            prev = Some(*entity);
            let mut value: T = postcard::from_bytes(bytes)
                .map_err(|e| EcsError::SnapshotCorrupt(format!("postcard decode failed: {e}")))?;
            value.canonicalize();
            self.insert(*entity, value);
        }
        self.sorted_dirty = false;
        Ok(())
    }

    fn insert_postcard(&mut self, id: EntityId, bytes: &[u8]) -> Result<(), EcsError> {
        let mut value: T =
            postcard::from_bytes(bytes).map_err(|e| EcsError::Postcard(e.to_string()))?;
        value.canonicalize();
        self.insert(id, value);
        Ok(())
    }

    fn get_canonical_json(&self, id: EntityId) -> Result<Option<serde_json::Value>, EcsError> {
        let Some(value) = self.get(id) else {
            return Ok(None);
        };
        let mut canonical = value.clone();
        canonical.canonicalize();
        let raw = serde_json::to_value(&canonical).map_err(|e| EcsError::Json(e.to_string()))?;
        Ok(Some(crate::schema::canonicalize_json(&raw)))
    }

    fn apply_json_patch(
        &mut self,
        id: EntityId,
        patch: &serde_json::Value,
        meta: &ComponentMeta,
    ) -> Result<(), EcsError> {
        let Some(current) = self.get(id) else {
            return Err(EcsError::InvalidPatch(format!(
                "entity {id} does not have component `{}`",
                meta.canonical_name
            )));
        };
        let current_json =
            serde_json::to_value(current).map_err(|e| EcsError::Json(e.to_string()))?;
        let merged = crate::schema::merge_and_validate_patch(
            &current_json,
            patch,
            &meta.json_schema,
            meta.canonical_name,
        )?;
        let mut updated: T = serde_json::from_value(merged)
            .map_err(|e| EcsError::InvalidPatch(format!("failed to apply patch: {e}")))?;
        updated.canonicalize();
        self.insert(id, updated);
        Ok(())
    }

    fn as_any(&self) -> &dyn Any {
        self
    }

    fn as_any_mut(&mut self) -> &mut dyn Any {
        self
    }
}
