//! Dual-Kawase bloom, post-tonemap pass encoding, and fullscreen triangle pass helper.

use bytemuck::bytes_of;
use wgpu::util::DeviceExt;

use super::device::WgpuRenderBackend;
use super::types::{BloomUniform, PostFxUniform};

impl WgpuRenderBackend {
    pub(super) fn record_bloom_passes(
        &mut self,
        encoder: &mut wgpu::CommandEncoder,
        use_hdr_lit: bool,
        w: u32,
        h: u32,
        frame_index: u64,
    ) -> (bool, u64) {
        if !self.postfx.bloom.enabled {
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
            return (false, 0);
        }

        let lit_view = if use_hdr_lit {
            &self.targets.hdr_lit
        } else {
            &self.targets.hdr_scene
        };

        let (bw1, bh1) = self.targets.bloom_size_half;
        let (bw2, bh2) = self.targets.bloom_size_quarter;
        let (bw3, bh3) = self.targets.bloom_size_eighth;

        let prof_down = self.profiler.begin_pass();
        self.record_bloom_step(
            encoder,
            "bloom_down_half",
            lit_view,
            &self.targets.bloom_half_a,
            &self.pipelines.bloom_down_pipeline,
            w,
            h,
            true,
        );
        self.record_bloom_step(
            encoder,
            "bloom_down_quarter",
            &self.targets.bloom_half_a,
            &self.targets.bloom_quarter,
            &self.pipelines.bloom_down_pipeline,
            bw1,
            bh1,
            false,
        );
        self.record_bloom_step(
            encoder,
            "bloom_down_eighth",
            &self.targets.bloom_quarter,
            &self.targets.bloom_eighth,
            &self.pipelines.bloom_down_pipeline,
            bw2,
            bh2,
            false,
        );
        self.profiler
            .end_pass("bloom_downsample_pass", frame_index, prof_down);

        let prof_up = self.profiler.begin_pass();
        self.record_bloom_step(
            encoder,
            "bloom_up_quarter",
            &self.targets.bloom_eighth,
            &self.targets.bloom_quarter,
            &self.pipelines.bloom_up_pipeline,
            bw3,
            bh3,
            false,
        );
        self.record_bloom_step(
            encoder,
            "bloom_up_half",
            &self.targets.bloom_quarter,
            &self.targets.bloom_half_b,
            &self.pipelines.bloom_up_pipeline,
            bw2,
            bh2,
            false,
        );
        self.profiler
            .end_pass("bloom_upsample_pass", frame_index, prof_up);

        (true, 5)
    }

    pub(super) fn record_post_tonemap_pass(
        &mut self,
        encoder: &mut wgpu::CommandEncoder,
        use_hdr_lit: bool,
        use_bloom_half_b: bool,
        shake_magnitude: f32,
        h: u32,
        frame_index: u64,
    ) -> u64 {
        let lit_view = if use_hdr_lit {
            &self.targets.hdr_lit
        } else {
            &self.targets.hdr_scene
        };
        let bloom_view = if use_bloom_half_b {
            &self.targets.bloom_half_b
        } else {
            &self.targets.black_bloom
        };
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
                shake_magnitude,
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
            layout: &self.pipelines.post_bgl,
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
            encoder,
            "post_tonemap_pass",
            &self.targets.ldr_view,
            &self.pipelines.post_pipeline,
            &post_bg,
        );
        self.profiler
            .end_pass("post_tonemap_pass", frame_index, prof_post);
        1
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
            layout: &self.pipelines.bloom_bgl,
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

pub(super) fn run_fullscreen_pass(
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

pub(super) fn upload_raw_rgba8_texture(
    device: &wgpu::Device,
    queue: &wgpu::Queue,
    label: &str,
    width: u32,
    height: u32,
    rgba: &[u8],
) -> wgpu::TextureView {
    use wgpu::util::DeviceExt;
    let tex = device.create_texture_with_data(
        queue,
        &wgpu::TextureDescriptor {
            label: Some(label),
            size: wgpu::Extent3d {
                width: width.max(1),
                height: height.max(1),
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
        rgba,
    );
    tex.create_view(&wgpu::TextureViewDescriptor::default())
}

pub(super) fn create_rgba8_readback_target(
    device: &wgpu::Device,
    label: &str,
    width: u32,
    height: u32,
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
        format: wgpu::TextureFormat::Rgba8Unorm,
        usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::COPY_SRC,
        view_formats: &[],
        texture_binding_view_dimension: None,
    });
    let view = tex.create_view(&wgpu::TextureViewDescriptor::default());
    (tex, view)
}
