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

use std::io::Cursor;
use std::sync::mpsc;

use aetheria_perception::DrawList;
use bytemuck::{Pod, Zeroable, bytes_of, cast_slice};
use png::{BitDepth, ColorType, Encoder};
use wgpu::util::DeviceExt;

use crate::backend::{RenderBackend, SoftwareDrawListBackend};
use crate::batch::GpuPrimitiveInstance;
use crate::camera::GpuCameraUniform;
use crate::graph::{CompiledGraph, build_canonical_render_graph};
use crate::postfx::PostFxConfig;
use crate::presenter::{PresentStats, SurfacePresenter};
use crate::profile::{Profiler, RenderProfiler};
use crate::scene::{GpuLight2D, GpuOccluder2D, LightingConfig, RenderScene, SpriteAtlas};
use crate::types::{BlendMode, RenderError, RenderOutput, RenderStats, RenderTargetConfig};

const SDF_SHADER_WGSL: &str = include_str!("../shaders/sdf_primitives.wgsl");
const LIGHTING_SHADER_WGSL: &str = include_str!("../shaders/lighting_2d.wgsl");
const BLOOM_SHADER_WGSL: &str = include_str!("../shaders/kawase_bloom.wgsl");
const POST_SHADER_WGSL: &str = include_str!("../shaders/post_agx.wgsl");
const SURFACE_BLIT_SHADER_WGSL: &str = include_str!("../shaders/surface_blit.wgsl");

/// Neutral tangent-space flat normal `(0.5, 0.5, 1.0, 1.0)` encoded in `Rgba8Unorm`.
const NEUTRAL_NORMAL_RGBA8: [u8; 4] = [128, 128, 255, 255];

fn blend_states_for_mode(mode: BlendMode) -> (wgpu::BlendState, wgpu::BlendState, wgpu::BlendState) {
    let keep_dst = wgpu::BlendState {
        color: wgpu::BlendComponent {
            src_factor: wgpu::BlendFactor::Zero,
            dst_factor: wgpu::BlendFactor::One,
            operation: wgpu::BlendOperation::Add,
        },
        alpha: wgpu::BlendComponent {
            src_factor: wgpu::BlendFactor::Zero,
            dst_factor: wgpu::BlendFactor::One,
            operation: wgpu::BlendOperation::Add,
        },
    };
    match mode {
        BlendMode::Alpha => (
            wgpu::BlendState::ALPHA_BLENDING,
            wgpu::BlendState::ALPHA_BLENDING,
            wgpu::BlendState::ALPHA_BLENDING,
        ),
        BlendMode::Additive => {
            let add = wgpu::BlendState {
                color: wgpu::BlendComponent {
                    src_factor: wgpu::BlendFactor::SrcAlpha,
                    dst_factor: wgpu::BlendFactor::One,
                    operation: wgpu::BlendOperation::Add,
                },
                alpha: wgpu::BlendComponent {
                    src_factor: wgpu::BlendFactor::One,
                    dst_factor: wgpu::BlendFactor::One,
                    operation: wgpu::BlendOperation::Add,
                },
            };
            (add, add, keep_dst)
        }
        BlendMode::Multiply => {
            // Shader outputs `mix(vec3(1.0), rgb, alpha)` for exact straight-alpha multiply.
            let mul = wgpu::BlendState {
                color: wgpu::BlendComponent {
                    src_factor: wgpu::BlendFactor::Dst,
                    dst_factor: wgpu::BlendFactor::Zero,
                    operation: wgpu::BlendOperation::Add,
                },
                alpha: wgpu::BlendComponent {
                    src_factor: wgpu::BlendFactor::Zero,
                    dst_factor: wgpu::BlendFactor::One,
                    operation: wgpu::BlendOperation::Add,
                },
            };
            (mul, keep_dst, keep_dst)
        }
    }
}

#[allow(clippy::too_many_arguments)]
fn make_scene_mrt_pipeline(
    device: &wgpu::Device,
    label: &str,
    layout: &wgpu::PipelineLayout,
    module: &wgpu::ShaderModule,
    entry_point: &str,
    instance_layout: &wgpu::VertexBufferLayout<'_>,
    with_normal: bool,
    blend_mode: BlendMode,
) -> wgpu::RenderPipeline {
    let (color_blend, emissive_blend, normal_blend) = blend_states_for_mode(blend_mode);
    let targets_2 = [
        Some(wgpu::ColorTargetState {
            format: wgpu::TextureFormat::Rgba16Float,
            blend: Some(color_blend),
            write_mask: wgpu::ColorWrites::ALL,
        }),
        Some(wgpu::ColorTargetState {
            format: wgpu::TextureFormat::Rgba16Float,
            blend: Some(emissive_blend),
            write_mask: wgpu::ColorWrites::ALL,
        }),
    ];
    let targets_3 = [
        targets_2[0].clone(),
        targets_2[1].clone(),
        Some(wgpu::ColorTargetState {
            format: wgpu::TextureFormat::Rgba8Unorm,
            blend: Some(normal_blend),
            write_mask: wgpu::ColorWrites::ALL,
        }),
    ];
    let targets: &[Option<wgpu::ColorTargetState>] = if with_normal {
        &targets_3
    } else {
        &targets_2
    };
    device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
        label: Some(label),
        layout: Some(layout),
        vertex: wgpu::VertexState {
            module,
            entry_point: Some("vs_main"),
            buffers: &[Some(instance_layout.clone())],
            compilation_options: wgpu::PipelineCompilationOptions::default(),
        },
        primitive: wgpu::PrimitiveState::default(),
        depth_stencil: None,
        multisample: wgpu::MultisampleState::default(),
        fragment: Some(wgpu::FragmentState {
            module,
            entry_point: Some(entry_point),
            targets,
            compilation_options: wgpu::PipelineCompilationOptions::default(),
        }),
        multiview_mask: None,
        cache: None,
    })
}
const NEUTRAL_NORMAL_CLEAR: wgpu::Color = wgpu::Color {
    r: 128.0 / 255.0,
    g: 128.0 / 255.0,
    b: 1.0,
    a: 1.0,
};

/// Metadata describing the selected `wgpu` adapter.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct GpuAdapterInfo {
    /// Human-readable adapter name (e.g., `"Apple M3 Max"` or `"llvmpipe"`).
    pub name: String,
    /// Backend API string (e.g., `"Metal"`, `"Vulkan"`, `"Dx12"`).
    pub backend: String,
    /// Device type string (e.g., `"IntegratedGpu"`, `"DiscreteGpu"`, `"Cpu"`).
    pub device_type: String,
    /// Driver description reported by the backend.
    pub driver: String,
}

#[repr(C)]
#[derive(Copy, Clone, Debug, Default, Pod, Zeroable)]
struct LightingUniform {
    ambient: [f32; 4],
    counts: [u32; 4],
    params: [f32; 4],
}

#[repr(C)]
#[derive(Copy, Clone, Debug, Default, Pod, Zeroable)]
struct BloomUniform {
    texel_size: [f32; 4],
    extra: [f32; 4],
}

#[repr(C)]
#[derive(Copy, Clone, Debug, Default, Pod, Zeroable)]
struct PostFxUniform {
    curves: [f32; 4],
    effects: [f32; 4],
    mode_pad: [u32; 4],
}

struct TargetSet {
    width: u32,
    height: u32,
    hdr_scene: wgpu::TextureView,
    emissive: wgpu::TextureView,
    normal_2d: wgpu::TextureView,
    hdr_lit: wgpu::TextureView,
    bloom_half_a: wgpu::TextureView,
    bloom_quarter: wgpu::TextureView,
    bloom_eighth: wgpu::TextureView,
    bloom_half_b: wgpu::TextureView,
    bloom_size_half: (u32, u32),
    bloom_size_quarter: (u32, u32),
    bloom_size_eighth: (u32, u32),
    ldr_tex: wgpu::Texture,
    ldr_view: wgpu::TextureView,
    black_bloom: wgpu::TextureView,
}

fn make_tex(
    device: &wgpu::Device,
    label: &str,
    width: u32,
    height: u32,
    format: wgpu::TextureFormat,
    extra_usage: wgpu::TextureUsages,
) -> (wgpu::Texture, wgpu::TextureView) {
    let tex = device.create_texture(&wgpu::TextureDescriptor {
        label: Some(label),
        size: wgpu::Extent3d {
            width: width.max(1),
            height: height.max(1),
            depth_or_array_layers: 1,
        },
        mip_level_count: 1,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D2,
        format,
        usage: wgpu::TextureUsages::RENDER_ATTACHMENT
            | wgpu::TextureUsages::TEXTURE_BINDING
            | extra_usage,
        view_formats: &[],
        texture_binding_view_dimension: None,
    });
    let view = tex.create_view(&wgpu::TextureViewDescriptor::default());
    (tex, view)
}

impl TargetSet {
    fn new(device: &wgpu::Device, width: u32, height: u32) -> Self {
        let w = width.max(1);
        let h = height.max(1);
        let bw1 = (w / 2).max(1);
        let bh1 = (h / 2).max(1);
        let bw2 = (w / 4).max(1);
        let bh2 = (h / 4).max(1);
        let bw3 = (w / 8).max(1);
        let bh3 = (h / 8).max(1);

        let (_, hdr_scene) = make_tex(
            device,
            "HdrScene",
            w,
            h,
            wgpu::TextureFormat::Rgba16Float,
            wgpu::TextureUsages::empty(),
        );
        let (_, emissive) = make_tex(
            device,
            "EmissiveMask",
            w,
            h,
            wgpu::TextureFormat::Rgba16Float,
            wgpu::TextureUsages::empty(),
        );
        let (_, normal_2d) = make_tex(
            device,
            "Normal2D",
            w,
            h,
            wgpu::TextureFormat::Rgba8Unorm,
            wgpu::TextureUsages::empty(),
        );
        let (_, hdr_lit) = make_tex(
            device,
            "HdrLit",
            w,
            h,
            wgpu::TextureFormat::Rgba16Float,
            wgpu::TextureUsages::empty(),
        );
        let (_, bloom_half_a) = make_tex(
            device,
            "BloomHalfA",
            bw1,
            bh1,
            wgpu::TextureFormat::Rgba16Float,
            wgpu::TextureUsages::empty(),
        );
        let (_, bloom_quarter) = make_tex(
            device,
            "BloomQuarter",
            bw2,
            bh2,
            wgpu::TextureFormat::Rgba16Float,
            wgpu::TextureUsages::empty(),
        );
        let (_, bloom_eighth) = make_tex(
            device,
            "BloomEighth",
            bw3,
            bh3,
            wgpu::TextureFormat::Rgba16Float,
            wgpu::TextureUsages::empty(),
        );
        let (_, bloom_half_b) = make_tex(
            device,
            "BloomHalfB",
            bw1,
            bh1,
            wgpu::TextureFormat::Rgba16Float,
            wgpu::TextureUsages::empty(),
        );
        let (ldr_tex, ldr_view) = make_tex(
            device,
            "LdrDisplay",
            w,
            h,
            wgpu::TextureFormat::Rgba8Unorm,
            wgpu::TextureUsages::COPY_SRC,
        );
        let (_, black_bloom) = make_tex(
            device,
            "BlackBloomFallback",
            1,
            1,
            wgpu::TextureFormat::Rgba16Float,
            wgpu::TextureUsages::empty(),
        );

        Self {
            width: w,
            height: h,
            hdr_scene,
            emissive,
            normal_2d,
            hdr_lit,
            bloom_half_a,
            bloom_quarter,
            bloom_eighth,
            bloom_half_b,
            bloom_size_half: (bw1, bh1),
            bloom_size_quarter: (bw2, bh2),
            bloom_size_eighth: (bw3, bh3),
            ldr_tex,
            ldr_view,
            black_bloom,
        }
    }
}

/// Real Tier-2 `wgpu` rendering backend implementing the canonical 7-pass HDR DAG.
pub struct WgpuRenderBackend {
    config: RenderTargetConfig,
    postfx: PostFxConfig,
    lighting_override: Option<LightingConfig>,
    adapter_info: GpuAdapterInfo,
    device: wgpu::Device,
    queue: wgpu::Queue,
    sampler_linear: wgpu::Sampler,
    sampler_nearest: wgpu::Sampler,
    font_atlas_view: wgpu::TextureView,
    scene_atlas_view: Option<wgpu::TextureView>,
    flat_normal_view: wgpu::TextureView,
    custom_normal_atlas_view: Option<wgpu::TextureView>,
    msdf_atlas_view: wgpu::TextureView,
    sdf_bgl: wgpu::BindGroupLayout,
    lighting_bgl: wgpu::BindGroupLayout,
    bloom_bgl: wgpu::BindGroupLayout,
    post_bgl: wgpu::BindGroupLayout,
    scene_pipelines: [wgpu::RenderPipeline; 3],
    scene_normal_pipelines: [wgpu::RenderPipeline; 3],
    overlay_pipeline: wgpu::RenderPipeline,
    lighting_pipeline: wgpu::RenderPipeline,
    bloom_down_pipeline: wgpu::RenderPipeline,
    bloom_up_pipeline: wgpu::RenderPipeline,
    post_pipeline: wgpu::RenderPipeline,
    cam_buf: wgpu::Buffer,
    targets: TargetSet,
    graph: CompiledGraph,
    stats: RenderStats,
    profiler: RenderProfiler,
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

    fn init_from_adapter(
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

        let sdf_mod = create_validated_shader(&device, "sdf_primitives.wgsl", SDF_SHADER_WGSL);
        let lighting_mod =
            create_validated_shader(&device, "lighting_2d.wgsl", LIGHTING_SHADER_WGSL);
        let bloom_mod = create_validated_shader(&device, "kawase_bloom.wgsl", BLOOM_SHADER_WGSL);
        let post_mod = create_validated_shader(&device, "post_agx.wgsl", POST_SHADER_WGSL);

        let sdf_bgl = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("sdf_bgl"),
            entries: &[
                uniform_entry(0, wgpu::ShaderStages::VERTEX_FRAGMENT),
                tex_entry(1, wgpu::ShaderStages::FRAGMENT),
                samp_entry(2, wgpu::ShaderStages::FRAGMENT),
                tex_entry(3, wgpu::ShaderStages::FRAGMENT),
                tex_entry(4, wgpu::ShaderStages::FRAGMENT),
                samp_entry(5, wgpu::ShaderStages::FRAGMENT),
            ],
        });
        let lighting_bgl = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("lighting_bgl"),
            entries: &[
                uniform_entry(0, wgpu::ShaderStages::FRAGMENT),
                uniform_entry(1, wgpu::ShaderStages::FRAGMENT),
                tex_entry(2, wgpu::ShaderStages::FRAGMENT),
                tex_entry(3, wgpu::ShaderStages::FRAGMENT),
                samp_entry(4, wgpu::ShaderStages::FRAGMENT),
                storage_entry(5, wgpu::ShaderStages::FRAGMENT),
                storage_entry(6, wgpu::ShaderStages::FRAGMENT),
                tex_entry(7, wgpu::ShaderStages::FRAGMENT),
            ],
        });
        let bloom_bgl = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("bloom_bgl"),
            entries: &[
                tex_entry(0, wgpu::ShaderStages::FRAGMENT),
                samp_entry(1, wgpu::ShaderStages::FRAGMENT),
                uniform_entry(2, wgpu::ShaderStages::FRAGMENT),
            ],
        });
        let post_bgl = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("post_bgl"),
            entries: &[
                tex_entry(0, wgpu::ShaderStages::FRAGMENT),
                tex_entry(1, wgpu::ShaderStages::FRAGMENT),
                samp_entry(2, wgpu::ShaderStages::FRAGMENT),
                uniform_entry(3, wgpu::ShaderStages::FRAGMENT),
            ],
        });

        let sdf_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("sdf_layout"),
            bind_group_layouts: &[Some(&sdf_bgl)],
            immediate_size: 0,
        });
        let instance_attrs = wgpu::vertex_attr_array![
            0 => Float32x4,
            1 => Float32x4,
            2 => Float32x4,
            3 => Float32x4,
            4 => Float32x4,
            5 => Float32x4,
            6 => Uint32x4,
        ];
        let instance_layout = wgpu::VertexBufferLayout {
            array_stride: size_of::<GpuPrimitiveInstance>() as wgpu::BufferAddress,
            step_mode: wgpu::VertexStepMode::Instance,
            attributes: &instance_attrs,
        };

        let scene_pipelines = [
            make_scene_mrt_pipeline(
                &device,
                "scene_hdr_pipeline_alpha",
                &sdf_layout,
                &sdf_mod,
                "fs_scene_mrt",
                &instance_layout,
                false,
                BlendMode::Alpha,
            ),
            make_scene_mrt_pipeline(
                &device,
                "scene_hdr_pipeline_additive",
                &sdf_layout,
                &sdf_mod,
                "fs_scene_mrt",
                &instance_layout,
                false,
                BlendMode::Additive,
            ),
            make_scene_mrt_pipeline(
                &device,
                "scene_hdr_pipeline_multiply",
                &sdf_layout,
                &sdf_mod,
                "fs_scene_mrt",
                &instance_layout,
                false,
                BlendMode::Multiply,
            ),
        ];

        let scene_normal_pipelines = [
            make_scene_mrt_pipeline(
                &device,
                "scene_hdr_normal_pipeline_alpha",
                &sdf_layout,
                &sdf_mod,
                "fs_scene_mrt_normal",
                &instance_layout,
                true,
                BlendMode::Alpha,
            ),
            make_scene_mrt_pipeline(
                &device,
                "scene_hdr_normal_pipeline_additive",
                &sdf_layout,
                &sdf_mod,
                "fs_scene_mrt_normal",
                &instance_layout,
                true,
                BlendMode::Additive,
            ),
            make_scene_mrt_pipeline(
                &device,
                "scene_hdr_normal_pipeline_multiply",
                &sdf_layout,
                &sdf_mod,
                "fs_scene_mrt_normal",
                &instance_layout,
                true,
                BlendMode::Multiply,
            ),
        ];

        let overlay_pipeline = device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: Some("overlay_pipeline"),
            layout: Some(&sdf_layout),
            vertex: wgpu::VertexState {
                module: &sdf_mod,
                entry_point: Some("vs_main"),
                buffers: &[Some(instance_layout)],
                compilation_options: wgpu::PipelineCompilationOptions::default(),
            },
            primitive: wgpu::PrimitiveState::default(),
            depth_stencil: None,
            multisample: wgpu::MultisampleState::default(),
            fragment: Some(wgpu::FragmentState {
                module: &sdf_mod,
                entry_point: Some("fs_overlay"),
                targets: &[Some(wgpu::ColorTargetState {
                    format: wgpu::TextureFormat::Rgba8Unorm,
                    blend: Some(wgpu::BlendState::ALPHA_BLENDING),
                    write_mask: wgpu::ColorWrites::ALL,
                })],
                compilation_options: wgpu::PipelineCompilationOptions::default(),
            }),
            multiview_mask: None,
            cache: None,
        });

        let lighting_pipeline = make_fullscreen_pipeline(
            &device,
            "lighting_2d_pipeline",
            &lighting_bgl,
            &lighting_mod,
            "fs_main",
            wgpu::TextureFormat::Rgba16Float,
        );
        let bloom_down_pipeline = make_fullscreen_pipeline(
            &device,
            "bloom_down_pipeline",
            &bloom_bgl,
            &bloom_mod,
            "fs_downsample",
            wgpu::TextureFormat::Rgba16Float,
        );
        let bloom_up_pipeline = make_fullscreen_pipeline(
            &device,
            "bloom_up_pipeline",
            &bloom_bgl,
            &bloom_mod,
            "fs_upsample",
            wgpu::TextureFormat::Rgba16Float,
        );
        let post_pipeline = make_fullscreen_pipeline(
            &device,
            "post_tonemap_pipeline",
            &post_bgl,
            &post_mod,
            "fs_main",
            wgpu::TextureFormat::Rgba8Unorm,
        );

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
            sdf_bgl,
            lighting_bgl,
            bloom_bgl,
            post_bgl,
            scene_pipelines,
            scene_normal_pipelines,
            overlay_pipeline,
            lighting_pipeline,
            bloom_down_pipeline,
            bloom_up_pipeline,
            post_pipeline,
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

    /// Encodes all active render-graph passes for `scene` into `self.targets.ldr_view`
    /// without performing CPU readback (reused by both headless readback and live surface blit).
    fn encode_scene_passes(&mut self, scene: &RenderScene) -> (wgpu::CommandEncoder, u64) {
        let w = self.targets.width;
        let h = self.targets.height;

        let cam_uniform = scene.camera.to_uniform(w, h, self.stats.frame_index as u32);
        self.queue
            .write_buffer(&self.cam_buf, 0, bytes_of(&cam_uniform));

        let scene_tex_view = self
            .scene_atlas_view
            .as_ref()
            .unwrap_or(&self.font_atlas_view);
        let scene_normal_src = self
            .custom_normal_atlas_view
            .as_ref()
            .unwrap_or(&self.flat_normal_view);

        let scene_sdf_bg = self.device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("scene_sdf_bg"),
            layout: &self.sdf_bgl,
            entries: &[
                wgpu::BindGroupEntry {
                    binding: 0,
                    resource: self.cam_buf.as_entire_binding(),
                },
                wgpu::BindGroupEntry {
                    binding: 1,
                    resource: wgpu::BindingResource::TextureView(scene_tex_view),
                },
                wgpu::BindGroupEntry {
                    binding: 2,
                    resource: wgpu::BindingResource::Sampler(&self.sampler_nearest),
                },
                wgpu::BindGroupEntry {
                    binding: 3,
                    resource: wgpu::BindingResource::TextureView(scene_normal_src),
                },
                wgpu::BindGroupEntry {
                    binding: 4,
                    resource: wgpu::BindingResource::TextureView(&self.msdf_atlas_view),
                },
                wgpu::BindGroupEntry {
                    binding: 5,
                    resource: wgpu::BindingResource::Sampler(&self.sampler_linear),
                },
            ],
        });

        let overlay_sdf_bg = self.device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("overlay_sdf_bg"),
            layout: &self.sdf_bgl,
            entries: &[
                wgpu::BindGroupEntry {
                    binding: 0,
                    resource: self.cam_buf.as_entire_binding(),
                },
                wgpu::BindGroupEntry {
                    binding: 1,
                    resource: wgpu::BindingResource::TextureView(&self.font_atlas_view),
                },
                wgpu::BindGroupEntry {
                    binding: 2,
                    resource: wgpu::BindingResource::Sampler(&self.sampler_nearest),
                },
                wgpu::BindGroupEntry {
                    binding: 3,
                    resource: wgpu::BindingResource::TextureView(&self.flat_normal_view),
                },
                wgpu::BindGroupEntry {
                    binding: 4,
                    resource: wgpu::BindingResource::TextureView(&self.msdf_atlas_view),
                },
                wgpu::BindGroupEntry {
                    binding: 5,
                    resource: wgpu::BindingResource::Sampler(&self.sampler_linear),
                },
            ],
        });

        let scene_buf = if !scene.scene_instances.is_empty() {
            Some(
                self.device
                    .create_buffer_init(&wgpu::util::BufferInitDescriptor {
                        label: Some("scene_instances"),
                        contents: cast_slice(&scene.scene_instances),
                        usage: wgpu::BufferUsages::VERTEX,
                    }),
            )
        } else {
            None
        };
        let particle_buf = if self.postfx.enable_particles && !scene.particle_instances.is_empty() {
            Some(
                self.device
                    .create_buffer_init(&wgpu::util::BufferInitDescriptor {
                        label: Some("particle_instances"),
                        contents: cast_slice(&scene.particle_instances),
                        usage: wgpu::BufferUsages::VERTEX,
                    }),
            )
        } else {
            None
        };
        let overlay_buf = if !scene.overlay_instances.is_empty() {
            Some(
                self.device
                    .create_buffer_init(&wgpu::util::BufferInitDescriptor {
                        label: Some("overlay_instances"),
                        contents: cast_slice(&scene.overlay_instances),
                        usage: wgpu::BufferUsages::VERTEX,
                    }),
            )
        } else {
            None
        };

        let mut encoder = self
            .device
            .create_command_encoder(&wgpu::CommandEncoderDescriptor {
                label: Some("aetheria_frame_encoder"),
            });

        let mut draw_calls = 0u64;
        let frame_index = self.stats.frame_index;

        // Pass 1: scene_hdr_pass (MRT: HdrScene + EmissiveMask + optional Normal2D).
        {
            let prof_start = self.profiler.begin_pass();
            let bg = scene.background;
            let hdr_att = Some(wgpu::RenderPassColorAttachment {
                view: &self.targets.hdr_scene,
                depth_slice: None,
                resolve_target: None,
                ops: wgpu::Operations {
                    load: wgpu::LoadOp::Clear(wgpu::Color {
                        r: bg[0] as f64,
                        g: bg[1] as f64,
                        b: bg[2] as f64,
                        a: 1.0,
                    }),
                    store: wgpu::StoreOp::Store,
                },
            });
            let emissive_att = Some(wgpu::RenderPassColorAttachment {
                view: &self.targets.emissive,
                depth_slice: None,
                resolve_target: None,
                ops: wgpu::Operations {
                    load: wgpu::LoadOp::Clear(wgpu::Color::TRANSPARENT),
                    store: wgpu::StoreOp::Store,
                },
            });
            let normal_att = Some(wgpu::RenderPassColorAttachment {
                view: &self.targets.normal_2d,
                depth_slice: None,
                resolve_target: None,
                ops: wgpu::Operations {
                    load: wgpu::LoadOp::Clear(NEUTRAL_NORMAL_CLEAR),
                    store: wgpu::StoreOp::Store,
                },
            });
            let attachments_2 = [hdr_att.clone(), emissive_att.clone()];
            let attachments_3 = [hdr_att, emissive_att, normal_att];
            let color_attachments: &[Option<wgpu::RenderPassColorAttachment<'_>>] =
                if self.postfx.enable_normal_maps {
                    &attachments_3
                } else {
                    &attachments_2
                };

            let mut rpass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("scene_hdr_pass"),
                color_attachments,
                depth_stencil_attachment: None,
                timestamp_writes: None,
                occlusion_query_set: None,
                multiview_mask: None,
            });
            if let Some(ref buf) = scene_buf {
                let pipes = if self.postfx.enable_normal_maps {
                    &self.scene_normal_pipelines
                } else {
                    &self.scene_pipelines
                };
                rpass.set_bind_group(0, &scene_sdf_bg, &[]);
                rpass.set_vertex_buffer(0, buf.slice(..));
                let instances = &scene.scene_instances;
                let mut run_start = 0usize;
                while run_start < instances.len() {
                    let mode = instances[run_start].blend_mode();
                    let mut run_end = run_start + 1;
                    while run_end < instances.len() && instances[run_end].blend_mode() == mode {
                        run_end += 1;
                    }
                    rpass.set_pipeline(&pipes[mode.id() as usize]);
                    rpass.draw(0..6, run_start as u32..run_end as u32);
                    draw_calls += 1;
                    run_start = run_end;
                }
            }
            drop(rpass);
            self.profiler
                .end_pass("scene_hdr_pass", frame_index, prof_start);
        }

        // Pass 2: lighting_2d_pass (optional, culled when !enable_lighting).
        let lit_view = if self.postfx.enable_lighting {
            let prof_start = self.profiler.begin_pass();
            let lcfg = self.lighting_override.unwrap_or(scene.lighting);
            let lights_gpu: Vec<GpuLight2D> = if scene.lights.is_empty() {
                vec![GpuLight2D::default()]
            } else {
                scene.lights.iter().map(|l| l.to_gpu()).collect()
            };
            let occ_gpu: Vec<GpuOccluder2D> = if scene.occluders.is_empty() {
                vec![GpuOccluder2D::default()]
            } else {
                scene.occluders.iter().map(|o| o.to_gpu()).collect()
            };
            let normal_shading_enabled = u32::from(
                self.postfx.enable_normal_maps && self.custom_normal_atlas_view.is_some(),
            );
            let normal_binding_view =
                if self.postfx.enable_normal_maps && self.custom_normal_atlas_view.is_some() {
                    &self.targets.normal_2d
                } else {
                    &self.flat_normal_view
                };
            let l_uni = LightingUniform {
                ambient: [
                    lcfg.ambient_color[0],
                    lcfg.ambient_color[1],
                    lcfg.ambient_color[2],
                    lcfg.ambient_intensity,
                ],
                counts: [
                    scene.lights.len() as u32,
                    scene.occluders.len() as u32,
                    lcfg.shadow_steps,
                    normal_shading_enabled,
                ],
                params: [lcfg.shadow_softness, lcfg.gi_bounce, 0.0, 0.0],
            };
            let l_uni_buf = self
                .device
                .create_buffer_init(&wgpu::util::BufferInitDescriptor {
                    label: Some("lighting_uniform"),
                    contents: bytes_of(&l_uni),
                    usage: wgpu::BufferUsages::UNIFORM,
                });
            let lights_buf = self
                .device
                .create_buffer_init(&wgpu::util::BufferInitDescriptor {
                    label: Some("lights_storage"),
                    contents: cast_slice(&lights_gpu),
                    usage: wgpu::BufferUsages::STORAGE,
                });
            let occ_buf = self
                .device
                .create_buffer_init(&wgpu::util::BufferInitDescriptor {
                    label: Some("occluders_storage"),
                    contents: cast_slice(&occ_gpu),
                    usage: wgpu::BufferUsages::STORAGE,
                });
            let l_bg = self.device.create_bind_group(&wgpu::BindGroupDescriptor {
                label: Some("lighting_bg"),
                layout: &self.lighting_bgl,
                entries: &[
                    wgpu::BindGroupEntry {
                        binding: 0,
                        resource: self.cam_buf.as_entire_binding(),
                    },
                    wgpu::BindGroupEntry {
                        binding: 1,
                        resource: l_uni_buf.as_entire_binding(),
                    },
                    wgpu::BindGroupEntry {
                        binding: 2,
                        resource: wgpu::BindingResource::TextureView(&self.targets.hdr_scene),
                    },
                    wgpu::BindGroupEntry {
                        binding: 3,
                        resource: wgpu::BindingResource::TextureView(&self.targets.emissive),
                    },
                    wgpu::BindGroupEntry {
                        binding: 4,
                        resource: wgpu::BindingResource::Sampler(&self.sampler_linear),
                    },
                    wgpu::BindGroupEntry {
                        binding: 5,
                        resource: lights_buf.as_entire_binding(),
                    },
                    wgpu::BindGroupEntry {
                        binding: 6,
                        resource: occ_buf.as_entire_binding(),
                    },
                    wgpu::BindGroupEntry {
                        binding: 7,
                        resource: wgpu::BindingResource::TextureView(normal_binding_view),
                    },
                ],
            });
            run_fullscreen_pass(
                &mut encoder,
                "lighting_2d_pass",
                &self.targets.hdr_lit,
                &self.lighting_pipeline,
                &l_bg,
            );
            draw_calls += 1;
            self.profiler
                .end_pass("lighting_2d_pass", frame_index, prof_start);
            &self.targets.hdr_lit
        } else {
            &self.targets.hdr_scene
        };

        // Pass 3 & 4: Dual-Kawase bloom downsample + upsample.
        let bloom_view = if self.postfx.bloom.enabled {
            let (bw1, bh1) = self.targets.bloom_size_half;
            let (bw2, bh2) = self.targets.bloom_size_quarter;
            let (bw3, bh3) = self.targets.bloom_size_eighth;

            let prof_down = self.profiler.begin_pass();
            self.record_bloom_step(
                &mut encoder,
                "bloom_down_half",
                lit_view,
                &self.targets.bloom_half_a,
                &self.bloom_down_pipeline,
                w,
                h,
                true,
            );
            self.record_bloom_step(
                &mut encoder,
                "bloom_down_quarter",
                &self.targets.bloom_half_a,
                &self.targets.bloom_quarter,
                &self.bloom_down_pipeline,
                bw1,
                bh1,
                false,
            );
            self.record_bloom_step(
                &mut encoder,
                "bloom_down_eighth",
                &self.targets.bloom_quarter,
                &self.targets.bloom_eighth,
                &self.bloom_down_pipeline,
                bw2,
                bh2,
                false,
            );
            self.profiler
                .end_pass("bloom_downsample_pass", frame_index, prof_down);

            let prof_up = self.profiler.begin_pass();
            self.record_bloom_step(
                &mut encoder,
                "bloom_up_quarter",
                &self.targets.bloom_eighth,
                &self.targets.bloom_quarter,
                &self.bloom_up_pipeline,
                bw3,
                bh3,
                false,
            );
            self.record_bloom_step(
                &mut encoder,
                "bloom_up_half",
                &self.targets.bloom_quarter,
                &self.targets.bloom_half_b,
                &self.bloom_up_pipeline,
                bw2,
                bh2,
                false,
            );
            self.profiler
                .end_pass("bloom_upsample_pass", frame_index, prof_up);
            draw_calls += 5;
            &self.targets.bloom_half_b
        } else {
            // Clear 1x1 black fallback.
            let _ = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("clear_black_bloom"),
                color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                    view: &self.targets.black_bloom,
                    depth_slice: None,
                    resolve_target: None,
                    ops: wgpu::Operations {
                        load: wgpu::LoadOp::Clear(wgpu::Color::BLACK),
                        store: wgpu::StoreOp::Store,
                    },
                })],
                depth_stencil_attachment: None,
                timestamp_writes: None,
                occlusion_query_set: None,
                multiview_mask: None,
            });
            &self.targets.black_bloom
        };

        // Pass 5: post_tonemap_pass (AgX / ACES Filmic / Reinhard / Linear).
        let prof_post = self.profiler.begin_pass();
        let fx_uni = PostFxUniform {
            curves: [
                self.postfx.exposure,
                if self.postfx.bloom.enabled {
                    self.postfx.bloom.intensity
                } else {
                    0.0
                },
                self.postfx.vignette_strength,
                self.postfx.chromatic_aberration,
            ],
            effects: [
                self.postfx.scanline_intensity,
                self.postfx.film_grain,
                scene.shake_magnitude,
                h as f32,
            ],
            mode_pad: [
                self.postfx.tonemap.id(),
                self.stats.frame_index as u32,
                0,
                0,
            ],
        };
        let fx_buf = self
            .device
            .create_buffer_init(&wgpu::util::BufferInitDescriptor {
                label: Some("postfx_uniform"),
                contents: bytes_of(&fx_uni),
                usage: wgpu::BufferUsages::UNIFORM,
            });
        let post_bg = self.device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("post_bg"),
            layout: &self.post_bgl,
            entries: &[
                wgpu::BindGroupEntry {
                    binding: 0,
                    resource: wgpu::BindingResource::TextureView(lit_view),
                },
                wgpu::BindGroupEntry {
                    binding: 1,
                    resource: wgpu::BindingResource::TextureView(bloom_view),
                },
                wgpu::BindGroupEntry {
                    binding: 2,
                    resource: wgpu::BindingResource::Sampler(&self.sampler_linear),
                },
                wgpu::BindGroupEntry {
                    binding: 3,
                    resource: fx_buf.as_entire_binding(),
                },
            ],
        });
        run_fullscreen_pass(
            &mut encoder,
            "post_tonemap_pass",
            &self.targets.ldr_view,
            &self.post_pipeline,
            &post_bg,
        );
        draw_calls += 1;
        self.profiler
            .end_pass("post_tonemap_pass", frame_index, prof_post);

        // Pass 6: particle_pass (presentation-only ring buffer particles, culled when disabled).
        if let Some(ref buf) = particle_buf {
            let prof_start = self.profiler.begin_pass();
            let mut rpass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("particle_pass"),
                color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                    view: &self.targets.ldr_view,
                    depth_slice: None,
                    resolve_target: None,
                    ops: wgpu::Operations {
                        load: wgpu::LoadOp::Load,
                        store: wgpu::StoreOp::Store,
                    },
                })],
                depth_stencil_attachment: None,
                timestamp_writes: None,
                occlusion_query_set: None,
                multiview_mask: None,
            });
            rpass.set_pipeline(&self.overlay_pipeline);
            rpass.set_bind_group(0, &overlay_sdf_bg, &[]);
            rpass.set_vertex_buffer(0, buf.slice(..));
            rpass.draw(0..6, 0..scene.particle_instances.len() as u32);
            draw_calls += 1;
            drop(rpass);
            self.profiler
                .end_pass("particle_pass", frame_index, prof_start);
        }

        // Pass 7: overlay_debug_pass (crisp post-tonemap semantic overlays + 5x7 & MSDF glyphs).
        if let Some(ref buf) = overlay_buf {
            let prof_start = self.profiler.begin_pass();
            let mut rpass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("overlay_debug_pass"),
                color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                    view: &self.targets.ldr_view,
                    depth_slice: None,
                    resolve_target: None,
                    ops: wgpu::Operations {
                        load: wgpu::LoadOp::Load,
                        store: wgpu::StoreOp::Store,
                    },
                })],
                depth_stencil_attachment: None,
                timestamp_writes: None,
                occlusion_query_set: None,
                multiview_mask: None,
            });
            rpass.set_pipeline(&self.overlay_pipeline);
            rpass.set_bind_group(0, &overlay_sdf_bg, &[]);
            rpass.set_vertex_buffer(0, buf.slice(..));
            rpass.draw(0..6, 0..scene.overlay_instances.len() as u32);
            draw_calls += 1;
            drop(rpass);
            self.profiler
                .end_pass("overlay_debug_pass", frame_index, prof_start);
        }

        (encoder, draw_calls)
    }

    /// Executes the full DAG on a prepared [`RenderScene`] and reads back RGBA8 + PNG.
    pub fn render_scene(&mut self, scene: &RenderScene) -> Result<RenderOutput, RenderError> {
        let w = self.targets.width;
        let h = self.targets.height;
        let (mut encoder, draw_calls) = self.encode_scene_passes(scene);

        // Readback staging buffer aligned to COPY_BYTES_PER_ROW_ALIGNMENT (256 bytes).
        let unpadded_bpr = w * 4;
        let align = wgpu::COPY_BYTES_PER_ROW_ALIGNMENT;
        let padded_bpr = unpadded_bpr.div_ceil(align) * align;
        let staging_buf = self.device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("readback_staging"),
            size: u64::from(padded_bpr) * u64::from(h),
            usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
            mapped_at_creation: false,
        });
        encoder.copy_texture_to_buffer(
            wgpu::TexelCopyTextureInfo {
                texture: &self.targets.ldr_tex,
                mip_level: 0,
                origin: wgpu::Origin3d::ZERO,
                aspect: wgpu::TextureAspect::All,
            },
            wgpu::TexelCopyBufferInfo {
                buffer: &staging_buf,
                layout: wgpu::TexelCopyBufferLayout {
                    offset: 0,
                    bytes_per_row: Some(padded_bpr),
                    rows_per_image: Some(h),
                },
            },
            wgpu::Extent3d {
                width: w,
                height: h,
                depth_or_array_layers: 1,
            },
        );

        self.queue.submit(Some(encoder.finish()));

        let slice = staging_buf.slice(..);
        let (tx, rx) = mpsc::channel();
        slice.map_async(wgpu::MapMode::Read, move |res| {
            let _ = tx.send(res);
        });
        self.device
            .poll(wgpu::PollType::wait_indefinitely())
            .map_err(|err| RenderError::Backend(format!("device poll failed: {err}")))?;
        rx.recv()
            .map_err(|_| RenderError::Backend("readback channel dropped".to_string()))?
            .map_err(|err| RenderError::Backend(format!("buffer map failed: {err}")))?;

        let mapped = slice
            .get_mapped_range()
            .map_err(|err| RenderError::Backend(format!("get_mapped_range failed: {err}")))?;
        let mut rgba = Vec::with_capacity((unpadded_bpr * h) as usize);
        for row in 0..h as usize {
            let start = row * padded_bpr as usize;
            let end = start + unpadded_bpr as usize;
            rgba.extend_from_slice(&mapped[start..end]);
        }
        drop(mapped);
        staging_buf.unmap();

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

    #[allow(clippy::too_many_arguments)]
    fn record_bloom_step(
        &self,
        encoder: &mut wgpu::CommandEncoder,
        label: &str,
        src: &wgpu::TextureView,
        dst: &wgpu::TextureView,
        pipeline: &wgpu::RenderPipeline,
        src_w: u32,
        src_h: u32,
        is_prefilter: bool,
    ) {
        let uni = BloomUniform {
            texel_size: [
                1.0 / src_w.max(1) as f32,
                1.0 / src_h.max(1) as f32,
                self.postfx.bloom.threshold,
                self.postfx.bloom.knee,
            ],
            extra: [
                self.postfx.bloom.intensity,
                1.25,
                if is_prefilter { 1.0 } else { 0.0 },
                0.0,
            ],
        };
        let buf = self
            .device
            .create_buffer_init(&wgpu::util::BufferInitDescriptor {
                label: Some(label),
                contents: bytes_of(&uni),
                usage: wgpu::BufferUsages::UNIFORM,
            });
        let bg = self.device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some(label),
            layout: &self.bloom_bgl,
            entries: &[
                wgpu::BindGroupEntry {
                    binding: 0,
                    resource: wgpu::BindingResource::TextureView(src),
                },
                wgpu::BindGroupEntry {
                    binding: 1,
                    resource: wgpu::BindingResource::Sampler(&self.sampler_linear),
                },
                wgpu::BindGroupEntry {
                    binding: 2,
                    resource: buf.as_entire_binding(),
                },
            ],
        });
        run_fullscreen_pass(encoder, label, dst, pipeline, &bg);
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

/// Live `wgpu::Surface` presenter driving the canonical 7-pass DAG onto a window or
/// browser `<canvas>` without CPU readback (ADR-0009 §2.1).
///
/// Zero `winit` dependency: callers construct the `wgpu::Instance` and `wgpu::Surface`
/// externally and hand them in.
pub struct WgpuSurfacePresenter<'window> {
    surface: wgpu::Surface<'window>,
    surface_config: wgpu::SurfaceConfiguration,
    renderer: WgpuRenderBackend,
    blit_bgl: wgpu::BindGroupLayout,
    blit_pipeline: wgpu::RenderPipeline,
    label: String,
}

impl<'window> WgpuSurfacePresenter<'window> {
    /// Initializes a live presenter bound to `surface`, negotiating a supported swapchain
    /// format and present mode.
    pub fn new(
        instance: &wgpu::Instance,
        surface: wgpu::Surface<'window>,
        config: RenderTargetConfig,
        postfx: PostFxConfig,
    ) -> Result<Self, RenderError> {
        if config.width == 0 || config.height == 0 {
            return Err(RenderError::InvalidDimensions {
                width: config.width,
                height: config.height,
            });
        }
        let adapter = pollster::block_on(instance.request_adapter(&wgpu::RequestAdapterOptions {
            power_preference: wgpu::PowerPreference::HighPerformance,
            compatible_surface: Some(&surface),
            force_fallback_adapter: false,
            apply_limit_buckets: false,
        }))
        .map_err(|_| RenderError::NoAdapter)?;

        let caps = surface.get_capabilities(&adapter);
        let format = caps
            .formats
            .iter()
            .copied()
            .find(|f| !f.has_srgb_suffix())
            .or_else(|| caps.formats.first().copied())
            .ok_or_else(|| {
                RenderError::Surface("surface reported no supported texture formats".to_string())
            })?;
        let desired_present = if config.vsync {
            wgpu::PresentMode::AutoVsync
        } else {
            wgpu::PresentMode::AutoNoVsync
        };
        let present_mode = if caps.present_modes.contains(&desired_present) {
            desired_present
        } else {
            caps.present_modes
                .first()
                .copied()
                .unwrap_or(wgpu::PresentMode::Fifo)
        };
        let alpha_mode = caps
            .alpha_modes
            .first()
            .copied()
            .unwrap_or(wgpu::CompositeAlphaMode::Opaque);

        let mut renderer = WgpuRenderBackend::init_from_adapter(adapter, config)?;
        renderer.set_postfx(postfx);

        let surface_config = wgpu::SurfaceConfiguration {
            usage: wgpu::TextureUsages::RENDER_ATTACHMENT,
            format,
            color_space: wgpu::SurfaceColorSpace::Auto,
            width: config.width,
            height: config.height,
            present_mode,
            desired_maximum_frame_latency: 2,
            alpha_mode,
            view_formats: vec![],
        };
        surface.configure(&renderer.device, &surface_config);

        let blit_mod = create_validated_shader(
            &renderer.device,
            "surface_blit.wgsl",
            SURFACE_BLIT_SHADER_WGSL,
        );
        let blit_bgl = renderer
            .device
            .create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
                label: Some("surface_blit_bgl"),
                entries: &[
                    tex_entry(0, wgpu::ShaderStages::FRAGMENT),
                    samp_entry(1, wgpu::ShaderStages::FRAGMENT),
                ],
            });
        let blit_pipeline = make_fullscreen_pipeline(
            &renderer.device,
            "surface_blit_pipeline",
            &blit_bgl,
            &blit_mod,
            "fs_main",
            format,
        );

        let label = format!("wgpu:{}", renderer.adapter_info().name);
        Ok(Self {
            surface,
            surface_config,
            renderer,
            blit_bgl,
            blit_pipeline,
            label,
        })
    }

    /// Borrows the underlying [`WgpuRenderBackend`] (e.g., to upload sprite/normal/MSDF atlases).
    #[must_use]
    pub const fn renderer_mut(&mut self) -> &mut WgpuRenderBackend {
        &mut self.renderer
    }
}

impl SurfacePresenter for WgpuSurfacePresenter<'_> {
    fn size(&self) -> (u32, u32) {
        (self.surface_config.width, self.surface_config.height)
    }

    fn backend_label(&self) -> &str {
        &self.label
    }

    fn resize(&mut self, width: u32, height: u32) -> Result<(), RenderError> {
        if width == 0 || height == 0 {
            return Err(RenderError::InvalidDimensions { width, height });
        }
        self.surface_config.width = width;
        self.surface_config.height = height;
        self.surface
            .configure(&self.renderer.device, &self.surface_config);
        self.renderer.resize(width, height)
    }

    fn set_postfx(&mut self, postfx: PostFxConfig) {
        self.renderer.set_postfx(postfx);
    }

    fn present_scene(&mut self, scene: &RenderScene) -> Result<PresentStats, RenderError> {
        let (frame, suboptimal) = match self.surface.get_current_texture() {
            wgpu::CurrentSurfaceTexture::Success(tex) => (tex, false),
            wgpu::CurrentSurfaceTexture::Suboptimal(tex) => (tex, true),
            wgpu::CurrentSurfaceTexture::Outdated => {
                self.surface
                    .configure(&self.renderer.device, &self.surface_config);
                match self.surface.get_current_texture() {
                    wgpu::CurrentSurfaceTexture::Success(tex) => (tex, false),
                    wgpu::CurrentSurfaceTexture::Suboptimal(tex) => (tex, true),
                    other => {
                        return Err(RenderError::Surface(format!(
                            "surface re-acquire failed after Outdated: {other:?}"
                        )));
                    }
                }
            }
            wgpu::CurrentSurfaceTexture::Lost => {
                return Err(RenderError::Surface(
                    "surface lost; caller must recreate surface".to_string(),
                ));
            }
            wgpu::CurrentSurfaceTexture::Timeout => {
                return Err(RenderError::Surface(
                    "surface acquire timed out".to_string(),
                ));
            }
            wgpu::CurrentSurfaceTexture::Occluded => {
                return Err(RenderError::Surface("surface is occluded".to_string()));
            }
            wgpu::CurrentSurfaceTexture::Validation => {
                return Err(RenderError::Surface(
                    "surface acquire raised a validation error".to_string(),
                ));
            }
        };

        let (mut encoder, mut draw_calls) = self.renderer.encode_scene_passes(scene);
        let surface_view = frame
            .texture
            .create_view(&wgpu::TextureViewDescriptor::default());
        let blit_bg = self
            .renderer
            .device
            .create_bind_group(&wgpu::BindGroupDescriptor {
                label: Some("surface_blit_bg"),
                layout: &self.blit_bgl,
                entries: &[
                    wgpu::BindGroupEntry {
                        binding: 0,
                        resource: wgpu::BindingResource::TextureView(
                            &self.renderer.targets.ldr_view,
                        ),
                    },
                    wgpu::BindGroupEntry {
                        binding: 1,
                        resource: wgpu::BindingResource::Sampler(&self.renderer.sampler_nearest),
                    },
                ],
            });
        run_fullscreen_pass(
            &mut encoder,
            "surface_blit_pass",
            &surface_view,
            &self.blit_pipeline,
            &blit_bg,
        );
        draw_calls += 1;

        self.renderer.queue.submit(Some(encoder.finish()));
        self.renderer.queue.present(frame);
        if suboptimal {
            self.surface
                .configure(&self.renderer.device, &self.surface_config);
        }

        let primitives = (scene.scene_instances.len()
            + scene.particle_instances.len()
            + scene.overlay_instances.len()) as u64;
        let frame_index = self.renderer.stats.frame_index;
        self.renderer.stats = RenderStats {
            draw_calls,
            primitives,
            frame_index: frame_index.wrapping_add(1),
        };

        Ok(PresentStats {
            width: self.surface_config.width,
            height: self.surface_config.height,
            frame_index,
            primitives,
            draw_calls,
        })
    }
}

fn upload_rgba_texture(
    device: &wgpu::Device,
    queue: &wgpu::Queue,
    label: &str,
    atlas: &SpriteAtlas,
) -> wgpu::TextureView {
    let tex = device.create_texture_with_data(
        queue,
        &wgpu::TextureDescriptor {
            label: Some(label),
            size: wgpu::Extent3d {
                width: atlas.width.max(1),
                height: atlas.height.max(1),
                depth_or_array_layers: 1,
            },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: wgpu::TextureFormat::Rgba8Unorm,
            usage: wgpu::TextureUsages::TEXTURE_BINDING,
            view_formats: &[],
            texture_binding_view_dimension: None,
        },
        wgpu::util::TextureDataOrder::LayerMajor,
        &atlas.rgba,
    );
    tex.create_view(&wgpu::TextureViewDescriptor::default())
}

fn upload_1x1_texture(
    device: &wgpu::Device,
    queue: &wgpu::Queue,
    label: &str,
    rgba: [u8; 4],
) -> wgpu::TextureView {
    let tex = device.create_texture_with_data(
        queue,
        &wgpu::TextureDescriptor {
            label: Some(label),
            size: wgpu::Extent3d {
                width: 1,
                height: 1,
                depth_or_array_layers: 1,
            },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: wgpu::TextureFormat::Rgba8Unorm,
            usage: wgpu::TextureUsages::TEXTURE_BINDING,
            view_formats: &[],
            texture_binding_view_dimension: None,
        },
        wgpu::util::TextureDataOrder::LayerMajor,
        &rgba,
    );
    tex.create_view(&wgpu::TextureViewDescriptor::default())
}

fn create_validated_shader(device: &wgpu::Device, label: &str, src: &str) -> wgpu::ShaderModule {
    let scope = device.push_error_scope(wgpu::ErrorFilter::Validation);
    let module = device.create_shader_module(wgpu::ShaderModuleDescriptor {
        label: Some(label),
        source: wgpu::ShaderSource::Wgsl(src.into()),
    });
    let info = pollster::block_on(module.get_compilation_info());
    for msg in &info.messages {
        if msg.message_type == wgpu::CompilationMessageType::Error {
            eprintln!("[WGSL ERROR] {label}: {}", msg.message);
        }
    }
    if let Some(err) = pollster::block_on(scope.pop()) {
        eprintln!("[WGSL VALIDATION ERROR] {label}: {err}");
    }
    module
}

fn uniform_entry(binding: u32, visibility: wgpu::ShaderStages) -> wgpu::BindGroupLayoutEntry {
    wgpu::BindGroupLayoutEntry {
        binding,
        visibility,
        ty: wgpu::BindingType::Buffer {
            ty: wgpu::BufferBindingType::Uniform,
            has_dynamic_offset: false,
            min_binding_size: None,
        },
        count: None,
    }
}

fn storage_entry(binding: u32, visibility: wgpu::ShaderStages) -> wgpu::BindGroupLayoutEntry {
    wgpu::BindGroupLayoutEntry {
        binding,
        visibility,
        ty: wgpu::BindingType::Buffer {
            ty: wgpu::BufferBindingType::Storage { read_only: true },
            has_dynamic_offset: false,
            min_binding_size: None,
        },
        count: None,
    }
}

fn tex_entry(binding: u32, visibility: wgpu::ShaderStages) -> wgpu::BindGroupLayoutEntry {
    wgpu::BindGroupLayoutEntry {
        binding,
        visibility,
        ty: wgpu::BindingType::Texture {
            sample_type: wgpu::TextureSampleType::Float { filterable: true },
            view_dimension: wgpu::TextureViewDimension::D2,
            multisampled: false,
        },
        count: None,
    }
}

fn samp_entry(binding: u32, visibility: wgpu::ShaderStages) -> wgpu::BindGroupLayoutEntry {
    wgpu::BindGroupLayoutEntry {
        binding,
        visibility,
        ty: wgpu::BindingType::Sampler(wgpu::SamplerBindingType::Filtering),
        count: None,
    }
}

fn make_fullscreen_pipeline(
    device: &wgpu::Device,
    label: &str,
    bgl: &wgpu::BindGroupLayout,
    module: &wgpu::ShaderModule,
    frag_entry: &str,
    format: wgpu::TextureFormat,
) -> wgpu::RenderPipeline {
    let layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
        label: Some(label),
        bind_group_layouts: &[Some(bgl)],
        immediate_size: 0,
    });
    device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
        label: Some(label),
        layout: Some(&layout),
        vertex: wgpu::VertexState {
            module,
            entry_point: Some("vs_fullscreen"),
            buffers: &[],
            compilation_options: wgpu::PipelineCompilationOptions::default(),
        },
        primitive: wgpu::PrimitiveState::default(),
        depth_stencil: None,
        multisample: wgpu::MultisampleState::default(),
        fragment: Some(wgpu::FragmentState {
            module,
            entry_point: Some(frag_entry),
            targets: &[Some(wgpu::ColorTargetState {
                format,
                blend: None,
                write_mask: wgpu::ColorWrites::ALL,
            })],
            compilation_options: wgpu::PipelineCompilationOptions::default(),
        }),
        multiview_mask: None,
        cache: None,
    })
}

fn run_fullscreen_pass(
    encoder: &mut wgpu::CommandEncoder,
    label: &str,
    target: &wgpu::TextureView,
    pipeline: &wgpu::RenderPipeline,
    bg: &wgpu::BindGroup,
) {
    let mut rpass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
        label: Some(label),
        color_attachments: &[Some(wgpu::RenderPassColorAttachment {
            view: target,
            depth_slice: None,
            resolve_target: None,
            ops: wgpu::Operations {
                load: wgpu::LoadOp::Clear(wgpu::Color::BLACK),
                store: wgpu::StoreOp::Store,
            },
        })],
        depth_stencil_attachment: None,
        timestamp_writes: None,
        occlusion_query_set: None,
        multiview_mask: None,
    });
    rpass.set_pipeline(pipeline);
    rpass.set_bind_group(0, bg, &[]);
    rpass.draw(0..3, 0..1);
}

fn encode_rgba_png(rgba: &[u8], width: u32, height: u32) -> Result<Vec<u8>, RenderError> {
    let mut out = Vec::new();
    {
        let mut encoder = Encoder::new(Cursor::new(&mut out), width, height);
        encoder.set_color(ColorType::Rgba);
        encoder.set_depth(BitDepth::Eight);
        let mut writer = encoder
            .write_header()
            .map_err(|err| RenderError::Backend(format!("png header failed: {err}")))?;
        writer
            .write_image_data(rgba)
            .map_err(|err| RenderError::Backend(format!("png write failed: {err}")))?;
    }
    Ok(out)
}
