//! Multi-peer rollback & late-join `SpectatorSession` soak tests (`xtarget4.udp_webrtc_soak`).
//!
//! Covers:
//! 1. Default-feature deterministic `SimFaultMesh` + `RollbackSession` + late-join `SpectatorSession`
//!    soak over 360 ticks with `SnapshotCatchupFrame` (`AES1`) integrity verification.
//! 2. Feature-gated (`udp-transport`) loopback `UdpTransport` multi-peer `RollbackSession` +
//!    late-join `SpectatorSession` soak (gracefully skips socket binding if the OS sandbox denies
//!    loopback UDP bind while still exercising `UdpTransport` types).

use std::collections::BTreeMap;

use aetheria_ecs::{DiffMode, EntityId, WorldDiff};
use aetheria_math::{StateHash, StateHasher, Tick};
use aetheria_net::{
    FaultProfile, RollbackConfig, RollbackSession, SimFaultMesh, SnapshotCatchupFrame,
    SpectatorSession, SpectatorStatus,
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
