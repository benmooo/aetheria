//! `perceive.*` and `slice.*` command handlers on [`SessionManager`].

use std::path::Path;

use aetheria_blueprint::{BlueprintHooks, spawn_level};
use aetheria_math::{StateHash, Tick};
use aetheria_perception::{
    DigestConfig, DigestMode, LayerMask, RectF32, build_draw_list, build_semantic_digest, diff_png,
};
use aetheria_render::{RenderBackend, RenderTargetConfig, SoftwareDrawListBackend};
use aetheria_script::ScriptRegistry;
use aetheria_sim::{InputFrame, InvariantViolation, SimRunner, SimSnapshot, SimWorld};
use aetheria_spec::CompiledProject;
use aetheria_verify::{VerifyError, compare_replay_branches};
use serde_json::{Value, json};

use super::helpers::{build_replay_log, encode_base64, to_val};
use super::{SessionManager, WorldSession};
use crate::commands::{
    PerceiveDiffParams, PerceiveDiffResult, PerceiveDigestParams, PerceiveDigestResult,
    PerceiveFrameParams, PerceiveFrameResult, SliceCompareParams, SliceCompareResult,
    SliceExportParams, SliceExportResult,
};
use crate::error::{ErrorCode, ProtocolError};
use crate::sandbox::validate_scoped_path;

const DEFAULT_COUNTERFACTUAL_HORIZON_TICKS: u64 = 60;

impl SessionManager {
    // -----------------------------------------------------------------------
    // perceive.*
    // -----------------------------------------------------------------------

    pub(super) fn perceive_digest(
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

    pub(super) fn perceive_frame(
        &self,
        p: PerceiveFrameParams,
    ) -> Result<PerceiveFrameResult, ProtocolError> {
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

    pub(super) fn perceive_diff(
        &self,
        p: PerceiveDiffParams,
    ) -> Result<PerceiveDiffResult, ProtocolError> {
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

    pub(super) fn slice_export(
        &self,
        p: SliceExportParams,
    ) -> Result<SliceExportResult, ProtocolError> {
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

    pub(super) fn slice_compare(
        &self,
        p: SliceCompareParams,
    ) -> Result<SliceCompareResult, ProtocolError> {
        let has_pair = p.world_id_a.is_some() || p.world_id_b.is_some();
        if has_pair {
            if p.world_id.is_some() {
                return Err(ProtocolError::invalid_params(
                    "Specify either (`world_id_a`, `world_id_b`) or counterfactual `world_id`, not both",
                ));
            }
            let (Some(world_id_a), Some(world_id_b)) = (p.world_id_a, p.world_id_b) else {
                return Err(ProtocolError::invalid_params(
                    "Both `world_id_a` and `world_id_b` are required for two-session slice.compare",
                ));
            };
            return self.slice_compare_sessions(&world_id_a, &world_id_b);
        }

        if let Some(ref world_id) = p.world_id {
            return self.slice_compare_counterfactual(world_id, &p);
        }

        Err(ProtocolError::invalid_params(
            "slice.compare requires either (`world_id_a`, `world_id_b`) or counterfactual `world_id`",
        ))
    }

    fn slice_compare_sessions(
        &self,
        world_id_a: &str,
        world_id_b: &str,
    ) -> Result<SliceCompareResult, ProtocolError> {
        let sa = self.session(world_id_a)?;
        let sb = self.session(world_id_b)?;
        let fa = self.perceive_frame(PerceiveFrameParams {
            world_id: world_id_a.to_string(),
            width: 160,
            height: 120,
            layer_mask: None,
            include_png_base64: false,
            backend: None,
            postfx_preset: None,
        })?;
        let fb = self.perceive_frame(PerceiveFrameParams {
            world_id: world_id_b.to_string(),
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
            branch_report: None,
        })
    }

    fn slice_compare_counterfactual(
        &self,
        world_id: &str,
        p: &SliceCompareParams,
    ) -> Result<SliceCompareResult, ProtocolError> {
        let s = self.session(world_id)?;
        let current_tick = s.sim.tick().as_u64();
        let fork_tick = p.fork_tick.unwrap_or(current_tick);
        let fork_snap = resolve_fork_snapshot(s, fork_tick)?;

        let horizon_ticks = p
            .horizon_ticks
            .unwrap_or(DEFAULT_COUNTERFACTUAL_HORIZON_TICKS);
        let baseline_inputs = p.baseline_inputs.as_deref().unwrap_or(&[]);
        let branch_inputs = p.branch_inputs.as_deref().unwrap_or(&[]);

        let project = s.sim.project().clone();
        let level_id = s.level_id.clone();
        let seed = s.seed;
        let checkpoint_every = s.sim.ring_buffer().checkpoint_every();
        let max_retained = s.sim.ring_buffer().max_retained();

        let make_runner = || {
            spawn_restored_sim(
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
            baseline_inputs,
            branch_inputs,
            horizon_ticks,
        )
        .map_err(verify_err_to_protocol)?;

        let (base_end, base_violations) =
            run_branch_to_end(&make_runner, baseline_inputs, horizon_ticks)?;
        let (branch_end, branch_violations) =
            run_branch_to_end(&make_runner, branch_inputs, horizon_ticks)?;
        let png_hash_a = render_sim_png_hash(&base_end, &level_id, &base_violations)?;
        let png_hash_b = render_sim_png_hash(&branch_end, &level_id, &branch_violations)?;

        let mut metric_map = serde_json::Map::new();
        metric_map.insert("tick_a".to_string(), json!(report.end_tick));
        metric_map.insert("tick_b".to_string(), json!(report.end_tick));
        metric_map.insert(
            "entity_count_a".to_string(),
            json!(report.baseline_entity_count),
        );
        metric_map.insert(
            "entity_count_b".to_string(),
            json!(report.branch_entity_count),
        );
        metric_map.insert("hash_equal".to_string(), json!(!report.diverged));
        metric_map.insert("fork_tick".to_string(), json!(report.fork_tick));
        metric_map.insert("end_tick".to_string(), json!(report.end_tick));
        metric_map.insert("ticks_compared".to_string(), json!(report.ticks_compared));
        metric_map.insert("diverged".to_string(), json!(report.diverged));
        metric_map.insert(
            "first_divergence_tick".to_string(),
            json!(report.first_divergence_tick),
        );
        metric_map.insert(
            "entity_count_delta".to_string(),
            json!(report.entity_count_delta),
        );
        metric_map.insert(
            "event_count_delta".to_string(),
            json!(report.event_count_delta),
        );
        for (k, v) in &report.metric_deltas {
            metric_map.insert(k.clone(), json!(v));
        }

        Ok(SliceCompareResult {
            metric_deltas: Value::Object(metric_map),
            png_hash_a,
            png_hash_b,
            branch_report: Some(report),
        })
    }
}

pub(super) fn resolve_fork_snapshot(
    session: &WorldSession,
    fork_tick: u64,
) -> Result<SimSnapshot, ProtocolError> {
    let current_tick = session.sim.tick().as_u64();
    if fork_tick > current_tick {
        return Err(ProtocolError::invalid_params(format!(
            "fork_tick {fork_tick} exceeds current world tick {current_tick}"
        )));
    }
    let target = Tick::new(fork_tick);
    if fork_tick == current_tick {
        return session.sim.capture_snapshot().map_err(ProtocolError::from);
    }
    if let Some(snap) = session.sim.snapshot_at(target) {
        return Ok(snap.clone());
    }
    if let Some(snap) = session.prev_snapshot.as_ref().filter(|s| s.tick == target) {
        return Ok(snap.clone());
    }

    let nearest = session.sim.ring_buffer().nearest_at_or_before(target)?;
    let mut sim = spawn_restored_sim(
        session.sim.project(),
        &session.level_id,
        session.seed,
        session.sim.ring_buffer().checkpoint_every(),
        session.sim.ring_buffer().max_retained(),
        nearest,
    )
    .map_err(verify_err_to_protocol)?;

    let use_sim_script =
        session.recorded_inputs.frames.is_empty() && !session.sim.input_script().frames.is_empty();
    while sim.tick() < target {
        let t = sim.tick();
        let frames = if use_sim_script {
            session.sim.input_script().frames_at(t)
        } else {
            session.recorded_inputs.frames_at(t)
        };
        sim.step(&frames);
    }

    sim.capture_snapshot().map_err(ProtocolError::from)
}

pub(super) fn spawn_restored_sim(
    project: &CompiledProject,
    level_id: &str,
    seed: u64,
    checkpoint_every: u64,
    max_retained: usize,
    snapshot: &SimSnapshot,
) -> Result<SimWorld, VerifyError> {
    let (world, physics, state) = spawn_level(project, level_id, seed)
        .map_err(|e| VerifyError::InvalidArgs(e.to_string()))?;
    let mut sim = SimWorld::new(
        project.clone(),
        world,
        physics,
        ScriptRegistry::new(),
        checkpoint_every.max(1),
        max_retained.max(1),
    )
    .with_hooks(Box::new(BlueprintHooks::new(state)));
    sim.restore_snapshot(snapshot)
        .map_err(|e| VerifyError::InvalidArgs(e.to_string()))?;
    Ok(sim)
}

fn run_branch_to_end<F>(
    make_runner: &F,
    inputs: &[InputFrame],
    horizon_ticks: u64,
) -> Result<(SimWorld, Vec<InvariantViolation>), ProtocolError>
where
    F: Fn() -> Result<SimWorld, VerifyError>,
{
    let mut sim = make_runner().map_err(verify_err_to_protocol)?;
    let mut last_violations = Vec::new();
    for offset in 0..horizon_ticks {
        let idx = usize::try_from(offset).map_err(|_| {
            ProtocolError::invalid_params(format!(
                "horizon_ticks {horizon_ticks} exceeds platform usize"
            ))
        })?;
        let slice = inputs.get(idx).map_or(&[][..], std::slice::from_ref);
        let step = sim.step(slice);
        last_violations = step.violations;
    }
    Ok((sim, last_violations))
}

fn render_sim_png_hash(
    sim: &SimWorld,
    level_id: &str,
    violations: &[InvariantViolation],
) -> Result<String, ProtocolError> {
    let level = sim.project().levels.get(level_id);
    let viewport = level.map(|lvl| RectF32 {
        x: 0.0,
        y: 0.0,
        w: (lvl.width * lvl.tile_size) as f32,
        h: (lvl.height * lvl.tile_size) as f32,
    });
    let draw_list = build_draw_list(
        sim.world(),
        level,
        violations,
        LayerMask::DEFAULT_DEBUG,
        viewport,
    );
    let cfg = RenderTargetConfig {
        width: 160,
        height: 120,
        vsync: false,
        software_fallback: true,
    };
    let mut backend = SoftwareDrawListBackend::new(cfg);
    let out = backend
        .render_draw_list(&draw_list)
        .map_err(|e| ProtocolError::new(ErrorCode::ErrInternal, e.to_string()))?;
    let png = out.png_bytes.unwrap_or_default();
    Ok(StateHash::from_bytes(*blake3::hash(&png).as_bytes()).to_hex())
}

fn verify_err_to_protocol(err: VerifyError) -> ProtocolError {
    let code = match err {
        VerifyError::InvalidArgs(_) => ErrorCode::ErrInvalidParams,
        VerifyError::SolverLimit(_) => ErrorCode::ErrSolverLimit,
        VerifyError::PlaytestFailed(_) | VerifyError::Json(_) => ErrorCode::ErrInternal,
    };
    ProtocolError::new(code, err.to_string())
}

#[cfg(test)]
mod tests {
    use serde_json::{Value, json};

    use crate::capability::CapabilitySet;
    use crate::error::ErrorCode;
    use crate::session::SessionManager;
    use crate::wire::JsonRpcRequest;

    fn call(mgr: &mut SessionManager, method: &str, params: Value) -> Result<Value, ErrorCode> {
        let resp = mgr.dispatch(
            &JsonRpcRequest::new(json!(1), method, params),
            &CapabilitySet::all(),
        );
        resp.error
            .map_or_else(|| Ok(resp.result.unwrap()), |e| Err(e.data.code))
    }

    fn load_hub(mgr: &mut SessionManager, seed: u64, max_retained: usize) -> String {
        let p = json!({ "level_id": "floor_01_hub", "seed": seed, "checkpoint_every": 5, "max_retained": max_retained });
        call(mgr, "world.load", p).unwrap()["world_id"]
            .as_str()
            .unwrap()
            .to_string()
    }

    #[test]
    fn slice_compare_classic_and_counterfactual_branches() {
        let mut mgr = SessionManager::new();
        let (wa, wb) = (load_hub(&mut mgr, 42, 8), load_hub(&mut mgr, 42, 8));

        // 1. Classic two-session slice.compare omits branch_report and compares identical worlds.
        let classic = call(
            &mut mgr,
            "slice.compare",
            json!({ "world_id_a": wa, "world_id_b": wb }),
        )
        .unwrap();
        assert!(classic.get("branch_report").is_none());
        assert_eq!(classic["metric_deltas"]["hash_equal"], true);
        assert_eq!(classic["png_hash_a"], classic["png_hash_b"]);
        assert_eq!(classic["png_hash_a"].as_str().unwrap().len(), 64);

        // Advance world A past checkpoint 10 to tick 12 (with non-zero input at ticks 0..12).
        let move_east = json!([{ "player_id": 0, "move_x": 1, "move_y": 0, "aim_x": 32767, "aim_y": 0, "buttons": 1 }]);
        call(
            &mut mgr,
            "world.step",
            json!({ "world_id": wa, "ticks": 12, "inputs": move_east }),
        )
        .unwrap();

        // 2. Counterfactual at intermediate fork_tick=7 with diverging branch_inputs.
        let fire_west = json!([{ "player_id": 0, "move_x": -1, "move_y": 0, "aim_x": -32767, "aim_y": 0, "buttons": 4 }]);
        let cf_params = json!({ "world_id": wa, "fork_tick": 7, "horizon_ticks": 15, "baseline_inputs": move_east, "branch_inputs": fire_west });
        let cf = call(&mut mgr, "slice.compare", cf_params).unwrap();
        let rep = &cf["branch_report"];
        assert_eq!(rep["fork_tick"], 7);
        assert_eq!(rep["end_tick"], 22);
        assert_eq!(rep["ticks_compared"], 15);
        assert_eq!(rep["diverged"], true);
        assert_eq!(rep["first_divergence_tick"], 8);
        assert_ne!(rep["baseline_final_hash"], rep["branch_final_hash"]);
        assert_ne!(cf["png_hash_a"], cf["png_hash_b"]);
        assert_eq!(cf["metric_deltas"]["diverged"], true);

        // 3. Counterfactual with identical inputs at default current tick (12) does not diverge.
        let same_params = json!({ "world_id": wa, "horizon_ticks": 10, "baseline_inputs": move_east, "branch_inputs": move_east });
        let same = call(&mut mgr, "slice.compare", same_params).unwrap();
        assert_eq!(same["branch_report"]["fork_tick"], 12);
        assert_eq!(same["branch_report"]["diverged"], false);
        assert!(same["branch_report"]["first_divergence_tick"].is_null());
        assert_eq!(same["png_hash_a"], same["png_hash_b"]);

        // 4. Error handling: fork_tick > current_tick, invalid mode combos, and evicted checkpoint.
        for bad in [
            json!({ "world_id": wa, "fork_tick": 99 }),
            json!({ "world_id_a": wa }),
            json!({ "world_id_a": wa, "world_id_b": wb, "world_id": wa }),
            json!({}),
        ] {
            assert_eq!(
                call(&mut mgr, "slice.compare", bad),
                Err(ErrorCode::ErrInvalidParams)
            );
        }

        let w_ev = load_hub(&mut mgr, 1, 2);
        call(
            &mut mgr,
            "world.step",
            json!({ "world_id": w_ev, "ticks": 20 }),
        )
        .unwrap();
        assert_eq!(
            call(
                &mut mgr,
                "slice.compare",
                json!({ "world_id": w_ev, "fork_tick": 2 })
            ),
            Err(ErrorCode::ErrCheckpointEvicted)
        );
    }
}
