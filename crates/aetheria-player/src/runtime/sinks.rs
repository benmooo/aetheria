use std::io::Cursor;

use aetheria_audio::{
    AudioBackend, AudioBus, AudioError, AudioPlayRequest, NullAudioBackend, SoftwareMixerBackend,
    VoiceHandle,
};
use aetheria_perception::{DrawCmd, DrawLayer, DrawList, DrawShape, Rgba8};
use aetheria_render::{
    ColorGradingConfig, ParticleRingBuffer, PostFxConfig, PresentationState, RenderBackend,
    RenderError, RenderOutput, RenderTargetConfig, ScreenTransition, SoftwareDrawListBackend,
    TilemapBatcher,
};
#[cfg(feature = "wgpu-backend")]
use aetheria_render::{RenderScene, Tier2Backend};
use png::{BitDepth, ColorType, Encoder};

use super::types::{PlayerConfig, RenderBackendChoice};

pub(super) struct RenderPresentationParams<'a> {
    pub(super) color_grading: ColorGradingConfig,
    pub(super) transition: Option<ScreenTransition>,
    pub(super) tilemap_batcher: Option<&'a TilemapBatcher>,
}

/// Audio sink backing [`super::PlayerRuntime`], giving direct DSP/mixer access when using
/// [`SoftwareMixerBackend`] while remaining open to any custom [`AudioBackend`].
pub(super) enum PlayerAudioSink {
    Null(NullAudioBackend),
    Software(Box<SoftwareMixerBackend>),
    Custom(Box<dyn AudioBackend>),
}

impl AudioBackend for PlayerAudioSink {
    fn load_asset(&mut self, id: &str, bytes: &[u8]) -> Result<(), AudioError> {
        match self {
            Self::Null(b) => b.load_asset(id, bytes),
            Self::Software(b) => b.load_asset(id, bytes),
            Self::Custom(b) => b.load_asset(id, bytes),
        }
    }

    fn play_sfx(&mut self, cue: &AudioPlayRequest) -> Result<VoiceHandle, AudioError> {
        match self {
            Self::Null(b) => b.play_sfx(cue),
            Self::Software(b) => b.play_sfx(cue),
            Self::Custom(b) => b.play_sfx(cue),
        }
    }

    fn set_bgm(&mut self, track_id: &str, crossfade_ms: u32) -> Result<(), AudioError> {
        match self {
            Self::Null(b) => b.set_bgm(track_id, crossfade_ms),
            Self::Software(b) => b.set_bgm(track_id, crossfade_ms),
            Self::Custom(b) => b.set_bgm(track_id, crossfade_ms),
        }
    }

    fn set_bus_gain(&mut self, bus: AudioBus, gain: f32) {
        match self {
            Self::Null(b) => b.set_bus_gain(bus, gain),
            Self::Software(b) => b.set_bus_gain(bus, gain),
            Self::Custom(b) => b.set_bus_gain(bus, gain),
        }
    }

    fn update_listener(&mut self, x: f32, y: f32) {
        match self {
            Self::Null(b) => b.update_listener(x, y),
            Self::Software(b) => b.update_listener(x, y),
            Self::Custom(b) => b.update_listener(x, y),
        }
    }

    fn stop_all(&mut self) {
        match self {
            Self::Null(b) => b.stop_all(),
            Self::Software(b) => b.stop_all(),
            Self::Custom(b) => b.stop_all(),
        }
    }
}

pub(super) enum PlayerRenderSink {
    Cpu(SoftwareDrawListBackend),
    #[cfg(feature = "wgpu-backend")]
    Tier2(Box<Tier2Backend>),
}

impl PlayerRenderSink {
    pub(super) fn new(config: &PlayerConfig) -> Self {
        let target = RenderTargetConfig {
            width: config.width,
            height: config.height,
            vsync: false,
            software_fallback: true,
        };
        match config.backend {
            RenderBackendChoice::Cpu => {
                Self::Cpu(SoftwareDrawListBackend::new(target).with_png_encoding(config.encode_png))
            }
            RenderBackendChoice::Auto | RenderBackendChoice::Wgpu => {
                #[cfg(feature = "wgpu-backend")]
                {
                    Self::Tier2(Box::new(Tier2Backend::new_with_fallback(
                        target,
                        config.postfx,
                    )))
                }
                #[cfg(not(feature = "wgpu-backend"))]
                {
                    Self::Cpu(
                        SoftwareDrawListBackend::new(target).with_png_encoding(config.encode_png),
                    )
                }
            }
        }
    }

    pub(super) fn backend_label(&self) -> String {
        match self {
            Self::Cpu(_) => "cpu_tiny_skia".to_string(),
            #[cfg(feature = "wgpu-backend")]
            Self::Tier2(t2) => t2.backend_label(),
        }
    }

    pub(super) fn set_postfx(&mut self, postfx: PostFxConfig) {
        #[cfg(feature = "wgpu-backend")]
        if let Self::Tier2(t2) = self {
            t2.set_postfx(postfx);
        }
        #[cfg(not(feature = "wgpu-backend"))]
        let _ = postfx;
    }

    pub(super) fn render(
        &mut self,
        list: &DrawList,
        particles: &ParticleRingBuffer,
        presentation: &PresentationState,
        postfx: &PostFxConfig,
        params: RenderPresentationParams<'_>,
    ) -> Result<RenderOutput, RenderError> {
        #[cfg(not(feature = "wgpu-backend"))]
        let _ = (presentation, params.tilemap_batcher);
        match self {
            Self::Cpu(cpu) => {
                let mut output = if postfx.enable_particles && particles.alive_count() > 0 {
                    let mut with_particles = list.clone();
                    append_particle_draw_cmds(&mut with_particles, particles);
                    cpu.render_draw_list(&with_particles)?
                } else {
                    cpu.render_draw_list(list)?
                };
                apply_cpu_presentation_post(&mut output, params.color_grading, params.transition)?;
                Ok(output)
            }
            #[cfg(feature = "wgpu-backend")]
            Self::Tier2(t2) => match t2.as_mut() {
                Tier2Backend::Wgpu(gpu) => {
                    let mut scene = RenderScene::from_draw_list(
                        list,
                        Some(presentation),
                        postfx.enable_lighting,
                    )
                    .with_color_grading(params.color_grading)
                    .with_transition(params.transition);
                    if let Some(batcher) = params.tilemap_batcher {
                        scene = scene.with_tilemap(batcher);
                    } else {
                        scene.sort_and_batch_instances();
                    }
                    if postfx.enable_particles {
                        scene.particle_instances =
                            particles.to_instances(DrawLayer::Sprites as u32);
                    }
                    gpu.render_scene(&scene)
                }
                Tier2Backend::Software(sw) => {
                    let mut output = if postfx.enable_particles && particles.alive_count() > 0 {
                        let mut with_particles = list.clone();
                        append_particle_draw_cmds(&mut with_particles, particles);
                        sw.render_draw_list(&with_particles)?
                    } else {
                        sw.render_draw_list(list)?
                    };
                    apply_cpu_presentation_post(
                        &mut output,
                        params.color_grading,
                        params.transition,
                    )?;
                    Ok(output)
                }
            },
        }
    }
}

fn append_particle_draw_cmds(list: &mut DrawList, particles: &ParticleRingBuffer) {
    let mut seq = list.commands.last().map_or(0, |c| c.seq.saturating_add(1));
    for p in particles.slots() {
        if !p.alive {
            continue;
        }
        let fade = (p.life / p.max_life.max(1e-4)).clamp(0.0, 1.0);
        let color = Rgba8::new(
            (p.color[0].clamp(0.0, 1.0) * 255.0) as u8,
            (p.color[1].clamp(0.0, 1.0) * 255.0) as u8,
            (p.color[2].clamp(0.0, 1.0) * 255.0) as u8,
            (p.color[3].clamp(0.0, 1.0) * fade * 255.0) as u8,
        );
        list.commands.push(DrawCmd {
            layer: DrawLayer::Sprites,
            z_order: 900,
            entity_id: None,
            seq,
            shape: DrawShape::FillCircle {
                cx: p.x,
                cy: p.y,
                radius: (p.radius * (0.4 + 0.6 * fade)).max(0.5),
                color,
            },
        });
        seq = seq.saturating_add(1);
    }
}

fn apply_cpu_presentation_post(
    output: &mut RenderOutput,
    color_grading: ColorGradingConfig,
    transition: Option<ScreenTransition>,
) -> Result<(), RenderError> {
    let grading = color_grading.sanitized();
    let has_grading = grading != ColorGradingConfig::default();
    let has_transition = transition.is_some();
    if !has_grading && !has_transition {
        return Ok(());
    }

    let w = output.width.max(1) as usize;
    let h = output.height.max(1) as usize;
    let vignette = grading.vignette_strength;

    for y in 0..h {
        let v = (y as f32 + 0.5) / h as f32;
        for x in 0..w {
            let u = (x as f32 + 0.5) / w as f32;
            let idx = (y * w + x) * 4;
            if idx + 3 >= output.rgba.len() {
                break;
            }
            let mut rgb = [
                f32::from(output.rgba[idx]) / 255.0,
                f32::from(output.rgba[idx + 1]) / 255.0,
                f32::from(output.rgba[idx + 2]) / 255.0,
            ];
            if has_grading {
                rgb = grading.apply_rgb(rgb);
                if vignette > 0.0 {
                    let dx = u - 0.5;
                    let dy = v - 0.5;
                    let dist2 = (dx * dx + dy * dy) * 2.0;
                    let factor = (1.0 - vignette * dist2.clamp(0.0, 1.0)).clamp(0.0, 1.0);
                    rgb[0] *= factor;
                    rgb[1] *= factor;
                    rgb[2] *= factor;
                }
            }
            if let Some(tr) = transition {
                let alpha = tr.alpha_at(u, v);
                if alpha > 0.0 {
                    let inv = 1.0 - alpha;
                    rgb[0] = rgb[0] * inv + tr.color_rgba[0].clamp(0.0, 1.0) * alpha;
                    rgb[1] = rgb[1] * inv + tr.color_rgba[1].clamp(0.0, 1.0) * alpha;
                    rgb[2] = rgb[2] * inv + tr.color_rgba[2].clamp(0.0, 1.0) * alpha;
                }
            }
            output.rgba[idx] = (rgb[0].clamp(0.0, 1.0) * 255.0).round() as u8;
            output.rgba[idx + 1] = (rgb[1].clamp(0.0, 1.0) * 255.0).round() as u8;
            output.rgba[idx + 2] = (rgb[2].clamp(0.0, 1.0) * 255.0).round() as u8;
        }
    }

    if output.png_bytes.is_some() {
        let mut png_out = Vec::new();
        {
            let mut encoder = Encoder::new(Cursor::new(&mut png_out), output.width, output.height);
            encoder.set_color(ColorType::Rgba);
            encoder.set_depth(BitDepth::Eight);
            let mut writer = encoder
                .write_header()
                .map_err(|err| RenderError::Backend(format!("png header failed: {err}")))?;
            writer
                .write_image_data(&output.rgba)
                .map_err(|err| RenderError::Backend(format!("png write failed: {err}")))?;
        }
        output.png_bytes = Some(png_out);
    }

    Ok(())
}
