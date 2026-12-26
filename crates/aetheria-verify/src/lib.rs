//! Static save-time validators, runtime invariant monitors, region-compressed
//! BFS reachability solvers, `rayon`-parallel bots, balance sweeps, distributed
//! farm sharding, studio worktree contracts, and `ddmin` minimizer.

pub mod agent_bench;
pub mod bisect;
pub mod blueprint_bots;
pub mod branch_compare;
pub mod error;
pub mod farm;
pub mod feel;
pub mod invariants;
pub mod minimizer;
pub mod net_fuzz;
pub mod playtest;
pub mod reachability;
pub mod sweep;
pub mod worktree;

pub use agent_bench::{
    AGENT_BENCH_SUITE_VERSION, AgentBenchReport, EXPECTED_TASK_COUNT, TaskCategory, TaskManifest,
    TaskMetrics, list_agent_tasks, load_baseline_report, run_agent_bench_suite, run_task_oracle,
};
pub use bisect::{
    BisectReport, BisectResultKind, bisect_first_hash_divergence, bisect_first_violation,
};
pub use blueprint_bots::{
    BlueprintSessionStats, FuzzBlueprintBot, ScriptedBlueprintBot, SearchBlueprintBot,
    build_sim_from_project, run_blueprint_session,
};
pub use branch_compare::{ReplayBranchReport, compare_replay_branches};
pub use error::VerifyError;
pub use farm::{
    FarmShardRequest, FarmShardResult, merge_shard_results, partition_seeds,
    partition_seeds_for_class, run_farm_shard,
};
pub use feel::{
    ContrastBreakdown, ContrastRegion, DEFAULT_ROLLING_WINDOW_TICKS, DEFAULT_SAMPLE_STRIDE_TICKS,
    DEFAULT_STUCK_DISPLACEMENT_EPS, FeelBandCheck, FeelBands, FeelConfig, FeelDelta, FeelReport,
    FeelTickSample, TtkDistribution, compute_feel_report, compute_palette_contrast_from_files,
    compute_tier1_contrast, count_reachable_walkable_tiles, diff_feel_reports,
    evaluate_band_checks, evaluate_default_roguelike_feel, evaluate_platformer_project_feel,
    evaluate_project_feel, evaluate_roguelike_project_feel, load_feel_bands,
    load_project_toml_files, parse_hex_rgb, percentile_sorted, relative_luminance,
    wcag_contrast_ratio,
};
pub use invariants::{
    EntityCapRule, FieldRangeRule, FiniteComponentsRule, InvariantCtx, InvariantMode,
    InvariantRule, InvariantSuite, MaxPenetrationRule, TickDurationMaxRule, map_severity,
};
pub use minimizer::{
    CRASH_CLUSTER_DOMAIN, CrashCluster, DEFAULT_MAX_MINIMIZE_ATTEMPTS, FailureSignature,
    MinimizationReport, RecordedFailure, cluster_failures, minimize_input_script,
};
pub use net_fuzz::{
    DEFAULT_FUZZ_SPEC_HASH, DEFAULT_NET_FUZZ_MINIMIZE_ATTEMPTS, DEFAULT_NET_FUZZ_PEER_TICKS,
    DesyncInjection, FuzzSim, NET_FUZZ_INPUT_DOMAIN, NetFuzzConfig, NetFuzzDesync,
    NetFuzzFailureKind, NetFuzzPreset, NetFuzzReport, NetReproMinimization,
    generate_input_schedule, minimize_net_repro_bundle, run_net_fuzz, run_net_fuzz_with,
    run_net_fuzz_with_injection, seeded_input_frame, write_repro_bundles,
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
