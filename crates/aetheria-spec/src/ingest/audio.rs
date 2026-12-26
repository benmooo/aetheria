//! Deterministic RIFF/WAVE decoding, silence trimming, normalization, and PCM16 encoding.

use aetheria_math::{canonicalize_f32, canonicalize_f64, log10_f64, powf_f64};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use super::config::{AudioNormMode, IngestError};

/// RIFF file header tag.
pub(super) const RIFF_TAG: &[u8; 4] = b"RIFF";
/// WAVE form header tag.
pub(super) const WAVE_TAG: &[u8; 4] = b"WAVE";

/// Decoded PCM audio buffer (interleaved normalized `f32` samples in `[-1.0, 1.0]`).
#[derive(Clone, Debug, PartialEq)]
pub struct WavData {
    /// Sample rate in Hz (e.g., `44100`, `48000`).
    pub sample_rate: u32,
    /// Number of audio channels (`>= 1`).
    pub channels: u16,
    /// Interleaved samples (`frame_count * channels`).
    pub samples: Vec<f32>,
}

/// Audio processing telemetry for a single ingested WAV asset.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct AudioStats {
    /// Sample rate in Hz.
    pub sample_rate: u32,
    /// Channel count.
    pub channels: u16,
    /// Frame count before silence trimming.
    pub frames_before: u32,
    /// Frame count after silence trimming.
    pub frames_after: u32,
    /// Leading silent frames removed.
    pub trimmed_leading_frames: u32,
    /// Trailing silent frames removed.
    pub trimmed_trailing_frames: u32,
    /// Linear gain multiplier applied during loudness normalization.
    pub gain_applied: f32,
    /// Peak sample level in dBFS after processing (`-120.0` if silent).
    pub peak_dbfs_after: f32,
    /// RMS loudness in dBFS after processing (`-120.0` if silent).
    pub rms_dbfs_after: f32,
}

#[inline]
fn read_u16_le(bytes: &[u8], off: usize) -> Option<u16> {
    let slice = bytes.get(off..off + 2)?;
    Some(u16::from_le_bytes([slice[0], slice[1]]))
}

#[inline]
fn read_u32_le(bytes: &[u8], off: usize) -> Option<u32> {
    let slice = bytes.get(off..off + 4)?;
    Some(u32::from_le_bytes([slice[0], slice[1], slice[2], slice[3]]))
}

#[inline]
fn db_to_linear(db: f64) -> f64 {
    canonicalize_f64(powf_f64(10.0, db / 20.0))
}

#[inline]
fn linear_to_db(lin: f64) -> f64 {
    if lin <= 1e-6 {
        -120.0
    } else {
        canonicalize_f64(20.0 * log10_f64(lin))
    }
}

/// Decodes a RIFF/WAVE byte slice into normalized interleaved `f32` samples.
///
/// Supports PCM 8/16/24/32-bit integer and 32-bit IEEE float (plus `WAVE_FORMAT_EXTENSIBLE`).
pub fn decode_wav(bytes: &[u8]) -> Result<WavData, IngestError> {
    if bytes.len() < 12 || &bytes[0..4] != RIFF_TAG || &bytes[8..12] != WAVE_TAG {
        return Err(IngestError::InvalidWav(
            "missing RIFF/WAVE header".to_string(),
        ));
    }

    let mut cursor = 12usize;
    let mut audio_format: Option<u16> = None;
    let mut channels: u16 = 0;
    let mut sample_rate: u32 = 0;
    let mut bits_per_sample: u16 = 0;
    let mut data_slice: Option<&[u8]> = None;

    while cursor + 8 <= bytes.len() {
        let chunk_id = &bytes[cursor..cursor + 4];
        let chunk_size = read_u32_le(bytes, cursor + 4)
            .ok_or_else(|| IngestError::InvalidWav("truncated chunk size".to_string()))?
            as usize;
        let payload_start = cursor + 8;
        let payload_end = payload_start
            .checked_add(chunk_size)
            .ok_or_else(|| IngestError::InvalidWav("chunk size overflow".to_string()))?;
        if payload_end > bytes.len() {
            return Err(IngestError::InvalidWav(format!(
                "chunk `{}` extends past end of file",
                String::from_utf8_lossy(chunk_id)
            )));
        }
        let payload = &bytes[payload_start..payload_end];

        if chunk_id == b"fmt " {
            if payload.len() < 16 {
                return Err(IngestError::InvalidWav("fmt chunk too short".to_string()));
            }
            let mut fmt_tag = read_u16_le(payload, 0).unwrap_or(0);
            channels = read_u16_le(payload, 2).unwrap_or(0);
            sample_rate = read_u32_le(payload, 4).unwrap_or(0);
            bits_per_sample = read_u16_le(payload, 14).unwrap_or(0);

            if fmt_tag == 0xFFFE {
                // WAVE_FORMAT_EXTENSIBLE: subformat GUID starts at byte 24 (first 2 bytes = tag).
                if payload.len() < 26 {
                    return Err(IngestError::InvalidWav(
                        "extensible fmt chunk too short".to_string(),
                    ));
                }
                fmt_tag = read_u16_le(payload, 24).unwrap_or(0);
            }
            audio_format = Some(fmt_tag);
        } else if chunk_id == b"data" {
            data_slice = Some(payload);
        }

        // RIFF chunks are word-aligned (padded to even byte boundary).
        cursor = payload_end.saturating_add(chunk_size & 1);
    }

    let fmt =
        audio_format.ok_or_else(|| IngestError::InvalidWav("missing fmt chunk".to_string()))?;
    let data =
        data_slice.ok_or_else(|| IngestError::InvalidWav("missing data chunk".to_string()))?;

    if channels == 0 || sample_rate == 0 {
        return Err(IngestError::InvalidWav(
            "channels and sample_rate must be > 0".to_string(),
        ));
    }

    let sample_bytes = (bits_per_sample / 8) as usize;
    if sample_bytes == 0 {
        return Err(IngestError::InvalidWav(
            "invalid bits_per_sample".to_string(),
        ));
    }
    let frame_bytes = sample_bytes
        .checked_mul(channels as usize)
        .ok_or_else(|| IngestError::InvalidWav("frame size overflow".to_string()))?;
    if !data.len().is_multiple_of(frame_bytes) {
        return Err(IngestError::InvalidWav(
            "data chunk is not aligned to channel frame size".to_string(),
        ));
    }

    let mut samples = Vec::with_capacity(data.len() / sample_bytes);
    match (fmt, bits_per_sample) {
        (1, 8) => {
            for &b in data {
                samples.push(canonicalize_f32((b as f32 - 128.0) / 128.0));
            }
        }
        (1, 16) => {
            for chunk in data.as_chunks::<2>().0 {
                let s = i16::from_le_bytes(*chunk) as f32 / 32768.0;
                samples.push(canonicalize_f32(s.clamp(-1.0, 1.0)));
            }
        }
        (1, 24) => {
            for chunk in data.as_chunks::<3>().0 {
                let raw =
                    ((chunk[0] as i32) | ((chunk[1] as i32) << 8) | ((chunk[2] as i32) << 16)) << 8
                        >> 8;
                let s = raw as f32 / 8_388_608.0;
                samples.push(canonicalize_f32(s.clamp(-1.0, 1.0)));
            }
        }
        (1, 32) => {
            for chunk in data.as_chunks::<4>().0 {
                let s = (i32::from_le_bytes(*chunk) as f64 / 2_147_483_648.0) as f32;
                samples.push(canonicalize_f32(s.clamp(-1.0, 1.0)));
            }
        }
        (3, 32) => {
            for chunk in data.as_chunks::<4>().0 {
                let s = f32::from_le_bytes(*chunk);
                if s.is_finite() {
                    samples.push(canonicalize_f32(s.clamp(-1.0, 1.0)));
                } else {
                    samples.push(0.0);
                }
            }
        }
        _ => {
            return Err(IngestError::InvalidWav(format!(
                "unsupported WAV format tag {fmt} with {bits_per_sample} bits/sample"
            )));
        }
    }

    Ok(WavData {
        sample_rate,
        channels,
        samples,
    })
}

/// Encodes [`WavData`] as canonical 16-bit signed little-endian PCM RIFF/WAVE bytes.
pub fn encode_wav_pcm16(wav: &WavData) -> Result<Vec<u8>, IngestError> {
    if wav.channels == 0 || wav.sample_rate == 0 {
        return Err(IngestError::InvalidWav(
            "channels and sample_rate must be > 0".to_string(),
        ));
    }
    let ch = wav.channels as usize;
    if !wav.samples.len().is_multiple_of(ch) {
        return Err(IngestError::InvalidWav(
            "sample count is not a multiple of channel count".to_string(),
        ));
    }

    let data_bytes: u32 = wav
        .samples
        .len()
        .checked_mul(2)
        .and_then(|n| u32::try_from(n).ok())
        .ok_or_else(|| IngestError::InvalidWav("WAV data size exceeds u32".to_string()))?;
    let riff_size = 36u32
        .checked_add(data_bytes)
        .ok_or_else(|| IngestError::InvalidWav("WAV RIFF size exceeds u32".to_string()))?;
    let byte_rate = wav
        .sample_rate
        .checked_mul(wav.channels as u32)
        .and_then(|v| v.checked_mul(2))
        .ok_or_else(|| IngestError::InvalidWav("byte_rate overflow".to_string()))?;
    let block_align = wav
        .channels
        .checked_mul(2)
        .ok_or_else(|| IngestError::InvalidWav("block_align overflow".to_string()))?;

    let mut out = Vec::with_capacity(44 + data_bytes as usize);
    out.extend_from_slice(RIFF_TAG);
    out.extend_from_slice(&riff_size.to_le_bytes());
    out.extend_from_slice(WAVE_TAG);
    out.extend_from_slice(b"fmt ");
    out.extend_from_slice(&16u32.to_le_bytes());
    out.extend_from_slice(&1u16.to_le_bytes()); // PCM
    out.extend_from_slice(&wav.channels.to_le_bytes());
    out.extend_from_slice(&wav.sample_rate.to_le_bytes());
    out.extend_from_slice(&byte_rate.to_le_bytes());
    out.extend_from_slice(&block_align.to_le_bytes());
    out.extend_from_slice(&16u16.to_le_bytes());
    out.extend_from_slice(b"data");
    out.extend_from_slice(&data_bytes.to_le_bytes());

    for &s in &wav.samples {
        let clamped = if s.is_finite() {
            s.clamp(-1.0, 1.0)
        } else {
            0.0
        };
        let q = ((clamped as f64) * 32767.0)
            .round()
            .clamp(-32768.0, 32767.0) as i16;
        out.extend_from_slice(&q.to_le_bytes());
    }

    Ok(out)
}

/// Trims silence and normalizes peak/RMS loudness of a decoded [`WavData`] buffer.
pub fn process_wav(
    wav: &WavData,
    trim_silence: bool,
    silence_threshold: f32,
    silence_pad_frames: u32,
    norm_mode: AudioNormMode,
    target_peak_dbfs: f32,
    target_rms_dbfs: f32,
) -> (WavData, AudioStats) {
    let ch = wav.channels.max(1) as usize;
    let total_frames = wav.samples.len() / ch;
    let thresh = if silence_threshold.is_finite() {
        silence_threshold.clamp(0.0, 1.0)
    } else {
        0.0
    };

    let (start_frame, end_frame) = if trim_silence && total_frames > 0 {
        let mut first_active: Option<usize> = None;
        let mut last_active: Option<usize> = None;
        for f in 0..total_frames {
            let base = f * ch;
            let active = wav.samples[base..base + ch]
                .iter()
                .any(|&s| s.abs() >= thresh);
            if active {
                if first_active.is_none() {
                    first_active = Some(f);
                }
                last_active = Some(f);
            }
        }
        match (first_active, last_active) {
            (Some(lo), Some(hi)) => {
                let pad = silence_pad_frames as usize;
                (lo.saturating_sub(pad), (hi + 1 + pad).min(total_frames))
            }
            _ => (0, 0),
        }
    } else {
        (0, total_frames)
    };

    let mut samples: Vec<f32> = wav.samples[start_frame * ch..end_frame * ch].to_vec();
    let frames_after = samples.len() / ch;

    let mut peak: f64 = 0.0;
    let mut sum_sq: f64 = 0.0;
    for &s in &samples {
        let v = s as f64;
        peak = peak.max(v.abs());
        sum_sq += v * v;
    }
    let rms = if samples.is_empty() {
        0.0
    } else {
        (sum_sq / samples.len() as f64).sqrt()
    };

    let peak_ceiling = db_to_linear(target_peak_dbfs.min(0.0) as f64).clamp(0.0, 1.0);
    let gain = if peak <= 1e-9 {
        1.0
    } else {
        match norm_mode {
            AudioNormMode::None => 1.0,
            AudioNormMode::Peak => peak_ceiling / peak,
            AudioNormMode::Rms => {
                let target_rms = db_to_linear(target_rms_dbfs as f64);
                let desired = if rms > 1e-9 { target_rms / rms } else { 1.0 };
                // Apply peak ceiling so RMS boost never clips.
                desired.min(peak_ceiling / peak)
            }
        }
    };

    let gain = canonicalize_f64(gain);
    let mut peak_after: f64 = 0.0;
    let mut sum_sq_after: f64 = 0.0;
    for s in &mut samples {
        let out = ((*s as f64) * gain).clamp(-1.0, 1.0);
        *s = canonicalize_f32(out as f32);
        peak_after = peak_after.max(out.abs());
        sum_sq_after += out * out;
    }
    let rms_after = if samples.is_empty() {
        0.0
    } else {
        (sum_sq_after / samples.len() as f64).sqrt()
    };

    let stats = AudioStats {
        sample_rate: wav.sample_rate,
        channels: wav.channels,
        frames_before: total_frames as u32,
        frames_after: frames_after as u32,
        trimmed_leading_frames: start_frame as u32,
        trimmed_trailing_frames: (total_frames.saturating_sub(end_frame)) as u32,
        gain_applied: canonicalize_f32(gain as f32),
        peak_dbfs_after: canonicalize_f32(linear_to_db(peak_after) as f32),
        rms_dbfs_after: canonicalize_f32(linear_to_db(rms_after) as f32),
    };

    (
        WavData {
            sample_rate: wav.sample_rate,
            channels: wav.channels,
            samples,
        },
        stats,
    )
}
