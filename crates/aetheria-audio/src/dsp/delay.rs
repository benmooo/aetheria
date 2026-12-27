//! Deterministic stereo circular-buffer delay line with feedback and wet/dry mix.

use aetheria_math::canonicalize_f32;

use super::{flush_denormal, sanitize_sample_rate};

/// Inclusive minimum configurable delay in milliseconds.
pub const MIN_DELAY_MS: f32 = 1.0;
/// Inclusive maximum configurable delay in milliseconds.
pub const MAX_DELAY_MS: f32 = 2_000.0;
/// Maximum sanitized feedback coefficient (`< 1.0` for guaranteed stability).
pub const MAX_DELAY_FEEDBACK: f32 = 0.95;

const DEFAULT_DELAY_MS: f32 = 250.0;
const DEFAULT_FEEDBACK: f32 = 0.35;
const DEFAULT_MIX: f32 = 0.35;

/// Deterministic stereo delay line with preallocated circular buffers.
///
/// The delay time is quantized to an integer sample count, so an impulse produces
/// an echo at exactly [`Self::delay_samples`] frames and repeats at integer multiples
/// with amplitude scaled by `feedback`. Both the delay and feedback paths are
/// deterministic and allocate nothing while processing.
#[derive(Clone, Debug, PartialEq)]
pub struct DelayLine {
    sample_rate: f32,
    max_delay_samples: usize,
    delay_samples: usize,
    feedback: f32,
    mix: f32,
    buffer_l: Vec<f32>,
    buffer_r: Vec<f32>,
    write_idx: usize,
}

impl DelayLine {
    /// Creates a stereo delay line calibrated for `sample_rate` Hz with capacity for
    /// delays up to `max_delay_ms` milliseconds (clamped to `1.0..=2000.0`).
    #[must_use]
    pub fn new(sample_rate: f32, max_delay_ms: f32) -> Self {
        let sr = sanitize_sample_rate(sample_rate);
        let max_ms = if max_delay_ms.is_finite() {
            max_delay_ms.clamp(MIN_DELAY_MS, MAX_DELAY_MS)
        } else {
            MAX_DELAY_MS
        };
        let max_delay_samples = ms_to_samples(max_ms, sr).max(1);
        let delay_samples = ms_to_samples(DEFAULT_DELAY_MS, sr).clamp(1, max_delay_samples);
        let buffer_len = max_delay_samples + 1;
        Self {
            sample_rate: sr,
            max_delay_samples,
            delay_samples,
            feedback: DEFAULT_FEEDBACK,
            mix: DEFAULT_MIX,
            buffer_l: vec![0.0; buffer_len],
            buffer_r: vec![0.0; buffer_len],
            write_idx: 0,
        }
    }

    /// Convenience constructor that also applies sanitized initial parameters.
    #[must_use]
    pub fn with_params(
        sample_rate: f32,
        max_delay_ms: f32,
        delay_ms: f32,
        feedback: f32,
        mix: f32,
    ) -> Self {
        let mut delay = Self::new(sample_rate, max_delay_ms);
        delay.set_params(delay_ms, feedback, mix);
        delay
    }

    /// Returns the sanitized calibration sample rate in Hz.
    #[must_use]
    pub const fn sample_rate(&self) -> f32 {
        self.sample_rate
    }

    /// Returns the effective integer delay in samples.
    #[must_use]
    pub const fn delay_samples(&self) -> usize {
        self.delay_samples
    }

    /// Returns the maximum supported integer delay in samples.
    #[must_use]
    pub const fn max_delay_samples(&self) -> usize {
        self.max_delay_samples
    }

    /// Returns the effective delay in milliseconds.
    #[must_use]
    pub fn delay_ms(&self) -> f32 {
        canonicalize_f32(self.delay_samples as f32 * 1_000.0 / self.sample_rate)
    }

    /// Returns the sanitized feedback coefficient in `0.0..=0.95`.
    #[must_use]
    pub const fn feedback(&self) -> f32 {
        self.feedback
    }

    /// Returns the sanitized wet mix in `0.0..=1.0`.
    #[must_use]
    pub const fn mix(&self) -> f32 {
        self.mix
    }

    /// Updates delay time, feedback, and wet/dry mix, clamping invalid values.
    ///
    /// Non-finite inputs fall back to `250 ms` (clamped to capacity), feedback `0.35`,
    /// and mix `0.35`. Feedback is clamped to `0.0..=0.95`, and delay to at least one
    /// sample and at most [`Self::max_delay_samples`].
    pub fn set_params(&mut self, delay_ms: f32, feedback: f32, mix: f32) {
        let ms = if delay_ms.is_finite() {
            delay_ms.clamp(MIN_DELAY_MS, MAX_DELAY_MS)
        } else {
            DEFAULT_DELAY_MS
        };
        let samples = ms_to_samples(ms, self.sample_rate).clamp(1, self.max_delay_samples);
        self.delay_samples = samples;
        self.feedback = canonicalize_f32(if feedback.is_finite() {
            feedback.clamp(0.0, MAX_DELAY_FEEDBACK)
        } else {
            DEFAULT_FEEDBACK
        });
        self.mix = canonicalize_f32(if mix.is_finite() {
            mix.clamp(0.0, 1.0)
        } else {
            DEFAULT_MIX
        });
    }

    /// Clears both delay buffers and resets the write cursor.
    pub fn reset(&mut self) {
        self.buffer_l.fill(0.0);
        self.buffer_r.fill(0.0);
        self.write_idx = 0;
    }

    /// Processes one stereo frame, returning the mixed output.
    pub fn process_stereo(&mut self, left: f32, right: f32) -> (f32, f32) {
        let in_l = clean_sample(left);
        let in_r = clean_sample(right);
        let len = self.buffer_l.len();
        let read_idx = (self.write_idx + len - self.delay_samples) % len;
        let delayed_l = self.buffer_l[read_idx];
        let delayed_r = self.buffer_r[read_idx];

        self.buffer_l[self.write_idx] = flush_denormal(in_l + self.feedback * delayed_l);
        self.buffer_r[self.write_idx] = flush_denormal(in_r + self.feedback * delayed_r);
        self.write_idx += 1;
        if self.write_idx >= len {
            self.write_idx = 0;
        }

        let dry = 1.0 - self.mix;
        let out_l = flush_denormal(in_l * dry + delayed_l * self.mix);
        let out_r = flush_denormal(in_r * dry + delayed_r * self.mix);
        (out_l, out_r)
    }

    /// Alias for [`Self::process_stereo`].
    pub fn process_frame(&mut self, left: f32, right: f32) -> (f32, f32) {
        self.process_stereo(left, right)
    }

    /// Processes a mono sample through both channels and returns the left output.
    pub fn process_mono(&mut self, sample: f32) -> f32 {
        self.process_stereo(sample, sample).0
    }
}

fn ms_to_samples(ms: f32, sample_rate: f32) -> usize {
    let samples = (ms * 0.001 * sample_rate).round();
    if samples.is_finite() && samples >= 0.0 {
        samples as usize
    } else {
        0
    }
}

#[inline]
fn clean_sample(value: f32) -> f32 {
    if value.is_finite() {
        canonicalize_f32(value)
    } else {
        0.0
    }
}
