//! Error types with stable wire/diagnostic error codes for `aetheria-ecs`.

use crate::entity::EntityId;
use crate::schema::ComponentTypeId;
use thiserror::Error;

/// Error returned by ECS operations, snapshot validation, and schema patching.
#[derive(Debug, Clone, PartialEq, Eq, Error)]
pub enum EcsError {
    /// Spawn attempted when the allocator reached its configured slot cap.
    #[error("entity cap reached ({cap})")]
    EntityCapReached {
        /// Configured maximum number of entity slots.
        cap: u32,
    },

    /// Operation targeted an invalid, despawned, or stale-generation entity.
    #[error("entity is not alive: {0}")]
    EntityNotAlive(EntityId),

    /// Component canonical name is not registered in the [`crate::SchemaRegistry`].
    #[error("component not registered: {0}")]
    ComponentNotRegistered(String),

    /// Component type ID is not registered in the [`crate::SchemaRegistry`].
    #[error("component type id not registered: {0}")]
    ComponentTypeIdNotRegistered(ComponentTypeId),

    /// Binary snapshot failed magic, length, version, checksum, or decode verification.
    #[error("ERR_SNAPSHOT_CORRUPT: {0}")]
    SnapshotCorrupt(String),

    /// Snapshot `schema_hash` does not match the live registry `schema_hash`.
    #[error("ERR_SCHEMA_MISMATCH: expected schema_hash {expected_hex}, got {actual_hex}")]
    SchemaMismatch {
        /// Expected schema hash from the live registry.
        expected: [u8; 32],
        /// Actual schema hash read from the snapshot header.
        actual: [u8; 32],
        /// Hex-formatted expected hash.
        expected_hex: String,
        /// Hex-formatted actual hash.
        actual_hex: String,
    },

    /// Patch failed schema validation, type checking, unknown-field check, or finiteness check.
    #[error("ERR_INVALID_PATCH: {0}")]
    InvalidPatch(String),

    /// Observer cascade flushing exceeded the configured maximum recursion depth.
    #[error(
        "ERR_OBSERVER_DEPTH_EXCEEDED: observer flush exceeded maximum cascade depth ({max_depth})"
    )]
    ObserverDepthExceeded {
        /// Maximum allowed observer cascade depth.
        max_depth: usize,
    },

    /// `postcard` serialization or deserialization failed.
    #[error("postcard serialization error: {0}")]
    Postcard(String),

    /// JSON serialization or deserialization failed.
    #[error("json serialization error: {0}")]
    Json(String),
}

impl EcsError {
    /// Constructs a [`EcsError::SchemaMismatch`] with pre-formatted hex strings.
    #[must_use]
    pub fn schema_mismatch(expected: [u8; 32], actual: [u8; 32]) -> Self {
        Self::SchemaMismatch {
            expected,
            actual,
            expected_hex: hex_encode_32(&expected),
            actual_hex: hex_encode_32(&actual),
        }
    }

    /// Returns the stable machine-readable error code defined in the Aetheria specs.
    #[must_use]
    pub const fn code(&self) -> &'static str {
        match self {
            Self::EntityCapReached { .. } => "ERR_ENTITY_CAP_REACHED",
            Self::EntityNotAlive(_) => "ERR_ENTITY_NOT_ALIVE",
            Self::ComponentNotRegistered(_) | Self::ComponentTypeIdNotRegistered(_) => {
                "ERR_COMPONENT_NOT_REGISTERED"
            }
            Self::SnapshotCorrupt(_) => "ERR_SNAPSHOT_CORRUPT",
            Self::SchemaMismatch { .. } => "ERR_SCHEMA_MISMATCH",
            Self::InvalidPatch(_) => "ERR_INVALID_PATCH",
            Self::ObserverDepthExceeded { .. } => "ERR_OBSERVER_DEPTH_EXCEEDED",
            Self::Postcard(_) | Self::Json(_) => "ERR_SERIALIZATION",
        }
    }
}

/// Lowercase hex encoding helper for 32-byte digests.
#[must_use]
pub fn hex_encode_32(bytes: &[u8; 32]) -> String {
    const HEX: &[u8; 16] = b"0123456789abcdef";
    let mut out = String::with_capacity(64);
    for &b in bytes {
        out.push(HEX[(b >> 4) as usize] as char);
        out.push(HEX[(b & 0x0f) as usize] as char);
    }
    out
}
