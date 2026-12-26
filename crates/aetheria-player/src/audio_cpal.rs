//! Native `cpal` stereo `f32` audio output sink (`native-audio` feature).
//!
//! Uses a bounded pure-safe [`StereoRingBuffer`] bridging [`crate::AudioOutputSink`] on the
//! main loop thread to the high-priority `cpal` output callback thread with click-free
//! underrun fade-to-silence.

use std::collections::VecDeque;
use std::sync::{Arc, Mutex};

use aetheria_audio::{AudioError, DEFAULT_SAMPLE_RATE};
use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};
use cpal::{FromSample, Sample, SampleFormat, SizedSample, Stream, StreamConfig};

use crate::host::AudioOutputSink;

/// Default audio ring buffer depth in milliseconds (~150 ms).
pub const DEFAULT_RING_BUFFER_MS: u32 = 150;

/// Pure-safe bounded interleaved stereo `f32` ring buffer with smooth underrun decay.
#[derive(Clone, Debug)]
pub struct StereoRingBuffer {
    inner: Arc<Mutex<RingState>>,
    capacity_samples: usize,
}

#[derive(Debug)]
struct RingState {
    samples: VecDeque<f32>,
    last_l: f32,
    last_r: f32,
}

impl StereoRingBuffer {
    /// Creates a new stereo ring buffer capped at `capacity_frames` stereo sample frames.
    #[must_use]
    pub fn new(capacity_frames: usize) -> Self {
        let capacity_samples = capacity_frames.max(64) * 2;
        Self {
            inner: Arc::new(Mutex::new(RingState {
                samples: VecDeque::with_capacity(capacity_samples),
                last_l: 0.0,
                last_r: 0.0,
            })),
            capacity_samples,
        }
    }

    /// Returns the hard capacity in interleaved `f32` samples (`2 * frames`).
    #[must_use]
    pub const fn capacity_samples(&self) -> usize {
        self.capacity_samples
    }

    /// Returns the number of interleaved `f32` samples currently queued.
    #[must_use]
    pub fn len(&self) -> usize {
        self.inner.lock().map_or(0, |s| s.samples.len())
    }

    /// Returns `true` when no samples are queued.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }

    /// Appends interleaved stereo `f32` samples (`[L0, R0, ...]`), dropping the oldest frames
    /// if the queue exceeds `capacity_samples` to keep latency bounded.
    pub fn push_interleaved(&self, data: &[f32]) -> usize {
        let usable = (data.len() / 2) * 2;
        if usable == 0 {
            return 0;
        }
        let slice = if usable > self.capacity_samples {
            &data[usable - self.capacity_samples..usable]
        } else {
            &data[..usable]
        };
        let Ok(mut state) = self.inner.lock() else {
            return 0;
        };
        let overflow = state
            .samples
            .len()
            .saturating_add(slice.len())
            .saturating_sub(self.capacity_samples);
        if overflow > 0 {
            let drop_count = (overflow + 1) & !1;
            let to_drop = drop_count.min(state.samples.len());
            for _ in 0..to_drop {
                let _ = state.samples.pop_front();
            }
        }
        for &s in slice {
            let clean = if s.is_finite() {
                s.clamp(-1.0, 1.0)
            } else {
                0.0
            };
            state.samples.push_back(clean);
        }
        slice.len()
    }

    /// Drains interleaved stereo samples into `out`, decaying smoothly toward silence on underrun.
    pub fn drain_into_stereo(&self, out: &mut [f32], channels: usize) {
        let ch = channels.max(1);
        let Ok(mut state) = self.inner.lock() else {
            out.fill(0.0);
            return;
        };
        for frame in out.chunks_mut(ch) {
            let (l, r) = match (state.samples.pop_front(), state.samples.pop_front()) {
                (Some(l), Some(r)) => {
                    state.last_l = l;
                    state.last_r = r;
                    (l, r)
                }
                _ => {
                    state.last_l *= 0.985;
                    state.last_r *= 0.985;
                    if state.last_l.abs() < 1e-5 {
                        state.last_l = 0.0;
                    }
                    if state.last_r.abs() < 1e-5 {
                        state.last_r = 0.0;
                    }
                    (state.last_l, state.last_r)
                }
            };
            if ch == 1 {
                frame[0] = 0.5 * (l + r);
            } else {
                frame[0] = l;
                frame[1] = r;
                for extra in &mut frame[2..] {
                    *extra = 0.0;
                }
            }
        }
    }
}

/// Real OS audio output sink backed by `cpal` (`f32`/`i16`/`u16` output streams).
pub struct CpalAudioSink {
    sample_rate: u32,
    channels: usize,
    device_name: String,
    ring: StereoRingBuffer,
    _stream: Stream,
}

impl CpalAudioSink {
    /// Opens the system default output device and starts playback immediately.
    pub fn try_open() -> Result<Self, AudioError> {
        let host = cpal::default_host();
        let device = host
            .default_output_device()
            .ok_or_else(|| AudioError::Backend("no default audio output device".to_string()))?;
        let device_name = device
            .description()
            .map(|d| d.name().to_string())
            .unwrap_or_else(|_| "default".to_string());

        let supported = device
            .default_output_config()
            .map_err(|err| AudioError::Backend(format!("default_output_config failed: {err}")))?;
        let sample_format = supported.sample_format();
        let config: StreamConfig = supported.into();
        let sample_rate = config.sample_rate.max(1_000);
        let channels = usize::from(config.channels.max(1));

        let ring_frames = ((sample_rate as u64) * u64::from(DEFAULT_RING_BUFFER_MS) / 1_000)
            .max(256) as usize;
        let ring = StereoRingBuffer::new(ring_frames);

        let err_fn = |err| {
            eprintln!("[aetheria-player] audio stream error: {err}");
        };

        let stream = match sample_format {
            SampleFormat::F32 => {
                build_typed_output_stream::<f32>(&device, config, ring.clone(), channels, err_fn)?
            }
            SampleFormat::I16 => {
                build_typed_output_stream::<i16>(&device, config, ring.clone(), channels, err_fn)?
            }
            SampleFormat::U16 => {
                build_typed_output_stream::<u16>(&device, config, ring.clone(), channels, err_fn)?
            }
            other => {
                return Err(AudioError::Backend(format!(
                    "unsupported output sample format: {other:?}"
                )));
            }
        };

        stream
            .play()
            .map_err(|err| AudioError::Backend(format!("failed starting audio stream: {err}")))?;

        Ok(Self {
            sample_rate,
            channels,
            device_name,
            ring,
            _stream: stream,
        })
    }

    /// Returns the human-readable output device name.
    #[must_use]
    pub fn device_name(&self) -> &str {
        &self.device_name
    }

    /// Returns the negotiated output channel count.
    #[must_use]
    pub const fn channels(&self) -> usize {
        self.channels
    }
}

impl AudioOutputSink for CpalAudioSink {
    fn sample_rate(&self) -> u32 {
        self.sample_rate
    }

    fn write_stereo_f32(&mut self, interleaved_pcm: &[f32]) -> Result<(), AudioError> {
        let _ = self.ring.push_interleaved(interleaved_pcm);
        Ok(())
    }
}

fn build_typed_output_stream<T>(
    device: &cpal::Device,
    config: StreamConfig,
    ring: StereoRingBuffer,
    channels: usize,
    err_fn: impl FnMut(cpal::Error) + Send + 'static,
) -> Result<Stream, AudioError>
where
    T: Sample + SizedSample + FromSample<f32>,
{
    let mut scratch: Vec<f32> = Vec::new();
    device
        .build_output_stream(
            config,
            move |output: &mut [T], _| {
                if scratch.len() != output.len() {
                    scratch.resize(output.len(), 0.0);
                }
                ring.drain_into_stereo(&mut scratch, channels);
                for (dst, &src) in output.iter_mut().zip(scratch.iter()) {
                    *dst = T::from_sample(src);
                }
            },
            err_fn,
            None,
        )
        .map_err(|err| AudioError::Backend(format!("build_output_stream failed: {err}")))
}

/// Silent [`AudioOutputSink`] fallback used when `--no-audio` is set or no output device exists.
#[derive(Copy, Clone, Debug)]
pub struct NoopAudioSink {
    sample_rate: u32,
}

impl Default for NoopAudioSink {
    fn default() -> Self {
        Self::new(DEFAULT_SAMPLE_RATE)
    }
}

impl NoopAudioSink {
    /// Creates a silent sink reporting `sample_rate` Hz.
    #[must_use]
    pub const fn new(sample_rate: u32) -> Self {
        Self {
            sample_rate: if sample_rate < 1_000 {
                1_000
            } else {
                sample_rate
            },
        }
    }
}

impl AudioOutputSink for NoopAudioSink {
    fn sample_rate(&self) -> u32 {
        self.sample_rate
    }

    fn write_stereo_f32(&mut self, _interleaved_pcm: &[f32]) -> Result<(), AudioError> {
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn stereo_ring_buffer_push_drain_cap_and_underrun_decay() {
        let ring = StereoRingBuffer::new(64);
        assert_eq!(ring.capacity_samples(), 128);
        assert!(ring.is_empty());

        let mut input = Vec::new();
        for i in 0..80 {
            let v = (i as f32) / 100.0;
            input.push(v);
            input.push(-v);
        }
        let pushed = ring.push_interleaved(&input);
        assert_eq!(pushed, 128);
        // Bounded to 64 stereo frames (128 samples) keeping the newest audio.
        assert_eq!(ring.len(), 128);

        let mut out = vec![0.0f32; 160];
        ring.drain_into_stereo(&mut out, 2);
        // First drained frame is frame 16 (80 - 64).
        assert!((out[0] - 0.16).abs() < 1e-6);
        assert!((out[1] + 0.16).abs() < 1e-6);
        // Underrun decays smoothly without jumping to NaN/Inf.
        assert!(out[158].abs() < out[126].abs());
        assert!(out[158].is_finite() && out[159].is_finite());
        assert!(ring.is_empty());
    }
}
