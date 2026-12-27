use std::collections::BTreeMap;

use aetheria_ecs::EntityId;
use aetheria_math::Vec2;

use super::{
    ChunkCoord, SceneChunk, StreamerStats, StreamingError, StreamingStep, WorldStreamingRegion,
};

/// Deterministic chunk streamer with hysteresis and entity ownership tracking.
///
/// Policy for [`Self::stream_around`]:
/// 1. Unload resident chunks outside `unload_radius` (or outside grid bounds).
/// 2. Retain every remaining resident chunk even if it lies outside
///    `load_radius`, providing load/unload hysteresis.
/// 3. Load missing chunks inside `load_radius` in `(chebyshev_distance, coord)`
///    order until `max_loaded_chunks` is reached. Existing residents are never
///    evicted to make room.
///
/// Unloading removes the [`SceneChunk`] record but preserves entity ownership,
/// so reloading the chunk restores its tracked entity list.
#[derive(Clone, Debug)]
pub struct ChunkStreamer {
    region: WorldStreamingRegion,
    center: Vec2,
    loaded: BTreeMap<ChunkCoord, SceneChunk>,
    entity_chunks: BTreeMap<EntityId, ChunkCoord>,
    stats: StreamerStats,
    next_generation: u64,
}

impl ChunkStreamer {
    /// Creates an empty streamer centered at the region origin.
    #[must_use]
    pub fn new(region: WorldStreamingRegion) -> Self {
        let center = region.origin();
        Self {
            region,
            center,
            loaded: BTreeMap::new(),
            entity_chunks: BTreeMap::new(),
            stats: StreamerStats::default(),
            next_generation: 1,
        }
    }

    /// Immutable region configuration.
    #[must_use]
    pub const fn region(&self) -> &WorldStreamingRegion {
        &self.region
    }

    /// Most recent requested world-space center.
    #[must_use]
    pub const fn center(&self) -> Vec2 {
        self.center
    }

    /// Cumulative counters.
    #[must_use]
    pub const fn stats(&self) -> StreamerStats {
        self.stats
    }

    /// Number of resident chunks.
    #[must_use]
    pub fn active_count(&self) -> usize {
        self.loaded.len()
    }

    /// Resident chunk coordinates in canonical ascending order.
    #[must_use]
    pub fn loaded_coords(&self) -> Vec<ChunkCoord> {
        self.loaded.keys().copied().collect()
    }

    /// Resident chunks in canonical ascending coordinate order.
    pub fn loaded_chunks(&self) -> impl Iterator<Item = &SceneChunk> {
        self.loaded.values()
    }

    /// Returns the resident chunk for `coord`, if loaded.
    #[must_use]
    pub fn chunk(&self, coord: ChunkCoord) -> Option<&SceneChunk> {
        self.loaded.get(&coord)
    }

    /// Returns `true` when `coord` is resident.
    #[must_use]
    pub fn is_loaded(&self, coord: ChunkCoord) -> bool {
        self.loaded.contains_key(&coord)
    }

    /// Returns the tracked ownership chunk for `entity`.
    #[must_use]
    pub fn entity_chunk(&self, entity: EntityId) -> Option<ChunkCoord> {
        self.entity_chunks.get(&entity).copied()
    }

    /// Returns sorted resident entity handles for `coord`, or `None` if unloaded.
    #[must_use]
    pub fn entities_in_chunk(&self, coord: ChunkCoord) -> Option<&[EntityId]> {
        self.loaded
            .get(&coord)
            .map(|chunk| chunk.entities.as_slice())
    }

    /// Registers a new entity at `position` and returns its chunk coordinate.
    pub fn register_entity(
        &mut self,
        entity: EntityId,
        position: Vec2,
    ) -> Result<ChunkCoord, StreamingError> {
        if !entity.is_valid() {
            return Err(StreamingError::InvalidEntity);
        }
        if self.entity_chunks.contains_key(&entity) {
            return Err(StreamingError::EntityAlreadyTracked(entity));
        }
        let coord = self.region.chunk_coord_for_position(position)?;
        self.entity_chunks.insert(entity, coord);
        if let Some(chunk) = self.loaded.get_mut(&coord) {
            chunk.insert_entity(entity);
        }
        self.stats.entity_registrations = self.stats.entity_registrations.saturating_add(1);
        Ok(coord)
    }

    /// Tracks an entity at `position`, registering it if new.
    ///
    /// Returns `Some(previous_coord)` when an existing entity changed chunk,
    /// and `None` when it was newly registered or stayed in the same chunk.
    pub fn track_entity(
        &mut self,
        entity: EntityId,
        position: Vec2,
    ) -> Result<Option<ChunkCoord>, StreamingError> {
        if !entity.is_valid() {
            return Err(StreamingError::InvalidEntity);
        }
        let coord = self.region.chunk_coord_for_position(position)?;
        match self.entity_chunks.get(&entity).copied() {
            None => {
                self.entity_chunks.insert(entity, coord);
                if let Some(chunk) = self.loaded.get_mut(&coord) {
                    chunk.insert_entity(entity);
                }
                self.stats.entity_registrations = self.stats.entity_registrations.saturating_add(1);
                Ok(None)
            }
            Some(previous) if previous == coord => Ok(None),
            Some(previous) => {
                self.relocate_entity(entity, previous, coord);
                Ok(Some(previous))
            }
        }
    }

    /// Moves an already tracked entity to `position` and returns its chunk.
    pub fn update_entity_position(
        &mut self,
        entity: EntityId,
        position: Vec2,
    ) -> Result<ChunkCoord, StreamingError> {
        if !entity.is_valid() {
            return Err(StreamingError::InvalidEntity);
        }
        let Some(previous) = self.entity_chunks.get(&entity).copied() else {
            return Err(StreamingError::EntityNotTracked(entity));
        };
        let coord = self.region.chunk_coord_for_position(position)?;
        if coord != previous {
            self.relocate_entity(entity, previous, coord);
        }
        Ok(coord)
    }

    /// Removes an entity from ownership tracking and its resident chunk.
    ///
    /// Returns the chunk that owned the entity before removal.
    pub fn remove_entity(&mut self, entity: EntityId) -> Result<ChunkCoord, StreamingError> {
        if !entity.is_valid() {
            return Err(StreamingError::InvalidEntity);
        }
        let Some(coord) = self.entity_chunks.remove(&entity) else {
            return Err(StreamingError::EntityNotTracked(entity));
        };
        if let Some(chunk) = self.loaded.get_mut(&coord) {
            chunk.remove_entity(entity);
        }
        self.stats.entity_removals = self.stats.entity_removals.saturating_add(1);
        Ok(coord)
    }

    /// Updates the streaming center, unloading stale chunks and loading missing
    /// chunks according to the region policy.
    pub fn stream_around(&mut self, center: Vec2) -> Result<StreamingStep, StreamingError> {
        if !center.x.is_finite() || !center.y.is_finite() {
            return Err(StreamingError::NonFinitePosition);
        }
        let center_coord = self.region.chunk_coord_for_position(center)?;
        self.center = center;
        self.stats.stream_requests = self.stats.stream_requests.saturating_add(1);

        let unload_radius = u64::from(self.region.unload_radius());
        let to_unload: Vec<ChunkCoord> = self
            .loaded
            .keys()
            .copied()
            .filter(|coord| {
                !self.region.in_bounds(*coord)
                    || coord.chebyshev_distance(center_coord) > unload_radius
            })
            .collect();
        let mut unloaded = Vec::new();
        for coord in to_unload {
            if self.loaded.remove(&coord).is_some() {
                unloaded.push(coord);
                self.stats.unloads = self.stats.unloads.saturating_add(1);
            }
        }

        let retained_count = self.loaded.len();
        let mut loaded = Vec::new();
        let mut remaining = self
            .region
            .max_loaded_chunks()
            .saturating_sub(retained_count);
        if remaining > 0 {
            'rings: for distance in 0..=self.region.load_radius() {
                for coord in ring_coords(center_coord, distance) {
                    if remaining == 0 {
                        break 'rings;
                    }
                    if !self.region.in_bounds(coord) || self.loaded.contains_key(&coord) {
                        continue;
                    }
                    self.load_chunk(coord);
                    loaded.push(coord);
                    remaining -= 1;
                }
            }
        }

        self.stats.retained_total = self
            .stats
            .retained_total
            .saturating_add(retained_count as u64);
        self.stats.peak_active_chunks = self.stats.peak_active_chunks.max(self.loaded.len());
        loaded.sort_unstable();
        unloaded.sort_unstable();
        Ok(StreamingStep {
            center_coord,
            loaded,
            unloaded,
            retained_count,
            active_count: self.loaded.len(),
        })
    }

    fn relocate_entity(&mut self, entity: EntityId, from: ChunkCoord, to: ChunkCoord) {
        if let Some(chunk) = self.loaded.get_mut(&from) {
            chunk.remove_entity(entity);
        }
        if let Some(chunk) = self.loaded.get_mut(&to) {
            chunk.insert_entity(entity);
        }
        self.entity_chunks.insert(entity, to);
        self.stats.entity_moves = self.stats.entity_moves.saturating_add(1);
    }

    fn load_chunk(&mut self, coord: ChunkCoord) {
        let generation = self.next_generation;
        self.next_generation = self.next_generation.saturating_add(1);
        let bounds = self.region.chunk_bounds(coord);
        let mut chunk = SceneChunk::new(coord, bounds, generation);
        for (entity, owned) in &self.entity_chunks {
            if *owned == coord {
                chunk.insert_entity(*entity);
            }
        }
        self.loaded.insert(coord, chunk);
        self.stats.loads = self.stats.loads.saturating_add(1);
    }
}

/// Coordinates at exact Chebyshev distance `distance` from `center`, sorted
/// lexicographically and filtered to the representable `i32` grid.
fn ring_coords(center: ChunkCoord, distance: u32) -> Vec<ChunkCoord> {
    let cx = i64::from(center.x);
    let cy = i64::from(center.y);
    let d = i64::from(distance);
    let mut raw = Vec::with_capacity((8 * distance) as usize);
    for dx in -d..=d {
        raw.push((cx + dx, cy - d));
        if d > 0 {
            raw.push((cx + dx, cy + d));
        }
    }
    for dy in (-d + 1)..d {
        raw.push((cx - d, cy + dy));
        raw.push((cx + d, cy + dy));
    }
    raw.sort_unstable();
    raw.dedup();
    raw.into_iter()
        .filter_map(|(x, y)| {
            Some(ChunkCoord::new(
                i32::try_from(x).ok()?,
                i32::try_from(y).ok()?,
            ))
        })
        .collect()
}
