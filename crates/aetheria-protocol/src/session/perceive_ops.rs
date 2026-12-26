//! `perceive.*` and `slice.*` command handlers on [`SessionManager`].

use std::path::Path;

use aetheria_math::StateHash;
use aetheria_perception::{
    DigestConfig, DigestMode, LayerMask, RectF32, build_draw_list, build_semantic_digest, diff_png,
};
use aetheria_render::{RenderBackend, RenderTargetConfig, SoftwareDrawListBackend};
use aetheria_sim::SimRunner;
use serde_json::json;

use super::SessionManager;
use super::helpers::{build_replay_log, encode_base64, to_val};
use crate::commands::{
    PerceiveDiffParams, PerceiveDiffResult, PerceiveDigestParams, PerceiveDigestResult,
    PerceiveFrameParams, PerceiveFrameResult, SliceCompareParams, SliceCompareResult,
    SliceExportParams, SliceExportResult,
};
use crate::error::{ErrorCode, ProtocolError};
use crate::sandbox::validate_scoped_path;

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
}
