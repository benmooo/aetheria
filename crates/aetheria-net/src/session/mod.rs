//! `RollbackSession<B, T>` wrapping any [`aetheria_sim::SimRunner`] without modifying simulation code.

mod api;
mod rollback;

use std::collections::{BTreeMap, BTreeSet};

use aetheria_ecs::WorldDiff;
use aetheria_math::{StateHash, Tick};
use aetheria_sim::InputFrame;
use serde::{Deserialize, Serialize};

use crate::config::{FaultProfile, RollbackConfig};
use crate::cue_buffer::CueDedupBuffer;
use crate::repro::NetReproBundle;

/// Events emitted by [`RollbackSession`] during network polling and tick advancement (ADR-0012 §2.2).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub enum RollbackEvent {
    /// Simulation rewound from `from_tick` to `to_tick` and replayed `depth` ticks.
    RollbackExecuted {
        /// Tick before rewind.
        from_tick: u64,
        /// Target tick rewound to (earliest mispredicted input).
        to_tick: u64,
        /// Number of ticks replayed forward (`from_tick - to_tick`).
        depth: u32,
    },
    /// All peers agreed on the `BLAKE3` state hash for confirmed tick `tick`.
    ChecksumOk {
        /// Confirmed simulation tick verified across all peers.
        tick: u64,
        /// Agreed `BLAKE3` state hash.
        hash: StateHash,
    },
    /// State hash divergence detected between local and a remote peer.
    DesyncDetected {
        /// Confirmed simulation tick where divergence occurred.
        tick: u64,
        /// Local peer's `BLAKE3` state hash at `tick`.
        local_hash: StateHash,
        /// Remote peer's `BLAKE3` state hash at `tick`.
        remote_hash: StateHash,
        /// Auto-captured reproduction bundle (`*.netrepro.json`).
        repro_bundle: NetReproBundle,
    },
    /// A remote peer lagged past `max_prediction_stall_ticks`; advancement paused.
    PeerStalled {
        /// Stalled remote player ID.
        player_id: u8,
        /// Number of unconfirmed ticks behind local simulation tick.
        missing_ticks: u32,
    },
    /// A previously stalled remote peer resumed sending inputs within budget.
    PeerReconnected {
        /// Recovered remote player ID.
        player_id: u8,
    },
}

/// Cumulative runtime diagnostics for a [`RollbackSession`].
#[derive(Copy, Clone, Debug, Default, Eq, PartialEq, Serialize, Deserialize)]
pub struct RollbackStats {
    /// Total ticks stepped forward (excluding rollback replays).
    pub ticks_advanced: u64,
    /// Total ticks skipped due to peer stall gating.
    pub stall_ticks: u64,
    /// Number of rollback operations executed.
    pub rollbacks_executed: u64,
    /// Total ticks resimulated during rollback replays.
    pub ticks_replayed: u64,
    /// Deepest single rollback observed.
    pub max_rollback_depth: u32,
    /// Number of rollbacks that exceeded `config.max_rollback_ticks`.
    pub over_budget_rollbacks: u64,
    /// Number of checksum frames broadcast.
    pub checksums_sent: u64,
    /// Number of checksums confirmed identical across all peers.
    pub checksums_ok: u64,
    /// Number of desyncs detected.
    pub desyncs_detected: u64,
    /// Number of duplicate presentation cues suppressed during rollback replay.
    pub cues_suppressed: u64,
    /// Number of wire packets transmitted.
    pub packets_sent: u64,
    /// Number of wire packets received (after decoding).
    pub packets_received: u64,
    /// Number of malformed or unexpected packets ignored.
    pub packets_ignored: u64,
}

/// Deterministic GGPO/GGRS-style rollback session wrapping any [`aetheria_sim::SimRunner`].
///
/// NOTE: For best results when wrapping `aetheria_sim::SimWorld`, configure its snapshot
/// ring buffer with `checkpoint_every = 1` (or `<= max_rollback_ticks`) and
/// `max_retained >= max_prediction_stall_ticks + 4`.
pub struct RollbackSession<B, T> {
    pub(super) sim: B,
    pub(super) transport: T,
    pub(super) config: RollbackConfig,
    pub(super) seed: u64,
    pub(super) spec_hash: String,
    pub(super) fault_profile: FaultProfile,

    /// Confirmed inputs per tick and player_id (`tick -> player_id -> InputFrame`).
    pub(super) confirmed_inputs: BTreeMap<Tick, BTreeMap<u8, InputFrame>>,
    /// Inputs actually applied to `self.sim` on each executed tick (for misprediction detection).
    pub(super) applied_inputs: BTreeMap<Tick, BTreeMap<u8, InputFrame>>,
    /// Highest tick `t` for which all inputs `0..=t` are confirmed for a given player.
    pub(super) peer_contiguous_confirmed: BTreeMap<u8, Option<Tick>>,
    /// Highest contiguous local tick acknowledged by each remote peer.
    pub(super) peer_ack_tick: BTreeMap<u8, Tick>,
    /// Most recent input tick scheduled for the local player.
    pub(super) last_local_input_tick: Option<Tick>,
    /// Remote peers currently in the stalled state.
    pub(super) stalled_peers: BTreeSet<u8>,

    /// State hash recorded after each tick (`tick -> StateHash`), overwritten on rollback replay.
    pub(super) tick_hashes: BTreeMap<Tick, StateHash>,
    /// Locally emitted checksums at sync check intervals.
    pub(super) local_checksums: BTreeMap<Tick, StateHash>,
    /// Checksums received from remote peers (`tick -> player_id -> StateHash`).
    pub(super) remote_checksums: BTreeMap<Tick, BTreeMap<u8, StateHash>>,
    /// `(tick, remote_player_id)` pairs already verified.
    pub(super) verified_checksum_pairs: BTreeSet<(Tick, u8)>,
    /// Ticks for which `ChecksumOk` has already been emitted.
    pub(super) emitted_ok_ticks: BTreeSet<Tick>,
    /// Ticks for which `DesyncDetected` has already been emitted for a given remote peer.
    pub(super) emitted_desync_pairs: BTreeSet<(Tick, u8)>,
    /// Highest tick where all peers passed checksum verification.
    pub(super) last_ok_checksum_tick: Option<Tick>,
    /// Next sync check tick to transmit.
    pub(super) next_sync_tick: Tick,
    /// Optional automatic `world.diff` captured against `last_ok_checksum_tick` on desync.
    pub(super) last_desync_diff: Option<WorldDiff>,

    /// Deduplication buffer for downstream `PresentationCue`s across rollback replays.
    pub(super) cue_buffer: CueDedupBuffer,
    /// Cumulative diagnostics.
    pub(super) stats: RollbackStats,
}
