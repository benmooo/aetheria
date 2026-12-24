//! Pluggable [`NetTransport`] trait and deterministic in-memory [`SimFaultTransport`].

use std::collections::BTreeMap;
use std::sync::{Arc, Mutex};

use aetheria_math::TICK_HZ;
use rand_chacha::ChaCha8Rng;
use rand_core::{RngCore, SeedableRng};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use crate::config::FaultProfile;
use crate::error::NetError;

/// Domain-separation tag for deterministic fault-injection RNG streams.
pub const FAULT_RNG_DOMAIN: &[u8] = b"aetheria:net:fault:v1";

/// Pluggable packet transport abstraction for [`crate::RollbackSession`] (ADR-0012 §2.3).
pub trait NetTransport: Send {
    /// Sends an opaque framed packet to `peer_id`.
    fn send(&mut self, peer_id: u8, packet: &[u8]) -> Result<(), NetError>;
    /// Polls all currently arrived `(from_peer_id, packet)` datagrams in delivery order.
    fn poll_recv(&mut self) -> Vec<(u8, Vec<u8>)>;
    /// Returns the estimated round-trip time to `peer_id` in milliseconds.
    fn estimated_rtt_ms(&self, peer_id: u8) -> u32;
}

/// Fault-injection telemetry collected by [`SimFaultMesh`].
#[derive(Copy, Clone, Debug, Default, Eq, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct SimFaultStats {
    /// Total `send()` calls issued across all peers.
    pub packets_sent: u64,
    /// Total packet copies delivered via `poll_recv()` (includes duplicates).
    pub packets_delivered: u64,
    /// Packets dropped due to `drop_pct`.
    pub packets_dropped: u64,
    /// Packets given extra reordering delay due to `reorder_pct`.
    pub packets_reordered: u64,
    /// Extra duplicate copies scheduled due to `duplicate_pct`.
    pub packets_duplicated: u64,
}

#[derive(Clone, Debug)]
struct InFlightPacket {
    seq: u64,
    deliver_at_ms: u64,
    from_peer: u8,
    to_peer: u8,
    payload: Vec<u8>,
}

#[derive(Debug)]
struct SimFaultMeshInner {
    num_players: u8,
    profile: FaultProfile,
    drop_ppm: u32,
    reorder_ppm: u32,
    duplicate_ppm: u32,
    rng: ChaCha8Rng,
    now_ms: u64,
    tick_remainder: u64,
    next_seq: u64,
    in_flight: Vec<InFlightPacket>,
    last_deliver_ms: BTreeMap<(u8, u8), u64>,
    stats: SimFaultStats,
}

impl SimFaultMeshInner {
    fn derive_seed(seed: u64) -> [u8; 32] {
        let mut hasher = blake3::Hasher::new();
        hasher.update(FAULT_RNG_DOMAIN);
        hasher.update(&seed.to_le_bytes());
        *hasher.finalize().as_bytes()
    }

    fn roll_ppm(&mut self) -> u32 {
        // Unbiased rejection sampling in 0..1_000_000.
        const SPAN: u32 = 1_000_000;
        let threshold = SPAN.wrapping_neg() % SPAN;
        loop {
            let v = self.rng.next_u32();
            if v >= threshold {
                return v % SPAN;
            }
        }
    }

    fn roll_range_u32(&mut self, span_inclusive: u32) -> u32 {
        let span = span_inclusive.saturating_add(1);
        if span <= 1 {
            return 0;
        }
        let threshold = span.wrapping_neg() % span;
        loop {
            let v = self.rng.next_u32();
            if v >= threshold {
                return v % span;
            }
        }
    }

    fn schedule_send(&mut self, from_peer: u8, to_peer: u8, packet: &[u8]) {
        self.stats.packets_sent = self.stats.packets_sent.saturating_add(1);

        if self.drop_ppm > 0 && self.roll_ppm() < self.drop_ppm {
            self.stats.packets_dropped = self.stats.packets_dropped.saturating_add(1);
            return;
        }

        let base_one_way = i64::from(self.profile.rtt_ms / 2);
        let jitter = if self.profile.jitter_ms > 0 {
            let raw = self.roll_range_u32(self.profile.jitter_ms.saturating_mul(2));
            i64::from(raw) - i64::from(self.profile.jitter_ms)
        } else {
            0
        };

        let mut delay_ms = (base_one_way + jitter).max(0) as u64;
        let reordered = self.reorder_ppm > 0 && self.roll_ppm() < self.reorder_ppm;
        if reordered {
            let extra_span = (self.profile.rtt_ms / 2).max(16);
            let extra = u64::from(self.roll_range_u32(extra_span)).saturating_add(1);
            delay_ms = delay_ms.saturating_add(extra);
            self.stats.packets_reordered = self.stats.packets_reordered.saturating_add(1);
        }

        let mut deliver_at_ms = self.now_ms.saturating_add(delay_ms);

        // Without explicit reordering, keep packets on the same directed link FIFO-ordered
        // when latency jitter alone would otherwise invert them.
        if !reordered
            && let Some(&prev_deliver) = self.last_deliver_ms.get(&(from_peer, to_peer))
            && deliver_at_ms < prev_deliver
            && self.reorder_ppm == 0
        {
            deliver_at_ms = prev_deliver;
        }
        self.last_deliver_ms
            .entry((from_peer, to_peer))
            .and_modify(|prev| {
                if deliver_at_ms > *prev {
                    *prev = deliver_at_ms;
                }
            })
            .or_insert(deliver_at_ms);

        let seq = self.next_seq;
        self.next_seq = self.next_seq.saturating_add(1);
        self.in_flight.push(InFlightPacket {
            seq,
            deliver_at_ms,
            from_peer,
            to_peer,
            payload: packet.to_vec(),
        });

        if self.duplicate_ppm > 0 && self.roll_ppm() < self.duplicate_ppm {
            let dup_delay = u64::from(self.roll_range_u32(16)).saturating_add(1);
            let dup_seq = self.next_seq;
            self.next_seq = self.next_seq.saturating_add(1);
            self.in_flight.push(InFlightPacket {
                seq: dup_seq,
                deliver_at_ms: deliver_at_ms.saturating_add(dup_delay),
                from_peer,
                to_peer,
                payload: packet.to_vec(),
            });
            self.stats.packets_duplicated = self.stats.packets_duplicated.saturating_add(1);
        }
    }

    fn poll_for_peer(&mut self, peer_id: u8) -> Vec<(u8, Vec<u8>)> {
        let now = self.now_ms;
        let mut ready = Vec::new();
        let mut remaining = Vec::with_capacity(self.in_flight.len());

        for pkt in self.in_flight.drain(..) {
            if pkt.to_peer == peer_id && pkt.deliver_at_ms <= now {
                ready.push(pkt);
            } else {
                remaining.push(pkt);
            }
        }
        self.in_flight = remaining;

        ready.sort_by_key(|p| (p.deliver_at_ms, p.seq));
        self.stats.packets_delivered = self
            .stats
            .packets_delivered
            .saturating_add(ready.len() as u64);
        ready
            .into_iter()
            .map(|p| (p.from_peer, p.payload))
            .collect()
    }
}

/// Shared deterministic in-memory network mesh backing [`SimFaultTransport`] endpoints.
///
/// Compiles cleanly on both native and `wasm32-unknown-unknown` targets with zero I/O.
#[derive(Clone, Debug)]
pub struct SimFaultMesh {
    inner: Arc<Mutex<SimFaultMeshInner>>,
}

impl SimFaultMesh {
    /// Creates a new deterministic fault-injection mesh.
    pub fn new(num_players: u8, seed: u64, profile: FaultProfile) -> Result<Self, NetError> {
        profile.validate()?;
        let canonical = profile.canonicalized();
        let inner = SimFaultMeshInner {
            num_players,
            profile: canonical,
            drop_ppm: FaultProfile::pct_to_ppm(canonical.drop_pct),
            reorder_ppm: FaultProfile::pct_to_ppm(canonical.reorder_pct),
            duplicate_ppm: FaultProfile::pct_to_ppm(canonical.duplicate_pct),
            rng: ChaCha8Rng::from_seed(SimFaultMeshInner::derive_seed(seed)),
            now_ms: 0,
            tick_remainder: 0,
            next_seq: 0,
            in_flight: Vec::new(),
            last_deliver_ms: BTreeMap::new(),
            stats: SimFaultStats::default(),
        };
        Ok(Self {
            inner: Arc::new(Mutex::new(inner)),
        })
    }

    /// Creates a [`SimFaultTransport`] endpoint bound to `peer_id`.
    pub fn create_transport(&self, peer_id: u8) -> Result<SimFaultTransport, NetError> {
        let num_players = self
            .inner
            .lock()
            .map_err(|_| NetError::Transport("SimFaultMesh mutex poisoned".to_string()))?
            .num_players;
        if peer_id >= num_players {
            return Err(NetError::InvalidPeer {
                peer_id,
                num_players,
            });
        }
        Ok(SimFaultTransport {
            peer_id,
            mesh: self.clone(),
        })
    }

    /// Advances the simulated network clock by `delta_ms` milliseconds.
    pub fn advance_ms(&self, delta_ms: u64) {
        if let Ok(mut guard) = self.inner.lock() {
            guard.now_ms = guard.now_ms.saturating_add(delta_ms);
        }
    }

    /// Advances the simulated network clock by one canonical `60 Hz` tick (`16.666... ms`)
    /// with exact integer remainder accumulation so 60 ticks equal exactly `1000 ms`.
    pub fn advance_tick(&self) {
        if let Ok(mut guard) = self.inner.lock() {
            let total = guard.tick_remainder.saturating_add(1_000);
            let hz = u64::from(TICK_HZ);
            let step_ms = total / hz;
            guard.tick_remainder = total % hz;
            guard.now_ms = guard.now_ms.saturating_add(step_ms);
        }
    }

    /// Returns the current simulated network clock in milliseconds.
    #[must_use]
    pub fn now_ms(&self) -> u64 {
        self.inner.lock().map_or(0, |g| g.now_ms)
    }

    /// Returns the number of packets still in flight.
    #[must_use]
    pub fn in_flight_len(&self) -> usize {
        self.inner.lock().map_or(0, |g| g.in_flight.len())
    }

    /// Returns cumulative fault-injection statistics.
    #[must_use]
    pub fn stats(&self) -> SimFaultStats {
        self.inner
            .lock()
            .map_or_else(|_| SimFaultStats::default(), |g| g.stats)
    }

    /// Returns the configured [`FaultProfile`].
    #[must_use]
    pub fn profile(&self) -> FaultProfile {
        self.inner
            .lock()
            .map_or_else(|_| FaultProfile::perfect(), |g| g.profile)
    }
}

/// Deterministic in-memory [`NetTransport`] endpoint connected to a [`SimFaultMesh`].
#[derive(Clone, Debug)]
pub struct SimFaultTransport {
    peer_id: u8,
    mesh: SimFaultMesh,
}

impl SimFaultTransport {
    /// Returns the peer ID owned by this endpoint.
    #[inline]
    #[must_use]
    pub const fn peer_id(&self) -> u8 {
        self.peer_id
    }

    /// Returns a handle to the underlying [`SimFaultMesh`].
    #[must_use]
    pub const fn mesh(&self) -> &SimFaultMesh {
        &self.mesh
    }
}

impl NetTransport for SimFaultTransport {
    fn send(&mut self, peer_id: u8, packet: &[u8]) -> Result<(), NetError> {
        let mut guard = self
            .mesh
            .inner
            .lock()
            .map_err(|_| NetError::Transport("SimFaultMesh mutex poisoned".to_string()))?;
        if peer_id >= guard.num_players {
            return Err(NetError::InvalidPeer {
                peer_id,
                num_players: guard.num_players,
            });
        }
        guard.schedule_send(self.peer_id, peer_id, packet);
        Ok(())
    }

    fn poll_recv(&mut self) -> Vec<(u8, Vec<u8>)> {
        self.mesh
            .inner
            .lock()
            .map_or_else(|_| Vec::new(), |mut guard| guard.poll_for_peer(self.peer_id))
    }

    fn estimated_rtt_ms(&self, _peer_id: u8) -> u32 {
        self.mesh
            .inner
            .lock()
            .map_or(0, |guard| guard.profile.rtt_ms)
    }
}
