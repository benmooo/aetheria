//! `WgpuRenderBackend` device initialization, configuration accessors, and `RenderBackend` impl.

use aetheria_perception::DrawList;

use super::pipelines::GpuPipelines;
use super::readback::{encode_rgba_png, readback_ldr_to_rgba};
use super::textures::{TargetSet, upload_1x1_texture, upload_rgba_texture};
use super::types::{GpuAdapterInfo, NEUTRAL_NORMAL_RGBA8};
use crate::backend::RenderBackend;
use crate::camera::GpuCameraUniform;
use crate::graph::{CompiledGraph, build_canonical_render_graph};
use crate::postfx::PostFxConfig;
use crate::profile::{Profiler, RenderProfiler};
use crate::scene::{LightingConfig, RenderScene, SpriteAtlas};
use crate::types::{RenderError, RenderOutput, RenderStats, RenderTargetConfig};

/// Real Tier-2 `wgpu` rendering backend implementing the canonical 7-pass HDR DAG.
pub struct WgpuRenderBackend {
    pub(super) config: RenderTargetConfig,
    pub(super) postfx: PostFxConfig,
    pub(super) lighting_override: Option<LightingConfig>,
    pub(super) adapter_info: GpuAdapterInfo,
    pub(super) device: wgpu::Device,
    pub(super) queue: wgpu::Queue,
    pub(super) sampler_linear: wgpu::Sampler,
    pub(super) sampler_nearest: wgpu::Sampler,
    pub(super) font_atlas_view: wgpu::TextureView,
    pub(super) scene_atlas_view: Option<wgpu::TextureView>,
    pub(super) flat_normal_view: wgpu::TextureView,
    pub(super) custom_normal_atlas_view: Option<wgpu::TextureView>,
    pub(super) msdf_atlas_view: wgpu::TextureView,
    pub(super) pipelines: GpuPipelines,
    pub(super) cam_buf: wgpu::Buffer,
    pub(super) targets: TargetSet,
    pub(super) graph: CompiledGraph,
    pub(super) stats: RenderStats,
    pub(super) profiler: RenderProfiler,
}

impl WgpuRenderBackend {
    /// Initializes a headless offscreen `wgpu` backend (Metal / Vulkan / Lavapipe / DX12).
    pub fn new_headless(config: RenderTargetConfig) -> Result<Self, RenderError> {
        if config.width == 0 || config.height == 0 {
            return Err(RenderError::InvalidDimensions {
                width: config.width,
                height: config.height,
            });
        }
        let instance =
            wgpu::Instance::new(wgpu::InstanceDescriptor::new_without_display_handle_from_env());
        let adapter = pollster::block_on(instance.request_adapter(&wgpu::RequestAdapterOptions {
            power_preference: wgpu::PowerPreference::HighPerformance,
            compatible_surface: None,
            force_fallback_adapter: false,
            apply_limit_buckets: false,
        }))
        .map_err(|_| RenderError::NoAdapter)?;

        Self::init_from_adapter(adapter, config)
    }

    pub(super) fn init_from_adapter(
        adapter: wgpu::Adapter,
        config: RenderTargetConfig,
    ) -> Result<Self, RenderError> {
        let info = adapter.get_info();
        let adapter_info = GpuAdapterInfo {
            name: info.name,
            backend: format!("{:?}", info.backend),
            device_type: format!("{:?}", info.device_type),
            driver: info.driver,
        };

        let (device, queue) = pollster::block_on(adapter.request_device(&wgpu::DeviceDescriptor {
            label: Some("aetheria_render_device"),
            required_features: wgpu::Features::empty(),
            required_limits: wgpu::Limits::default(),
            default_queue: wgpu::QueueDescriptor::default(),
            experimental_features: wgpu::ExperimentalFeatures::disabled(),
            memory_hints: wgpu::MemoryHints::Performance,
            trace: wgpu::Trace::Off,
        }))
        .map_err(|err| RenderError::DeviceInit(err.to_string()))?;

        let sampler_linear = device.create_sampler(&wgpu::SamplerDescriptor {
            label: Some("sampler_linear"),
            address_mode_u: wgpu::AddressMode::ClampToEdge,
            address_mode_v: wgpu::AddressMode::ClampToEdge,
            mag_filter: wgpu::FilterMode::Linear,
            min_filter: wgpu::FilterMode::Linear,
            ..Default::default()
        });
        let sampler_nearest = device.create_sampler(&wgpu::SamplerDescriptor {
            label: Some("sampler_nearest"),
            address_mode_u: wgpu::AddressMode::ClampToEdge,
            address_mode_v: wgpu::AddressMode::ClampToEdge,
            mag_filter: wgpu::FilterMode::Nearest,
            min_filter: wgpu::FilterMode::Nearest,
            ..Default::default()
        });

        let font_atlas = SpriteAtlas::build_font_atlas();
        let font_atlas_view = upload_rgba_texture(&device, &queue, "FontAtlas5x7", &font_atlas);
        let flat_normal_view =
            upload_1x1_texture(&device, &queue, "FlatNormalFallback", NEUTRAL_NORMAL_RGBA8);
        let msdf_atlas_view =
            upload_1x1_texture(&device, &queue, "MsdfFallback", [255, 255, 255, 255]);

        let pipelines = GpuPipelines::new(&device);

        let cam_buf = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("camera_uniform"),
            size: size_of::<GpuCameraUniform>() as wgpu::BufferAddress,
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });

        let postfx = PostFxConfig::studio_default();
        let targets = TargetSet::new(&device, config.width, config.height);
        let graph = build_canonical_render_graph(config.width, config.height, &postfx)?;

        Ok(Self {
            config,
            postfx,
            lighting_override: None,
            adapter_info,
            device,
            queue,
            sampler_linear,
            sampler_nearest,
            font_atlas_view,
            scene_atlas_view: None,
            flat_normal_view,
            custom_normal_atlas_view: None,
            msdf_atlas_view,
            pipelines,
            cam_buf,
            targets,
            graph,
            stats: RenderStats::default(),
            profiler: RenderProfiler::disabled(),
        })
    }

    /// Attaches or replaces the opt-in [`RenderProfiler`] for CPU-side DAG pass spans.
    pub fn set_profiler(&mut self, profiler: RenderProfiler) {
        self.profiler = profiler;
    }

    /// Enables opt-in profiling with an existing [`Profiler`] instance.
    pub fn enable_profiler(&mut self, profiler: Profiler) {
        self.profiler = RenderProfiler::from_profiler(profiler);
    }

    /// Disables profiling and returns the detached [`Profiler`], if any.
    pub fn disable_profiler(&mut self) -> Option<Profiler> {
        self.profiler.take_profiler()
    }

    /// Returns a shared reference to the attached [`RenderProfiler`].
    #[inline]
    #[must_use]
    pub const fn profiler(&self) -> &RenderProfiler {
        &self.profiler
    }

    /// Returns a mutable reference to the attached [`RenderProfiler`].
    #[inline]
    pub fn profiler_mut(&mut self) -> &mut RenderProfiler {
        &mut self.profiler
    }

    /// Uploads a custom sprite albedo atlas for `TexturedQuad` draws in `scene_hdr_pass`
    /// without disturbing the 5×7 font atlas used by `overlay_debug_pass`.
    pub fn upload_sprite_atlas(&mut self, atlas: &SpriteAtlas) {
        self.scene_atlas_view = Some(upload_rgba_texture(
            &self.device,
            &self.queue,
            "SceneSpriteAtlas",
            atlas,
        ));
    }

    /// Clears the custom scene sprite atlas so `scene_hdr_pass` binds the embedded 5×7 font atlas.
    pub fn reset_sprite_atlas(&mut self) {
        self.scene_atlas_view = None;
    }

    /// Uploads a tangent-space normal map atlas paired with the scene sprite atlas.
    pub fn upload_normal_atlas(&mut self, atlas: &SpriteAtlas) {
        self.custom_normal_atlas_view = Some(upload_rgba_texture(
            &self.device,
            &self.queue,
            "SceneNormalAtlas",
            atlas,
        ));
    }

    /// Clears the custom normal atlas, reverting to the 1×1 neutral flat normal `(0.5, 0.5, 1.0, 1.0)`.
    pub fn clear_normal_atlas(&mut self) {
        self.custom_normal_atlas_view = None;
    }

    /// Uploads an MSDF glyph atlas sampled with bilinear filtering for `PrimitiveKind::MsdfGlyph`.
    pub fn upload_msdf_atlas(&mut self, atlas: &SpriteAtlas) {
        self.msdf_atlas_view =
            upload_rgba_texture(&self.device, &self.queue, "MsdfFontAtlas", atlas);
    }

    /// Updates active post-processing config and recompiles the render graph DAG.
    pub fn set_postfx(&mut self, postfx: PostFxConfig) {
        self.postfx = postfx;
        if let Ok(g) = build_canonical_render_graph(self.config.width, self.config.height, &postfx)
        {
            self.graph = g;
        }
    }

    /// Overrides the ambient/soft-shadow lighting parameters.
    pub fn set_lighting(&mut self, lighting: LightingConfig) {
        self.lighting_override = Some(lighting);
    }

    /// Resizes offscreen render targets and recompiles the render graph.
    pub fn resize(&mut self, width: u32, height: u32) -> Result<(), RenderError> {
        if width == 0 || height == 0 {
            return Err(RenderError::InvalidDimensions { width, height });
        }
        self.config.width = width;
        self.config.height = height;
        self.targets = TargetSet::new(&self.device, width, height);
        self.graph = build_canonical_render_graph(width, height, &self.postfx)?;
        Ok(())
    }

    /// Returns hardware/software adapter metadata.
    #[must_use]
    pub const fn adapter_info(&self) -> &GpuAdapterInfo {
        &self.adapter_info
    }

    /// Returns the ordered active pass names from the compiled render graph DAG.
    #[must_use]
    pub fn graph_pass_names(&self) -> Vec<&str> {
        self.graph.pass_names()
    }

    /// Executes the full DAG on a prepared [`RenderScene`] and reads back RGBA8 + PNG.
    pub fn render_scene(&mut self, scene: &RenderScene) -> Result<RenderOutput, RenderError> {
        let w = self.targets.width;
        let h = self.targets.height;
        let (encoder, draw_calls) = self.encode_scene_passes(scene);

        let rgba = readback_ldr_to_rgba(
            &self.device,
            &self.queue,
            encoder,
            &self.targets.ldr_tex,
            w,
            h,
        )?;
        let png_bytes = encode_rgba_png(&rgba, w, h)?;

        let primitives = (scene.scene_instances.len()
            + scene.particle_instances.len()
            + scene.overlay_instances.len()) as u64;
        let frame_stats = RenderStats {
            draw_calls,
            primitives,
            frame_index: self.stats.frame_index,
        };
        self.stats = RenderStats {
            draw_calls,
            primitives,
            frame_index: self.stats.frame_index.wrapping_add(1),
        };

        Ok(RenderOutput {
            width: w,
            height: h,
            rgba,
            png_bytes: Some(png_bytes),
            stats: frame_stats,
        })
    }
}

impl RenderBackend for WgpuRenderBackend {
    fn config(&self) -> &RenderTargetConfig {
        &self.config
    }

    fn stats(&self) -> RenderStats {
        self.stats
    }

    fn render_draw_list(&mut self, list: &DrawList) -> Result<RenderOutput, RenderError> {
        let scene = RenderScene::from_draw_list(list, None, self.postfx.enable_lighting);
        self.render_scene(&scene)
    }
}
