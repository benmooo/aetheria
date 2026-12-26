use std::time::{Duration, Instant};

use aetheria_net::{FaultProfile, NetReproBundle, verify_net_repro};
use aetheria_sim::{InputFrame, SimRunner, StepReport, TickPhase};
use aetheria_verify::{
    DesyncInjection, FuzzSim, NetFuzzConfig, NetFuzzFailureKind, NetFuzzPreset, run_net_fuzz,
    run_net_fuzz_with, run_net_fuzz_with_injection, write_repro_bundles,
};

#[test]
fn mobile_poor_50k_peer_ticks_two_peer_has_zero_desyncs() {
    let config = NetFuzzConfig {
        num_players: 2,
        seed: 0xC0FF_EE07,
        peer_ticks: 52_000,
        preset: NetFuzzPreset::MobilePoor,
        ..NetFuzzConfig::default()
    };

    let report = run_net_fuzz(&config).expect("50k+ mobile_poor fuzz run");
    assert!(
        report.passed,
        "expected pass, got desyncs: {:?}",
        report.desyncs
    );
    assert!(report.desyncs.is_empty());
    assert!(
        report.peer_ticks >= 50_000,
        "peer_ticks={}",
        report.peer_ticks
    );
    assert!(report.all_confirmed_hashes_equal);
    assert_eq!(report.final_confirmed_hashes.len(), 2);
    assert_eq!(
        report.final_confirmed_hashes[&0],
        report.final_confirmed_hashes[&1]
    );
    assert!(report.confirmed_ticks_checked >= 26_000);
    assert!(
        report.total_rollbacks > 0,
        "expected rollbacks under mobile_poor"
    );
    assert!(report.checksums_ok > 0, "expected ChecksumOk events");
    assert!(report.fault_stats.packets_dropped > 0);
    assert!(report.fault_stats.packets_reordered > 0);
    assert!(report.fault_stats.packets_duplicated > 0);
}

#[test]
fn mobile_poor_four_peer_matches_confirmed_hashes_byte_for_byte() {
    let config = NetFuzzConfig {
        num_players: 4,
        seed: 0x1234_5678,
        peer_ticks: 16_000,
        preset: NetFuzzPreset::MobilePoor,
        ..NetFuzzConfig::default()
    };

    let report = run_net_fuzz(&config).expect("4-peer mobile_poor fuzz run");
    assert!(
        report.passed,
        "expected pass, got desyncs: {:?}",
        report.desyncs
    );
    assert!(report.peer_ticks >= 16_000);
    assert!(report.all_confirmed_hashes_equal);
    assert_eq!(report.final_confirmed_hashes.len(), 4);
    let expected = &report.final_confirmed_hashes[&0];
    for p in 1..4_u8 {
        assert_eq!(&report.final_confirmed_hashes[&p], expected);
    }
    assert!(report.total_rollbacks > 0);
    assert!(report.checksums_ok > 0);
}

#[test]
fn presets_are_deterministic_across_repeated_runs() {
    for preset in [NetFuzzPreset::LanClean, NetFuzzPreset::BroadbandJitter] {
        let config = NetFuzzConfig {
            num_players: 2,
            seed: 424_242,
            peer_ticks: 1_200,
            preset,
            ..NetFuzzConfig::default()
        };
        let r1 = run_net_fuzz(&config).expect("first run");
        let r2 = run_net_fuzz(&config).expect("second run");
        assert!(r1.passed);
        assert_eq!(r1, r2, "report mismatch for preset {preset}");
        assert_eq!(r1.fault_profile, preset.fault_profile());
    }
}

#[test]
fn one_bit_desync_injection_minimizes_and_reproduces_under_one_second() {
    let config = NetFuzzConfig {
        num_players: 2,
        seed: 9001,
        peer_ticks: 4_000,
        preset: NetFuzzPreset::MobilePoor,
        ..NetFuzzConfig::default()
    };
    let injection = DesyncInjection::one_bit(1, 17);

    let report = run_net_fuzz_with_injection(&config, Some(injection)).expect("injected fuzz run");
    assert!(!report.passed, "expected desync detection");
    assert_eq!(report.desyncs.len(), 1);

    let desync = &report.desyncs[0];
    assert_eq!(desync.kind, NetFuzzFailureKind::ChecksumMismatch);
    assert!(
        desync.tick <= 30,
        "expected detection <= 30 ticks, got {}",
        desync.tick
    );
    assert_ne!(desync.local_hash, desync.remote_hash);
    assert!(
        desync.repro_verified,
        "minimized bundle must verify offline"
    );
    assert!(
        desync.minimized_inputs < desync.original_inputs,
        "ddmin should shrink inputs: {} -> {}",
        desync.original_inputs,
        desync.minimized_inputs
    );
    assert_eq!(
        desync.minimized_fault_profile,
        FaultProfile::perfect(),
        "state-only bit flip should minimize away unnecessary network faults"
    );

    // Persist to a temporary *.netrepro.json file, reload, and verify deterministic replay < 1 s.
    let mut persisted = report.clone();
    let temp_dir = std::env::temp_dir().join(format!(
        "aetheria_net_fuzz_repro_{}_{}",
        std::process::id(),
        config.seed
    ));
    let paths = write_repro_bundles(&mut persisted, &temp_dir).expect("write netrepro bundle");
    assert_eq!(paths.len(), 1);
    assert!(paths[0].ends_with(".netrepro.json"));

    let json = std::fs::read_to_string(&paths[0]).expect("read netrepro json");
    let _ = std::fs::remove_dir_all(&temp_dir);
    let decoded = NetReproBundle::from_json(&json).expect("decode netrepro bundle");
    assert_eq!(decoded, desync.repro_bundle);

    let start = Instant::now();
    let replay_hit = verify_net_repro(&decoded, |pid| {
        let sim = FuzzSim::new(2, 128);
        if pid == 1 {
            sim.with_desync_bit_at(17, 0)
        } else {
            sim
        }
    })
    .expect("replay faulty bundle");
    let elapsed = start.elapsed();

    assert!(replay_hit.reproduced_exact_mismatch);
    assert_eq!(replay_hit.first_desync_tick, Some(desync.tick));
    assert!(
        elapsed < Duration::from_secs(1),
        "repro replay took {elapsed:?}, expected < 1s"
    );

    // Confirm healthy sims pass cleanly against the same bundle.
    let replay_clean =
        verify_net_repro(&decoded, |_pid| FuzzSim::new(2, 128)).expect("replay clean bundle");
    assert!(!replay_clean.any_desync_detected);
    assert!(!replay_clean.reproduced_exact_mismatch);
}

#[derive(Clone, Debug)]
struct DashBugSim {
    inner: FuzzSim,
    peer_id: u8,
    triggered: bool,
    saved_flags: std::collections::BTreeMap<aetheria_math::Tick, bool>,
}

impl DashBugSim {
    fn new(peer_id: u8) -> Self {
        let mut saved_flags = std::collections::BTreeMap::new();
        saved_flags.insert(aetheria_math::Tick::ZERO, false);
        Self {
            inner: FuzzSim::new(2, 128),
            peer_id,
            triggered: false,
            saved_flags,
        }
    }
}

impl SimRunner for DashBugSim {
    fn tick(&self) -> aetheria_math::Tick {
        self.inner.tick()
    }

    fn state_hash(&self) -> Result<aetheria_math::StateHash, aetheria_sim::SimError> {
        let base = self.inner.state_hash()?;
        if self.triggered {
            let mut hasher = aetheria_math::StateHasher::new();
            hasher.update_bytes(base.as_bytes());
            hasher.update_u8(1);
            Ok(hasher.finalize())
        } else {
            Ok(base)
        }
    }

    fn step(&mut self, inputs: &[InputFrame]) -> StepReport {
        if self.peer_id == 1 && inputs.iter().any(|f| f.player_id == 1 && f.is_dash()) {
            self.triggered = true;
        }
        let mut report = self.inner.step(inputs);
        self.saved_flags.insert(report.tick, self.triggered);
        if self.triggered {
            let mut hasher = aetheria_math::StateHasher::new();
            hasher.update_bytes(report.hash.as_bytes());
            hasher.update_u8(1);
            report.hash = hasher.finalize();
        }
        report
    }

    fn run(&mut self, req: &aetheria_sim::RunRequest) -> aetheria_sim::RunReport {
        let start_tick = self.tick();
        let mut tick_hashes = Vec::new();
        for _ in 0..req.ticks {
            let frames = req.inputs.frames_at(self.tick());
            let r = self.step(&frames);
            tick_hashes.push((r.tick, r.hash));
        }
        aetheria_sim::RunReport {
            start_tick,
            end_tick: self.tick(),
            final_hash: self.state_hash().expect("hash"),
            tick_hashes,
            events: Vec::new(),
            presentation_cues: Vec::new(),
            violations: Vec::new(),
            entity_count: 2,
        }
    }

    fn rewind(
        &mut self,
        target_tick: aetheria_math::Tick,
    ) -> Result<aetheria_sim::RewindReport, aetheria_sim::SimError> {
        let mut res = self.inner.rewind(target_tick)?;
        self.triggered = self.saved_flags.get(&target_tick).copied().unwrap_or(false);
        self.saved_flags.retain(|&t, _| t <= target_tick);
        if self.triggered {
            res.hash = self.state_hash()?;
        }
        Ok(res)
    }

    fn diff(
        &self,
        tick_a: aetheria_math::Tick,
        tick_b: aetheria_math::Tick,
        mode: aetheria_ecs::DiffMode,
        max_entries: usize,
    ) -> Result<aetheria_ecs::WorldDiff, aetheria_sim::SimError> {
        self.inner.diff(tick_a, tick_b, mode, max_entries)
    }
}

#[test]
fn input_sensitive_desync_ddmin_retains_triggering_dash_input() {
    let config = NetFuzzConfig {
        num_players: 2,
        seed: 777,
        peer_ticks: 2_000,
        preset: NetFuzzPreset::BroadbandJitter,
        max_minimize_attempts: 256,
        ..NetFuzzConfig::default()
    };

    let report = run_net_fuzz_with(&config, DashBugSim::new).expect("dash bug fuzz run");
    assert!(!report.passed);
    let desync = &report.desyncs[0];
    assert!(desync.repro_verified);
    assert!(
        desync.minimized_inputs >= 1,
        "must retain at least the triggering dash input"
    );
    assert!(
        desync.minimized_inputs < desync.original_inputs,
        "expected ddmin shrinkage: {} -> {}",
        desync.original_inputs,
        desync.minimized_inputs
    );
    assert!(
        desync
            .repro_bundle
            .inputs
            .iter()
            .any(|e| e.player_id == 1 && (e.buttons & aetheria_sim::BUTTON_DASH) != 0),
        "minimized bundle should retain Peer 1's BUTTON_DASH trigger"
    );

    let start = Instant::now();
    let replay =
        verify_net_repro(&desync.repro_bundle, DashBugSim::new).expect("replay dash repro");
    assert!(replay.reproduced_exact_mismatch);
    assert!(start.elapsed() < Duration::from_secs(1));

    let _ = TickPhase::HashAndCheckpoint;
}

#[test]
fn config_validation_and_preset_parsing_reject_invalid_values() {
    assert_eq!(
        NetFuzzPreset::parse("lan_clean").unwrap(),
        NetFuzzPreset::LanClean
    );
    assert_eq!(
        NetFuzzPreset::parse("broadband_jitter").unwrap(),
        NetFuzzPreset::BroadbandJitter
    );
    assert_eq!(
        NetFuzzPreset::parse("mobile_poor").unwrap(),
        NetFuzzPreset::MobilePoor
    );
    assert!(NetFuzzPreset::parse("satellite_lossy").is_err());

    let mut bad = NetFuzzConfig {
        num_players: 1,
        ..NetFuzzConfig::default()
    };
    assert!(bad.validate().is_err());

    bad.num_players = 5;
    assert!(bad.validate().is_err());

    bad.num_players = 2;
    bad.peer_ticks = 0;
    assert!(bad.validate().is_err());

    bad.peer_ticks = 100;
    bad.fault_profile_override = Some(FaultProfile {
        rtt_ms: 10,
        jitter_ms: 2,
        drop_pct: 120.0,
        reorder_pct: 0.0,
        duplicate_pct: 0.0,
    });
    assert!(bad.validate().is_err());
}
