//! Packed `EntityId(index, gen)` handles and deterministic min-index allocator.

use crate::error::EcsError;
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use std::cmp::Reverse;
use std::collections::BinaryHeap;
use std::fmt;

/// Default maximum number of entity slots in Horizon 1 (ADR-0007 §2).
pub const DEFAULT_ENTITY_CAP: u32 = 65_536;

/// Packed generation-checked entity handle.
///
/// Canonical sort order is lexicographical `(index, gen)` ascending.
/// A `gen` of `0` is reserved as the invalid/sentinel handle.
#[repr(C)]
#[derive(
    Copy, Clone, Eq, PartialEq, Ord, PartialOrd, Hash, Debug, Serialize, Deserialize, JsonSchema,
)]
pub struct EntityId {
    /// Slot index into sparse arrays.
    pub index: u32,
    /// Generation counter; `0` is reserved as `INVALID`.
    #[serde(rename = "gen")]
    pub r#gen: u32,
}

impl EntityId {
    /// Canonical invalid/sentinel handle (`gen == 0`).
    pub const INVALID: Self = Self {
        index: u32::MAX,
        r#gen: 0,
    };

    /// Constructs a new [`EntityId`].
    #[must_use]
    pub const fn new(index: u32, generation: u32) -> Self {
        Self {
            index,
            r#gen: generation,
        }
    }

    /// Returns `true` when this handle is non-sentinel (`gen != 0`).
    #[must_use]
    pub const fn is_valid(self) -> bool {
        self.r#gen != 0
    }

    /// Formats this handle in short index-only form (`"e<index>"`).
    #[must_use]
    pub fn short_label(self) -> String {
        format!("e{}", self.index)
    }

    /// Formats this handle with explicit generation (`"e<index>@<gen>"`).
    #[must_use]
    pub fn versioned_label(self) -> String {
        format!("e{}@{}", self.index, self.r#gen)
    }
}

impl fmt::Display for EntityId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "e{}@{}", self.index, self.r#gen)
    }
}

/// Canonical serializable state of [`EntityAllocator`].
///
/// Strictly `postcard`-compatible (flat struct, no `flatten` or untagged enums).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct EntityAllocatorState {
    /// Maximum number of entity slots.
    pub entity_cap: u32,
    /// Generation counter for every allocated slot (`0` never issued).
    pub generations: Vec<u32>,
    /// Whether each slot is currently alive (active in queries).
    pub alive: Vec<bool>,
    /// Free slot indices sorted strictly ascending for canonical encoding.
    pub free_list_sorted: Vec<u32>,
}

/// Deterministic min-index recycling entity slot allocator.
///
/// - Freed slots are pushed into a min-heap (`BinaryHeap<Reverse<u32>>`) so
///   the lowest available index is always reused first.
/// - Slots whose generation reaches `u32::MAX` are permanently retired on
///   despawn rather than wrapping and aliasing stale handles.
#[derive(Clone, Debug)]
pub struct EntityAllocator {
    entity_cap: u32,
    generations: Vec<u32>,
    alive: Vec<bool>,
    free_list: BinaryHeap<Reverse<u32>>,
    live_count: u32,
}

impl Default for EntityAllocator {
    fn default() -> Self {
        Self::new(DEFAULT_ENTITY_CAP)
    }
}

impl EntityAllocator {
    /// Creates an allocator with the given maximum slot cap.
    #[must_use]
    pub fn new(entity_cap: u32) -> Self {
        Self {
            entity_cap,
            generations: Vec::new(),
            alive: Vec::new(),
            free_list: BinaryHeap::new(),
            live_count: 0,
        }
    }

    /// Configured maximum number of entity slots.
    #[must_use]
    pub const fn entity_cap(&self) -> u32 {
        self.entity_cap
    }

    /// Current number of live entities.
    #[must_use]
    pub const fn live_count(&self) -> u32 {
        self.live_count
    }

    /// Total number of slots ever allocated (including freed and retired slots).
    #[must_use]
    pub fn slot_count(&self) -> usize {
        self.generations.len()
    }

    /// Number of permanently retired slots (generation reached `u32::MAX` and despawned).
    #[must_use]
    pub fn retired_count(&self) -> usize {
        self.generations
            .iter()
            .zip(self.alive.iter())
            .filter(|&(&generation, &is_alive)| generation == u32::MAX && !is_alive)
            .count()
    }

    /// Allocates and immediately activates the lowest-index available entity slot.
    pub fn spawn(&mut self) -> Result<EntityId, EcsError> {
        let id = self.allocate_slot(true)?;
        Ok(id)
    }

    /// Reserves an entity slot from the deterministic min-heap without marking it alive yet.
    ///
    /// Used by deferred [`crate::CommandBuffer`] so follow-up component attachments
    /// in the same phase share the final [`EntityId`].
    pub fn reserve(&mut self) -> Result<EntityId, EcsError> {
        self.allocate_slot(false)
    }

    /// Activates a previously reserved entity handle.
    pub fn activate(&mut self, id: EntityId) -> Result<(), EcsError> {
        if !id.is_valid() {
            return Err(EcsError::EntityNotAlive(id));
        }
        let idx = id.index as usize;
        if self.generations.get(idx).copied() != Some(id.r#gen) {
            return Err(EcsError::EntityNotAlive(id));
        }
        if !self.alive[idx] {
            self.alive[idx] = true;
            self.live_count = self.live_count.saturating_add(1);
        }
        Ok(())
    }

    fn allocate_slot(&mut self, mark_alive: bool) -> Result<EntityId, EcsError> {
        if let Some(Reverse(index)) = self.free_list.pop() {
            let idx = index as usize;
            let generation = self.generations[idx];
            debug_assert!(generation != 0);
            debug_assert!(!self.alive[idx]);
            if mark_alive {
                self.alive[idx] = true;
                self.live_count = self.live_count.saturating_add(1);
            }
            return Ok(EntityId::new(index, generation));
        }

        if self.generations.len() >= self.entity_cap as usize {
            return Err(EcsError::EntityCapReached {
                cap: self.entity_cap,
            });
        }

        let index =
            u32::try_from(self.generations.len()).map_err(|_| EcsError::EntityCapReached {
                cap: self.entity_cap,
            })?;
        self.generations.push(1);
        self.alive.push(mark_alive);
        if mark_alive {
            self.live_count = self.live_count.saturating_add(1);
        }
        Ok(EntityId::new(index, 1))
    }

    /// Returns `true` if `id` refers to a currently alive entity matching its slot generation.
    #[must_use]
    pub fn is_alive(&self, id: EntityId) -> bool {
        id.is_valid()
            && self.generations.get(id.index as usize).copied() == Some(id.r#gen)
            && self.alive.get(id.index as usize).copied().unwrap_or(false)
    }

    /// Returns `true` if `id` matches the current generation of an allocated slot
    /// (whether live or reserved).
    #[must_use]
    pub fn is_current_generation(&self, id: EntityId) -> bool {
        id.is_valid() && self.generations.get(id.index as usize).copied() == Some(id.r#gen)
    }

    /// Despawns `id`, increments its slot generation, and recycles its index unless retired.
    pub fn despawn(&mut self, id: EntityId) -> Result<(), EcsError> {
        if !self.is_alive(id) {
            return Err(EcsError::EntityNotAlive(id));
        }
        let idx = id.index as usize;
        self.alive[idx] = false;
        self.live_count = self.live_count.saturating_sub(1);

        if self.generations[idx] < u32::MAX {
            self.generations[idx] += 1;
            self.free_list.push(Reverse(id.index));
        }
        // When generations[idx] == u32::MAX the slot is permanently retired
        // and intentionally omitted from `free_list`.
        Ok(())
    }

    /// Returns all currently alive entities in canonical ascending [`EntityId`] order.
    #[must_use]
    pub fn alive_entities(&self) -> Vec<EntityId> {
        let mut out = Vec::with_capacity(self.live_count as usize);
        for (idx, (&generation, &is_alive)) in
            self.generations.iter().zip(self.alive.iter()).enumerate()
        {
            if is_alive
                && generation != 0
                && let Ok(index) = u32::try_from(idx)
            {
                out.push(EntityId::new(index, generation));
            }
        }
        out
    }

    /// Exports canonical snapshot state with a strictly sorted free list.
    #[must_use]
    pub fn to_state(&self) -> EntityAllocatorState {
        let mut free_list_sorted: Vec<u32> = self.free_list.iter().map(|r| r.0).collect();
        free_list_sorted.sort_unstable();
        EntityAllocatorState {
            entity_cap: self.entity_cap,
            generations: self.generations.clone(),
            alive: self.alive.clone(),
            free_list_sorted,
        }
    }

    /// Restores allocator state from a validated snapshot, returning `Err` on inconsistency.
    pub fn from_state(state: &EntityAllocatorState) -> Result<Self, EcsError> {
        if state.generations.len() != state.alive.len() {
            return Err(EcsError::SnapshotCorrupt(
                "allocator generations/alive length mismatch".to_string(),
            ));
        }
        if state.generations.len() > state.entity_cap as usize {
            return Err(EcsError::SnapshotCorrupt(
                "allocator slot count exceeds entity_cap".to_string(),
            ));
        }

        let mut free_list = BinaryHeap::with_capacity(state.free_list_sorted.len());
        let mut prev: Option<u32> = None;
        for &idx in &state.free_list_sorted {
            if let Some(p) = prev
                && idx <= p
            {
                return Err(EcsError::SnapshotCorrupt(
                    "allocator free_list is not strictly sorted unique".to_string(),
                ));
            }
            prev = Some(idx);
            let Some(&is_alive) = state.alive.get(idx as usize) else {
                return Err(EcsError::SnapshotCorrupt(format!(
                    "allocator free_list index {idx} out of bounds"
                )));
            };
            if is_alive {
                return Err(EcsError::SnapshotCorrupt(format!(
                    "allocator free_list index {idx} marked alive"
                )));
            }
            let generation = state.generations[idx as usize];
            if generation == 0 || generation == u32::MAX {
                return Err(EcsError::SnapshotCorrupt(format!(
                    "allocator free_list index {idx} has invalid generation {generation}"
                )));
            }
            free_list.push(Reverse(idx));
        }

        let live_count = state.alive.iter().filter(|&&a| a).count();
        let live_count = u32::try_from(live_count).map_err(|_| {
            EcsError::SnapshotCorrupt("allocator live_count overflows u32".to_string())
        })?;

        Ok(Self {
            entity_cap: state.entity_cap,
            generations: state.generations.clone(),
            alive: state.alive.clone(),
            free_list,
            live_count,
        })
    }

    /// Test helper to force a slot's generation so overflow retirement can be verified cleanly.
    #[cfg(test)]
    pub(crate) fn set_generation_for_test(&mut self, index: u32, generation: u32) {
        self.generations[index as usize] = generation;
    }
}
