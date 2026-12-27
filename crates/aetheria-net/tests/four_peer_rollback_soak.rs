//! Deterministic 4-peer rollback + fault-mesh + checksum parity + delta resync soak.
//!
//! `four_peer_rollback_soak` runs four rollback sessions sharing a simulated ground-truth
//! 4-player simulation over a lossy/reordering/duplicating `SimFaultMesh`, asserts checksum
//! parity and zero desyncs, then re-syncs a snapshot via `NetSnapshotDelta` and
//! `SnapshotCatchupFrame` and verifies the same seed reproduces identical results.

use std::collections::BTreeMap;

use aetheria_ecs::{DiffMode, WorldDiff};
use aetheria_math::{StateHash, StateHasher, Tick};
use aetheria_net::{
    FaultProfile, RollbackConfig, RollbackEvent, RollbackSession, RollbackStats, SimFaultMesh,
    SimFaultStats, SnapshotCatchupFrame, decode_snapshot_delta, encode_snapshot_delta,
};
use aetheria_sim::{
    BUTTON_DASH, BUTTON_PRIMARY, InputFrame, RewindReport, RunReport, RunRequest, SimError,
    SimRunner, StepReport,
};
use serde::{Deserialize, Serialize};

const TOTAL_TICKS: u64 = 240;
const SNAPSHOT_TICK: u64 = 120;
const INPUT_DELAY_TICKS: u32 = 2;
const SYNC_CHECK_INTERVAL_TICKS: u32 = 15;
const MAX_RETAINED_SNAPSHOTS: usize = 256;
const SOAK_SCHEMA_HASH: [u8; 32] = [0x4F; 32];

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
struct SoakSnapshot {
    tick: u64,
    positions: Vec<(i32, i32)>,
    dash_counts: Vec<u32>,
    fire_counts: Vec<u32>,
}

#[derive(Clone, Debug)]
struct SoakSim {
    num_players: usize,
    tick: Tick,
    positions: Vec<(i32, i32)>,
    dash_counts: Vec<u32>,
    fire_counts: Vec<u32>,
    snapshots: BTreeMap<Tick, (SoakSnapshot, StateHash)>,
    max_retained: usize,
}

impl SoakSim {
    fn new(num_players: usize, max_retained: usize) -> Self {
        let mut sim = Self {
            num_players,
            tick: Tick::ZERO,
            positions: vec![(0, 0); num_players],
            dash_counts: vec![0; num_players],
            fire_counts: vec![0; num_players],
            snapshots: BTreeMap::new(),
            max_retained,
        };
        let snap = sim.to_snapshot();
        let hash = sim.compute_hash();
        sim.snapshots.insert(Tick::ZERO, (snap, hash));
        sim
    }

    fn to_snapshot(&self) -> SoakSnapshot {
        SoakSnapshot {
            tick: self.tick.as_u64(),
            positions: self.positions.clone(),
            dash_counts: self.dash_counts.clone(),
            fire_counts: self.fire_counts.clone(),
        }
    }

    fn load_snapshot(&mut self, snap: &SoakSnapshot) {
        self.tick = Tick::new(snap.tick);
        self.positions = snap.positions.clone();
        self.dash_counts = snap.dash_counts.clone();
        self.fire_counts = snap.fire_counts.clone();
    }

    fn compute_hash(&self) -> StateHash {
        let mut hasher = StateHasher::new();
        hasher.update_bytes(b"aetheria-four-peer-soak-sim-v1");
        hasher.update_u64(self.tick.as_u64());
        for i in 0..self.num_players {
            hasher.update_i64(i64::from(self.positions[i].0));
            hasher.update_i64(i64::from(self.positions[i].1));
            hasher.update_u32(self.dash_counts[i]);
            hasher.update_u32(self.fire_counts[i]);
        }
        hasher.finalize()
    }

    fn push_snapshot(&mut self) {
        let snap = self.to_snapshot();
        let hash = self.compute_hash();
        self.snapshots.insert(self.tick, (snap, hash));
        while self.snapshots.len() > self.max_retained {
            if let Some(&oldest) = self.snapshots.keys().next() {
                self.snapshots.remove(&oldest);
            }
        }
    }
}

impl SimRunner for SoakSim {
    fn tick(&self) -> Tick {
        self.tick
    }

    fn state_hash(&self) -> Result<StateHash, SimError> {
        Ok(self.compute_hash())
    }

    fn step(&mut self, inputs: &[InputFrame]) -> StepReport {
        let step_tick = self.tick;
        let mut sorted: Vec<InputFrame> = inputs.iter().copied().map(InputFrame::clamped).collect();
        sorted.sort_by_key(|f| f.player_id);
        for frame in sorted {
            let idx = usize::from(frame.player_id);
            if idx >= self.num_players {
                continue;
            }
            let speed = if frame.is_dash() { 3 } else { 1 };
            self.positions[idx].0 = self.positions[idx]
                .0
                .wrapping_add(i32::from(frame.move_x) * speed);
            self.positions[idx].1 = self.positions[idx]
                .1
                .wrapping_add(i32::from(frame.move_y) * speed);
            if frame.is_dash() {
                self.dash_counts[idx] = self.dash_counts[idx].wrapping_add(1);
            }
            if frame.is_primary() {
                self.fire_counts[idx] = self.fire_counts[idx].wrapping_add(1);
            }
        }
        self.tick = step_tick.next();
        let hash = self.compute_hash();
        self.push_snapshot();
        StepReport {
            tick: self.tick,
            hash,
            events: Vec::new(),
            presentation_cues: Vec::new(),
            violations: Vec::new(),
            entity_count: self.num_players as u32,
        }
    }

    fn run(&mut self, req: &RunRequest) -> RunReport {
        let start_tick = self.tick;
        let mut tick_hashes = Vec::new();
        for _ in 0..req.ticks {
            let frames = req.inputs.frames_at(self.tick);
            let report = self.step(&frames);
            tick_hashes.push((report.tick, report.hash));
        }
        RunReport {
            start_tick,
            end_tick: self.tick,
            final_hash: self.compute_hash(),
            tick_hashes,
            events: Vec::new(),
            presentation_cues: Vec::new(),
            violations: Vec::new(),
            entity_count: self.num_players as u32,
        }
    }

    fn rewind(&mut self, target_tick: Tick) -> Result<RewindReport, SimError> {
        let Some((snap, hash)) = self.snapshots.get(&target_tick).cloned() else {
            return Err(SimError::CheckpointEvicted {
                target: target_tick,
                oldest: self.snapshots.keys().next().copied(),
            });
        };
        self.load_snapshot(&snap);
        self.snapshots.retain(|&tick, _| tick <= target_tick);
        Ok(RewindReport {
            tick: target_tick,
            hash,
            restored_from_checkpoint: target_tick,
            replayed_ticks: 0,
        })
    }

    fn diff(
        &self,
        tick_a: Tick,
        tick_b: Tick,
        _mode: DiffMode,
        _max_entries: usize,
    ) -> Result<WorldDiff, SimError> {
        let hash_a = self
            .snapshots
            .get(&tick_a)
            .map_or(StateHash::ZERO, |(_, hash)| *hash);
        let hash_b = self
            .snapshots
            .get(&tick_b)
            .map_or(StateHash::ZERO, |(_, hash)| *hash);
        Ok(WorldDiff {
            spawned: Vec::new(),
            despawned: Vec::new(),
            modified: Vec::new(),
            omitted_count: 0,
            hash_a,
            hash_b,
        })
    }
}

fn synthetic_input(tick: u64, player_id: u8) -> InputFrame {
    let phase = (tick.wrapping_add(u64::from(player_id) * 17)) % 12;
    let move_x = match phase {
        0..=3 => 1,
        6..=8 => -1,
        _ => 0,
    };
    let move_y = match phase {
        2..=5 => 1,
        9..=11 => -1,
        _ => 0,
    };
    let mut buttons = 0u16;
    if tick.is_multiple_of(9) {
        buttons |= BUTTON_DASH;
    }
    if tick.is_multiple_of(5) {
        buttons |= BUTTON_PRIMARY;
    }
    InputFrame::new(player_id, move_x, move_y, 1000, 0, buttons)
}

#[derive(Debug, Eq, PartialEq)]
struct FourPeerSummary {
    final_tick: u64,
    truth_hash: StateHash,
    peer_final_hashes: [StateHash; 4],
    peer_common_confirmed_hash: StateHash,
    peer_confirmed_ticks: [u64; 4],
    peer_stats: [RollbackStats; 4],
    fault_stats: SimFaultStats,
    snapshot_resync_hash: StateHash,
    delta_len: usize,
    checksum_ok_events: u64,
}

fn absorb_events(peer: usize, events: &[RollbackEvent], checksum_ok_events: &mut u64) {
    for event in events {
        match event {
            RollbackEvent::DesyncDetected {
                tick,
                local_hash,
                remote_hash,
                ..
            } => panic!("peer {peer} desynced at tick {tick}: {local_hash} vs {remote_hash}"),
            RollbackEvent::ChecksumOk { .. } => {
                *checksum_ok_events = checksum_ok_events.saturating_add(1);
            }
            RollbackEvent::RollbackExecuted { .. }
            | RollbackEvent::PeerStalled { .. }
            | RollbackEvent::PeerReconnected { .. } => {}
        }
    }
}

fn run_four_peer_scenario(seed: u64) -> FourPeerSummary {
    let profile = FaultProfile {
        rtt_ms: 40,
        jitter_ms: 12,
        drop_pct: 4.0,
        reorder_pct: 2.0,
        duplicate_pct: 1.5,
    };

    // Ground-truth lockstep simulation. Each peer schedules input at `tick + delay`, so the
    // first `delay` simulated ticks consume neutral prologue inputs and later ticks consume
    // `synthetic_input(t - delay, player)`.
    let mut truth = SoakSim::new(4, MAX_RETAINED_SNAPSHOTS);
    let mut truth_hashes: BTreeMap<u64, StateHash> = BTreeMap::new();
    truth_hashes.insert(0, truth.state_hash().expect("truth initial hash"));
    let mut snapshot_at_120: Option<Vec<u8>> = None;
    for step_index in 0..TOTAL_TICKS {
        let delay = u64::from(INPUT_DELAY_TICKS);
        let inputs: Vec<InputFrame> = (0..4u8)
            .map(|player| {
                if step_index < delay {
                    InputFrame::neutral(player)
                } else {
                    synthetic_input(step_index - delay, player)
                }
            })
            .collect();
        let report = truth.step(&inputs);
        truth_hashes.insert(report.tick.as_u64(), report.hash);
        if report.tick.as_u64() == SNAPSHOT_TICK {
            snapshot_at_120 = Some(
                postcard::to_allocvec(&truth.to_snapshot()).expect("encode truth snapshot 120"),
            );
        }
    }
    assert_eq!(truth.tick(), Tick::new(TOTAL_TICKS));
    let truth_hash = truth.state_hash().expect("truth final hash");

    let mesh = SimFaultMesh::new(4, seed, profile).expect("four-peer fault mesh");
    let mut peers = Vec::with_capacity(4);
    for local_id in 0..4u8 {
        let config = RollbackConfig {
            input_delay_ticks: INPUT_DELAY_TICKS,
            max_rollback_ticks: 16,
            sync_check_interval_ticks: SYNC_CHECK_INTERVAL_TICKS,
            max_prediction_stall_ticks: 24,
            ..RollbackConfig::for_peer(4, local_id)
        };
        let transport = mesh
            .create_transport(local_id)
            .expect("create peer transport");
        let session =
            RollbackSession::new(SoakSim::new(4, MAX_RETAINED_SNAPSHOTS), transport, config)
                .expect("create rollback session")
                .with_seed(seed)
                .with_fault_profile(profile);
        peers.push(session);
    }

    let total_tick = Tick::new(TOTAL_TICKS);
    let mut checksum_ok_events = 0u64;
    let max_iters = (TOTAL_TICKS as usize) * 12;
    let mut iterations = 0usize;
    while iterations < max_iters {
        let settled = peers
            .iter()
            .all(|peer| peer.tick() >= total_tick && peer.confirmed_state_tick() >= total_tick);
        if settled {
            break;
        }
        for (peer_idx, peer) in peers.iter_mut().enumerate() {
            let events = if peer.tick() < total_tick {
                let input = synthetic_input(peer.tick().as_u64(), peer_idx as u8);
                peer.advance_tick(input)
                    .unwrap_or_else(|err| panic!("peer {peer_idx} advance failed: {err}"))
            } else {
                peer.poll_network()
                    .unwrap_or_else(|err| panic!("peer {peer_idx} poll failed: {err}"))
            };
            absorb_events(peer_idx, &events, &mut checksum_ok_events);
        }
        mesh.advance_tick();
        for (peer_idx, peer) in peers.iter_mut().enumerate() {
            let events = peer
                .poll_network()
                .unwrap_or_else(|err| panic!("peer {peer_idx} drain poll failed: {err}"));
            absorb_events(peer_idx, &events, &mut checksum_ok_events);
        }
        iterations += 1;
    }

    let final_ticks: Vec<u64> = peers.iter().map(|peer| peer.tick().as_u64()).collect();
    let confirmed_ticks_before_drain: Vec<u64> = peers
        .iter()
        .map(|peer| peer.confirmed_state_tick().as_u64())
        .collect();
    assert!(
        final_ticks.iter().all(|&tick| tick == TOTAL_TICKS)
            && confirmed_ticks_before_drain
                .iter()
                .all(|&tick| tick == TOTAL_TICKS),
        "four-peer soak did not converge after {iterations} iterations: \
         ticks={final_ticks:?} confirmed={confirmed_ticks_before_drain:?}"
    );

    for _ in 0..90 {
        mesh.advance_tick();
        for (peer_idx, peer) in peers.iter_mut().enumerate() {
            let events = peer
                .poll_network()
                .unwrap_or_else(|err| panic!("peer {peer_idx} final drain failed: {err}"));
            absorb_events(peer_idx, &events, &mut checksum_ok_events);
        }
    }

    let peer_stats: [RollbackStats; 4] = std::array::from_fn(|idx| peers[idx].stats());
    let peer_confirmed_ticks: [u64; 4] =
        std::array::from_fn(|idx| peers[idx].confirmed_state_tick().as_u64());
    let peer_final_hashes: [StateHash; 4] = std::array::from_fn(|idx| {
        let hash = peers[idx]
            .hash_at(total_tick)
            .unwrap_or_else(|| panic!("peer {idx} missing final hash"));
        let live_hash = peers[idx]
            .sim()
            .state_hash()
            .unwrap_or_else(|err| panic!("peer {idx} live hash failed: {err}"));
        assert_eq!(hash, live_hash, "peer {idx} final hash vs live sim hash");
        hash
    });

    let common_confirmed = *peer_confirmed_ticks
        .iter()
        .min()
        .expect("peer confirmed ticks present");
    assert!(
        common_confirmed >= TOTAL_TICKS - u64::from(SYNC_CHECK_INTERVAL_TICKS),
        "common confirmed tick {common_confirmed} too far from final {TOTAL_TICKS}"
    );
    let common_tick = Tick::new(common_confirmed);
    let common_expected = truth_hashes
        .get(&common_confirmed)
        .copied()
        .expect("truth hash at common confirmed tick");
    let peer_common_confirmed_hash = peers[0]
        .hash_at(common_tick)
        .expect("peer 0 common confirmed hash");
    for (idx, peer) in peers.iter().enumerate() {
        let hash = peer
            .hash_at(common_tick)
            .unwrap_or_else(|| panic!("peer {idx} missing hash at {common_confirmed}"));
        assert_eq!(
            hash, common_expected,
            "peer {idx} diverged from truth at confirmed tick {common_confirmed}"
        );
        assert_eq!(
            peer.hash_at(Tick::new(peer_confirmed_ticks[idx]))
                .expect("peer confirmed hash"),
            truth_hashes[&peer_confirmed_ticks[idx]],
            "peer {idx} confirmed hash diverged from truth"
        );
    }

    // Snapshot delta + catchup-frame resync from tick 120 to the final truth snapshot.
    let old_snapshot = snapshot_at_120.expect("snapshot at tick 120 captured");
    let new_snapshot = postcard::to_allocvec(&truth.to_snapshot()).expect("encode final snapshot");
    let old_frame = SnapshotCatchupFrame::new(SNAPSHOT_TICK, old_snapshot, SOAK_SCHEMA_HASH);
    assert!(old_frame.verify_integrity());
    let old_frame_bytes = old_frame.encode_bytes().expect("encode old catchup frame");
    let old_frame_decoded =
        SnapshotCatchupFrame::decode_bytes(&old_frame_bytes).expect("decode old catchup frame");
    assert!(old_frame_decoded.verify_integrity());

    let delta = encode_snapshot_delta(&old_frame_decoded.snapshot_bytes, &new_snapshot)
        .expect("encode snapshot delta");
    let delta_len = delta.len();
    let restored =
        decode_snapshot_delta(&old_frame_decoded.snapshot_bytes, &delta).expect("decode delta");
    assert_eq!(restored, new_snapshot);

    let new_frame = SnapshotCatchupFrame::new(TOTAL_TICKS, restored, SOAK_SCHEMA_HASH);
    assert!(new_frame.verify_integrity());
    let new_frame_bytes = new_frame.encode_bytes().expect("encode new catchup frame");
    let new_frame_decoded =
        SnapshotCatchupFrame::decode_bytes(&new_frame_bytes).expect("decode new catchup frame");
    assert!(new_frame_decoded.verify_integrity());
    let snap: SoakSnapshot = postcard::from_bytes(&new_frame_decoded.snapshot_bytes)
        .expect("decode final resync snapshot");
    let mut resync = SoakSim::new(4, 8);
    resync.load_snapshot(&snap);
    resync.push_snapshot();
    let snapshot_resync_hash = resync.state_hash().expect("resync hash");
    assert_eq!(snapshot_resync_hash, truth_hash);

    FourPeerSummary {
        final_tick: TOTAL_TICKS,
        truth_hash,
        peer_final_hashes,
        peer_common_confirmed_hash,
        peer_confirmed_ticks,
        peer_stats,
        fault_stats: mesh.stats(),
        snapshot_resync_hash,
        delta_len,
        checksum_ok_events,
    }
}

#[test]
fn four_peer_rollback_soak() {
    let seed = 0x4F0E_4D11_u64;
    let first = run_four_peer_scenario(seed);
    let second = run_four_peer_scenario(seed);

    assert_eq!(
        first, second,
        "four-peer rollback soak must be deterministic for the same seed"
    );
    assert_eq!(first.final_tick, TOTAL_TICKS);
    for (idx, hash) in first.peer_final_hashes.iter().enumerate() {
        assert_eq!(
            *hash, first.truth_hash,
            "peer {idx} final hash diverged from ground truth"
        );
    }
    assert_eq!(first.peer_common_confirmed_hash, first.truth_hash);
    assert_eq!(first.snapshot_resync_hash, first.truth_hash);
    for (idx, stats) in first.peer_stats.iter().enumerate() {
        assert_eq!(stats.desyncs_detected, 0, "peer {idx} detected a desync");
        assert!(
            stats.checksums_ok > 0,
            "peer {idx} did not confirm any parity checksums"
        );
    }
    assert!(
        first.peer_stats.iter().map(|s| s.checksums_ok).sum::<u64>() > 0,
        "expected checksum parity across peers"
    );
    assert!(
        first
            .peer_stats
            .iter()
            .map(|s| s.rollbacks_executed)
            .sum::<u64>()
            > 0,
        "fault mesh should trigger rollback replay"
    );
    assert!(first.checksum_ok_events > 0);
    assert!(first.fault_stats.packets_dropped > 0);
    assert!(first.fault_stats.packets_reordered + first.fault_stats.packets_duplicated > 0);
    assert!(
        first.delta_len < 512,
        "final snapshot delta should be compact"
    );
}
