//! 12-task E2E agent iteration benchmark suite & isolated oracle runner (`ADR-0011` §2).
//!
//! Tasks live under `benchmarks/agent_tasks/<task_id>/` with:
//! - `task.json` — self-contained manifest (category, budgets, allowed paths/tools, holdout seeds)
//! - `fixture/` — starting snapshot (expected to fail the deterministic grading oracle)
//! - `reference/` — reference solution overlay (expected to pass 12/12 deterministically)

mod oracles;
mod oracles_ext;
mod types;
mod worktree;

pub use types::{
    AGENT_BENCH_SUITE_VERSION, AgentBenchReport, EXPECTED_TASK_COUNT, TaskCategory, TaskManifest,
    TaskMetrics,
};
pub use worktree::{
    list_agent_tasks, load_baseline_report, run_agent_bench_suite, run_task_oracle,
};
