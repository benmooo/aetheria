//! Combined simulation snapshots, canonical hashing, and checkpoint ring buffer.

use aetheria_ecs::WorldSnapshot;
use aetheria_math::{StateHash, StateHasher, Tick};
use serde::{Deserialize, Serialize};

use crate::error::SimError;
use crate::input::InputFrame;

/// Domain-separation prefix for combined simulation state hashes.
pub const SIM_HASH_DOMAIN: &[u8] = b"aetheria:sim:v1:";

/// Complete deterministic snapshot pairing ECS, physics, optional hook state, and inputs.
///
/// Strictly `postcard`-safe (flat struct, zero `#[serde(flatten)]`, zero untagged enums)
/// and **excludes** downstream [`crate::PresentationCue`]s.
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
pub struct SimSnapshot {
    /// Simulation tick when captured.
    pub tick: Tick,
    /// Deterministic world RNG seed.
    pub world_seed: u64,
    /// Fixed simulation tick rate (Hz).
    pub tick_hz: u32,
    /// Monotonic event sequence cursor.
    pub next_event_seq: u64,
    /// Encoded `aetheria-ecs::WorldSnapshot` bytes (`AETH` framing + MAC).
    pub ecs_snapshot_bytes: Vec<u8>,
    /// Encoded `Rapier2dBackend` snapshot bytes (`AEPH` framing + MAC).
    pub physics_snapshot_bytes: Vec<u8>,
    /// Optional serialized opaque state owned by `SimHooks`.
    pub hooks_state_bytes: Option<Vec<u8>>,
    /// Clamped input frames applied on this tick (sorted by `player_id`).
    pub last_inputs: Vec<InputFrame>,
    /// Combined canonical `BLAKE3` state hash (excluding `PresentationCue`s).
    pub hash: StateHash,
}

impl SimSnapshot {
    /// Decodes the embedded [`WorldSnapshot`] envelope for structural diffing.
    pub fn decode_ecs_snapshot(&self) -> Result<WorldSnapshot, SimError> {
        WorldSnapshot::decode(&self.ecs_snapshot_bytes).map_err(SimError::from)
    }
}

/// Canonical metadata header included in [`compute_sim_hash`].
#[derive(Copy, Clone, Debug, Eq, PartialEq)]
pub struct SimHashHeader {
    /// Simulation tick when captured.
    pub tick: Tick,
    /// Deterministic world RNG seed.
    pub world_seed: u64,
    /// Fixed simulation tick rate (Hz).
    pub tick_hz: u32,
    /// Monotonic event sequence cursor.
    pub next_event_seq: u64,
}

/// Computes the canonical combined `BLAKE3` hash over authoritative simulation state.
///
/// Intentionally excludes `PresentationCue`s, wall-clock timings, and rendering metadata.
pub fn compute_sim_hash(
    header: SimHashHeader,
    ecs_snapshot_bytes: &[u8],
    physics_snapshot_bytes: &[u8],
    hooks_state_bytes: Option<&[u8]>,
    last_inputs: &[InputFrame],
) -> StateHash {
    let mut hasher = StateHasher::new();
    hasher.update_bytes(SIM_HASH_DOMAIN);
    hasher.update_u64(header.tick.as_u64());
    hasher.update_u64(header.world_seed);
    hasher.update_u32(header.tick_hz);
    hasher.update_u64(header.next_event_seq);
    hasher.update_u64(ecs_snapshot_bytes.len() as u64);
    hasher.update_bytes(ecs_snapshot_bytes);
    hasher.update_u64(physics_snapshot_bytes.len() as u64);
    hasher.update_bytes(physics_snapshot_bytes);
    match hooks_state_bytes {
        Some(bytes) => {
            hasher.update_bool(true);
            hasher.update_u64(bytes.len() as u64);
            hasher.update_bytes(bytes);
        }
        None => {
            hasher.update_bool(false);
        }
    }
    hasher.update_u64(last_inputs.len() as u64);
    for frame in last_inputs {
        let f = frame.clamped();
        hasher.update_u8(f.player_id);
        hasher.update_u8(f.move_x as u8);
        hasher.update_u8(f.move_y as u8);
        hasher.update_u16(f.aim_x as u16);
        hasher.update_u16(f.aim_y as u16);
        hasher.update_u16(f.buttons);
    }
    hasher.finalize()
}

/// Bounded ring buffer of retained [`SimSnapshot`] checkpoints for O(1)/O(log N) rewind.
#[derive(Clone, Debug)]
pub struct SnapshotRingBuffer {
    checkpoint_every: u64,
    max_retained: usize,
    entries: Vec<SimSnapshot>,
}

impl SnapshotRingBuffer {
    /// Creates a new checkpoint ring buffer.
    ///
    /// * `checkpoint_every`: stride in ticks between automatic checkpoints (`0` = manual/endpoints only).
    /// * `max_retained`: maximum number of snapshots kept before evicting the oldest.
    #[must_use]
    pub fn new(checkpoint_every: u64, max_retained: usize) -> Self {
        Self {
            checkpoint_every,
            max_retained: max_retained.max(1),
            entries: Vec::new(),
        }
    }

    /// Returns the configured checkpoint stride in ticks.
    #[inline]
    pub const fn checkpoint_every(&self) -> u64 {
        self.checkpoint_every
    }

    /// Updates the checkpoint stride.
    pub fn set_checkpoint_every(&mut self, checkpoint_every: u64) {
        self.checkpoint_every = checkpoint_every;
    }

    /// Returns the maximum number of retained snapshots.
    #[inline]
    pub const fn max_retained(&self) -> usize {
        self.max_retained
    }

    /// Returns the number of currently retained snapshots.
    #[inline]
    pub fn len(&self) -> usize {
        self.entries.len()
    }

    /// Returns `true` when no snapshots are retained.
    #[inline]
    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }

    /// Returns the oldest retained tick, if any.
    #[must_use]
    pub fn oldest_tick(&self) -> Option<Tick> {
        self.entries.first().map(|s| s.tick)
    }

    /// Returns the newest retained tick, if any.
    #[must_use]
    pub fn latest_tick(&self) -> Option<Tick> {
        self.entries.last().map(|s| s.tick)
    }

    /// Returns `true` if `tick` lies on the automatic checkpoint stride.
    #[inline]
    pub const fn should_checkpoint(&self, tick: Tick) -> bool {
        self.checkpoint_every > 0 && tick.as_u64().is_multiple_of(self.checkpoint_every)
    }

    /// Inserts `snapshot` keeping entries sorted ascending by tick and evicting oldest past capacity.
    pub fn push(&mut self, snapshot: SimSnapshot) {
        match self
            .entries
            .binary_search_by_key(&snapshot.tick, |s| s.tick)
        {
            Ok(idx) => {
                self.entries[idx] = snapshot;
            }
            Err(idx) => {
                self.entries.insert(idx, snapshot);
            }
        }
        while self.entries.len() > self.max_retained {
            self.entries.remove(0);
        }
    }

    /// Returns an exact retained snapshot for `tick`, if present.
    #[must_use]
    pub fn get(&self, tick: Tick) -> Option<&SimSnapshot> {
        self.entries
            .binary_search_by_key(&tick, |s| s.tick)
            .ok()
            .map(|idx| &self.entries[idx])
    }

    /// Finds the nearest retained checkpoint at or before `target`.
    ///
    /// Returns [`SimError::CheckpointEvicted`] (`ERR_CHECKPOINT_EVICTED`) if the buffer is
    /// empty or `target` precedes the oldest retained checkpoint.
    pub fn nearest_at_or_before(&self, target: Tick) -> Result<&SimSnapshot, SimError> {
        let Some(first) = self.entries.first() else {
            return Err(SimError::CheckpointEvicted {
                target,
                oldest: None,
            });
        };
        if target < first.tick {
            return Err(SimError::CheckpointEvicted {
                target,
                oldest: Some(first.tick),
            });
        }
        match self.entries.binary_search_by_key(&target, |s| s.tick) {
            Ok(idx) => Ok(&self.entries[idx]),
            Err(insert_idx) => Ok(&self.entries[insert_idx - 1]),
        }
    }

    /// Drops all retained checkpoints strictly newer than `tick`.
    pub fn truncate_after(&mut self, tick: Tick) {
        self.entries.retain(|s| s.tick <= tick);
    }

    /// Removes all retained checkpoints.
    pub fn clear(&mut self) {
        self.entries.clear();
    }
}
