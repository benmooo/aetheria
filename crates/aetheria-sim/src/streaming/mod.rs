//! Deterministic world-space chunk streaming for open or bounded worlds.
//!
//! The subsystem is purely coordinate- and data-driven: no wall clock, no hash
//! map iteration order, and no floating-point priority hashing. Chunk ownership
//! is keyed by [`ChunkCoord`] and entities by [`EntityId`], both stored in
//! `BTreeMap`s so every report and snapshot is canonically ordered.

mod chunk;
mod error;
mod region;
mod streamer;

pub use chunk::{SceneChunk, StreamerStats, StreamingStep};
pub use error::StreamingError;
pub use region::{
    ChunkCoord, ChunkGridBounds, MAX_LOADED_CHUNKS, MAX_STREAM_RADIUS_CHUNKS, WorldBounds,
    WorldStreamingRegion,
};
pub use streamer::ChunkStreamer;
