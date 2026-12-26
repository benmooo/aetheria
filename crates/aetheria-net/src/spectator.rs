//! Late-join spectator snapshot catch-up and checksum verification.
//!
//! [`SpectatorSession`] transitions deterministically from [`SpectatorStatus::WaitingForSnapshot`]
//! to [`SpectatorStatus::CatchingUp`] / [`SpectatorStatus::Live`] once a verified
//! [`SnapshotCatchupFrame`] is applied, and flags [`SpectatorStatus::Desynced`] on any
//! authoritative `BLAKE3` state hash divergence.

use std::collections::BTreeMap;

use aetheria_math::StateHash;
use serde::{Deserialize, Serialize};

use crate::error::NetError;

/// Magic prefix identifying encoded [`SnapshotCatchupFrame`] payloads.
pub const CATCHUP_FRAME_MAGIC: [u8; 4] = *b"AES1";

/// Current binary format version for [`SnapshotCatchupFrame`].
pub const CATCHUP_FRAME_VERSION: u16 = 1;

/// Upper bound on encoded snapshot payload size accepted by a spectator (4 MiB).
pub const MAX_SNAPSHOT_BYTES: usize = 4 * 1024 * 1024;

/// Default bounded capacity for queued confirmed ticks and pending expected checksums.
pub const MAX_SPECTATOR_BUFFERED_TICKS: usize = 1024;

/// Authoritative snapshot packet used to bootstrap a late-joining spectator.
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
pub struct SnapshotCatchupFrame {
    /// Confirmed simulation tick represented by `snapshot_bytes`.
    pub tick: u64,
    /// `BLAKE3` state hash of `snapshot_bytes` at `tick`.
    pub state_hash: StateHash,
    /// Opaque serialized simulation snapshot bytes.
    pub snapshot_bytes: Vec<u8>,
    /// 32-byte schema digest identifying the compatible simulation layout.
    pub schema_hash: [u8; 32],
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
struct CatchupFrameEnvelope {
    version: u16,
    frame: SnapshotCatchupFrame,
}

impl SnapshotCatchupFrame {
    /// Builds a [`SnapshotCatchupFrame`] with `state_hash` computed from `snapshot_bytes`.
    #[must_use]
    pub fn new(tick: u64, snapshot_bytes: Vec<u8>, schema_hash: [u8; 32]) -> Self {
        let state_hash = Self::compute_state_hash(&snapshot_bytes);
        Self {
            tick,
            state_hash,
            snapshot_bytes,
            schema_hash,
        }
    }

    /// Computes the canonical `BLAKE3` [`StateHash`] for snapshot payload bytes.
    #[must_use]
    pub fn compute_state_hash(snapshot_bytes: &[u8]) -> StateHash {
        StateHash::from(blake3::hash(snapshot_bytes))
    }

    /// Verifies that the frame is non-empty, within size bounds, carries non-zero hashes,
    /// and that `state_hash` matches the `BLAKE3` digest of `snapshot_bytes`.
    #[must_use]
    pub fn verify_integrity(&self) -> bool {
        if self.snapshot_bytes.is_empty() || self.snapshot_bytes.len() > MAX_SNAPSHOT_BYTES {
            return false;
        }
        if self.state_hash == StateHash::ZERO || self.schema_hash == [0u8; 32] {
            return false;
        }
        Self::compute_state_hash(&self.snapshot_bytes) == self.state_hash
    }

    /// Encodes this frame using `postcard` behind [`CATCHUP_FRAME_MAGIC`].
    pub fn encode_bytes(&self) -> Result<Vec<u8>, NetError> {
        if self.snapshot_bytes.len() > MAX_SNAPSHOT_BYTES {
            return Err(NetError::Codec(format!(
                "snapshot_bytes length {} exceeds max {MAX_SNAPSHOT_BYTES}",
                self.snapshot_bytes.len()
            )));
        }
        let env = CatchupFrameEnvelope {
            version: CATCHUP_FRAME_VERSION,
            frame: self.clone(),
        };
        let payload = postcard::to_allocvec(&env).map_err(|e| NetError::Codec(e.to_string()))?;
        let mut out = Vec::with_capacity(CATCHUP_FRAME_MAGIC.len() + payload.len());
        out.extend_from_slice(&CATCHUP_FRAME_MAGIC);
        out.extend_from_slice(&payload);
        Ok(out)
    }

    /// Decodes a [`SnapshotCatchupFrame`] framed with [`CATCHUP_FRAME_MAGIC`].
    pub fn decode_bytes(bytes: &[u8]) -> Result<Self, NetError> {
        if bytes.len() < CATCHUP_FRAME_MAGIC.len()
            || bytes[..CATCHUP_FRAME_MAGIC.len()] != CATCHUP_FRAME_MAGIC
        {
            return Err(NetError::Codec("missing or invalid AES1 magic".to_string()));
        }
        let env: CatchupFrameEnvelope = postcard::from_bytes(&bytes[CATCHUP_FRAME_MAGIC.len()..])
            .map_err(|e| NetError::Codec(e.to_string()))?;
        if env.version != CATCHUP_FRAME_VERSION {
            return Err(NetError::UnsupportedVersion {
                actual: env.version,
                expected: CATCHUP_FRAME_VERSION,
            });
        }
        if env.frame.snapshot_bytes.len() > MAX_SNAPSHOT_BYTES {
            return Err(NetError::Codec(format!(
                "snapshot_bytes length {} exceeds max {MAX_SNAPSHOT_BYTES}",
                env.frame.snapshot_bytes.len()
            )));
        }
        Ok(env.frame)
    }
}

/// Lifecycle state reported by a [`SpectatorSession`].
#[derive(Copy, Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
pub enum SpectatorStatus {
    /// Waiting for an initial verified [`SnapshotCatchupFrame`].
    WaitingForSnapshot,
    /// Catching up from `current_tick` toward `target_tick` using confirmed input batches.
    CatchingUp {
        /// Most recent simulation tick applied by the spectator.
        current_tick: u64,
        /// Highest confirmed simulation tick queued for replay.
        target_tick: u64,
    },
    /// Synchronized at the latest confirmed tick.
    Live {
        /// Current synchronized simulation tick.
        tick: u64,
    },
    /// Local simulation checksum diverged from the authoritative expected hash.
    Desynced {
        /// Tick where the mismatch was detected.
        tick: u64,
        /// Expected authoritative `BLAKE3` state hash.
        expected: StateHash,
        /// Locally computed `BLAKE3` state hash.
        actual: StateHash,
    },
}

/// Ordered per-tick confirmed inputs queued for a spectator (`(player_id, raw_input_bytes)`).
pub type ConfirmedTickInputs = Vec<(u8, Vec<u8>)>;

/// Deterministic state machine coordinating late-join spectator catch-up.
#[derive(Clone, Debug)]
pub struct SpectatorSession {
    status: SpectatorStatus,
    current_tick: u64,
    target_tick: u64,
    schema_hash: Option<[u8; 32]>,
    confirmed_inputs: BTreeMap<u64, ConfirmedTickInputs>,
    expected_checksums: BTreeMap<u64, StateHash>,
    max_buffered_ticks: usize,
}

impl Default for SpectatorSession {
    fn default() -> Self {
        Self::new()
    }
}

impl SpectatorSession {
    /// Creates a new [`SpectatorSession`] starting in [`SpectatorStatus::WaitingForSnapshot`].
    #[must_use]
    pub const fn new() -> Self {
        Self {
            status: SpectatorStatus::WaitingForSnapshot,
            current_tick: 0,
            target_tick: 0,
            schema_hash: None,
            confirmed_inputs: BTreeMap::new(),
            expected_checksums: BTreeMap::new(),
            max_buffered_ticks: MAX_SPECTATOR_BUFFERED_TICKS,
        }
    }

    /// Creates a [`SpectatorSession`] with a custom bounded tick buffer capacity (`>= 1`).
    #[must_use]
    pub fn with_max_buffered_ticks(max_buffered_ticks: usize) -> Self {
        Self {
            max_buffered_ticks: max_buffered_ticks.max(1),
            ..Self::new()
        }
    }

    /// Validates and applies a catch-up snapshot frame, bootstrapping or recovering the session.
    pub fn apply_catchup_frame(
        &mut self,
        frame: SnapshotCatchupFrame,
        expected_schema_hash: [u8; 32],
    ) -> Result<(), NetError> {
        if expected_schema_hash == [0u8; 32] {
            return Err(NetError::Codec(
                "expected schema hash must be non-zero".to_string(),
            ));
        }
        if frame.schema_hash != expected_schema_hash {
            return Err(NetError::Codec(
                "catchup frame schema hash mismatch".to_string(),
            ));
        }
        if !frame.verify_integrity() {
            return Err(NetError::Codec(
                "catchup frame integrity check failed".to_string(),
            ));
        }

        self.current_tick = frame.tick;
        self.schema_hash = Some(expected_schema_hash);
        self.confirmed_inputs.retain(|&tick, _| tick > frame.tick);
        self.expected_checksums.retain(|&tick, _| tick > frame.tick);
        self.insert_expected_checksum(frame.tick, frame.state_hash);

        let highest_queued = self.confirmed_inputs.keys().next_back().copied();
        match highest_queued {
            Some(max_tick) if max_tick > frame.tick => {
                self.target_tick = max_tick;
                self.status = SpectatorStatus::CatchingUp {
                    current_tick: self.current_tick,
                    target_tick: self.target_tick,
                };
            }
            _ => {
                self.target_tick = frame.tick;
                self.status = SpectatorStatus::Live { tick: frame.tick };
            }
        }
        Ok(())
    }

    /// Queues confirmed player input payloads for `tick`, sorted deterministically by `player_id`.
    ///
    /// When waiting for a snapshot and the buffer is full, the oldest queued tick is evicted so
    /// the tail window stays fresh. Once bootstrapped, stale ticks (`<= current_tick`) are
    /// ignored and new ticks beyond the buffer cap are dropped to keep catch-up contiguous.
    pub fn queue_confirmed_inputs(&mut self, tick: u64, mut inputs: ConfirmedTickInputs) {
        if matches!(self.status, SpectatorStatus::WaitingForSnapshot) {
            if !self.confirmed_inputs.contains_key(&tick)
                && self.confirmed_inputs.len() >= self.max_buffered_ticks
            {
                let _ = self.confirmed_inputs.pop_first();
            }
            inputs.sort_by_key(|(player_id, _)| *player_id);
            self.confirmed_inputs.insert(tick, inputs);
            self.target_tick = self.target_tick.max(tick);
            return;
        }

        if tick <= self.current_tick {
            return;
        }
        if !self.confirmed_inputs.contains_key(&tick)
            && self.confirmed_inputs.len() >= self.max_buffered_ticks
        {
            return;
        }

        inputs.sort_by_key(|(player_id, _)| *player_id);
        self.confirmed_inputs.insert(tick, inputs);
        if tick > self.target_tick {
            self.target_tick = tick;
        }
        if !matches!(self.status, SpectatorStatus::Desynced { .. })
            && self.target_tick > self.current_tick
        {
            self.status = SpectatorStatus::CatchingUp {
                current_tick: self.current_tick,
                target_tick: self.target_tick,
            };
        }
    }

    /// Records an authoritative expected `BLAKE3` state hash for `tick`.
    pub fn record_expected_checksum(&mut self, tick: u64, hash: StateHash) {
        if tick < self.current_tick && !matches!(self.status, SpectatorStatus::WaitingForSnapshot) {
            return;
        }
        self.insert_expected_checksum(tick, hash);
    }

    /// Consumes the next contiguous confirmed tick (`current_tick + 1`), advances the session
    /// tick, and returns `(tick, inputs)`. Returns `None` while waiting for a snapshot, when
    /// desynced, or when the next contiguous tick has not arrived yet.
    pub fn advance_tick(&mut self) -> Option<(u64, ConfirmedTickInputs)> {
        if matches!(
            self.status,
            SpectatorStatus::WaitingForSnapshot | SpectatorStatus::Desynced { .. }
        ) {
            return None;
        }
        let next_tick = self.current_tick.checked_add(1)?;
        let inputs = self.confirmed_inputs.remove(&next_tick)?;
        self.current_tick = next_tick;
        self.expected_checksums.retain(|&tick, _| tick >= next_tick);
        self.status = if self.current_tick >= self.target_tick {
            SpectatorStatus::Live {
                tick: self.current_tick,
            }
        } else {
            SpectatorStatus::CatchingUp {
                current_tick: self.current_tick,
                target_tick: self.target_tick,
            }
        };
        Some((next_tick, inputs))
    }

    /// Compares `actual` against the recorded authoritative hash for `tick`, transitioning to
    /// [`SpectatorStatus::Desynced`] on mismatch and returning the resulting status.
    pub fn verify_checksum(&mut self, tick: u64, actual: StateHash) -> SpectatorStatus {
        if matches!(self.status, SpectatorStatus::Desynced { .. }) {
            return self.status;
        }
        if let Some(&expected) = self.expected_checksums.get(&tick) {
            if expected != actual {
                self.status = SpectatorStatus::Desynced {
                    tick,
                    expected,
                    actual,
                };
            } else {
                self.expected_checksums.remove(&tick);
            }
        }
        self.status
    }

    /// Returns the current [`SpectatorStatus`].
    #[must_use]
    pub const fn status(&self) -> SpectatorStatus {
        self.status
    }

    /// Returns the most recently applied simulation tick.
    #[must_use]
    pub const fn current_tick(&self) -> u64 {
        self.current_tick
    }

    /// Returns the highest confirmed simulation tick observed so far.
    #[must_use]
    pub const fn target_tick(&self) -> u64 {
        self.target_tick
    }

    /// Returns the number of confirmed ticks currently buffered for replay.
    #[must_use]
    pub fn buffered_tick_count(&self) -> usize {
        self.confirmed_inputs.len()
    }

    /// Returns the active schema hash once a valid catch-up frame has been applied.
    #[must_use]
    pub const fn schema_hash(&self) -> Option<[u8; 32]> {
        self.schema_hash
    }

    fn insert_expected_checksum(&mut self, tick: u64, hash: StateHash) {
        if !self.expected_checksums.contains_key(&tick)
            && self.expected_checksums.len() >= self.max_buffered_ticks
        {
            let _ = self.expected_checksums.pop_first();
        }
        self.expected_checksums.insert(tick, hash);
    }
}
