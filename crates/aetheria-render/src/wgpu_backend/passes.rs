//! Canonical 7-pass frame encoding (`scene_hdr_pass`, `lighting_2d_pass`, particles, overlays).

use bytemuck::{bytes_of, cast_slice};
use wgpu::util::DeviceExt;

use super::batching::prepare_sorted_scene_instances;
use super::device::WgpuRenderBackend;
use super::pipelines::{
    create_validated_shader, make_fullscreen_pipeline, storage_entry, tex_entry, uniform_entry,
};
use super::post_passes::{
    create_rgba8_readback_target, run_fullscreen_pass, upload_raw_rgba8_texture,
};
use super::readback::readback_ldr_to_rgba;
use super::types::{LightingUniform, NEUTRAL_NORMAL_CLEAR, Normal2DParityUniform};
use crate::batch::GpuPrimitiveInstance;
use crate::lighting2d::{GpuNormalPointLight2D, NORMAL2D_PARITY_WGSL, NormalPointLight2D};
use crate::scene::{GpuLight2D, GpuOccluder2D, RenderScene};
use crate::types::RenderError;

impl WgpuRenderBackend {
    /// Encodes all active render-graph passes for `scene` into `self.targets.ldr_view`
    /// without performing CPU readback (reused by both headless readback and live surface blit).
    pub(super) fn encode_scene_passes(
        &mut self,
        scene: &RenderScene,
    ) -> (wgpu::CommandEncoder, u64) {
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
            layout: &self.pipelines.sdf_bgl,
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
            layout: &self.pipelines.sdf_bgl,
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

        let (sorted_scene_instances, _sort_report) = prepare_sorted_scene_instances(scene);

        let scene_buf = if !sorted_scene_instances.is_empty() {
            Some(
                self.device
                    .create_buffer_init(&wgpu::util::BufferInitDescriptor {
                        label: Some("scene_instances"),
                        contents: cast_slice(&sorted_scene_instances),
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
        draw_calls += self.record_scene_hdr_pass(
            &mut encoder,
            scene.background,
            &sorted_scene_instances,
            scene_buf.as_ref(),
            &scene_sdf_bg,
            frame_index,
        );

        // Pass 2: lighting_2d_pass (optional, culled when !enable_lighting).
        let (use_hdr_lit, lighting_draws) =
            self.record_lighting_pass(&mut encoder, scene, frame_index);
        draw_calls += lighting_draws;

        // Pass 3 & 4: Dual-Kawase bloom downsample + upsample.
        let (use_bloom_half_b, bloom_draws) =
            self.record_bloom_passes(&mut encoder, use_hdr_lit, w, h, frame_index);
        draw_calls += bloom_draws;

        // Pass 5: post_tonemap_pass (AgX / ACES Filmic / Reinhard / Linear + grading + transition).
        draw_calls += self.record_post_tonemap_pass(
            &mut encoder,
            use_hdr_lit,
            use_bloom_half_b,
            scene,
            h,
            frame_index,
        );

        // Pass 6: particle_pass (presentation-only ring buffer particles, culled when disabled).
        if let Some(ref buf) = particle_buf {
            draw_calls += self.record_ldr_instanced_pass(
                &mut encoder,
                "particle_pass",
                buf,
                scene.particle_instances.len() as u32,
                &overlay_sdf_bg,
                frame_index,
            );
        }

        // Pass 7: overlay_debug_pass (crisp post-tonemap semantic overlays + 5x7 & MSDF glyphs).
        if let Some(ref buf) = overlay_buf {
            draw_calls += self.record_ldr_instanced_pass(
                &mut encoder,
                "overlay_debug_pass",
                buf,
                scene.overlay_instances.len() as u32,
                &overlay_sdf_bg,
                frame_index,
            );
        }

        (encoder, draw_calls)
    }

    fn record_scene_hdr_pass(
        &mut self,
        encoder: &mut wgpu::CommandEncoder,
        bg: [f32; 4],
        instances: &[GpuPrimitiveInstance],
        scene_buf: Option<&wgpu::Buffer>,
        scene_sdf_bg: &wgpu::BindGroup,
        frame_index: u64,
    ) -> u64 {
        let mut draw_calls = 0u64;
        let prof_start = self.profiler.begin_pass();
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
        if let Some(buf) = scene_buf {
            let pipes = if self.postfx.enable_normal_maps {
                &self.pipelines.scene_normal_pipelines
            } else {
                &self.pipelines.scene_pipelines
            };
            rpass.set_bind_group(0, scene_sdf_bg, &[]);
            rpass.set_vertex_buffer(0, buf.slice(..));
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
        draw_calls
    }

    fn record_lighting_pass(
        &mut self,
        encoder: &mut wgpu::CommandEncoder,
        scene: &RenderScene,
        frame_index: u64,
    ) -> (bool, u64) {
        if !self.postfx.enable_lighting {
            return (false, 0);
        }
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
        let normal_shading_enabled =
            u32::from(self.postfx.enable_normal_maps && self.custom_normal_atlas_view.is_some());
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
            layout: &self.pipelines.lighting_bgl,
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
            encoder,
            "lighting_2d_pass",
            &self.targets.hdr_lit,
            &self.pipelines.lighting_pipeline,
            &l_bg,
        );
        self.profiler
            .end_pass("lighting_2d_pass", frame_index, prof_start);
        (true, 1)
    }

    fn record_ldr_instanced_pass(
        &mut self,
        encoder: &mut wgpu::CommandEncoder,
        label: &'static str,
        buf: &wgpu::Buffer,
        instance_count: u32,
        sdf_bg: &wgpu::BindGroup,
        frame_index: u64,
    ) -> u64 {
        let prof_start = self.profiler.begin_pass();
        let mut rpass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
            label: Some(label),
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
        rpass.set_pipeline(&self.pipelines.overlay_pipeline);
        rpass.set_bind_group(0, sdf_bg, &[]);
        rpass.set_vertex_buffer(0, buf.slice(..));
        rpass.draw(0..6, 0..instance_count);
        drop(rpass);
        self.profiler.end_pass(label, frame_index, prof_start);
        1
    }

    /// Evaluates [`NormalPointLight2D`] diffuse + Blinn-Phong specular shading on the real `wgpu`
    /// device using [`NORMAL2D_PARITY_WGSL`] and reads back `Rgba8Unorm` pixels for CPU/GPU parity.
    #[allow(clippy::too_many_arguments)]
    pub fn evaluate_normal2d_parity_rgba(
        &self,
        width: u32,
        height: u32,
        albedo_rgba8: &[u8],
        normals_rgba8: &[u8],
        lights: &[NormalPointLight2D],
        ambient: [f32; 3],
        shininess: f32,
    ) -> Result<Vec<u8>, RenderError> {
        if width == 0 || height == 0 {
            return Err(RenderError::InvalidDimensions { width, height });
        }
        let expected = (width as usize)
            .saturating_mul(height as usize)
            .saturating_mul(4);
        if albedo_rgba8.len() != expected || normals_rgba8.len() != expected {
            return Err(RenderError::Backend(format!(
                "normal2d parity buffer length mismatch: expected {expected} bytes"
            )));
        }

        let albedo_view = upload_raw_rgba8_texture(
            &self.device,
            &self.queue,
            "Normal2DParityAlbedo",
            width,
            height,
            albedo_rgba8,
        );
        let normal_view = upload_raw_rgba8_texture(
            &self.device,
            &self.queue,
            "Normal2DParityNormals",
            width,
            height,
            normals_rgba8,
        );

        let gpu_lights: Vec<GpuNormalPointLight2D> = if lights.is_empty() {
            vec![GpuNormalPointLight2D::default()]
        } else {
            lights.iter().map(NormalPointLight2D::to_gpu).collect()
        };
        let cfg_uni = Normal2DParityUniform {
            ambient_shininess: [ambient[0], ambient[1], ambient[2], shininess.max(1.0)],
            viewport_count: [width as f32, height as f32, lights.len() as f32, 0.0],
        };
        let cfg_buf = self
            .device
            .create_buffer_init(&wgpu::util::BufferInitDescriptor {
                label: Some("normal2d_parity_cfg"),
                contents: bytes_of(&cfg_uni),
                usage: wgpu::BufferUsages::UNIFORM,
            });
        let lights_buf = self
            .device
            .create_buffer_init(&wgpu::util::BufferInitDescriptor {
                label: Some("normal2d_parity_lights"),
                contents: cast_slice(&gpu_lights),
                usage: wgpu::BufferUsages::STORAGE,
            });

        let bgl = self
            .device
            .create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
                label: Some("normal2d_parity_bgl"),
                entries: &[
                    uniform_entry(0, wgpu::ShaderStages::FRAGMENT),
                    tex_entry(1, wgpu::ShaderStages::FRAGMENT),
                    tex_entry(2, wgpu::ShaderStages::FRAGMENT),
                    storage_entry(3, wgpu::ShaderStages::FRAGMENT),
                ],
            });
        let shader =
            create_validated_shader(&self.device, "normal2d_parity.wgsl", NORMAL2D_PARITY_WGSL);
        let pipeline = make_fullscreen_pipeline(
            &self.device,
            "normal2d_parity_pipeline",
            &bgl,
            &shader,
            "fs_main",
            wgpu::TextureFormat::Rgba8Unorm,
        );
        let bg = self.device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("normal2d_parity_bg"),
            layout: &bgl,
            entries: &[
                wgpu::BindGroupEntry {
                    binding: 0,
                    resource: cfg_buf.as_entire_binding(),
                },
                wgpu::BindGroupEntry {
                    binding: 1,
                    resource: wgpu::BindingResource::TextureView(&albedo_view),
                },
                wgpu::BindGroupEntry {
                    binding: 2,
                    resource: wgpu::BindingResource::TextureView(&normal_view),
                },
                wgpu::BindGroupEntry {
                    binding: 3,
                    resource: lights_buf.as_entire_binding(),
                },
            ],
        });

        let (out_tex, out_view) =
            create_rgba8_readback_target(&self.device, "Normal2DParityOut", width, height);
        let mut encoder = self
            .device
            .create_command_encoder(&wgpu::CommandEncoderDescriptor {
                label: Some("normal2d_parity_encoder"),
            });
        run_fullscreen_pass(
            &mut encoder,
            "normal2d_parity_pass",
            &out_view,
            &pipeline,
            &bg,
        );
        readback_ldr_to_rgba(&self.device, &self.queue, encoder, &out_tex, width, height)
    }
}
