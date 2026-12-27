//! Tier-2 `wgpu` 2D rendering engine (7-pass Render Graph DAG with optional `Normal2D`
//! MRT G-buffer, instanced Uber-SDF + MSDF glyphs, analytical 2D SDF soft shadows,
//! Dual-Kawase bloom, AgX tonemapping, GPU 5×7 bitmap font atlas, external PNG atlas
//! loader, presentation-only particle ring buffer, and `SurfacePresenter`/`FrameClock`),
//! snapshot interpolation, downstream `PresentationCue` consumer, and zero-GPU
//! `SoftwareDrawListBackend`.
//!
//! Strictly read-only over immutable [`aetheria_perception::DrawList`] IR — zero
//! simulation write-back paths exist in this crate (ADR-0005 §6, ADR-0008, ADR-0009).

mod anim;
mod atlas;
mod atlas_packer;
mod backend;
mod batch;
mod camera;
mod grading;
mod graph;
mod interpolate;
mod lighting2d;
mod material_registry;
mod parallax;
mod particles;
mod postfx;
mod presentation;
mod presenter;
mod profile;
mod scene;
mod skeleton;
mod skeleton_blend;
mod skeleton_clip;
mod sort_batch;
mod tilemap;
mod tracks;
mod types;
mod vfx;
#[cfg(feature = "wgpu-backend")]
mod wgpu_backend;

pub use anim::{
    AnimCondition, AnimEvent, AnimParam, AnimStateDef, AnimStateMachine, AnimTransition, EaseCurve,
    FrameEventHook, Tween,
};
pub use atlas::{
    LoadedTexture, SpriteFrameEval, decode_png_to_rgba, eval_clip_uv_at_tick, eval_sprite_frame_uv,
    load_atlas_from_manifest, load_png_atlas_verified, slice_sprite_sheet_atlas,
};
pub use atlas_packer::{
    ATLAS_LAYOUT_HASH_DOMAIN, AtlasItem, AtlasPackError, AtlasPage, AtlasRect,
    DEFAULT_ATLAS_EXTRUSION, DEFAULT_ATLAS_MAX_PAGE_SIZE, DEFAULT_ATLAS_PADDING, SpriteAtlasPacker,
};
pub use backend::{RenderBackend, SoftwareDrawListBackend};
pub use batch::{GpuPrimitiveInstance, PrimitiveKind, rgba8_to_f32};
pub use camera::{Camera2D, CameraRailBounds, CameraRig, GpuCameraUniform, ProjectionMode};
pub use grading::{ColorGradingConfig, ScreenTransition, ScreenTransitionKind};
pub use graph::{
    CompiledGraph, PassNode, RenderGraphBuilder, ResourceId, TextureDesc, TextureFormatHint,
    TransientTextureSpec, build_canonical_render_graph,
};
pub use interpolate::interpolate_draw_lists;
pub use lighting2d::{
    DEFAULT_NORMAL2D_SHININESS, GpuNormalPointLight2D, MAX_NORMAL2D_LIGHTS, NORMAL2D_PARITY_WGSL,
    NormalLightEval, NormalPointLight2D, decode_normal_rgba8, encode_normal_rgba8,
    evaluate_normal_lighting, evaluate_normal_lighting_rgba8, evaluate_normal_point_light,
    normalize_normal3,
};
pub use material_registry::{
    MATERIAL_REGISTRY_HASH_DOMAIN, MaterialRegistry, MaterialRegistryError, PackedUniformBlock,
    PackedUniformField, RegisteredMaterial, ShaderUniformBinding, blend_mode_for,
};
pub use parallax::{ParallaxLayer, ParallaxStack};
pub use particles::{DEFAULT_PARTICLE_CAPACITY, Particle, ParticleRingBuffer};
pub use postfx::{BloomConfig, PostFxConfig, TonemapOperator};
pub use presentation::{ActiveParticle, CueEvent, PresentationState};
pub use presenter::{
    DEFAULT_MAX_CATCHUP_TICKS, DEFAULT_TICK_HZ, FrameClock, PresentStats, SurfacePresenter,
};
pub use profile::{
    CANONICAL_RENDER_PASSES, CANONICAL_TICK_PHASES, ChromeTrace, ChromeTraceEvent,
    DEFAULT_TRACE_PID, PhasePercentiles, ProfileCategory, ProfileCounter, ProfileSpan,
    ProfileSummary, Profiler, RenderProfiler, percentile_sorted_us, tick_phase_name,
};
pub use scene::{
    AtlasRegion, FONT_ATLAS_HEIGHT, FONT_ATLAS_WIDTH, GpuLight2D, GpuOccluder2D, LightingConfig,
    RenderScene, SceneLight2D, ShadowOccluder2D, SpriteAtlas,
};
pub use skeleton::{
    Bone2D, EvaluatedBone, Skeleton2D, SkeletonError, SkeletonPose, TwoBoneIk2D,
    evaluate_skeleton_2d,
};
pub use skeleton_blend::{SkeletonBlendEntry, SkeletonBlendTree, blend_skeleton_poses};
pub use skeleton_clip::{
    BoneKeyframe2D, BoneTrack2D, SkeletonClip2D, lerp_angle_shortest, wrap_angle,
};
pub use sort_batch::{
    BatchSortReport, DrawBatch, RenderSortKey, SortableDrawItem, sort_and_batch_draws,
};
pub use tilemap::{
    TileBatch, TileCell, TileChunk, TilemapBatcher, cull_tile_chunks, cull_tile_chunks_for_camera,
};
pub use tracks::{AnimationTrack, Keyframe, TimelinePlayer, TrackInterp};
pub use types::{
    BLEND_MODE_MASK, BLEND_MODE_SHIFT, BlendMode, EFFECT_FLAG_HIT_FLASH,
    EFFECT_FLAG_NOISE_DISSOLVE, EFFECT_FLAG_PIXEL_OUTLINE, EFFECT_FLAG_RIM_LIGHT,
    EFFECT_FLAG_WATER_RIPPLE, GpuBackendKind, MaterialEffect, OUTLINE_PX_MASK, OUTLINE_PX_SHIFT,
    RenderError, RenderOutput, RenderStats, RenderTargetConfig, SoftwareRasterizerHint, WgpuConfig,
};
pub use vfx::{RibbonQuad, TrailEmitter, TrailPoint, TrailStyle};
#[cfg(feature = "wgpu-backend")]
pub use wgpu_backend::{GpuAdapterInfo, Tier2Backend, WgpuRenderBackend, WgpuSurfacePresenter};

/// Returns this crate's canonical workspace name.
pub const fn crate_name() -> &'static str {
    "aetheria-render"
}
