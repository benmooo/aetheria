//! Counterfactual replay branch comparator (`ai3.replay_branch_compare`).

use std::collections::BTreeMap;

use aetheria_math::StateHash;
use aetheria_sim::{InputFrame, SimRunner};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use crate::error::VerifyError;

/// Deterministic comparison summary between a baseline replay and a counterfactual branch
/// forked at `fork_tick` and stepped forward for `horizon_ticks`.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct ReplayBranchReport {
    /// Simulation tick where baseline and branch forked.
    pub fork_tick: u64,
    /// Final tick reached after stepping `horizon_ticks` ticks.
    pub end_tick: u64,
    /// Number of ticks compared between baseline and branch.
    pub ticks_compared: u64,
    /// `true` iff any tick hash or the final state hash differed.
    pub diverged: bool,
    /// Earliest tick whose `StateHash` differed between baseline and branch, if any.
    pub first_divergence_tick: Option<u64>,
    /// Hex `BLAKE3` state hash of the baseline at `end_tick`.
    pub baseline_final_hash: String,
    /// Hex `BLAKE3` state hash of the branch at `end_tick`.
    pub branch_final_hash: String,
    /// Alive ECS entity count of the baseline at `end_tick`.
    pub baseline_entity_count: usize,
    /// Alive ECS entity count of the branch at `end_tick`.
    pub branch_entity_count: usize,
    /// Signed difference `branch_entity_count - baseline_entity_count`.
    pub entity_count_delta: i64,
    /// Total authoritative simulation events emitted by the baseline over the horizon.
    pub baseline_event_count: u64,
    /// Total authoritative simulation events emitted by the branch over the horizon.
    pub branch_event_count: u64,
    /// Signed difference `branch_event_count - baseline_event_count`.
    pub event_count_delta: i64,
    /// Sorted map of numeric summary deltas (`branch - baseline`).
    pub metric_deltas: BTreeMap<String, f64>,
}

#[inline]
fn canonical_f64(value: f64) -> f64 {
    if value == 0.0 { 0.0 } else { value }
}

fn advance_to_fork<S: SimRunner>(runner: &mut S, fork_tick: u64) -> Result<StateHash, VerifyError> {
    let initial = runner.tick().as_u64();
    if initial > fork_tick {
        return Err(VerifyError::InvalidArgs(format!(
            "make_runner returned tick {initial} which is after fork_tick {fork_tick}"
        )));
    }
    let mut last_hash = None;
    while runner.tick().as_u64() < fork_tick {
        let report = runner.step(&[]);
        last_hash = Some(report.hash);
    }
    match last_hash {
        Some(hash) => Ok(hash),
        None => runner
            .state_hash()
            .map_err(|err| VerifyError::InvalidArgs(format!("failed to hash fork state: {err}"))),
    }
}

/// Forks two independent [`SimRunner`] instances via `make_runner`, advances both to
/// `fork_tick`, verifies their fork hashes match, then steps them tick-by-tick for
/// `horizon_ticks` against `baseline_inputs` and `branch_inputs`.
///
/// If an input slice is shorter than `horizon_ticks`, remaining ticks receive empty input.
pub fn compare_replay_branches<S, F>(
    make_runner: F,
    fork_tick: u64,
    baseline_inputs: &[InputFrame],
    branch_inputs: &[InputFrame],
    horizon_ticks: u64,
) -> Result<ReplayBranchReport, VerifyError>
where
    S: SimRunner,
    F: Fn() -> Result<S, VerifyError>,
{
    let mut baseline = make_runner()?;
    let mut branch = make_runner()?;

    let base_fork_hash = advance_to_fork(&mut baseline, fork_tick)?;
    let branch_fork_hash = advance_to_fork(&mut branch, fork_tick)?;
    if base_fork_hash != branch_fork_hash {
        return Err(VerifyError::InvalidArgs(format!(
            "non-deterministic fork at tick {fork_tick}: baseline {} != branch {}",
            base_fork_hash.to_hex(),
            branch_fork_hash.to_hex()
        )));
    }

    let mut first_divergence_tick: Option<u64> = None;
    let mut baseline_last_hash = base_fork_hash;
    let mut branch_last_hash = branch_fork_hash;
    let mut baseline_entity_count: usize = 0;
    let mut branch_entity_count: usize = 0;
    let mut baseline_event_count: u64 = 0;
    let mut branch_event_count: u64 = 0;
    let mut baseline_violation_count: u64 = 0;
    let mut branch_violation_count: u64 = 0;
    let mut baseline_cue_count: u64 = 0;
    let mut branch_cue_count: u64 = 0;

    for offset in 0..horizon_ticks {
        let idx = usize::try_from(offset).map_err(|_| {
            VerifyError::InvalidArgs(format!(
                "horizon_ticks {horizon_ticks} exceeds platform usize"
            ))
        })?;
        let base_slice = baseline_inputs
            .get(idx)
            .map_or(&[][..], std::slice::from_ref);
        let branch_slice = branch_inputs.get(idx).map_or(&[][..], std::slice::from_ref);

        let base_step = baseline.step(base_slice);
        let branch_step = branch.step(branch_slice);

        baseline_last_hash = base_step.hash;
        branch_last_hash = branch_step.hash;
        baseline_entity_count = base_step.entity_count as usize;
        branch_entity_count = branch_step.entity_count as usize;
        baseline_event_count += base_step.events.len() as u64;
        branch_event_count += branch_step.events.len() as u64;
        baseline_violation_count += base_step.violations.len() as u64;
        branch_violation_count += branch_step.violations.len() as u64;
        baseline_cue_count += base_step.presentation_cues.len() as u64;
        branch_cue_count += branch_step.presentation_cues.len() as u64;

        if first_divergence_tick.is_none() && base_step.hash != branch_step.hash {
            first_divergence_tick = Some(base_step.tick.as_u64());
        }
    }

    let end_tick = baseline.tick().as_u64();
    let baseline_final_hash = baseline_last_hash.to_hex();
    let branch_final_hash = branch_last_hash.to_hex();
    let entity_count_delta = branch_entity_count as i64 - baseline_entity_count as i64;
    let event_count_delta = branch_event_count as i64 - baseline_event_count as i64;
    let violation_count_delta = branch_violation_count as i64 - baseline_violation_count as i64;
    let presentation_cue_delta = branch_cue_count as i64 - baseline_cue_count as i64;
    let diverged = first_divergence_tick.is_some() || baseline_final_hash != branch_final_hash;

    let mut metric_deltas = BTreeMap::new();
    metric_deltas.insert(
        "entity_count_delta".to_string(),
        canonical_f64(entity_count_delta as f64),
    );
    metric_deltas.insert(
        "event_count_delta".to_string(),
        canonical_f64(event_count_delta as f64),
    );
    metric_deltas.insert(
        "presentation_cue_delta".to_string(),
        canonical_f64(presentation_cue_delta as f64),
    );
    metric_deltas.insert(
        "violation_count_delta".to_string(),
        canonical_f64(violation_count_delta as f64),
    );

    Ok(ReplayBranchReport {
        fork_tick,
        end_tick,
        ticks_compared: horizon_ticks,
        diverged,
        first_divergence_tick,
        baseline_final_hash,
        branch_final_hash,
        baseline_entity_count,
        branch_entity_count,
        entity_count_delta,
        baseline_event_count,
        branch_event_count,
        event_count_delta,
        metric_deltas,
    })
}
