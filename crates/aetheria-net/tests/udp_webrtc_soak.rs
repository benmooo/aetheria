//! Multi-peer rollback & late-join `SpectatorSession` soak tests (`xtarget4.udp_webrtc_soak`).
//!
//! Covers:
//! 1. Default-feature deterministic `SimFaultMesh` + `RollbackSession` + late-join `SpectatorSession`
//!    soak over 360 ticks with `SnapshotCatchupFrame` (`AES1`) integrity verification.
//! 2. Deterministic `reconnect_resync_soak`: fault-mesh partition/stall/reconnect, rollback
//!    resync to ground truth, spectator catch-up checksum replay, and fresh-snapshot recovery.
//! 3. Feature-gated (`udp-transport`) loopback `UdpTransport` multi-peer `RollbackSession` +
//!    late-join `SpectatorSession` soak (gracefully skips socket binding if the OS sandbox denies
//!    loopback UDP bind while still exercising `UdpTransport` types).

use std::collections::BTreeMap;

use aetheria_ecs::{DiffMode, EntityId, WorldDiff};
use aetheria_math::{StateHash, StateHasher, Tick};
use aetheria_net::{
    FaultProfile, RollbackConfig, RollbackEvent, RollbackSession, RollbackStats, SimFaultMesh,
    SimFaultStats, SnapshotCatchupFrame, SpectatorSession, SpectatorStatus,
};
use aetheria_sim::{
    BUTTON_DASH, BUTTON_PRIMARY, InputFrame, PresentationCue, RewindReport, RunReport, RunRequest,
    SimError, SimRunner, StepReport,
};
use serde::{Deserialize, Serialize};

const SOAK_SCHEMA_HASH: [u8; 32] = [0xA4; 32];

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
        let mut h = StateHasher::new();
        h.update_bytes(b"aetheria-soak-sim-v1");
        h.update_u64(self.tick.as_u64());
        for i in 0..self.num_players {
            h.update_i64(i64::from(self.positions[i].0));
            h.update_i64(i64::from(self.positions[i].1));
            h.update_u32(self.dash_counts[i]);
            h.update_u32(self.fire_counts[i]);
        }
        h.finalize()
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
        let mut cues = Vec::new();
        for f in sorted {
            let idx = usize::from(f.player_id);
            if idx >= self.num_players {
                continue;
            }
            let speed = if f.is_dash() { 3 } else { 1 };
            self.positions[idx].0 = self.positions[idx]
                .0
                .wrapping_add(i32::from(f.move_x) * speed);
            self.positions[idx].1 = self.positions[idx]
                .1
                .wrapping_add(i32::from(f.move_y) * speed);
            if f.is_dash() {
                self.dash_counts[idx] = self.dash_counts[idx].wrapping_add(1);
                cues.push(PresentationCue::new(
                    step_tick,
                    "camera_shake",
                    Some(EntityId::new(idx as u32, 0)),
                    self.positions[idx].0 as f32,
                    self.positions[idx].1 as f32,
                    1.0,
                ));
            }
            if f.is_primary() {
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
            presentation_cues: cues,
            violations: Vec::new(),
            entity_count: self.num_players as u32,
        }
    }

    fn run(&mut self, req: &RunRequest) -> RunReport {
        let start_tick = self.tick;
        let mut tick_hashes = Vec::new();
        for _ in 0..req.ticks {
            let frames = req.inputs.frames_at(self.tick);
            let r = self.step(&frames);
            tick_hashes.push((r.tick, r.hash));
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
        self.snapshots.retain(|&t, _| t <= target_tick);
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
        _max: usize,
    ) -> Result<WorldDiff, SimError> {
        let hash_a = self
            .snapshots
            .get(&tick_a)
            .map_or(StateHash::ZERO, |(_, h)| *h);
        let hash_b = self
            .snapshots
            .get(&tick_b)
            .map_or(StateHash::ZERO, |(_, h)| *h);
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

#[test]
fn rollback_fault_mesh_and_late_join_spectator_soak() {
    let cfg0 = RollbackConfig {
        sync_check_interval_ticks: 20,
        ..RollbackConfig::for_peer(2, 0)
    };
    let cfg1 = RollbackConfig {
        sync_check_interval_ticks: 20,
        ..RollbackConfig::for_peer(2, 1)
    };
    let profile = FaultProfile {
        rtt_ms: 40,
        jitter_ms: 15,
        drop_pct: 5.0,
        reorder_pct: 3.0,
        duplicate_pct: 2.0,
    };
    let mesh = SimFaultMesh::new(2, 0xC0FF_EE42, profile).expect("fault mesh");
    let t0 = mesh.create_transport(0).expect("peer 0 transport");
    let t1 = mesh.create_transport(1).expect("peer 1 transport");

    let mut p0 = RollbackSession::new(SoakSim::new(2, 64), t0, cfg0).expect("peer 0 session");
    let mut p1 = RollbackSession::new(SoakSim::new(2, 64), t1, cfg1).expect("peer 1 session");

    let total_ticks: u64 = 360;
    let join_tick: u64 = 180;
    let mut catchup_encoded: Option<Vec<u8>> = None;
    let mut recorded_inputs: Vec<(u64, InputFrame, InputFrame)> = Vec::new();
    let mut expected_hashes: BTreeMap<u64, StateHash> = BTreeMap::new();

    // Also run a ground-truth lockstep sim to supply confirmed inputs & snapshot payload.
    let mut truth = SoakSim::new(2, 64);
    for t in 0..total_ticks {
        let i0 = synthetic_input(t, 0);
        let i1 = synthetic_input(t, 1);
        recorded_inputs.push((t, i0, i1));
        let r = truth.step(&[i0, i1]);
        expected_hashes.insert(r.tick.as_u64(), r.hash);
        if r.tick.as_u64() == join_tick {
            let payload = postcard::to_allocvec(&truth.to_snapshot()).expect("encode snapshot");
            let frame = SnapshotCatchupFrame::new(join_tick, payload, SOAK_SCHEMA_HASH);
            assert!(frame.verify_integrity());
            catchup_encoded = Some(frame.encode_bytes().expect("encode AES1 frame"));
        }

        mesh.advance_tick();
        let _ = p0.advance_tick(i0).expect("p0 advance");
        let _ = p1.advance_tick(i1).expect("p1 advance");
    }

    for _ in 0..30 {
        mesh.advance_tick();
        let _ = p0.poll_network().expect("p0 poll");
        let _ = p1.poll_network().expect("p1 poll");
    }

    assert_eq!(p0.stats().desyncs_detected, 0);
    assert_eq!(p1.stats().desyncs_detected, 0);
    assert!(p0.stats().packets_received > 0 || p1.stats().packets_received > 0);

    // Late-join SpectatorSession decodes AES1 snapshot at tick 180 and catches up to tick 360.
    let decoded = SnapshotCatchupFrame::decode_bytes(
        catchup_encoded.as_deref().expect("catchup frame captured"),
    )
    .expect("decode AES1 catchup frame");
    assert!(decoded.verify_integrity());
    let mut spectator = SpectatorSession::new();
    assert_eq!(spectator.status(), SpectatorStatus::WaitingForSnapshot);
    spectator
        .apply_catchup_frame(decoded.clone(), SOAK_SCHEMA_HASH)
        .expect("apply catchup frame");

    let mut spec_sim = SoakSim::new(2, 64);
    let snap: SoakSnapshot =
        postcard::from_bytes(&decoded.snapshot_bytes).expect("decode snapshot payload");
    spec_sim.load_snapshot(&snap);
    spec_sim.push_snapshot();
    assert_eq!(spec_sim.tick().as_u64(), join_tick);

    for (t, i0, i1) in recorded_inputs
        .into_iter()
        .filter(|(t, _, _)| *t >= join_tick)
    {
        spectator.queue_confirmed_inputs(
            t + 1,
            vec![
                (0, postcard::to_allocvec(&i0).expect("i0")),
                (1, postcard::to_allocvec(&i1).expect("i1")),
            ],
        );
        spectator.record_expected_checksum(t + 1, expected_hashes[&(t + 1)]);
        let _ = spectator.advance_tick().expect("advance spectator");
        let step = spec_sim.step(&[i0, i1]);
        let status = spectator.verify_checksum(step.tick.as_u64(), step.hash);
        assert!(
            !matches!(status, SpectatorStatus::Desynced { .. }),
            "spectator desynced at tick {}: {status:?}",
            step.tick.as_u64()
        );
    }

    assert_eq!(
        spectator.status(),
        SpectatorStatus::Live { tick: total_ticks }
    );
    assert_eq!(
        spec_sim.state_hash().expect("spectator final hash"),
        truth.state_hash().expect("truth final hash")
    );
}

#[derive(Default)]
struct ReconnectEventTally {
    stalled_peer1: u64,
    reconnected_peer1: u64,
    checksum_ok: u64,
}

impl ReconnectEventTally {
    fn absorb(&mut self, peer: u8, events: &[RollbackEvent]) {
        for ev in events {
            match ev {
                RollbackEvent::PeerStalled { player_id: 1, .. } => {
                    self.stalled_peer1 += 1;
                }
                RollbackEvent::PeerReconnected { player_id: 1 } => {
                    self.reconnected_peer1 += 1;
                }
                RollbackEvent::ChecksumOk { .. } => {
                    self.checksum_ok += 1;
                }
                RollbackEvent::DesyncDetected {
                    tick,
                    local_hash,
                    remote_hash,
                    ..
                } => {
                    panic!(
                        "unexpected desync on peer {peer} at tick {tick}: {local_hash} vs {remote_hash}"
                    );
                }
                RollbackEvent::RollbackExecuted { .. }
                | RollbackEvent::PeerStalled { .. }
                | RollbackEvent::PeerReconnected { .. } => {}
            }
        }
    }
}

#[derive(Debug, Eq, PartialEq)]
struct ReconnectResyncSummary {
    final_tick: u64,
    peer_hashes: [StateHash; 2],
    truth_hash: StateHash,
    peer_stats: [RollbackStats; 2],
    stalled_peer1_events: u64,
    reconnected_peer1_events: u64,
    checksum_ok_events: u64,
    fault_stats: SimFaultStats,
    spectator_hash: StateHash,
    spectator_tick: u64,
}

fn run_reconnect_resync_scenario(seed: u64) -> ReconnectResyncSummary {
    const TOTAL_TICKS: u64 = 120;
    const CONNECTED_TICKS: u64 = 60;
    const SPECTATOR_START_TICK: u64 = 80;

    let profile = FaultProfile {
        rtt_ms: 40,
        jitter_ms: 15,
        drop_pct: 4.0,
        reorder_pct: 2.0,
        duplicate_pct: 1.0,
    };

    // Ground-truth lockstep simulation with zero input delay mapping: session tick `t`
    // consumes `synthetic_input(t, player_id)` for every peer.
    let mut truth = SoakSim::new(2, 128);
    let mut recorded_inputs: Vec<(u64, InputFrame, InputFrame)> =
        Vec::with_capacity(TOTAL_TICKS as usize);
    let mut truth_hashes: Vec<StateHash> = Vec::with_capacity((TOTAL_TICKS as usize) + 1);
    truth_hashes.push(truth.state_hash().expect("truth initial hash"));
    let mut spectator_start_snapshot: Option<SoakSnapshot> = None;
    for t in 0..TOTAL_TICKS {
        let i0 = synthetic_input(t, 0);
        let i1 = synthetic_input(t, 1);
        recorded_inputs.push((t, i0, i1));
        let report = truth.step(&[i0, i1]);
        truth_hashes.push(report.hash);
        if report.tick.as_u64() == SPECTATOR_START_TICK {
            spectator_start_snapshot = Some(truth.to_snapshot());
        }
    }
    let final_truth_snapshot = truth.to_snapshot();
    assert_eq!(truth.tick(), Tick::new(TOTAL_TICKS));
    let truth_hash = truth.state_hash().expect("truth final hash");

    let mesh = SimFaultMesh::new(2, seed, profile).expect("fault mesh");
    let make_cfg = |local_player_id: u8| RollbackConfig {
        input_delay_ticks: 0,
        max_rollback_ticks: 16,
        max_prediction_stall_ticks: 6,
        sync_check_interval_ticks: 20,
        ..RollbackConfig::for_peer(2, local_player_id)
    };
    let mut p0 = RollbackSession::new(
        SoakSim::new(2, 128),
        mesh.create_transport(0).expect("peer 0 transport"),
        make_cfg(0),
    )
    .expect("peer 0 session")
    .with_seed(seed)
    .with_fault_profile(profile);
    let mut p1 = RollbackSession::new(
        SoakSim::new(2, 128),
        mesh.create_transport(1).expect("peer 1 transport"),
        make_cfg(1),
    )
    .expect("peer 1 session")
    .with_seed(seed)
    .with_fault_profile(profile);

    let mut tally = ReconnectEventTally::default();

    // Phase A: connected fault-mesh ticks on both peers.
    let connected_tick = Tick::new(CONNECTED_TICKS);
    for _ in 0..(CONNECTED_TICKS * 4) {
        if p0.tick() < connected_tick {
            let evs = p0
                .advance_tick(synthetic_input(p0.tick().as_u64(), 0))
                .expect("p0 connected advance");
            tally.absorb(0, &evs);
        } else {
            let evs = p0.poll_network().expect("p0 connected poll");
            tally.absorb(0, &evs);
        }
        if p1.tick() < connected_tick {
            let evs = p1
                .advance_tick(synthetic_input(p1.tick().as_u64(), 1))
                .expect("p1 connected advance");
            tally.absorb(1, &evs);
        } else {
            let evs = p1.poll_network().expect("p1 connected poll");
            tally.absorb(1, &evs);
        }
        mesh.advance_tick();
        if p0.tick() >= connected_tick
            && p1.tick() >= connected_tick
            && p0.confirmed_state_tick() >= connected_tick
            && p1.confirmed_state_tick() >= connected_tick
        {
            break;
        }
    }
    assert_eq!(p0.tick(), connected_tick);
    assert_eq!(p1.tick(), connected_tick);
    assert_eq!(p0.confirmed_state_tick(), connected_tick);
    assert_eq!(p1.confirmed_state_tick(), connected_tick);
    assert_eq!(p0.stats().desyncs_detected, 0);
    assert_eq!(p1.stats().desyncs_detected, 0);
    assert_eq!(tally.reconnected_peer1, 0);

    // Phase B: partition peer 1 (advance no ticks / never poll it) until peer 0 stalls.
    let stalled_before = tally.stalled_peer1;
    for _ in 0..40 {
        let evs = p0
            .advance_tick(synthetic_input(p0.tick().as_u64(), 0))
            .expect("p0 partition advance");
        tally.absorb(0, &evs);
        mesh.advance_tick();
        if p0.is_stalled() {
            break;
        }
    }
    assert!(
        p0.is_stalled(),
        "peer 0 should stall while peer 1 is partitioned"
    );
    assert!(
        tally.stalled_peer1 > stalled_before,
        "expected PeerStalled for peer 1"
    );
    assert_eq!(
        p1.tick(),
        connected_tick,
        "partitioned peer must not advance"
    );
    let stalled_tick = p0.tick();
    let stall_ticks_before = p0.stats().stall_ticks;
    for _ in 0..6 {
        let evs = p0
            .advance_tick(synthetic_input(p0.tick().as_u64(), 0))
            .expect("p0 stalled advance");
        tally.absorb(0, &evs);
        mesh.advance_tick();
        assert_eq!(
            p0.tick(),
            stalled_tick,
            "stalled peer must not advance past the stall boundary"
        );
    }
    assert!(p0.stats().stall_ticks > stall_ticks_before);
    assert!(p0.stats().stall_ticks >= 6);
    assert_eq!(p0.stats().desyncs_detected, 0);
    assert_eq!(p1.stats().desyncs_detected, 0);

    // Phase C: reconnect peer 1 and resync both peers to the ground-truth final tick.
    let total_tick = Tick::new(TOTAL_TICKS);
    let reconnected_before = tally.reconnected_peer1;
    let mut converged = false;
    for _ in 0..(TOTAL_TICKS * 16) {
        if p0.tick() < total_tick {
            let evs = p0
                .advance_tick(synthetic_input(p0.tick().as_u64(), 0))
                .expect("p0 reconnect advance");
            tally.absorb(0, &evs);
        } else {
            let evs = p0.poll_network().expect("p0 reconnect poll");
            tally.absorb(0, &evs);
        }
        if p1.tick() < total_tick {
            let evs = p1
                .advance_tick(synthetic_input(p1.tick().as_u64(), 1))
                .expect("p1 reconnect advance");
            tally.absorb(1, &evs);
        } else {
            let evs = p1.poll_network().expect("p1 reconnect poll");
            tally.absorb(1, &evs);
        }
        mesh.advance_tick();
        if p0.tick() >= total_tick
            && p1.tick() >= total_tick
            && p0.confirmed_state_tick() >= total_tick
            && p1.confirmed_state_tick() >= total_tick
        {
            converged = true;
            break;
        }
    }
    assert!(converged, "peers failed to converge after reconnect");

    for _ in 0..80 {
        mesh.advance_tick();
        let evs = p0.poll_network().expect("p0 drain poll");
        tally.absorb(0, &evs);
        let evs = p1.poll_network().expect("p1 drain poll");
        tally.absorb(1, &evs);
    }

    assert!(
        tally.reconnected_peer1 > reconnected_before,
        "expected PeerReconnected for peer 1"
    );
    assert!(!p0.is_stalled(), "peer 0 should unstall after reconnect");
    assert!(!p1.is_stalled(), "peer 1 should unstall after reconnect");
    assert_eq!(p0.tick(), total_tick);
    assert_eq!(p1.tick(), total_tick);
    assert_eq!(p0.stats().desyncs_detected, 0);
    assert_eq!(p1.stats().desyncs_detected, 0);
    assert!(tally.checksum_ok > 0, "expected ChecksumOk events");
    assert!(
        p0.stats().rollbacks_executed + p1.stats().rollbacks_executed > 0,
        "expected rollback replay during reconnect resync"
    );

    let h0 = p0.hash_at(total_tick).expect("peer 0 final hash retained");
    let h1 = p1.hash_at(total_tick).expect("peer 1 final hash retained");
    assert_eq!(h0, h1, "peers diverged after reconnect/resync");
    assert_eq!(h0, truth_hash, "peer 0 hash diverged from ground truth");
    assert_eq!(h1, truth_hash, "peer 1 hash diverged from ground truth");

    // Phase D: post-reconnect spectator catch-up from a fresh ground-truth snapshot.
    let start_snapshot = spectator_start_snapshot.expect("spectator start snapshot captured");
    let payload = postcard::to_allocvec(&start_snapshot).expect("encode spectator snapshot");
    let frame = SnapshotCatchupFrame::new(SPECTATOR_START_TICK, payload, SOAK_SCHEMA_HASH);
    assert!(frame.verify_integrity());
    let encoded = frame.encode_bytes().expect("encode AES1 catchup frame");
    let decoded = SnapshotCatchupFrame::decode_bytes(&encoded).expect("decode AES1 catchup frame");
    assert!(decoded.verify_integrity());

    let mut spectator = SpectatorSession::new();
    assert_eq!(spectator.status(), SpectatorStatus::WaitingForSnapshot);
    spectator
        .apply_catchup_frame(decoded.clone(), SOAK_SCHEMA_HASH)
        .expect("apply catchup frame");
    assert_eq!(
        spectator.status(),
        SpectatorStatus::Live {
            tick: SPECTATOR_START_TICK
        }
    );

    let mut spec_sim = SoakSim::new(2, 128);
    let snap: SoakSnapshot =
        postcard::from_bytes(&decoded.snapshot_bytes).expect("decode snapshot payload");
    spec_sim.load_snapshot(&snap);
    spec_sim.push_snapshot();
    assert_eq!(spec_sim.tick().as_u64(), SPECTATOR_START_TICK);

    for (t, i0, i1) in recorded_inputs
        .iter()
        .copied()
        .filter(|(t, _, _)| *t >= SPECTATOR_START_TICK)
    {
        spectator.queue_confirmed_inputs(
            t + 1,
            vec![
                (0, postcard::to_allocvec(&i0).expect("encode i0")),
                (1, postcard::to_allocvec(&i1).expect("encode i1")),
            ],
        );
        spectator.record_expected_checksum(t + 1, truth_hashes[(t + 1) as usize]);
        let (adv_tick, _) = spectator.advance_tick().expect("advance spectator");
        assert_eq!(adv_tick, t + 1);
        let step = spec_sim.step(&[i0, i1]);
        let status = spectator.verify_checksum(step.tick.as_u64(), step.hash);
        assert!(
            !matches!(status, SpectatorStatus::Desynced { .. }),
            "spectator desynced at tick {}: {status:?}",
            step.tick.as_u64()
        );
    }
    assert_eq!(
        spectator.status(),
        SpectatorStatus::Live { tick: TOTAL_TICKS }
    );
    let spectator_hash = spec_sim.state_hash().expect("spectator final hash");
    assert_eq!(spectator_hash, truth_hash);

    // A desynced spectator recovers when handed a fresh verified catch-up frame.
    let mut recovering = SpectatorSession::new();
    recovering
        .apply_catchup_frame(decoded, SOAK_SCHEMA_HASH)
        .expect("apply recovery baseline frame");
    let (t_start, i0_start, i1_start) = recorded_inputs[SPECTATOR_START_TICK as usize];
    recovering.queue_confirmed_inputs(
        t_start + 1,
        vec![
            (
                0,
                postcard::to_allocvec(&i0_start).expect("encode recovery i0"),
            ),
            (
                1,
                postcard::to_allocvec(&i1_start).expect("encode recovery i1"),
            ),
        ],
    );
    recovering.record_expected_checksum(
        t_start + 1,
        StateHash::from(blake3::hash(b"forced-spectator-desync")),
    );
    let (recovery_tick, _) = recovering
        .advance_tick()
        .expect("advance desyncing spectator");
    assert_eq!(recovery_tick, SPECTATOR_START_TICK + 1);
    let mut recovery_sim = SoakSim::new(2, 128);
    recovery_sim.load_snapshot(&snap);
    recovery_sim.push_snapshot();
    let recovery_step = recovery_sim.step(&[i0_start, i1_start]);
    let recovery_status =
        recovering.verify_checksum(recovery_step.tick.as_u64(), recovery_step.hash);
    assert!(matches!(
        recovery_status,
        SpectatorStatus::Desynced {
            tick,
            ..
        } if tick == SPECTATOR_START_TICK + 1
    ));
    assert_eq!(recovering.advance_tick(), None);

    let final_payload =
        postcard::to_allocvec(&final_truth_snapshot).expect("encode final snapshot");
    let fresh_frame = SnapshotCatchupFrame::new(TOTAL_TICKS, final_payload, SOAK_SCHEMA_HASH);
    assert!(fresh_frame.verify_integrity());
    recovering
        .apply_catchup_frame(fresh_frame, SOAK_SCHEMA_HASH)
        .expect("apply fresh recovery frame");
    assert_eq!(
        recovering.status(),
        SpectatorStatus::Live { tick: TOTAL_TICKS }
    );
    assert_eq!(recovering.current_tick(), TOTAL_TICKS);
    assert_eq!(recovering.buffered_tick_count(), 0);

    ReconnectResyncSummary {
        final_tick: TOTAL_TICKS,
        peer_hashes: [h0, h1],
        truth_hash,
        peer_stats: [p0.stats(), p1.stats()],
        stalled_peer1_events: tally.stalled_peer1,
        reconnected_peer1_events: tally.reconnected_peer1,
        checksum_ok_events: tally.checksum_ok,
        fault_stats: mesh.stats(),
        spectator_hash,
        spectator_tick: TOTAL_TICKS,
    }
}

#[test]
fn reconnect_resync_soak() {
    let first = run_reconnect_resync_scenario(0x5EED_5A11);
    let second = run_reconnect_resync_scenario(0x5EED_5A11);
    assert_eq!(
        first, second,
        "reconnect/resync soak must be deterministic for the same seed"
    );
    assert_eq!(first.final_tick, 120);
    assert_eq!(first.peer_hashes[0], first.truth_hash);
    assert_eq!(first.peer_hashes[1], first.truth_hash);
    assert_eq!(first.spectator_hash, first.truth_hash);
    assert_eq!(first.spectator_tick, 120);
    assert!(first.stalled_peer1_events >= 1);
    assert!(first.reconnected_peer1_events >= 1);
    assert!(first.checksum_ok_events >= 1);
    assert_eq!(first.peer_stats[0].desyncs_detected, 0);
    assert_eq!(first.peer_stats[1].desyncs_detected, 0);
    assert!(
        first.fault_stats.packets_dropped > 0 || first.fault_stats.packets_reordered > 0,
        "fault profile should be exercised"
    );
}

#[cfg(all(feature = "udp-transport", not(target_arch = "wasm32")))]
#[test]
fn loopback_udp_transport_rollback_and_spectator_soak() {
    use aetheria_net::UdpTransport;
    use std::net::{IpAddr, Ipv4Addr, SocketAddr};

    let loopback = SocketAddr::new(IpAddr::V4(Ipv4Addr::LOCALHOST), 0);
    let mut t0 = match UdpTransport::bind(loopback) {
        Ok(t) => t,
        Err(err) if err.to_string().contains("Operation not permitted") => {
            eprintln!("skipping loopback UDP socket bind inside sandbox: {err}");
            return;
        }
        Err(err) => panic!("bind UDP peer 0 failed: {err}"),
    };
    let mut t1 = UdpTransport::bind(loopback).expect("bind UDP peer 1");
    let addr0 = t0.local_addr().expect("addr0");
    let addr1 = t1.local_addr().expect("addr1");
    t0.register_peer(1, addr1);
    t1.register_peer(0, addr0);

    let cfg0 = RollbackConfig {
        input_delay_ticks: 1,
        sync_check_interval_ticks: 15,
        ..RollbackConfig::for_peer(2, 0)
    };
    let cfg1 = RollbackConfig {
        input_delay_ticks: 1,
        sync_check_interval_ticks: 15,
        ..RollbackConfig::for_peer(2, 1)
    };
    let mut p0 = RollbackSession::new(SoakSim::new(2, 64), t0, cfg0).expect("udp p0");
    let mut p1 = RollbackSession::new(SoakSim::new(2, 64), t1, cfg1).expect("udp p1");
    let mut truth = SoakSim::new(2, 64);

    for t in 0..120u64 {
        let i0 = synthetic_input(t, 0);
        let i1 = synthetic_input(t, 1);
        let _ = truth.step(&[i0, i1]);
        let _ = p0.advance_tick(i0).expect("udp p0 advance");
        let _ = p1.advance_tick(i1).expect("udp p1 advance");
    }

    assert_eq!(p0.stats().desyncs_detected, 0);
    assert_eq!(p1.stats().desyncs_detected, 0);
    let payload = postcard::to_allocvec(&truth.to_snapshot()).expect("udp snap");
    let catchup = SnapshotCatchupFrame::new(truth.tick().as_u64(), payload, SOAK_SCHEMA_HASH);
    let mut spec = SpectatorSession::new();
    spec.apply_catchup_frame(catchup, SOAK_SCHEMA_HASH)
        .expect("udp spectator catchup");
    assert_eq!(
        spec.status(),
        SpectatorStatus::Live {
            tick: truth.tick().as_u64()
        }
    );
}
