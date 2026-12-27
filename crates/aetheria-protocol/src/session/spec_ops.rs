//! `spec.*`, `script.*`, `replay.*`, and `studio.*` command handlers on [`SessionManager`].

use std::collections::BTreeMap;
use std::path::Path;

use aetheria_blueprint::{
    blueprint_schema_registry, build_blueprint_sim, compile_default_project, default_project_files,
};
use aetheria_math::StateHash;
use aetheria_sim::ReplayLog;
use aetheria_spec::{CompiledProject, GuardrailConfig, compile_project, run_content_guardrails};
use aetheria_verify::audit_worktree_changes;

use super::helpers::{
    build_replay_log, decode_base64, parse_studio_role, resolve_optional_project_root, to_val,
};
use super::{EMBEDDED_BLUEPRINT_URI, SessionManager};
use crate::commands::{
    ReplayInspectParams, ReplayInspectResult, ReplayRecordParams, ReplayRecordResult,
    ReplayVerifyParams, ReplayVerifyResult, ScriptInspectParams, ScriptInspectResult,
    ScriptListResult, ScriptModuleSummary, ScriptReloadParams, ScriptReloadResult,
    SpecGuardrailsParams, SpecGuardrailsResult, SpecReloadParams, SpecReloadResult,
    SpecSchemaParams, SpecSchemaResult, SpecValidateParams, SpecValidateResult,
    StudioAuditWorktreeParams, StudioAuditWorktreeResult, WorldIdParams, command_schemas,
};
use crate::error::{ErrorCode, ProtocolError};
use crate::sandbox::validate_scoped_path;
use crate::wire::paginate;

impl SessionManager {
    // -----------------------------------------------------------------------
    // spec.*
    // -----------------------------------------------------------------------

    pub(super) fn spec_validate(
        &self,
        p: SpecValidateParams,
    ) -> Result<SpecValidateResult, ProtocolError> {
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
                        format!(
                            "failed to load project files from `{}`: {err}",
                            root.display()
                        ),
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

    pub(super) fn spec_reload(
        &mut self,
        p: SpecReloadParams,
    ) -> Result<SpecReloadResult, ProtocolError> {
        let prev_hash = self.session(&p.world_id)?.sim.project().spec_hash.to_hex();
        let files = p.files.unwrap_or_else(default_project_files);
        let reg = blueprint_schema_registry();
        match compile_project(&files, Some(&reg)) {
            Ok(proj) => {
                let spec_hash = proj.spec_hash.to_hex();
                self.session_mut(&p.world_id)?.sim.set_project(proj);
                Ok(SpecReloadResult {
                    ok: true,
                    spec_hash,
                    diagnostics: Vec::new(),
                })
            }
            Err(rep) => Ok(SpecReloadResult {
                ok: false,
                spec_hash: prev_hash,
                diagnostics: rep.diagnostics,
            }),
        }
    }

    pub(super) fn spec_schema(
        &self,
        p: SpecSchemaParams,
    ) -> Result<SpecSchemaResult, ProtocolError> {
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

    pub(super) fn spec_guardrails(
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

    // -----------------------------------------------------------------------
    // script.*
    // -----------------------------------------------------------------------

    pub(super) fn script_list(&self, p: WorldIdParams) -> Result<ScriptListResult, ProtocolError> {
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

    pub(super) fn script_reload(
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

    pub(super) fn script_inspect(
        &self,
        p: ScriptInspectParams,
    ) -> Result<ScriptInspectResult, ProtocolError> {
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

    pub(super) fn replay_record(
        &self,
        p: ReplayRecordParams,
    ) -> Result<ReplayRecordResult, ProtocolError> {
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

    pub(super) fn replay_verify(
        &self,
        p: ReplayVerifyParams,
    ) -> Result<ReplayVerifyResult, ProtocolError> {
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

    pub(super) fn replay_inspect(
        &self,
        p: ReplayInspectParams,
    ) -> Result<ReplayInspectResult, ProtocolError> {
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
    // studio.*
    // -----------------------------------------------------------------------

    pub(super) fn studio_audit_worktree(
        &self,
        p: StudioAuditWorktreeParams,
    ) -> Result<StudioAuditWorktreeResult, ProtocolError> {
        let role = parse_studio_role(&p.role)?;
        let report = audit_worktree_changes(role, &p.changed_files);
        Ok(StudioAuditWorktreeResult {
            report: to_val(report)?,
        })
    }
}
