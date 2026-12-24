//! Pure safe Rust deterministic DSP building blocks for presentation-only audio mixing.
//!
//! Uses `aetheria_math` (`libm`-backed) transcendentals and canonicalized floats so output
//! buffers are reproducible across native and `wasm32-unknown-unknown` targets with zero
//! `unsafe` code.

use aetheria_math::{canonicalize_f32, cos_f32, exp_f32, sin_f32};
use core::f32::consts::PI;

const MIN_SAMPLE_RATE_HZ: f32 = 1_000.0;
const MIN_CUTOFF_HZ: f32 = 10.0;
const MAX_NYQUIST_RATIO: f32 = 0.45;
const MIN_Q: f32 = 0.1;
const DENORMAL_FLOOR: f32 = 1.0e-24;

/// Filter response mode for [`BiquadFilter`] and [`StereoBiquadFilter`].
#[derive(Copy, Clone, Debug, Default, Eq, PartialEq, Ord, PartialOrd, Hash)]
pub enum BiquadFilterKind {
    /// Passes frequencies below the cutoff and attenuates higher frequencies.
    #[default]
    LowPass,
    /// Passes frequencies above the cutoff and attenuates lower frequencies.
    HighPass,
}

/// Deterministic second-order IIR biquad filter (Transposed Direct Form II).
#[derive(Copy, Clone, Debug, PartialEq)]
pub struct BiquadFilter {
    kind: BiquadFilterKind,
    sample_rate: f32,
    cutoff_hz: f32,
    q: f32,
    b0: f32,
    b1: f32,
    b2: f32,
    a1: f32,
    a2: f32,
    z1: f32,
    z2: f32,
}

impl BiquadFilter {
    /// Creates a new low-pass [`BiquadFilter`].
    #[must_use]
    pub fn low_pass(sample_rate: f32, cutoff_hz: f32, q: f32) -> Self {
        let mut filter = Self::neutral(sample_rate);
        filter.configure(BiquadFilterKind::LowPass, cutoff_hz, q);
        filter
    }

    /// Creates a new high-pass [`BiquadFilter`].
    #[must_use]
    pub fn high_pass(sample_rate: f32, cutoff_hz: f32, q: f32) -> Self {
        let mut filter = Self::neutral(sample_rate);
        filter.configure(BiquadFilterKind::HighPass, cutoff_hz, q);
        filter
    }

    /// Creates a pass-through neutral filter at `sample_rate`.
    #[must_use]
    pub fn neutral(sample_rate: f32) -> Self {
        let sr = sanitize_sample_rate(sample_rate);
        Self {
            kind: BiquadFilterKind::LowPass,
            sample_rate: sr,
            cutoff_hz: sr * MAX_NYQUIST_RATIO,
            q: core::f32::consts::FRAC_1_SQRT_2,
            b0: 1.0,
            b1: 0.0,
            b2: 0.0,
            a1: 0.0,
            a2: 0.0,
            z1: 0.0,
            z2: 0.0,
        }
    }

    /// Recomputes filter coefficients using RBJ Audio EQ Cookbook formulas via `libm`.
    pub fn configure(&mut self, kind: BiquadFilterKind, cutoff_hz: f32, q: f32) {
        let max_cutoff = self.sample_rate * MAX_NYQUIST_RATIO;
        let clean_cutoff = if cutoff_hz.is_finite() {
            canonicalize_f32(cutoff_hz.clamp(MIN_CUTOFF_HZ, max_cutoff))
        } else {
            max_cutoff
        };
        let clean_q = if q.is_finite() {
            canonicalize_f32(q.max(MIN_Q))
        } else {
            core::f32::consts::FRAC_1_SQRT_2
        };

        let omega = 2.0 * PI * clean_cutoff / self.sample_rate;
        let sin_w = sin_f32(omega);
        let cos_w = cos_f32(omega);
        let alpha = sin_w / (2.0 * clean_q);
        let a0 = 1.0 + alpha;
        let inv_a0 = 1.0 / a0;

        let (b0, b1, b2) = match kind {
            BiquadFilterKind::LowPass => {
                let half = (1.0 - cos_w) * 0.5;
                (half * inv_a0, (1.0 - cos_w) * inv_a0, half * inv_a0)
            }
            BiquadFilterKind::HighPass => {
                let half = (1.0 + cos_w) * 0.5;
                (half * inv_a0, -(1.0 + cos_w) * inv_a0, half * inv_a0)
            }
        };
        let a1 = (-2.0 * cos_w) * inv_a0;
        let a2 = (1.0 - alpha) * inv_a0;

        self.kind = kind;
        self.cutoff_hz = clean_cutoff;
        self.q = clean_q;
        self.b0 = canonicalize_f32(b0);
        self.b1 = canonicalize_f32(b1);
        self.b2 = canonicalize_f32(b2);
        self.a1 = canonicalize_f32(a1);
        self.a2 = canonicalize_f32(a2);
    }

    /// Returns the configured filter mode.
    #[must_use]
    pub const fn kind(&self) -> BiquadFilterKind {
        self.kind
    }

    /// Returns the clamped cutoff frequency in Hz.
    #[must_use]
    pub const fn cutoff_hz(&self) -> f32 {
        self.cutoff_hz
    }

    /// Returns the clamped resonance `Q`.
    #[must_use]
    pub const fn q(&self) -> f32 {
        self.q
    }

    /// Returns the filter sample rate in Hz.
    #[must_use]
    pub const fn sample_rate(&self) -> f32 {
        self.sample_rate
    }

    /// Clears internal delay state (`z1`, `z2`).
    pub fn reset(&mut self) {
        self.z1 = 0.0;
        self.z2 = 0.0;
    }

    /// Processes a single mono sample deterministically.
    pub fn process_sample(&mut self, input: f32) -> f32 {
        let x = if input.is_finite() { input } else { 0.0 };
        let y = self.b0 * x + self.z1;
        let z1 = self.b1 * x - self.a1 * y + self.z2;
        let z2 = self.b2 * x - self.a2 * y;
        self.z1 = flush_denormal(z1);
        self.z2 = flush_denormal(z2);
        flush_denormal(y)
    }

    /// Processes a mono slice in-place.
    pub fn process_block(&mut self, samples: &mut [f32]) {
        for s in samples {
            *s = self.process_sample(*s);
        }
    }
}

/// Matched stereo pair of [`BiquadFilter`] instances.
#[derive(Copy, Clone, Debug, PartialEq)]
pub struct StereoBiquadFilter {
    left: BiquadFilter,
    right: BiquadFilter,
}

impl StereoBiquadFilter {
    /// Creates a stereo low-pass filter.
    #[must_use]
    pub fn low_pass(sample_rate: f32, cutoff_hz: f32, q: f32) -> Self {
        Self {
            left: BiquadFilter::low_pass(sample_rate, cutoff_hz, q),
            right: BiquadFilter::low_pass(sample_rate, cutoff_hz, q),
        }
    }

    /// Creates a stereo high-pass filter.
    #[must_use]
    pub fn high_pass(sample_rate: f32, cutoff_hz: f32, q: f32) -> Self {
        Self {
            left: BiquadFilter::high_pass(sample_rate, cutoff_hz, q),
            right: BiquadFilter::high_pass(sample_rate, cutoff_hz, q),
        }
    }

    /// Reconfigures both channels identically.
    pub fn configure(&mut self, kind: BiquadFilterKind, cutoff_hz: f32, q: f32) {
        self.left.configure(kind, cutoff_hz, q);
        self.right.configure(kind, cutoff_hz, q);
    }

    /// Returns the active cutoff frequency in Hz.
    #[must_use]
    pub const fn cutoff_hz(&self) -> f32 {
        self.left.cutoff_hz()
    }

    /// Returns the active filter mode.
    #[must_use]
    pub const fn kind(&self) -> BiquadFilterKind {
        self.left.kind()
    }

    /// Resets delay state on both channels.
    pub fn reset(&mut self) {
        self.left.reset();
        self.right.reset();
    }

    /// Processes a stereo sample pair `(left, right)`.
    pub fn process_stereo(&mut self, left: f32, right: f32) -> (f32, f32) {
        (
            self.left.process_sample(left),
            self.right.process_sample(right),
        )
    }
}

#[derive(Clone, Debug)]
struct CombFilter {
    buffer: Vec<f32>,
    idx: usize,
    filter_store: f32,
    feedback: f32,
    damp1: f32,
    damp2: f32,
}

impl CombFilter {
    fn new(len: usize, feedback: f32, damping: f32) -> Self {
        let mut comb = Self {
            buffer: vec![0.0; len.max(1)],
            idx: 0,
            filter_store: 0.0,
            feedback: 0.0,
            damp1: 0.0,
            damp2: 1.0,
        };
        comb.set_params(feedback, damping);
        comb
    }

    fn set_params(&mut self, feedback: f32, damping: f32) {
        self.feedback = canonicalize_f32(if feedback.is_finite() {
            feedback.clamp(0.0, 0.96)
        } else {
            0.0
        });
        let d = if damping.is_finite() {
            damping.clamp(0.0, 0.99)
        } else {
            0.2
        };
        self.damp1 = canonicalize_f32(d);
        self.damp2 = canonicalize_f32(1.0 - d);
    }

    fn reset(&mut self) {
        self.buffer.fill(0.0);
        self.idx = 0;
        self.filter_store = 0.0;
    }

    fn process(&mut self, input: f32) -> f32 {
        let output = self.buffer[self.idx];
        self.filter_store =
            flush_denormal(output * self.damp2 + self.filter_store * self.damp1);
        self.buffer[self.idx] = flush_denormal(input + self.filter_store * self.feedback);
        self.idx += 1;
        if self.idx >= self.buffer.len() {
            self.idx = 0;
        }
        output
    }
}

#[derive(Clone, Debug)]
struct AllPassFilter {
    buffer: Vec<f32>,
    idx: usize,
    feedback: f32,
}

impl AllPassFilter {
    fn new(len: usize, feedback: f32) -> Self {
        Self {
            buffer: vec![0.0; len.max(1)],
            idx: 0,
            feedback: canonicalize_f32(feedback.clamp(0.0, 0.85)),
        }
    }

    fn reset(&mut self) {
        self.buffer.fill(0.0);
        self.idx = 0;
    }

    fn process(&mut self, input: f32) -> f32 {
        let buffered = self.buffer[self.idx];
        let output = flush_denormal(-input + buffered);
        self.buffer[self.idx] = flush_denormal(input + buffered * self.feedback);
        self.idx += 1;
        if self.idx >= self.buffer.len() {
            self.idx = 0;
        }
        output
    }
}

/// Stereo Schroeder reverberator (4 parallel damped comb filters + 2 series all-pass filters).
///
/// Designed as a deterministic send/return effect with fixed-size delay lines scaled to the
/// requested sample rate.
#[derive(Clone, Debug)]
pub struct SchroederReverb {
    combs_l: [CombFilter; 4],
    combs_r: [CombFilter; 4],
    allpass_l: [AllPassFilter; 2],
    allpass_r: [AllPassFilter; 2],
    wet_mix: f32,
    sample_rate: f32,
}

impl SchroederReverb {
    /// Creates a new stereo [`SchroederReverb`] calibrated for `sample_rate` Hz.
    #[must_use]
    pub fn new(sample_rate: f32) -> Self {
        let sr = sanitize_sample_rate(sample_rate);
        let scale = sr / 44_100.0;
        let comb_base: [usize; 4] = [1_116, 1_188, 1_277, 1_356];
        let ap_base: [usize; 2] = [225, 556];
        let stereo_spread = ((23.0 * scale).round() as usize).max(1);

        let room_size = 0.78;
        let damping = 0.30;

        let make_comb = |base: usize, spread: usize| {
            let len = ((base as f32 * scale).round() as usize)
                .saturating_add(spread)
                .max(4);
            CombFilter::new(len, room_size, damping)
        };
        let make_ap = |base: usize, spread: usize| {
            let len = ((base as f32 * scale).round() as usize)
                .saturating_add(spread)
                .max(4);
            AllPassFilter::new(len, 0.5)
        };

        Self {
            combs_l: [
                make_comb(comb_base[0], 0),
                make_comb(comb_base[1], 0),
                make_comb(comb_base[2], 0),
                make_comb(comb_base[3], 0),
            ],
            combs_r: [
                make_comb(comb_base[0], stereo_spread),
                make_comb(comb_base[1], stereo_spread),
                make_comb(comb_base[2], stereo_spread),
                make_comb(comb_base[3], stereo_spread),
            ],
            allpass_l: [make_ap(ap_base[0], 0), make_ap(ap_base[1], 0)],
            allpass_r: [
                make_ap(ap_base[0], stereo_spread),
                make_ap(ap_base[1], stereo_spread),
            ],
            wet_mix: 0.25,
            sample_rate: sr,
        }
    }

    /// Updates reverb feedback (`room_size`), high-frequency `damping`, and `wet_mix` in `[0, 1]`.
    pub fn set_params(&mut self, room_size: f32, damping: f32, wet_mix: f32) {
        let fb = if room_size.is_finite() {
            room_size.clamp(0.0, 0.94)
        } else {
            0.78
        };
        let d = if damping.is_finite() {
            damping.clamp(0.0, 0.99)
        } else {
            0.30
        };
        for c in &mut self.combs_l {
            c.set_params(fb, d);
        }
        for c in &mut self.combs_r {
            c.set_params(fb, d);
        }
        self.wet_mix = canonicalize_f32(if wet_mix.is_finite() {
            wet_mix.clamp(0.0, 1.0)
        } else {
            0.25
        });
    }

    /// Returns the configured sample rate in Hz.
    #[must_use]
    pub const fn sample_rate(&self) -> f32 {
        self.sample_rate
    }

    /// Returns the configured wet return gain in `[0.0, 1.0]`.
    #[must_use]
    pub const fn wet_mix(&self) -> f32 {
        self.wet_mix
    }

    /// Clears all comb and all-pass delay lines.
    pub fn reset(&mut self) {
        for c in &mut self.combs_l {
            c.reset();
        }
        for c in &mut self.combs_r {
            c.reset();
        }
        for ap in &mut self.allpass_l {
            ap.reset();
        }
        for ap in &mut self.allpass_r {
            ap.reset();
        }
    }

    /// Processes a stereo send input and returns the scaled wet reverb signal `(wet_l, wet_r)`.
    pub fn process_send(&mut self, left: f32, right: f32) -> (f32, f32) {
        let l_in = if left.is_finite() { left } else { 0.0 };
        let r_in = if right.is_finite() { right } else { 0.0 };
        let mono = (l_in + r_in) * 0.125;

        let mut acc_l = 0.0;
        let mut acc_r = 0.0;
        for c in &mut self.combs_l {
            acc_l += c.process(mono);
        }
        for c in &mut self.combs_r {
            acc_r += c.process(mono);
        }
        for ap in &mut self.allpass_l {
            acc_l = ap.process(acc_l);
        }
        for ap in &mut self.allpass_r {
            acc_r = ap.process(acc_r);
        }
        (
            flush_denormal(acc_l * self.wet_mix),
            flush_denormal(acc_r * self.wet_mix),
        )
    }

    /// Processes a stereo signal as an insert effect, blending dry and wet using `wet_mix`.
    pub fn process_stereo(&mut self, left: f32, right: f32) -> (f32, f32) {
        let dry = 1.0 - self.wet_mix;
        let (wet_l, wet_r) = self.process_send(left, right);
        (
            flush_denormal(left * dry + wet_l),
            flush_denormal(right * dry + wet_r),
        )
    }
}

/// Deterministic envelope-following bus sidechain ducker.
///
/// Tracks the peak level of a key signal (e.g., SFX bus) and emits a gain multiplier in
/// `[min_gain, 1.0]` used to attenuate a target bus (e.g., BGM) during loud transients.
#[derive(Copy, Clone, Debug, PartialEq)]
pub struct SidechainDucker {
    sample_rate: f32,
    threshold: f32,
    depth: f32,
    attack_coeff: f32,
    release_coeff: f32,
    envelope: f32,
    current_gain: f32,
}

impl SidechainDucker {
    /// Creates a new [`SidechainDucker`] with sensible music-ducking defaults.
    #[must_use]
    pub fn new(sample_rate: f32) -> Self {
        let mut ducker = Self {
            sample_rate: sanitize_sample_rate(sample_rate),
            threshold: 0.12,
            depth: 0.55,
            attack_coeff: 0.0,
            release_coeff: 0.0,
            envelope: 0.0,
            current_gain: 1.0,
        };
        ducker.set_params(0.12, 0.55, 8.0, 220.0);
        ducker
    }

    /// Updates key `threshold`, maximum ducking `depth` in `[0.0, 1.0]`, and attack/release
    /// time constants in milliseconds.
    pub fn set_params(&mut self, threshold: f32, depth: f32, attack_ms: f32, release_ms: f32) {
        self.threshold = canonicalize_f32(if threshold.is_finite() {
            threshold.clamp(0.001, 1.0)
        } else {
            0.12
        });
        self.depth = canonicalize_f32(if depth.is_finite() {
            depth.clamp(0.0, 1.0)
        } else {
            0.55
        });
        self.attack_coeff = ms_to_pole(attack_ms, self.sample_rate);
        self.release_coeff = ms_to_pole(release_ms, self.sample_rate);
    }

    /// Returns the most recently computed gain multiplier in `[1.0 - depth, 1.0]`.
    #[must_use]
    pub const fn current_gain(&self) -> f32 {
        self.current_gain
    }

    /// Returns the current key envelope estimate.
    #[must_use]
    pub const fn envelope(&self) -> f32 {
        self.envelope
    }

    /// Resets envelope and restores unity gain.
    pub fn reset(&mut self) {
        self.envelope = 0.0;
        self.current_gain = 1.0;
    }

    /// Advances the envelope follower using stereo key samples and returns the ducking gain.
    pub fn process_gain(&mut self, key_left: f32, key_right: f32) -> f32 {
        let l = if key_left.is_finite() {
            key_left.abs()
        } else {
            0.0
        };
        let r = if key_right.is_finite() {
            key_right.abs()
        } else {
            0.0
        };
        let peak = l.max(r);
        let coeff = if peak > self.envelope {
            self.attack_coeff
        } else {
            self.release_coeff
        };
        self.envelope = flush_denormal(coeff * self.envelope + (1.0 - coeff) * peak);

        let target_gain = if self.envelope <= self.threshold {
            1.0
        } else {
            let over = ((self.envelope - self.threshold) / (1.0 - self.threshold).max(1e-4))
                .clamp(0.0, 1.0);
            1.0 - self.depth * over
        };
        self.current_gain = canonicalize_f32(target_gain.clamp(0.0, 1.0));
        self.current_gain
    }
}

/// Deterministic soft limiter mapping arbitrary finite samples smoothly into `[-1.0, 1.0]`.
#[inline]
#[must_use]
pub fn soft_limit(sample: f32) -> f32 {
    if !sample.is_finite() {
        return 0.0;
    }
    let abs = sample.abs();
    if abs <= 0.85 {
        canonicalize_f32(sample)
    } else {
        // Rational saturation knee keeping derivative continuous and strictly bounded in [-1, 1].
        let excess = abs - 0.85;
        let shaped = 0.85 + 0.15 * (excess / (0.15 + excess));
        canonicalize_f32(shaped.copysign(sample).clamp(-1.0, 1.0))
    }
}

#[inline]
fn sanitize_sample_rate(sample_rate: f32) -> f32 {
    if sample_rate.is_finite() {
        canonicalize_f32(sample_rate.max(MIN_SAMPLE_RATE_HZ))
    } else {
        44_100.0
    }
}

#[inline]
fn ms_to_pole(ms: f32, sample_rate: f32) -> f32 {
    let clamped_ms = if ms.is_finite() { ms.max(0.1) } else { 10.0 };
    let tau_samples = (clamped_ms * 0.001) * sample_rate;
    canonicalize_f32(exp_f32(-1.0 / tau_samples.max(1.0)).clamp(0.0, 0.9999))
}

#[inline]
fn flush_denormal(value: f32) -> f32 {
    if !value.is_finite() || value.abs() < DENORMAL_FLOOR {
        0.0
    } else {
        canonicalize_f32(value)
    }
}
