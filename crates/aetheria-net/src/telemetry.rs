//! Deterministic network telemetry, RTT/jitter tracking, rollback metrics, and checksum delta logs.

use std::collections::VecDeque;

use aetheria_math::StateHash;
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

/// Default bounded history size for retained [`ChecksumDeltaRecord`] entries.
pub const DEFAULT_MAX_CHECKSUM_DELTAS: usize = 64;

/// Deterministic record emitted when local and remote state hashes diverge at a tick.
#[derive(Copy, Clone, Debug, Eq, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct ChecksumDeltaRecord {
    /// Simulation tick where the state hash mismatch occurred.
    pub tick: u64,
    /// Local peer's `BLAKE3` state hash at `tick`.
    pub local_hash: StateHash,
    /// Remote peer's `BLAKE3` state hash at `tick`.
    pub remote_hash: StateHash,
    /// Bytewise XOR (`local_hash[i] ^ remote_hash[i]`) showing differing digest bytes.
    pub xor_delta: [u8; 32],
    /// Total Hamming distance (differing bits in `1..=256`).
    pub differing_bits: u16,
}

/// Immutable snapshot of [`NetTelemetry`] counters and fixed-point statistics.
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct NetTelemetrySnapshot {
    /// Total packets recorded via [`NetTelemetry::record_packet_sent`].
    pub packets_sent: u64,
    /// Total packets recorded via [`NetTelemetry::record_packet_recv`].
    pub packets_recv: u64,
    /// Total payload bytes sent.
    pub bytes_sent: u64,
    /// Total payload bytes received.
    pub bytes_recv: u64,
    /// Total RTT samples recorded via [`NetTelemetry::record_rtt_ms`].
    pub rtt_samples: u64,
    /// Minimum observed RTT in milliseconds.
    pub min_rtt_ms: Option<u32>,
    /// Maximum observed RTT in milliseconds.
    pub max_rtt_ms: Option<u32>,
    /// Most recent observed RTT in milliseconds.
    pub last_rtt_ms: Option<u32>,
    /// Integer mean RTT in milliseconds (`sum_rtt_ms / rtt_samples`).
    pub avg_rtt_ms: Option<u32>,
    /// Fixed-point mean RTT in microseconds (`(sum_rtt_ms * 1000) / rtt_samples`).
    pub avg_rtt_us: Option<u64>,
    /// Mean absolute consecutive RTT delta (jitter) in milliseconds (`None` if `< 2` samples).
    pub avg_jitter_ms: Option<u32>,
    /// Number of rollback events recorded via [`NetTelemetry::record_rollback`].
    pub rollbacks_recorded: u64,
    /// Sum of rollback depths recorded across all rollbacks.
    pub total_rollback_depth: u64,
    /// Maximum single rollback depth observed.
    pub max_rollback_depth: u32,
    /// Total checksum comparisons performed via [`NetTelemetry::frame_checksum_delta`].
    pub checksums_compared: u64,
    /// Number of checksum comparisons where `local_hash == remote_hash`.
    pub checksums_matched: u64,
    /// Number of checksum comparisons where `local_hash != remote_hash`.
    pub checksums_mismatched: u64,
    /// Bounded ring of most recent checksum delta records in chronological order.
    pub recent_deltas: Vec<ChecksumDeltaRecord>,
}

/// Deterministic network telemetry collector with integer/fixed-point aggregates
/// and bounded checksum delta history (zero `HashMap`/`HashSet`, zero floats).
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct NetTelemetry {
    packets_sent: u64,
    packets_recv: u64,
    bytes_sent: u64,
    bytes_recv: u64,
    rtt_samples: u64,
    sum_rtt_ms: u128,
    min_rtt_ms: Option<u32>,
    max_rtt_ms: Option<u32>,
    last_rtt_ms: Option<u32>,
    jitter_samples: u64,
    sum_jitter_ms: u128,
    rollbacks_recorded: u64,
    total_rollback_depth: u64,
    max_rollback_depth: u32,
    checksums_compared: u64,
    checksums_matched: u64,
    checksums_mismatched: u64,
    max_delta_history: usize,
    recent_deltas: VecDeque<ChecksumDeltaRecord>,
}

impl Default for NetTelemetry {
    fn default() -> Self {
        Self::new()
    }
}

impl NetTelemetry {
    /// Creates a new telemetry collector with [`DEFAULT_MAX_CHECKSUM_DELTAS`] history capacity.
    #[must_use]
    pub fn new() -> Self {
        Self::with_max_delta_history(DEFAULT_MAX_CHECKSUM_DELTAS)
    }

    /// Creates a new telemetry collector retaining at most `max_delta_history` mismatch records.
    #[must_use]
    pub fn with_max_delta_history(max_delta_history: usize) -> Self {
        Self {
            packets_sent: 0,
            packets_recv: 0,
            bytes_sent: 0,
            bytes_recv: 0,
            rtt_samples: 0,
            sum_rtt_ms: 0,
            min_rtt_ms: None,
            max_rtt_ms: None,
            last_rtt_ms: None,
            jitter_samples: 0,
            sum_jitter_ms: 0,
            rollbacks_recorded: 0,
            total_rollback_depth: 0,
            max_rollback_depth: 0,
            checksums_compared: 0,
            checksums_matched: 0,
            checksums_mismatched: 0,
            max_delta_history,
            recent_deltas: VecDeque::with_capacity(max_delta_history.min(256)),
        }
    }

    /// Records a transmitted packet of `bytes` payload length.
    pub fn record_packet_sent(&mut self, bytes: usize) {
        self.packets_sent = self.packets_sent.saturating_add(1);
        let len = u64::try_from(bytes).unwrap_or(u64::MAX);
        self.bytes_sent = self.bytes_sent.saturating_add(len);
    }

    /// Records a received packet of `bytes` payload length.
    pub fn record_packet_recv(&mut self, bytes: usize) {
        self.packets_recv = self.packets_recv.saturating_add(1);
        let len = u64::try_from(bytes).unwrap_or(u64::MAX);
        self.bytes_recv = self.bytes_recv.saturating_add(len);
    }

    /// Records an observed round-trip time sample in milliseconds.
    pub fn record_rtt_ms(&mut self, rtt_ms: u32) {
        if let Some(prev) = self.last_rtt_ms {
            let delta = rtt_ms.abs_diff(prev);
            self.jitter_samples = self.jitter_samples.saturating_add(1);
            self.sum_jitter_ms = self.sum_jitter_ms.saturating_add(u128::from(delta));
        }
        self.last_rtt_ms = Some(rtt_ms);
        self.min_rtt_ms = Some(self.min_rtt_ms.map_or(rtt_ms, |cur| cur.min(rtt_ms)));
        self.max_rtt_ms = Some(self.max_rtt_ms.map_or(rtt_ms, |cur| cur.max(rtt_ms)));
        self.rtt_samples = self.rtt_samples.saturating_add(1);
        self.sum_rtt_ms = self.sum_rtt_ms.saturating_add(u128::from(rtt_ms));
    }

    /// Records a rollback event with `depth` replayed ticks.
    pub fn record_rollback(&mut self, depth: u32) {
        self.rollbacks_recorded = self.rollbacks_recorded.saturating_add(1);
        self.total_rollback_depth = self.total_rollback_depth.saturating_add(u64::from(depth));
        self.max_rollback_depth = self.max_rollback_depth.max(depth);
    }

    /// Compares `local_hash` and `remote_hash` at `tick`, returning `Some(ChecksumDeltaRecord)`
    /// on divergence (and storing it in bounded history) or `None` when equal.
    pub fn frame_checksum_delta(
        &mut self,
        tick: u64,
        local_hash: StateHash,
        remote_hash: StateHash,
    ) -> Option<ChecksumDeltaRecord> {
        self.checksums_compared = self.checksums_compared.saturating_add(1);
        if local_hash == remote_hash {
            self.checksums_matched = self.checksums_matched.saturating_add(1);
            return None;
        }

        self.checksums_mismatched = self.checksums_mismatched.saturating_add(1);
        let local_bytes = local_hash.as_bytes();
        let remote_bytes = remote_hash.as_bytes();
        let mut xor_delta = [0u8; 32];
        let mut differing_bits = 0u16;
        for (slot, (&a, &b)) in xor_delta
            .iter_mut()
            .zip(local_bytes.iter().zip(remote_bytes.iter()))
        {
            let diff = a ^ b;
            *slot = diff;
            differing_bits = differing_bits.saturating_add(diff.count_ones() as u16);
        }

        let record = ChecksumDeltaRecord {
            tick,
            local_hash,
            remote_hash,
            xor_delta,
            differing_bits,
        };
        if self.max_delta_history > 0 {
            if self.recent_deltas.len() >= self.max_delta_history {
                self.recent_deltas.pop_front();
            }
            self.recent_deltas.push_back(record);
        }
        Some(record)
    }

    /// Returns a deterministic snapshot of all accumulated telemetry metrics.
    #[must_use]
    pub fn snapshot(&self) -> NetTelemetrySnapshot {
        let (avg_rtt_ms, avg_rtt_us) = if self.rtt_samples == 0 {
            (None, None)
        } else {
            let n = u128::from(self.rtt_samples);
            let avg_ms = u32::try_from(self.sum_rtt_ms / n).unwrap_or(u32::MAX);
            let avg_us =
                u64::try_from(self.sum_rtt_ms.saturating_mul(1_000) / n).unwrap_or(u64::MAX);
            (Some(avg_ms), Some(avg_us))
        };
        let avg_jitter_ms = if self.jitter_samples == 0 {
            None
        } else {
            let n = u128::from(self.jitter_samples);
            Some(u32::try_from(self.sum_jitter_ms / n).unwrap_or(u32::MAX))
        };
        NetTelemetrySnapshot {
            packets_sent: self.packets_sent,
            packets_recv: self.packets_recv,
            bytes_sent: self.bytes_sent,
            bytes_recv: self.bytes_recv,
            rtt_samples: self.rtt_samples,
            min_rtt_ms: self.min_rtt_ms,
            max_rtt_ms: self.max_rtt_ms,
            last_rtt_ms: self.last_rtt_ms,
            avg_rtt_ms,
            avg_rtt_us,
            avg_jitter_ms,
            rollbacks_recorded: self.rollbacks_recorded,
            total_rollback_depth: self.total_rollback_depth,
            max_rollback_depth: self.max_rollback_depth,
            checksums_compared: self.checksums_compared,
            checksums_matched: self.checksums_matched,
            checksums_mismatched: self.checksums_mismatched,
            recent_deltas: self.recent_deltas.iter().copied().collect(),
        }
    }

    /// Resets all counters and retained delta records while preserving `max_delta_history`.
    pub fn reset(&mut self) {
        let cap = self.max_delta_history;
        *self = Self::with_max_delta_history(cap);
    }
}
