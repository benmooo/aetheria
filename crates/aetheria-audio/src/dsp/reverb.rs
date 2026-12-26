use aetheria_math::{canonicalize_f32, exp_f32};

use super::{flush_denormal, sanitize_sample_rate};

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
        self.filter_store = flush_denormal(output * self.damp2 + self.filter_store * self.damp1);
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
fn ms_to_pole(ms: f32, sample_rate: f32) -> f32 {
    let clamped_ms = if ms.is_finite() { ms.max(0.1) } else { 10.0 };
    let tau_samples = (clamped_ms * 0.001) * sample_rate;
    canonicalize_f32(exp_f32(-1.0 / tau_samples.max(1.0)).clamp(0.0, 0.9999))
}
