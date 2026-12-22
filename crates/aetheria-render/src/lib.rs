//! Tier-2 `wgpu` 2D rendering engine (6-pass Render Graph DAG, instanced Uber-SDF,
//! analytical 2D SDF soft shadows, Dual-Kawase bloom, AgX tonemapping, GPU 5×7
//! bitmap font atlas), snapshot interpolation, downstream `PresentationCue`
//! consumer, and zero-GPU `SoftwareDrawListBackend`.
//!
//! Strictly read-only over immutable [`aetheria_perception::DrawList`] IR — zero
//! simulation write-back paths exist in this crate (ADR-0005 §6, ADR-0008).

mod backend;
mod batch;
mod camera;
mod graph;
mod interpolate;
mod postfx;
mod presentation;
mod scene;
mod types;
#[cfg(feature = "wgpu-backend")]
mod wgpu_backend;

pub use backend::{RenderBackend, SoftwareDrawListBackend};
pub use batch::{GpuPrimitiveInstance, PrimitiveKind, rgba8_to_f32};
pub use camera::{Camera2D, GpuCameraUniform, ProjectionMode};
pub use graph::{
    CompiledGraph, PassNode, RenderGraphBuilder, ResourceId, TextureDesc, TextureFormatHint,
    TransientTextureSpec, build_canonical_render_graph,
};
pub use interpolate::interpolate_draw_lists;
pub use postfx::{BloomConfig, PostFxConfig, TonemapOperator};
pub use presentation::{ActiveParticle, CueEvent, PresentationState};
pub use scene::{
    AtlasRegion, FONT_ATLAS_HEIGHT, FONT_ATLAS_WIDTH, GpuLight2D, GpuOccluder2D, LightingConfig,
    RenderScene, SceneLight2D, ShadowOccluder2D, SpriteAtlas,
};
pub use types::{
    GpuBackendKind, RenderError, RenderOutput, RenderStats, RenderTargetConfig,
    SoftwareRasterizerHint, WgpuConfig,
};
#[cfg(feature = "wgpu-backend")]
pub use wgpu_backend::{GpuAdapterInfo, Tier2Backend, WgpuRenderBackend};

/// Returns this crate's canonical workspace name.
pub const fn crate_name() -> &'static str {
    "aetheria-render"
}
