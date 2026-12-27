//! Public data types for deterministic autonomous repair proposals and reports.

use aetheria_ecs::EntityId;
use aetheria_sim::{InvariantViolation, Severity};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::Value;

/// Default maximum proposals generated per individual violation.
pub const DEFAULT_MAX_PROPOSALS_PER_ISSUE: usize = 2;
/// Default global ceiling on proposals retained/evaluated per repair run.
pub const DEFAULT_MAX_TOTAL_PROPOSALS: usize = 16;

/// Concrete mutation proposed to repair an invariant failure.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
pub enum RepairAction {
    /// Patch a component's JSON fields on an existing entity.
    PatchComponent {
        /// Target entity handle.
        entity: EntityId,
        /// Canonical component name.
        component: String,
        /// JSON patch validated by the ECS schema.
        patch: Value,
    },
    /// Despawn an entity (used for entity-cap relief).
    DespawnEntity {
        /// Target entity handle.
        entity: EntityId,
    },
    /// Domain-specific repair action evaluated by the host.
    Custom {
        /// Stable custom action kind.
        kind: String,
        /// Structured deterministic payload.
        payload: Value,
    },
}

/// Bounded deterministic candidate repair produced by [`super::AutoRepairEngine`].
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct RepairProposal {
    /// Stable deterministic proposal identifier.
    pub id: String,
    /// Invariant rule or reachability domain that triggered this proposal.
    pub rule_id: String,
    /// Mutation to apply.
    pub action: RepairAction,
    /// Human-readable summary.
    pub description: String,
    /// Relative cost used to rank passing repairs (lower is preferred).
    pub estimated_cost: u32,
}

/// Outcome of dry-running one proposal.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct RepairCheck {
    /// Whether the primary issue is resolved.
    pub resolved: bool,
    /// Violations still present after the proposed repair.
    pub remaining_violations: Vec<InvariantViolation>,
    /// Optional reachability outcome after the repair.
    pub reachability_ok: Option<bool>,
}

impl RepairCheck {
    /// Returns `true` when the issue is resolved, no blocking violation remains, and
    /// reachability (when reported) succeeded.
    #[must_use]
    pub fn all_clear(&self) -> bool {
        self.resolved
            && self
                .remaining_violations
                .iter()
                .all(|v| !matches!(v.severity, Severity::Error | Severity::Fatal))
            && self.reachability_ok.unwrap_or(true)
    }
}

/// Proposal paired with its passing dry-run evidence.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct VerifiedRepair {
    /// Evaluated proposal.
    pub proposal: RepairProposal,
    /// Dry-run result returned by the evaluator.
    pub dry_run: RepairCheck,
    /// Always `true` for entries retained in the passing set.
    pub preflight_passed: bool,
}

/// Deterministic report produced by [`super::AutoRepairEngine::run`].
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct AutoRepairReport {
    /// Number of original issues (violations plus unreachable reachability) considered.
    pub issues_considered: usize,
    /// Number of proposals supplied to the run before deduplication/truncation.
    pub proposals_generated: usize,
    /// Number of proposals actually evaluated.
    pub proposals_tested: usize,
    /// Preflight-passing repairs sorted by `(estimated_cost, id, rule_id)`.
    pub passing: Vec<VerifiedRepair>,
    /// Number of evaluated proposals that failed preflight.
    pub failed_count: usize,
    /// Minimal-cost passing repair, if any.
    pub selected: Option<VerifiedRepair>,
    /// Remaining blocking issues after the selected repair (or all issues if none selected).
    pub unresolved_issues: usize,
    /// Reachability status before applying the selected repair.
    pub reachability_before: Option<bool>,
    /// Reachability status after applying the selected repair.
    pub reachability_after: Option<bool>,
}

/// Bounds controlling deterministic repair candidate generation.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct AutoRepairConfig {
    /// Maximum proposals generated for one violation.
    pub max_proposals_per_issue: usize,
    /// Maximum proposals retained and evaluated for one run.
    pub max_total_proposals: usize,
}

impl Default for AutoRepairConfig {
    fn default() -> Self {
        Self {
            max_proposals_per_issue: DEFAULT_MAX_PROPOSALS_PER_ISSUE,
            max_total_proposals: DEFAULT_MAX_TOTAL_PROPOSALS,
        }
    }
}
