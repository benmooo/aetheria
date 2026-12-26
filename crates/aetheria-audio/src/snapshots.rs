//! Deterministic audio mixer snapshots and pop-free bus parameter blending.

use aetheria_math::canonicalize_f32;
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

const MIN_GAIN: f32 = 0.0;
const MAX_GAIN: f32 = 2.0;
const MIN_LOWPASS_HZ: f32 = 20.0;
const MAX_LOWPASS_HZ: f32 = 20_000.0;
const MIN_REVERB_WET: f32 = 0.0;
const MAX_REVERB_WET: f32 = 1.0;

fn sanitize_clamped(value: f32, default: f32, min: f32, max: f32) -> f32 {
    if value.is_finite() {
        canonicalize_f32(value.clamp(min, max))
    } else {
        default
    }
}

fn lerp(a: f32, b: f32, t: f32) -> f32 {
    canonicalize_f32(a + (b - a) * t)
}

/// Captures mixer bus gain staging and global FX parameters for named mix states
/// (e.g., `"exploration"`, `"combat"`, `"paused_menu"`, `"underwater"`).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct MixerSnapshot {
    /// Human-readable snapshot identifier.
    pub id: String,
    /// Master bus gain (`0.0..=2.0`).
    pub master_gain: f32,
    /// Background music bus gain (`0.0..=2.0`).
    pub bgm_gain: f32,
    /// Sound effects bus gain (`0.0..=2.0`).
    pub sfx_gain: f32,
    /// UI sound bus gain (`0.0..=2.0`).
    pub ui_gain: f32,
    /// Global master low-pass filter cutoff in Hertz (`20.0..=20_000.0`).
    pub lowpass_cutoff_hz: f32,
    /// Global reverb wet send amount (`0.0..=1.0`).
    pub reverb_wet: f32,
}

impl Default for MixerSnapshot {
    fn default() -> Self {
        Self {
            id: "default".to_owned(),
            master_gain: 1.0,
            bgm_gain: 1.0,
            sfx_gain: 1.0,
            ui_gain: 1.0,
            lowpass_cutoff_hz: MAX_LOWPASS_HZ,
            reverb_wet: 0.0,
        }
    }
}

impl MixerSnapshot {
    /// Creates a new [`MixerSnapshot`] using defaults for FX fields, then sanitizes it.
    #[must_use]
    pub fn new(id: impl Into<String>) -> Self {
        Self {
            id: id.into(),
            ..Self::default()
        }
    }

    /// Returns a copy with non-finite values replaced by defaults and finite values
    /// clamped into safe audio ranges.
    #[must_use]
    pub fn sanitized(&self) -> Self {
        let def = Self::default();
        Self {
            id: self.id.clone(),
            master_gain: sanitize_clamped(self.master_gain, def.master_gain, MIN_GAIN, MAX_GAIN),
            bgm_gain: sanitize_clamped(self.bgm_gain, def.bgm_gain, MIN_GAIN, MAX_GAIN),
            sfx_gain: sanitize_clamped(self.sfx_gain, def.sfx_gain, MIN_GAIN, MAX_GAIN),
            ui_gain: sanitize_clamped(self.ui_gain, def.ui_gain, MIN_GAIN, MAX_GAIN),
            lowpass_cutoff_hz: sanitize_clamped(
                self.lowpass_cutoff_hz,
                def.lowpass_cutoff_hz,
                MIN_LOWPASS_HZ,
                MAX_LOWPASS_HZ,
            ),
            reverb_wet: sanitize_clamped(
                self.reverb_wet,
                def.reverb_wet,
                MIN_REVERB_WET,
                MAX_REVERB_WET,
            ),
        }
    }

    /// Deterministically interpolates between `self` and `other` at factor `t` clamped to `[0, 1]`.
    #[must_use]
    pub fn lerp_to(&self, other: &Self, t: f32) -> Self {
        let a = self.sanitized();
        let b = other.sanitized();
        let u = if t.is_finite() {
            t.clamp(0.0, 1.0)
        } else {
            0.0
        };
        let id = if u <= 0.0 {
            a.id
        } else if u >= 1.0 {
            b.id
        } else {
            format!("{}->{}", a.id, b.id)
        };
        Self {
            id,
            master_gain: lerp(a.master_gain, b.master_gain, u),
            bgm_gain: lerp(a.bgm_gain, b.bgm_gain, u),
            sfx_gain: lerp(a.sfx_gain, b.sfx_gain, u),
            ui_gain: lerp(a.ui_gain, b.ui_gain, u),
            lowpass_cutoff_hz: lerp(a.lowpass_cutoff_hz, b.lowpass_cutoff_hz, u),
            reverb_wet: lerp(a.reverb_wet, b.reverb_wet, u),
        }
    }
}

/// Deterministic blend controller smoothly crossfading between two [`MixerSnapshot`]s.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct AudioBusSnapshotBlend {
    /// Snapshot captured when the active transition started.
    pub from: MixerSnapshot,
    /// Target snapshot being blended toward.
    pub to: MixerSnapshot,
    /// Total transition duration in milliseconds.
    pub duration_ms: u32,
    /// Elapsed milliseconds into the current transition (`0..=duration_ms`).
    pub elapsed_ms: u32,
    /// Uses cubic smoothstep (`3t^2 - 2t^3`) when `true`, or linear interpolation when `false`.
    pub smoothstep: bool,
}

impl Default for AudioBusSnapshotBlend {
    fn default() -> Self {
        Self::new(MixerSnapshot::default())
    }
}

impl AudioBusSnapshotBlend {
    /// Initializes a settled blend holding `initial`.
    #[must_use]
    pub fn new(initial: MixerSnapshot) -> Self {
        let snap = initial.sanitized();
        Self {
            from: snap.clone(),
            to: snap,
            duration_ms: 0,
            elapsed_ms: 0,
            smoothstep: false,
        }
    }

    /// Configures whether blending uses smoothstep easing (`true`) or linear (`false`).
    #[must_use]
    pub const fn with_smoothstep(mut self, smoothstep: bool) -> Self {
        self.smoothstep = smoothstep;
        self
    }

    /// Begins a pop-free transition from the current interpolated state to `target`.
    pub fn start_transition(&mut self, target: MixerSnapshot, duration_ms: u32) {
        let start = self.current().sanitized();
        self.from = start;
        self.to = target.sanitized();
        self.duration_ms = duration_ms;
        self.elapsed_ms = 0;
    }

    /// Advances the transition clock by `dt_ms` milliseconds and returns the updated snapshot.
    pub fn advance_ms(&mut self, dt_ms: u32) -> MixerSnapshot {
        self.elapsed_ms = self.elapsed_ms.saturating_add(dt_ms).min(self.duration_ms);
        self.current()
    }

    /// Returns normalized raw progress in `[0.0, 1.0]`.
    #[must_use]
    pub fn progress(&self) -> f32 {
        if self.duration_ms == 0 {
            1.0
        } else {
            canonicalize_f32((self.elapsed_ms as f32 / self.duration_ms as f32).clamp(0.0, 1.0))
        }
    }

    /// Evaluates the current interpolated [`MixerSnapshot`].
    #[must_use]
    pub fn current(&self) -> MixerSnapshot {
        if self.is_complete() {
            return self.to.sanitized();
        }
        let t = self.progress();
        let u = if self.smoothstep {
            t * t * (3.0 - 2.0 * t)
        } else {
            t
        };
        self.from.lerp_to(&self.to, u)
    }

    /// Returns `true` when the active transition has reached its target snapshot.
    #[must_use]
    pub const fn is_complete(&self) -> bool {
        self.duration_ms == 0 || self.elapsed_ms >= self.duration_ms
    }
}
