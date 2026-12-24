//! `RollbackSession<B, T>` wrapping any [`SimRunner`] without modifying simulation code.

use std::collections::{BTreeMap, BTreeSet};

use aetheria_ecs::{DiffMode, WorldDiff};
use aetheria_math::{StateHash, Tick};
use aetheria_sim::{InputFrame, PresentationCue, ReplayInputEntry, SimRunner};
use serde::{Deserialize, Serialize};

use crate::config::{FaultProfile, RollbackConfig};
use crate::cue_buffer::CueDedupBuffer;
use crate::error::NetError;
use crate::protocol::{
    ChecksumFrame, InputPacket, MAX_REDUNDANT_FRAMES_PER_PACKET, NetPacket, decode_packet,
    encode_packet,
};
use crate::repro::{NETREPRO_FORMAT_VERSION, NetReproBundle};
use crate::transport::NetTransport;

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

/// Deterministic GGPO/GGRS-style rollback session wrapping any [`SimRunner`].
///
/// NOTE: For best results when wrapping `aetheria_sim::SimWorld`, configure its snapshot
/// ring buffer with `checkpoint_every = 1` (or `<= max_rollback_ticks`) and
/// `max_retained >= max_prediction_stall_ticks + 4`.
pub struct RollbackSession<B, T> {
    sim: B,
    transport: T,
    config: RollbackConfig,
    seed: u64,
    spec_hash: String,
    fault_profile: FaultProfile,

    /// Confirmed inputs per tick and player_id (`tick -> player_id -> InputFrame`).
    confirmed_inputs: BTreeMap<Tick, BTreeMap<u8, InputFrame>>,
    /// Inputs actually applied to `self.sim` on each executed tick (for misprediction detection).
    applied_inputs: BTreeMap<Tick, BTreeMap<u8, InputFrame>>,
    /// Highest tick `t` for which all inputs `0..=t` are confirmed for a given player.
    peer_contiguous_confirmed: BTreeMap<u8, Option<Tick>>,
    /// Highest contiguous local tick acknowledged by each remote peer.
    peer_ack_tick: BTreeMap<u8, Tick>,
    /// Most recent input tick scheduled for the local player.
    last_local_input_tick: Option<Tick>,
    /// Remote peers currently in the stalled state.
    stalled_peers: BTreeSet<u8>,

    /// State hash recorded after each tick (`tick -> StateHash`), overwritten on rollback replay.
    tick_hashes: BTreeMap<Tick, StateHash>,
    /// Locally emitted checksums at sync check intervals.
    local_checksums: BTreeMap<Tick, StateHash>,
    /// Checksums received from remote peers (`tick -> player_id -> StateHash`).
    remote_checksums: BTreeMap<Tick, BTreeMap<u8, StateHash>>,
    /// `(tick, remote_player_id)` pairs already verified.
    verified_checksum_pairs: BTreeSet<(Tick, u8)>,
    /// Ticks for which `ChecksumOk` has already been emitted.
    emitted_ok_ticks: BTreeSet<Tick>,
    /// Ticks for which `DesyncDetected` has already been emitted for a given remote peer.
    emitted_desync_pairs: BTreeSet<(Tick, u8)>,
    /// Highest tick where all peers passed checksum verification.
    last_ok_checksum_tick: Option<Tick>,
    /// Next sync check tick to transmit.
    next_sync_tick: Tick,
    /// Optional automatic `world.diff` captured against `last_ok_checksum_tick` on desync.
    last_desync_diff: Option<WorldDiff>,

    /// Deduplication buffer for downstream `PresentationCue`s across rollback replays.
    cue_buffer: CueDedupBuffer,
    /// Cumulative diagnostics.
    stats: RollbackStats,
}

impl<B, T> RollbackSession<B, T>
where
    B: SimRunner,
    T: NetTransport,
{
    /// Creates a new rollback session wrapping `sim` and `transport`.
    pub fn new(sim: B, transport: T, config: RollbackConfig) -> Result<Self, NetError> {
        config.validate()?;
        let initial_tick = sim.tick();
        let initial_hash = sim.state_hash().map_err(|source| NetError::Sim {
            tick: initial_tick,
            source,
        })?;

        let mut confirmed_inputs: BTreeMap<Tick, BTreeMap<u8, InputFrame>> = BTreeMap::new();
        let mut peer_contiguous_confirmed: BTreeMap<u8, Option<Tick>> = BTreeMap::new();

        // Pre-seed input-delay prologue frames as neutral so ticks `0..input_delay_ticks`
        // are immediately confirmed identically on every peer.
        let delay = u64::from(config.input_delay_ticks);
        for offset in 0..delay {
            let t = initial_tick.saturating_add(offset);
            let entry = confirmed_inputs.entry(t).or_default();
            for p in 0..config.num_players {
                entry.insert(p, InputFrame::neutral(p));
            }
        }
        let initial_confirmed = if delay > 0 {
            Some(initial_tick.saturating_add(delay - 1))
        } else {
            initial_tick.checked_sub(1)
        };
        for p in 0..config.num_players {
            peer_contiguous_confirmed.insert(p, initial_confirmed);
        }

        let mut tick_hashes = BTreeMap::new();
        tick_hashes.insert(initial_tick, initial_hash);

        let sync_step = u64::from(config.sync_check_interval_ticks);
        let next_sync_tick = initial_tick.saturating_add(sync_step);

        Ok(Self {
            sim,
            transport,
            config,
            seed: 0,
            spec_hash: String::new(),
            fault_profile: FaultProfile::perfect(),
            confirmed_inputs,
            applied_inputs: BTreeMap::new(),
            peer_contiguous_confirmed,
            peer_ack_tick: BTreeMap::new(),
            last_local_input_tick: initial_confirmed,
            stalled_peers: BTreeSet::new(),
            tick_hashes,
            local_checksums: BTreeMap::new(),
            remote_checksums: BTreeMap::new(),
            verified_checksum_pairs: BTreeSet::new(),
            emitted_ok_ticks: BTreeSet::new(),
            emitted_desync_pairs: BTreeSet::new(),
            last_ok_checksum_tick: None,
            next_sync_tick,
            last_desync_diff: None,
            cue_buffer: CueDedupBuffer::new(),
            stats: RollbackStats::default(),
        })
    }

    /// Sets the session seed metadata recorded into auto-captured `*.netrepro.json` bundles.
    #[must_use]
    pub fn with_seed(mut self, seed: u64) -> Self {
        self.seed = seed;
        self
    }

    /// Sets the compiled project `spec_hash` hex metadata recorded into repro bundles.
    #[must_use]
    pub fn with_spec_hash(mut self, spec_hash: impl Into<String>) -> Self {
        self.spec_hash = spec_hash.into();
        self
    }

    /// Sets the fault profile metadata recorded into repro bundles.
    #[must_use]
    pub fn with_fault_profile(mut self, profile: FaultProfile) -> Self {
        self.fault_profile = profile.canonicalized();
        self
    }

    /// Returns a shared reference to the wrapped [`SimRunner`].
    #[inline]
    #[must_use]
    pub const fn sim(&self) -> &B {
        &self.sim
    }

    /// Returns a mutable reference to the wrapped [`SimRunner`].
    ///
    /// Intended for tests/diagnostics (e.g., injecting state divergence); normal gameplay
    /// should drive simulation exclusively through [`Self::advance_tick`].
    #[inline]
    pub fn sim_mut(&mut self) -> &mut B {
        &mut self.sim
    }

    /// Returns a shared reference to the active [`RollbackConfig`].
    #[inline]
    #[must_use]
    pub const fn config(&self) -> &RollbackConfig {
        &self.config
    }

    /// Returns a shared reference to the underlying transport.
    #[inline]
    #[must_use]
    pub const fn transport(&self) -> &T {
        &self.transport
    }

    /// Returns a mutable reference to the underlying transport.
    #[inline]
    pub fn transport_mut(&mut self) -> &mut T {
        &mut self.transport
    }

    /// Returns the current simulation tick.
    #[inline]
    #[must_use]
    pub fn tick(&self) -> Tick {
        self.sim.tick()
    }

    /// Returns cumulative rollback diagnostics.
    #[inline]
    #[must_use]
    pub const fn stats(&self) -> RollbackStats {
        self.stats
    }

    /// Returns the recorded state hash at `tick`, if still retained.
    #[must_use]
    pub fn hash_at(&self, tick: Tick) -> Option<StateHash> {
        self.tick_hashes.get(&tick).copied()
    }

    /// Returns the highest state tick confirmed identically across all peers.
    #[must_use]
    pub fn confirmed_state_tick(&self) -> Tick {
        let mut min_input: Option<Tick> = None;
        for p in 0..self.config.num_players {
            let Some(peer_tick) = self.peer_contiguous_confirmed.get(&p).copied().flatten() else {
                return Tick::ZERO;
            };
            min_input = Some(min_input.map_or(peer_tick, |cur| cur.min(peer_tick)));
        }
        let frontier = min_input.map_or(Tick::ZERO, |t| t.saturating_add(1));
        frontier.min(self.sim.tick())
    }

    /// Returns the optional automatic `world.diff` captured during the most recent desync.
    #[must_use]
    pub fn last_desync_diff(&self) -> Option<&WorldDiff> {
        self.last_desync_diff.as_ref()
    }

    /// Returns `true` if any remote peer is currently marked stalled.
    #[inline]
    #[must_use]
    pub fn is_stalled(&self) -> bool {
        !self.stalled_peers.is_empty()
    }

    /// Drains accepted, deduplicated [`PresentationCue`]s ready for rendering/audio.
    pub fn drain_presentation_cues(&mut self) -> Vec<PresentationCue> {
        self.cue_buffer.drain_pending()
    }

    /// Computes a structural ECS diff against the last confirmed OK checksum tick.
    pub fn diff_last_confirmed(
        &self,
        tick: Tick,
        mode: DiffMode,
        max_entries: usize,
    ) -> Result<WorldDiff, NetError> {
        let base = self.last_ok_checksum_tick.unwrap_or(Tick::ZERO);
        self.sim
            .diff(base, tick, mode, max_entries)
            .map_err(|source| NetError::Sim { tick, source })
    }

    /// Polls incoming network packets, executes any required rollback replay, updates
    /// stall/reconnect state, and processes checksum exchanges without advancing local tick.
    pub fn poll_network(&mut self) -> Result<Vec<RollbackEvent>, NetError> {
        let mut events = Vec::new();
        let earliest_misprediction = self.ingest_packets();
        if let Some(target) = earliest_misprediction {
            let ev = self.rollback_and_replay(target)?;
            events.push(ev);
        }
        self.update_stall_states(&mut events);
        self.process_checksums(&mut events)?;
        self.prune_history();
        Ok(events)
    }

    /// Advances the rollback session by one tick using `local_input` (scheduled with
    /// `config.input_delay_ticks`).
    ///
    /// If any remote peer lags beyond `config.max_prediction_stall_ticks`, simulation
    /// advancement is paused and [`RollbackEvent::PeerStalled`] is emitted while keeping
    /// network polling and redundant input retransmission active.
    pub fn advance_tick(&mut self, local_input: InputFrame) -> Result<Vec<RollbackEvent>, NetError> {
        let mut events = Vec::new();
        let cur = self.sim.tick();

        // 1. Ingest incoming remote packets.
        let earliest_misprediction = self.ingest_packets();

        // 2. Schedule local input with configured delay (only if not behind already-scheduled tick).
        let input_tick = cur.saturating_add(u64::from(self.config.input_delay_ticks));
        let mut normalized = local_input.clamped();
        normalized.player_id = self.config.local_player_id;

        if self
            .last_local_input_tick
            .is_none_or(|prev| input_tick > prev)
        {
            self.confirmed_inputs
                .entry(input_tick)
                .or_default()
                .insert(self.config.local_player_id, normalized);
            self.last_local_input_tick = Some(input_tick);
            self.advance_contiguous_confirmed(self.config.local_player_id);
        }

        // 3. Rewind and replay immediately if any already-simulated tick was mispredicted.
        if let Some(target) = earliest_misprediction {
            let ev = self.rollback_and_replay(target)?;
            events.push(ev);
        }

        // 4. Broadcast redundant local input packets (including unacked frames after drops).
        self.send_local_inputs()?;

        // 5. Evaluate stall/reconnect thresholds before advancing.
        self.update_stall_states(&mut events);
        if self.is_stalled() {
            self.stats.stall_ticks = self.stats.stall_ticks.saturating_add(1);
            self.process_checksums(&mut events)?;
            self.prune_history();
            return Ok(events);
        }

        // 6. Step simulation forward by one tick using confirmed or predicted inputs.
        let step_tick = self.sim.tick();
        let inputs = self.resolve_inputs_for_tick(step_tick);
        self.record_applied_inputs(step_tick, &inputs);
        let report = self.sim.step(&inputs);
        self.tick_hashes.insert(report.tick, report.hash);
        let prev_suppressed = self.cue_buffer.suppressed_count();
        self.cue_buffer.record_batch(report.presentation_cues);
        self.stats.cues_suppressed = self
            .stats
            .cues_suppressed
            .saturating_add(self.cue_buffer.suppressed_count() - prev_suppressed);
        self.stats.ticks_advanced = self.stats.ticks_advanced.saturating_add(1);

        // 7. Exchange and verify checksums for newly confirmed sync check ticks.
        self.process_checksums(&mut events)?;

        // 8. Prune bounded internal buffers.
        self.prune_history();

        Ok(events)
    }

    fn ingest_packets(&mut self) -> Option<Tick> {
        let cur = self.sim.tick();
        let incoming = self.transport.poll_recv();
        let mut earliest_misprediction: Option<Tick> = None;

        for (from_peer, bytes) in incoming {
            if from_peer >= self.config.num_players || from_peer == self.config.local_player_id {
                self.stats.packets_ignored = self.stats.packets_ignored.saturating_add(1);
                continue;
            }
            let Ok(packet) = decode_packet(&bytes) else {
                self.stats.packets_ignored = self.stats.packets_ignored.saturating_add(1);
                continue;
            };
            self.stats.packets_received = self.stats.packets_received.saturating_add(1);

            match packet {
                NetPacket::Input(pkt) => {
                    if pkt.player_id != from_peer {
                        self.stats.packets_ignored = self.stats.packets_ignored.saturating_add(1);
                        continue;
                    }
                    if let Some(ack) = pkt.ack_tick {
                        self.peer_ack_tick
                            .entry(from_peer)
                            .and_modify(|prev| {
                                if ack > *prev {
                                    *prev = ack;
                                }
                            })
                            .or_insert(ack);
                    }
                    for (frame_tick, raw_frame) in pkt.entries() {
                        let mut frame = raw_frame.clamped();
                        frame.player_id = from_peer;
                        let slot = self.confirmed_inputs.entry(frame_tick).or_default();
                        slot.entry(from_peer).or_insert(frame);

                        if frame_tick < cur
                            && let Some(applied) = self
                                .applied_inputs
                                .get(&frame_tick)
                                .and_then(|m| m.get(&from_peer))
                            && *applied != frame
                        {
                            earliest_misprediction =
                                Some(earliest_misprediction.map_or(frame_tick, |e| e.min(frame_tick)));
                        }
                    }
                    self.advance_contiguous_confirmed(from_peer);
                }
                NetPacket::Checksum(cf) => {
                    if cf.player_id != from_peer {
                        self.stats.packets_ignored = self.stats.packets_ignored.saturating_add(1);
                        continue;
                    }
                    self.remote_checksums
                        .entry(cf.tick)
                        .or_default()
                        .insert(from_peer, cf.hash);
                }
                NetPacket::Ack {
                    player_id,
                    contiguous_tick,
                } => {
                    if player_id != from_peer {
                        self.stats.packets_ignored = self.stats.packets_ignored.saturating_add(1);
                        continue;
                    }
                    self.peer_ack_tick
                        .entry(from_peer)
                        .and_modify(|prev| {
                            if contiguous_tick > *prev {
                                *prev = contiguous_tick;
                            }
                        })
                        .or_insert(contiguous_tick);
                }
                NetPacket::Ping { seq, sent_ms } => {
                    if let Ok(encoded) = encode_packet(&NetPacket::Pong { seq, sent_ms }) {
                        let _ = self.transport.send(from_peer, &encoded);
                        self.stats.packets_sent = self.stats.packets_sent.saturating_add(1);
                    }
                }
                NetPacket::Pong { .. } => {}
            }
        }

        earliest_misprediction
    }

    fn advance_contiguous_confirmed(&mut self, player_id: u8) {
        let mut next = self
            .peer_contiguous_confirmed
            .get(&player_id)
            .copied()
            .flatten()
            .map_or(Tick::ZERO, Tick::next);
        while self
            .confirmed_inputs
            .get(&next)
            .is_some_and(|m| m.contains_key(&player_id))
        {
            self.peer_contiguous_confirmed.insert(player_id, Some(next));
            next = next.next();
        }
    }

    fn resolve_inputs_for_tick(&self, tick: Tick) -> Vec<InputFrame> {
        let mut out = Vec::with_capacity(self.config.num_players as usize);
        for p in 0..self.config.num_players {
            let frame = if let Some(confirmed) =
                self.confirmed_inputs.get(&tick).and_then(|m| m.get(&p))
            {
                *confirmed
            } else {
                self.predict_input(p, tick)
            };
            out.push(frame);
        }
        out
    }

    fn predict_input(&self, player_id: u8, tick: Tick) -> InputFrame {
        // Repeat the last confirmed frame strictly before `tick` (ADR-0012 §2.1).
        for (&t, map) in self.confirmed_inputs.range(..tick).rev() {
            let _ = t;
            if let Some(&frame) = map.get(&player_id) {
                return frame;
            }
        }
        InputFrame::neutral(player_id)
    }

    fn record_applied_inputs(&mut self, tick: Tick, inputs: &[InputFrame]) {
        let map = self.applied_inputs.entry(tick).or_default();
        map.clear();
        for &f in inputs {
            map.insert(f.player_id, f);
        }
    }

    fn rollback_and_replay(&mut self, target_tick: Tick) -> Result<RollbackEvent, NetError> {
        let from_tick = self.sim.tick();
        let depth = from_tick.as_u64().saturating_sub(target_tick.as_u64()) as u32;

        self.sim
            .rewind(target_tick)
            .map_err(|source| NetError::Sim {
                tick: target_tick,
                source,
            })?;

        let prev_suppressed = self.cue_buffer.suppressed_count();
        while self.sim.tick() < from_tick {
            let t = self.sim.tick();
            let inputs = self.resolve_inputs_for_tick(t);
            self.record_applied_inputs(t, &inputs);
            let report = self.sim.step(&inputs);
            self.tick_hashes.insert(report.tick, report.hash);
            self.cue_buffer.record_batch(report.presentation_cues);
        }
        let suppressed_delta = self.cue_buffer.suppressed_count() - prev_suppressed;

        self.stats.rollbacks_executed = self.stats.rollbacks_executed.saturating_add(1);
        self.stats.ticks_replayed = self.stats.ticks_replayed.saturating_add(u64::from(depth));
        self.stats.cues_suppressed = self.stats.cues_suppressed.saturating_add(suppressed_delta);
        if depth > self.stats.max_rollback_depth {
            self.stats.max_rollback_depth = depth;
        }
        if depth > self.config.max_rollback_ticks {
            self.stats.over_budget_rollbacks = self.stats.over_budget_rollbacks.saturating_add(1);
        }

        Ok(RollbackEvent::RollbackExecuted {
            from_tick: from_tick.as_u64(),
            to_tick: target_tick.as_u64(),
            depth,
        })
    }

    fn send_local_inputs(&mut self) -> Result<(), NetError> {
        let Some(latest) = self.last_local_input_tick else {
            return Ok(());
        };
        let redundancy = u64::from(self.config.input_redundancy_frames);
        let max_span = MAX_REDUNDANT_FRAMES_PER_PACKET as u64;
        let local_id = self.config.local_player_id;

        for peer_id in 0..self.config.num_players {
            if peer_id == local_id {
                continue;
            }
            let redundant_start = latest.as_u64().saturating_sub(redundancy.saturating_sub(1));
            let ack_start = self
                .peer_ack_tick
                .get(&peer_id)
                .map_or(0, |t| t.as_u64().saturating_add(1));
            let floor = latest.as_u64().saturating_sub(max_span.saturating_sub(1));
            let start = redundant_start.min(ack_start).max(floor);

            let mut frames = Vec::with_capacity((latest.as_u64() - start + 1) as usize);
            let mut actual_start = None;
            for tick_val in start..=latest.as_u64() {
                let t = Tick::new(tick_val);
                if let Some(&frame) = self.confirmed_inputs.get(&t).and_then(|m| m.get(&local_id))
                {
                    if actual_start.is_none() {
                        actual_start = Some(t);
                    }
                    frames.push(frame);
                } else if actual_start.is_some() {
                    break;
                }
            }

            if let Some(start_tick) = actual_start {
                let pkt = NetPacket::Input(InputPacket {
                    player_id: local_id,
                    start_tick,
                    ack_tick: self
                        .peer_contiguous_confirmed
                        .get(&peer_id)
                        .copied()
                        .flatten(),
                    frames,
                });
                let bytes = encode_packet(&pkt)?;
                self.transport.send(peer_id, &bytes)?;
                self.stats.packets_sent = self.stats.packets_sent.saturating_add(1);
            }
        }
        Ok(())
    }

    fn update_stall_states(&mut self, events: &mut Vec<RollbackEvent>) {
        let cur = self.sim.tick().as_u64();
        let local_id = self.config.local_player_id;
        let max_stall = u64::from(self.config.max_prediction_stall_ticks);

        for peer_id in 0..self.config.num_players {
            if peer_id == local_id {
                continue;
            }
            let confirmed_frontier = self
                .peer_contiguous_confirmed
                .get(&peer_id)
                .copied()
                .flatten()
                .map_or(0, |t| t.as_u64().saturating_add(1));
            let missing = cur.saturating_sub(confirmed_frontier);

            if missing > max_stall {
                if self.stalled_peers.insert(peer_id) {
                    events.push(RollbackEvent::PeerStalled {
                        player_id: peer_id,
                        missing_ticks: missing as u32,
                    });
                }
            } else if self.stalled_peers.remove(&peer_id) {
                events.push(RollbackEvent::PeerReconnected { player_id: peer_id });
            }
        }
    }

    fn process_checksums(&mut self, events: &mut Vec<RollbackEvent>) -> Result<(), NetError> {
        let confirmed_state = self.confirmed_state_tick();
        let interval = u64::from(self.config.sync_check_interval_ticks);
        let local_id = self.config.local_player_id;

        // Broadcast local checksums for newly confirmed sync check ticks.
        while self.next_sync_tick <= confirmed_state {
            let sync_tick = self.next_sync_tick;
            self.next_sync_tick = self.next_sync_tick.saturating_add(interval);

            if let Some(&hash) = self.tick_hashes.get(&sync_tick) {
                self.local_checksums.insert(sync_tick, hash);
                let frame = ChecksumFrame {
                    player_id: local_id,
                    tick: sync_tick,
                    hash,
                };
                let bytes = encode_packet(&NetPacket::Checksum(frame))?;
                for peer_id in 0..self.config.num_players {
                    if peer_id == local_id {
                        continue;
                    }
                    self.transport.send(peer_id, &bytes)?;
                    self.stats.packets_sent = self.stats.packets_sent.saturating_add(1);
                }
                self.stats.checksums_sent = self.stats.checksums_sent.saturating_add(1);
            }
        }

        // Compare local vs received remote checksums for each sync tick.
        let local_entries: Vec<(Tick, StateHash)> = self
            .local_checksums
            .iter()
            .map(|(&t, &h)| (t, h))
            .collect();
        for (sync_tick, local_hash) in local_entries {
            let Some(remotes) = self.remote_checksums.get(&sync_tick) else {
                continue;
            };
            let remote_list: Vec<(u8, StateHash)> =
                remotes.iter().map(|(&p, &h)| (p, h)).collect();
            for (remote_id, remote_hash) in remote_list {
                if self.verified_checksum_pairs.contains(&(sync_tick, remote_id)) {
                    continue;
                }
                if local_hash == remote_hash {
                    self.verified_checksum_pairs.insert((sync_tick, remote_id));
                } else if self.emitted_desync_pairs.insert((sync_tick, remote_id)) {
                    let repro_bundle = self.build_repro_bundle(sync_tick, local_hash, remote_hash);
                    self.last_desync_diff = self
                        .last_ok_checksum_tick
                        .and_then(|ok_t| self.sim.diff(ok_t, sync_tick, DiffMode::Strict, 32).ok());
                    self.stats.desyncs_detected = self.stats.desyncs_detected.saturating_add(1);
                    events.push(RollbackEvent::DesyncDetected {
                        tick: sync_tick.as_u64(),
                        local_hash,
                        remote_hash,
                        repro_bundle,
                    });
                }
            }

            let expected_remotes = usize::from(self.config.num_players - 1);
            let ok_count = (0..self.config.num_players)
                .filter(|&p| p != local_id)
                .filter(|&p| self.verified_checksum_pairs.contains(&(sync_tick, p)))
                .count();
            if ok_count == expected_remotes && self.emitted_ok_ticks.insert(sync_tick) {
                self.last_ok_checksum_tick = Some(
                    self.last_ok_checksum_tick
                        .map_or(sync_tick, |prev| prev.max(sync_tick)),
                );
                self.stats.checksums_ok = self.stats.checksums_ok.saturating_add(1);
                events.push(RollbackEvent::ChecksumOk {
                    tick: sync_tick.as_u64(),
                    hash: local_hash,
                });
            }
        }

        Ok(())
    }

    fn build_repro_bundle(
        &self,
        mismatch_tick: Tick,
        local_hash: StateHash,
        remote_hash: StateHash,
    ) -> NetReproBundle {
        let mut inputs = Vec::new();
        for (&tick, map) in self.confirmed_inputs.range(..=mismatch_tick) {
            for (&player_id, &frame) in map {
                let mut f = frame;
                f.player_id = player_id;
                inputs.push(ReplayInputEntry::from_frame(tick, f));
            }
        }
        NetReproBundle {
            format_version: NETREPRO_FORMAT_VERSION,
            seed: self.seed,
            spec_hash: self.spec_hash.clone(),
            num_players: self.config.num_players,
            rollback_config: self.config.to_repro_config(),
            fault_profile: self.fault_profile,
            mismatch_tick: mismatch_tick.as_u64(),
            inputs,
            local_hash: local_hash.to_hex(),
            remote_hash: remote_hash.to_hex(),
        }
    }

    fn prune_history(&mut self) {
        let confirmed_state = self.confirmed_state_tick();
        let retention = u64::from(self.config.sync_check_interval_ticks)
            .max(u64::from(self.config.max_prediction_stall_ticks))
            .max(MAX_REDUNDANT_FRAMES_PER_PACKET as u64)
            .saturating_mul(2);

        let min_keep = confirmed_state
            .as_u64()
            .saturating_sub(retention);
        let min_keep_tick = Tick::new(min_keep);

        // Keep applied_inputs only for potentially unconfirmed ticks.
        self.applied_inputs.retain(|&t, _| t >= confirmed_state.saturating_sub(1));
        self.confirmed_inputs.retain(|&t, _| t >= min_keep_tick);
        self.tick_hashes.retain(|&t, _| t >= min_keep_tick);
        self.cue_buffer
            .prune_before(confirmed_state.saturating_sub(u64::from(self.config.max_rollback_ticks)));

        // Retain checksum maps only for ticks that haven't been cleared past retention.
        self.local_checksums.retain(|&t, _| t >= min_keep_tick);
        self.remote_checksums.retain(|&t, _| t >= min_keep_tick);
        self.verified_checksum_pairs
            .retain(|&(t, _)| t >= min_keep_tick);
        self.emitted_ok_ticks.retain(|&t| t >= min_keep_tick);
        self.emitted_desync_pairs
            .retain(|&(t, _)| t >= min_keep_tick);
    }
}
