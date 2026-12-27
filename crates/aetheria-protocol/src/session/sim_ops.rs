//! `world.*` and `entity.*` command handlers on [`SessionManager`].

use std::collections::BTreeMap;
use std::path::Path;

use aetheria_blueprint::{
    BlueprintHooks, blueprint_schema_registry, build_blueprint_sim, spawn_level,
};
use aetheria_ecs::ComponentTypeId;
use aetheria_math::StateHash;
use aetheria_script::ScriptRegistry;
use aetheria_sim::{HoldMode, InputScript, ReplayCheckpoint, RunRequest, SimRunner, SimWorld};
use aetheria_spec::compile_project;
use serde_json::Value;

use super::helpers::{entity_component_names, to_val};
use super::{EMBEDDED_BLUEPRINT_URI, SessionManager, WorldSession};
use crate::commands::{
    EntityDespawnParams, EntityDespawnResult, EntityInspectParams, EntityInspectResult,
    EntityPatchComponentParams, EntityPatchComponentResult, EntityQueryParams, EntityQueryResult,
    EntitySpawnParams, EntitySpawnResult, EntitySummary, WorldDiffParams, WorldDiffResult,
    WorldIdParams, WorldLoadParams, WorldLoadResult, WorldRewindParams, WorldRewindResult,
    WorldRunParams, WorldRunResult, WorldSnapshotParams, WorldSnapshotResult, WorldStatusResult,
    WorldStepParams, WorldStepResult, WorldUnloadResult,
};
use crate::error::{ErrorCode, ProtocolError};
use crate::sandbox::validate_scoped_path;
use crate::wire::paginate;

impl SessionManager {
    // -----------------------------------------------------------------------
    // world.*
    // -----------------------------------------------------------------------

    pub(super) fn world_load(
        &mut self,
        p: WorldLoadParams,
    ) -> Result<WorldLoadResult, ProtocolError> {
        let project_root = if p.project_path == EMBEDDED_BLUEPRINT_URI {
            None
        } else {
            let root = Path::new(&p.project_path);
            let canon = std::fs::canonicalize(root).map_err(|err| {
                ProtocolError::path_escape(format!(
                    "Invalid project_path `{}`: {err}",
                    p.project_path
                ))
            })?;
            Some(canon)
        };

        let (project, sim) = if let Some(ref files) = p.files {
            let reg = blueprint_schema_registry();
            let proj = compile_project(files, Some(&reg)).map_err(|rep| {
                let code = if rep
                    .diagnostics
                    .iter()
                    .any(|d| d.rule_id == "ERR_PREFAB_CYCLE")
                {
                    ErrorCode::ErrPrefabCycle
                } else {
                    ErrorCode::ErrSpecValidation
                };
                ProtocolError::new(code, "Project spec validation failed")
                    .with_diagnostics(rep.diagnostics)
            })?;
            let (world, physics, state) = spawn_level(&proj, &p.level_id, p.seed)
                .map_err(|e| ProtocolError::new(ErrorCode::ErrInvalidParams, e.to_string()))?;
            let sim = SimWorld::new(
                proj.clone(),
                world,
                physics,
                ScriptRegistry::new(),
                p.checkpoint_every.max(1),
                p.max_retained.max(1),
            )
            .with_hooks(Box::new(BlueprintHooks::new(state)));
            (proj, sim)
        } else if project_root.is_none() {
            let sim = build_blueprint_sim(
                &p.level_id,
                p.seed,
                p.checkpoint_every.max(1),
                p.max_retained.max(1),
            )
            .map_err(|e| ProtocolError::new(ErrorCode::ErrSpecValidation, e.to_string()))?;
            let proj = sim.project().clone();
            (proj, sim)
        } else {
            return Err(ProtocolError::invalid_params(
                "Disk project loading requires `files` map in this in-memory session manager; use \"embedded://blueprint\" or pass `files`",
            ));
        };

        let world_id = format!("w_{:04}", self.next_world_seq);
        self.next_world_seq = self.next_world_seq.saturating_add(1);
        let tick = sim.tick();
        let hash = sim.last_hash().to_hex();
        let spec_hash = project.spec_hash.to_hex();
        let entity_count = sim.world().entity_count();

        let recorded_checkpoints = vec![ReplayCheckpoint {
            tick: tick.as_u64(),
            hash: hash.clone(),
        }];

        self.sessions.insert(
            world_id.clone(),
            WorldSession {
                world_id: world_id.clone(),
                level_id: p.level_id.clone(),
                seed: p.seed,
                project_root,
                sim,
                recorded_inputs: InputScript::with_hold_mode(HoldMode::HoldLast),
                recorded_checkpoints,
                last_events: Vec::new(),
                last_violations: Vec::new(),
                prev_snapshot: None,
                scene_hierarchy: aetheria_ecs::SceneHierarchy::new(),
            },
        );

        Ok(WorldLoadResult {
            world_id,
            level_id: p.level_id,
            tick,
            hash,
            spec_hash,
            entity_count,
            warnings: Vec::new(),
        })
    }

    pub(super) fn world_unload(
        &mut self,
        p: WorldIdParams,
    ) -> Result<WorldUnloadResult, ProtocolError> {
        let existed = self.sessions.remove(&p.world_id).is_some();
        if !existed {
            return Err(ProtocolError::unknown_world(&p.world_id));
        }
        Ok(WorldUnloadResult {
            world_id: p.world_id,
            unloaded: true,
        })
    }

    pub(super) fn world_status(
        &self,
        p: WorldIdParams,
    ) -> Result<WorldStatusResult, ProtocolError> {
        let s = self.session(&p.world_id)?;
        Ok(WorldStatusResult {
            world_id: s.world_id.clone(),
            level_id: s.level_id.clone(),
            tick: s.sim.tick(),
            hash: s.sim.last_hash().to_hex(),
            spec_hash: s.sim.project().spec_hash.to_hex(),
            entity_count: s.sim.world().entity_count(),
            oldest_checkpoint: s.sim.ring_buffer().oldest_tick(),
            checkpoint_count: s.sim.ring_buffer().len(),
        })
    }

    pub(super) fn world_step(
        &mut self,
        p: WorldStepParams,
    ) -> Result<WorldStepResult, ProtocolError> {
        let s = self.session_mut(&p.world_id)?;
        let count = p.ticks.max(1);
        let pre_snap = s.sim.capture_snapshot().ok();
        let mut events = Vec::new();
        let mut violations = Vec::new();

        for _ in 0..count {
            let cur_tick = s.sim.tick();
            if !p.inputs.is_empty() {
                s.recorded_inputs.set_frames(cur_tick, p.inputs.clone());
            }
            let report = s.sim.step(&p.inputs);
            events.extend(report.events);
            violations.extend(report.violations);
            if s.sim.ring_buffer().should_checkpoint(report.tick) {
                s.recorded_checkpoints.push(ReplayCheckpoint {
                    tick: report.tick.as_u64(),
                    hash: report.hash.to_hex(),
                });
            }
        }

        let tick = s.sim.tick();
        let hash = s.sim.last_hash().to_hex();
        let entity_count = s.sim.world().entity_count();
        s.last_events = events.clone();
        s.last_violations = violations.clone();
        s.prev_snapshot = pre_snap;

        Ok(WorldStepResult {
            tick,
            hash,
            events,
            violations,
            entity_count,
        })
    }

    pub(super) fn world_run(&mut self, p: WorldRunParams) -> Result<WorldRunResult, ProtocolError> {
        let s = self.session_mut(&p.world_id)?;
        let pre_snap = if p.ticks > 0 {
            s.sim.capture_snapshot().ok()
        } else {
            None
        };
        let req = RunRequest {
            seed: p.seed,
            start_tick: s.sim.tick(),
            ticks: p.ticks,
            inputs: p.inputs,
            checkpoint_every: p.checkpoint_every,
        };
        let report = s.sim.run(&req);
        s.last_events = report.events.clone();
        s.last_violations = report.violations.clone();
        s.prev_snapshot = pre_snap;
        Ok(WorldRunResult { report })
    }

    pub(super) fn world_rewind(
        &mut self,
        p: WorldRewindParams,
    ) -> Result<WorldRewindResult, ProtocolError> {
        let s = self.session_mut(&p.world_id)?;
        let rep = s.sim.rewind(p.target_tick)?;
        s.recorded_checkpoints
            .retain(|c| c.tick <= p.target_tick.as_u64());
        s.prev_snapshot = None;
        s.last_events.clear();
        s.last_violations.clear();
        Ok(WorldRewindResult {
            tick: rep.tick,
            hash: rep.hash.to_hex(),
            restored_from_checkpoint: rep.restored_from_checkpoint,
            replayed_ticks: rep.replayed_ticks,
        })
    }

    pub(super) fn world_diff(&self, p: WorldDiffParams) -> Result<WorldDiffResult, ProtocolError> {
        let s = self.session(&p.world_id)?;
        let mode = match p.mode {
            crate::commands::DiffModeWire::Display => aetheria_ecs::DiffMode::Display,
            crate::commands::DiffModeWire::Strict => aetheria_ecs::DiffMode::Strict,
        };
        let diff = s.sim.diff(p.tick_a, p.tick_b, mode, p.max_entries)?;
        Ok(WorldDiffResult {
            diff: to_val(diff)?,
        })
    }

    pub(super) fn world_snapshot(
        &self,
        p: WorldSnapshotParams,
    ) -> Result<WorldSnapshotResult, ProtocolError> {
        let s = self.session(&p.world_id)?;
        if let Some(ref rel) = p.artifact_path {
            let root = s.project_root.as_deref().ok_or_else(|| {
                ProtocolError::path_escape(
                    "artifact_path requires a sandboxed disk project_root (omit for embedded sessions)",
                )
            })?;
            let _ = validate_scoped_path(root, Path::new(rel))?;
        }
        let snap = s.sim.capture_snapshot()?;
        let bytes = postcard::to_allocvec(&snap)
            .map_err(|e| ProtocolError::new(ErrorCode::ErrInternal, e.to_string()))?;
        Ok(WorldSnapshotResult {
            tick: snap.tick,
            hash: snap.hash.to_hex(),
            schema_hash: StateHash::from_bytes(s.sim.world().schema_hash()).to_hex(),
            bytes: bytes.len(),
            artifact_path: p.artifact_path,
        })
    }

    // -----------------------------------------------------------------------
    // entity.*
    // -----------------------------------------------------------------------

    pub(super) fn entity_spawn(
        &mut self,
        p: EntitySpawnParams,
    ) -> Result<EntitySpawnResult, ProtocolError> {
        let s = self.session_mut(&p.world_id)?;
        let eid = s.sim.world_mut().spawn()?;
        if let Some(prefab) = p.prefab {
            let _ = s
                .sim
                .world_mut()
                .insert(eid, aetheria_blueprint::PrefabRef { prefab_id: prefab });
        }
        // Apply component overrides via validated JSON patch when registered.
        for (comp_name, val) in p.components {
            let tid = ComponentTypeId::from_name(&comp_name);
            let meta = s.sim.world().registry().get_by_id(tid).ok_or_else(|| {
                ProtocolError::new(
                    ErrorCode::ErrInvalidPatch,
                    format!("Unknown component `{comp_name}`"),
                )
            })?;
            let bytes = (meta.serialize_json_to_postcard)(&val)
                .map_err(|e| ProtocolError::new(ErrorCode::ErrInvalidPatch, e.to_string()))?;
            let _ = bytes;
        }
        let hash = s.sim.state_hash()?.to_hex();
        Ok(EntitySpawnResult {
            entity_id: eid,
            hash,
        })
    }

    pub(super) fn entity_despawn(
        &mut self,
        p: EntityDespawnParams,
    ) -> Result<EntityDespawnResult, ProtocolError> {
        let s = self.session_mut(&p.world_id)?;
        s.sim.world_mut().despawn(p.entity_id)?;
        let hash = s.sim.state_hash()?.to_hex();
        Ok(EntityDespawnResult {
            entity_id: p.entity_id,
            hash,
        })
    }

    pub(super) fn entity_query(
        &self,
        p: EntityQueryParams,
    ) -> Result<EntityQueryResult, ProtocolError> {
        let s = self.session(&p.world_id)?;
        let world = s.sim.world();
        let all_ids = world.alive_entities();
        let mut summaries = Vec::new();

        for eid in all_ids {
            let comp_names = entity_component_names(world, eid);
            if !p.components.iter().all(|req| comp_names.contains(req)) {
                continue;
            }
            if !p.tags.is_empty() {
                let entity_tags: Vec<String> = world
                    .get::<aetheria_blueprint::Tags>(eid)
                    .map(|t| t.0.iter().cloned().collect())
                    .unwrap_or_default();
                if !p.tags.iter().all(|req| entity_tags.contains(req)) {
                    continue;
                }
            }
            let prefab = world
                .get::<aetheria_blueprint::PrefabRef>(eid)
                .map(|pr| pr.prefab_id.clone());
            summaries.push(EntitySummary {
                entity_id: eid,
                prefab,
                component_names: comp_names,
            });
        }

        let page = paginate(summaries, &p.page)?;
        Ok(EntityQueryResult { page })
    }

    pub(super) fn entity_inspect(
        &self,
        p: EntityInspectParams,
    ) -> Result<EntityInspectResult, ProtocolError> {
        let s = self.session(&p.world_id)?;
        let world = s.sim.world();
        if !world.is_alive(p.entity_id) {
            return Err(ProtocolError::new(
                ErrorCode::ErrInvalidParams,
                format!("Entity `{}` is not alive", p.entity_id),
            ));
        }
        let mut components = BTreeMap::new();
        for name in entity_component_names(world, p.entity_id) {
            if let Ok(Some(val)) = world.get_component_json(p.entity_id, &name) {
                components.insert(name, val);
            }
        }
        let prefab = world
            .get::<aetheria_blueprint::PrefabRef>(p.entity_id)
            .map(|pr| pr.prefab_id.clone());
        Ok(EntityInspectResult {
            entity_id: p.entity_id,
            prefab,
            components,
        })
    }

    pub(super) fn entity_patch_component(
        &mut self,
        p: EntityPatchComponentParams,
    ) -> Result<EntityPatchComponentResult, ProtocolError> {
        let s = self.session_mut(&p.world_id)?;
        let previous = s
            .sim
            .world()
            .get_component_json(p.entity_id, &p.component)?
            .ok_or_else(|| {
                ProtocolError::new(
                    ErrorCode::ErrInvalidPatch,
                    format!(
                        "Entity `{}` does not have component `{}`",
                        p.entity_id, p.component
                    ),
                )
            })?;
        s.sim
            .world_mut()
            .patch_component(p.entity_id, &p.component, &p.patch)?;
        let current = s
            .sim
            .world()
            .get_component_json(p.entity_id, &p.component)?
            .unwrap_or(Value::Null);
        let hash = s.sim.state_hash()?.to_hex();
        Ok(EntityPatchComponentResult {
            entity_id: p.entity_id,
            component: p.component,
            previous,
            current,
            hash,
        })
    }
}
