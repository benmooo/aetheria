use aetheria_math::Vec2;
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use super::StreamingError;

/// Maximum supported load or unload radius, in chunks.
pub const MAX_STREAM_RADIUS_CHUNKS: u32 = 2048;
/// Maximum supported number of simultaneously loaded chunks.
pub const MAX_LOADED_CHUNKS: usize = 65_536;

/// Integer coordinate of a square chunk in the streaming grid.
#[derive(
    Copy,
    Clone,
    Debug,
    Default,
    Eq,
    PartialEq,
    Ord,
    PartialOrd,
    Hash,
    Serialize,
    Deserialize,
    JsonSchema,
)]
pub struct ChunkCoord {
    /// Chunk column (`+X` East).
    pub x: i32,
    /// Chunk row (`+Y` South).
    pub y: i32,
}

impl ChunkCoord {
    /// Constructs a chunk coordinate from `(x, y)`.
    #[must_use]
    pub const fn new(x: i32, y: i32) -> Self {
        Self { x, y }
    }

    /// Chebyshev (square-ring) distance in chunks.
    ///
    /// This is the exact integer distance used for load/unload radii and
    /// priority ordering: `max(|dx|, |dy|)`.
    #[must_use]
    pub fn chebyshev_distance(self, other: Self) -> u64 {
        let dx = (i64::from(self.x) - i64::from(other.x)).unsigned_abs();
        let dy = (i64::from(self.y) - i64::from(other.y)).unsigned_abs();
        dx.max(dy)
    }
}

/// Axis-aligned world-space rectangle of a chunk, half-open `[min, max)`.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct WorldBounds {
    /// Minimum corner (inclusive).
    pub min: Vec2,
    /// Maximum corner (exclusive).
    pub max: Vec2,
}

impl WorldBounds {
    /// Returns `true` when `position` lies inside `[min, max)`.
    #[must_use]
    pub fn contains(&self, position: Vec2) -> bool {
        position.x >= self.min.x
            && position.x < self.max.x
            && position.y >= self.min.y
            && position.y < self.max.y
    }
}

/// Inclusive chunk-grid extent used to bound a finite world.
#[derive(Copy, Clone, Debug, Eq, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct ChunkGridBounds {
    /// Minimum inclusive chunk coordinate.
    pub min: ChunkCoord,
    /// Maximum inclusive chunk coordinate.
    pub max: ChunkCoord,
}

impl ChunkGridBounds {
    /// Constructs bounded chunk extents, validating `min <= max` per axis.
    pub fn new(min: ChunkCoord, max: ChunkCoord) -> Result<Self, StreamingError> {
        if min.x > max.x || min.y > max.y {
            return Err(StreamingError::InvalidGridBounds);
        }
        Ok(Self { min, max })
    }

    /// Returns `true` when `coord` lies within the inclusive extent.
    #[must_use]
    pub fn contains(&self, coord: ChunkCoord) -> bool {
        coord.x >= self.min.x
            && coord.x <= self.max.x
            && coord.y >= self.min.y
            && coord.y <= self.max.y
    }
}

/// Immutable configuration of the world streaming grid.
///
/// Chunk `(0, 0)` has its minimum corner at `origin`. Chunk coordinates are
/// derived with `floor((position - origin) / chunk_size)`.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct WorldStreamingRegion {
    chunk_size: f32,
    origin: Vec2,
    load_radius: u32,
    unload_radius: u32,
    max_loaded_chunks: usize,
    grid_bounds: Option<ChunkGridBounds>,
}

impl WorldStreamingRegion {
    /// Validates and creates a streaming region.
    ///
    /// `unload_radius` must be strictly greater than `load_radius` to provide
    /// hysteresis between load and unload rings.
    pub fn new(
        chunk_size: f32,
        origin: Vec2,
        load_radius: u32,
        unload_radius: u32,
        max_loaded_chunks: usize,
    ) -> Result<Self, StreamingError> {
        if !chunk_size.is_finite() || chunk_size <= 0.0 {
            return Err(StreamingError::InvalidChunkSize);
        }
        if !origin.x.is_finite() || !origin.y.is_finite() {
            return Err(StreamingError::InvalidOrigin);
        }
        if unload_radius <= load_radius {
            return Err(StreamingError::InvalidRadii {
                load_radius,
                unload_radius,
            });
        }
        if unload_radius > MAX_STREAM_RADIUS_CHUNKS {
            return Err(StreamingError::RadiusTooLarge {
                load_radius,
                unload_radius,
            });
        }
        if max_loaded_chunks == 0 || max_loaded_chunks > MAX_LOADED_CHUNKS {
            return Err(StreamingError::InvalidMaxLoadedChunks);
        }
        Ok(Self {
            chunk_size,
            origin,
            load_radius,
            unload_radius,
            max_loaded_chunks,
            grid_bounds: None,
        })
    }

    /// Restricts streaming to the inclusive chunk extent `[min, max]`.
    pub fn with_grid_bounds(
        mut self,
        min: ChunkCoord,
        max: ChunkCoord,
    ) -> Result<Self, StreamingError> {
        self.grid_bounds = Some(ChunkGridBounds::new(min, max)?);
        Ok(self)
    }

    /// Chunk edge length in world units.
    #[must_use]
    pub const fn chunk_size(&self) -> f32 {
        self.chunk_size
    }

    /// World-space lower-left corner of chunk `(0, 0)`.
    #[must_use]
    pub const fn origin(&self) -> Vec2 {
        self.origin
    }

    /// Radius, in chunks, kept loaded around the streaming center.
    #[must_use]
    pub const fn load_radius(&self) -> u32 {
        self.load_radius
    }

    /// Radius, in chunks, beyond which loaded chunks are unloaded.
    #[must_use]
    pub const fn unload_radius(&self) -> u32 {
        self.unload_radius
    }

    /// Hard cap on simultaneously loaded chunks.
    #[must_use]
    pub const fn max_loaded_chunks(&self) -> usize {
        self.max_loaded_chunks
    }

    /// Optional finite-world chunk extent.
    #[must_use]
    pub const fn grid_bounds(&self) -> Option<ChunkGridBounds> {
        self.grid_bounds
    }

    /// Returns `true` when `coord` is permitted by the optional grid extent.
    #[must_use]
    pub fn in_bounds(&self, coord: ChunkCoord) -> bool {
        self.grid_bounds.is_none_or(|bounds| bounds.contains(coord))
    }

    /// Computes the chunk containing `position`.
    pub fn chunk_coord_for_position(&self, position: Vec2) -> Result<ChunkCoord, StreamingError> {
        if !position.x.is_finite() || !position.y.is_finite() {
            return Err(StreamingError::NonFinitePosition);
        }
        let size = f64::from(self.chunk_size);
        let fx = ((f64::from(position.x) - f64::from(self.origin.x)) / size).floor();
        let fy = ((f64::from(position.y) - f64::from(self.origin.y)) / size).floor();
        if fx < f64::from(i32::MIN)
            || fx > f64::from(i32::MAX)
            || fy < f64::from(i32::MIN)
            || fy > f64::from(i32::MAX)
        {
            return Err(StreamingError::CoordinateOverflow);
        }
        Ok(ChunkCoord::new(fx as i32, fy as i32))
    }

    /// World-space half-open bounds `[min, max)` of `coord`.
    #[must_use]
    pub fn chunk_bounds(&self, coord: ChunkCoord) -> WorldBounds {
        let size = f64::from(self.chunk_size);
        let min_x = f64::from(self.origin.x) + f64::from(coord.x) * size;
        let min_y = f64::from(self.origin.y) + f64::from(coord.y) * size;
        WorldBounds {
            min: Vec2::new(min_x as f32, min_y as f32),
            max: Vec2::new((min_x + size) as f32, (min_y + size) as f32),
        }
    }
}
