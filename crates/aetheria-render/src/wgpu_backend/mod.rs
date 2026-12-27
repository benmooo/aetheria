//! Real `wgpu 31.0.1` Tier-2 headless, offscreen & live-surface rendering engine (ADR-0008 / ADR-0009).
//!
//! Executes the canonical 7-pass DAG using zero `unsafe` code (`bytemuck` + `pollster`):
//! 1. `scene_hdr_pass` (MRT: `HdrScene` + `EmissiveMask` + optional `Normal2D`, instanced Uber-SDF)
//! 2. `lighting_2d_pass` (analytical 2D box-SDF soft-shadow raymarching + optional normal-mapped diffuse/specular)
//! 3. `bloom_downsample_pass` (Dual-Kawase prefilter downsample `1/2`, `1/4`, `1/8`)
//! 4. `bloom_upsample_pass` (Dual-Kawase tent upsample)
//! 5. `post_tonemap_pass` (AgX / ACES Filmic / Reinhard / Linear + vignette + CA + grain)
//! 6. `particle_pass` (presentation-only particle ring buffer instances)
//! 7. `overlay_debug_pass` (crisp post-tonemap hitboxes, vectors, violations, 5×7 & MSDF glyph atlases)

mod batching;
mod device;
mod passes;
mod pipelines;
mod post_passes;
mod readback;
mod surface;
mod textures;
mod types;

pub use device::WgpuRenderBackend;
pub use surface::WgpuSurfacePresenter;
pub use types::GpuAdapterInfo;

use aetheria_perception::DrawList;

use crate::backend::{RenderBackend, SoftwareDrawListBackend};
use crate::postfx::PostFxConfig;
use crate::types::{RenderError, RenderOutput, RenderStats, RenderTargetConfig};

/// Unified Tier-2 renderer selecting hardware/Lavapipe `wgpu` with graceful CPU fallback.
pub enum Tier2Backend {
    /// Real GPU / Lavapipe / WARP `wgpu` backend.
    Wgpu(Box<WgpuRenderBackend>),
    /// Pure-CPU deterministic `tiny-skia` fallback.
    Software(SoftwareDrawListBackend),
}

impl Tier2Backend {
    /// Attempts to initialize [`WgpuRenderBackend`], falling back to [`SoftwareDrawListBackend`]
    /// if `config.software_fallback` is enabled and no GPU adapter is available.
    #[must_use]
    pub fn new_with_fallback(config: RenderTargetConfig, postfx: PostFxConfig) -> Self {
        match WgpuRenderBackend::new_headless(config) {
            Ok(mut gpu) => {
                gpu.set_postfx(postfx);
                Self::Wgpu(Box::new(gpu))
            }
            Err(_) => Self::Software(SoftwareDrawListBackend::new(config)),
        }
    }

    /// Returns a stable human-readable backend label (`"wgpu:<adapter>"` or `"cpu_tiny_skia"`).
    #[must_use]
    pub fn backend_label(&self) -> String {
        match self {
            Self::Wgpu(gpu) => format!("wgpu:{}", gpu.adapter_info().name),
            Self::Software(_) => "cpu_tiny_skia".to_string(),
        }
    }

    /// Updates post-processing settings when running on `wgpu`.
    pub fn set_postfx(&mut self, postfx: PostFxConfig) {
        if let Self::Wgpu(gpu) = self {
            gpu.set_postfx(postfx);
        }
    }

    /// Evaluates [`crate::NormalPointLight2D`] shading via `wgpu` when active or pure-Rust CPU fallback.
    #[allow(clippy::too_many_arguments)]
    pub fn evaluate_normal2d_parity_rgba(
        &self,
        width: u32,
        height: u32,
        albedo_rgba8: &[u8],
        normals_rgba8: &[u8],
        lights: &[crate::lighting2d::NormalPointLight2D],
        ambient: [f32; 3],
        shininess: f32,
    ) -> Result<Vec<u8>, RenderError> {
        match self {
            Self::Wgpu(gpu) => gpu.evaluate_normal2d_parity_rgba(
                width,
                height,
                albedo_rgba8,
                normals_rgba8,
                lights,
                ambient,
                shininess,
            ),
            Self::Software(_) => Ok(crate::lighting2d::evaluate_normal_lighting_rgba8(
                width,
                height,
                albedo_rgba8,
                normals_rgba8,
                lights,
                ambient,
                shininess,
            )),
        }
    }
}

impl RenderBackend for Tier2Backend {
    fn config(&self) -> &RenderTargetConfig {
        match self {
            Self::Wgpu(gpu) => gpu.config(),
            Self::Software(sw) => sw.config(),
        }
    }

    fn stats(&self) -> RenderStats {
        match self {
            Self::Wgpu(gpu) => gpu.stats(),
            Self::Software(sw) => sw.stats(),
        }
    }

    fn render_draw_list(&mut self, list: &DrawList) -> Result<RenderOutput, RenderError> {
        match self {
            Self::Wgpu(gpu) => gpu.render_draw_list(list),
            Self::Software(sw) => sw.render_draw_list(list),
        }
    }
}
