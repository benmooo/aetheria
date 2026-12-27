//! In-memory multi-world [`SessionManager`] and JSON-RPC 2.0 dispatch backed directly
//! by `aetheria-blueprint`, `aetheria-sim`, `aetheria-perception`, `aetheria-verify`,
//! and `aetheria-render`.

mod audio_ui_ops;
mod auto_repair_ops;
mod batch_trace_ops;
mod graph_ops;
mod helpers;
mod pcg_ops;
mod perceive_ops;
mod qa_audit_ops;
mod root_cause_ops;
mod scene_patch_ops;
mod sim_ops;
mod spec_diff_query_ops;
mod spec_ops;
mod ui_inspect_ops;
mod ui_inspect_widgets;
mod verify_ops;

use std::collections::BTreeMap;
use std::path::PathBuf;

use aetheria_ecs::SceneHierarchy;
use aetheria_sim::{
    InputScript, InvariantViolation, ReplayCheckpoint, SimEvent, SimSnapshot, SimWorld,
};
use serde_json::Value;

use crate::capability::CapabilitySet;
use crate::commands::lookup_command;
use crate::error::ProtocolError;
use crate::wire::{JsonRpcRequest, JsonRpcResponse};

pub(crate) use helpers::decode_base64;
use helpers::{parse_params, to_val};

/// Canonical URI selecting the built-in embedded blueprint project.
pub const EMBEDDED_BLUEPRINT_URI: &str = "embedded://blueprint";

pub(super) struct WorldSession {
    pub(super) world_id: String,
    pub(super) level_id: String,
    pub(super) seed: u64,
    pub(super) project_root: Option<PathBuf>,
    pub(super) sim: SimWorld,
    pub(super) recorded_inputs: InputScript,
    pub(super) recorded_checkpoints: Vec<ReplayCheckpoint>,
    pub(super) last_events: Vec<SimEvent>,
    pub(super) last_violations: Vec<InvariantViolation>,
    pub(super) prev_snapshot: Option<SimSnapshot>,
    pub(super) scene_hierarchy: SceneHierarchy,
}

/// Multi-world deterministic session host (`ADR-0004` §2).
pub struct SessionManager {
    pub(super) next_world_seq: u64,
    pub(super) sessions: BTreeMap<String, WorldSession>,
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

    /// Returns the sorted list of currently loaded world session identifiers.
    #[must_use]
    pub fn world_ids(&self) -> Vec<String> {
        self.sessions.keys().cloned().collect()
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
        match self.dispatch_inner(meta.name, req.params.clone(), caps) {
            Ok(val) => JsonRpcResponse::ok(req.id.clone(), val),
            Err(err) => JsonRpcResponse::err(req.id.clone(), err),
        }
    }

    pub(super) fn dispatch_inner(
        &mut self,
        method: &str,
        params: Value,
        caps: &CapabilitySet,
    ) -> Result<Value, ProtocolError> {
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
            "world.trace" => to_val(self.world_trace(parse_params(params)?)?),
            "world.batch" => to_val(self.world_batch(parse_params(params)?, caps)?),
            "world.query_filtered" => to_val(self.world_query_filtered(parse_params(params)?)?),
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
            "spec.diff" => to_val(self.spec_diff(parse_params(params)?)?),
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
            "verify.bisect" => to_val(self.verify_bisect(parse_params(params)?)?),
            "verify.branch_compare" => to_val(self.verify_branch_compare(parse_params(params)?)?),
            "verify.auto_repair" => to_val(self.verify_auto_repair(parse_params(params)?)?),
            // pcg.*
            "pcg.generate" => to_val(self.pcg_generate(parse_params(params)?)?),
            // scene.*
            "scene.patch" => to_val(self.scene_patch(parse_params(params)?)?),
            // perceive.*
            "perceive.digest" => to_val(self.perceive_digest(parse_params(params)?)?),
            "perceive.frame" => to_val(self.perceive_frame(parse_params(params)?)?),
            "perceive.diff" => to_val(self.perceive_diff(parse_params(params)?)?),
            "perceive.graph" => to_val(self.perceive_graph(parse_params(params)?)?),
            // slice.*
            "slice.export" => to_val(self.slice_export(parse_params(params)?)?),
            "slice.compare" => to_val(self.slice_compare(parse_params(params)?)?),
            // studio.*
            "studio.audit_worktree" => to_val(self.studio_audit_worktree(parse_params(params)?)?),
            // audio.*
            "audio.inspect" => to_val(self.audio_inspect(parse_params(params)?)?),
            // ui.*
            "ui.validate" => to_val(self.ui_validate(parse_params(params)?)?),
            "ui.inspect" => to_val(self.ui_inspect(parse_params(params)?)?),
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
            // qa.*
            "qa.audit" => to_val(self.qa_audit(parse_params(params)?)?),
            _ => Err(ProtocolError::invalid_params(format!(
                "Unhandled command `{method}`"
            ))),
        }
    }

    pub(super) fn session(&self, world_id: &str) -> Result<&WorldSession, ProtocolError> {
        self.sessions
            .get(world_id)
            .ok_or_else(|| ProtocolError::unknown_world(world_id))
    }

    pub(super) fn session_mut(
        &mut self,
        world_id: &str,
    ) -> Result<&mut WorldSession, ProtocolError> {
        self.sessions
            .get_mut(world_id)
            .ok_or_else(|| ProtocolError::unknown_world(world_id))
    }
}
