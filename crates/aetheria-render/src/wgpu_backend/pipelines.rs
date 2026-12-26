//! WGSL shader compilation, bind group layouts, and render pipeline construction.

use crate::batch::GpuPrimitiveInstance;
use crate::types::BlendMode;

const SDF_SHADER_WGSL: &str = include_str!("../../shaders/sdf_primitives.wgsl");
const LIGHTING_SHADER_WGSL: &str = include_str!("../../shaders/lighting_2d.wgsl");
const BLOOM_SHADER_WGSL: &str = include_str!("../../shaders/kawase_bloom.wgsl");
const POST_SHADER_WGSL: &str = include_str!("../../shaders/post_agx.wgsl");

pub(super) struct GpuPipelines {
    pub(super) sdf_bgl: wgpu::BindGroupLayout,
    pub(super) lighting_bgl: wgpu::BindGroupLayout,
    pub(super) bloom_bgl: wgpu::BindGroupLayout,
    pub(super) post_bgl: wgpu::BindGroupLayout,
    pub(super) scene_pipelines: [wgpu::RenderPipeline; 3],
    pub(super) scene_normal_pipelines: [wgpu::RenderPipeline; 3],
    pub(super) overlay_pipeline: wgpu::RenderPipeline,
    pub(super) lighting_pipeline: wgpu::RenderPipeline,
    pub(super) bloom_down_pipeline: wgpu::RenderPipeline,
    pub(super) bloom_up_pipeline: wgpu::RenderPipeline,
    pub(super) post_pipeline: wgpu::RenderPipeline,
}

impl GpuPipelines {
    pub(super) fn new(device: &wgpu::Device) -> Self {
        let sdf_mod = create_validated_shader(device, "sdf_primitives.wgsl", SDF_SHADER_WGSL);
        let lighting_mod =
            create_validated_shader(device, "lighting_2d.wgsl", LIGHTING_SHADER_WGSL);
        let bloom_mod = create_validated_shader(device, "kawase_bloom.wgsl", BLOOM_SHADER_WGSL);
        let post_mod = create_validated_shader(device, "post_agx.wgsl", POST_SHADER_WGSL);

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
                device,
                "scene_hdr_pipeline_alpha",
                &sdf_layout,
                &sdf_mod,
                "fs_scene_mrt",
                &instance_layout,
                false,
                BlendMode::Alpha,
            ),
            make_scene_mrt_pipeline(
                device,
                "scene_hdr_pipeline_additive",
                &sdf_layout,
                &sdf_mod,
                "fs_scene_mrt",
                &instance_layout,
                false,
                BlendMode::Additive,
            ),
            make_scene_mrt_pipeline(
                device,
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
                device,
                "scene_hdr_normal_pipeline_alpha",
                &sdf_layout,
                &sdf_mod,
                "fs_scene_mrt_normal",
                &instance_layout,
                true,
                BlendMode::Alpha,
            ),
            make_scene_mrt_pipeline(
                device,
                "scene_hdr_normal_pipeline_additive",
                &sdf_layout,
                &sdf_mod,
                "fs_scene_mrt_normal",
                &instance_layout,
                true,
                BlendMode::Additive,
            ),
            make_scene_mrt_pipeline(
                device,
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
            device,
            "lighting_2d_pipeline",
            &lighting_bgl,
            &lighting_mod,
            "fs_main",
            wgpu::TextureFormat::Rgba16Float,
        );
        let bloom_down_pipeline = make_fullscreen_pipeline(
            device,
            "bloom_down_pipeline",
            &bloom_bgl,
            &bloom_mod,
            "fs_downsample",
            wgpu::TextureFormat::Rgba16Float,
        );
        let bloom_up_pipeline = make_fullscreen_pipeline(
            device,
            "bloom_up_pipeline",
            &bloom_bgl,
            &bloom_mod,
            "fs_upsample",
            wgpu::TextureFormat::Rgba16Float,
        );
        let post_pipeline = make_fullscreen_pipeline(
            device,
            "post_tonemap_pipeline",
            &post_bgl,
            &post_mod,
            "fs_main",
            wgpu::TextureFormat::Rgba8Unorm,
        );

        Self {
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
        }
    }
}

fn blend_states_for_mode(
    mode: BlendMode,
) -> (wgpu::BlendState, wgpu::BlendState, wgpu::BlendState) {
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
    let targets: &[Option<wgpu::ColorTargetState>] =
        if with_normal { &targets_3 } else { &targets_2 };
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

pub(super) fn create_validated_shader(
    device: &wgpu::Device,
    label: &str,
    src: &str,
) -> wgpu::ShaderModule {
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

pub(super) fn uniform_entry(
    binding: u32,
    visibility: wgpu::ShaderStages,
) -> wgpu::BindGroupLayoutEntry {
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

pub(super) fn storage_entry(
    binding: u32,
    visibility: wgpu::ShaderStages,
) -> wgpu::BindGroupLayoutEntry {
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

pub(super) fn tex_entry(
    binding: u32,
    visibility: wgpu::ShaderStages,
) -> wgpu::BindGroupLayoutEntry {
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

pub(super) fn samp_entry(
    binding: u32,
    visibility: wgpu::ShaderStages,
) -> wgpu::BindGroupLayoutEntry {
    wgpu::BindGroupLayoutEntry {
        binding,
        visibility,
        ty: wgpu::BindingType::Sampler(wgpu::SamplerBindingType::Filtering),
        count: None,
    }
}

pub(super) fn make_fullscreen_pipeline(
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
