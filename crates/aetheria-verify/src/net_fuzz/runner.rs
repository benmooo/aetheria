use std::collections::BTreeMap;
use std::fs;
use std::path::Path;

use aetheria_math::{StateHash, Tick};
use aetheria_net::{
    NETREPRO_FORMAT_VERSION, NetReproBundle, RollbackEvent, RollbackSession, SimFaultMesh,
    SimFaultTransport,
};
use aetheria_sim::SimRunner;

use crate::error::VerifyError;

use super::fuzz_sim::{FuzzSim, generate_input_schedule, seeded_input_frame};
use super::minimizer::minimize_net_repro_bundle;
use super::types::{
    DesyncInjection, NetFuzzConfig, NetFuzzDesync, NetFuzzFailureKind, NetFuzzReport,
};

/// Runs deterministic multi-peer rollback fuzzing using the built-in [`FuzzSim`].
pub fn run_net_fuzz(config: &NetFuzzConfig) -> Result<NetFuzzReport, VerifyError> {
    run_net_fuzz_with_injection(config, None)
}

/// Runs deterministic multi-peer rollback fuzzing with an optional 1-bit state divergence injection.
pub fn run_net_fuzz_with_injection(
    config: &NetFuzzConfig,
    injection: Option<DesyncInjection>,
) -> Result<NetFuzzReport, VerifyError> {
    config.validate()?;
    let num_players = usize::from(config.num_players);
    let max_retained = config
        .rollback_config
        .sync_check_interval_ticks
        .max(config.max_prediction_stall_ticks)
        .saturating_mul(4)
        .max(128) as usize;

    run_net_fuzz_with(config, move |pid| {
        let sim = FuzzSim::new(num_players, max_retained);
        match injection {
            Some(inj) if inj.target_player_id == pid => {
                sim.with_desync_bit_at(inj.at_tick, inj.bit_index)
            }
            _ => sim,
        }
    })
}

/// Runs deterministic multi-peer rollback fuzzing using a caller-supplied [`SimRunner`] factory.
///
/// Every peer's confirmed tick `BLAKE3` state hash is checked byte-for-byte against Peer 0 as
/// the confirmed frontier advances. When any checksum mismatch, confirmed hash divergence, or
/// stall timeout occurs, `ddmin` shrinks the fault profile and input schedule into a compact,
/// replayable [`NetReproBundle`] verified via `verify_net_repro`.
pub fn run_net_fuzz_with<B, F>(
    config: &NetFuzzConfig,
    mut make_sim: F,
) -> Result<NetFuzzReport, VerifyError>
where
    B: SimRunner,
    F: FnMut(u8) -> B,
{
    config.validate()?;
    let profile = config.effective_fault_profile();
    let ticks_per_peer = config.ticks_per_peer();
    let target_tick = Tick::new(ticks_per_peer);
    let num_players = config.num_players;
    let delay = u64::from(config.rollback_config.input_delay_ticks);
    let sync_interval = u64::from(config.rollback_config.sync_check_interval_ticks);

    let mesh = SimFaultMesh::new(num_players, config.seed, profile)
        .map_err(|e| VerifyError::PlaytestFailed(format!("SimFaultMesh init failed: {e}")))?;

    let mut sessions: Vec<RollbackSession<B, SimFaultTransport>> =
        Vec::with_capacity(usize::from(num_players));
    for pid in 0..num_players {
        let transport = mesh
            .create_transport(pid)
            .map_err(|e| VerifyError::PlaytestFailed(format!("transport init failed: {e}")))?;
        let cfg = config.rollback_config_for_peer(pid);
        let session = RollbackSession::new(make_sim(pid), transport, cfg)
            .map_err(|e| VerifyError::PlaytestFailed(format!("RollbackSession init failed: {e}")))?
            .with_seed(config.seed)
            .with_spec_hash(config.spec_hash.clone())
            .with_fault_profile(profile);
        sessions.push(session);
    }

    // Generous step budget accounting for mobile_poor latency/jitter/loss stalls.
    let max_steps = ticks_per_peer
        .saturating_mul(4)
        .saturating_add(sync_interval.saturating_mul(4))
        .saturating_add(240);

    let mut total_rollbacks = 0_u64;
    let mut checksums_ok = 0_u64;
    let mut stall_events = 0_u64;
    let mut confirmed_ticks_checked = 0_u64;
    let mut last_checked_tick: Option<Tick> = None;
    let mut final_hashes: BTreeMap<u8, StateHash> = BTreeMap::new();

    struct PendingFailure {
        kind: NetFuzzFailureKind,
        peer_id: u8,
        tick: u64,
        local_hash: String,
        remote_hash: String,
        world_diff_entries: usize,
        grace_steps_left: u64,
    }

    let mut pending_failure: Option<PendingFailure> = None;
    let mut reached_target = false;

    for _ in 0..max_steps {
        let mut all_confirmed = true;
        for (idx, session) in sessions.iter_mut().enumerate() {
            let pid = idx as u8;
            let events = if session.tick() < target_tick {
                let input_tick = session.tick().as_u64().saturating_add(delay);
                let frame = seeded_input_frame(config.seed, input_tick, pid);
                session.advance_tick(frame)
            } else {
                session.poll_network()
            }
            .map_err(|e| VerifyError::PlaytestFailed(format!("peer {pid} step failed: {e}")))?;

            for ev in events {
                match ev {
                    RollbackEvent::RollbackExecuted { .. } => total_rollbacks += 1,
                    RollbackEvent::ChecksumOk { .. } => checksums_ok += 1,
                    RollbackEvent::PeerStalled { .. } => stall_events += 1,
                    RollbackEvent::PeerReconnected { .. } => {}
                    RollbackEvent::DesyncDetected {
                        tick,
                        local_hash,
                        remote_hash,
                        ..
                    } => {
                        let diff_len = session.last_desync_diff().map_or(0, |d| {
                            d.spawned.len() + d.despawned.len() + d.modified.len()
                        });
                        pending_failure = Some(PendingFailure {
                            kind: NetFuzzFailureKind::ChecksumMismatch,
                            peer_id: pid,
                            tick,
                            local_hash: local_hash.to_hex(),
                            remote_hash: remote_hash.to_hex(),
                            world_diff_entries: diff_len,
                            grace_steps_left: 0,
                        });
                    }
                }
            }
            if session.confirmed_state_tick() < target_tick {
                all_confirmed = false;
            }
        }

        mesh.advance_tick();

        if let Some(pf) = &pending_failure
            && pf.kind == NetFuzzFailureKind::ChecksumMismatch
        {
            break;
        }

        // Verify every newly confirmed tick hash byte-for-byte across all peers.
        let common_confirmed = sessions
            .iter()
            .map(RollbackSession::confirmed_state_tick)
            .min()
            .unwrap_or(Tick::ZERO);
        let start_check = last_checked_tick.map_or(0, |t| t.as_u64().saturating_add(1));
        if common_confirmed.as_u64() >= start_check {
            for t_val in start_check..=common_confirmed.as_u64() {
                let t = Tick::new(t_val);
                let mut hashes = Vec::with_capacity(usize::from(num_players));
                let mut all_present = true;
                for s in &sessions {
                    if let Some(h) = s.hash_at(t) {
                        hashes.push(h);
                    } else {
                        all_present = false;
                        break;
                    }
                }
                if !all_present {
                    continue;
                }
                let h0 = hashes[0];
                for (pid, &hp) in hashes.iter().enumerate() {
                    final_hashes.insert(pid as u8, hp);
                    if pid > 0 && hp != h0 && pending_failure.is_none() {
                        // Give RollbackSession up to one sync-check interval (+ transit slack)
                        // to emit the canonical DesyncDetected event.
                        pending_failure = Some(PendingFailure {
                            kind: NetFuzzFailureKind::ConfirmedHashMismatch,
                            peer_id: pid as u8,
                            tick: t_val,
                            local_hash: h0.to_hex(),
                            remote_hash: hp.to_hex(),
                            world_diff_entries: 0,
                            grace_steps_left: sync_interval.saturating_add(24),
                        });
                    }
                }
                confirmed_ticks_checked += 1;
                last_checked_tick = Some(t);
            }
        }

        if let Some(pf) = &mut pending_failure {
            if pf.grace_steps_left == 0 {
                break;
            }
            pf.grace_steps_left = pf.grace_steps_left.saturating_sub(1);
        }

        if all_confirmed && pending_failure.is_none() {
            reached_target = true;
            break;
        }
    }

    // Drain any in-flight checksum frames if we reached the target cleanly.
    if reached_target && pending_failure.is_none() {
        for _ in 0..80 {
            mesh.advance_tick();
            for (idx, session) in sessions.iter_mut().enumerate() {
                let pid = idx as u8;
                let events = session.poll_network().map_err(|e| {
                    VerifyError::PlaytestFailed(format!("peer {pid} drain poll failed: {e}"))
                })?;
                for ev in events {
                    match ev {
                        RollbackEvent::ChecksumOk { .. } => checksums_ok += 1,
                        RollbackEvent::RollbackExecuted { .. } => total_rollbacks += 1,
                        RollbackEvent::PeerStalled { .. } => stall_events += 1,
                        RollbackEvent::PeerReconnected { .. } => {}
                        RollbackEvent::DesyncDetected {
                            tick,
                            local_hash,
                            remote_hash,
                            ..
                        } => {
                            let diff_len = session.last_desync_diff().map_or(0, |d| {
                                d.spawned.len() + d.despawned.len() + d.modified.len()
                            });
                            pending_failure = Some(PendingFailure {
                                kind: NetFuzzFailureKind::ChecksumMismatch,
                                peer_id: pid,
                                tick,
                                local_hash: local_hash.to_hex(),
                                remote_hash: remote_hash.to_hex(),
                                world_diff_entries: diff_len,
                                grace_steps_left: 0,
                            });
                        }
                    }
                }
            }
            if pending_failure.is_some() {
                break;
            }
        }
    }

    let final_confirmed_tick = sessions
        .iter()
        .map(RollbackSession::confirmed_state_tick)
        .min()
        .unwrap_or(Tick::ZERO)
        .as_u64();

    // Ensure final hashes correspond to `target_tick` when reached.
    if reached_target {
        for (idx, s) in sessions.iter().enumerate() {
            if let Some(h) = s.hash_at(target_tick) {
                final_hashes.insert(idx as u8, h);
            }
        }
    }

    let max_rollback_depth = sessions
        .iter()
        .map(|s| s.stats().max_rollback_depth)
        .max()
        .unwrap_or(0);
    let total_ticks_replayed: u64 = sessions.iter().map(|s| s.stats().ticks_replayed).sum();
    let over_budget_rollbacks: u64 = sessions
        .iter()
        .map(|s| s.stats().over_budget_rollbacks)
        .sum();
    let stall_ticks: u64 = sessions.iter().map(|s| s.stats().stall_ticks).sum();
    let cues_suppressed: u64 = sessions.iter().map(|s| s.stats().cues_suppressed).sum();
    let peer_ticks: u64 = sessions
        .iter()
        .map(|s| s.confirmed_state_tick().as_u64())
        .sum();

    let final_confirmed_hashes: BTreeMap<u8, String> = final_hashes
        .iter()
        .map(|(&pid, hash)| (pid, hash.to_hex()))
        .collect();
    let all_confirmed_hashes_equal = if final_confirmed_hashes.len() == usize::from(num_players) {
        let mut iter = final_confirmed_hashes.values();
        let first = iter.next();
        first.is_some_and(|h0| iter.all(|h| h == h0))
    } else {
        false
    };

    let mut desyncs = Vec::new();
    let failure_info = if let Some(pf) = pending_failure {
        Some(pf)
    } else if !reached_target {
        let lagging_pid = sessions
            .iter()
            .enumerate()
            .min_by_key(|(_, s)| s.confirmed_state_tick())
            .map_or(0, |(idx, _)| idx as u8);
        Some(PendingFailure {
            kind: NetFuzzFailureKind::StallTimeout,
            peer_id: lagging_pid,
            tick: final_confirmed_tick,
            local_hash: String::new(),
            remote_hash: String::new(),
            world_diff_entries: 0,
            grace_steps_left: 0,
        })
    } else {
        None
    };

    if let Some(pf) = failure_info {
        let input_horizon = pf.tick.saturating_add(delay);
        let original_inputs = generate_input_schedule(config.seed, num_players, input_horizon);
        let original_bundle = NetReproBundle {
            format_version: NETREPRO_FORMAT_VERSION,
            seed: config.seed,
            spec_hash: config.spec_hash.clone(),
            num_players,
            rollback_config: config.rollback_config,
            fault_profile: profile,
            mismatch_tick: pf.tick,
            inputs: original_inputs,
            local_hash: pf.local_hash.clone(),
            remote_hash: pf.remote_hash.clone(),
        };

        let minimized = minimize_net_repro_bundle(
            &original_bundle,
            pf.kind,
            config.max_minimize_attempts,
            config.max_prediction_stall_ticks,
            &mut make_sim,
        )?;

        desyncs.push(NetFuzzDesync {
            kind: pf.kind,
            peer_id: pf.peer_id,
            tick: minimized.bundle.mismatch_tick,
            local_hash: minimized.bundle.local_hash.clone(),
            remote_hash: minimized.bundle.remote_hash.clone(),
            original_inputs: original_bundle.inputs.len(),
            minimized_inputs: minimized.bundle.inputs.len(),
            original_fault_profile: profile,
            minimized_fault_profile: minimized.bundle.fault_profile,
            minimization_attempts: minimized.attempts,
            repro_verified: minimized.repro_verified,
            world_diff_entries: pf.world_diff_entries,
            repro_bundle: minimized.bundle,
        });
    }

    let passed = desyncs.is_empty() && all_confirmed_hashes_equal && reached_target;

    Ok(NetFuzzReport {
        passed,
        preset: config.preset,
        fault_profile: profile,
        seed: config.seed,
        num_players,
        target_peer_ticks: config.peer_ticks,
        peer_ticks,
        ticks_per_peer,
        confirmed_ticks_checked,
        final_confirmed_tick,
        final_confirmed_hashes,
        all_confirmed_hashes_equal,
        total_rollbacks,
        max_rollback_depth,
        total_ticks_replayed,
        over_budget_rollbacks,
        checksums_ok,
        stall_events,
        stall_ticks,
        cues_suppressed,
        fault_stats: mesh.stats(),
        desyncs,
        repro_paths: Vec::new(),
    })
}

/// Persists all minimized `*.netrepro.json` bundles in `report` into `out_dir` and updates
/// `report.repro_paths` with their canonicalized file paths.
pub fn write_repro_bundles(
    report: &mut NetFuzzReport,
    out_dir: &Path,
) -> Result<Vec<String>, VerifyError> {
    if report.desyncs.is_empty() {
        return Ok(Vec::new());
    }
    fs::create_dir_all(out_dir)
        .map_err(|e| VerifyError::Json(format!("failed to create repro dir: {e}")))?;

    let mut written = Vec::with_capacity(report.desyncs.len());
    for (idx, desync) in report.desyncs.iter().enumerate() {
        let filename = format!(
            "{}_seed{}_tick{}_{}.netrepro.json",
            report.preset.as_str(),
            report.seed,
            desync.tick,
            idx
        );
        let path = out_dir.join(filename);
        let json = desync
            .repro_bundle
            .to_canonical_json()
            .map_err(|e| VerifyError::Json(format!("failed to serialize netrepro bundle: {e}")))?;
        fs::write(&path, json)
            .map_err(|e| VerifyError::Json(format!("failed to write netrepro bundle: {e}")))?;
        written.push(path.to_string_lossy().into_owned());
    }
    report.repro_paths.clone_from(&written);
    Ok(written)
}
