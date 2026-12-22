//! Live presentation contract: [`FrameClock`] fixed-timestep accumulator and
//! [`SurfacePresenter`] trait (ADR-0009 §2.1–§2.2).
//!
//! Keeps zero `winit` dependency and stays `wasm32-unknown-unknown`-clean with default features.
//! Optional `wgpu::Surface` presentation lives behind `#[cfg(feature = "wgpu-backend")]`
//! in `wgpu_backend.rs` as `WgpuSurfacePresenter`.

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use crate::postfx::PostFxConfig;
use crate::scene::RenderScene;
use crate::types::RenderError;

/// Canonical fixed simulation tick rate in Hz.
pub const DEFAULT_TICK_HZ: u32 = 60;

/// Default maximum simulation ticks executed per rendered frame to prevent spiral of death.
pub const DEFAULT_MAX_CATCHUP_TICKS: u32 = 4;

/// Fixed-timestep frame accumulator strictly downstream of `aetheria-sim` (ADR-0009 §2.2).
///
/// Wall-clock `frame_dt_ns` lives only inside the presentation shell (`aetheria-player`
/// or browser loop) and never enters deterministic simulation state.
#[derive(Copy, Clone, Debug, Eq, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct FrameClock {
    /// Fixed duration of one simulation tick in nanoseconds.
    pub tick_dt_ns: u64,
    /// Unconsumed elapsed frame time carried into the next tick.
    pub accumulator_ns: u64,
    /// Hard cap on ticks stepped per rendered frame (default: `4`).
    pub max_catchup_ticks: u32,
}

impl Default for FrameClock {
    fn default() -> Self {
        Self::new(DEFAULT_TICK_HZ)
    }
}

impl FrameClock {
    /// Creates a new [`FrameClock`] targeting `tick_hz` simulation ticks per second.
    #[must_use]
    pub const fn new(tick_hz: u32) -> Self {
        let hz = if tick_hz == 0 { 1 } else { tick_hz };
        let tick_dt_ns = 1_000_000_000u64 / (hz as u64);
        Self {
            tick_dt_ns,
            accumulator_ns: 0,
            max_catchup_ticks: DEFAULT_MAX_CATCHUP_TICKS,
        }
    }

    /// Overrides the maximum catch-up ticks allowed per frame (clamped to `>= 1`).
    #[must_use]
    pub const fn with_max_catchup_ticks(mut self, max_catchup_ticks: u32) -> Self {
        self.max_catchup_ticks = if max_catchup_ticks == 0 {
            1
        } else {
            max_catchup_ticks
        };
        self
    }

    /// Advances the accumulator by `frame_dt_ns` nanoseconds and returns
    /// `(ticks_to_step, interpolation_alpha)` where `interpolation_alpha ∈ [0.0, 1.0)`.
    pub fn advance(&mut self, frame_dt_ns: u64) -> (u32, f32) {
        let step = self.tick_dt_ns.max(1);
        self.accumulator_ns = self.accumulator_ns.saturating_add(frame_dt_ns);

        let mut ticks = 0u32;
        while self.accumulator_ns >= step && ticks < self.max_catchup_ticks {
            self.accumulator_ns -= step;
            ticks += 1;
        }

        // Prevent spiral of death if frame delta exceeded max_catchup_ticks worth of time.
        if self.accumulator_ns >= step {
            self.accumulator_ns = step.saturating_sub(1);
        }

        let alpha = ((self.accumulator_ns as f64) / (step as f64)).clamp(0.0, 1.0) as f32;
        (ticks, alpha)
    }

    /// Resets unconsumed accumulated time to zero.
    pub fn reset(&mut self) {
        self.accumulator_ns = 0;
    }
}

/// Counters reported after presenting a single frame.
#[derive(Copy, Clone, Debug, Default, Eq, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct PresentStats {
    /// Presented surface width in pixels.
    pub width: u32,
    /// Presented surface height in pixels.
    pub height: u32,
    /// Zero-based monotonically incremented presentation frame counter.
    pub frame_index: u64,
    /// Number of primitives drawn (scene + particles + overlay).
    pub primitives: u64,
    /// Logical GPU/software draw calls issued.
    pub draw_calls: u64,
}

/// Read-only live surface presenter consuming immutable [`RenderScene`] snapshots.
///
/// Zero `winit` dependency: native shells construct a `wgpu::Surface` and wrap it in
/// `WgpuSurfacePresenter` (behind `wgpu-backend`), while headless CI/browser fallback
/// layers implement the same contract.
pub trait SurfacePresenter {
    /// Returns the active surface size `(width, height)` in pixels.
    fn size(&self) -> (u32, u32);

    /// Returns a stable human-readable backend label (e.g., `"wgpu:Apple M4"`).
    fn backend_label(&self) -> &str;

    /// Reconfigures presentation targets for a resized surface.
    fn resize(&mut self, width: u32, height: u32) -> Result<(), RenderError>;

    /// Updates active post-processing configuration and recompiles the render graph DAG.
    fn set_postfx(&mut self, postfx: PostFxConfig);

    /// Renders and presents an immutable [`RenderScene`] frame.
    fn present_scene(&mut self, scene: &RenderScene) -> Result<PresentStats, RenderError>;
}
