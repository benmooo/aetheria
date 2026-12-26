use aetheria_math::Tick;
use aetheria_net::{FaultProfile, NetReproBundle, RollbackSession, SimFaultMesh, verify_net_repro};
use aetheria_sim::{InputFrame, ReplayInputEntry, SimRunner};

use crate::error::VerifyError;

use super::fuzz_sim::is_neutral_entry;
use super::types::{NetFuzzFailureKind, NetReproMinimization};

#[derive(Clone, Debug)]
struct EvalOutcome {
    mismatch_tick: u64,
    local_hash: String,
    remote_hash: String,
    exact_verified: bool,
}

fn eval_bundle_reproduces<B, F>(
    candidate: &NetReproBundle,
    kind: NetFuzzFailureKind,
    max_prediction_stall_ticks: u32,
    make_sim: &mut F,
) -> Option<EvalOutcome>
where
    B: SimRunner,
    F: FnMut(u8) -> B,
{
    match kind {
        NetFuzzFailureKind::ChecksumMismatch | NetFuzzFailureKind::ConfirmedHashMismatch => {
            let report = verify_net_repro(candidate, &mut *make_sim).ok()?;
            if report.any_desync_detected {
                let tick = report.first_desync_tick.unwrap_or(candidate.mismatch_tick);
                let local_hash = report
                    .observed_local_hash
                    .map_or_else(String::new, |h| h.to_hex());
                let remote_hash = report
                    .observed_remote_hash
                    .map_or_else(String::new, |h| h.to_hex());
                return Some(EvalOutcome {
                    mismatch_tick: tick,
                    local_hash,
                    remote_hash,
                    exact_verified: report.reproduced_exact_mismatch,
                });
            }
            if kind == NetFuzzFailureKind::ConfirmedHashMismatch
                && report.peer_hashes_at_mismatch_tick.len() == usize::from(candidate.num_players)
            {
                let mut iter = report.peer_hashes_at_mismatch_tick.values();
                if let Some(&h0) = iter.next()
                    && let Some(&diff_h) = iter.find(|&&h| h != h0)
                {
                    return Some(EvalOutcome {
                        mismatch_tick: candidate.mismatch_tick,
                        local_hash: h0.to_hex(),
                        remote_hash: diff_h.to_hex(),
                        exact_verified: true,
                    });
                }
            }
            None
        }
        NetFuzzFailureKind::StallTimeout => {
            if check_bundle_stalls(candidate, max_prediction_stall_ticks, make_sim) {
                Some(EvalOutcome {
                    mismatch_tick: candidate.mismatch_tick,
                    local_hash: String::new(),
                    remote_hash: String::new(),
                    exact_verified: true,
                })
            } else {
                None
            }
        }
    }
}

fn check_bundle_stalls<B, F>(
    bundle: &NetReproBundle,
    max_prediction_stall_ticks: u32,
    make_sim: &mut F,
) -> bool
where
    B: SimRunner,
    F: FnMut(u8) -> B,
{
    let Ok(mesh) = SimFaultMesh::new(bundle.num_players, bundle.seed, bundle.fault_profile) else {
        return false;
    };
    let inputs = bundle.input_table();
    let delay = u64::from(bundle.rollback_config.input_delay_ticks);
    let target_tick = Tick::new(bundle.mismatch_tick.saturating_add(1));

    let mut sessions = Vec::with_capacity(usize::from(bundle.num_players));
    for pid in 0..bundle.num_players {
        let Ok(transport) = mesh.create_transport(pid) else {
            return false;
        };
        let mut cfg = bundle
            .rollback_config
            .to_rollback_config(bundle.num_players, pid);
        cfg.max_prediction_stall_ticks = max_prediction_stall_ticks;
        let Ok(session) = RollbackSession::new(make_sim(pid), transport, cfg) else {
            return false;
        };
        sessions.push(session);
    }

    let max_steps = target_tick.as_u64().saturating_mul(2).saturating_add(120);
    for _ in 0..max_steps {
        let mut all_done = true;
        for (idx, session) in sessions.iter_mut().enumerate() {
            let pid = idx as u8;
            let input_tick = session.tick().saturating_add(delay);
            let frame = inputs
                .get(&input_tick)
                .and_then(|m| m.get(&pid))
                .copied()
                .unwrap_or_else(|| InputFrame::neutral(pid));
            if session.advance_tick(frame).is_err() {
                return true;
            }
            if session.confirmed_state_tick() < target_tick {
                all_done = false;
            }
        }
        mesh.advance_tick();
        if all_done {
            return false;
        }
    }
    true
}

/// Deterministically shrinks a failing [`NetReproBundle`] using staged `ddmin`:
///
/// 1. Prune inputs past `mismatch_tick` and neutral frames.
/// 2. Minimize `fault_profile` (try `FaultProfile::perfect()`, then zero/bisect each dimension).
/// 3. Minimize `inputs` (try `[]`, then chunked `ddmin` removal, then button/aim stripping).
/// 4. Refresh `(mismatch_tick, local_hash, remote_hash)` from the winning candidate and verify
///    offline replay determinism via [`verify_net_repro`].
pub fn minimize_net_repro_bundle<B, F>(
    original: &NetReproBundle,
    kind: NetFuzzFailureKind,
    max_attempts: usize,
    max_prediction_stall_ticks: u32,
    make_sim: &mut F,
) -> Result<NetReproMinimization, VerifyError>
where
    B: SimRunner,
    F: FnMut(u8) -> B,
{
    let mut attempts = 0_usize;
    let mut try_eval = |attempts: &mut usize, cand: &NetReproBundle| -> Option<EvalOutcome> {
        if *attempts >= max_attempts {
            return None;
        }
        *attempts += 1;
        eval_bundle_reproduces(cand, kind, max_prediction_stall_ticks, make_sim)
    };

    // Baseline verification of original bundle.
    let Some(mut best_outcome) = try_eval(&mut attempts, original) else {
        return Ok(NetReproMinimization {
            bundle: original.clone(),
            attempts,
            repro_verified: false,
        });
    };

    let mut current = original.clone();
    current.mismatch_tick = best_outcome.mismatch_tick;
    current.local_hash.clone_from(&best_outcome.local_hash);
    current.remote_hash.clone_from(&best_outcome.remote_hash);

    // Stage 1: Drop neutral entries and entries beyond `mismatch_tick + input_delay_ticks`.
    let horizon = current
        .mismatch_tick
        .saturating_add(u64::from(current.rollback_config.input_delay_ticks));
    let mut pruned_inputs: Vec<ReplayInputEntry> = current
        .inputs
        .iter()
        .copied()
        .filter(|e| e.tick <= horizon && !is_neutral_entry(e))
        .collect();
    pruned_inputs.sort_by_key(|e| (e.tick, e.player_id));
    if pruned_inputs.len() < current.inputs.len() {
        let mut cand = current.clone();
        cand.inputs.clone_from(&pruned_inputs);
        if let Some(out) = try_eval(&mut attempts, &cand) {
            current.inputs = pruned_inputs;
            current.mismatch_tick = out.mismatch_tick;
            current.local_hash.clone_from(&out.local_hash);
            current.remote_hash.clone_from(&out.remote_hash);
            best_outcome = out;
        }
    }

    // Stage 2: Fault profile reduction (perfect -> zero each dim -> bisect remaining dims).
    if current.fault_profile != FaultProfile::perfect() && attempts < max_attempts {
        let mut cand = current.clone();
        cand.fault_profile = FaultProfile::perfect();
        if let Some(out) = try_eval(&mut attempts, &cand) {
            current.fault_profile = FaultProfile::perfect();
            current.mismatch_tick = out.mismatch_tick;
            current.local_hash.clone_from(&out.local_hash);
            current.remote_hash.clone_from(&out.remote_hash);
            best_outcome = out;
        } else {
            // Try zeroing or bisecting each fault dimension deterministically.
            minimize_fault_profile(
                &mut current,
                &mut best_outcome,
                &mut attempts,
                &mut try_eval,
            );
        }
    }

    // Stage 3: Input schedule reduction (try empty -> chunked ddmin -> button/aim strip).
    if !current.inputs.is_empty() && attempts < max_attempts {
        let mut empty_cand = current.clone();
        empty_cand.inputs.clear();
        if let Some(out) = try_eval(&mut attempts, &empty_cand) {
            current.inputs.clear();
            current.mismatch_tick = out.mismatch_tick;
            current.local_hash.clone_from(&out.local_hash);
            current.remote_hash.clone_from(&out.remote_hash);
            best_outcome = out;
        } else {
            let mut entries = current.inputs.clone();
            let mut num_chunks = 2_usize;
            while entries.len() > 1 && num_chunks <= entries.len() && attempts < max_attempts {
                let chunk_size = entries.len().div_ceil(num_chunks);
                let mut removed_any = false;
                let mut start = 0_usize;
                while start < entries.len() && attempts < max_attempts {
                    let end = (start + chunk_size).min(entries.len());
                    if end == start {
                        break;
                    }
                    let mut trial_entries = Vec::with_capacity(entries.len() - (end - start));
                    trial_entries.extend_from_slice(&entries[..start]);
                    trial_entries.extend_from_slice(&entries[end..]);
                    let mut cand = current.clone();
                    cand.inputs.clone_from(&trial_entries);
                    if let Some(out) = try_eval(&mut attempts, &cand) {
                        entries = trial_entries;
                        current.inputs.clone_from(&entries);
                        current.mismatch_tick = out.mismatch_tick;
                        current.local_hash.clone_from(&out.local_hash);
                        current.remote_hash.clone_from(&out.remote_hash);
                        best_outcome = out;
                        removed_any = true;
                    } else {
                        start = end;
                    }
                }
                if removed_any {
                    num_chunks = num_chunks.saturating_sub(1).max(2);
                } else if num_chunks >= entries.len() {
                    break;
                } else {
                    num_chunks = (num_chunks * 2).min(entries.len());
                }
            }

            // Stage 3b: Strip single-entry fields (movement, aim, buttons) if budget remains.
            for idx in 0..entries.len() {
                if attempts >= max_attempts {
                    break;
                }
                if entries[idx].move_x != 0 || entries[idx].move_y != 0 {
                    let mut trial = entries.clone();
                    trial[idx].move_x = 0;
                    trial[idx].move_y = 0;
                    if is_neutral_entry(&trial[idx]) {
                        trial.remove(idx);
                        let mut cand = current.clone();
                        cand.inputs.clone_from(&trial);
                        if let Some(out) = try_eval(&mut attempts, &cand) {
                            entries = trial;
                            current.inputs.clone_from(&entries);
                            current.mismatch_tick = out.mismatch_tick;
                            current.local_hash.clone_from(&out.local_hash);
                            current.remote_hash.clone_from(&out.remote_hash);
                            best_outcome = out;
                            break;
                        }
                        continue;
                    }
                    let mut cand = current.clone();
                    cand.inputs.clone_from(&trial);
                    if let Some(out) = try_eval(&mut attempts, &cand) {
                        entries = trial;
                        current.inputs.clone_from(&entries);
                        current.mismatch_tick = out.mismatch_tick;
                        current.local_hash.clone_from(&out.local_hash);
                        current.remote_hash.clone_from(&out.remote_hash);
                        best_outcome = out;
                    }
                }
                if (entries[idx].aim_x != 0 || entries[idx].aim_y != 0) && attempts < max_attempts {
                    let mut trial = entries.clone();
                    trial[idx].aim_x = 0;
                    trial[idx].aim_y = 0;
                    let mut cand = current.clone();
                    cand.inputs.clone_from(&trial);
                    if let Some(out) = try_eval(&mut attempts, &cand) {
                        entries = trial;
                        current.inputs.clone_from(&entries);
                        current.mismatch_tick = out.mismatch_tick;
                        current.local_hash.clone_from(&out.local_hash);
                        current.remote_hash.clone_from(&out.remote_hash);
                        best_outcome = out;
                    }
                }
                let buttons = entries[idx].buttons;
                for bit in 0..16_u16 {
                    if attempts >= max_attempts {
                        break;
                    }
                    let mask = 1_u16 << bit;
                    if (buttons & mask) == 0 {
                        continue;
                    }
                    let mut trial = entries.clone();
                    trial[idx].buttons &= !mask;
                    let mut cand = current.clone();
                    cand.inputs.clone_from(&trial);
                    if let Some(out) = try_eval(&mut attempts, &cand) {
                        entries = trial;
                        current.inputs.clone_from(&entries);
                        current.mismatch_tick = out.mismatch_tick;
                        current.local_hash.clone_from(&out.local_hash);
                        current.remote_hash.clone_from(&out.remote_hash);
                        best_outcome = out;
                    }
                }
            }

            current.inputs = entries;
            current.inputs.retain(|e| !is_neutral_entry(e));
        }
    }

    current.inputs.sort_by_key(|e| (e.tick, e.player_id));
    current.fault_profile = current.fault_profile.canonicalized();

    // Stage 4: Final exact offline verification pass against `verify_net_repro`.
    let repro_verified =
        eval_bundle_reproduces(&current, kind, max_prediction_stall_ticks, make_sim).is_some_and(
            |out| {
                out.exact_verified
                    || (!best_outcome.local_hash.is_empty()
                        && out.local_hash == best_outcome.local_hash
                        && out.remote_hash == best_outcome.remote_hash)
            },
        );

    Ok(NetReproMinimization {
        bundle: current,
        attempts,
        repro_verified,
    })
}

fn minimize_fault_profile<F>(
    current: &mut NetReproBundle,
    best_outcome: &mut EvalOutcome,
    attempts: &mut usize,
    try_eval: &mut F,
) where
    F: FnMut(&mut usize, &NetReproBundle) -> Option<EvalOutcome>,
{
    let try_profile = |current: &mut NetReproBundle,
                       best_outcome: &mut EvalOutcome,
                       attempts: &mut usize,
                       try_eval: &mut F,
                       profile: FaultProfile|
     -> bool {
        let mut cand = current.clone();
        cand.fault_profile = profile.canonicalized();
        if let Some(out) = try_eval(attempts, &cand) {
            current.fault_profile = cand.fault_profile;
            current.mismatch_tick = out.mismatch_tick;
            current.local_hash.clone_from(&out.local_hash);
            current.remote_hash.clone_from(&out.remote_hash);
            *best_outcome = out;
            true
        } else {
            false
        }
    };

    // Reduce probability dimensions first, then latency/jitter.
    for dim in 0..3 {
        let val = match dim {
            0 => current.fault_profile.duplicate_pct,
            1 => current.fault_profile.reorder_pct,
            _ => current.fault_profile.drop_pct,
        };
        if val == 0.0 {
            continue;
        }
        let mut zeroed = current.fault_profile;
        match dim {
            0 => zeroed.duplicate_pct = 0.0,
            1 => zeroed.reorder_pct = 0.0,
            _ => zeroed.drop_pct = 0.0,
        }
        if !try_profile(current, best_outcome, attempts, try_eval, zeroed) {
            let mut lo = 0.0_f64;
            let mut hi = val;
            for _ in 0..4 {
                let mid = (lo + hi) * 0.5;
                let mut probe = current.fault_profile;
                match dim {
                    0 => probe.duplicate_pct = mid,
                    1 => probe.reorder_pct = mid,
                    _ => probe.drop_pct = mid,
                }
                if try_profile(current, best_outcome, attempts, try_eval, probe) {
                    hi = mid;
                } else {
                    lo = mid;
                }
            }
        }
    }

    if current.fault_profile.jitter_ms > 0 {
        let mut zeroed = current.fault_profile;
        zeroed.jitter_ms = 0;
        let _ = try_profile(current, best_outcome, attempts, try_eval, zeroed);
    }

    if current.fault_profile.rtt_ms > 0 {
        let mut zeroed = current.fault_profile;
        zeroed.rtt_ms = 0;
        if !try_profile(current, best_outcome, attempts, try_eval, zeroed) {
            let mut lo = 0_u32;
            let mut hi = current.fault_profile.rtt_ms;
            for _ in 0..4 {
                if hi <= lo + 1 {
                    break;
                }
                let mid = lo + (hi - lo) / 2;
                let mut probe = current.fault_profile;
                probe.rtt_ms = mid;
                if try_profile(current, best_outcome, attempts, try_eval, probe) {
                    hi = mid;
                } else {
                    lo = mid;
                }
            }
        }
    }
}
