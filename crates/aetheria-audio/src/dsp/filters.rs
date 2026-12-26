use aetheria_math::{canonicalize_f32, cos_f32, sin_f32};
use core::f32::consts::PI;

use super::{flush_denormal, sanitize_sample_rate};

const MIN_CUTOFF_HZ: f32 = 10.0;
const MAX_NYQUIST_RATIO: f32 = 0.45;
const MIN_Q: f32 = 0.1;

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
