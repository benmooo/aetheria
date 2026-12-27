use aetheria_ecs::EntityId;
use thiserror::Error;

#[derive(Clone, Debug, Eq, PartialEq, Error)]
pub enum StreamingError {
    /// Chunk size was zero, negative, or non-finite.
    #[error("chunk size must be finite and positive")]
    InvalidChunkSize,
    /// Region origin contained a non-finite component.
    #[error("region origin must be finite")]
    InvalidOrigin,
    /// Unload radius must be strictly greater than load radius.
    #[error("unload radius {unload_radius} must exceed load radius {load_radius}")]
    InvalidRadii {
        /// Requested load radius.
        load_radius: u32,
        /// Requested unload radius.
        unload_radius: u32,
    },
    /// A configured radius exceeds [`MAX_STREAM_RADIUS_CHUNKS`].
    #[error("streaming radii load={load_radius} unload={unload_radius} exceed support limit")]
    RadiusTooLarge {
        /// Requested load radius.
        load_radius: u32,
        /// Requested unload radius.
        unload_radius: u32,
    },
    /// Loaded chunk cap was zero or above [`MAX_LOADED_CHUNKS`].
    #[error("max loaded chunks must be in 1..=MAX_LOADED_CHUNKS")]
    InvalidMaxLoadedChunks,
    /// Grid bounds had `min > max` on an axis.
    #[error("invalid chunk grid bounds")]
    InvalidGridBounds,
    /// A world position or center was NaN or infinite.
    #[error("position must be finite")]
    NonFinitePosition,
    /// Derived chunk coordinate exceeded `i32` range.
    #[error("chunk coordinate overflow")]
    CoordinateOverflow,
    /// Entity handle was the invalid sentinel.
    #[error("invalid entity handle")]
    InvalidEntity,
    /// Entity was already registered with the streamer.
    #[error("entity {0} is already tracked")]
    EntityAlreadyTracked(EntityId),
    /// Entity was not registered with the streamer.
    #[error("entity {0} is not tracked")]
    EntityNotTracked(EntityId),
}
