//! Static save-time validators, runtime invariant monitors, region-compressed
//! BFS reachability solvers, `rayon`-parallel bots, and `ddmin` minimizer.

pub mod error;
pub mod invariants;
pub mod minimizer;
pub mod playtest;
pub mod reachability;

pub use error::VerifyError;
pub use invariants::{
    EntityCapRule, FieldRangeRule, FiniteComponentsRule, InvariantCtx, InvariantMode,
    InvariantRule, InvariantSuite, MaxPenetrationRule, TickDurationMaxRule, map_severity,
};
pub use minimizer::{
    CRASH_CLUSTER_DOMAIN, CrashCluster, DEFAULT_MAX_MINIMIZE_ATTEMPTS, FailureSignature,
    MinimizationReport, RecordedFailure, cluster_failures, minimize_input_script,
};
pub use playtest::{
    BOT_SEED_DOMAIN, BotClass, BotPolicy, CoverageBucket, PlaytestConfig, PlaytestReport,
    PlaytestViolation, SessionResult, derive_worker_seed, run_playtest,
};
pub use reachability::{
    ClearanceIssue, DEFAULT_MAX_EXPANDED_STATES, MAX_BITMASK_ITEMS, ReachabilityReport,
    SoftlockIssue, solve_level_reachability, solve_level_reachability_with_limit,
};

/// Returns this crate's canonical workspace name.
#[must_use]
pub const fn crate_name() -> &'static str {
    "aetheria-verify"
}

#[cfg(test)]
mod tests;
