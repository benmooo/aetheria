//! `rayon`-parallel deterministic synthetic playtest engine (`ADR-0006` §4).

use crate::error::VerifyError;
use crate::minimizer::{CrashCluster, RecordedFailure, cluster_failures};
use aetheria_math::{StateHash, Tick};
use aetheria_sim::InvariantViolation;
use rayon::prelude::*;
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use std::collections::BTreeSet;

/// Domain tag for deterministic per-worker seed partitioning (`ADR-0006` §4).
pub const BOT_SEED_DOMAIN: &[u8] = b"aetheria:bot:v1";

/// Supported synthetic playtest bot classes.
#[derive(
    Copy, Clone, Debug, Eq, PartialEq, Ord, PartialOrd, Hash, Serialize, Deserialize, JsonSchema,
)]
pub enum BotClass {
    /// Replays committed `.replay.json` scripts.
    Scripted,
    /// Coverage-guided fuzzer exploring novel state buckets.
    Fuzz,
    /// Goal-directed A*/utility search bot.
    Search,
}

impl BotClass {
    /// Stable wire/hash class ID.
    #[must_use]
    pub const fn id(self) -> u32 {
        match self {
            Self::Scripted => 1,
            Self::Fuzz => 2,
            Self::Search => 3,
        }
    }
}

/// Derives an independent deterministic seed per `(base_seed, bot_class, worker_idx)`.
#[must_use]
pub fn derive_worker_seed(base_seed: u64, bot_class: BotClass, worker_idx: u32) -> u64 {
    let mut hasher = blake3::Hasher::new();
    hasher.update(BOT_SEED_DOMAIN);
    hasher.update(&base_seed.to_le_bytes());
    hasher.update(&bot_class.id().to_le_bytes());
    hasher.update(&worker_idx.to_le_bytes());
    let digest = hasher.finalize();
    let b = digest.as_bytes();
    u64::from_le_bytes([b[0], b[1], b[2], b[3], b[4], b[5], b[6], b[7]])
}

/// Compact coverage fingerprint tuple (`ADR-0006` §4).
#[derive(
    Clone, Debug, Eq, PartialEq, Ord, PartialOrd, Hash, Serialize, Deserialize, JsonSchema,
)]
pub struct CoverageBucket {
    /// Current room index.
    pub room_id: u32,
    /// Coarse tile X bucket (`tile_x / 2`).
    pub bucket_x: i32,
    /// Coarse tile Y bucket (`tile_y / 2`).
    pub bucket_y: i32,
    /// Player HP quartile (`0..=3`).
    pub hp_quartile: u8,
    /// Active player/enemy state label.
    pub state_tag: String,
    /// Recent authoritative event kind.
    pub event_kind: String,
}

impl CoverageBucket {
    /// Constructs a bucket from tile coordinates using Euclidean division by 2.
    #[must_use]
    pub fn from_tile(
        room_id: u32,
        tile_x: i32,
        tile_y: i32,
        hp_quartile: u8,
        state_tag: impl Into<String>,
        event_kind: impl Into<String>,
    ) -> Self {
        Self {
            room_id,
            bucket_x: tile_x.div_euclid(2),
            bucket_y: tile_y.div_euclid(2),
            hp_quartile: hp_quartile.min(3),
            state_tag: state_tag.into(),
            event_kind: event_kind.into(),
        }
    }

    /// Computes a stable `BLAKE3` hex fingerprint string for deduplication.
    #[must_use]
    pub fn fingerprint(&self) -> StateHash {
        let mut hasher = blake3::Hasher::new();
        hasher.update(b"aetheria:cov:v1:");
        hasher.update(&self.room_id.to_le_bytes());
        hasher.update(&self.bucket_x.to_le_bytes());
        hasher.update(&self.bucket_y.to_le_bytes());
        hasher.update(&[self.hp_quartile]);
        hasher.update(&(self.state_tag.len() as u32).to_le_bytes());
        hasher.update(self.state_tag.as_bytes());
        hasher.update(&(self.event_kind.len() as u32).to_le_bytes());
        hasher.update(self.event_kind.as_bytes());
        StateHash::from_bytes(*hasher.finalize().as_bytes())
    }
}

/// Result produced by a single worker session.
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct SessionResult {
    /// Bot class that executed this session.
    pub bot_class: BotClass,
    /// Zero-based worker index.
    pub worker_idx: u32,
    /// Derived deterministic worker seed.
    pub seed: u64,
    /// Total ticks executed.
    pub ticks_run: u64,
    /// Final canonical simulation state hash.
    pub final_hash: StateHash,
    /// Earliest tick with an invariant violation (`None` if clean).
    pub first_violation_tick: Option<Tick>,
    /// Violations recorded during the session.
    pub violations: Vec<InvariantViolation>,
    /// Unique coverage bucket fingerprints visited.
    pub coverage_buckets: BTreeSet<String>,
    /// Recorded reproducible failures for clustering/minimization.
    pub failures: Vec<RecordedFailure>,
    /// Whether the bot achieved its objective/win condition.
    pub won: bool,
}

/// Configuration for [`run_playtest`].
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct PlaytestConfig {
    /// Base seed partitioned deterministically across workers.
    pub base_seed: u64,
    /// List of `(bot_class, worker_idx)` jobs to execute.
    pub workers: Vec<(BotClass, u32)>,
    /// Maximum simulation ticks per worker session.
    pub max_ticks: u64,
    /// Optional explicit `rayon` thread count (`None` uses default global pool).
    pub thread_count: Option<usize>,
}

impl PlaytestConfig {
    /// Convenience constructor launching `count` workers of a single [`BotClass`].
    #[must_use]
    pub fn uniform(base_seed: u64, bot_class: BotClass, count: u32, max_ticks: u64) -> Self {
        Self {
            base_seed,
            workers: (0..count).map(|idx| (bot_class, idx)).collect(),
            max_ticks,
            thread_count: None,
        }
    }
}

/// Deterministic bot execution policy implemented per worker inside `rayon`.
pub trait BotPolicy: Send {
    /// Executes an isolated playtest session and returns its structured result.
    fn run_session(&mut self, seed: u64, worker_idx: u32, max_ticks: u64) -> SessionResult;
}

/// Flattened violation entry carrying worker provenance.
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct PlaytestViolation {
    /// Bot class that hit the violation.
    pub bot_class: BotClass,
    /// Worker index.
    pub worker_idx: u32,
    /// Worker seed.
    pub seed: u64,
    /// Recorded violation payload.
    pub violation: InvariantViolation,
}

/// Aggregated, deterministically sorted report returned by [`run_playtest`].
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct PlaytestReport {
    /// Base seed used for partitioning.
    pub base_seed: u64,
    /// Total worker sessions run.
    pub total_sessions: usize,
    /// Sessions completing with zero violations.
    pub passed_sessions: usize,
    /// Sessions recording at least one violation.
    pub failed_sessions: usize,
    /// Count of unique coverage buckets visited across all workers.
    pub total_coverage_buckets: usize,
    /// Sorted unique coverage bucket fingerprints.
    pub coverage_buckets: Vec<String>,
    /// All sessions sorted by `(bot_class, worker_idx, seed, first_violation_tick)`.
    pub sessions: Vec<SessionResult>,
    /// All violations sorted by `(bot_class, worker_idx, seed, tick, rule_id)`.
    pub violations: Vec<PlaytestViolation>,
    /// Deduplicated crash clusters sorted by `cluster_key`.
    pub crash_clusters: Vec<CrashCluster>,
}

/// Executes all worker sessions in parallel using `rayon` and aggregates results
/// in strictly canonical order so thread count never alters the output report.
pub fn run_playtest<F>(config: &PlaytestConfig, factory: F) -> Result<PlaytestReport, VerifyError>
where
    F: Fn(BotClass, u32, u64) -> Box<dyn BotPolicy> + Sync,
{
    let exec = || -> Vec<SessionResult> {
        config
            .workers
            .par_iter()
            .map(|&(bot_class, worker_idx)| {
                let seed = derive_worker_seed(config.base_seed, bot_class, worker_idx);
                let mut policy = factory(bot_class, worker_idx, seed);
                let mut result = policy.run_session(seed, worker_idx, config.max_ticks);
                result.bot_class = bot_class;
                result.worker_idx = worker_idx;
                result.seed = seed;
                result.violations.sort_by(|a, b| {
                    a.tick
                        .cmp(&b.tick)
                        .then_with(|| a.phase.cmp(&b.phase))
                        .then_with(|| a.rule_id.cmp(&b.rule_id))
                        .then_with(|| a.detail.cmp(&b.detail))
                });
                result
            })
            .collect()
    };

    let mut sessions = match config.thread_count {
        Some(threads) => {
            if threads == 0 {
                return Err(VerifyError::InvalidArgs(
                    "thread_count must be >= 1".to_string(),
                ));
            }
            let pool = rayon::ThreadPoolBuilder::new()
                .num_threads(threads)
                .build()
                .map_err(|e| VerifyError::PlaytestFailed(e.to_string()))?;
            pool.install(exec)
        }
        None => exec(),
    };

    // Strict canonical sort independent of rayon scheduling order (ADR-0006 §4).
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
        base_seed: config.base_seed,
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
