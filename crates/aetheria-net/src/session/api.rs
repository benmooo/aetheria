use std::collections::{BTreeMap, BTreeSet};

use aetheria_ecs::{DiffMode, WorldDiff};
use aetheria_math::{StateHash, Tick};
use aetheria_sim::{InputFrame, PresentationCue, SimRunner};

use crate::config::{FaultProfile, RollbackConfig};
use crate::cue_buffer::CueDedupBuffer;
use crate::error::NetError;
use crate::transport::NetTransport;

use super::{RollbackEvent, RollbackSession, RollbackStats};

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
    pub fn advance_tick(
        &mut self,
        local_input: InputFrame,
    ) -> Result<Vec<RollbackEvent>, NetError> {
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
}
