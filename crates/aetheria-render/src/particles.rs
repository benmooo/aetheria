//! Presentation-only particle emitter ring buffer with decoupled PRNG (ADR-0009 §3.3).
//!
//! Fed strictly downstream by [`aetheria_sim::PresentationCue`] / [`CueEvent::ParticleBurst`].
//! Its internal [`PresentationRng`] is completely decoupled from `aetheria-sim`'s `RngStream`,
//! guaranteeing zero impact on simulation `BLAKE3` state hashes.

use std::f32::consts::TAU;

use aetheria_math::canonicalize_f32;
use aetheria_sim::PresentationCue;
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use crate::batch::{GpuPrimitiveInstance, PrimitiveKind};
use crate::presentation::CueEvent;

/// Default ring buffer capacity (fixed memory, O(1) emit).
pub const DEFAULT_PARTICLE_CAPACITY: usize = 512;

/// Small, deterministic, zero-dependency PRNG strictly for cosmetic particles.
///
/// Uses SplitMix64; never touches `rand::thread_rng` or simulation `RngStream`.
#[derive(Copy, Clone, Debug, Eq, PartialEq, Serialize, Deserialize, JsonSchema)]
struct PresentationRng {
    state: u64,
}

impl PresentationRng {
    const fn new(seed: u64) -> Self {
        Self { state: seed }
    }

    fn next_u64(&mut self) -> u64 {
        self.state = self.state.wrapping_add(0x9E37_79B9_7F4A_7C15);
        let mut z = self.state;
        z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
        z ^ (z >> 31)
    }

    fn next_f32_01(&mut self) -> f32 {
        // Upper 24 bits mapped uniformly into `[0.0, 1.0)`.
        ((self.next_u64() >> 40) as f32) / ((1u32 << 24) as f32)
    }
}

/// Single cosmetic particle stored inside [`ParticleRingBuffer`].
#[derive(Copy, Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct Particle {
    /// World X position (Y-down).
    pub x: f32,
    /// World Y position (Y-down).
    pub y: f32,
    /// Velocity X (world units/sec).
    pub vx: f32,
    /// Velocity Y (world units/sec).
    pub vy: f32,
    /// Remaining lifetime in seconds.
    pub life: f32,
    /// Initial lifetime in seconds (`> 0.0`).
    pub max_life: f32,
    /// Visual circle radius in world units.
    pub radius: f32,
    /// Straight-alpha RGBA base color (`[0.0, 1.0]`).
    pub color: [f32; 4],
    /// Whether this ring-buffer slot is currently active.
    pub alive: bool,
}

impl Default for Particle {
    fn default() -> Self {
        Self {
            x: 0.0,
            y: 0.0,
            vx: 0.0,
            vy: 0.0,
            life: 0.0,
            max_life: 1.0,
            radius: 1.5,
            color: [1.0, 1.0, 1.0, 1.0],
            alive: false,
        }
    }
}

/// Fixed-capacity presentation-only particle ring buffer.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct ParticleRingBuffer {
    slots: Vec<Particle>,
    write_cursor: usize,
    rng: PresentationRng,
    drag: f32,
    gravity_y: f32,
}

impl Default for ParticleRingBuffer {
    fn default() -> Self {
        Self::new(DEFAULT_PARTICLE_CAPACITY, 0xA37E_21A0_2026_1222)
    }
}

impl ParticleRingBuffer {
    /// Creates a ring buffer holding at most `capacity` simultaneous particles,
    /// seeded with a presentation-only `seed` (independent from simulation RNG).
    #[must_use]
    pub fn new(capacity: usize, seed: u64) -> Self {
        let cap = capacity.max(1);
        Self {
            slots: vec![Particle::default(); cap],
            write_cursor: 0,
            rng: PresentationRng::new(seed),
            drag: 0.92,
            gravity_y: 18.0,
        }
    }

    /// Maximum number of live particles before oldest slots are overwritten.
    #[must_use]
    pub fn capacity(&self) -> usize {
        self.slots.len()
    }

    /// Number of currently alive particles.
    #[must_use]
    pub fn alive_count(&self) -> usize {
        self.slots.iter().filter(|p| p.alive).count()
    }

    /// Read-only slice over the underlying ring buffer storage.
    #[must_use]
    pub fn slots(&self) -> &[Particle] {
        &self.slots
    }

    /// Configures per-second exponential damping factor (`0.0..=1.0`).
    #[must_use]
    pub fn with_drag(mut self, drag: f32) -> Self {
        if drag.is_finite() {
            self.drag = canonicalize_f32(drag.clamp(0.0, 1.0));
        }
        self
    }

    /// Configures cosmetic downward acceleration in world units/sec² (Y-down).
    #[must_use]
    pub fn with_gravity_y(mut self, gravity_y: f32) -> Self {
        if gravity_y.is_finite() {
            self.gravity_y = canonicalize_f32(gravity_y);
        }
        self
    }

    /// Emits `count` cosmetic particles radially from `(x, y)` using the ring buffer
    /// write cursor (overwriting the oldest slots once full).
    pub fn emit_burst(&mut self, cue_id: &str, x: f32, y: f32, count: u32, color: [f32; 4]) {
        if count == 0 || !x.is_finite() || !y.is_finite() {
            return;
        }
        let clamped_count = count.min(self.slots.len() as u32);
        let speed_base = if cue_id.contains("explosion") || cue_id.contains("blast") {
            68.0
        } else {
            42.0
        };
        let cap = self.slots.len();
        for _ in 0..clamped_count {
            let angle = self.rng.next_f32_01() * TAU;
            let speed = speed_base * (0.35 + self.rng.next_f32_01() * 0.9);
            let max_life = 0.25 + self.rng.next_f32_01() * 0.45;
            let radius = 1.0 + self.rng.next_f32_01() * 2.0;

            let slot = &mut self.slots[self.write_cursor];
            *slot = Particle {
                x: canonicalize_f32(x),
                y: canonicalize_f32(y),
                vx: canonicalize_f32(angle.cos() * speed),
                vy: canonicalize_f32(angle.sin() * speed),
                life: canonicalize_f32(max_life),
                max_life: canonicalize_f32(max_life),
                radius: canonicalize_f32(radius),
                color,
                alive: true,
            };
            self.write_cursor = (self.write_cursor + 1) % cap;
        }
    }

    /// Consumes a mapped [`CueEvent`] and spawns particles only for [`CueEvent::ParticleBurst`].
    pub fn emit_from_cue_event(&mut self, event: &CueEvent) {
        if let CueEvent::ParticleBurst {
            cue_id,
            x,
            y,
            count,
        } = event
        {
            let color = particle_color_for_cue(cue_id);
            self.emit_burst(cue_id, *x, *y, *count, color);
        }
    }

    /// Directly ingests raw [`aetheria_sim::PresentationCue`]s, spawning bursts for
    /// non-SFX / non-shake cues (mirroring [`crate::PresentationState::ingest_cues`]).
    pub fn ingest_presentation_cues(&mut self, cues: &[PresentationCue]) {
        for cue in cues {
            if cue.cue_id.starts_with("sfx_")
                || cue.cue_id == "camera_shake"
                || cue.cue_id.starts_with("shake_")
            {
                continue;
            }
            let intensity = if cue.intensity.is_finite() {
                cue.intensity.max(0.0)
            } else {
                0.0
            };
            let count = (intensity * 4.0).clamp(1.0, 32.0) as u32;
            let color = particle_color_for_cue(&cue.cue_id);
            self.emit_burst(&cue.cue_id, cue.x, cue.y, count, color);
        }
    }

    /// Advances all live particles by `dt_secs` seconds.
    pub fn advance(&mut self, dt_secs: f32) {
        if !dt_secs.is_finite() || dt_secs <= 0.0 {
            return;
        }
        let dt = dt_secs.min(0.25);
        let damp = self.drag.powf(dt * 60.0);
        for p in &mut self.slots {
            if !p.alive {
                continue;
            }
            p.life -= dt;
            if p.life <= 0.0 {
                p.alive = false;
                p.life = 0.0;
                continue;
            }
            p.vy = canonicalize_f32(p.vy + self.gravity_y * dt);
            p.vx = canonicalize_f32(p.vx * damp);
            p.vy = canonicalize_f32(p.vy * damp);
            p.x = canonicalize_f32(p.x + p.vx * dt);
            p.y = canonicalize_f32(p.y + p.vy * dt);
        }
    }

    /// Clears all live particles without changing PRNG state or capacity.
    pub fn clear(&mut self) {
        for p in &mut self.slots {
            p.alive = false;
            p.life = 0.0;
        }
        self.write_cursor = 0;
    }

    /// Converts alive particles into instanced Uber-SDF circle primitives for `particle_pass`.
    #[must_use]
    pub fn to_instances(&self, layer_id: u32) -> Vec<GpuPrimitiveInstance> {
        let mut out = Vec::with_capacity(self.alive_count());
        for p in &self.slots {
            if !p.alive {
                continue;
            }
            let fade = (p.life / p.max_life.max(1e-4)).clamp(0.0, 1.0);
            let r = (p.radius * (0.4 + 0.6 * fade)).max(0.5);
            out.push(GpuPrimitiveInstance {
                center_half: [p.x, p.y, r, r],
                geom: [p.x, p.y, r, 0.0],
                color: [p.color[0], p.color[1], p.color[2], p.color[3] * fade],
                emissive: [p.color[0], p.color[1], p.color[2], fade * 1.1],
                uv_rect: [0.0, 0.0, 1.0, 1.0],
                params: [0.0, r, 0.0, 1.0],
                meta: [PrimitiveKind::Circle as u32, layer_id, 0, 0],
            });
        }
        out
    }
}

fn particle_color_for_cue(cue_id: &str) -> [f32; 4] {
    if cue_id.contains("spark") || cue_id.contains("hit") {
        [1.0, 0.85, 0.35, 1.0]
    } else if cue_id.contains("heal") || cue_id.contains("pickup") {
        [0.35, 1.0, 0.55, 1.0]
    } else if cue_id.contains("death") || cue_id.contains("blood") || cue_id.contains("violation") {
        [1.0, 0.25, 0.45, 1.0]
    } else if cue_id.contains("dust") || cue_id.contains("dash") {
        [0.82, 0.86, 0.92, 0.75]
    } else {
        [0.65, 0.88, 1.0, 0.95]
    }
}
