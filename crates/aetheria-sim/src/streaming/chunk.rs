use aetheria_ecs::EntityId;
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use super::{ChunkCoord, WorldBounds};

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct SceneChunk {
    /// Chunk grid coordinate.
    pub coord: ChunkCoord,
    /// World-space bounds of the chunk.
    pub bounds: WorldBounds,
    /// Owned entity handles, sorted ascending by canonical [`EntityId`] order.
    pub entities: Vec<EntityId>,
    /// Monotonic load generation assigned by the streamer.
    pub generation: u64,
}

impl SceneChunk {
    /// Creates an empty chunk with the given coordinate, bounds, and generation.
    #[must_use]
    pub fn new(coord: ChunkCoord, bounds: WorldBounds, generation: u64) -> Self {
        Self {
            coord,
            bounds,
            entities: Vec::new(),
            generation,
        }
    }

    /// Inserts an entity, preserving sorted order. Returns `true` if newly added.
    pub fn insert_entity(&mut self, entity: EntityId) -> bool {
        match self.entities.binary_search(&entity) {
            Ok(_) => false,
            Err(index) => {
                self.entities.insert(index, entity);
                true
            }
        }
    }

    /// Removes an entity. Returns `true` if it was present.
    pub fn remove_entity(&mut self, entity: EntityId) -> bool {
        match self.entities.binary_search(&entity) {
            Ok(index) => {
                self.entities.remove(index);
                true
            }
            Err(_) => false,
        }
    }

    /// Returns `true` when `entity` is owned by this chunk.
    #[must_use]
    pub fn contains_entity(&self, entity: EntityId) -> bool {
        self.entities.binary_search(&entity).is_ok()
    }
}

/// Result of one streaming update around a world-space center.
#[derive(Clone, Debug, Default, Eq, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct StreamingStep {
    /// Chunk containing the requested center.
    pub center_coord: ChunkCoord,
    /// Chunks newly loaded this step, sorted by coordinate.
    pub loaded: Vec<ChunkCoord>,
    /// Chunks unloaded this step, sorted by coordinate.
    pub unloaded: Vec<ChunkCoord>,
    /// Already-loaded chunks retained after the unload pass.
    pub retained_count: usize,
    /// Total resident chunks after the load pass.
    pub active_count: usize,
}

/// Cumulative deterministic counters for a [`ChunkStreamer`].
#[derive(Copy, Clone, Debug, Default, Eq, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct StreamerStats {
    /// Number of `stream_around` calls.
    pub stream_requests: u64,
    /// Total chunks loaded.
    pub loads: u64,
    /// Total chunks unloaded.
    pub unloads: u64,
    /// Entity ownership moves between distinct chunks.
    pub entity_moves: u64,
    /// Entities registered for the first time.
    pub entity_registrations: u64,
    /// Entities removed from ownership tracking.
    pub entity_removals: u64,
    /// Sum of retained chunk counts across streaming steps.
    pub retained_total: u64,
    /// Highest resident chunk count observed.
    pub peak_active_chunks: usize,
}
