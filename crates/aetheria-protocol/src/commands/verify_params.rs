//! Parameter and result types for `verify.*` commands.

use aetheria_sim::{InputFrame, InputScript, InvariantViolation, ReplayCheckpoint};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::Value;

use super::sim_params::{default_level_id, default_seed};

// ---------------------------------------------------------------------------
// verify.* (core)
// ---------------------------------------------------------------------------

/// Params for `verify.invariants`.
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct VerifyInvariantsParams {
    /// Target session identifier.
    pub world_id: String,
    /// Stop at first error/fatal violation when `true`.
    #[serde(default)]
    pub fail_fast: bool,
}

/// Result for `verify.invariants`.
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct VerifyInvariantsResult {
    /// `true` iff no error/fatal violations occurred.
    pub passed: bool,
    /// All observed violations.
    pub violations: Vec<InvariantViolation>,
    /// Number of rules checked.
    pub rules_checked: usize,
}

/// Params for `verify.reachability`.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct VerifyReachabilityParams {
    /// Optional loaded session identifier (defaults to embedded project when omitted).
    #[serde(default)]
    pub world_id: Option<String>,
    /// Level ID to check (defaults to `"floor_01_benchmark"`).
    #[serde(default = "default_level_id")]
    pub level_id: String,
    /// Player collider diameter in world units (`12.0` default).
    #[serde(default = "default_player_diameter")]
    pub player_diameter: f32,
}

const fn default_player_diameter() -> f32 {
    12.0
}

/// Result for `verify.reachability`.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct VerifyReachabilityResult {
    /// Serialized `aetheria_verify::ReachabilityReport` JSON.
    pub report: Value,
}

/// Params for `verify.playtest`.
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct VerifyPlaytestParams {
    /// Level ID to run synthetic bots on.
    #[serde(default = "default_level_id")]
    pub level_id: String,
    /// Base RNG seed partitioned deterministically per worker.
    #[serde(default = "default_seed")]
    pub base_seed: u64,
    /// Number of bot sessions to run in parallel via `rayon`.
    #[serde(default = "default_bot_sessions")]
    pub sessions: usize,
    /// Ticks per bot session.
    #[serde(default = "default_bot_ticks")]
    pub ticks_per_session: u64,
}

const fn default_bot_sessions() -> usize {
    4
}

const fn default_bot_ticks() -> u64 {
    120
}

/// Result for `verify.playtest`.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct VerifyPlaytestResult {
    /// Serialized deterministic `PlaytestReport` JSON.
    pub report: Value,
}

/// Params for `verify.minimize`.
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct VerifyMinimizeParams {
    /// Input script to minimize.
    pub inputs: InputScript,
    /// Target rule ID to preserve during shrinking.
    pub rule_id: String,
    /// Maximum minimization attempts.
    #[serde(default = "default_min_attempts")]
    pub max_attempts: usize,
}

const fn default_min_attempts() -> usize {
    64
}

/// Result for `verify.minimize`.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct VerifyMinimizeResult {
    /// Original script span in ticks.
    pub original_ticks: u64,
    /// Minimized script span in ticks.
    pub minimized_ticks: u64,
    /// Minimization attempts executed.
    pub attempts: usize,
    /// Resulting minimized input script.
    pub minimized_inputs: InputScript,
}

// ---------------------------------------------------------------------------
// verify.{sweep, farm_shard, farm_merge} (Horizon 2)
// ---------------------------------------------------------------------------

/// Params for `verify.sweep`.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct VerifySweepParams {
    /// Level ID evaluated across all variants (defaults to `"floor_01_hub"`).
    #[serde(default = "default_hub_level_id")]
    pub level_id: String,
    /// Base RNG seed partitioned deterministically across sessions.
    #[serde(default = "default_seed")]
    pub base_seed: u64,
    /// Number of independent seeds evaluated per variant (`2` default).
    #[serde(default = "default_seeds_per_variant")]
    pub seeds_per_variant: u32,
    /// Maximum ticks per bot session (`120` default).
    #[serde(default = "default_bot_ticks")]
    pub max_ticks: u64,
    /// Bot policy class (`"Search"`, `"Fuzz"`, or `"Scripted"`).
    #[serde(default = "default_search_bot_class")]
    pub bot_class: aetheria_verify::BotClass,
    /// Lower bound of target win rate (`0.0..=1.0`).
    #[serde(default = "default_win_rate_min")]
    pub target_win_rate_min: f64,
    /// Upper bound of target win rate (`0.0..=1.0`).
    #[serde(default = "default_win_rate_max")]
    pub target_win_rate_max: f64,
    /// Optional explicit `rayon` thread count.
    #[serde(default)]
    pub thread_count: Option<usize>,
    /// Parameter axes forming the Cartesian sweep grid.
    #[serde(default)]
    pub axes: Vec<aetheria_verify::KnobAxis>,
}

fn default_hub_level_id() -> String {
    "floor_01_hub".to_string()
}

const fn default_seeds_per_variant() -> u32 {
    2
}

const fn default_search_bot_class() -> aetheria_verify::BotClass {
    aetheria_verify::BotClass::Search
}

const fn default_win_rate_min() -> f64 {
    0.4
}

const fn default_win_rate_max() -> f64 {
    0.8
}

/// Result for `verify.sweep`.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct VerifySweepResult {
    /// Serialized `aetheria_verify::SweepReport` JSON.
    pub report: Value,
}

/// Params for `verify.farm_shard`.
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct VerifyFarmShardParams {
    /// Optional job identifier echoed in metadata.
    #[serde(default)]
    pub job_id: Option<String>,
    /// Zero-based shard index (`0..total_shards`).
    pub shard_id: u32,
    /// Total number of shards in this job (`>= 1`).
    pub total_shards: u32,
    /// Level ID evaluated by this shard (defaults to `"floor_01_hub"`).
    #[serde(default = "default_hub_level_id")]
    pub level_id: String,
    /// Base RNG seed shared across all shards.
    #[serde(default = "default_seed")]
    pub base_seed: u64,
    /// Total sessions across all shards (`4` default).
    #[serde(default = "default_farm_total_sessions")]
    pub total_sessions: u32,
    /// Maximum ticks per worker session (`120` default).
    #[serde(default = "default_bot_ticks")]
    pub max_ticks: u64,
    /// Bot policy class (`"Fuzz"`, `"Search"`, or `"Scripted"`).
    #[serde(default = "default_fuzz_bot_class")]
    pub bot_class: aetheria_verify::BotClass,
    /// Optional explicit `rayon` thread count.
    #[serde(default)]
    pub thread_count: Option<usize>,
}

const fn default_farm_total_sessions() -> u32 {
    4
}

const fn default_fuzz_bot_class() -> aetheria_verify::BotClass {
    aetheria_verify::BotClass::Fuzz
}

/// Result for `verify.farm_shard`.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct VerifyFarmShardResult {
    /// Serialized `aetheria_verify::FarmShardResult` JSON (with `shard_hash`).
    pub shard: Value,
}

/// Params for `verify.farm_merge`.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct VerifyFarmMergeParams {
    /// Shards returned by `verify.farm_shard` covering `0..total_shards`.
    pub shards: Vec<Value>,
}

/// Result for `verify.farm_merge`.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct VerifyFarmMergeResult {
    /// Merged canonical `aetheria_verify::PlaytestReport` JSON.
    pub report: Value,
}

// ---------------------------------------------------------------------------
// verify.{bisect, branch_compare} (root-cause MCP tools)
// ---------------------------------------------------------------------------

/// Params for `verify.bisect`.
///
/// When `world_id` is omitted, a fresh embedded blueprint simulation is built from
/// `level_id`/`seed`, making the command usable from a one-shot CLI invocation.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct VerifyBisectParams {
    /// Optional loaded session identifier (reconstructed from tick 0 when omitted).
    #[serde(default)]
    pub world_id: Option<String>,
    /// Level ID used when `world_id` is omitted (defaults to `"floor_01_benchmark"`).
    #[serde(default = "default_level_id")]
    pub level_id: String,
    /// Deterministic seed used when `world_id` is omitted.
    #[serde(default = "default_seed")]
    pub seed: u64,
    /// Optional input script override; defaults to the session's recorded inputs or empty.
    #[serde(default)]
    pub inputs: Option<InputScript>,
    /// Inclusive lower search bound tick (default `0`).
    #[serde(default)]
    pub start_tick: Option<u64>,
    /// Inclusive upper search bound tick (default: session current tick, or `max_ticks`/`120`).
    #[serde(default)]
    pub end_tick: Option<u64>,
    /// Alias horizon bound used when `end_tick` is omitted (e.g. `verify bisect --max-ticks N`).
    #[serde(default)]
    pub max_ticks: Option<u64>,
    /// Alias horizon bound used when `end_tick` is omitted (e.g. `verify bisect --ticks N`).
    #[serde(default)]
    pub ticks: Option<u64>,
    /// Optional invariant rule ID filter for violation bisection.
    #[serde(default)]
    pub rule_id: Option<String>,
    /// When present, run hash-divergence bisection against these expected checkpoints.
    #[serde(default)]
    pub expected_checkpoints: Option<Vec<ReplayCheckpoint>>,
}

/// Result for `verify.bisect`.
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct VerifyBisectResult {
    /// Deterministic bisection report.
    pub report: aetheria_verify::BisectReport,
}

/// Params for `verify.branch_compare`.
///
/// When `world_id` is omitted, a fresh embedded blueprint simulation is built from
/// `level_id`/`seed` and advanced to `fork_tick` with empty inputs.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct VerifyBranchCompareParams {
    /// Optional loaded session identifier (fork state restored from snapshot/checkpoint ring).
    #[serde(default)]
    pub world_id: Option<String>,
    /// Level ID used when `world_id` is omitted (defaults to `"floor_01_benchmark"`).
    #[serde(default = "default_level_id")]
    pub level_id: String,
    /// Deterministic seed used when `world_id` is omitted.
    #[serde(default = "default_seed")]
    pub seed: u64,
    /// Tick at which both branches fork (default: session current tick, or `0` without a session).
    #[serde(default)]
    pub fork_tick: Option<u64>,
    /// Number of ticks compared after `fork_tick` (default: `ticks`/`max_ticks`/`120`).
    #[serde(default)]
    pub horizon_ticks: Option<u64>,
    /// Alias horizon bound used when `horizon_ticks` is omitted.
    #[serde(default)]
    pub ticks: Option<u64>,
    /// Alias horizon bound used when `horizon_ticks` is omitted.
    #[serde(default)]
    pub max_ticks: Option<u64>,
    /// Per-offset input frames for the baseline branch (one frame per comparison tick).
    #[serde(default)]
    pub baseline_inputs: Vec<InputFrame>,
    /// Per-offset input frames for the counterfactual branch (one frame per comparison tick).
    #[serde(default)]
    pub branch_inputs: Vec<InputFrame>,
}

/// Result for `verify.branch_compare`.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct VerifyBranchCompareResult {
    /// Counterfactual replay branch comparison report.
    pub report: aetheria_verify::ReplayBranchReport,
}
