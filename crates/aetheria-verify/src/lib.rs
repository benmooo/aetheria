//! Static save-time validators, runtime invariant monitors, region-compressed
//! BFS reachability solvers, `rayon`-parallel bots, balance sweeps, distributed
//! farm sharding, studio worktree contracts, and `ddmin` minimizer.

pub mod blueprint_bots;
pub mod error;
pub mod farm;
pub mod invariants;
pub mod minimizer;
pub mod playtest;
pub mod reachability;
pub mod sweep;
pub mod worktree;

pub use blueprint_bots::{
    BlueprintSessionStats, FuzzBlueprintBot, ScriptedBlueprintBot, SearchBlueprintBot,
    build_sim_from_project, run_blueprint_session,
};
pub use error::VerifyError;
pub use farm::{
    FarmShardRequest, FarmShardResult, merge_shard_results, partition_seeds,
    partition_seeds_for_class, run_farm_shard,
};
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
    ClearanceIssue, DEFAULT_MAX_EXPANDED_STATES, MAX_BITMASK_ITEMS, MovingPlatformLink,
    PlatformerEdgeKind, PlatformerReachConfig, PlatformerReachReport, ReachabilityReport,
    SoftlockIssue, solve_level_reachability, solve_level_reachability_with_limit,
    solve_platformer_reachability,
};
pub use sweep::{
    KnobAxis, KnobSetting, SweepConfig, SweepReport, SweepVariant, SweepVariantResult,
    VariantMetrics, apply_knob_settings, expand_sweep_grid, run_parameter_sweep,
};
pub use worktree::{StudioRole, WorktreeAuditReport, audit_worktree_changes};

/// Returns this crate's canonical workspace name.
#[must_use]
pub const fn crate_name() -> &'static str {
    "aetheria-verify"
}

#[cfg(test)]
mod tests;
