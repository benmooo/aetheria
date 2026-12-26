//! Deterministic voice priority stealing and per-voice acoustic occlusion.

use aetheria_math::{canonicalize_f32, powf_f32};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use crate::backend::{AudioBus, VoiceHandle};
use crate::dsp::{BiquadFilterKind, StereoBiquadFilter};

/// Unoccluded low-pass cutoff frequency in Hz.
pub const OCCLUSION_OPEN_CUTOFF_HZ: f32 = 20_000.0;

/// Fully occluded (`1.0`) low-pass cutoff frequency in Hz.
pub const OCCLUSION_CLOSED_CUTOFF_HZ: f32 = 450.0;

/// Minimum linear gain multiplier at full occlusion (`1.0`).
pub const OCCLUSION_MIN_GAIN: f32 = 0.25;

/// Voice playback priority used for deterministic voice stealing when polyphony hits capacity.
#[derive(
    Copy,
    Clone,
    Debug,
    Default,
    Eq,
    PartialEq,
    Ord,
    PartialOrd,
    Hash,
    Serialize,
    Deserialize,
    JsonSchema,
)]
#[serde(rename_all = "snake_case")]
pub enum VoicePriority {
    /// Ambient / incidental sounds that yield first under polyphony pressure.
    Low = 0,
    /// Standard gameplay SFX (default).
    #[default]
    Normal = 1,
    /// Important combat/feedback cues and UI confirmations.
    High = 2,
    /// Mission-critical cues and music stems that should not be stolen by lower tiers.
    Critical = 3,
}

impl VoicePriority {
    /// Numeric priority rank (`0 = Low .. 3 = Critical`).
    #[inline]
    #[must_use]
    pub const fn rank(self) -> u8 {
        self as u8
    }

    /// Returns a sensible default priority for `bus`.
    #[inline]
    #[must_use]
    pub const fn default_for_bus(bus: AudioBus) -> Self {
        match bus {
            AudioBus::Master | AudioBus::Bgm | AudioBus::Ui => Self::High,
            AudioBus::Sfx => Self::Normal,
        }
    }
}

/// Optional priority and acoustic occlusion parameters when spawning a voice.
#[derive(Copy, Clone, Debug, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct VoicePlayOptions {
    /// Stealing priority tier for this voice.
    pub priority: VoicePriority,
    /// Acoustic occlusion factor in `0.0..=1.0` (`0.0` = clear, `1.0` = fully occluded).
    pub occlusion: f32,
}

impl VoicePlayOptions {
    /// Creates [`VoicePlayOptions`] with sanitized occlusion.
    #[must_use]
    pub fn new(priority: VoicePriority, occlusion: f32) -> Self {
        Self {
            priority,
            occlusion: sanitize_occlusion(occlusion),
        }
    }

    /// Overrides the voice priority tier.
    #[must_use]
    pub const fn with_priority(mut self, priority: VoicePriority) -> Self {
        self.priority = priority;
        self
    }

    /// Overrides the voice occlusion factor (`0.0..=1.0`).
    #[must_use]
    pub fn with_occlusion(mut self, occlusion: f32) -> Self {
        self.occlusion = sanitize_occlusion(occlusion);
        self
    }
}

/// Cumulative counters for deterministic priority voice stealing.
#[derive(Copy, Clone, Debug, Default, Eq, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct VoiceStealStats {
    /// Number of active voices evicted by an incoming voice of equal or higher priority.
    pub stolen_voices: u64,
    /// Number of incoming voices rejected because all active voices had strictly higher priority.
    pub rejected_voices: u64,
}

/// Clamps `occlusion` into `[0.0, 1.0]`, mapping non-finite inputs to `0.0`.
#[inline]
#[must_use]
pub fn sanitize_occlusion(occlusion: f32) -> f32 {
    if occlusion.is_finite() {
        canonicalize_f32(occlusion.clamp(0.0, 1.0))
    } else {
        0.0
    }
}

/// Computes linear gain attenuation for `occlusion` in `0.0..=1.0` (`1.0` -> `0.25`).
#[inline]
#[must_use]
pub fn occlusion_gain_multiplier(occlusion: f32) -> f32 {
    let occ = sanitize_occlusion(occlusion);
    canonicalize_f32(1.0 - (1.0 - OCCLUSION_MIN_GAIN) * occ)
}

/// Computes low-pass cutoff frequency in Hz for `occlusion` (`20 kHz` at `0.0`, `450 Hz` at `1.0`).
#[inline]
#[must_use]
pub fn occlusion_cutoff_hz(occlusion: f32) -> f32 {
    let occ = sanitize_occlusion(occlusion);
    let ratio = OCCLUSION_CLOSED_CUTOFF_HZ / OCCLUSION_OPEN_CUTOFF_HZ;
    canonicalize_f32(OCCLUSION_OPEN_CUTOFF_HZ * powf_f32(ratio, occ))
}

/// Per-voice runtime metadata for deterministic stealing and occlusion DSP.
#[derive(Copy, Clone, Debug)]
pub struct VoiceRuntimeMeta {
    /// Assigned opaque voice handle.
    pub handle: VoiceHandle,
    /// Priority tier used during voice stealing.
    pub priority: VoicePriority,
    /// Whether the underlying voice loops.
    pub looping: bool,
    /// Monotonic spawn sequence number (tie-breaker: oldest voice stolen first).
    pub seq: u64,
    /// Current sanitized occlusion in `0.0..=1.0`.
    pub occlusion: f32,
    /// Cached linear gain multiplier derived from `occlusion`.
    pub occlusion_gain: f32,
    /// Per-voice stereo biquad low-pass filter engaged when `occlusion > 0.0`.
    pub filter: StereoBiquadFilter,
}

impl VoiceRuntimeMeta {
    /// Constructs runtime metadata and initializes the per-voice occlusion filter.
    #[must_use]
    pub fn new(
        handle: VoiceHandle,
        priority: VoicePriority,
        looping: bool,
        seq: u64,
        occlusion: f32,
        sample_rate: u32,
    ) -> Self {
        let occ = sanitize_occlusion(occlusion);
        let cutoff = occlusion_cutoff_hz(occ);
        let filter = StereoBiquadFilter::low_pass(
            sample_rate as f32,
            cutoff,
            core::f32::consts::FRAC_1_SQRT_2,
        );
        Self {
            handle,
            priority,
            looping,
            seq,
            occlusion: occ,
            occlusion_gain: occlusion_gain_multiplier(occ),
            filter,
        }
    }

    /// Updates this voice's occlusion factor and low-pass filter cutoff.
    pub fn set_occlusion(&mut self, occlusion: f32) {
        let occ = sanitize_occlusion(occlusion);
        self.occlusion = occ;
        self.occlusion_gain = occlusion_gain_multiplier(occ);
        if occ <= 1e-4 {
            self.filter.reset();
        } else {
            self.filter.configure(
                BiquadFilterKind::LowPass,
                occlusion_cutoff_hz(occ),
                core::f32::consts::FRAC_1_SQRT_2,
            );
        }
    }

    /// Applies per-voice occlusion low-pass + gain attenuation to `(left, right)`.
    #[inline]
    pub fn process_sample(&mut self, left: f32, right: f32) -> (f32, f32) {
        if self.occlusion <= 1e-4 {
            return (left, right);
        }
        let (fl, fr) = self.filter.process_stereo(left, right);
        (fl * self.occlusion_gain, fr * self.occlusion_gain)
    }
}

/// Selects the deterministic victim index to steal when active voices are at capacity.
///
/// Chooses the voice with minimum `(priority, looping, seq)`. Returns `None` if every active
/// voice has strictly higher priority than `incoming_priority`.
#[must_use]
pub fn select_steal_victim(
    metas: &[VoiceRuntimeMeta],
    incoming_priority: VoicePriority,
) -> Option<usize> {
    let (idx, victim) = metas
        .iter()
        .enumerate()
        .min_by_key(|(_, m)| (m.priority, m.looping, m.seq))?;
    if victim.priority <= incoming_priority {
        Some(idx)
    } else {
        None
    }
}

/// Bounded-capacity voice pool tracker paired with runtime metadata.
pub(crate) struct VoiceSlotSpec {
    pub(crate) handle: VoiceHandle,
    pub(crate) looping: bool,
    pub(crate) options: VoicePlayOptions,
    pub(crate) sample_rate: u32,
    pub(crate) max_voices: usize,
}

/// Inserts `(voice, meta)` into lockstep `voices`/`metas`, stealing or rejecting if at capacity.
pub(crate) fn push_voice_slot<V>(
    voices: &mut Vec<V>,
    metas: &mut Vec<VoiceRuntimeMeta>,
    next_seq: &mut u64,
    stats: &mut VoiceStealStats,
    voice: V,
    spec: VoiceSlotSpec,
) -> bool {
    if voices.len() >= spec.max_voices {
        if let Some(pos) = select_steal_victim(metas, spec.options.priority) {
            voices.remove(pos);
            metas.remove(pos);
            stats.stolen_voices = stats.stolen_voices.saturating_add(1);
        } else {
            stats.rejected_voices = stats.rejected_voices.saturating_add(1);
            return false;
        }
    }
    let seq = *next_seq;
    *next_seq = next_seq.saturating_add(1);
    let meta = VoiceRuntimeMeta::new(
        spec.handle,
        spec.options.priority,
        spec.looping,
        seq,
        spec.options.occlusion,
        spec.sample_rate,
    );
    voices.push(voice);
    metas.push(meta);
    true
}

/// Retains matching slots across lockstep `voices` and `metas`.
pub(crate) fn retain_voice_slots<V>(
    voices: &mut Vec<V>,
    metas: &mut Vec<VoiceRuntimeMeta>,
    mut keep: impl FnMut(&V) -> bool,
) {
    let mut idx = 0usize;
    while idx < voices.len() {
        if keep(&voices[idx]) {
            idx += 1;
        } else {
            voices.remove(idx);
            metas.remove(idx);
        }
    }
}
