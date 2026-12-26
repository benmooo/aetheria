use std::collections::BTreeMap;

use aetheria_ecs::{DiffMode, EntityId, ModifiedEntry, WorldDiff};
use aetheria_math::{StateHash, StateHasher, Tick};
use aetheria_net::{
    FaultProfile, NetReproBundle, NetTransport, RollbackConfig, RollbackEvent, RollbackSession,
    SimFaultMesh, crate_name, verify_net_repro,
};
use aetheria_sim::{
    BUTTON_DASH, BUTTON_PRIMARY, InputFrame, PresentationCue, RewindReport, RunReport, RunRequest,
    SimError, SimRunner, StepReport,
};
use serde_json::json;

#[derive(Clone, Debug, Eq, PartialEq)]
struct MockSnapshot {
    tick: Tick,
    positions: Vec<(i32, i32)>,
    dash_counts: Vec<u32>,
    fire_counts: Vec<u32>,
    fault_bit: u8,
    hash: StateHash,
}

#[derive(Clone, Debug)]
struct MockSim {
    num_players: usize,
    tick: Tick,
    positions: Vec<(i32, i32)>,
    dash_counts: Vec<u32>,
    fire_counts: Vec<u32>,
    fault_bit: u8,
    inject_desync_at_tick: Option<u64>,
    snapshots: BTreeMap<Tick, MockSnapshot>,
    max_retained: usize,
}

impl MockSim {
    fn new(num_players: usize, max_retained: usize) -> Self {
        let mut sim = Self {
            num_players,
            tick: Tick::ZERO,
            positions: vec![(0, 0); num_players],
            dash_counts: vec![0; num_players],
            fire_counts: vec![0; num_players],
            fault_bit: 0,
            inject_desync_at_tick: None,
            snapshots: BTreeMap::new(),
            max_retained,
        };
        let snap = sim.capture();
        sim.snapshots.insert(Tick::ZERO, snap);
        sim
    }

    fn with_desync_at(mut self, tick: u64) -> Self {
        self.inject_desync_at_tick = Some(tick);
        self
    }

    fn compute_hash(&self) -> StateHash {
        let mut h = StateHasher::new();
        h.update_bytes(b"mock-sim-v1");
        h.update_u64(self.tick.as_u64());
        h.update_u8(self.fault_bit);
        for i in 0..self.num_players {
            h.update_i64(i64::from(self.positions[i].0));
            h.update_i64(i64::from(self.positions[i].1));
            h.update_u32(self.dash_counts[i]);
            h.update_u32(self.fire_counts[i]);
        }
        h.finalize()
    }

    fn capture(&self) -> MockSnapshot {
        MockSnapshot {
            tick: self.tick,
            positions: self.positions.clone(),
            dash_counts: self.dash_counts.clone(),
            fire_counts: self.fire_counts.clone(),
            fault_bit: self.fault_bit,
            hash: self.compute_hash(),
        }
    }

    fn restore(&mut self, snap: &MockSnapshot) {
        self.tick = snap.tick;
        self.positions = snap.positions.clone();
        self.dash_counts = snap.dash_counts.clone();
        self.fire_counts = snap.fire_counts.clone();
        self.fault_bit = snap.fault_bit;
    }

    fn push_snapshot(&mut self, snap: MockSnapshot) {
        self.snapshots.insert(snap.tick, snap);
        while self.snapshots.len() > self.max_retained {
            if let Some(&oldest) = self.snapshots.keys().next() {
                self.snapshots.remove(&oldest);
            }
        }
    }
}

impl SimRunner for MockSim {
    fn tick(&self) -> Tick {
        self.tick
    }

    fn state_hash(&self) -> Result<StateHash, SimError> {
        Ok(self.compute_hash())
    }

    fn step(&mut self, inputs: &[InputFrame]) -> StepReport {
        let step_tick = self.tick;
        let mut presentation_cues = Vec::new();

        let mut sorted: Vec<InputFrame> = inputs.iter().copied().map(InputFrame::clamped).collect();
        sorted.sort_by_key(|f| f.player_id);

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
                presentation_cues.push(PresentationCue::new(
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
                presentation_cues.push(PresentationCue::new(
                    step_tick,
                    "sfx_pulse_fire",
                    Some(EntityId::new(idx as u32, 0)),
                    self.positions[idx].0 as f32,
                    self.positions[idx].1 as f32,
                    0.85,
                ));
            }
        }

        self.tick = step_tick.next();
        if self.inject_desync_at_tick == Some(self.tick.as_u64()) {
            // Flip exactly 1 bit of authoritative simulation state.
            self.fault_bit ^= 1;
        }

        let snap = self.capture();
        let hash = snap.hash;
        self.push_snapshot(snap);

        StepReport {
            tick: self.tick,
            hash,
            events: Vec::new(),
            presentation_cues,
            violations: Vec::new(),
            entity_count: self.num_players as u32,
        }
    }

    fn run(&mut self, req: &RunRequest) -> RunReport {
        let start_tick = self.tick;
        let mut tick_hashes = Vec::new();
        let mut presentation_cues = Vec::new();
        for _ in 0..req.ticks {
            let frames = req.inputs.frames_at(self.tick);
            let r = self.step(&frames);
            tick_hashes.push((r.tick, r.hash));
            presentation_cues.extend(r.presentation_cues);
        }
        RunReport {
            start_tick,
            end_tick: self.tick,
            final_hash: self.compute_hash(),
            tick_hashes,
            events: Vec::new(),
            presentation_cues,
            violations: Vec::new(),
            entity_count: self.num_players as u32,
        }
    }

    fn rewind(&mut self, target_tick: Tick) -> Result<RewindReport, SimError> {
        if target_tick > self.tick {
            return Err(SimError::CannotRewindForward {
                current: self.tick,
                target: target_tick,
            });
        }
        let Some(snap) = self.snapshots.get(&target_tick).cloned() else {
            return Err(SimError::CheckpointEvicted {
                target: target_tick,
                oldest: self.snapshots.keys().next().copied(),
            });
        };
        self.restore(&snap);
        self.snapshots.retain(|&t, _| t <= target_tick);
        Ok(RewindReport {
            tick: target_tick,
            hash: snap.hash,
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
        let snap_a = self
            .snapshots
            .get(&tick_a)
            .ok_or(SimError::CheckpointNotFound(tick_a))?;
        let snap_b = self
            .snapshots
            .get(&tick_b)
            .ok_or(SimError::CheckpointNotFound(tick_b))?;
        let mut modified = Vec::new();
        if snap_a.fault_bit != snap_b.fault_bit {
            modified.push(ModifiedEntry {
                entity_id: EntityId::new(0, 0),
                component: "mock.state".to_string(),
                path: "fault_bit".to_string(),
                from: json!(snap_a.fault_bit),
                to: json!(snap_b.fault_bit),
            });
        }
        Ok(WorldDiff {
            spawned: Vec::new(),
            despawned: Vec::new(),
            modified,
            omitted_count: 0,
            hash_a: snap_a.hash,
            hash_b: snap_b.hash,
        })
    }
}

fn script_input(player_id: u8, tick: u64) -> InputFrame {
    let phase = (tick.wrapping_add(u64::from(player_id) * 17)) % 29;
    let move_x = match phase {
        0..=9 => 1,
        10..=18 => -1,
        _ => 0,
    };
    let move_y = match (tick.wrapping_add(u64::from(player_id) * 7)) % 23 {
        0..=7 => 1,
        8..=14 => -1,
        _ => 0,
    };
    let mut buttons = 0u16;
    if tick.is_multiple_of(5) && (tick + u64::from(player_id)).is_multiple_of(2) {
        buttons |= BUTTON_PRIMARY;
    }
    if tick.is_multiple_of(11) && player_id % 2 == 1 {
        buttons |= BUTTON_DASH;
    }
    InputFrame::new(player_id, move_x, move_y, 32767, 0, buttons)
}

fn run_multi_peer_parity(
    num_players: u8,
    ticks_per_peer: u64,
    seed: u64,
    profile: FaultProfile,
) -> (Vec<StateHash>, u64, u64) {
    let mesh = SimFaultMesh::new(num_players, seed, profile).expect("valid mesh");
    let mut sessions = Vec::new();
    for p in 0..num_players {
        let cfg = RollbackConfig::for_peer(num_players, p);
        let transport = mesh.create_transport(p).expect("transport");
        let sim = MockSim::new(usize::from(num_players), 128);
        let session = RollbackSession::new(sim, transport, cfg)
            .expect("session")
            .with_seed(seed)
            .with_fault_profile(profile);
        sessions.push(session);
    }

    let mut total_rollbacks = 0u64;
    let mut checksums_ok = 0u64;

    // Drive until every peer has executed at least `ticks_per_peer` authoritative ticks.
    let target_tick = Tick::new(ticks_per_peer);
    for _ in 0..(ticks_per_peer * 4) {
        let mut all_done = true;
        for (idx, session) in sessions.iter_mut().enumerate() {
            let pid = idx as u8;
            if session.tick() < target_tick {
                let input_tick = session
                    .tick()
                    .saturating_add(u64::from(session.config().input_delay_ticks));
                let frame = script_input(pid, input_tick.as_u64());
                let evs = session.advance_tick(frame).expect("advance");
                for ev in evs {
                    match ev {
                        RollbackEvent::RollbackExecuted { .. } => total_rollbacks += 1,
                        RollbackEvent::ChecksumOk { .. } => checksums_ok += 1,
                        RollbackEvent::DesyncDetected {
                            tick,
                            local_hash,
                            remote_hash,
                            ..
                        } => {
                            panic!(
                                "unexpected desync on peer {pid} at tick {tick}: {local_hash} vs {remote_hash}"
                            );
                        }
                        RollbackEvent::PeerStalled { .. }
                        | RollbackEvent::PeerReconnected { .. } => {}
                    }
                }
            } else {
                let evs = session.poll_network().expect("poll");
                for ev in evs {
                    match ev {
                        RollbackEvent::RollbackExecuted { .. } => total_rollbacks += 1,
                        RollbackEvent::ChecksumOk { .. } => checksums_ok += 1,
                        RollbackEvent::DesyncDetected { tick, .. } => {
                            panic!("unexpected desync on peer {pid} at tick {tick}");
                        }
                        _ => {}
                    }
                }
            }
            if session.confirmed_state_tick() < target_tick {
                all_done = false;
            }
        }
        mesh.advance_tick();
        if all_done {
            break;
        }
    }

    // Drain remaining checksum packets.
    for _ in 0..80 {
        mesh.advance_tick();
        for session in &mut sessions {
            let evs = session.poll_network().expect("poll drain");
            for ev in evs {
                if let RollbackEvent::DesyncDetected { tick, .. } = ev {
                    panic!("unexpected desync during drain at tick {tick}");
                }
                if let RollbackEvent::ChecksumOk { .. } = ev {
                    checksums_ok += 1;
                }
            }
        }
    }

    let hashes: Vec<StateHash> = sessions
        .iter()
        .map(|s| s.hash_at(target_tick).expect("hash at target tick"))
        .collect();
    let expected = hashes[0];
    for (p, &h) in hashes.iter().enumerate() {
        assert_eq!(
            h, expected,
            "peer {p} hash mismatch at target tick {target_tick} (num_players={num_players}, profile={profile:?})"
        );
    }

    (hashes, total_rollbacks, checksums_ok)
}

#[test]
fn crate_metadata_matches_workspace() {
    assert_eq!(crate_name(), "aetheria-net");
}

#[test]
fn two_peer_rollback_parity_under_mobile_poor_and_fault_stats() {
    let profile = FaultProfile::mobile_poor();
    let (_hashes, rollbacks, checksums_ok) = run_multi_peer_parity(2, 13_000, 0xC0FF_EE42, profile);
    assert!(rollbacks > 0, "expected rollbacks under mobile_poor");
    assert!(checksums_ok > 0, "expected ChecksumOk events");

    // Verify deterministic fault injection actually fires drop/reorder/duplicate.
    let mesh = SimFaultMesh::new(2, 0xDEAD_BEEF, profile).expect("mesh");
    let mut t0 = mesh.create_transport(0).expect("t0");
    let mut t1 = mesh.create_transport(1).expect("t1");
    for i in 0..500u32 {
        t0.send(1, &i.to_le_bytes()).expect("send");
        if i % 3 == 0 {
            mesh.advance_ms(10);
            let _ = t1.poll_recv();
        }
    }
    mesh.advance_ms(5_000);
    let _ = t1.poll_recv();
    let stats = mesh.stats();
    assert_eq!(stats.packets_sent, 500);
    assert!(stats.packets_dropped > 0, "expected dropped packets");
    assert!(stats.packets_reordered > 0, "expected reordered packets");
    assert!(stats.packets_duplicated > 0, "expected duplicated packets");
}

#[test]
fn four_peer_rollback_parity_under_mobile_poor() {
    // 4 peers × 6,500 ticks = 26,000 peer-ticks (combined with 2-peer test: 52,000 peer-ticks!).
    let (_hashes, rollbacks, checksums_ok) =
        run_multi_peer_parity(4, 6_500, 0x1234_5678, FaultProfile::mobile_poor());
    assert!(rollbacks > 0, "expected rollbacks in 4-peer mobile_poor");
    assert!(checksums_ok > 0, "expected ChecksumOk in 4-peer session");
}

#[test]
fn sim_fault_transport_is_deterministic_for_same_seed() {
    let profile = FaultProfile::mobile_poor();
    let (h1, r1, c1) = run_multi_peer_parity(2, 600, 424_242, profile);
    let (h2, r2, c2) = run_multi_peer_parity(2, 600, 424_242, profile);
    assert_eq!(h1, h2);
    assert_eq!(r1, r2);
    assert_eq!(c1, c2);
}

#[test]
fn presentation_cues_are_deduplicated_during_rollback_replay() {
    let profile = FaultProfile::mobile_poor();
    let mesh = SimFaultMesh::new(2, 77_777, profile).expect("mesh");
    let cfg0 = RollbackConfig::for_peer(2, 0);
    let cfg1 = RollbackConfig::for_peer(2, 1);

    let mut s0 = RollbackSession::new(
        MockSim::new(2, 128),
        mesh.create_transport(0).expect("t0"),
        cfg0,
    )
    .expect("s0");
    let mut s1 = RollbackSession::new(
        MockSim::new(2, 128),
        mesh.create_transport(1).expect("t1"),
        cfg1,
    )
    .expect("s1");

    let mut seen_keys = std::collections::BTreeSet::new();
    let mut all_cues_p0 = Vec::new();
    for _ in 0..400 {
        let i0 = script_input(0, s0.tick().as_u64() + 2);
        let i1 = script_input(1, s1.tick().as_u64() + 2);
        let _ = s0.advance_tick(i0).expect("s0 step");
        let _ = s1.advance_tick(i1).expect("s1 step");
        for cue in s0.drain_presentation_cues() {
            let key = (cue.tick, cue.cue_id.clone(), cue.entity_id);
            assert!(
                seen_keys.insert(key.clone()),
                "duplicate PresentationCue emitted during rollback: {key:?}"
            );
            all_cues_p0.push(cue);
        }
        mesh.advance_tick();
    }

    assert!(!all_cues_p0.is_empty(), "expected presentation cues");
    assert!(
        s0.stats().rollbacks_executed > 0,
        "expected rollbacks so deduplication path is exercised"
    );
    assert!(
        s0.stats().cues_suppressed > 0,
        "expected suppressed duplicate cues during rollback replay"
    );
}

#[test]
fn one_bit_desync_emits_desync_detected_and_reproducible_netrepro_bundle() {
    let profile = FaultProfile::lan_clean();
    let seed = 9001u64;
    let mesh = SimFaultMesh::new(2, seed, profile).expect("mesh");

    let mut s0 = RollbackSession::new(
        MockSim::new(2, 128),
        mesh.create_transport(0).expect("t0"),
        RollbackConfig::for_peer(2, 0),
    )
    .expect("s0")
    .with_seed(seed)
    .with_spec_hash("0".repeat(64))
    .with_fault_profile(profile);

    // Inject a 1-bit divergence on Peer 1 at tick 17 (must be caught by tick 30).
    let mut s1 = RollbackSession::new(
        MockSim::new(2, 128).with_desync_at(17),
        mesh.create_transport(1).expect("t1"),
        RollbackConfig::for_peer(2, 1),
    )
    .expect("s1")
    .with_seed(seed)
    .with_spec_hash("0".repeat(64))
    .with_fault_profile(profile);

    let mut captured_bundle: Option<NetReproBundle> = None;
    let mut detected_tick: Option<u64> = None;

    for _ in 0..80 {
        let i0 = script_input(0, s0.tick().as_u64() + 2);
        let i1 = script_input(1, s1.tick().as_u64() + 2);
        for ev in s0.advance_tick(i0).expect("s0") {
            if let RollbackEvent::DesyncDetected {
                tick,
                local_hash,
                remote_hash,
                repro_bundle,
            } = ev
            {
                assert_ne!(local_hash, remote_hash);
                detected_tick = Some(tick);
                captured_bundle = Some(repro_bundle);
            }
        }
        let _ = s1.advance_tick(i1).expect("s1");
        mesh.advance_tick();
        if captured_bundle.is_some() {
            break;
        }
    }

    let tick = detected_tick.expect("DesyncDetected should fire");
    assert!(
        tick <= 30,
        "expected detection within <= 30 ticks, got tick {tick}"
    );
    let bundle = captured_bundle.expect("repro bundle captured");

    // Canonical JSON + schema round-trip.
    let json = bundle.to_canonical_json().expect("serialize netrepro");
    let decoded = NetReproBundle::from_json(&json).expect("deserialize netrepro");
    assert_eq!(bundle, decoded);
    let schema = NetReproBundle::json_schema_json().expect("json schema");
    assert!(schema.contains("mismatch_tick"));
    assert!(schema.contains("fault_profile"));

    // Verify offline replay reproduces the exact mismatch with the faulty Peer 1.
    let repro_hit = verify_net_repro(&decoded, |pid| {
        if pid == 1 {
            MockSim::new(2, 128).with_desync_at(17)
        } else {
            MockSim::new(2, 128)
        }
    })
    .expect("verify faulty repro");
    assert!(repro_hit.reproduced_exact_mismatch);
    assert_eq!(repro_hit.first_desync_tick, Some(tick));

    // Verify offline replay passes cleanly when both peers are healthy.
    let repro_clean =
        verify_net_repro(&decoded, |_pid| MockSim::new(2, 128)).expect("verify clean repro");
    assert!(!repro_clean.any_desync_detected);
    assert!(!repro_clean.reproduced_exact_mismatch);
}

#[test]
fn peer_stall_and_reconnect_events_fire_on_lagging_remote() {
    let mesh = SimFaultMesh::new(2, 55, FaultProfile::perfect()).expect("mesh");
    let mut cfg0 = RollbackConfig::for_peer(2, 0);
    cfg0.max_prediction_stall_ticks = 6;
    let cfg1 = RollbackConfig::for_peer(2, 1);

    let mut s0 = RollbackSession::new(
        MockSim::new(2, 64),
        mesh.create_transport(0).expect("t0"),
        cfg0,
    )
    .expect("s0");
    let mut s1 = RollbackSession::new(
        MockSim::new(2, 64),
        mesh.create_transport(1).expect("t1"),
        cfg1,
    )
    .expect("s1");

    let mut saw_stalled = false;
    let mut saw_reconnected = false;

    // Advance only Peer 0 while Peer 1 stays silent -> Peer 0 must stall.
    for t in 0..20 {
        let evs = s0.advance_tick(script_input(0, t + 2)).expect("s0 advance");
        for ev in evs {
            if matches!(ev, RollbackEvent::PeerStalled { player_id: 1, .. }) {
                saw_stalled = true;
            }
        }
        mesh.advance_tick();
    }
    assert!(saw_stalled, "expected PeerStalled event");
    assert!(s0.is_stalled());
    let stalled_at = s0.tick();

    // Now resume Peer 1 -> Peer 0 must unstall and emit PeerReconnected.
    for _ in 0..20 {
        let evs1 = s1
            .advance_tick(script_input(1, s1.tick().as_u64() + 2))
            .expect("s1 advance");
        let _ = evs1;
        mesh.advance_tick();
        let evs0 = s0.poll_network().expect("s0 poll");
        for ev in evs0 {
            if matches!(ev, RollbackEvent::PeerReconnected { player_id: 1 }) {
                saw_reconnected = true;
            }
        }
        if saw_reconnected {
            break;
        }
    }
    assert!(saw_reconnected, "expected PeerReconnected event");
    assert!(!s0.is_stalled());
    assert_eq!(s0.tick(), stalled_at);
}

#[cfg(all(feature = "udp-transport", not(target_arch = "wasm32")))]
#[test]
fn udp_transport_loopback_rollback_session_syncs() {
    use aetheria_net::UdpTransport;
    use std::net::SocketAddr;

    let loopback: SocketAddr = "127.0.0.1:0".parse().expect("loopback addr");
    let mut t0 = UdpTransport::bind(loopback).expect("bind t0");
    let mut t1 = UdpTransport::bind(loopback).expect("bind t1");
    let addr0 = t0.local_addr().expect("addr0");
    let addr1 = t1.local_addr().expect("addr1");
    t0.register_peer(1, addr1);
    t1.register_peer(0, addr0);

    let mut s0 =
        RollbackSession::new(MockSim::new(2, 64), t0, RollbackConfig::for_peer(2, 0)).expect("s0");
    let mut s1 =
        RollbackSession::new(MockSim::new(2, 64), t1, RollbackConfig::for_peer(2, 1)).expect("s1");

    let mut checksums_ok = 0u64;
    for _ in 0..90 {
        let i0 = script_input(0, s0.tick().as_u64() + 2);
        let i1 = script_input(1, s1.tick().as_u64() + 2);
        for ev in s0.advance_tick(i0).expect("s0") {
            match ev {
                RollbackEvent::ChecksumOk { .. } => checksums_ok += 1,
                RollbackEvent::DesyncDetected { tick, .. } => {
                    panic!("unexpected UDP desync at tick {tick}")
                }
                _ => {}
            }
        }
        for ev in s1.advance_tick(i1).expect("s1") {
            match ev {
                RollbackEvent::ChecksumOk { .. } => checksums_ok += 1,
                RollbackEvent::DesyncDetected { tick, .. } => {
                    panic!("unexpected UDP desync at tick {tick}")
                }
                _ => {}
            }
        }
        std::thread::sleep(std::time::Duration::from_millis(1));
    }

    for _ in 0..20 {
        for ev in s0.poll_network().expect("poll0") {
            if matches!(ev, RollbackEvent::ChecksumOk { .. }) {
                checksums_ok += 1;
            }
        }
        for ev in s1.poll_network().expect("poll1") {
            if matches!(ev, RollbackEvent::ChecksumOk { .. }) {
                checksums_ok += 1;
            }
        }
        std::thread::sleep(std::time::Duration::from_millis(1));
    }

    assert!(
        checksums_ok > 0,
        "expected ChecksumOk events over UDP loopback"
    );
    let check_tick = Tick::new(60);
    assert_eq!(
        s0.hash_at(check_tick),
        s1.hash_at(check_tick),
        "UDP peers must agree on tick 60 hash"
    );
}
