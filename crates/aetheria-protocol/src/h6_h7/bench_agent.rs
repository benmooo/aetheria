//! `bench.agent` handler (`aetheria_verify::agent_bench`).

use std::path::PathBuf;

use aetheria_spec::is_safe_relative_path;
use aetheria_verify::agent_bench::{
    AgentBenchReport, TaskManifest, TaskMetrics, list_agent_tasks, load_baseline_report,
    run_agent_bench_suite, run_task_oracle,
};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use crate::error::{ErrorCode, ProtocolError};

use super::{DEFAULT_BENCH_SUITE_DIR, default_true};

/// Params for `bench.agent`.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct BenchAgentParams {
    /// Benchmark suite directory (defaults to `"benchmarks/agent_tasks"`).
    #[serde(default)]
    pub suite_dir: Option<String>,
    /// When `true`, list and validate task manifests without running oracles.
    #[serde(default)]
    pub list: bool,
    /// Optional single task ID to evaluate.
    #[serde(default)]
    pub task_id: Option<String>,
    /// When `true`, run the full 12-task benchmark suite (default when neither `list` nor `task_id` is set).
    #[serde(default)]
    pub suite: bool,
    /// Evaluate tasks with their `reference/` solution overlay (`true` default).
    #[serde(default = "default_true")]
    pub use_reference: bool,
    /// Optional overlay directory applied when running a single `task_id`.
    #[serde(default)]
    pub overlay_dir: Option<String>,
    /// When `true`, attach `baseline.json` if present.
    #[serde(default)]
    pub include_baseline: bool,
}

impl Default for BenchAgentParams {
    fn default() -> Self {
        Self {
            suite_dir: None,
            list: false,
            task_id: None,
            suite: false,
            use_reference: true,
            overlay_dir: None,
            include_baseline: false,
        }
    }
}

/// Result for `bench.agent`.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct BenchAgentResult {
    /// Benchmark suite version.
    pub suite_version: u32,
    /// Total tasks listed or evaluated.
    pub total_tasks: usize,
    /// Tasks whose oracle passed (0 when `list == true`).
    pub passed_tasks: usize,
    /// Pass rate (`0.0..=1.0`).
    pub pass_rate: f64,
    /// Median oracle wall time in milliseconds.
    pub median_wall_ms: u64,
    /// Median estimated perception tokens (`bytes / 4`).
    pub median_tokens: u64,
    /// Evaluated per-task metrics (empty when `list == true`).
    pub tasks: Vec<TaskMetrics>,
    /// Task manifests (populated when `list == true`).
    #[serde(skip_serializing_if = "Vec::is_empty", default)]
    pub task_manifests: Vec<TaskManifest>,
    /// Optional committed baseline report.
    #[serde(skip_serializing_if = "Option::is_none", default)]
    pub baseline: Option<AgentBenchReport>,
}

pub fn handle_bench_agent(p: BenchAgentParams) -> Result<BenchAgentResult, ProtocolError> {
    let suite_dir = PathBuf::from(p.suite_dir.as_deref().unwrap_or(DEFAULT_BENCH_SUITE_DIR));
    let baseline = if p.include_baseline && suite_dir.join("baseline.json").is_file() {
        Some(
            load_baseline_report(&suite_dir)
                .map_err(|e| ProtocolError::new(ErrorCode::ErrInvalidParams, e.to_string()))?,
        )
    } else {
        None
    };

    if p.list {
        let manifests = list_agent_tasks(&suite_dir)
            .map_err(|e| ProtocolError::new(ErrorCode::ErrInvalidParams, e.to_string()))?;
        return Ok(BenchAgentResult {
            suite_version: aetheria_verify::AGENT_BENCH_SUITE_VERSION,
            total_tasks: manifests.len(),
            passed_tasks: 0,
            pass_rate: 0.0,
            median_wall_ms: 0,
            median_tokens: 0,
            tasks: Vec::new(),
            task_manifests: manifests,
            baseline,
        });
    }

    if let Some(ref task_id) = p.task_id {
        if !is_safe_relative_path(task_id) || task_id.contains('/') || task_id.contains('\\') {
            return Err(ProtocolError::path_escape(format!(
                "ERR_PATH_ESCAPE: invalid task_id `{task_id}`"
            )));
        }
        let manifests = list_agent_tasks(&suite_dir)
            .map_err(|e| ProtocolError::new(ErrorCode::ErrInvalidParams, e.to_string()))?;
        let manifest = manifests
            .iter()
            .find(|m| m.task_id == *task_id)
            .ok_or_else(|| {
                ProtocolError::invalid_params(format!("Unknown benchmark task_id `{task_id}`"))
            })?;
        let ref_dir = suite_dir.join(&manifest.task_id).join("reference");
        let overlay_path_owned: Option<PathBuf> = if let Some(ref ov) = p.overlay_dir {
            Some(PathBuf::from(ov))
        } else if p.use_reference {
            Some(ref_dir)
        } else {
            None
        };
        let metrics = run_task_oracle(&suite_dir, manifest, overlay_path_owned.as_deref())
            .map_err(|e| ProtocolError::new(ErrorCode::ErrInternal, e.to_string()))?;
        let report = AgentBenchReport::from_tasks(vec![metrics]);
        return Ok(BenchAgentResult {
            suite_version: report.suite_version,
            total_tasks: report.total_tasks,
            passed_tasks: report.passed_tasks,
            pass_rate: report.pass_rate,
            median_wall_ms: report.median_wall_ms,
            median_tokens: report.median_tokens,
            tasks: report.tasks,
            task_manifests: Vec::new(),
            baseline,
        });
    }

    let report = run_agent_bench_suite(&suite_dir, p.use_reference)
        .map_err(|e| ProtocolError::new(ErrorCode::ErrInternal, e.to_string()))?;
    Ok(BenchAgentResult {
        suite_version: report.suite_version,
        total_tasks: report.total_tasks,
        passed_tasks: report.passed_tasks,
        pass_rate: report.pass_rate,
        median_wall_ms: report.median_wall_ms,
        median_tokens: report.median_tokens,
        tasks: report.tasks,
        task_manifests: Vec::new(),
        baseline,
    })
}
