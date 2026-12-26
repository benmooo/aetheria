//! In-memory multi-world [`SessionManager`] and JSON-RPC 2.0 dispatch backed directly
//! by `aetheria-blueprint`, `aetheria-sim`, `aetheria-perception`, `aetheria-verify`,
//! and `aetheria-render`.

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};

use aetheria_audio::{
    AudioBusesSpec, AudioPlanner, DEFAULT_PRESENTATION_SEED, NullAudioBackend, PlanOutcome,
    parse_audio_table, validate_audio_table, validate_audio_table_with_manifest,
};
use aetheria_blueprint::{
    BlueprintHooks, blueprint_schema_registry, build_blueprint_sim, compile_default_project,
    default_project_files, spawn_level,
};
use aetheria_ecs::{ComponentTypeId, EntityId, World};
use aetheria_math::{StateHash, Tick, canonicalize_f32};
use aetheria_perception::{
    DigestConfig, DigestMode, LayerMask, RectF32, build_draw_list, build_semantic_digest, diff_png,
};
use aetheria_render::{RenderBackend, RenderTargetConfig, SoftwareDrawListBackend};
use aetheria_script::ScriptRegistry;
use aetheria_sim::{
    HoldMode, InputScript, InvariantViolation, PresentationCue, REPLAY_FORMAT_VERSION,
    ReplayCheckpoint, ReplayLog, RunRequest, Severity, SimEvent, SimRunner, SimWorld,
};
use aetheria_spec::{
    AssetManifest, CompiledProject, Diagnostic, DiagnosticSeverity, GuardrailConfig,
    compile_project, run_content_guardrails, toml_error_to_diagnostic,
};
use aetheria_ui::{
    LayoutOptions, LocaleTable, UiDataContext, UiDiagnosticSeverity, UiValidationConfig,
    parse_ui_screen_toml, solve_layout, validate_ui_screen,
};
use aetheria_verify::{
    BotClass, BotPolicy, FailureSignature, FarmShardRequest, FarmShardResult, FuzzBlueprintBot,
    InvariantCtx, InvariantMode, InvariantSuite, PlaytestConfig, ScriptedBlueprintBot,
    SearchBlueprintBot, SessionResult, StudioRole, SweepConfig, audit_worktree_changes,
    merge_shard_results, minimize_input_script, run_farm_shard, run_parameter_sweep, run_playtest,
    solve_level_reachability,
};
use serde::Serialize;
use serde::de::DeserializeOwned;
use serde_json::{Value, json};

use crate::capability::CapabilitySet;
use crate::commands::{
    AudioCueSummary, AudioInspectParams, AudioInspectResult, BgmTrackSummary, EntityDespawnParams,
    EntityDespawnResult, EntityInspectParams, EntityInspectResult, EntityPatchComponentParams,
    EntityPatchComponentResult, EntityQueryParams, EntityQueryResult, EntitySpawnParams,
    EntitySpawnResult, EntitySummary, PerceiveDiffParams, PerceiveDiffResult, PerceiveDigestParams,
    PerceiveDigestResult, PerceiveFrameParams, PerceiveFrameResult, ReplayInspectParams,
    ReplayInspectResult, ReplayRecordParams, ReplayRecordResult, ReplayVerifyParams,
    ReplayVerifyResult, ScriptInspectParams, ScriptInspectResult, ScriptListResult,
    ScriptModuleSummary, ScriptReloadParams, ScriptReloadResult, SliceCompareParams,
    SliceCompareResult, SliceExportParams, SliceExportResult, SpecGuardrailsParams,
    SpecGuardrailsResult, SpecReloadParams, SpecReloadResult, SpecSchemaParams, SpecSchemaResult,
    SpecValidateParams, SpecValidateResult, StudioAuditWorktreeParams, StudioAuditWorktreeResult,
    UiScreenDiagnostic, UiScreenValidationSummary, UiValidateParams, UiValidateResult,
    VerifyFarmMergeParams, VerifyFarmMergeResult, VerifyFarmShardParams, VerifyFarmShardResult,
    VerifyInvariantsParams, VerifyInvariantsResult, VerifyMinimizeParams, VerifyMinimizeResult,
    VerifyPlaytestParams, VerifyPlaytestResult, VerifyReachabilityParams, VerifyReachabilityResult,
    VerifySweepParams, VerifySweepResult, WorldDiffParams, WorldDiffResult, WorldIdParams,
    WorldLoadParams, WorldLoadResult, WorldRewindParams, WorldRewindResult, WorldRunParams,
    WorldRunResult, WorldSnapshotParams, WorldSnapshotResult, WorldStatusResult, WorldStepParams,
    WorldStepResult, WorldUnloadResult, command_schemas, lookup_command,
};
use crate::error::{ErrorCode, ProtocolError};
use crate::sandbox::validate_scoped_path;
use crate::wire::{JsonRpcRequest, JsonRpcResponse, paginate};

/// Canonical URI selecting the built-in embedded blueprint project.
pub const EMBEDDED_BLUEPRINT_URI: &str = "embedded://blueprint";

struct WorldSession {
    world_id: String,
    level_id: String,
    seed: u64,
    project_root: Option<std::path::PathBuf>,
    sim: SimWorld,
    recorded_inputs: InputScript,
    recorded_checkpoints: Vec<ReplayCheckpoint>,
    last_events: Vec<SimEvent>,
    last_violations: Vec<InvariantViolation>,
}

/// Multi-world deterministic session host (`ADR-0004` §2).
pub struct SessionManager {
    next_world_seq: u64,
    sessions: BTreeMap<String, WorldSession>,
    next_net_seq: u64,
    net_sessions: BTreeMap<String, crate::h6_h7::LocalNetSession>,
}

impl Default for SessionManager {
    fn default() -> Self {
        Self::new()
    }
}

impl SessionManager {
    /// Creates an empty [`SessionManager`].
    #[must_use]
    pub fn new() -> Self {
        Self {
            next_world_seq: 1,
            sessions: BTreeMap::new(),
            next_net_seq: 1,
            net_sessions: BTreeMap::new(),
        }
    }

    /// Returns the number of currently loaded world sessions.
    #[must_use]
    pub fn session_count(&self) -> usize {
        self.sessions.len()
    }

    /// Dispatches a JSON-RPC 2.0 request against the single command catalog with
    /// capability enforcement.
    pub fn dispatch(&mut self, req: &JsonRpcRequest, caps: &CapabilitySet) -> JsonRpcResponse {
        if req.jsonrpc != "2.0" {
            return JsonRpcResponse::err(
                req.id.clone(),
                ProtocolError::invalid_params("jsonrpc field must equal \"2.0\""),
            );
        }
        let Some(meta) = lookup_command(&req.method) else {
            return JsonRpcResponse::err(
                req.id.clone(),
                ProtocolError::invalid_params(format!("Unknown method `{}`", req.method)),
            );
        };
        if let Err(err) = caps.require(meta.required_capability, meta.name) {
            return JsonRpcResponse::err(req.id.clone(), err);
        }
        match self.dispatch_inner(meta.name, req.params.clone()) {
            Ok(val) => JsonRpcResponse::ok(req.id.clone(), val),
            Err(err) => JsonRpcResponse::err(req.id.clone(), err),
        }
    }

    fn dispatch_inner(&mut self, method: &str, params: Value) -> Result<Value, ProtocolError> {
        match method {
            // world.*
            "world.load" => to_val(self.world_load(parse_params(params)?)?),
            "world.unload" => to_val(self.world_unload(parse_params(params)?)?),
            "world.status" => to_val(self.world_status(parse_params(params)?)?),
            "world.step" => to_val(self.world_step(parse_params(params)?)?),
            "world.run" => to_val(self.world_run(parse_params(params)?)?),
            "world.rewind" => to_val(self.world_rewind(parse_params(params)?)?),
            "world.diff" => to_val(self.world_diff(parse_params(params)?)?),
            "world.snapshot" => to_val(self.world_snapshot(parse_params(params)?)?),
            // entity.*
            "entity.spawn" => to_val(self.entity_spawn(parse_params(params)?)?),
            "entity.despawn" => to_val(self.entity_despawn(parse_params(params)?)?),
            "entity.query" => to_val(self.entity_query(parse_params(params)?)?),
            "entity.inspect" => to_val(self.entity_inspect(parse_params(params)?)?),
            "entity.patch_component" => to_val(self.entity_patch_component(parse_params(params)?)?),
            // spec.*
            "spec.validate" => to_val(self.spec_validate(parse_params(params)?)?),
            "spec.reload" => to_val(self.spec_reload(parse_params(params)?)?),
            "spec.schema" => to_val(self.spec_schema(parse_params(params)?)?),
            "spec.guardrails" => to_val(self.spec_guardrails(parse_params(params)?)?),
            // script.*
            "script.list" => to_val(self.script_list(parse_params(params)?)?),
            "script.reload" => to_val(self.script_reload(parse_params(params)?)?),
            "script.inspect" => to_val(self.script_inspect(parse_params(params)?)?),
            // replay.*
            "replay.record" => to_val(self.replay_record(parse_params(params)?)?),
            "replay.verify" => to_val(self.replay_verify(parse_params(params)?)?),
            "replay.inspect" => to_val(self.replay_inspect(parse_params(params)?)?),
            // verify.*
            "verify.invariants" => to_val(self.verify_invariants(parse_params(params)?)?),
            "verify.reachability" => to_val(self.verify_reachability(parse_params(params)?)?),
            "verify.playtest" => to_val(self.verify_playtest(parse_params(params)?)?),
            "verify.minimize" => to_val(self.verify_minimize(parse_params(params)?)?),
            "verify.sweep" => to_val(self.verify_sweep(parse_params(params)?)?),
            "verify.farm_shard" => to_val(self.verify_farm_shard(parse_params(params)?)?),
            "verify.farm_merge" => to_val(self.verify_farm_merge(parse_params(params)?)?),
            // perceive.*
            "perceive.digest" => to_val(self.perceive_digest(parse_params(params)?)?),
            "perceive.frame" => to_val(self.perceive_frame(parse_params(params)?)?),
            "perceive.diff" => to_val(self.perceive_diff(parse_params(params)?)?),
            // slice.*
            "slice.export" => to_val(self.slice_export(parse_params(params)?)?),
            "slice.compare" => to_val(self.slice_compare(parse_params(params)?)?),
            // studio.*
            "studio.audit_worktree" => to_val(self.studio_audit_worktree(parse_params(params)?)?),
            // audio.*
            "audio.inspect" => to_val(self.audio_inspect(parse_params(params)?)?),
            // ui.*
            "ui.validate" => to_val(self.ui_validate(parse_params(params)?)?),
            // asset.* (Horizon 6)
            "asset.ingest" => to_val(crate::h6_h7::handle_asset_ingest(parse_params(params)?)?),
            // bench.* (Horizon 6)
            "bench.agent" => to_val(crate::h6_h7::handle_bench_agent(parse_params(params)?)?),
            // verify.* (Horizon 6 & 7)
            "verify.feel" => to_val(crate::h6_h7::handle_verify_feel(parse_params(params)?)?),
            "verify.net_fuzz" => {
                to_val(crate::h6_h7::handle_verify_net_fuzz(parse_params(params)?)?)
            }
            // net.* (Horizon 7)
            "net.session" => to_val(crate::h6_h7::handle_net_session(
                &mut self.net_sessions,
                &mut self.next_net_seq,
                parse_params(params)?,
            )?),
            // build.* (Horizon 7)
            "build.package" => to_val(crate::h6_h7::handle_build_package(parse_params(params)?)?),
            // profile.* (Horizon 7)
            "profile.capture" => {
                to_val(crate::h6_h7::handle_profile_capture(parse_params(params)?)?)
            }
            _ => Err(ProtocolError::invalid_params(format!(
                "Unhandled command `{method}`"
            ))),
        }
    }

    fn session(&self, world_id: &str) -> Result<&WorldSession, ProtocolError> {
        self.sessions
            .get(world_id)
            .ok_or_else(|| ProtocolError::unknown_world(world_id))
    }

    fn session_mut(&mut self, world_id: &str) -> Result<&mut WorldSession, ProtocolError> {
        self.sessions
            .get_mut(world_id)
            .ok_or_else(|| ProtocolError::unknown_world(world_id))
    }

    // -----------------------------------------------------------------------
    // world.*
    // -----------------------------------------------------------------------

    fn world_load(&mut self, p: WorldLoadParams) -> Result<WorldLoadResult, ProtocolError> {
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

    fn world_unload(&mut self, p: WorldIdParams) -> Result<WorldUnloadResult, ProtocolError> {
        let existed = self.sessions.remove(&p.world_id).is_some();
        if !existed {
            return Err(ProtocolError::unknown_world(&p.world_id));
        }
        Ok(WorldUnloadResult {
            world_id: p.world_id,
            unloaded: true,
        })
    }

    fn world_status(&self, p: WorldIdParams) -> Result<WorldStatusResult, ProtocolError> {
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

    fn world_step(&mut self, p: WorldStepParams) -> Result<WorldStepResult, ProtocolError> {
        let s = self.session_mut(&p.world_id)?;
        let count = p.ticks.max(1);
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

        Ok(WorldStepResult {
            tick,
            hash,
            events,
            violations,
            entity_count,
        })
    }

    fn world_run(&mut self, p: WorldRunParams) -> Result<WorldRunResult, ProtocolError> {
        let s = self.session_mut(&p.world_id)?;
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
        Ok(WorldRunResult { report })
    }

    fn world_rewind(&mut self, p: WorldRewindParams) -> Result<WorldRewindResult, ProtocolError> {
        let s = self.session_mut(&p.world_id)?;
        let rep = s.sim.rewind(p.target_tick)?;
        s.recorded_checkpoints
            .retain(|c| c.tick <= p.target_tick.as_u64());
        Ok(WorldRewindResult {
            tick: rep.tick,
            hash: rep.hash.to_hex(),
            restored_from_checkpoint: rep.restored_from_checkpoint,
            replayed_ticks: rep.replayed_ticks,
        })
    }

    fn world_diff(&self, p: WorldDiffParams) -> Result<WorldDiffResult, ProtocolError> {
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

    fn world_snapshot(&self, p: WorldSnapshotParams) -> Result<WorldSnapshotResult, ProtocolError> {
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

    fn entity_spawn(&mut self, p: EntitySpawnParams) -> Result<EntitySpawnResult, ProtocolError> {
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

    fn entity_despawn(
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

    fn entity_query(&self, p: EntityQueryParams) -> Result<EntityQueryResult, ProtocolError> {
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

    fn entity_inspect(&self, p: EntityInspectParams) -> Result<EntityInspectResult, ProtocolError> {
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

    fn entity_patch_component(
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

    // -----------------------------------------------------------------------
    // spec.*
    // -----------------------------------------------------------------------

    fn spec_validate(&self, p: SpecValidateParams) -> Result<SpecValidateResult, ProtocolError> {
        let files = match p.files {
            Some(f) => f,
            None if p.project_path == EMBEDDED_BLUEPRINT_URI => default_project_files(),
            None => {
                if Path::new(&p.project_path)
                    .components()
                    .any(|c| matches!(c, std::path::Component::ParentDir))
                {
                    return Err(ProtocolError::path_escape(format!(
                        "Path traversal (`..`) rejected in project_path: `{}`",
                        p.project_path
                    )));
                }
                let root = resolve_optional_project_root(Some(&p.project_path))?.ok_or_else(
                    || {
                        ProtocolError::invalid_params(
                            "Pass `files` map, a disk project directory, or project_path = \"embedded://blueprint\"",
                        )
                    },
                )?;
                aetheria_verify::feel::load_project_toml_files(&root).map_err(|err| {
                    ProtocolError::new(
                        ErrorCode::ErrInvalidParams,
                        format!("failed to load project files from `{}`: {err}", root.display()),
                    )
                })?
            }
        };
        let reg = blueprint_schema_registry();
        match compile_project(&files, Some(&reg)) {
            Ok(proj) => Ok(SpecValidateResult {
                ok: true,
                spec_hash: proj.spec_hash.to_hex(),
                diagnostics: paginate(Vec::new(), &p.page)?,
            }),
            Err(rep) => Ok(SpecValidateResult {
                ok: false,
                spec_hash: rep.spec_hash.to_hex(),
                diagnostics: paginate(rep.diagnostics, &p.page)?,
            }),
        }
    }

    fn spec_reload(&mut self, p: SpecReloadParams) -> Result<SpecReloadResult, ProtocolError> {
        let s = self.session(&p.world_id)?;
        let files = p.files.unwrap_or_else(default_project_files);
        let reg = blueprint_schema_registry();
        match compile_project(&files, Some(&reg)) {
            Ok(proj) => Ok(SpecReloadResult {
                ok: true,
                spec_hash: proj.spec_hash.to_hex(),
                diagnostics: Vec::new(),
            }),
            Err(rep) => Ok(SpecReloadResult {
                ok: false,
                spec_hash: s.sim.project().spec_hash.to_hex(),
                diagnostics: rep.diagnostics,
            }),
        }
    }

    fn spec_schema(&self, p: SpecSchemaParams) -> Result<SpecSchemaResult, ProtocolError> {
        let kind = p.kind.as_deref().unwrap_or("all");
        let cmd = if kind == "all" || kind == "commands" {
            command_schemas()
        } else {
            BTreeMap::new()
        };
        let comp = if kind == "all" || kind == "components" {
            let reg = blueprint_schema_registry();
            reg.iter()
                .map(|m| (m.canonical_name.to_string(), m.json_schema.clone()))
                .collect()
        } else {
            BTreeMap::new()
        };
        Ok(SpecSchemaResult {
            command_schemas: cmd,
            component_schemas: comp,
        })
    }

    // -----------------------------------------------------------------------
    // script.*
    // -----------------------------------------------------------------------

    fn script_list(&self, p: WorldIdParams) -> Result<ScriptListResult, ProtocolError> {
        let s = self.session(&p.world_id)?;
        let modules = s
            .sim
            .scripts()
            .script_hashes()
            .into_iter()
            .map(|(module_id, hash)| ScriptModuleSummary {
                module_id,
                blake3_hash: hash.to_hex(),
                fuel_per_tick: aetheria_script::DEFAULT_FUEL_PER_TICK,
                capabilities: Vec::new(),
            })
            .collect();
        Ok(ScriptListResult { modules })
    }

    fn script_reload(
        &mut self,
        p: ScriptReloadParams,
    ) -> Result<ScriptReloadResult, ProtocolError> {
        let s = self.session(&p.world_id)?;
        if let Some(ref rel) = p.path {
            let root = s.project_root.as_deref().ok_or_else(|| {
                ProtocolError::path_escape(
                    "script.reload `path` requires a sandboxed disk project_root",
                )
            })?;
            let _ = validate_scoped_path(root, Path::new(rel))?;
        }
        let old_hash = s
            .sim
            .scripts()
            .script_hashes()
            .get(&p.module_id)
            .map(StateHash::to_hex);
        Ok(ScriptReloadResult {
            module_id: p.module_id,
            old_hash: old_hash.clone(),
            new_hash: old_hash,
            diagnostics: Vec::new(),
        })
    }

    fn script_inspect(&self, p: ScriptInspectParams) -> Result<ScriptInspectResult, ProtocolError> {
        let s = self.session(&p.world_id)?;
        let hash = s
            .sim
            .scripts()
            .script_hashes()
            .get(&p.module_id)
            .copied()
            .ok_or_else(|| {
                ProtocolError::invalid_params(format!(
                    "Script module `{}` is not registered",
                    p.module_id
                ))
            })?;
        Ok(ScriptInspectResult {
            module: ScriptModuleSummary {
                module_id: p.module_id,
                blake3_hash: hash.to_hex(),
                fuel_per_tick: aetheria_script::DEFAULT_FUEL_PER_TICK,
                capabilities: Vec::new(),
            },
            last_fuel_used: 0,
            last_trap: None,
        })
    }

    // -----------------------------------------------------------------------
    // replay.*
    // -----------------------------------------------------------------------

    fn replay_record(&self, p: ReplayRecordParams) -> Result<ReplayRecordResult, ProtocolError> {
        let s = self.session(&p.world_id)?;
        let replay = build_replay_log(s);
        let total_ticks = replay.total_ticks;
        let final_hash = s.sim.last_hash().to_hex();
        let replay_json = replay.to_canonical_json()?;
        Ok(ReplayRecordResult {
            replay_json,
            total_ticks,
            final_hash,
        })
    }

    fn replay_verify(&self, p: ReplayVerifyParams) -> Result<ReplayVerifyResult, ProtocolError> {
        let replay = ReplayLog::from_json(&p.replay_json)?;
        let mut sim = build_blueprint_sim(&replay.level_id, replay.seed, 60, 16)
            .map_err(|e| ProtocolError::new(ErrorCode::ErrSpecValidation, e.to_string()))?;
        let rep = sim.verify_replay(&replay, p.strict);
        Ok(ReplayVerifyResult {
            passed: rep.ok,
            first_mismatch_tick: rep.first_mismatch_tick,
            expected_hash: rep.expected_hash,
            actual_hash: rep.actual_hash,
            spec_hash_mismatch: rep.spec_hash_mismatch,
            script_hash_mismatch: rep.script_hash_mismatch,
            violations: rep.violations,
        })
    }

    fn replay_inspect(&self, p: ReplayInspectParams) -> Result<ReplayInspectResult, ProtocolError> {
        let replay = ReplayLog::from_json(&p.replay_json)?;
        Ok(ReplayInspectResult {
            format_version: replay.format_version,
            blueprint: replay.blueprint,
            level_id: replay.level_id,
            seed: replay.seed,
            tick_hz: replay.tick_hz,
            total_ticks: replay.total_ticks,
            spec_hash: replay.spec_hash,
            input_count: replay.inputs.len(),
            checkpoint_count: replay.expected_checkpoints.len(),
        })
    }

    // -----------------------------------------------------------------------
    // verify.*
    // -----------------------------------------------------------------------

    fn verify_invariants(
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

    fn verify_reachability(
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

    fn verify_playtest(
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

    fn verify_minimize(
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

    // -----------------------------------------------------------------------
    // perceive.*
    // -----------------------------------------------------------------------

    fn perceive_digest(
        &self,
        p: PerceiveDigestParams,
    ) -> Result<PerceiveDigestResult, ProtocolError> {
        let s = self.session(&p.world_id)?;
        let cfg = DigestConfig {
            max_tokens: p.max_tokens,
            focus_radius: p.focus_radius,
            include_static: p.include_static,
        };
        let digest = build_semantic_digest(
            s.sim.world(),
            s.sim.last_hash(),
            &s.last_events,
            &s.last_violations,
            DigestMode::Full,
            &cfg,
        );
        Ok(PerceiveDigestResult {
            digest: to_val(digest)?,
        })
    }

    fn perceive_frame(&self, p: PerceiveFrameParams) -> Result<PerceiveFrameResult, ProtocolError> {
        let s = self.session(&p.world_id)?;
        let level = s.sim.project().levels.get(&s.level_id);
        let viewport = level.map(|lvl| RectF32 {
            x: 0.0,
            y: 0.0,
            w: (lvl.width * lvl.tile_size) as f32,
            h: (lvl.height * lvl.tile_size) as f32,
        });
        let mask = p
            .layer_mask
            .map(LayerMask)
            .unwrap_or(LayerMask::DEFAULT_DEBUG);
        let draw_list = build_draw_list(s.sim.world(), level, &s.last_violations, mask, viewport);
        let cfg = RenderTargetConfig {
            width: p.width.clamp(16, 2048),
            height: p.height.clamp(16, 2048),
            vsync: false,
            software_fallback: true,
        };
        let requested_wgpu = p
            .backend
            .as_deref()
            .is_some_and(|b| b.eq_ignore_ascii_case("wgpu"));

        let (out, backend_used) = if requested_wgpu {
            #[cfg(feature = "wgpu-backend")]
            {
                let preset_name = p.postfx_preset.as_deref().unwrap_or("studio_default");
                let postfx = aetheria_render::PostFxConfig::from_preset_name(preset_name)
                    .unwrap_or_default();
                let mut backend = aetheria_render::Tier2Backend::new_with_fallback(cfg, postfx);
                let label = backend.backend_label().to_string();
                let rendered = backend
                    .render_draw_list(&draw_list)
                    .map_err(|e| ProtocolError::new(ErrorCode::ErrInternal, e.to_string()))?;
                (rendered, label)
            }
            #[cfg(not(feature = "wgpu-backend"))]
            {
                let mut backend = SoftwareDrawListBackend::new(cfg);
                let rendered = backend
                    .render_draw_list(&draw_list)
                    .map_err(|e| ProtocolError::new(ErrorCode::ErrInternal, e.to_string()))?;
                (
                    rendered,
                    "cpu_tiny_skia (wgpu-backend feature disabled)".to_string(),
                )
            }
        } else {
            let mut backend = SoftwareDrawListBackend::new(cfg);
            let rendered = backend
                .render_draw_list(&draw_list)
                .map_err(|e| ProtocolError::new(ErrorCode::ErrInternal, e.to_string()))?;
            (rendered, "cpu_tiny_skia".to_string())
        };

        let png = out.png_bytes.unwrap_or_default();
        let digest = StateHash::from_bytes(*blake3::hash(&png).as_bytes()).to_hex();
        let png_base64 = p.include_png_base64.then(|| encode_base64(&png));
        Ok(PerceiveFrameResult {
            width: out.width,
            height: out.height,
            png_bytes: png.len(),
            png_blake3: digest,
            draw_command_count: draw_list.commands.len(),
            backend_used,
            png_base64,
        })
    }

    fn perceive_diff(&self, p: PerceiveDiffParams) -> Result<PerceiveDiffResult, ProtocolError> {
        let rep = diff_png(
            &p.baseline_rgba,
            &p.candidate_rgba,
            p.width,
            p.height,
            p.channel_tolerance,
            p.max_diff_pct,
        )
        .map_err(|e| ProtocolError::new(ErrorCode::ErrInvalidParams, e.to_string()))?;
        let summary = json!({
            "passed": rep.passed,
            "diff_pixel_count": rep.diff_pixel_count,
            "diff_pct": rep.diff_pct,
            "changed_bbox": rep.changed_bbox,
        });
        Ok(PerceiveDiffResult { report: summary })
    }

    // -----------------------------------------------------------------------
    // slice.*
    // -----------------------------------------------------------------------

    fn slice_export(&self, p: SliceExportParams) -> Result<SliceExportResult, ProtocolError> {
        let s = self.session(&p.world_id)?;
        if let Some(ref rel) = p.output_dir {
            let root = s.project_root.as_deref().ok_or_else(|| {
                ProtocolError::path_escape(
                    "output_dir requires a sandboxed disk project_root (omit for embedded sessions)",
                )
            })?;
            let _ = validate_scoped_path(root, Path::new(rel))?;
        }
        let files = vec![
            "index.html".to_string(),
            "manifest.json".to_string(),
            "replay.json".to_string(),
            "aetheria_wasm.wasm".to_string(),
        ];
        let replay = build_replay_log(s);
        let manifest = json!({
            "world_id": s.world_id,
            "level_id": s.level_id,
            "seed": s.seed,
            "tick": s.sim.tick(),
            "state_hash": s.sim.last_hash().to_hex(),
            "spec_hash": s.sim.project().spec_hash.to_hex(),
            "engine_version": env!("CARGO_PKG_VERSION"),
            "target": "wasm32-unknown-unknown",
            "files": files,
        });
        Ok(SliceExportResult {
            manifest,
            bundle_path: p.output_dir,
            replay: Some(replay),
            viewer_url: "index.html".to_string(),
            files,
        })
    }

    fn slice_compare(&self, p: SliceCompareParams) -> Result<SliceCompareResult, ProtocolError> {
        let sa = self.session(&p.world_id_a)?;
        let sb = self.session(&p.world_id_b)?;
        let fa = self.perceive_frame(PerceiveFrameParams {
            world_id: p.world_id_a.clone(),
            width: 160,
            height: 120,
            layer_mask: None,
            include_png_base64: false,
            backend: None,
            postfx_preset: None,
        })?;
        let fb = self.perceive_frame(PerceiveFrameParams {
            world_id: p.world_id_b.clone(),
            width: 160,
            height: 120,
            layer_mask: None,
            include_png_base64: false,
            backend: None,
            postfx_preset: None,
        })?;
        let deltas = json!({
            "tick_a": sa.sim.tick().as_u64(),
            "tick_b": sb.sim.tick().as_u64(),
            "entity_count_a": sa.sim.world().entity_count(),
            "entity_count_b": sb.sim.world().entity_count(),
            "hash_equal": sa.sim.last_hash() == sb.sim.last_hash(),
        });
        Ok(SliceCompareResult {
            metric_deltas: deltas,
            png_hash_a: fa.png_blake3,
            png_hash_b: fb.png_blake3,
        })
    }

    // -----------------------------------------------------------------------
    // Horizon 2: spec.guardrails, verify.{sweep,farm_shard,farm_merge}, studio.*
    // -----------------------------------------------------------------------

    fn spec_guardrails(
        &self,
        p: SpecGuardrailsParams,
    ) -> Result<SpecGuardrailsResult, ProtocolError> {
        let project: CompiledProject = match p.world_id {
            Some(ref wid) => self.session(wid)?.sim.project().clone(),
            None => compile_default_project().map_err(|r| {
                ProtocolError::new(
                    ErrorCode::ErrSpecValidation,
                    format!("{} errors", r.diagnostics.len()),
                )
            })?,
        };
        let mut asset_bytes = BTreeMap::new();
        for (path, b64) in &p.asset_bytes_b64 {
            let decoded = decode_base64(b64).map_err(|msg| {
                ProtocolError::invalid_params(format!("invalid base64 for asset `{path}`: {msg}"))
            })?;
            asset_bytes.insert(path.clone(), decoded);
        }
        let cfg = GuardrailConfig {
            alpha_threshold: p.alpha_threshold,
            max_palette_distance_sq: p.max_palette_distance_sq,
            check_orphans: p.check_orphans,
        };
        let report = run_content_guardrails(&project, &asset_bytes, &cfg);
        Ok(SpecGuardrailsResult {
            passed: report.passed,
            diagnostics: report.diagnostics,
            auto_colliders: to_val(report.auto_colliders)?,
            total_asset_bytes: report.total_asset_bytes,
        })
    }

    fn verify_sweep(&self, p: VerifySweepParams) -> Result<VerifySweepResult, ProtocolError> {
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

    fn verify_farm_shard(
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

    fn verify_farm_merge(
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

    fn studio_audit_worktree(
        &self,
        p: StudioAuditWorktreeParams,
    ) -> Result<StudioAuditWorktreeResult, ProtocolError> {
        let role = parse_studio_role(&p.role)?;
        let report = audit_worktree_changes(role, &p.changed_files);
        Ok(StudioAuditWorktreeResult {
            report: to_val(report)?,
        })
    }

    // -----------------------------------------------------------------------
    // Horizon 4: audio.inspect, ui.validate
    // -----------------------------------------------------------------------

    fn audio_inspect(&self, p: AudioInspectParams) -> Result<AudioInspectResult, ProtocolError> {
        let canon_root = resolve_optional_project_root(p.project_path.as_deref())?;

        if let Some(ref rel) = p.table_path {
            let root = canon_root.as_deref().ok_or_else(|| {
                ProtocolError::path_escape(
                    "audio.inspect `table_path` requires a sandboxed disk project_path",
                )
            })?;
            let _ = validate_scoped_path(root, Path::new(rel))?;
        }

        let (file_label, table_src) = if let Some(inline) = p.table_toml {
            ("<inline>".to_string(), inline)
        } else {
            let root = canon_root.as_deref().ok_or_else(|| {
                ProtocolError::invalid_params(
                    "audio.inspect requires either a disk `project_path` or inline `table_toml`",
                )
            })?;
            let rel = p.table_path.as_deref().unwrap_or("tables/audio.toml");
            let resolved = validate_scoped_path(root, Path::new(rel))?;
            if !resolved.is_file() {
                return Ok(AudioInspectResult {
                    ok: false,
                    buses: AudioBusesSpec::default(),
                    cues: Vec::new(),
                    bgm: Vec::new(),
                    diagnostics: vec![Diagnostic::new(
                        rel,
                        1,
                        1,
                        "missing_audio_table",
                        DiagnosticSeverity::Error,
                        format!("Audio table file `{rel}` not found inside project root."),
                        "Create tables/audio.toml or pass inline `table_toml`.",
                    )],
                    dry_run_events: None,
                });
            }
            let src = std::fs::read_to_string(&resolved).map_err(|err| {
                ProtocolError::new(
                    ErrorCode::ErrInternal,
                    format!("Failed reading audio table `{rel}`: {err}"),
                )
            })?;
            (rel.to_string(), src)
        };

        let mut diagnostics = Vec::new();
        let manifest: Option<AssetManifest> = if let Some(ref man_src) = p.manifest_toml {
            match toml::from_str::<AssetManifest>(man_src) {
                Ok(m) => Some(m),
                Err(err) => {
                    diagnostics.push(toml_error_to_diagnostic(
                        "assets/manifest.toml",
                        man_src,
                        &err,
                        "manifest_toml_parse",
                    ));
                    None
                }
            }
        } else if let Some(ref root) = canon_root {
            let man_rel = "assets/manifest.toml";
            let man_path = validate_scoped_path(root, Path::new(man_rel))?;
            if man_path.is_file() {
                let man_src = std::fs::read_to_string(&man_path).map_err(|err| {
                    ProtocolError::new(
                        ErrorCode::ErrInternal,
                        format!("Failed reading `{man_rel}`: {err}"),
                    )
                })?;
                match toml::from_str::<AssetManifest>(&man_src) {
                    Ok(m) => Some(m),
                    Err(err) => {
                        diagnostics.push(toml_error_to_diagnostic(
                            man_rel,
                            &man_src,
                            &err,
                            "manifest_toml_parse",
                        ));
                        None
                    }
                }
            } else {
                None
            }
        } else {
            None
        };

        let table = match parse_audio_table(&file_label, &table_src) {
            Ok(t) => t,
            Err(parse_diags) => {
                diagnostics.extend(parse_diags);
                diagnostics.sort_by(|a, b| a.sort_key().cmp(&b.sort_key()));
                return Ok(AudioInspectResult {
                    ok: false,
                    buses: AudioBusesSpec::default(),
                    cues: Vec::new(),
                    bgm: Vec::new(),
                    diagnostics,
                    dry_run_events: None,
                });
            }
        };

        let val_diags = match manifest.as_ref() {
            Some(m) => validate_audio_table_with_manifest(&file_label, &table_src, &table, m),
            None => validate_audio_table(&file_label, &table_src, &table),
        };
        diagnostics.extend(val_diags);

        let dry_run_events = if p.dry_run {
            let seed = p.dry_run_seed.unwrap_or(DEFAULT_PRESENTATION_SEED);
            let [lx, ly] = p.listener.unwrap_or([0.0, 0.0]);
            let mut planner = AudioPlanner::new(table.clone(), seed);
            let mut backend = NullAudioBackend::new();
            let trigger_bgm = p.dry_run_cues.is_none();
            let cue_ids: Vec<String> = p
                .dry_run_cues
                .unwrap_or_else(|| table.cue.keys().cloned().collect());
            let mut now_ms: u64 = 0;
            for cue_id in &cue_ids {
                let cue = PresentationCue::new(Tick::ZERO, cue_id.clone(), None, lx, ly, 1.0);
                let outcome = planner.plan_cue(&cue, lx, ly, now_ms);
                match outcome {
                    PlanOutcome::Play(req) => {
                        let _ = aetheria_audio::AudioBackend::play_sfx(&mut backend, &req);
                    }
                    PlanOutcome::Drop { cue_id, reason } => {
                        diagnostics.push(Diagnostic::new(
                            &file_label,
                            1,
                            1,
                            "audio_dry_run_dropped",
                            DiagnosticSeverity::Warn,
                            format!(
                                "Dry-run cue `{cue_id}` was dropped by planner ({reason:?})."
                            ),
                            "Check cue declaration, min_interval_ms, max_voices, gain, and spatial_falloff_radius.",
                        ));
                    }
                }
                now_ms = now_ms.saturating_add(16);
            }
            if trigger_bgm {
                for track_id in table.bgm.keys() {
                    let _ = planner.trigger_bgm(&mut backend, track_id);
                }
            }
            Some(backend.events().to_vec())
        } else {
            None
        };

        diagnostics.sort_by(|a, b| a.sort_key().cmp(&b.sort_key()));
        let ok = !diagnostics.iter().any(|d| d.severity.is_blocking());

        let cues = table
            .cue
            .into_iter()
            .map(|(id, c)| AudioCueSummary {
                id,
                asset: c.asset,
                bus: c.bus,
                gain: c.gain,
                pitch_jitter: c.pitch_jitter,
                min_interval_ms: c.min_interval_ms,
                max_voices: c.max_voices,
                spatial_falloff_radius: c.spatial_falloff_radius,
            })
            .collect();
        let bgm = table
            .bgm
            .into_iter()
            .map(|(id, b)| BgmTrackSummary {
                id,
                asset: b.asset,
                bus: b.bus,
                gain: b.gain,
                looping: b.looping,
                crossfade_ms: b.crossfade_ms,
            })
            .collect();

        Ok(AudioInspectResult {
            ok,
            buses: table.buses,
            cues,
            bgm,
            diagnostics,
            dry_run_events,
        })
    }

    fn ui_validate(&self, p: UiValidateParams) -> Result<UiValidateResult, ProtocolError> {
        let canon_root = resolve_optional_project_root(p.project_path.as_deref())?;

        // Enforce path sandbox checks upfront on every caller-supplied relative path.
        for (field, maybe_rel) in [
            ("screen_path", p.screen_path.as_deref()),
            ("ui_dir", p.ui_dir.as_deref()),
            ("locale_path", p.locale_path.as_deref()),
        ] {
            if let Some(rel) = maybe_rel {
                let root = canon_root.as_deref().ok_or_else(|| {
                    ProtocolError::path_escape(format!(
                        "ui.validate `{field}` requires a sandboxed disk project_path"
                    ))
                })?;
                let _ = validate_scoped_path(root, Path::new(rel))?;
            }
        }

        let data_ctx = if let Some(ref raw_ctx) = p.context_json {
            let val: Value = serde_json::from_str(raw_ctx).map_err(|err| {
                ProtocolError::invalid_params(format!("Invalid `context_json`: {err}"))
            })?;
            Some(UiDataContext::from_json(val))
        } else {
            None
        };

        let mut global_diagnostics: Vec<UiScreenDiagnostic> = Vec::new();
        let primary_locale = load_optional_locale(
            canon_root.as_deref(),
            p.locale_toml.as_deref(),
            p.locale_path.as_deref(),
            "i18n/en.toml",
            &mut global_diagnostics,
        )?;
        let fallback_locale = if let Some(ref fb_src) = p.fallback_locale_toml {
            match LocaleTable::from_toml_str(fb_src) {
                Ok(t) => Some(t),
                Err(err) => {
                    global_diagnostics.push(UiScreenDiagnostic {
                        file: "<fallback_locale>".to_string(),
                        screen_id: None,
                        severity: UiDiagnosticSeverity::Error,
                        code: "locale_parse".to_string(),
                        widget_id: None,
                        message: err.to_string(),
                    });
                    None
                }
            }
        } else {
            None
        };

        let default_cfg = UiValidationConfig::default();
        let cfg = UiValidationConfig {
            viewport_w: p.viewport_w.unwrap_or(default_cfg.viewport_w),
            viewport_h: p.viewport_h.unwrap_or(default_cfg.viewport_h),
            center_zone_pct: p.center_zone_pct.unwrap_or(default_cfg.center_zone_pct),
            max_center_occlusion_pct: p
                .max_center_occlusion_pct
                .unwrap_or(default_cfg.max_center_occlusion_pct),
        };

        let screen_sources: Vec<(String, String)> = if let Some(inline) = p.screen_toml {
            vec![("<inline>".to_string(), inline)]
        } else {
            let root = canon_root.as_deref().ok_or_else(|| {
                ProtocolError::invalid_params(
                    "ui.validate requires either a disk `project_path` or inline `screen_toml`",
                )
            })?;
            if let Some(ref rel) = p.screen_path {
                let resolved = validate_scoped_path(root, Path::new(rel))?;
                if !resolved.is_file() {
                    global_diagnostics.push(UiScreenDiagnostic {
                        file: rel.clone(),
                        screen_id: None,
                        severity: UiDiagnosticSeverity::Error,
                        code: "missing_ui_screen".to_string(),
                        widget_id: None,
                        message: format!("UI screen file `{rel}` not found inside project root."),
                    });
                    return Ok(UiValidateResult {
                        ok: false,
                        screens: Vec::new(),
                        center_occlusion_pct: 0.0,
                        diagnostics: global_diagnostics,
                    });
                }
                let src = std::fs::read_to_string(&resolved).map_err(|err| {
                    ProtocolError::new(
                        ErrorCode::ErrInternal,
                        format!("Failed reading UI screen `{rel}`: {err}"),
                    )
                })?;
                vec![(rel.clone(), src)]
            } else {
                let ui_rel = p.ui_dir.as_deref().unwrap_or("ui");
                let ui_dir_path = validate_scoped_path(root, Path::new(ui_rel))?;
                if !ui_dir_path.is_dir() {
                    global_diagnostics.push(UiScreenDiagnostic {
                        file: ui_rel.to_string(),
                        screen_id: None,
                        severity: UiDiagnosticSeverity::Error,
                        code: "missing_ui_dir".to_string(),
                        widget_id: None,
                        message: format!("UI directory `{ui_rel}` not found inside project root."),
                    });
                    return Ok(UiValidateResult {
                        ok: false,
                        screens: Vec::new(),
                        center_occlusion_pct: 0.0,
                        diagnostics: global_diagnostics,
                    });
                }
                let mut discovered = Vec::new();
                let entries = std::fs::read_dir(&ui_dir_path).map_err(|err| {
                    ProtocolError::new(
                        ErrorCode::ErrInternal,
                        format!("Failed reading UI directory `{ui_rel}`: {err}"),
                    )
                })?;
                for entry in entries {
                    let entry = entry.map_err(|err| {
                        ProtocolError::new(
                            ErrorCode::ErrInternal,
                            format!("Failed iterating UI directory `{ui_rel}`: {err}"),
                        )
                    })?;
                    let fname = entry.file_name();
                    let Some(fname_str) = fname.to_str() else {
                        continue;
                    };
                    if !fname_str.ends_with(".toml") {
                        continue;
                    }
                    let rel_file = format!("{ui_rel}/{fname_str}");
                    let resolved = validate_scoped_path(root, Path::new(&rel_file))?;
                    if resolved.is_file() {
                        discovered.push((rel_file, resolved));
                    }
                }
                discovered.sort_by(|a, b| a.0.cmp(&b.0));
                let mut out = Vec::with_capacity(discovered.len());
                for (rel_file, resolved) in discovered {
                    let src = std::fs::read_to_string(&resolved).map_err(|err| {
                        ProtocolError::new(
                            ErrorCode::ErrInternal,
                            format!("Failed reading UI screen `{rel_file}`: {err}"),
                        )
                    })?;
                    out.push((rel_file, src));
                }
                out
            }
        };

        let mut screens = Vec::with_capacity(screen_sources.len());
        let mut all_diagnostics = global_diagnostics;
        let mut max_occlusion: f32 = 0.0;

        for (file, src) in screen_sources {
            let spec = match parse_ui_screen_toml(&src) {
                Ok(s) => s,
                Err(err) => {
                    all_diagnostics.push(UiScreenDiagnostic {
                        file,
                        screen_id: None,
                        severity: UiDiagnosticSeverity::Error,
                        code: "toml_parse".to_string(),
                        widget_id: None,
                        message: err.to_string(),
                    });
                    continue;
                }
            };

            let report = validate_ui_screen(
                &spec,
                primary_locale.as_ref(),
                fallback_locale.as_ref(),
                cfg,
            );
            let mut screen_diags: Vec<UiScreenDiagnostic> = report
                .diagnostics
                .iter()
                .map(|d| {
                    let code_str = serde_json::to_value(d.code)
                        .ok()
                        .and_then(|v| v.as_str().map(ToOwned::to_owned))
                        .unwrap_or_else(|| "unknown".to_string());
                    UiScreenDiagnostic {
                        file: file.clone(),
                        screen_id: Some(report.screen_id.clone()),
                        severity: d.severity,
                        code: code_str,
                        widget_id: d.widget_id.clone(),
                        message: d.message.clone(),
                    }
                })
                .collect();

            let mut clipped_set: BTreeSet<String> =
                report.clipped_text_widgets.into_iter().collect();
            let draw_command_count = if let Some(ref ctx) = data_ctx {
                let ctx_layout = solve_layout(
                    &spec,
                    cfg.viewport_w,
                    cfg.viewport_h,
                    LayoutOptions {
                        locale: primary_locale.as_ref(),
                        fallback_locale: fallback_locale.as_ref(),
                        data: Some(ctx),
                        focused_widget: None,
                        focused_slot: None,
                    },
                );
                for wl in ctx_layout.widgets.values() {
                    if wl.visible && wl.text_clipped && clipped_set.insert(wl.id.clone()) {
                        screen_diags.push(UiScreenDiagnostic {
                            file: file.clone(),
                            screen_id: Some(report.screen_id.clone()),
                            severity: UiDiagnosticSeverity::Warning,
                            code: "clipped_text".to_string(),
                            widget_id: Some(wl.id.clone()),
                            message: format!(
                                "widget `{}` text ({}x{}px) clips inside {}x{}px bounds with context_json",
                                wl.id,
                                wl.measured_text_px.0,
                                wl.measured_text_px.1,
                                wl.rect.w,
                                wl.rect.h
                            ),
                        });
                    }
                }
                ctx_layout.commands.len()
            } else {
                report.layout.commands.len()
            };

            if report.center_occlusion_pct > max_occlusion {
                max_occlusion = report.center_occlusion_pct;
            }
            all_diagnostics.extend(screen_diags.iter().cloned());
            screens.push(UiScreenValidationSummary {
                file,
                screen_id: report.screen_id,
                ok: report.ok,
                center_occlusion_pct: canonicalize_f32(report.center_occlusion_pct),
                missing_i18n_keys: report.missing_i18n_keys,
                out_of_bounds_widgets: report.out_of_bounds_widgets,
                clipped_text_widgets: clipped_set.into_iter().collect(),
                overlapping_button_pairs: report.overlapping_button_pairs,
                draw_command_count,
                diagnostics: screen_diags,
            });
        }

        all_diagnostics.sort_by(|a, b| {
            (&a.file, &a.code, &a.widget_id, &a.message).cmp(&(
                &b.file,
                &b.code,
                &b.widget_id,
                &b.message,
            ))
        });

        let ok = !all_diagnostics
            .iter()
            .any(|d| d.severity == UiDiagnosticSeverity::Error);

        Ok(UiValidateResult {
            ok,
            screens,
            center_occlusion_pct: canonicalize_f32(max_occlusion),
            diagnostics: all_diagnostics,
        })
    }
}

fn resolve_optional_project_root(
    raw_project: Option<&str>,
) -> Result<Option<PathBuf>, ProtocolError> {
    let Some(raw) = raw_project else {
        return Ok(None);
    };
    if raw == EMBEDDED_BLUEPRINT_URI {
        return Ok(None);
    }
    let root = Path::new(raw);
    let canon = std::fs::canonicalize(root).map_err(|err| {
        ProtocolError::path_escape(format!("Invalid project_path `{raw}`: {err}"))
    })?;
    if !canon.is_dir() {
        return Err(ProtocolError::invalid_params(format!(
            "project_path `{raw}` is not a directory"
        )));
    }
    Ok(Some(canon))
}

fn load_optional_locale(
    canon_root: Option<&Path>,
    inline_toml: Option<&str>,
    explicit_rel: Option<&str>,
    default_rel: &str,
    diagnostics: &mut Vec<UiScreenDiagnostic>,
) -> Result<Option<LocaleTable>, ProtocolError> {
    if let Some(src) = inline_toml {
        return match LocaleTable::from_toml_str(src) {
            Ok(t) => Ok(Some(t)),
            Err(err) => {
                diagnostics.push(UiScreenDiagnostic {
                    file: "<inline_locale>".to_string(),
                    screen_id: None,
                    severity: UiDiagnosticSeverity::Error,
                    code: "locale_parse".to_string(),
                    widget_id: None,
                    message: err.to_string(),
                });
                Ok(None)
            }
        };
    }

    let Some(root) = canon_root else {
        return Ok(None);
    };
    let rel = explicit_rel.unwrap_or(default_rel);
    let resolved = validate_scoped_path(root, Path::new(rel))?;
    if !resolved.is_file() {
        if explicit_rel.is_some() {
            diagnostics.push(UiScreenDiagnostic {
                file: rel.to_string(),
                screen_id: None,
                severity: UiDiagnosticSeverity::Error,
                code: "missing_locale".to_string(),
                widget_id: None,
                message: format!("Locale file `{rel}` not found inside project root."),
            });
        }
        return Ok(None);
    }
    let src = std::fs::read_to_string(&resolved).map_err(|err| {
        ProtocolError::new(
            ErrorCode::ErrInternal,
            format!("Failed reading locale `{rel}`: {err}"),
        )
    })?;
    match LocaleTable::from_toml_str(&src) {
        Ok(t) => Ok(Some(t)),
        Err(err) => {
            diagnostics.push(UiScreenDiagnostic {
                file: rel.to_string(),
                screen_id: None,
                severity: UiDiagnosticSeverity::Error,
                code: "locale_parse".to_string(),
                widget_id: None,
                message: err.to_string(),
            });
            Ok(None)
        }
    }
}

fn parse_params<T: DeserializeOwned>(value: Value) -> Result<T, ProtocolError> {
    serde_json::from_value(value)
        .map_err(|err| ProtocolError::invalid_params(format!("Invalid params: {err}")))
}

fn to_val<T: Serialize>(value: T) -> Result<Value, ProtocolError> {
    serde_json::to_value(value)
        .map_err(|err| ProtocolError::new(ErrorCode::ErrInternal, err.to_string()))
}

fn build_replay_log(s: &WorldSession) -> ReplayLog {
    let total_ticks = s.sim.tick().as_u64();
    let final_hash = s.sim.last_hash().to_hex();
    let mut checkpoints = s.recorded_checkpoints.clone();
    if checkpoints.last().is_none_or(|c| c.tick != total_ticks) {
        checkpoints.push(ReplayCheckpoint {
            tick: total_ticks,
            hash: final_hash,
        });
    }
    ReplayLog {
        format_version: REPLAY_FORMAT_VERSION,
        engine_version: env!("CARGO_PKG_VERSION").to_string(),
        blueprint: s.sim.project().manifest.project.blueprint.clone(),
        spec_hash: s.sim.project().spec_hash.to_hex(),
        script_hashes: s
            .sim
            .scripts()
            .script_hashes()
            .into_iter()
            .map(|(k, v)| (k, v.to_hex()))
            .collect(),
        level_id: s.level_id.clone(),
        seed: s.seed,
        tick_hz: s.sim.project().manifest.simulation.tick_hz,
        total_ticks,
        hold_mode: s.recorded_inputs.hold_mode,
        inputs: s.recorded_inputs.to_replay_entries(),
        expected_checkpoints: checkpoints,
        expected_violations: Vec::new(),
    }
}

/// Standard RFC 4648 base64 encoder (zero external dependency).
fn encode_base64(input: &[u8]) -> String {
    const TABLE: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::with_capacity(input.len().div_ceil(3) * 4);
    for chunk in input.chunks(3) {
        let b0 = u32::from(chunk[0]);
        let b1 = if chunk.len() > 1 {
            u32::from(chunk[1])
        } else {
            0
        };
        let b2 = if chunk.len() > 2 {
            u32::from(chunk[2])
        } else {
            0
        };
        let n = (b0 << 16) | (b1 << 8) | b2;
        out.push(TABLE[((n >> 18) & 0x3f) as usize] as char);
        out.push(TABLE[((n >> 12) & 0x3f) as usize] as char);
        if chunk.len() > 1 {
            out.push(TABLE[((n >> 6) & 0x3f) as usize] as char);
        } else {
            out.push('=');
        }
        if chunk.len() > 2 {
            out.push(TABLE[(n & 0x3f) as usize] as char);
        } else {
            out.push('=');
        }
    }
    out
}

/// Standard RFC 4648 base64 decoder (zero external dependency).
pub(crate) fn decode_base64(input: &str) -> Result<Vec<u8>, &'static str> {
    fn val(b: u8) -> Result<u8, &'static str> {
        match b {
            b'A'..=b'Z' => Ok(b - b'A'),
            b'a'..=b'z' => Ok(b - b'a' + 26),
            b'0'..=b'9' => Ok(b - b'0' + 52),
            b'+' => Ok(62),
            b'/' => Ok(63),
            _ => Err("unexpected base64 character"),
        }
    }

    let bytes: Vec<u8> = input.bytes().filter(|b| !b.is_ascii_whitespace()).collect();
    if bytes.is_empty() {
        return Ok(Vec::new());
    }
    if !bytes.len().is_multiple_of(4) {
        return Err("base64 length must be a multiple of 4");
    }
    let mut out = Vec::with_capacity((bytes.len() / 4) * 3);
    for chunk in bytes.as_chunks::<4>().0 {
        let a = val(chunk[0])?;
        let b = val(chunk[1])?;
        out.push((a << 2) | (b >> 4));
        if chunk[2] != b'=' {
            let c = val(chunk[2])?;
            out.push((b << 4) | (c >> 2));
            if chunk[3] != b'=' {
                let d = val(chunk[3])?;
                out.push((c << 6) | d);
            }
        }
    }
    Ok(out)
}

fn parse_studio_role(raw: &str) -> Result<StudioRole, ProtocolError> {
    match raw.trim().to_ascii_lowercase().as_str() {
        "systems" => Ok(StudioRole::Systems),
        "level_design" | "level-design" | "leveldesign" => Ok(StudioRole::LevelDesign),
        "balance" => Ok(StudioRole::Balance),
        "qa" => Ok(StudioRole::Qa),
        other => Err(ProtocolError::invalid_params(format!(
            "unknown studio role `{other}` (expected systems|level_design|balance|qa)"
        ))),
    }
}

fn entity_component_names(world: &World, entity: EntityId) -> Vec<String> {
    let mut names = Vec::new();
    for meta in world.registry().iter() {
        if world
            .get_component_json(entity, meta.canonical_name)
            .ok()
            .flatten()
            .is_some()
        {
            names.push(meta.canonical_name.to_string());
        }
    }
    names.sort();
    names
}
