//! Logarithmic invariant and hash-divergence bisector (`ai2.invariant_bisector`, M7c-3).

use aetheria_math::{StateHash, Tick};
use aetheria_sim::{InputScript, InvariantViolation, SimRunner, SimWorld, StepReport};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use crate::error::VerifyError;

/// Classification of a [`BisectReport`] outcome.
#[derive(Copy, Clone, Debug, Eq, PartialEq, Serialize, Deserialize, JsonSchema)]
pub enum BisectResultKind {
    /// No invariant violation or hash divergence was observed.
    Clean,
    /// An invariant predicate returned one or more violations.
    FoundViolation,
    /// An actual simulation state hash diverged from an expected checkpoint hash.
    FoundHashDivergence,
}

/// Deterministic bisection report locating the earliest bad tick or checkpoint.
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct BisectReport {
    /// High-level bisection outcome.
    pub kind: BisectResultKind,
    /// Earliest tick or checkpoint tick exhibiting the failure, if any.
    pub first_bad_tick: Option<Tick>,
    /// Latest tick or checkpoint tick confirmed clean prior to `first_bad_tick`, if any.
    pub last_good_tick: Option<Tick>,
    /// Total number of replay probes executed during bisection.
    pub probes_executed: usize,
    /// Cumulative number of simulation ticks stepped across all probes.
    pub ticks_replayed: u64,
    /// Expected hexadecimal state hash at `first_bad_tick` (hash divergence only).
    pub expected_hash: Option<String>,
    /// Actual hexadecimal state hash at `first_bad_tick` (hash divergence only).
    pub actual_hash: Option<String>,
    /// Violations returned by the predicate at `first_bad_tick` (violation bisection only).
    pub violations: Vec<InvariantViolation>,
    /// Human-readable diagnostic summary.
    pub detail: String,
}

fn replay_sim_to_tick<F>(
    build_sim: &mut F,
    inputs: &InputScript,
    min_allowed_tick: Tick,
    target_tick: Tick,
) -> Result<(SimWorld, Option<StepReport>, u64), VerifyError>
where
    F: FnMut() -> Result<SimWorld, VerifyError>,
{
    let mut sim = build_sim()?;
    let initial_tick = sim.tick();
    if initial_tick > min_allowed_tick {
        return Err(VerifyError::InvalidArgs(format!(
            "build_sim returned tick {initial_tick} which is after expected bound {min_allowed_tick}"
        )));
    }
    if initial_tick > target_tick {
        return Err(VerifyError::InvalidArgs(format!(
            "build_sim returned tick {initial_tick} which is after target tick {target_tick}"
        )));
    }

    let mut last_step = None;
    let mut steps_run = 0u64;
    while sim.tick() < target_tick {
        let cur = sim.tick();
        let frames = inputs.frames_at(cur);
        let report = sim.step(&frames);
        steps_run += 1;
        last_step = Some(report);
    }

    Ok((sim, last_step, steps_run))
}

#[inline]
fn sim_hash_at_tick(sim: &SimWorld, steps_run: u64) -> StateHash {
    if steps_run > 0 {
        sim.last_hash()
    } else {
        sim.state_hash().unwrap_or_else(|_| sim.last_hash())
    }
}

/// Binary-searches `[start_tick + 1 ..= end_tick]` in `O(log N)` replay probes to
/// find the earliest tick where `predicate(&sim, &last_step)` returns a non-empty
/// violation list.
///
/// Assumes `predicate` is monotonic over the search interval (once tripped, it
/// remains tripped through `end_tick`). If `end_tick <= start_tick`, returns
/// [`BisectResultKind::Clean`] immediately with `probes_executed == 0`. If the
/// probe at `end_tick` is clean, returns [`BisectResultKind::Clean`] in 1 probe.
pub fn bisect_first_violation<F, P>(
    mut build_sim: F,
    inputs: &InputScript,
    start_tick: Tick,
    end_tick: Tick,
    mut predicate: P,
) -> Result<BisectReport, VerifyError>
where
    F: FnMut() -> Result<SimWorld, VerifyError>,
    P: FnMut(&SimWorld, &StepReport) -> Vec<InvariantViolation>,
{
    if end_tick <= start_tick {
        return Ok(BisectReport {
            kind: BisectResultKind::Clean,
            first_bad_tick: None,
            last_good_tick: None,
            probes_executed: 0,
            ticks_replayed: 0,
            expected_hash: None,
            actual_hash: None,
            violations: Vec::new(),
            detail: format!("clean: empty search interval ({start_tick}..={end_tick})"),
        });
    }

    let mut probes_executed = 0usize;
    let mut ticks_replayed = 0u64;

    let (end_sim, end_step, end_steps) =
        replay_sim_to_tick(&mut build_sim, inputs, start_tick, end_tick)?;
    probes_executed += 1;
    ticks_replayed += end_steps;

    let end_report = end_step.ok_or_else(|| {
        VerifyError::InvalidArgs(format!("simulation did not advance to end_tick {end_tick}"))
    })?;
    let mut best_violations = predicate(&end_sim, &end_report);
    if best_violations.is_empty() {
        return Ok(BisectReport {
            kind: BisectResultKind::Clean,
            first_bad_tick: None,
            last_good_tick: Some(end_tick),
            probes_executed,
            ticks_replayed,
            expected_hash: None,
            actual_hash: None,
            violations: Vec::new(),
            detail: format!(
                "clean through tick {end_tick} ({probes_executed} probe, {ticks_replayed} ticks replayed)"
            ),
        });
    }

    let mut lo = start_tick.as_u64() + 1;
    let mut hi = end_tick.as_u64();
    while lo < hi {
        let mid = lo + (hi - lo) / 2;
        let mid_tick = Tick::new(mid);
        let (sim, step_opt, steps) =
            replay_sim_to_tick(&mut build_sim, inputs, start_tick, mid_tick)?;
        probes_executed += 1;
        ticks_replayed += steps;
        let step = step_opt.ok_or_else(|| {
            VerifyError::InvalidArgs(format!(
                "simulation did not advance to probe tick {mid_tick}"
            ))
        })?;
        let found = predicate(&sim, &step);
        if found.is_empty() {
            lo = mid + 1;
        } else {
            hi = mid;
            best_violations = found;
        }
    }

    let first_bad = Tick::new(lo);
    let last_good = Tick::new(lo - 1);
    Ok(BisectReport {
        kind: BisectResultKind::FoundViolation,
        first_bad_tick: Some(first_bad),
        last_good_tick: Some(last_good),
        probes_executed,
        ticks_replayed,
        expected_hash: None,
        actual_hash: None,
        violations: best_violations,
        detail: format!(
            "first violation at tick {first_bad} (last good tick {last_good}, {probes_executed} probes, {ticks_replayed} ticks replayed)"
        ),
    })
}

/// Binary-searches sorted `expected_checkpoints` in `O(log K)` replay probes to
/// pinpoint the earliest `(Tick, StateHash)` checkpoint where `actual_hash != expected_hash`.
pub fn bisect_first_hash_divergence<F>(
    mut build_sim: F,
    inputs: &InputScript,
    expected_checkpoints: &[(Tick, StateHash)],
) -> Result<BisectReport, VerifyError>
where
    F: FnMut() -> Result<SimWorld, VerifyError>,
{
    if expected_checkpoints.is_empty() {
        return Ok(BisectReport {
            kind: BisectResultKind::Clean,
            first_bad_tick: None,
            last_good_tick: None,
            probes_executed: 0,
            ticks_replayed: 0,
            expected_hash: None,
            actual_hash: None,
            violations: Vec::new(),
            detail: "clean: no expected checkpoints provided".to_string(),
        });
    }

    for pair in expected_checkpoints.windows(2) {
        if pair[0].0 > pair[1].0 {
            return Err(VerifyError::InvalidArgs(format!(
                "expected_checkpoints must be sorted by tick in ascending order ({} > {})",
                pair[0].0, pair[1].0
            )));
        }
    }

    let mut probes_executed = 0usize;
    let mut ticks_replayed = 0u64;

    let last_idx = expected_checkpoints.len() - 1;
    let (last_tick, last_expected) = expected_checkpoints[last_idx];
    let (last_sim, _, last_steps) =
        replay_sim_to_tick(&mut build_sim, inputs, last_tick, last_tick)?;
    probes_executed += 1;
    ticks_replayed += last_steps;

    let last_actual = sim_hash_at_tick(&last_sim, last_steps);
    if last_actual == last_expected {
        return Ok(BisectReport {
            kind: BisectResultKind::Clean,
            first_bad_tick: None,
            last_good_tick: Some(last_tick),
            probes_executed,
            ticks_replayed,
            expected_hash: None,
            actual_hash: None,
            violations: Vec::new(),
            detail: format!(
                "clean: final checkpoint at tick {last_tick} matched ({probes_executed} probe, {ticks_replayed} ticks replayed)"
            ),
        });
    }

    let mut bad_expected = last_expected;
    let mut bad_actual = last_actual;
    let mut lo = 0usize;
    let mut hi = last_idx;
    while lo < hi {
        let mid = lo + (hi - lo) / 2;
        let (mid_tick, mid_expected) = expected_checkpoints[mid];
        let (mid_sim, _, mid_steps) =
            replay_sim_to_tick(&mut build_sim, inputs, mid_tick, mid_tick)?;
        probes_executed += 1;
        ticks_replayed += mid_steps;

        let mid_actual = sim_hash_at_tick(&mid_sim, mid_steps);
        if mid_actual == mid_expected {
            lo = mid + 1;
        } else {
            hi = mid;
            bad_expected = mid_expected;
            bad_actual = mid_actual;
        }
    }

    let first_bad_tick = expected_checkpoints[lo].0;
    let last_good_tick = if lo > 0 {
        Some(expected_checkpoints[lo - 1].0)
    } else {
        None
    };
    let expected_hex = bad_expected.to_hex();
    let actual_hex = bad_actual.to_hex();

    Ok(BisectReport {
        kind: BisectResultKind::FoundHashDivergence,
        first_bad_tick: Some(first_bad_tick),
        last_good_tick,
        probes_executed,
        ticks_replayed,
        expected_hash: Some(expected_hex.clone()),
        actual_hash: Some(actual_hex.clone()),
        violations: Vec::new(),
        detail: format!(
            "hash divergence at tick {first_bad_tick} (expected {expected_hex}, actual {actual_hex}, {probes_executed} probes, {ticks_replayed} ticks replayed)"
        ),
    })
}
