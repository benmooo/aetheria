//! Distributed headless bot farm sharding and deterministic merge (`M4.3` / `AKA-187`).

use std::collections::BTreeSet;

use aetheria_math::StateHash;
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use crate::error::VerifyError;
use crate::minimizer::{RecordedFailure, cluster_failures};
use crate::playtest::{
    BotClass, BotPolicy, PlaytestConfig, PlaytestReport, PlaytestViolation, SessionResult,
    derive_worker_seed, run_playtest,
};

/// Work assignment request for a single distributed bot farm shard.
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct FarmShardRequest {
    /// Base RNG seed shared across all shards.
    pub base_seed: u64,
    /// Bot policy class executed by this farm run.
    pub bot_class: BotClass,
    /// Total sessions across all shards.
    pub total_sessions: u32,
    /// Maximum ticks per worker session.
    pub max_ticks: u64,
    /// Zero-based shard identifier (`0..total_shards`).
    pub shard_id: u32,
    /// Total number of shards in this job (`>= 1`).
    pub total_shards: u32,
    /// Optional explicit `rayon` thread count for this shard.
    pub thread_count: Option<usize>,
}

/// Deterministic output returned by a single farm shard.
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct FarmShardResult {
    /// Base RNG seed shared across all shards.
    pub base_seed: u64,
    /// Bot policy class executed by this shard.
    pub bot_class: BotClass,
    /// Total sessions across the entire farm job.
    pub total_sessions: u32,
    /// Maximum ticks per session.
    pub max_ticks: u64,
    /// Zero-based shard identifier.
    pub shard_id: u32,
    /// Total shard count expected at merge time.
    pub total_shards: u32,
    /// Sorted list of worker indices executed by this shard.
    pub worker_indices: Vec<u32>,
    /// Sorted worker session results produced by this shard.
    pub sessions: Vec<SessionResult>,
    /// Integrity digest covering shard metadata and canonical session JSON.
    pub shard_hash: StateHash,
}

/// Disjoint round-robin seed partition for `(shard_id, total_shards)` using [`BotClass::Fuzz`].
pub fn partition_seeds(
    base_seed: u64,
    total_sessions: u32,
    shard_id: u32,
    total_shards: u32,
) -> Result<Vec<(u32, u64)>, VerifyError> {
    partition_seeds_for_class(
        base_seed,
        BotClass::Fuzz,
        total_sessions,
        shard_id,
        total_shards,
    )
}

/// Disjoint round-robin seed partition for an explicit [`BotClass`].
pub fn partition_seeds_for_class(
    base_seed: u64,
    bot_class: BotClass,
    total_sessions: u32,
    shard_id: u32,
    total_shards: u32,
) -> Result<Vec<(u32, u64)>, VerifyError> {
    if total_shards == 0 {
        return Err(VerifyError::InvalidArgs(
            "total_shards must be >= 1".to_string(),
        ));
    }
    if shard_id >= total_shards {
        return Err(VerifyError::InvalidArgs(format!(
            "shard_id {shard_id} out of bounds for total_shards {total_shards}"
        )));
    }
    let mut out = Vec::new();
    for worker_idx in 0..total_sessions {
        if worker_idx % total_shards == shard_id {
            out.push((
                worker_idx,
                derive_worker_seed(base_seed, bot_class, worker_idx),
            ));
        }
    }
    Ok(out)
}

fn compute_shard_hash(
    shard_id: u32,
    total_shards: u32,
    base_seed: u64,
    sessions: &[SessionResult],
) -> Result<StateHash, VerifyError> {
    let mut hasher = blake3::Hasher::new();
    hasher.update(b"aetheria:farm_shard:v1:");
    hasher.update(&base_seed.to_le_bytes());
    hasher.update(&shard_id.to_le_bytes());
    hasher.update(&total_shards.to_le_bytes());
    let json = serde_json::to_vec(sessions).map_err(|e| VerifyError::Json(e.to_string()))?;
    hasher.update(&(json.len() as u64).to_le_bytes());
    hasher.update(&json);
    Ok(StateHash::from_bytes(*hasher.finalize().as_bytes()))
}

/// Executes one shard of a distributed bot farm job and stamps its `shard_hash`.
pub fn run_farm_shard<F>(req: &FarmShardRequest, factory: F) -> Result<FarmShardResult, VerifyError>
where
    F: Fn(BotClass, u32, u64) -> Box<dyn BotPolicy> + Sync,
{
    let assigned = partition_seeds_for_class(
        req.base_seed,
        req.bot_class,
        req.total_sessions,
        req.shard_id,
        req.total_shards,
    )?;
    let worker_indices: Vec<u32> = assigned.iter().map(|&(idx, _)| idx).collect();
    let cfg = PlaytestConfig {
        base_seed: req.base_seed,
        workers: worker_indices
            .iter()
            .map(|&idx| (req.bot_class, idx))
            .collect(),
        max_ticks: req.max_ticks,
        thread_count: req.thread_count,
    };
    let report = run_playtest(&cfg, factory)?;
    let shard_hash = compute_shard_hash(
        req.shard_id,
        req.total_shards,
        req.base_seed,
        &report.sessions,
    )?;
    Ok(FarmShardResult {
        base_seed: req.base_seed,
        bot_class: req.bot_class,
        total_sessions: req.total_sessions,
        max_ticks: req.max_ticks,
        shard_id: req.shard_id,
        total_shards: req.total_shards,
        worker_indices,
        sessions: report.sessions,
        shard_hash,
    })
}

/// Validates completeness, non-overlap, and integrity across shards `0..total_shards`,
/// then merges into a canonical [`PlaytestReport`] identical to a single-node run.
pub fn merge_shard_results(shards: &[FarmShardResult]) -> Result<PlaytestReport, VerifyError> {
    let Some(first) = shards.first() else {
        return Err(VerifyError::InvalidArgs(
            "cannot merge empty shard list".to_string(),
        ));
    };
    let base_seed = first.base_seed;
    let total_sessions = first.total_sessions;
    let total_shards = first.total_shards;

    if total_shards == 0 {
        return Err(VerifyError::InvalidArgs(
            "total_shards must be >= 1".to_string(),
        ));
    }

    let mut seen_shards: BTreeSet<u32> = BTreeSet::new();
    let mut seen_workers: BTreeSet<u32> = BTreeSet::new();
    let mut sessions: Vec<SessionResult> = Vec::new();

    for shard in shards {
        if shard.base_seed != base_seed
            || shard.total_sessions != total_sessions
            || shard.total_shards != total_shards
        {
            return Err(VerifyError::InvalidArgs(
                "shard metadata mismatch during merge".to_string(),
            ));
        }
        if shard.shard_id >= total_shards {
            return Err(VerifyError::InvalidArgs(format!(
                "invalid shard_id {} for total_shards {total_shards}",
                shard.shard_id
            )));
        }
        if !seen_shards.insert(shard.shard_id) {
            return Err(VerifyError::InvalidArgs(format!(
                "duplicate shard_id {}",
                shard.shard_id
            )));
        }
        let expected_hash = compute_shard_hash(
            shard.shard_id,
            shard.total_shards,
            shard.base_seed,
            &shard.sessions,
        )?;
        if expected_hash != shard.shard_hash {
            return Err(VerifyError::InvalidArgs(format!(
                "shard {} integrity hash mismatch",
                shard.shard_id
            )));
        }
        for s in &shard.sessions {
            if !seen_workers.insert(s.worker_idx) {
                return Err(VerifyError::InvalidArgs(format!(
                    "overlapping worker_idx {} across shards",
                    s.worker_idx
                )));
            }
            sessions.push(s.clone());
        }
    }

    if seen_shards.len() != total_shards as usize {
        return Err(VerifyError::InvalidArgs(format!(
            "missing shards: received {}, expected {total_shards}",
            seen_shards.len()
        )));
    }
    if seen_workers.len() != total_sessions as usize {
        return Err(VerifyError::InvalidArgs(format!(
            "incomplete worker coverage: received {}, expected {total_sessions}",
            seen_workers.len()
        )));
    }

    sessions.sort_by(|a, b| {
        a.bot_class
            .cmp(&b.bot_class)
            .then_with(|| a.worker_idx.cmp(&b.worker_idx))
            .then_with(|| a.seed.cmp(&b.seed))
            .then_with(|| a.first_violation_tick.cmp(&b.first_violation_tick))
    });

    let mut all_cov: BTreeSet<String> = BTreeSet::new();
    let mut violations: Vec<PlaytestViolation> = Vec::new();
    let mut all_failures: Vec<RecordedFailure> = Vec::new();
    let mut passed_sessions = 0usize;
    let mut failed_sessions = 0usize;

    for s in &sessions {
        if s.violations.is_empty() && s.failures.is_empty() {
            passed_sessions += 1;
        } else {
            failed_sessions += 1;
        }
        all_cov.extend(s.coverage_buckets.iter().cloned());
        for v in &s.violations {
            violations.push(PlaytestViolation {
                bot_class: s.bot_class,
                worker_idx: s.worker_idx,
                seed: s.seed,
                violation: v.clone(),
            });
        }
        all_failures.extend(s.failures.iter().cloned());
    }

    violations.sort_by(|a, b| {
        a.bot_class
            .cmp(&b.bot_class)
            .then_with(|| a.worker_idx.cmp(&b.worker_idx))
            .then_with(|| a.seed.cmp(&b.seed))
            .then_with(|| a.violation.tick.cmp(&b.violation.tick))
            .then_with(|| a.violation.rule_id.cmp(&b.violation.rule_id))
    });

    let crash_clusters = cluster_failures(&all_failures);
    let coverage_buckets: Vec<String> = all_cov.into_iter().collect();

    Ok(PlaytestReport {
        base_seed,
        total_sessions: sessions.len(),
        passed_sessions,
        failed_sessions,
        total_coverage_buckets: coverage_buckets.len(),
        coverage_buckets,
        sessions,
        violations,
        crash_clusters,
    })
}
