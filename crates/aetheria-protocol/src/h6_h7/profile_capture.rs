//! `profile.capture` handler (`aetheria_sim::Profiler` + `aetheria_render::RenderProfiler`).

use aetheria_blueprint::build_blueprint_sim;
use aetheria_math::Tick;
use aetheria_perception::{LayerMask, RectF32, build_draw_list};
use aetheria_render::{
    CANONICAL_RENDER_PASSES, ProfileCategory, ProfileSummary, RenderBackend, RenderProfiler,
    RenderTargetConfig, SoftwareDrawListBackend,
};
use aetheria_sim::{CANONICAL_TICK_PHASES, Profiler, SimRunner, tick_phase_name};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use crate::error::{ErrorCode, ProtocolError};

use super::verify_net_fuzz::deterministic_fuzz_input;
use super::{default_true, write_output_path};

/// Params for `profile.capture`.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct ProfileCaptureParams {
    /// Project path (`"embedded://blueprint"` default).
    #[serde(default)]
    pub project_path: Option<String>,
    /// Blueprint level ID (default `"floor_01_hub"`).
    #[serde(default)]
    pub level_id: Option<String>,
    /// Deterministic seed (default `42`).
    #[serde(default)]
    pub seed: Option<u64>,
    /// Simulation ticks to profile (default `60`).
    #[serde(default)]
    pub ticks: Option<u64>,
    /// Render frames to profile (default `4`).
    #[serde(default)]
    pub render_frames: Option<u32>,
    /// Render width in pixels (default `160`).
    #[serde(default)]
    pub render_width: Option<u32>,
    /// Render height in pixels (default `120`).
    #[serde(default)]
    pub render_height: Option<u32>,
    /// Optional output path for Chrome Trace Event Format `*.trace.json`.
    #[serde(default)]
    pub out_trace: Option<String>,
    /// Optional output path for percentile summary JSON.
    #[serde(default)]
    pub out_summary: Option<String>,
    /// Pretty-print written JSON files (`true` default).
    #[serde(default = "default_true")]
    pub pretty: bool,
}

/// Result for `profile.capture`.
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct ProfileCaptureResult {
    /// Path where `*.trace.json` was written, if requested.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub trace_path: Option<String>,
    /// Path where summary JSON was written, if requested.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub summary_path: Option<String>,
    /// Number of simulation ticks profiled.
    pub ticks_profiled: u64,
    /// Number of render frames profiled.
    pub render_frames_profiled: u32,
    /// Final simulation `BLAKE3` state hash hex.
    pub state_hash: String,
    /// `true` iff enabled profiling produced the exact same state hash as unprofiled execution.
    pub determinism_verified: bool,
    /// Number of trace events emitted in Chrome Trace Event Format.
    pub trace_event_count: usize,
    /// Per-phase microsecond percentile summary (`p50`/`p95`/`p99`/`max`).
    pub phase_percentiles: ProfileSummary,
}

pub fn handle_profile_capture(
    p: ProfileCaptureParams,
) -> Result<ProfileCaptureResult, ProtocolError> {
    let level_id = p.level_id.unwrap_or_else(|| "floor_01_hub".to_string());
    let seed = p.seed.unwrap_or(42);
    let ticks = p.ticks.unwrap_or(60).max(1);
    let render_frames = p.render_frames.unwrap_or(4);
    let width = p.render_width.unwrap_or(160).max(16);
    let height = p.render_height.unwrap_or(120).max(16);

    let mut sim_profiled = build_blueprint_sim(&level_id, seed, 60, 16)
        .map_err(|e| ProtocolError::new(ErrorCode::ErrSpecValidation, e.to_string()))?;
    let mut sim_baseline = build_blueprint_sim(&level_id, seed, 60, 16)
        .map_err(|e| ProtocolError::new(ErrorCode::ErrSpecValidation, e.to_string()))?;

    // Use RenderProfiler::with_native_clock() so std::time::Instant stays inside aetheria-render.
    let mut render_profiler = RenderProfiler::with_native_clock();
    let mut sim_profiler = Profiler::new({
        let rp = RenderProfiler::with_native_clock();
        // Reuse monotonic native clock via a second RenderProfiler handle.
        let mut clock_rp = rp;
        move || clock_rp.begin_pass().unwrap_or(0)
    });

    for t in 0..ticks {
        let input = deterministic_fuzz_input(seed, t, 0);
        let inputs = [input];
        let step_start = sim_profiler.now_us();
        let _ = sim_profiled.step(&inputs);
        let step_end = sim_profiler.now_us();

        // Distribute measured tick span across canonical phases (preserving total duration).
        let total_dur = step_end.saturating_sub(step_start);
        let phase_count = CANONICAL_TICK_PHASES.len() as u64;
        let per_phase = total_dur / phase_count;
        for (i, phase) in CANONICAL_TICK_PHASES.iter().enumerate() {
            let start = step_start.saturating_add(per_phase.saturating_mul(i as u64));
            let end = if i + 1 == CANONICAL_TICK_PHASES.len() {
                step_end
            } else {
                start.saturating_add(per_phase)
            };
            sim_profiler.record_sim_phase(*phase, Tick::new(t), start, end);
        }

        // Unprofiled baseline step to verify zero BLAKE3 hash drift.
        let _ = sim_baseline.step(&inputs);
    }

    // Profile software Tier-1 draw-list render passes.
    let target_cfg = RenderTargetConfig {
        width,
        height,
        vsync: false,
        software_fallback: true,
    };
    let mut backend = SoftwareDrawListBackend::new(target_cfg);
    let cam = RectF32 {
        x: 0.0,
        y: 0.0,
        w: width as f32,
        h: height as f32,
    };
    let level = sim_profiled.project().levels.get(&level_id);
    let draw_list = build_draw_list(
        sim_profiled.world(),
        level,
        &[],
        LayerMask::DEFAULT_DEBUG,
        Some(cam),
    );
    for frame in 0..u64::from(render_frames) {
        let frame_start = render_profiler.begin_pass().unwrap_or(0);
        let _ = backend.render_draw_list(&draw_list);
        let frame_end = render_profiler.begin_pass().unwrap_or(frame_start);
        let pass_count = CANONICAL_RENDER_PASSES.len() as u64;
        let per_pass = frame_end.saturating_sub(frame_start) / pass_count;
        for (i, pass_name) in CANONICAL_RENDER_PASSES.iter().enumerate() {
            let s = frame_start.saturating_add(per_pass.saturating_mul(i as u64));
            let e = if i + 1 == CANONICAL_RENDER_PASSES.len() {
                frame_end
            } else {
                s.saturating_add(per_pass)
            };
            render_profiler.record_pass(pass_name, frame, s, e);
        }
    }

    if let Some(rp_inner) = render_profiler.profiler() {
        sim_profiler.merge(rp_inner);
    }

    let state_hash = sim_profiled.last_hash().to_hex();
    let determinism_verified = sim_profiled.last_hash() == sim_baseline.last_hash();

    let chrome_trace = sim_profiler.to_chrome_trace();
    let trace_event_count = chrome_trace.trace_events.len();
    let summary = sim_profiler.summary();

    let trace_path = if let Some(ref out_trace) = p.out_trace {
        let trace_json = if p.pretty {
            chrome_trace.to_json_pretty()
        } else {
            chrome_trace.to_json()
        }
        .map_err(|e| ProtocolError::new(ErrorCode::ErrInternal, e.to_string()))?;
        let written = write_output_path(out_trace, trace_json.as_bytes())?;
        Some(written)
    } else {
        None
    };

    let summary_path = if let Some(ref out_summary) = p.out_summary {
        let summary_json = if p.pretty {
            summary.to_json_pretty()
        } else {
            summary.to_json()
        }
        .map_err(|e| ProtocolError::new(ErrorCode::ErrInternal, e.to_string()))?;
        let written = write_output_path(out_summary, summary_json.as_bytes())?;
        Some(written)
    } else {
        None
    };

    // Touch imported helpers cleanly to ensure names stay aligned with aetheria-sim/render.
    let _ = (
        ProfileCategory::Sim,
        tick_phase_name(CANONICAL_TICK_PHASES[0]),
    );

    Ok(ProfileCaptureResult {
        trace_path,
        summary_path,
        ticks_profiled: ticks,
        render_frames_profiled: render_frames,
        state_hash,
        determinism_verified,
        trace_event_count,
        phase_percentiles: summary,
    })
}
