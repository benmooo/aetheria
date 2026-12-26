use aetheria_audio::{
    AudioBackend, AudioBus, AudioError, AudioPlayRequest, NullAudioBackend, SoftwareMixerBackend,
    VoiceHandle,
};
use aetheria_perception::{DrawCmd, DrawLayer, DrawList, DrawShape, Rgba8};
use aetheria_render::{
    ParticleRingBuffer, PostFxConfig, PresentationState, RenderBackend, RenderOutput,
    RenderTargetConfig, SoftwareDrawListBackend,
};
#[cfg(feature = "wgpu-backend")]
use aetheria_render::{RenderScene, Tier2Backend};

use super::types::{PlayerConfig, RenderBackendChoice};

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
        _presentation: &PresentationState,
        postfx: &PostFxConfig,
    ) -> Result<RenderOutput, aetheria_render::RenderError> {
        match self {
            Self::Cpu(cpu) => {
                if postfx.enable_particles && particles.alive_count() > 0 {
                    let mut with_particles = list.clone();
                    append_particle_draw_cmds(&mut with_particles, particles);
                    cpu.render_draw_list(&with_particles)
                } else {
                    cpu.render_draw_list(list)
                }
            }
            #[cfg(feature = "wgpu-backend")]
            Self::Tier2(t2) => match t2.as_mut() {
                Tier2Backend::Wgpu(gpu) => {
                    let mut scene = RenderScene::from_draw_list(
                        list,
                        Some(_presentation),
                        postfx.enable_lighting,
                    );
                    if postfx.enable_particles {
                        scene.particle_instances =
                            particles.to_instances(DrawLayer::Sprites as u32);
                    }
                    gpu.render_scene(&scene)
                }
                Tier2Backend::Software(sw) => {
                    if postfx.enable_particles && particles.alive_count() > 0 {
                        let mut with_particles = list.clone();
                        append_particle_draw_cmds(&mut with_particles, particles);
                        sw.render_draw_list(&with_particles)
                    } else {
                        sw.render_draw_list(list)
                    }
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
