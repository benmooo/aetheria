//! `verify.*` command handlers on [`SessionManager`].

use aetheria_blueprint::{build_blueprint_sim, compile_default_project};
use aetheria_math::{StateHash, Tick};
use aetheria_sim::{HoldMode, InputScript, RunRequest, Severity, SimRunner};
use aetheria_spec::CompiledProject;
use aetheria_verify::{
    BotClass, BotPolicy, FailureSignature, FarmShardRequest, FarmShardResult, FuzzBlueprintBot,
    InvariantCtx, InvariantMode, InvariantSuite, PlaytestConfig, ScriptedBlueprintBot,
    SearchBlueprintBot, SessionResult, SweepConfig, merge_shard_results, minimize_input_script,
    run_farm_shard, run_parameter_sweep, run_playtest, solve_level_reachability,
};

use super::SessionManager;
use super::helpers::to_val;
use crate::commands::{
    VerifyFarmMergeParams, VerifyFarmMergeResult, VerifyFarmShardParams, VerifyFarmShardResult,
    VerifyInvariantsParams, VerifyInvariantsResult, VerifyMinimizeParams, VerifyMinimizeResult,
    VerifyPlaytestParams, VerifyPlaytestResult, VerifyReachabilityParams, VerifyReachabilityResult,
    VerifySweepParams, VerifySweepResult,
};
use crate::error::{ErrorCode, ProtocolError};

impl SessionManager {
    // -----------------------------------------------------------------------
    // verify.*
    // -----------------------------------------------------------------------

    pub(super) fn verify_invariants(
        &self,
        p: VerifyInvariantsParams,
    ) -> Result<VerifyInvariantsResult, ProtocolError> {
        let s = self.session(&p.world_id)?;
        let suite = InvariantSuite::from_defs(&s.sim.project().invariants)
            .map_err(|e| ProtocolError::new(ErrorCode::ErrSpecValidation, e.to_string()))?;
        let ctx = InvariantCtx {
            tick: s.sim.tick(),
            world: s.sim.world(),
            max_penetration_depth: 0.0,
            tick_duration_us: 0,
            entity_cap: s.sim.project().manifest.simulation.entity_cap,
        };
        let mode = if p.fail_fast {
            InvariantMode::FailFast
        } else {
            InvariantMode::CollectAll
        };
        let mut violations = suite.evaluate(&ctx, mode);
        violations.extend(s.last_violations.iter().cloned());
        let passed = violations
            .iter()
            .all(|v| !matches!(v.severity, Severity::Error | Severity::Fatal));
        Ok(VerifyInvariantsResult {
            passed,
            violations,
            rules_checked: suite.len(),
        })
    }

    pub(super) fn verify_reachability(
        &self,
        p: VerifyReachabilityParams,
    ) -> Result<VerifyReachabilityResult, ProtocolError> {
        let project: CompiledProject = match p.world_id {
            Some(ref wid) => self.session(wid)?.sim.project().clone(),
            None => compile_default_project().map_err(|r| {
                ProtocolError::new(
                    ErrorCode::ErrSpecValidation,
                    format!("{} errors", r.diagnostics.len()),
                )
            })?,
        };
        let level = project.levels.get(&p.level_id).ok_or_else(|| {
            ProtocolError::invalid_params(format!("Unknown level_id `{}`", p.level_id))
        })?;
        let report = solve_level_reachability(level, p.player_diameter).map_err(|e| {
            let code = if e.code() == "ERR_SOLVER_LIMIT" {
                ErrorCode::ErrSolverLimit
            } else {
                ErrorCode::ErrUnreachableLevel
            };
            ProtocolError::new(code, e.to_string())
        })?;
        Ok(VerifyReachabilityResult {
            report: to_val(report)?,
        })
    }

    pub(super) fn verify_playtest(
        &self,
        p: VerifyPlaytestParams,
    ) -> Result<VerifyPlaytestResult, ProtocolError> {
        struct SmokeBotPolicy {
            level_id: String,
        }
        impl BotPolicy for SmokeBotPolicy {
            fn run_session(&mut self, seed: u64, worker_idx: u32, max_ticks: u64) -> SessionResult {
                let Ok(mut sim) = build_blueprint_sim(&self.level_id, seed, 60, 8) else {
                    return SessionResult {
                        bot_class: BotClass::Fuzz,
                        worker_idx,
                        seed,
                        ticks_run: 0,
                        final_hash: StateHash::ZERO,
                        first_violation_tick: None,
                        violations: Vec::new(),
                        coverage_buckets: Default::default(),
                        failures: Vec::new(),
                        won: false,
                    };
                };
                let rep = sim.run(&RunRequest {
                    seed,
                    start_tick: Tick::ZERO,
                    ticks: max_ticks,
                    inputs: InputScript::with_hold_mode(HoldMode::HoldLast),
                    checkpoint_every: Some(60),
                });
                let first_violation_tick = rep.violations.first().map(|v| v.tick);
                SessionResult {
                    bot_class: BotClass::Fuzz,
                    worker_idx,
                    seed,
                    ticks_run: max_ticks,
                    final_hash: rep.final_hash,
                    first_violation_tick,
                    violations: rep.violations,
                    coverage_buckets: Default::default(),
                    failures: Vec::new(),
                    won: first_violation_tick.is_none(),
                }
            }
        }

        let cfg = PlaytestConfig::uniform(
            p.base_seed,
            BotClass::Fuzz,
            p.sessions.clamp(1, 32) as u32,
            p.ticks_per_session.clamp(1, 600),
        );
        let level_id = p.level_id.clone();
        let report = run_playtest(&cfg, move |_cls, _idx, _seed| {
            Box::new(SmokeBotPolicy {
                level_id: level_id.clone(),
            })
        })
        .map_err(|e| ProtocolError::new(ErrorCode::ErrInternal, e.to_string()))?;
        Ok(VerifyPlaytestResult {
            report: to_val(report)?,
        })
    }

    pub(super) fn verify_minimize(
        &self,
        p: VerifyMinimizeParams,
    ) -> Result<VerifyMinimizeResult, ProtocolError> {
        let target_sig = FailureSignature::new(
            p.rule_id.clone(),
            Vec::new(),
            aetheria_sim::TickPhase::InvariantCheck,
        );
        let rep = minimize_input_script(
            &p.inputs,
            &target_sig,
            |_candidate| None,
            p.max_attempts.clamp(1, 512),
        );
        Ok(VerifyMinimizeResult {
            original_ticks: rep.original_last_tick,
            minimized_ticks: rep.minimized_last_tick,
            attempts: rep.attempts,
            minimized_inputs: rep.minimized_script,
        })
    }

    pub(super) fn verify_sweep(
        &self,
        p: VerifySweepParams,
    ) -> Result<VerifySweepResult, ProtocolError> {
        let cfg = SweepConfig {
            level_id: p.level_id,
            base_seed: p.base_seed,
            seeds_per_variant: p.seeds_per_variant.clamp(1, 32),
            max_ticks: p.max_ticks.clamp(1, 1_200),
            bot_class: p.bot_class,
            target_win_rate_min: p.target_win_rate_min,
            target_win_rate_max: p.target_win_rate_max,
            thread_count: p.thread_count,
            axes: p.axes,
        };
        let report =
            run_parameter_sweep(&cfg).map_err(|e| ProtocolError::invalid_params(e.to_string()))?;
        Ok(VerifySweepResult {
            report: to_val(report)?,
        })
    }

    pub(super) fn verify_farm_shard(
        &self,
        p: VerifyFarmShardParams,
    ) -> Result<VerifyFarmShardResult, ProtocolError> {
        let req = FarmShardRequest {
            base_seed: p.base_seed,
            bot_class: p.bot_class,
            total_sessions: p.total_sessions.clamp(1, 64),
            max_ticks: p.max_ticks.clamp(1, 1_200),
            shard_id: p.shard_id,
            total_shards: p.total_shards,
            thread_count: p.thread_count,
        };
        let level_id = p.level_id.clone();
        let shard = run_farm_shard(&req, move |cls, _idx, _seed| -> Box<dyn BotPolicy> {
            match cls {
                BotClass::Scripted => Box::new(ScriptedBlueprintBot {
                    level_id: level_id.clone(),
                    script: InputScript::new(),
                }),
                BotClass::Fuzz => Box::new(FuzzBlueprintBot {
                    level_id: level_id.clone(),
                }),
                BotClass::Search => Box::new(SearchBlueprintBot {
                    level_id: level_id.clone(),
                }),
            }
        })
        .map_err(|e| ProtocolError::invalid_params(e.to_string()))?;
        Ok(VerifyFarmShardResult {
            shard: to_val(shard)?,
        })
    }

    pub(super) fn verify_farm_merge(
        &self,
        p: VerifyFarmMergeParams,
    ) -> Result<VerifyFarmMergeResult, ProtocolError> {
        let mut typed_shards = Vec::with_capacity(p.shards.len());
        for (i, val) in p.shards.into_iter().enumerate() {
            let shard: FarmShardResult = serde_json::from_value(val).map_err(|err| {
                ProtocolError::invalid_params(format!("invalid shard[{i}]: {err}"))
            })?;
            typed_shards.push(shard);
        }
        let report = merge_shard_results(&typed_shards)
            .map_err(|e| ProtocolError::invalid_params(e.to_string()))?;
        Ok(VerifyFarmMergeResult {
            report: to_val(report)?,
        })
    }
}
