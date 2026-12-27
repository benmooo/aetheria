//! Ordered deterministic audio effect chain for live mixer inserts.

use aetheria_math::canonicalize_f32;

use super::{DelayLine, ParametricEq, sanitize_sample_rate};

/// One effect stage inside an [`AudioEffectChain`].
///
/// Each stage owns its own sample-rate calibration; the chain processes stages in
/// insertion order without resampling. Construct stages with the mixer's sample rate
/// for correct frequency/delay times.
#[derive(Clone, Debug, PartialEq)]
pub enum AudioEffectStage {
    /// Multi-band parametric equalizer stage.
    ParametricEq(ParametricEq),
    /// Stereo feedback delay line stage.
    DelayLine(DelayLine),
}

impl AudioEffectStage {
    /// Returns the stage's calibration sample rate in Hz.
    #[must_use]
    pub const fn sample_rate(&self) -> f32 {
        match self {
            Self::ParametricEq(eq) => eq.sample_rate(),
            Self::DelayLine(delay) => delay.sample_rate(),
        }
    }

    /// Clears internal delay/filter state without changing parameters.
    pub fn reset(&mut self) {
        match self {
            Self::ParametricEq(eq) => eq.reset(),
            Self::DelayLine(delay) => delay.reset(),
        }
    }

    /// Processes one stereo frame through this stage.
    pub fn process_stereo(&mut self, left: f32, right: f32) -> (f32, f32) {
        match self {
            Self::ParametricEq(eq) => eq.process_stereo(left, right),
            Self::DelayLine(delay) => delay.process_stereo(left, right),
        }
    }
}

/// Ordered deterministic chain of stereo effects.
///
/// The chain stores stages in a `Vec` and iterates them in insertion order, so its
/// output is fully deterministic and allocation-free while processing. Every stage
/// keeps its own calibration sample rate; construct stages with the mixer/synth sample
/// rate to get the expected equalizer frequencies and delay times.
#[derive(Clone, Debug, PartialEq)]
pub struct AudioEffectChain {
    sample_rate: f32,
    stages: Vec<AudioEffectStage>,
    bypassed: bool,
}

impl AudioEffectChain {
    /// Creates an empty chain nominally calibrated for `sample_rate` Hz.
    #[must_use]
    pub fn new(sample_rate: f32) -> Self {
        Self {
            sample_rate: sanitize_sample_rate(sample_rate),
            stages: Vec::new(),
            bypassed: false,
        }
    }

    /// Returns the chain's nominal calibration sample rate in Hz.
    #[must_use]
    pub const fn sample_rate(&self) -> f32 {
        self.sample_rate
    }

    /// Appends a stage to the end of the chain.
    pub fn push(&mut self, stage: AudioEffectStage) -> &mut Self {
        self.stages.push(stage);
        self
    }

    /// Appends a [`ParametricEq`] stage.
    pub fn push_eq(&mut self, eq: ParametricEq) -> &mut Self {
        self.push(AudioEffectStage::ParametricEq(eq))
    }

    /// Appends a [`DelayLine`] stage.
    pub fn push_delay(&mut self, delay: DelayLine) -> &mut Self {
        self.push(AudioEffectStage::DelayLine(delay))
    }

    /// Returns the number of stages in the chain.
    #[must_use]
    pub fn len(&self) -> usize {
        self.stages.len()
    }

    /// Returns `true` when the chain has no stages.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.stages.is_empty()
    }

    /// Returns all stages in processing order.
    #[must_use]
    pub fn stages(&self) -> &[AudioEffectStage] {
        &self.stages
    }

    /// Returns a mutable view of all stages in processing order.
    pub fn stages_mut(&mut self) -> &mut [AudioEffectStage] {
        &mut self.stages
    }

    /// Removes all stages while retaining allocated capacity.
    pub fn clear(&mut self) {
        self.stages.clear();
    }

    /// When bypassed, processing returns sanitized input and internal state is not advanced.
    pub fn set_bypassed(&mut self, bypassed: bool) {
        self.bypassed = bypassed;
    }

    /// Returns `true` when the chain is bypassed.
    #[must_use]
    pub const fn is_bypassed(&self) -> bool {
        self.bypassed
    }

    /// Clears internal state of every stage, preserving stage order and bypass flag.
    pub fn reset(&mut self) {
        for stage in &mut self.stages {
            stage.reset();
        }
    }

    /// Processes one stereo frame through all stages in insertion order.
    pub fn process_stereo(&mut self, left: f32, right: f32) -> (f32, f32) {
        let mut l = clean_sample(left);
        let mut r = clean_sample(right);
        if self.bypassed {
            return (l, r);
        }
        for stage in &mut self.stages {
            let (nl, nr) = stage.process_stereo(l, r);
            l = nl;
            r = nr;
        }
        (canonicalize_f32(l), canonicalize_f32(r))
    }

    /// Alias for [`Self::process_stereo`].
    pub fn process_frame(&mut self, left: f32, right: f32) -> (f32, f32) {
        self.process_stereo(left, right)
    }

    /// Processes one mono sample as a dual-mono frame and returns the left output.
    pub fn process_mono(&mut self, sample: f32) -> f32 {
        self.process_stereo(sample, sample).0
    }

    /// Processes interleaved stereo samples in place.
    ///
    /// Complete stereo pairs are processed as frames; if `samples` has odd length, the
    /// trailing sample is processed as a mono frame through the same chain.
    pub fn process_interleaved(&mut self, samples: &mut [f32]) {
        let mut idx = 0;
        while idx + 1 < samples.len() {
            let (l, r) = self.process_stereo(samples[idx], samples[idx + 1]);
            samples[idx] = l;
            samples[idx + 1] = r;
            idx += 2;
        }
        if idx < samples.len() {
            samples[idx] = self.process_mono(samples[idx]);
        }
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
