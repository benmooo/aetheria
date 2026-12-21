//! Canonical binary `WorldSnapshot` framing with magic header, `schema_hash`, and `BLAKE3` MAC.
//!
//! Wire layout (`docs/specs/file-formats.md` §9):
//! ```text
//! [0..4]        ASCII magic "AETH"
//! [4..6]        format_version (u16 LE)
//! [6..38]       schema_hash ([u8; 32])
//! [38..len-32]  postcard payload
//! [len-32..len] BLAKE3 MAC covering bytes 0..len-32
//! ```

use crate::commands::Command;
use crate::entity::{EntityAllocatorState, EntityId};
use crate::error::EcsError;
use crate::schema::ComponentTypeId;
use aetheria_math::{StateHash, Tick};
use serde::{Deserialize, Serialize};

/// 4-byte ASCII magic identifying an Aetheria binary snapshot.
pub const SNAPSHOT_MAGIC: [u8; 4] = *b"AETH";

/// Current binary snapshot envelope format version.
pub const SNAPSHOT_FORMAT_VERSION: u16 = 1;

/// Minimum valid envelope byte length: magic (4) + version (2) + schema_hash (32) + MAC (32).
pub const SNAPSHOT_MIN_LEN: usize = 4 + 2 + 32 + 32;

/// Serialized component column inside [`WorldSnapshotPayload`].
///
/// Entries are strictly sorted in ascending [`EntityId`] order.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ColumnSnapshot {
    /// Deterministic component identifier.
    pub type_id: ComponentTypeId,
    /// `(EntityId, canonical_postcard_bytes)` entries sorted by ascending `EntityId`.
    pub entries: Vec<(EntityId, Vec<u8>)>,
}

/// Canonical `postcard`-encoded payload stored inside a [`WorldSnapshot`].
///
/// Strictly `postcard`-compatible (flat structs, externally tagged enums, zero `flatten`).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct WorldSnapshotPayload {
    /// Simulation tick at capture time.
    pub tick: Tick,
    /// Deterministic world seed.
    pub world_seed: u64,
    /// Fixed simulation tick rate (Hz).
    pub tick_hz: u32,
    /// Complete allocator state including generations and sorted min-index free list.
    pub allocator: EntityAllocatorState,
    /// Component columns sorted strictly ascending by [`ComponentTypeId`].
    pub columns: Vec<ColumnSnapshot>,
    /// Deferred commands still pending flush.
    pub pending_commands: Vec<Command>,
    /// Monotonic event stream cursor.
    pub event_cursor: u64,
}

/// Decoded binary snapshot envelope containing header metadata and payload.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct WorldSnapshot {
    /// Envelope format version (must match [`SNAPSHOT_FORMAT_VERSION`]).
    pub format_version: u16,
    /// `BLAKE3` schema hash embedded in the header.
    pub schema_hash: [u8; 32],
    /// Canonical simulation payload.
    pub payload: WorldSnapshotPayload,
}

impl WorldSnapshot {
    /// Encodes this snapshot into its canonical binary envelope with trailing `BLAKE3` MAC.
    pub fn encode(&self) -> Result<Vec<u8>, EcsError> {
        let payload_bytes =
            postcard::to_allocvec(&self.payload).map_err(|e| EcsError::Postcard(e.to_string()))?;

        let mut out = Vec::with_capacity(SNAPSHOT_MIN_LEN + payload_bytes.len());
        out.extend_from_slice(&SNAPSHOT_MAGIC);
        out.extend_from_slice(&self.format_version.to_le_bytes());
        out.extend_from_slice(&self.schema_hash);
        out.extend_from_slice(&payload_bytes);

        let mac = blake3::hash(&out);
        out.extend_from_slice(mac.as_bytes());
        Ok(out)
    }

    /// Decodes and integrity-checks a binary snapshot envelope without checking `schema_hash`.
    ///
    /// Returns [`EcsError::SnapshotCorrupt`] (`ERR_SNAPSHOT_CORRUPT`) on truncated input,
    /// bad magic bytes, mismatched `format_version`, invalid `BLAKE3` MAC, malformed
    /// `postcard` payload, or non-canonical column ordering.
    pub fn decode(bytes: &[u8]) -> Result<Self, EcsError> {
        if bytes.len() < SNAPSHOT_MIN_LEN {
            return Err(EcsError::SnapshotCorrupt(format!(
                "snapshot too short: {} bytes (minimum {SNAPSHOT_MIN_LEN})",
                bytes.len()
            )));
        }
        if bytes[0..4] != SNAPSHOT_MAGIC {
            return Err(EcsError::SnapshotCorrupt(
                "invalid snapshot magic".to_string(),
            ));
        }

        let mac_offset = bytes.len() - 32;
        let expected_mac = blake3::hash(&bytes[..mac_offset]);
        if expected_mac.as_bytes() != &bytes[mac_offset..] {
            return Err(EcsError::SnapshotCorrupt(
                "BLAKE3 checksum mismatch".to_string(),
            ));
        }

        let format_version = u16::from_le_bytes([bytes[4], bytes[5]]);
        if format_version != SNAPSHOT_FORMAT_VERSION {
            return Err(EcsError::SnapshotCorrupt(format!(
                "unsupported format_version {format_version} (expected {SNAPSHOT_FORMAT_VERSION})"
            )));
        }

        let mut schema_hash = [0u8; 32];
        schema_hash.copy_from_slice(&bytes[6..38]);

        let payload: WorldSnapshotPayload = postcard::from_bytes(&bytes[38..mac_offset])
            .map_err(|e| EcsError::SnapshotCorrupt(format!("postcard decode failed: {e}")))?;

        let mut prev_type: Option<ComponentTypeId> = None;
        for col in &payload.columns {
            if let Some(prev) = prev_type
                && col.type_id <= prev
            {
                return Err(EcsError::SnapshotCorrupt(format!(
                    "snapshot columns not strictly sorted by ComponentTypeId: {prev} >= {}",
                    col.type_id
                )));
            }
            prev_type = Some(col.type_id);
        }

        Ok(Self {
            format_version,
            schema_hash,
            payload,
        })
    }

    /// Decodes a binary snapshot envelope and verifies its `schema_hash` matches `expected_schema_hash`.
    ///
    /// Returns [`EcsError::SchemaMismatch`] (`ERR_SCHEMA_MISMATCH`) if the schema differs.
    pub fn decode_checked(bytes: &[u8], expected_schema_hash: [u8; 32]) -> Result<Self, EcsError> {
        let snap = Self::decode(bytes)?;
        if snap.schema_hash != expected_schema_hash {
            return Err(EcsError::schema_mismatch(
                expected_schema_hash,
                snap.schema_hash,
            ));
        }
        Ok(snap)
    }

    /// Computes the canonical `BLAKE3` [`StateHash`] for this snapshot.
    ///
    /// Equal to the trailing MAC over `magic || format_version || schema_hash || postcard_payload`.
    pub fn state_hash(&self) -> Result<StateHash, EcsError> {
        let encoded = self.encode()?;
        let mac_offset = encoded.len() - 32;
        let mut digest = [0u8; 32];
        digest.copy_from_slice(&encoded[mac_offset..]);
        Ok(StateHash::from_bytes(digest))
    }
}
