//! Live `wgpu::Surface` presenter blitting the offscreen LDR target onto a window or canvas.

use super::device::WgpuRenderBackend;
use super::pipelines::{create_validated_shader, make_fullscreen_pipeline, samp_entry, tex_entry};
use super::post_passes::run_fullscreen_pass;
use crate::postfx::PostFxConfig;
use crate::presenter::{PresentStats, SurfacePresenter};
use crate::scene::RenderScene;
use crate::types::{RenderError, RenderStats, RenderTargetConfig};

const SURFACE_BLIT_SHADER_WGSL: &str = include_str!("../../shaders/surface_blit.wgsl");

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
