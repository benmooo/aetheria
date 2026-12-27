//! Deterministic autonomous repair proposal generation, dry-run verification, and ranking.
//!
//! The engine inspects runtime invariant violations and static reachability reports, emits
//! bounded canonical [`RepairProposal`] candidates, then dry-runs caller-supplied evaluations
//! to select the minimal-cost preflight-passing repair. All ordering relies on `BTreeMap`
//! and explicit sort keys so identical inputs always yield identical reports.

mod propose;
mod types;

pub use types::{
    AutoRepairConfig, AutoRepairReport, DEFAULT_MAX_PROPOSALS_PER_ISSUE,
    DEFAULT_MAX_TOTAL_PROPOSALS, RepairAction, RepairCheck, RepairProposal, VerifiedRepair,
};

use std::collections::{BTreeMap, BTreeSet};

use aetheria_ecs::World;
use aetheria_sim::{InvariantViolation, Severity};
use aetheria_spec::InvariantDef;
use serde_json::json;

use crate::error::VerifyError;
use crate::reachability::ReachabilityReport;
use propose::{
    custom_mitigation, dedup_proposals, insert_proposal, propose_entity_cap, propose_field_range,
    sort_proposals,
};

/// Deterministic autonomous repair proposal generator and preflight ranker.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct AutoRepairEngine {
    config: AutoRepairConfig,
}

impl AutoRepairEngine {
    /// Creates an engine after validating that both proposal limits are non-zero.
    pub fn new(config: AutoRepairConfig) -> Result<Self, VerifyError> {
        if config.max_proposals_per_issue == 0 {
            return Err(VerifyError::InvalidArgs(
                "max_proposals_per_issue must be > 0".to_string(),
            ));
        }
        if config.max_total_proposals == 0 {
            return Err(VerifyError::InvalidArgs(
                "max_total_proposals must be > 0".to_string(),
            ));
        }
        Ok(Self { config })
    }

    /// Returns the validated configuration.
    #[must_use]
    pub const fn config(&self) -> &AutoRepairConfig {
        &self.config
    }

    /// Generates bounded deterministic candidate fixes for invariant violations using
    /// invariant definitions and the current world's component JSON.
    #[must_use]
    pub fn propose_for_world(
        &self,
        world: &World,
        invariants: &[InvariantDef],
        violations: &[InvariantViolation],
    ) -> Vec<RepairProposal> {
        let mut ordered: Vec<&InvariantViolation> = violations.iter().collect();
        ordered.sort_by(|a, b| {
            (
                a.rule_id.as_str(),
                a.tick.0,
                a.severity,
                a.entities.as_slice(),
                a.detail.as_str(),
            )
                .cmp(&(
                    b.rule_id.as_str(),
                    b.tick.0,
                    b.severity,
                    b.entities.as_slice(),
                    b.detail.as_str(),
                ))
        });
        ordered.dedup_by(|a, b| **a == **b);

        let mut map = BTreeMap::new();
        for violation in ordered {
            if map.len() >= self.config.max_total_proposals {
                break;
            }
            let def = invariants.iter().find(|d| d.id == violation.rule_id);
            let mut generated = 0usize;
            match def.map(|d| d.kind.as_str()) {
                Some("field_range") => {
                    if let Some(def) = def {
                        generated = propose_field_range(
                            world,
                            def,
                            violation,
                            self.config.max_proposals_per_issue,
                            self.config.max_total_proposals,
                            &mut map,
                        );
                    }
                }
                Some("entity_cap") => {
                    generated = propose_entity_cap(
                        world,
                        violation,
                        self.config.max_proposals_per_issue,
                        self.config.max_total_proposals,
                        &mut map,
                    );
                }
                Some(other) => {
                    let kind = format!("{other}_mitigation");
                    let proposal = custom_mitigation(
                        &violation.rule_id,
                        &kind,
                        &violation.entities,
                        &violation.detail,
                    );
                    insert_proposal(&mut map, proposal);
                    generated = 1;
                }
                None => {
                    let proposal = custom_mitigation(
                        &violation.rule_id,
                        "unknown_mitigation",
                        &violation.entities,
                        &violation.detail,
                    );
                    insert_proposal(&mut map, proposal);
                    generated = 1;
                }
            }
            if generated == 0 && map.len() < self.config.max_total_proposals {
                let kind = def
                    .map(|d| format!("{}_mitigation", d.kind))
                    .unwrap_or_else(|| "unknown_mitigation".to_string());
                let proposal = custom_mitigation(
                    &violation.rule_id,
                    &kind,
                    &violation.entities,
                    &violation.detail,
                );
                insert_proposal(&mut map, proposal);
            }
        }
        sort_proposals(map.into_values().collect())
    }

    /// Generates bounded deterministic candidate fixes for unreachable reachability reports.
    #[must_use]
    pub fn propose_for_reachability(
        &self,
        report: &ReachabilityReport,
        level_id: &str,
    ) -> Vec<RepairProposal> {
        if report.reachable {
            return Vec::new();
        }
        let cap = self.config.max_total_proposals;
        let mut map = BTreeMap::new();

        let mut softlocks: Vec<_> = report.softlocks.iter().collect();
        softlocks.sort_by(|a, b| {
            (a.region_id, a.kind.as_str(), a.detail.as_str()).cmp(&(
                b.region_id,
                b.kind.as_str(),
                b.detail.as_str(),
            ))
        });
        for (idx, issue) in softlocks.into_iter().enumerate() {
            if map.len() >= cap {
                break;
            }
            let action_kind = if issue.kind == "unreachable_exit" {
                "unblock_exit"
            } else {
                "rewrite_reachability_unlock"
            };
            let payload = json!({
                "level_id": level_id,
                "region_id": issue.region_id,
                "kind": issue.kind,
                "detail": issue.detail,
            });
            let proposal = RepairProposal {
                id: format!("reachability:softlock:{level_id}:{idx:03}:{}", issue.kind),
                rule_id: "reachability.softlock".to_string(),
                action: RepairAction::Custom {
                    kind: action_kind.to_string(),
                    payload,
                },
                description: format!(
                    "resolve `{}` softlock in region {} of level `{level_id}`: {}",
                    issue.kind, issue.region_id, issue.detail
                ),
                estimated_cost: 3,
            };
            insert_proposal(&mut map, proposal);
        }

        let mut clearances: Vec<_> = report.clearance_issues.iter().collect();
        clearances
            .sort_by(|a, b| (a.x, a.y, a.detail.as_str()).cmp(&(b.x, b.y, b.detail.as_str())));
        for (idx, issue) in clearances.into_iter().enumerate() {
            if map.len() >= cap {
                break;
            }
            let payload = json!({
                "level_id": level_id,
                "x": issue.x,
                "y": issue.y,
                "measured_width": issue.measured_width,
                "required_width": issue.required_width,
            });
            let proposal = RepairProposal {
                id: format!(
                    "reachability:clearance:{level_id}:{idx:03}:{}x{}",
                    issue.x, issue.y
                ),
                rule_id: "reachability.clearance".to_string(),
                action: RepairAction::Custom {
                    kind: "widen_clearance".to_string(),
                    payload,
                },
                description: format!(
                    "widen corridor at ({}, {}) on level `{level_id}` from {} to {}",
                    issue.x, issue.y, issue.measured_width, issue.required_width
                ),
                estimated_cost: 2,
            };
            insert_proposal(&mut map, proposal);
        }

        let sorted_targets: BTreeSet<&str> = report
            .unreached_targets
            .iter()
            .map(String::as_str)
            .collect();
        for (idx, target) in sorted_targets.into_iter().enumerate() {
            if map.len() >= cap {
                break;
            }
            let payload = json!({"level_id": level_id, "target": target});
            let proposal = RepairProposal {
                id: format!("reachability:target:{level_id}:{idx:03}:{target}"),
                rule_id: "reachability.unreached_target".to_string(),
                action: RepairAction::Custom {
                    kind: "unblock_exit".to_string(),
                    payload,
                },
                description: format!("unblock unreached target `{target}` on level `{level_id}`"),
                estimated_cost: 3,
            };
            insert_proposal(&mut map, proposal);
        }

        if map.is_empty() {
            let proposal = RepairProposal {
                id: format!("reachability:unreachable:{level_id}"),
                rule_id: "reachability.unreachable".to_string(),
                action: RepairAction::Custom {
                    kind: "rewrite_reachability_unlock".to_string(),
                    payload: json!({"level_id": level_id}),
                },
                description: format!("restore reachability connectivity on level `{level_id}`"),
                estimated_cost: 3,
            };
            insert_proposal(&mut map, proposal);
        }

        sort_proposals(map.into_values().collect())
    }

    /// Dry-runs and preflight-verifies proposals, ranks minimal passing repairs
    /// deterministically, and returns the aggregate report.
    pub fn run<F>(
        &self,
        proposals: Vec<RepairProposal>,
        original_violations: &[InvariantViolation],
        reachability: Option<&ReachabilityReport>,
        mut evaluate: F,
    ) -> Result<AutoRepairReport, VerifyError>
    where
        F: FnMut(&RepairProposal) -> Result<RepairCheck, VerifyError>,
    {
        let proposals_generated = proposals.len();
        let mut queue = sort_proposals(dedup_proposals(proposals));
        queue.truncate(self.config.max_total_proposals);

        let mut passing = Vec::new();
        let mut failed_count = 0usize;
        let mut proposals_tested = 0usize;
        for proposal in &queue {
            let check = evaluate(proposal)?;
            proposals_tested += 1;
            if check.all_clear() {
                passing.push(VerifiedRepair {
                    proposal: proposal.clone(),
                    dry_run: check,
                    preflight_passed: true,
                });
            } else {
                failed_count += 1;
            }
        }

        passing.sort_by(|a, b| {
            (
                a.proposal.estimated_cost,
                a.proposal.id.as_str(),
                a.proposal.rule_id.as_str(),
            )
                .cmp(&(
                    b.proposal.estimated_cost,
                    b.proposal.id.as_str(),
                    b.proposal.rule_id.as_str(),
                ))
        });
        let selected = passing.first().cloned();

        let reachability_before = reachability.map(|r| r.reachable);
        let reachability_after = selected
            .as_ref()
            .and_then(|v| v.dry_run.reachability_ok)
            .or(reachability_before);
        let issues_considered =
            original_violations.len() + usize::from(reachability.is_some_and(|r| !r.reachable));
        let reachability_unresolved = reachability_before == Some(false)
            && !matches!(
                selected.as_ref().and_then(|v| v.dry_run.reachability_ok),
                Some(true)
            );
        let unresolved_issues = match &selected {
            None => issues_considered,
            Some(verified) => {
                let blocking = verified
                    .dry_run
                    .remaining_violations
                    .iter()
                    .filter(|v| matches!(v.severity, Severity::Error | Severity::Fatal))
                    .count();
                blocking + usize::from(reachability_unresolved)
            }
        };

        Ok(AutoRepairReport {
            issues_considered,
            proposals_generated,
            proposals_tested,
            passing,
            failed_count,
            selected,
            unresolved_issues,
            reachability_before,
            reachability_after,
        })
    }
}
