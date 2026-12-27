//! `verify.bisect` and `verify.branch_compare` root-cause handlers.

use std::collections::BTreeSet;

use aetheria_blueprint::{
    BlueprintHooks, build_blueprint_sim, compile_default_project, spawn_level,
};
use aetheria_math::{StateHash, Tick};
use aetheria_script::ScriptRegistry;
use aetheria_sim::{HoldMode, InputScript, InvariantViolation, SimRunner, SimWorld, StepReport};
use aetheria_spec::CompiledProject;
use aetheria_verify::{
    InvariantCtx, InvariantMode, InvariantSuite, VerifyError, bisect_first_hash_divergence,
    bisect_first_violation, compare_replay_branches,
};

use super::SessionManager;
use crate::commands::{
    VerifyBisectParams, VerifyBisectResult, VerifyBranchCompareParams, VerifyBranchCompareResult,
};
use crate::error::{ErrorCode, ProtocolError};

const DEFAULT_HORIZON_TICKS: u64 = 120;

impl SessionManager {
    pub(super) fn verify_bisect(
        &self,
        p: VerifyBisectParams,
    ) -> Result<VerifyBisectResult, ProtocolError> {
        let session_mode = p.world_id.is_some();
        let (project, level_id, seed, current_tick, checkpoint_every, max_retained, default_inputs) =
            if let Some(world_id) = p.world_id.as_deref() {
                let s = self.session(world_id)?;
                (
                    s.sim.project().clone(),
                    s.level_id.clone(),
                    s.seed,
                    s.sim.tick().as_u64(),
                    s.sim.ring_buffer().checkpoint_every(),
                    s.sim.ring_buffer().max_retained(),
                    s.recorded_inputs.clone(),
                )
            } else {
                let project = compile_default_project().map_err(|report| {
                    ProtocolError::new(
                        ErrorCode::ErrSpecValidation,
                        format!(
                            "embedded blueprint failed to compile ({} diagnostics)",
                            report.diagnostics.len()
                        ),
                    )
                })?;
                (
                    project,
                    p.level_id.clone(),
                    p.seed,
                    0,
                    60,
                    8,
                    InputScript::with_hold_mode(HoldMode::HoldLast),
                )
            };

        let inputs = p.inputs.clone().unwrap_or(default_inputs);
        let start_tick = p.start_tick.unwrap_or(0);
        let end_tick = match p.end_tick {
            Some(value) => value,
            None if session_mode => current_tick,
            None => p.ticks.or(p.max_ticks).unwrap_or(DEFAULT_HORIZON_TICKS),
        };

        let project_for_build = project.clone();
        let level_for_build = level_id.clone();
        let make_build = move || {
            build_fresh_sim(
                &project_for_build,
                &level_for_build,
                seed,
                checkpoint_every,
                max_retained,
            )
        };

        if let Some(ref checkpoints) = p.expected_checkpoints {
            let mut parsed = Vec::with_capacity(checkpoints.len());
            for checkpoint in checkpoints {
                let hash = StateHash::from_hex(&checkpoint.hash).map_err(|err| {
                    ProtocolError::invalid_params(format!(
                        "invalid expected checkpoint hash at tick {}: {err}",
                        checkpoint.tick
                    ))
                })?;
                parsed.push((Tick::new(checkpoint.tick), hash));
            }
            let report = bisect_first_hash_divergence(make_build, &inputs, &parsed)
                .map_err(verify_err_to_protocol)?;
            return Ok(VerifyBisectResult { report });
        }

        let suite = InvariantSuite::from_defs(&project.invariants)
            .map_err(|err| ProtocolError::new(ErrorCode::ErrSpecValidation, err.to_string()))?;
        let entity_cap = project.manifest.simulation.entity_cap;
        let rule_filter = p.rule_id.clone();
        let predicate = move |sim: &SimWorld, step: &StepReport| -> Vec<InvariantViolation> {
            let ctx = InvariantCtx {
                tick: sim.tick(),
                world: sim.world(),
                max_penetration_depth: 0.0,
                tick_duration_us: 0,
                entity_cap,
            };
            let mut violations = suite.evaluate(&ctx, InvariantMode::CollectAll);
            violations.extend(step.violations.iter().cloned());
            if let Some(ref rule_id) = rule_filter {
                violations.retain(|violation| violation.rule_id == *rule_id);
            }
            let mut seen = BTreeSet::new();
            violations.retain(|violation| {
                seen.insert((
                    violation.rule_id.clone(),
                    violation.entities.clone(),
                    violation.detail.clone(),
                ))
            });
            violations
        };
        let report = bisect_first_violation(
            make_build,
            &inputs,
            Tick::new(start_tick),
            Tick::new(end_tick),
            predicate,
        )
        .map_err(verify_err_to_protocol)?;
        Ok(VerifyBisectResult { report })
    }

    pub(super) fn verify_branch_compare(
        &self,
        p: VerifyBranchCompareParams,
    ) -> Result<VerifyBranchCompareResult, ProtocolError> {
        let horizon_ticks = p
            .horizon_ticks
            .or(p.ticks)
            .or(p.max_ticks)
            .unwrap_or(DEFAULT_HORIZON_TICKS);
        let baseline_inputs = p.baseline_inputs;
        let branch_inputs = p.branch_inputs;

        if let Some(ref world_id) = p.world_id {
            let s = self.session(world_id)?;
            let fork_tick = p.fork_tick.unwrap_or(s.sim.tick().as_u64());
            let fork_snap = super::perceive_ops::resolve_fork_snapshot(s, fork_tick)?;
            let project = s.sim.project().clone();
            let level_id = s.level_id.clone();
            let seed = s.seed;
            let checkpoint_every = s.sim.ring_buffer().checkpoint_every();
            let max_retained = s.sim.ring_buffer().max_retained();
            let make_runner = move || {
                super::perceive_ops::spawn_restored_sim(
                    &project,
                    &level_id,
                    seed,
                    checkpoint_every,
                    max_retained,
                    &fork_snap,
                )
            };
            let report = compare_replay_branches(
                make_runner,
                fork_tick,
                &baseline_inputs,
                &branch_inputs,
                horizon_ticks,
            )
            .map_err(verify_err_to_protocol)?;
            return Ok(VerifyBranchCompareResult { report });
        }

        let fork_tick = p.fork_tick.unwrap_or(0);
        let level_id = p.level_id.clone();
        let seed = p.seed;
        let make_runner = move || {
            build_blueprint_sim(&level_id, seed, 60, 8)
                .map_err(|err| VerifyError::InvalidArgs(err.to_string()))
        };
        let report = compare_replay_branches(
            make_runner,
            fork_tick,
            &baseline_inputs,
            &branch_inputs,
            horizon_ticks,
        )
        .map_err(verify_err_to_protocol)?;
        Ok(VerifyBranchCompareResult { report })
    }
}

fn build_fresh_sim(
    project: &CompiledProject,
    level_id: &str,
    seed: u64,
    checkpoint_every: u64,
    max_retained: usize,
) -> Result<SimWorld, VerifyError> {
    let (world, physics, state) = spawn_level(project, level_id, seed)
        .map_err(|err| VerifyError::InvalidArgs(err.to_string()))?;
    Ok(SimWorld::new(
        project.clone(),
        world,
        physics,
        ScriptRegistry::new(),
        checkpoint_every.max(1),
        max_retained.max(1),
    )
    .with_hooks(Box::new(BlueprintHooks::new(state))))
}

fn verify_err_to_protocol(err: VerifyError) -> ProtocolError {
    match err {
        VerifyError::InvalidArgs(message) => ProtocolError::invalid_params(message),
        other => ProtocolError::new(ErrorCode::ErrInternal, other.to_string()),
    }
}
