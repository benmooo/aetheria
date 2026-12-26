//! `world.trace` and `world.batch` command handlers on [`SessionManager`].

use std::collections::BTreeMap;

use aetheria_math::Tick;
use aetheria_sim::{
    CausalTrace, CausalTraceConfig, InputScript, InvariantViolation, ReplayCheckpoint, SimEvent,
    SimRunner, SimSnapshot, SimWorldBackup,
};
use serde_json::Value;

use super::helpers::to_val;
use super::{SessionManager, WorldSession};
use crate::capability::CapabilitySet;
use crate::commands::{
    BatchCommandResult, BatchItemOutcome, WorldBatchParams, WorldTraceParams, WorldTraceResult,
    lookup_command,
};
use crate::error::ProtocolError;

const MAX_BATCH_COMMANDS: usize = 256;

struct SessionBackup {
    sim_backup: SimWorldBackup,
    recorded_inputs: InputScript,
    recorded_checkpoints: Vec<ReplayCheckpoint>,
    last_events: Vec<SimEvent>,
    last_violations: Vec<InvariantViolation>,
    prev_snapshot: Option<SimSnapshot>,
}

impl SessionManager {
    pub(super) fn world_trace(
        &self,
        p: WorldTraceParams,
    ) -> Result<WorldTraceResult, ProtocolError> {
        let s = self.session(&p.world_id)?;
        let cfg = CausalTraceConfig {
            max_entries: p.max_entries,
            include_physics_events: p.include_physics_events,
        };
        let report = match (p.from_tick, p.to_tick, s.prev_snapshot.as_ref()) {
            (None, None, Some(prev_snap)) => {
                let curr_snap = s.sim.capture_snapshot()?;
                CausalTrace::trace_snapshots(
                    &s.sim,
                    prev_snap,
                    &curr_snap,
                    &s.last_events,
                    &s.last_violations,
                    &cfg,
                )?
            }
            (None, None, None) => {
                let to_tick = s.sim.tick();
                let from_tick = if to_tick == Tick::ZERO {
                    Tick::ZERO
                } else {
                    let prev_tick = Tick::new(to_tick.as_u64() - 1);
                    if s.sim.snapshot_at(prev_tick).is_some() {
                        prev_tick
                    } else if let Ok(cp) = s.sim.ring_buffer().nearest_at_or_before(prev_tick) {
                        cp.tick
                    } else {
                        to_tick
                    }
                };
                CausalTrace::trace_window(
                    &s.sim,
                    from_tick,
                    to_tick,
                    &s.last_events,
                    &s.last_violations,
                    &cfg,
                )?
            }
            _ => {
                let to_tick = p.to_tick.unwrap_or_else(|| s.sim.tick());
                let from_tick = p
                    .from_tick
                    .unwrap_or_else(|| Tick::new(to_tick.as_u64().saturating_sub(1)));
                CausalTrace::trace_window(
                    &s.sim,
                    from_tick,
                    to_tick,
                    &s.last_events,
                    &s.last_violations,
                    &cfg,
                )?
            }
        };
        Ok(WorldTraceResult {
            world_id: p.world_id,
            report,
        })
    }

    pub(super) fn world_batch(
        &mut self,
        p: WorldBatchParams,
        caps: &CapabilitySet,
    ) -> Result<BatchCommandResult, ProtocolError> {
        if p.commands.len() > MAX_BATCH_COMMANDS {
            return Err(ProtocolError::invalid_params(format!(
                "world.batch commands count {} exceeds maximum {MAX_BATCH_COMMANDS}",
                p.commands.len()
            )));
        }

        for item in &p.commands {
            if item.method == "world.batch" {
                return Err(ProtocolError::invalid_params(
                    "Nested `world.batch` calls are not permitted inside `world.batch`",
                ));
            }
            if (p.atomic || p.dry_run)
                && matches!(
                    item.method.as_str(),
                    "world.load" | "world.unload" | "net.session"
                )
            {
                return Err(ProtocolError::invalid_params(format!(
                    "`{}` is not supported inside atomic or dry_run `world.batch`",
                    item.method
                )));
            }
        }

        let backups = if p.atomic || p.dry_run {
            Some(capture_session_backups(&self.sessions)?)
        } else {
            None
        };

        let mut outcomes = Vec::with_capacity(p.commands.len());
        let mut all_ok = true;

        for (index, item) in p.commands.into_iter().enumerate() {
            let outcome = self.execute_batch_item(index, item, p.world_id.as_deref(), caps)?;
            let item_ok = outcome.ok;
            outcomes.push(outcome);

            if !item_ok {
                all_ok = false;
                if p.atomic {
                    if let Some(ref saved) = backups {
                        restore_session_backups(&mut self.sessions, saved)?;
                    }
                    let executed_count = outcomes.len();
                    return Ok(BatchCommandResult {
                        ok: false,
                        dry_run: p.dry_run,
                        atomic: true,
                        committed: false,
                        rolled_back: true,
                        executed_count,
                        outcomes,
                    });
                }
            }
        }

        let executed_count = outcomes.len();
        if p.dry_run {
            if let Some(ref saved) = backups {
                restore_session_backups(&mut self.sessions, saved)?;
            }
            return Ok(BatchCommandResult {
                ok: all_ok,
                dry_run: true,
                atomic: p.atomic,
                committed: false,
                rolled_back: true,
                executed_count,
                outcomes,
            });
        }

        Ok(BatchCommandResult {
            ok: all_ok,
            dry_run: false,
            atomic: p.atomic,
            committed: true,
            rolled_back: false,
            executed_count,
            outcomes,
        })
    }

    fn execute_batch_item(
        &mut self,
        index: usize,
        item: crate::commands::BatchCommandItem,
        default_world_id: Option<&str>,
        caps: &CapabilitySet,
    ) -> Result<BatchItemOutcome, ProtocolError> {
        let method_name = item.method.clone();
        let Some(meta) = lookup_command(&item.method) else {
            let err = ProtocolError::invalid_params(format!("Unknown method `{}`", item.method));
            return Ok(BatchItemOutcome {
                index,
                method: method_name,
                ok: false,
                result: None,
                error: Some(to_val(&err)?),
            });
        };

        if let Err(err) = caps.require(meta.required_capability, meta.name) {
            return Ok(BatchItemOutcome {
                index,
                method: method_name,
                ok: false,
                result: None,
                error: Some(to_val(&err)?),
            });
        }

        let mut params = item.params;
        if let Some(wid) = default_world_id
            && method_accepts_world_id(meta.name)
            && let Some(obj) = params.as_object_mut()
            && !obj.contains_key("world_id")
        {
            obj.insert("world_id".to_string(), Value::String(wid.to_string()));
        }

        match self.dispatch_inner(meta.name, params, caps) {
            Ok(result) => Ok(BatchItemOutcome {
                index,
                method: method_name,
                ok: true,
                result: Some(result),
                error: None,
            }),
            Err(err) => Ok(BatchItemOutcome {
                index,
                method: method_name,
                ok: false,
                result: None,
                error: Some(to_val(&err)?),
            }),
        }
    }
}

fn capture_session_backups(
    sessions: &BTreeMap<String, WorldSession>,
) -> Result<BTreeMap<String, SessionBackup>, ProtocolError> {
    let mut backups = BTreeMap::new();
    for (wid, session) in sessions {
        let sim_backup = session.sim.capture_backup()?;
        backups.insert(
            wid.clone(),
            SessionBackup {
                sim_backup,
                recorded_inputs: session.recorded_inputs.clone(),
                recorded_checkpoints: session.recorded_checkpoints.clone(),
                last_events: session.last_events.clone(),
                last_violations: session.last_violations.clone(),
                prev_snapshot: session.prev_snapshot.clone(),
            },
        );
    }
    Ok(backups)
}

fn restore_session_backups(
    sessions: &mut BTreeMap<String, WorldSession>,
    backups: &BTreeMap<String, SessionBackup>,
) -> Result<(), ProtocolError> {
    for (wid, backup) in backups {
        if let Some(session) = sessions.get_mut(wid) {
            session.sim.restore_backup(&backup.sim_backup)?;
            session.recorded_inputs = backup.recorded_inputs.clone();
            session.recorded_checkpoints = backup.recorded_checkpoints.clone();
            session.last_events = backup.last_events.clone();
            session.last_violations = backup.last_violations.clone();
            session.prev_snapshot = backup.prev_snapshot.clone();
        }
    }
    Ok(())
}

fn method_accepts_world_id(name: &str) -> bool {
    matches!(
        name,
        "world.unload"
            | "world.status"
            | "world.step"
            | "world.run"
            | "world.rewind"
            | "world.diff"
            | "world.snapshot"
            | "world.trace"
            | "entity.spawn"
            | "entity.despawn"
            | "entity.query"
            | "entity.inspect"
            | "entity.patch_component"
            | "script.list"
            | "script.reload"
            | "script.inspect"
            | "replay.record"
            | "verify.invariants"
            | "verify.reachability"
            | "perceive.digest"
            | "perceive.frame"
            | "spec.reload"
            | "spec.guardrails"
            | "slice.export"
    )
}
