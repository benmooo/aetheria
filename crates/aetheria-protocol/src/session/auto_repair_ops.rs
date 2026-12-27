//! `verify.auto_repair` command handler on [`SessionManager`].

use aetheria_sim::{InvariantViolation, Severity, SimRunner};
use aetheria_verify::{
    AutoRepairConfig, AutoRepairEngine, InvariantCtx, InvariantMode, InvariantSuite, RepairAction,
    RepairCheck, RepairProposal, VerifyError, solve_level_reachability,
};

use super::SessionManager;
use super::helpers::to_val;
use crate::commands::{VerifyAutoRepairParams, VerifyAutoRepairResult};
use crate::error::{ErrorCode, ProtocolError};

impl SessionManager {
    pub(super) fn verify_auto_repair(
        &mut self,
        p: VerifyAutoRepairParams,
    ) -> Result<VerifyAutoRepairResult, ProtocolError> {
        if !p.player_diameter.is_finite() || p.player_diameter <= 0.0 {
            return Err(ProtocolError::invalid_params(
                "player_diameter must be finite and > 0",
            ));
        }
        let mut cfg = AutoRepairConfig::default();
        if let Some(v) = p.max_proposals_per_issue {
            if v == 0 {
                return Err(ProtocolError::invalid_params(
                    "max_proposals_per_issue must be > 0",
                ));
            }
            cfg.max_proposals_per_issue = v;
        }
        if let Some(v) = p.max_total_proposals {
            if v == 0 {
                return Err(ProtocolError::invalid_params(
                    "max_total_proposals must be > 0",
                ));
            }
            cfg.max_total_proposals = v;
        }
        let engine = AutoRepairEngine::new(cfg).map_err(map_verify_error)?;
        let s = self.session_mut(&p.world_id)?;
        let invariants = s.sim.project().invariants.clone();
        let suite = InvariantSuite::from_defs(&invariants).map_err(map_verify_error)?;
        let entity_cap = s.sim.project().manifest.simulation.entity_cap;
        let tick = s.sim.tick();

        let mut violations = evaluate_violations(s, &suite, tick, entity_cap);
        for previous in &s.last_violations {
            if !violations.contains(previous) {
                violations.push(previous.clone());
            }
        }

        let reachability = if p.include_reachability {
            match s.sim.project().levels.get(&s.level_id) {
                Some(level) => {
                    let report = solve_level_reachability(level, p.player_diameter)
                        .map_err(map_verify_error)?;
                    Some(report)
                }
                None => None,
            }
        } else {
            None
        };
        let reachability_ok = reachability.as_ref().map(|report| report.reachable);

        let mut proposals = engine.propose_for_world(s.sim.world(), &invariants, &violations);
        if let Some(report) = reachability.as_ref() {
            proposals.extend(engine.propose_for_reachability(report, &s.level_id));
        }

        let backup = s.sim.capture_backup()?;
        let hash_before = s.sim.state_hash()?.to_hex();

        let run_result = engine.run(
            proposals,
            &violations,
            reachability.as_ref(),
            |proposal: &RepairProposal| -> Result<RepairCheck, VerifyError> {
                let applied = apply_action(s, &proposal.action);
                if !matches!(applied, Ok(true)) {
                    s.sim
                        .restore_backup(&backup)
                        .map_err(|err| VerifyError::InvalidArgs(err.to_string()))?;
                    return Ok(RepairCheck {
                        resolved: false,
                        remaining_violations: violations.clone(),
                        reachability_ok,
                    });
                }
                let remaining = evaluate_violations(s, &suite, tick, entity_cap);
                let blocking = remaining
                    .iter()
                    .any(|v| matches!(v.severity, Severity::Error | Severity::Fatal));
                let check = RepairCheck {
                    resolved: !blocking && reachability_ok.unwrap_or(true),
                    remaining_violations: remaining,
                    reachability_ok,
                };
                s.sim
                    .restore_backup(&backup)
                    .map_err(|err| VerifyError::InvalidArgs(err.to_string()))?;
                Ok(check)
            },
        );
        let report = match run_result {
            Ok(report) => report,
            Err(err) => {
                let _ = s.sim.restore_backup(&backup);
                return Err(map_verify_error(err));
            }
        };

        // Restore pristine state before deciding whether to commit the selected repair.
        s.sim.restore_backup(&backup)?;
        let mut applied = false;
        if p.apply
            && let Some(selected) = selected_proposal(&report)
        {
            match apply_action(s, &selected.action) {
                Ok(true) => {
                    s.sim.refresh_initial_checkpoint();
                    let remaining = evaluate_violations(s, &suite, tick, entity_cap);
                    s.last_violations = remaining;
                    applied = true;
                }
                Ok(false) => {
                    s.sim.restore_backup(&backup)?;
                }
                Err(err) => {
                    let _ = s.sim.restore_backup(&backup);
                    return Err(err);
                }
            }
        }
        let hash_after = if applied {
            s.sim.state_hash()?.to_hex()
        } else {
            s.sim.restore_backup(&backup)?;
            hash_before.clone()
        };
        Ok(VerifyAutoRepairResult {
            report: to_val(report)?,
            applied,
            hash_before,
            hash_after,
        })
    }
}

fn selected_proposal(report: &aetheria_verify::AutoRepairReport) -> Option<&RepairProposal> {
    report.selected.as_ref().map(|verified| &verified.proposal)
}

fn evaluate_violations(
    s: &super::WorldSession,
    suite: &InvariantSuite,
    tick: aetheria_math::Tick,
    entity_cap: u32,
) -> Vec<InvariantViolation> {
    let ctx = InvariantCtx {
        tick,
        world: s.sim.world(),
        max_penetration_depth: 0.0,
        tick_duration_us: 0,
        entity_cap,
    };
    suite.evaluate(&ctx, InvariantMode::CollectAll)
}

fn apply_action(s: &mut super::WorldSession, action: &RepairAction) -> Result<bool, ProtocolError> {
    match action {
        RepairAction::PatchComponent {
            entity,
            component,
            patch,
        } => {
            if !s.sim.world().is_alive(*entity) {
                return Ok(false);
            }
            match s.sim.world_mut().patch_component(*entity, component, patch) {
                Ok(()) => Ok(true),
                Err(_) => Ok(false),
            }
        }
        RepairAction::DespawnEntity { entity } => {
            if !s.sim.world().is_alive(*entity) {
                return Ok(false);
            }
            match s.sim.world_mut().despawn(*entity) {
                Ok(()) => Ok(true),
                Err(_) => Ok(false),
            }
        }
        RepairAction::Custom { .. } => Ok(false),
    }
}

fn map_verify_error(err: VerifyError) -> ProtocolError {
    let code = match err.code() {
        "ERR_SOLVER_LIMIT" => ErrorCode::ErrSolverLimit,
        "ERR_INVALID_ARGS" => ErrorCode::ErrInvalidParams,
        _ => ErrorCode::ErrInternal,
    };
    ProtocolError::new(code, err.to_string())
}
