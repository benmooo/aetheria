use std::collections::BTreeMap;

use aetheria_math::canonicalize_f64;
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::Value;

/// Current benchmark suite schema version.
pub const AGENT_BENCH_SUITE_VERSION: u32 = 1;
/// Canonical number of tasks in the suite (4 categories × 3 tasks).
pub const EXPECTED_TASK_COUNT: usize = 12;

/// Benchmark task category (`ADR-0011` §2.1).
#[derive(
    Copy, Clone, Debug, Eq, PartialEq, Ord, PartialOrd, Hash, Serialize, Deserialize, JsonSchema,
)]
#[serde(rename_all = "snake_case")]
pub enum TaskCategory {
    /// Reconstruct & fix a bug from a failing replay/invariant fixture.
    BugfixFromReplay,
    /// Tune combat/economy tables so metrics land inside target bands.
    BalanceTuning,
    /// Author or repair level layouts passing reachability & clearance solvers.
    LevelAuthoring,
    /// Add a feature, audio cue, declarative UI screen, or deterministic script.
    FeatureUiAddition,
}

/// Self-contained task manifest stored in `benchmarks/agent_tasks/<task_id>/task.json`.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct TaskManifest {
    /// Stable task identifier matching directory name.
    pub task_id: String,
    /// Task category (4 categories × 3 tasks).
    pub category: TaskCategory,
    /// Human-readable short title.
    pub title: String,
    /// Concise task prompt given to the agent.
    pub description: String,
    /// Base game template (`"crypt_roguelike"` or `"skybound_platformer"`).
    pub game_template: String,
    /// Project-relative paths/prefixes writable by the agent.
    pub allowed_paths: Vec<String>,
    /// Allowed MCP tool capabilities for this task.
    pub allowed_mcp_tools: Vec<String>,
    /// Maximum estimated perception token budget.
    pub token_budget: u64,
    /// Maximum wall-clock time budget in milliseconds.
    pub time_budget_ms: u64,
    /// Holdout seeds executed by the oracle (not exposed in prompt).
    pub holdout_seeds: Vec<u64>,
    /// Deterministic oracle identifier resolved by `evaluate_oracle`.
    pub oracle_id: String,
    /// Optional structured parameters consumed by the grading oracle.
    #[serde(default)]
    pub oracle_params: BTreeMap<String, Value>,
    /// Expected baseline MCP tool call count recorded for reference telemetry.
    #[serde(default)]
    pub reference_tool_calls: u32,
    /// Expected Tier-1 contact sheet / frame requests for reference telemetry.
    #[serde(default)]
    pub reference_tier1_frames: u32,
}

/// Per-task benchmark metrics (`ADR-0011` §2.2).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct TaskMetrics {
    /// Stable task identifier.
    pub task_id: String,
    /// Task category.
    pub category: TaskCategory,
    /// Whether the deterministic grading oracle passed.
    pub passed: bool,
    /// Wall-clock grading duration in milliseconds.
    pub wall_time_ms: u64,
    /// MCP tool calls executed by the agent/reference harness.
    pub mcp_tool_calls: u32,
    /// Estimated perception tokens (`bytes / 4` across manifests, fixtures, and oracle output).
    pub perception_tokens_est: u64,
    /// Number of Tier-1 frame / contact-sheet renders requested.
    pub tier1_frames_requested: u32,
    /// `true` when repeated oracle evaluations produced identical output digests.
    pub determinism_verified: bool,
    /// Structured oracle pass/fail diagnostics.
    pub oracle_diagnostics: Vec<String>,
}

/// Aggregate report produced by [`super::run_agent_bench_suite`] (`ADR-0011` §2.2).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct AgentBenchReport {
    /// Benchmark suite format version.
    pub suite_version: u32,
    /// Total tasks evaluated.
    pub total_tasks: usize,
    /// Number of tasks whose oracle passed.
    pub passed_tasks: usize,
    /// Fraction of passed tasks (`0.0..=1.0`).
    pub pass_rate: f64,
    /// Median wall-clock duration across tasks in milliseconds.
    pub median_wall_ms: u64,
    /// Median estimated perception tokens across tasks.
    pub median_tokens: u64,
    /// Per-task metrics sorted strictly by `task_id`.
    pub tasks: Vec<TaskMetrics>,
}

impl AgentBenchReport {
    /// Computes an [`AgentBenchReport`] from individual [`TaskMetrics`].
    #[must_use]
    pub fn from_tasks(mut tasks: Vec<TaskMetrics>) -> Self {
        tasks.sort_by(|a, b| a.task_id.cmp(&b.task_id));
        let total_tasks = tasks.len();
        let passed_tasks = tasks.iter().filter(|t| t.passed).count();
        let pass_rate = if total_tasks > 0 {
            canonicalize_f64(passed_tasks as f64 / total_tasks as f64)
        } else {
            0.0
        };

        let mut walls: Vec<u64> = tasks.iter().map(|t| t.wall_time_ms).collect();
        walls.sort_unstable();
        let median_wall_ms = median_u64(&walls);

        let mut tokens: Vec<u64> = tasks.iter().map(|t| t.perception_tokens_est).collect();
        tokens.sort_unstable();
        let median_tokens = median_u64(&tokens);

        Self {
            suite_version: AGENT_BENCH_SUITE_VERSION,
            total_tasks,
            passed_tasks,
            pass_rate,
            median_wall_ms,
            median_tokens,
            tasks,
        }
    }
}

fn median_u64(sorted: &[u64]) -> u64 {
    if sorted.is_empty() {
        return 0;
    }
    let mid = sorted.len() / 2;
    if sorted.len().is_multiple_of(2) {
        sorted[mid - 1] / 2 + sorted[mid] / 2
    } else {
        sorted[mid]
    }
}
