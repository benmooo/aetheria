use std::sync::Arc;

use aetheria_math::{canonicalize_f32, cos_f32, sin_f32};
use core::f32::consts::FRAC_PI_4;

use crate::backend::{AudioBus, AudioError, AudioPlayRequest};
use crate::wav::{WavError, WavFormat, WavInfo};

/// Default stereo mixer output sample rate in Hz.
pub const DEFAULT_SAMPLE_RATE: u32 = 44_100;

/// Default hard cap on simultaneous active voices in [`super::SoftwareMixerBackend`].
pub const DEFAULT_MIXER_MAX_VOICES: usize = 64;

/// Decoded interleaved stereo `f32` audio buffer shared across playing voices.
#[derive(Clone, Debug)]
pub(super) struct DecodedBuffer {
    pub(super) sample_rate: u32,
    pub(super) frames: usize,
    /// Interleaved `[L0, R0, L1, R1, ...]` normalized into `[-1.0, 1.0]`.
    pub(super) samples: Arc<[f32]>,
}

#[derive(Clone, Debug)]
pub(super) struct ActiveVoice {
    pub(super) buffer: DecodedBuffer,
    pub(super) bus: AudioBus,
    pub(super) pos: f64,
    pub(super) rate: f64,
    pub(super) gain_l: f32,
    pub(super) gain_r: f32,
    pub(super) looping: bool,
    /// Optional adaptive music layer index (`0..4`).
    pub(super) adaptive_layer: Option<usize>,
    /// Linear crossfade ramp gain (`0.0..=1.0`) for BGM transitions.
    pub(super) fade_gain: f32,
    pub(super) fade_step_per_frame: f32,
    pub(super) stop_after_fade: bool,
}

impl ActiveVoice {
    pub(super) fn from_cue(
        buffer: DecodedBuffer,
        cue: &AudioPlayRequest,
        mixer_sample_rate: u32,
    ) -> Self {
        let pitch = if cue.pitch.is_finite() {
            f64::from(cue.pitch.clamp(0.05, 8.0))
        } else {
            1.0
        };
        let gain = if cue.gain.is_finite() {
            cue.gain.clamp(0.0, 2.0)
        } else {
            0.0
        };
        let pan = if cue.pan.is_finite() {
            cue.pan.clamp(-1.0, 1.0)
        } else {
            0.0
        };
        // Constant-power stereo pan law (`angle in [0, pi/2]`).
        let angle = (pan + 1.0) * FRAC_PI_4;
        let gain_l = canonicalize_f32(gain * cos_f32(angle));
        let gain_r = canonicalize_f32(gain * sin_f32(angle));
        let rate = (f64::from(buffer.sample_rate) / f64::from(mixer_sample_rate)) * pitch;

        Self {
            buffer,
            bus: cue.bus,
            pos: 0.0,
            rate,
            gain_l,
            gain_r,
            looping: cue.looping,
            adaptive_layer: None,
            fade_gain: 1.0,
            fade_step_per_frame: 0.0,
            stop_after_fade: false,
        }
    }

    pub(super) fn advance_fade(&mut self) {
        if self.fade_step_per_frame != 0.0 {
            self.fade_gain = (self.fade_gain + self.fade_step_per_frame).clamp(0.0, 1.0);
            if (self.fade_step_per_frame > 0.0 && self.fade_gain >= 1.0)
                || (self.fade_step_per_frame < 0.0 && self.fade_gain <= 0.0)
            {
                self.fade_step_per_frame = 0.0;
            }
        }
    }
}

pub(super) fn sample_voice(voice: &mut ActiveVoice) -> (f32, f32, bool) {
    let frames = voice.buffer.frames;
    if frames == 0 {
        return (0.0, 0.0, true);
    }
    if !voice.looping && voice.pos >= frames as f64 {
        return (0.0, 0.0, true);
    }
    let pos = if voice.looping {
        let len = frames as f64;
        voice.pos.rem_euclid(len)
    } else {
        voice.pos
    };
    let i0 = pos as usize;
    let frac = (pos - i0 as f64) as f32;
    let i1 = if i0 + 1 < frames {
        i0 + 1
    } else if voice.looping {
        0
    } else {
        i0
    };
    let s = &voice.buffer.samples;
    let l = s[i0 * 2] + (s[i1 * 2] - s[i0 * 2]) * frac;
    let r = s[i0 * 2 + 1] + (s[i1 * 2 + 1] - s[i0 * 2 + 1]) * frac;

    voice.pos += voice.rate;
    if voice.looping && voice.pos >= frames as f64 {
        voice.pos = voice.pos.rem_euclid(frames as f64);
    }
    (l, r, false)
}

pub(super) fn decode_wav_to_stereo_f32(
    info: &WavInfo,
    pcm: &[u8],
) -> Result<DecodedBuffer, AudioError> {
    let channels = usize::from(info.channels);
    let bytes_per_sample = usize::from(info.bits_per_sample / 8);
    let frame_stride = usize::from(info.block_align);
    let frames = pcm.len() / frame_stride.max(1);
    let mut out = Vec::with_capacity(frames.saturating_mul(2));

    for frame in 0..frames {
        let base = frame * frame_stride;
        let read_chan = |ch: usize| -> Result<f32, AudioError> {
            let ch_idx = ch.min(channels - 1);
            let off = base + ch_idx * bytes_per_sample;
            let sample = match (info.format, info.bits_per_sample) {
                (WavFormat::Pcm, 8) => (f32::from(pcm[off]) - 128.0) / 128.0,
                (WavFormat::Pcm, 16) => {
                    let v = i16::from_le_bytes([pcm[off], pcm[off + 1]]);
                    f32::from(v) / 32_768.0
                }
                (WavFormat::Pcm, 24) => {
                    let raw = (i32::from(pcm[off]))
                        | (i32::from(pcm[off + 1]) << 8)
                        | (i32::from(pcm[off + 2]) << 16);
                    let signed = (raw << 8) >> 8;
                    (signed as f32) / 8_388_608.0
                }
                (WavFormat::Pcm, 32) => {
                    let v =
                        i32::from_le_bytes([pcm[off], pcm[off + 1], pcm[off + 2], pcm[off + 3]]);
                    (v as f32) / 2_147_483_648.0
                }
                (WavFormat::IeeeFloat, 32) => {
                    f32::from_le_bytes([pcm[off], pcm[off + 1], pcm[off + 2], pcm[off + 3]])
                }
                (WavFormat::IeeeFloat, 64) => {
                    let v = f64::from_le_bytes([
                        pcm[off],
                        pcm[off + 1],
                        pcm[off + 2],
                        pcm[off + 3],
                        pcm[off + 4],
                        pcm[off + 5],
                        pcm[off + 6],
                        pcm[off + 7],
                    ]);
                    v as f32
                }
                (format, bits) => {
                    return Err(AudioError::InvalidFormat(WavError::InvalidBitsPerSample {
                        format,
                        bits,
                    }));
                }
            };
            Ok(canonicalize_f32(if sample.is_finite() {
                sample.clamp(-1.0, 1.0)
            } else {
                0.0
            }))
        };

        let left = read_chan(0)?;
        let right = if channels >= 2 { read_chan(1)? } else { left };
        out.push(left);
        out.push(right);
    }

    Ok(DecodedBuffer {
        sample_rate: info.sample_rate,
        frames,
        samples: Arc::from(out),
    })
}

#[inline]
pub(super) fn sanitize_unit(value: f32) -> f32 {
    if value.is_finite() {
        canonicalize_f32(value.clamp(0.0, 1.0))
    } else {
        0.0
    }
}
