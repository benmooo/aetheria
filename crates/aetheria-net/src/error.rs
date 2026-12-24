//! Error types for `aetheria-net`.

use aetheria_math::Tick;
use aetheria_sim::SimError;
use thiserror::Error;

/// Error returned by rollback session, transport, protocol, or repro operations.
#[derive(Clone, Debug, Error)]
pub enum NetError {
    /// Invalid rollback or fault-profile configuration.
    #[error("invalid configuration: {0}")]
    InvalidConfig(String),
    /// Invalid peer or player identifier.
    #[error("invalid peer id {peer_id} (expected 0..{num_players})")]
    InvalidPeer {
        /// Offending peer identifier.
        peer_id: u8,
        /// Configured player count.
        num_players: u8,
    },
    /// Transport send/receive failure.
    #[error("transport error: {0}")]
    Transport(String),
    /// Packet serialization or deserialization failure.
    #[error("packet codec error: {0}")]
    Codec(String),
    /// Unsupported wire or repro bundle format version.
    #[error("unsupported format version {actual} (expected {expected})")]
    UnsupportedVersion {
        /// Observed format version.
        actual: u16,
        /// Expected format version.
        expected: u16,
    },
    /// Failed to rewind or step the wrapped simulation runner.
    #[error("simulation error at tick {tick}: {source}")]
    Sim {
        /// Tick associated with the failure.
        tick: Tick,
        /// Underlying simulation error.
        #[source]
        source: SimError,
    },
    /// Repro bundle JSON serialization/deserialization error.
    #[error("repro bundle error: {0}")]
    Repro(String),
}
