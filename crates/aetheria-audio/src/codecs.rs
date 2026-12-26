//! Feature-gated (`audio-codecs`) multi-format audio decoder backed by `symphonia`.
//!
//! Decodes OGG/Vorbis, MP3, FLAC, and PCM/WAV payloads in-memory (zero filesystem I/O,
//! zero `unsafe`) and normalizes output to canonical interleaved stereo `f32` PCM (`[-1.0, 1.0]`).

use std::io::Cursor;

use aetheria_math::canonicalize_f32;
use symphonia::core::audio::SampleBuffer;
use symphonia::core::codecs::{CODEC_TYPE_NULL, DecoderOptions};
use symphonia::core::errors::Error as SymphoniaError;
use symphonia::core::formats::FormatOptions;
use symphonia::core::io::MediaSourceStream;
use symphonia::core::meta::MetadataOptions;
use symphonia::core::probe::Hint;

use crate::backend::AudioError;

/// Decoded interleaved stereo `f32` PCM audio buffer produced by [`decode_audio_bytes`].
#[derive(Clone, Debug, PartialEq)]
pub struct DecodedAudioPcm {
    /// Source sample rate in Hz.
    pub sample_rate: u32,
    /// Original channel count reported by the decoder (`>= 1`).
    pub source_channels: u16,
    /// Interleaved stereo frames (`[L0, R0, L1, R1, ...]`) normalized into `[-1.0, 1.0]`.
    pub stereo_f32: Vec<f32>,
}

impl DecodedAudioPcm {
    /// Returns the number of stereo sample frames.
    #[must_use]
    pub const fn frame_count(&self) -> usize {
        self.stereo_f32.len() / 2
    }
}

/// Decodes an in-memory audio container (`wav`, `ogg`, `mp3`, `flac`) into interleaved stereo
/// `f32` PCM samples using `symphonia`.
pub fn decode_audio_bytes(
    bytes: &[u8],
    hint_ext: Option<&str>,
) -> Result<DecodedAudioPcm, AudioError> {
    if bytes.is_empty() {
        return Err(AudioError::Backend("audio payload is empty".to_string()));
    }

    let cursor = Cursor::new(bytes.to_vec());
    let mss = MediaSourceStream::new(Box::new(cursor), Default::default());

    let mut hint = Hint::new();
    if let Some(ext) = hint_ext {
        let trimmed = ext.trim().trim_start_matches('.');
        if !trimmed.is_empty() {
            hint.with_extension(trimmed);
        }
    }

    let probed = symphonia::default::get_probe()
        .format(
            &hint,
            mss,
            &FormatOptions::default(),
            &MetadataOptions::default(),
        )
        .map_err(|err| AudioError::Backend(format!("failed probing audio format: {err}")))?;

    let mut format = probed.format;
    let track = format
        .tracks()
        .iter()
        .find(|t| t.codec_params.codec != CODEC_TYPE_NULL)
        .ok_or_else(|| AudioError::Backend("audio container has no playable track".to_string()))?;

    let track_id = track.id;
    let codec_params = track.codec_params.clone();
    let sample_rate = codec_params
        .sample_rate
        .ok_or_else(|| AudioError::Backend("audio track missing sample rate".to_string()))?
        .max(1);

    let mut decoder = symphonia::default::get_codecs()
        .make(&codec_params, &DecoderOptions::default())
        .map_err(|err| AudioError::Backend(format!("failed creating audio decoder: {err}")))?;

    let mut stereo_f32: Vec<f32> = Vec::new();
    let mut source_channels: u16 = 0;

    loop {
        let packet = match format.next_packet() {
            Ok(pkt) => pkt,
            Err(SymphoniaError::IoError(err))
                if err.kind() == std::io::ErrorKind::UnexpectedEof =>
            {
                break;
            }
            Err(SymphoniaError::ResetRequired) => {
                decoder.reset();
                continue;
            }
            Err(err) => {
                return Err(AudioError::Backend(format!(
                    "audio packet read error: {err}"
                )));
            }
        };

        if packet.track_id() != track_id {
            continue;
        }

        let decoded = match decoder.decode(&packet) {
            Ok(buf) => buf,
            Err(SymphoniaError::DecodeError(_)) => continue,
            Err(SymphoniaError::IoError(err))
                if err.kind() == std::io::ErrorKind::UnexpectedEof =>
            {
                break;
            }
            Err(err) => {
                return Err(AudioError::Backend(format!("audio decode error: {err}")));
            }
        };

        let spec = *decoded.spec();
        let channels = spec.channels.count();
        if channels == 0 {
            continue;
        }
        if source_channels == 0 {
            source_channels = channels.min(u16::MAX as usize) as u16;
        }

        let mut sample_buf = SampleBuffer::<f32>::new(decoded.capacity() as u64, spec);
        sample_buf.copy_interleaved_ref(decoded);
        let interleaved = sample_buf.samples();
        let frames = interleaved.len() / channels;
        stereo_f32.reserve(frames * 2);

        for f in 0..frames {
            let base = f * channels;
            let (left, right) = if channels == 1 {
                let s = interleaved[base];
                (s, s)
            } else {
                (interleaved[base], interleaved[base + 1])
            };
            stereo_f32.push(sanitize_sample(left));
            stereo_f32.push(sanitize_sample(right));
        }
    }

    if stereo_f32.is_empty() {
        return Err(AudioError::Backend(
            "audio stream decoded zero sample frames".to_string(),
        ));
    }

    Ok(DecodedAudioPcm {
        sample_rate,
        source_channels: source_channels.max(1),
        stereo_f32,
    })
}

#[inline]
fn sanitize_sample(sample: f32) -> f32 {
    if sample.is_finite() {
        canonicalize_f32(sample.clamp(-1.0, 1.0))
    } else {
        0.0
    }
}
