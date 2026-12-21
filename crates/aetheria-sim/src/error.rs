//! Error types and stable error codes for `aetheria-sim`.

use aetheria_ecs::EcsError;
use aetheria_math::Tick;
use aetheria_physics::PhysicsError;
use thiserror::Error;

/// Errors returned by simulation snapshots, rewinding, diffing, and replay verification.
#[derive(Clone, Debug, Eq, PartialEq, Error)]
pub enum SimError {
    /// Requested tick is older than the oldest checkpoint retained in the ring buffer.
    #[error("checkpoint evicted for tick {target} (oldest retained tick is {oldest:?})")]
    CheckpointEvicted {
        /// Target tick requested by the caller.
        target: Tick,
        /// Oldest tick currently available in the ring buffer (`None` if empty).
        oldest: Option<Tick>,
    },
    /// Requested tick is not retained directly in the ring buffer.
    #[error("checkpoint not found for tick {0}")]
    CheckpointNotFound(Tick),
    /// Attempting to rewind into the future past the current simulation tick.
    #[error("cannot rewind forward from tick {current} to tick {target}")]
    CannotRewindForward {
        /// Current simulation tick.
        current: Tick,
        /// Requested target tick.
        target: Tick,
    },
    /// Underlying ECS operation failed.
    #[error("ecs error: {0}")]
    Ecs(String),
    /// Underlying physics operation failed.
    #[error("physics error: {0}")]
    Physics(String),
    /// Snapshot serialization or deserialization failed.
    #[error("snapshot error: {0}")]
    Snapshot(String),
    /// Replay JSON could not be parsed or serialized.
    #[error("invalid replay log: {0}")]
    InvalidReplay(String),
    /// Replay hash diverged from expected checkpoint digest.
    #[error("replay hash mismatch at tick {tick}: expected {expected}, got {actual}")]
    HashMismatch {
        /// Earliest diverging tick.
        tick: Tick,
        /// Expected lowercase hex digest.
        expected: String,
        /// Actual lowercase hex digest.
        actual: String,
    },
}

impl SimError {
    /// Stable machine-readable error code aligned with `docs/specs/protocol-and-cli.md`.
    #[must_use]
    pub const fn code(&self) -> &'static str {
        match self {
            Self::CheckpointEvicted { .. } => "ERR_CHECKPOINT_EVICTED",
            Self::CheckpointNotFound(_) => "ERR_CHECKPOINT_NOT_FOUND",
            Self::CannotRewindForward { .. } => "ERR_INVALID_ARGS",
            Self::Ecs(_) => "ERR_ECS",
            Self::Physics(_) => "ERR_PHYSICS",
            Self::Snapshot(_) => "ERR_SNAPSHOT_CORRUPT",
            Self::InvalidReplay(_) => "ERR_INVALID_REPLAY",
            Self::HashMismatch { .. } => "ERR_HASH_MISMATCH",
        }
    }
}

impl From<EcsError> for SimError {
    fn from(err: EcsError) -> Self {
        Self::Ecs(err.to_string())
    }
}

impl From<PhysicsError> for SimError {
    fn from(err: PhysicsError) -> Self {
        Self::Physics(err.to_string())
    }
}
