//! Purely downstream [`PresentationCue`] consumer (outside `BLAKE3` state hashing).

use aetheria_math::canonicalize_f32;
use aetheria_sim::PresentationCue;
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

/// Cosmetic event emitted to audio/visual layers from authoritative [`PresentationCue`]s.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
pub enum CueEvent {
    /// Sound-effect playback trigger.
    AudioSfx {
        /// Sound identifier (e.g., `"sfx_pulse_fire"`).
        cue_id: String,
        /// World X position (Y-down).
        x: f32,
        /// World Y position (Y-down).
        y: f32,
        /// Playback gain multiplier (`>= 0.0`).
        gain: f32,
    },
    /// Transient camera shake impulse.
    ScreenShake {
        /// Peak shake amplitude in world units.
        amplitude: f32,
        /// Nominal duration in rendered frames.
        duration_frames: u32,
    },
    /// Cosmetic particle burst trigger.
    ParticleBurst {
        /// Particle effect identifier (e.g., `"spark_hit"`).
        cue_id: String,
        /// Burst origin X position (Y-down).
        x: f32,
        /// Burst origin Y position (Y-down).
        y: f32,
        /// Approximate cosmetic particle count.
        count: u32,
    },
}

/// Active cosmetic particle tracked strictly on the presentation side.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct ActiveParticle {
    /// Effect identifier.
    pub cue_id: String,
    /// World X coordinate.
    pub x: f32,
    /// World Y coordinate.
    pub y: f32,
    /// Remaining visual lifetime in rendered frames.
    pub remaining_frames: u32,
}

/// Downstream presentation state (screen shake, camera smoothing, cosmetic particles, SFX).
///
/// Lives completely outside `aetheria-sim` and never contributes to `BLAKE3` state hashes.
#[derive(Clone, Debug, PartialEq)]
pub struct PresentationState {
    shake_amplitude: f32,
    shake_decay: f32,
    camera_x: f32,
    camera_y: f32,
    camera_smoothing: f32,
    particles: Vec<ActiveParticle>,
    sfx_queue: Vec<CueEvent>,
}

impl Default for PresentationState {
    fn default() -> Self {
        Self::new()
    }
}

impl PresentationState {
    /// Creates a new [`PresentationState`] with sensible default decay and camera smoothing.
    #[must_use]
    pub const fn new() -> Self {
        Self {
            shake_amplitude: 0.0,
            shake_decay: 0.85,
            camera_x: 0.0,
            camera_y: 0.0,
            camera_smoothing: 0.25,
            particles: Vec::new(),
            sfx_queue: Vec::new(),
        }
    }

    /// Configures per-frame multiplicative screen-shake decay (`[0.0, 1.0)`).
    #[must_use]
    pub fn with_shake_decay(mut self, decay: f32) -> Self {
        if decay.is_finite() {
            self.shake_decay = canonicalize_f32(decay.clamp(0.0, 0.999));
        }
        self
    }

    /// Configures exponential camera smoothing factor (`(0.0, 1.0]`).
    #[must_use]
    pub fn with_camera_smoothing(mut self, smoothing: f32) -> Self {
        if smoothing.is_finite() {
            self.camera_smoothing = canonicalize_f32(smoothing.clamp(0.0, 1.0));
        }
        self
    }

    /// Current decaying screen-shake amplitude.
    #[inline]
    pub const fn shake_amplitude(&self) -> f32 {
        self.shake_amplitude
    }

    /// Current smoothed camera target position `(x, y)`.
    #[inline]
    pub const fn camera_pos(&self) -> (f32, f32) {
        (self.camera_x, self.camera_y)
    }

    /// Number of active cosmetic particles.
    #[inline]
    pub fn particle_count(&self) -> usize {
        self.particles.len()
    }

    /// Active cosmetic particle slice.
    #[inline]
    pub fn particles(&self) -> &[ActiveParticle] {
        &self.particles
    }

    /// Maps authoritative [`PresentationCue`] events into downstream cosmetic [`CueEvent`]s.
    pub fn ingest_cues(&mut self, cues: &[PresentationCue]) -> Vec<CueEvent> {
        let mut emitted = Vec::new();
        for cue in cues {
            let x = if cue.x.is_finite() {
                canonicalize_f32(cue.x)
            } else {
                0.0
            };
            let y = if cue.y.is_finite() {
                canonicalize_f32(cue.y)
            } else {
                0.0
            };
            let intensity = if cue.intensity.is_finite() {
                canonicalize_f32(cue.intensity.max(0.0))
            } else {
                0.0
            };

            if cue.cue_id.starts_with("sfx_") {
                let ev = CueEvent::AudioSfx {
                    cue_id: cue.cue_id.clone(),
                    x,
                    y,
                    gain: intensity,
                };
                self.sfx_queue.push(ev.clone());
                emitted.push(ev);
            } else if cue.cue_id == "camera_shake" || cue.cue_id.starts_with("shake_") {
                self.shake_amplitude = canonicalize_f32(self.shake_amplitude.max(intensity));
                emitted.push(CueEvent::ScreenShake {
                    amplitude: intensity,
                    duration_frames: 12,
                });
            } else {
                let count = (intensity * 4.0).clamp(1.0, 32.0) as u32;
                self.particles.push(ActiveParticle {
                    cue_id: cue.cue_id.clone(),
                    x,
                    y,
                    remaining_frames: 18,
                });
                emitted.push(CueEvent::ParticleBurst {
                    cue_id: cue.cue_id.clone(),
                    x,
                    y,
                    count,
                });
            }
        }
        emitted
    }

    /// Advances purely visual decay, particle lifetimes, and camera smoothing by one frame.
    pub fn advance_frame(&mut self, target_camera_x: f32, target_camera_y: f32) {
        self.shake_amplitude = canonicalize_f32(self.shake_amplitude * self.shake_decay);
        if self.shake_amplitude < 0.01 {
            self.shake_amplitude = 0.0;
        }

        if target_camera_x.is_finite() {
            self.camera_x = canonicalize_f32(
                self.camera_x + (target_camera_x - self.camera_x) * self.camera_smoothing,
            );
        }
        if target_camera_y.is_finite() {
            self.camera_y = canonicalize_f32(
                self.camera_y + (target_camera_y - self.camera_y) * self.camera_smoothing,
            );
        }

        self.particles.retain_mut(|p| {
            if p.remaining_frames > 0 {
                p.remaining_frames -= 1;
            }
            p.remaining_frames > 0
        });
    }

    /// Drains queued audio SFX events for downstream audio playback.
    pub fn drain_sfx(&mut self) -> Vec<CueEvent> {
        std::mem::take(&mut self.sfx_queue)
    }
}
