//! Deterministic zero-asset procedural sound cue synthesis.
//!
//! Renders interleaved mono or stereo `f32` clips from declarative waveform, ADSR
//! envelope, frequency-sweep, pan, and seed parameters. No audio files, clocks, or
//! OS randomness are consulted; tonal phase accumulation uses `aetheria_math`'s
//! `libm`-backed `sin`/`cos` and noise uses an inline SplitMix64 generator seeded
//! from the explicit `seed` field, so identical parameters yield bit-identical output
//! on native and `wasm32-unknown-unknown`.

use aetheria_math::{canonicalize_f32, cos_f32, sin_f32};
use core::f32::consts::{FRAC_PI_4, TAU};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use crate::backend::AudioError;
use crate::bus_graph::AudioBusGraph;
use crate::bus_graph_types::AudioBusGraphError;
use crate::dsp::soft_limit;
use crate::mixer::DEFAULT_SAMPLE_RATE;

/// Minimum supported synthesis sample rate in Hz.
pub const MIN_SYNTH_SAMPLE_RATE: u32 = 8_000;
/// Maximum supported synthesis sample rate in Hz.
pub const MAX_SYNTH_SAMPLE_RATE: u32 = 192_000;
/// Maximum supported clip duration in milliseconds.
pub const MAX_SYNTH_DURATION_MS: u32 = 60_000;
/// Maximum supported linear synthesis gain.
pub const MAX_SYNTH_GAIN: f32 = 2.0;

/// Oscillator shape used by [`ProceduralSynth`].
#[derive(
    Copy, Clone, Debug, Eq, PartialEq, Ord, PartialOrd, Hash, Serialize, Deserialize, JsonSchema,
)]
#[serde(rename_all = "snake_case")]
pub enum SynthWaveform {
    /// Pure sine oscillator.
    Sine,
    /// Naive square oscillator (`+1` for first half-cycle, `-1` for second).
    Square,
    /// Triangle oscillator built from accumulated phase.
    Triangle,
    /// Rising sawtooth oscillator built from accumulated phase.
    Saw,
    /// Deterministic SplitMix64 noise seeded from `ProceduralSynth::seed`.
    Noise,
}

/// Linear attack/decay/sustain/release envelope.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct AdsrEnvelope {
    /// Attack ramp duration in milliseconds (`>= 0.0`).
    pub attack_ms: f32,
    /// Decay ramp duration in milliseconds (`>= 0.0`).
    pub decay_ms: f32,
    /// Sustain level in `0.0..=1.0`.
    pub sustain_level: f32,
    /// Release ramp duration in milliseconds (`>= 0.0`) ending at silence.
    pub release_ms: f32,
}

impl AdsrEnvelope {
    /// Creates an envelope description; call [`Self::validate`] or render to check bounds.
    #[must_use]
    pub const fn new(attack_ms: f32, decay_ms: f32, sustain_level: f32, release_ms: f32) -> Self {
        Self {
            attack_ms,
            decay_ms,
            sustain_level,
            release_ms,
        }
    }

    /// Validates finite, non-negative ramp times and a sustain level within `0.0..=1.0`.
    pub fn validate(&self) -> Result<(), AudioError> {
        let max_ms = MAX_SYNTH_DURATION_MS as f32;
        for (label, value) in [
            ("attack_ms", self.attack_ms),
            ("decay_ms", self.decay_ms),
            ("release_ms", self.release_ms),
        ] {
            if !value.is_finite() || value < 0.0 || value > max_ms {
                return Err(invalid_param(format!(
                    "envelope {label} must be finite within 0..={max_ms}, got {value}"
                )));
            }
        }
        if !self.sustain_level.is_finite() || !(0.0..=1.0).contains(&self.sustain_level) {
            return Err(invalid_param(format!(
                "envelope sustain_level must be finite within 0..=1, got {}",
                self.sustain_level
            )));
        }
        Ok(())
    }
}

impl Default for AdsrEnvelope {
    fn default() -> Self {
        Self::new(10.0, 60.0, 0.6, 120.0)
    }
}

/// Interleaved PCM clip produced by [`ProceduralSynth::render`].
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct SynthesizedClip {
    /// Sample rate in Hz.
    pub sample_rate: u32,
    /// Channel count (`1` = mono, `2` = stereo).
    pub channels: u16,
    /// Number of sample frames (one sample per channel per frame).
    pub frames: usize,
    /// Interleaved samples (`[L, R, L, R, ...]` for stereo, mono samples for mono).
    pub samples: Vec<f32>,
}

impl SynthesizedClip {
    /// Returns the root-mean-square amplitude across all stored samples.
    #[must_use]
    pub fn rms(&self) -> f32 {
        if self.samples.is_empty() {
            return 0.0;
        }
        let sum: f64 = self
            .samples
            .iter()
            .map(|&s| f64::from(s) * f64::from(s))
            .sum();
        let mean = sum / self.samples.len() as f64;
        canonicalize_f32(mean.sqrt() as f32)
    }

    /// Returns the largest absolute sample magnitude in the clip.
    #[must_use]
    pub fn peak(&self) -> f32 {
        self.samples
            .iter()
            .fold(0.0_f32, |acc, &s| acc.max(s.abs()))
    }

    /// Returns the RMS amplitude of a single channel, or `None` for an out-of-range channel.
    #[must_use]
    pub fn channel_rms(&self, channel: usize) -> Option<f32> {
        let channels = usize::from(self.channels);
        if channels == 0 || channel >= channels {
            return None;
        }
        let count = self.samples.len() / channels;
        if count == 0 {
            return Some(0.0);
        }
        let sum: f64 = self
            .samples
            .iter()
            .skip(channel)
            .step_by(channels)
            .map(|&s| f64::from(s) * f64::from(s))
            .sum();
        Some(canonicalize_f32((sum / count as f64).sqrt() as f32))
    }

    /// Encodes the clip as a canonical 16-bit PCM RIFF/WAVE byte buffer.
    #[must_use]
    pub fn to_wav_bytes(&self) -> Vec<u8> {
        let block_align = self.channels.saturating_mul(2);
        let byte_rate = self.sample_rate.saturating_mul(u32::from(block_align));
        let data_len = u32::try_from(self.samples.len().saturating_mul(2)).unwrap_or(u32::MAX);
        let riff_size = 36_u32.saturating_add(data_len);
        let mut bytes = Vec::with_capacity(44 + self.samples.len() * 2);
        bytes.extend_from_slice(b"RIFF");
        bytes.extend_from_slice(&riff_size.to_le_bytes());
        bytes.extend_from_slice(b"WAVE");
        bytes.extend_from_slice(b"fmt ");
        bytes.extend_from_slice(&16_u32.to_le_bytes());
        bytes.extend_from_slice(&1_u16.to_le_bytes());
        bytes.extend_from_slice(&self.channels.to_le_bytes());
        bytes.extend_from_slice(&self.sample_rate.to_le_bytes());
        bytes.extend_from_slice(&byte_rate.to_le_bytes());
        bytes.extend_from_slice(&block_align.to_le_bytes());
        bytes.extend_from_slice(&16_u16.to_le_bytes());
        bytes.extend_from_slice(b"data");
        bytes.extend_from_slice(&data_len.to_le_bytes());
        for &sample in &self.samples {
            let clamped = if sample.is_finite() {
                sample.clamp(-1.0, 1.0)
            } else {
                0.0
            };
            let quantized = (clamped * 32_767.0).round() as i16;
            bytes.extend_from_slice(&quantized.to_le_bytes());
        }
        bytes
    }

    /// Routes this clip through `graph` from `source_bus` and returns the master output.
    ///
    /// Mono clips are duplicated to both stereo channels before routing; the returned
    /// clip is always stereo with the same sample rate and frame count.
    ///
    /// # Errors
    /// Returns [`crate::bus_graph::AudioBusGraphError`] if the graph or route is invalid.
    pub fn route_through(
        &self,
        graph: &AudioBusGraph,
        source_bus: &str,
    ) -> Result<Self, AudioBusGraphError> {
        let frames: Vec<[f32; 2]> = if self.channels == 1 {
            self.samples.iter().map(|&s| [s, s]).collect()
        } else {
            self.samples
                .as_chunks::<2>()
                .0
                .iter()
                .map(|pair| [pair[0], pair[1]])
                .collect()
        };
        let mixed = graph.mix_source_stereo(source_bus, &frames)?;
        let mut samples = Vec::with_capacity(mixed.len() * 2);
        for frame in mixed {
            samples.push(frame[0]);
            samples.push(frame[1]);
        }
        Ok(Self {
            sample_rate: self.sample_rate,
            channels: 2,
            frames: self.frames,
            samples,
        })
    }
}

/// Declarative zero-asset sound cue synthesizer.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ProceduralSynth {
    /// Oscillator waveform.
    pub waveform: SynthWaveform,
    /// Amplitude envelope applied over the clip duration.
    pub envelope: AdsrEnvelope,
    /// Sweep start frequency in Hz (`1.0..=24000.0`).
    pub start_hz: f32,
    /// Sweep end frequency in Hz (`1.0..=24000.0`).
    pub end_hz: f32,
    /// Additional pitch multiplier (`0.01..=16.0`, default `1.0`).
    pub pitch: f32,
    /// Linear output gain (`0.0..=2.0`).
    pub gain: f32,
    /// Stereo pan in `-1.0..=1.0` (constant-power law; ignored for mono).
    pub pan: f32,
    /// Clip duration in milliseconds (`1..=60000`).
    pub duration_ms: u32,
    /// Output sample rate in Hz (`8000..=192000`).
    pub sample_rate: u32,
    /// Channel count (`1` = mono, `2` = stereo).
    pub channels: u16,
    /// Deterministic seed for noise and preset variation.
    pub seed: u64,
}

impl ProceduralSynth {
    /// Creates a cue with default envelope, gain `0.8`, center pan, stereo output, and
    /// [`DEFAULT_SAMPLE_RATE`].
    #[must_use]
    pub fn new(waveform: SynthWaveform, start_hz: f32, end_hz: f32, duration_ms: u32) -> Self {
        Self {
            waveform,
            envelope: AdsrEnvelope::default(),
            start_hz,
            end_hz,
            pitch: 1.0,
            gain: 0.8,
            pan: 0.0,
            duration_ms,
            sample_rate: DEFAULT_SAMPLE_RATE,
            channels: 2,
            seed: 0,
        }
    }

    /// Deterministic descending sine "laser" cue.
    #[must_use]
    pub fn laser(seed: u64) -> Self {
        Self::new(SynthWaveform::Sine, 1_800.0, 220.0, 220)
            .with_envelope(AdsrEnvelope::new(2.0, 40.0, 0.35, 80.0))
            .with_gain(0.8)
            .with_seed(seed)
    }

    /// Deterministic seeded noise "explosion" cue.
    #[must_use]
    pub fn explosion(seed: u64) -> Self {
        Self::new(SynthWaveform::Noise, 90.0, 40.0, 700)
            .with_envelope(AdsrEnvelope::new(5.0, 250.0, 0.25, 350.0))
            .with_gain(0.9)
            .with_seed(seed)
    }

    /// Deterministic rising triangle "pickup" cue.
    #[must_use]
    pub fn pickup(seed: u64) -> Self {
        Self::new(SynthWaveform::Triangle, 660.0, 1_320.0, 140)
            .with_envelope(AdsrEnvelope::new(3.0, 30.0, 0.5, 60.0))
            .with_gain(0.7)
            .with_seed(seed)
    }

    /// Deterministic short sine "UI blip" cue.
    #[must_use]
    pub fn ui_blip(seed: u64) -> Self {
        Self::new(SynthWaveform::Sine, 880.0, 880.0, 90)
            .with_envelope(AdsrEnvelope::new(1.0, 15.0, 0.4, 40.0))
            .with_gain(0.6)
            .with_seed(seed)
    }

    /// Replaces the waveform.
    #[must_use]
    pub const fn with_waveform(mut self, waveform: SynthWaveform) -> Self {
        self.waveform = waveform;
        self
    }

    /// Replaces the ADSR envelope.
    #[must_use]
    pub const fn with_envelope(mut self, envelope: AdsrEnvelope) -> Self {
        self.envelope = envelope;
        self
    }

    /// Replaces the sweep start and end frequencies.
    #[must_use]
    pub const fn with_sweep(mut self, start_hz: f32, end_hz: f32) -> Self {
        self.start_hz = start_hz;
        self.end_hz = end_hz;
        self
    }

    /// Replaces the pitch multiplier.
    #[must_use]
    pub const fn with_pitch(mut self, pitch: f32) -> Self {
        self.pitch = pitch;
        self
    }

    /// Replaces the linear output gain.
    #[must_use]
    pub const fn with_gain(mut self, gain: f32) -> Self {
        self.gain = gain;
        self
    }

    /// Replaces the stereo pan.
    #[must_use]
    pub const fn with_pan(mut self, pan: f32) -> Self {
        self.pan = pan;
        self
    }

    /// Replaces the clip duration in milliseconds.
    #[must_use]
    pub const fn with_duration_ms(mut self, duration_ms: u32) -> Self {
        self.duration_ms = duration_ms;
        self
    }

    /// Replaces the output sample rate.
    #[must_use]
    pub const fn with_sample_rate(mut self, sample_rate: u32) -> Self {
        self.sample_rate = sample_rate;
        self
    }

    /// Replaces the channel count (`1` = mono, `2` = stereo).
    #[must_use]
    pub const fn with_channels(mut self, channels: u16) -> Self {
        self.channels = channels;
        self
    }

    /// Replaces the deterministic noise seed.
    #[must_use]
    pub const fn with_seed(mut self, seed: u64) -> Self {
        self.seed = seed;
        self
    }

    /// Validates every synthesis parameter.
    pub fn validate(&self) -> Result<(), AudioError> {
        self.envelope.validate()?;
        for (label, hz) in [("start_hz", self.start_hz), ("end_hz", self.end_hz)] {
            if !hz.is_finite() || !(1.0..=24_000.0).contains(&hz) {
                return Err(invalid_param(format!(
                    "{label} must be finite within 1..=24000 Hz, got {hz}"
                )));
            }
        }
        if !self.pitch.is_finite() || !(0.01..=16.0).contains(&self.pitch) {
            return Err(invalid_param(format!(
                "pitch must be finite within 0.01..=16, got {}",
                self.pitch
            )));
        }
        if !self.gain.is_finite() || !(0.0..=MAX_SYNTH_GAIN).contains(&self.gain) {
            return Err(invalid_param(format!(
                "gain must be finite within 0..={MAX_SYNTH_GAIN}, got {}",
                self.gain
            )));
        }
        if !self.pan.is_finite() || !(-1.0..=1.0).contains(&self.pan) {
            return Err(invalid_param(format!(
                "pan must be finite within -1..=1, got {}",
                self.pan
            )));
        }
        if self.duration_ms == 0 || self.duration_ms > MAX_SYNTH_DURATION_MS {
            return Err(invalid_param(format!(
                "duration_ms must be within 1..={MAX_SYNTH_DURATION_MS}, got {}",
                self.duration_ms
            )));
        }
        if !(MIN_SYNTH_SAMPLE_RATE..=MAX_SYNTH_SAMPLE_RATE).contains(&self.sample_rate) {
            return Err(invalid_param(format!(
                "sample_rate must be within {MIN_SYNTH_SAMPLE_RATE}..={MAX_SYNTH_SAMPLE_RATE} Hz, got {}",
                self.sample_rate
            )));
        }
        if self.channels != 1 && self.channels != 2 {
            return Err(invalid_param(format!(
                "channels must be 1 (mono) or 2 (stereo), got {}",
                self.channels
            )));
        }
        Ok(())
    }

    /// Returns the exact frame count produced for the configured duration and sample rate.
    pub fn frame_count(&self) -> Result<usize, AudioError> {
        self.validate()?;
        let frames = u64::from(self.duration_ms) * u64::from(self.sample_rate) / 1_000;
        let frames = usize::try_from(frames)
            .map_err(|_| invalid_param("clip frame count exceeds platform address space"))?;
        if frames == 0 {
            return Err(invalid_param("duration yields zero audio frames"));
        }
        Ok(frames)
    }

    /// Synthesizes the configured cue without reading any external asset.
    ///
    /// # Errors
    /// Returns [`AudioError::InvalidParameter`] when any parameter is non-finite or out
    /// of range.
    pub fn render(&self) -> Result<SynthesizedClip, AudioError> {
        let frames = self.frame_count()?;
        let channels = usize::from(self.channels);
        let total = frames
            .checked_mul(channels)
            .ok_or_else(|| invalid_param("clip sample count overflow"))?;
        let mut samples = Vec::with_capacity(total);
        let pan_angle = (self.pan + 1.0) * FRAC_PI_4;
        let gain_l = cos_f32(pan_angle);
        let gain_r = sin_f32(pan_angle);
        let mut phase = 0.0_f64;
        let mut noise_state = self.seed ^ 0x9E37_79B9_7F4A_7C15;
        let sweep_span = if frames > 1 { (frames - 1) as f32 } else { 1.0 };
        for index in 0..frames {
            let envelope = envelope_level(&self.envelope, index, frames, self.sample_rate);
            let raw = match self.waveform {
                SynthWaveform::Sine => sin_f32(TAU * phase as f32),
                SynthWaveform::Square => {
                    if phase < 0.5 {
                        1.0
                    } else {
                        -1.0
                    }
                }
                SynthWaveform::Triangle => 1.0 - 4.0 * (phase as f32 - 0.5).abs(),
                SynthWaveform::Saw => 2.0 * phase as f32 - 1.0,
                SynthWaveform::Noise => next_noise(&mut noise_state),
            };
            let amplitude = canonicalize_f32(raw * envelope * self.gain);
            if self.channels == 2 {
                samples.push(soft_limit(canonicalize_f32(amplitude * gain_l)));
                samples.push(soft_limit(canonicalize_f32(amplitude * gain_r)));
            } else {
                samples.push(soft_limit(amplitude));
            }
            let sweep = index as f32 / sweep_span;
            let freq = (self.start_hz + (self.end_hz - self.start_hz) * sweep) * self.pitch;
            let increment = f64::from(freq) / f64::from(self.sample_rate);
            phase = (phase + increment).rem_euclid(1.0);
        }
        Ok(SynthesizedClip {
            sample_rate: self.sample_rate,
            channels: self.channels,
            frames,
            samples,
        })
    }

    /// Synthesizes the cue and routes it through `graph` from `source_bus` to master.
    ///
    /// # Errors
    /// Returns [`AudioError::InvalidParameter`] if synthesis parameters or the bus route
    /// are invalid.
    pub fn render_and_route(
        &self,
        graph: &AudioBusGraph,
        source_bus: &str,
    ) -> Result<SynthesizedClip, AudioError> {
        let clip = self.render()?;
        clip.route_through(graph, source_bus)
            .map_err(|err| invalid_param(err.to_string()))
    }
}

fn envelope_level(env: &AdsrEnvelope, index: usize, frames: usize, sample_rate: u32) -> f32 {
    let sr = sample_rate as f32;
    let attack_samples = env.attack_ms * sr / 1_000.0;
    let decay_samples = env.decay_ms * sr / 1_000.0;
    let release_samples = env.release_ms * sr / 1_000.0;
    let i = index as f32;
    let held = if attack_samples > 0.0 && i < attack_samples {
        i / attack_samples
    } else if decay_samples > 0.0 && i < attack_samples + decay_samples {
        let progress = (i - attack_samples) / decay_samples;
        1.0 + (env.sustain_level - 1.0) * progress
    } else {
        env.sustain_level
    };
    let release = if release_samples > 0.0 {
        let remaining = (frames - 1 - index) as f32 / release_samples;
        remaining.clamp(0.0, 1.0)
    } else if index + 1 >= frames {
        0.0
    } else {
        1.0
    };
    canonicalize_f32((held * release).clamp(0.0, 1.0))
}

fn next_noise(state: &mut u64) -> f32 {
    *state = state.wrapping_add(0x9E37_79B9_7F4A_7C15);
    let mut z = *state;
    z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
    z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
    z ^= z >> 31;
    let unit = ((z >> 40) as f32) / 16_777_216.0;
    canonicalize_f32(unit * 2.0 - 1.0)
}

fn invalid_param(message: impl Into<String>) -> AudioError {
    AudioError::InvalidParameter(message.into())
}
