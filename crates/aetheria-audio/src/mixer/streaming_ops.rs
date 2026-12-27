use std::fmt;
use std::io::{Read, Seek, SeekFrom};

use aetheria_math::canonicalize_f32;

use crate::adaptive::ADAPTIVE_LAYER_COUNT;
use crate::backend::{AudioBackend, AudioBus, AudioError};
use crate::dsp::soft_limit;
use crate::snapshots::{AudioBusSnapshotBlend, MixerSnapshot};
use crate::streaming::{AudioStreamSource, DEFAULT_STREAM_CHUNK_FRAMES, StreamingAudioTrack};
use crate::wav::{WavError, WavFormat};

use super::mixer_impl::SoftwareMixerBackend;
use super::types::sample_voice;

/// Streaming RIFF/WAVE reader decoding PCM16/PCM24/IEEE F32 chunks from `Read + Seek`
/// without loading the entire payload into memory.
pub struct WavChunkStreamReader<R: Read + Seek> {
    reader: R,
    format: WavFormat,
    channels: u16,
    sample_rate: u32,
    block_align: u16,
    bits_per_sample: u16,
    data_start_pos: u64,
    data_len: u64,
    bytes_read: u64,
    scratch: Vec<u8>,
}

impl<R: Read + Seek> fmt::Debug for WavChunkStreamReader<R> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("WavChunkStreamReader")
            .field("sample_rate", &self.sample_rate)
            .field("channels", &self.channels)
            .field("bits_per_sample", &self.bits_per_sample)
            .finish_non_exhaustive()
    }
}

impl<R: Read + Seek> WavChunkStreamReader<R> {
    /// Parses and validates the WAV header from `reader` and seeks to the `data` chunk start.
    pub fn new(mut reader: R) -> Result<Self, AudioError> {
        reader.seek(SeekFrom::Start(0)).map_err(wav_io_err)?;
        let mut riff = [0u8; 12];
        read_exact_wav(&mut reader, &mut riff, 12)?;
        if &riff[0..4] != b"RIFF" {
            return Err(WavError::InvalidRiffHeader.into());
        }
        if &riff[8..12] != b"WAVE" {
            return Err(WavError::InvalidWaveHeader.into());
        }
        let rsz = u32::from_le_bytes([riff[4], riff[5], riff[6], riff[7]]);
        let riff_end = u64::from(rsz).checked_add(8).filter(|&e| e >= 12).ok_or(
            WavError::InvalidChunkSize {
                chunk_id: *b"RIFF",
                offset: 0,
                size: rsz,
            },
        )?;

        let (mut fmt_info, mut data_info, mut off) = (None, None, 12u64);
        while off + 1 < riff_end {
            if riff_end - off < 8 {
                return Err(WavError::TooShort {
                    expected: (off + 8) as usize,
                    actual: riff_end as usize,
                }
                .into());
            }
            let mut hdr = [0u8; 8];
            read_exact_wav(&mut reader, &mut hdr, (off + 8) as usize)?;
            let id = [hdr[0], hdr[1], hdr[2], hdr[3]];
            let sz = u32::from_le_bytes([hdr[4], hdr[5], hdr[6], hdr[7]]);
            let start = off + 8;
            let end = start
                .checked_add(u64::from(sz))
                .filter(|&e| e <= riff_end)
                .ok_or(WavError::InvalidChunkSize {
                    chunk_id: id,
                    offset: off as usize,
                    size: sz,
                })?;
            let pad = i64::from((sz & 1) != 0);
            if &id == b"fmt " {
                if sz < 16 {
                    return Err(WavError::InvalidFmtChunkSize(sz).into());
                }
                let mut fb = [0u8; 16];
                read_exact_wav(&mut reader, &mut fb, (start + 16) as usize)?;
                fmt_info = Some(parse_fmt_chunk(&fb)?);
                skip_bytes(&mut reader, i64::from(sz - 16) + pad)?;
            } else {
                if &id == b"data" && data_info.is_none() {
                    data_info = Some((start, u64::from(sz)));
                }
                skip_bytes(&mut reader, i64::from(sz) + pad)?;
            }
            off = end + pad as u64;
        }

        let (format, channels, sample_rate, block_align, bits_per_sample) =
            fmt_info.ok_or(WavError::MissingFmtChunk)?;
        let (data_start_pos, data_len) = data_info.ok_or(WavError::MissingDataChunk)?;
        if data_len % u64::from(block_align) != 0 {
            return Err(WavError::DataLengthNotAligned {
                data_len: data_len as usize,
                block_align,
            }
            .into());
        }
        reader
            .seek(SeekFrom::Start(data_start_pos))
            .map_err(wav_io_err)?;
        let scratch =
            vec![0u8; DEFAULT_STREAM_CHUNK_FRAMES.saturating_mul(usize::from(block_align))];
        Ok(Self {
            reader,
            format,
            channels,
            sample_rate,
            block_align,
            bits_per_sample,
            data_start_pos,
            data_len,
            bytes_read: 0,
            scratch,
        })
    }

    /// Returns the WAV sample encoding format.
    #[must_use]
    pub const fn format(&self) -> WavFormat {
        self.format
    }
    /// Returns the source channel count.
    #[must_use]
    pub const fn channels(&self) -> u16 {
        self.channels
    }
    /// Returns the bit depth per sample.
    #[must_use]
    pub const fn bits_per_sample(&self) -> u16 {
        self.bits_per_sample
    }
    /// Returns the total number of audio frames in the `data` chunk.
    #[must_use]
    pub const fn total_frames(&self) -> u64 {
        self.data_len / (self.block_align as u64)
    }
}

impl<R: Read + Seek + Send> AudioStreamSource for WavChunkStreamReader<R> {
    fn sample_rate(&self) -> u32 {
        self.sample_rate
    }

    fn read_frames(&mut self, out_interleaved_stereo: &mut [f32]) -> Result<usize, AudioError> {
        let want = out_interleaved_stereo.len() / 2;
        if want == 0 || self.bytes_read >= self.data_len {
            return Ok(0);
        }
        let fb = usize::from(self.block_align);
        let to_read = want.min(((self.data_len - self.bytes_read) / fb as u64) as usize);
        let bps = usize::from(self.bits_per_sample / 8);
        let stereo = self.channels >= 2;
        let mut written = 0usize;
        while written < to_read {
            let chunk = (to_read - written).min(DEFAULT_STREAM_CHUNK_FRAMES);
            let bytes = chunk * fb;
            self.reader
                .read_exact(&mut self.scratch[..bytes])
                .map_err(wav_io_err)?;
            self.bytes_read += bytes as u64;
            for i in 0..chunk {
                let base = i * fb;
                let l =
                    decode_wav_sample(self.format, self.bits_per_sample, &self.scratch[base..])?;
                let r = if stereo {
                    decode_wav_sample(
                        self.format,
                        self.bits_per_sample,
                        &self.scratch[base + bps..],
                    )?
                } else {
                    l
                };
                out_interleaved_stereo[(written + i) * 2] = l;
                out_interleaved_stereo[(written + i) * 2 + 1] = r;
            }
            written += chunk;
        }
        Ok(written)
    }

    fn seek_start(&mut self) -> Result<(), AudioError> {
        self.reader
            .seek(SeekFrom::Start(self.data_start_pos))
            .map_err(wav_io_err)?;
        self.bytes_read = 0;
        Ok(())
    }
}

fn wav_io_err(e: std::io::Error) -> AudioError {
    AudioError::Backend(format!("wav stream I/O error: {e}"))
}

fn skip_bytes<R: Seek>(r: &mut R, delta: i64) -> Result<(), AudioError> {
    if delta > 0 {
        r.seek(SeekFrom::Current(delta)).map_err(wav_io_err)?;
    }
    Ok(())
}

fn read_exact_wav<R: Read>(r: &mut R, buf: &mut [u8], expected: usize) -> Result<(), AudioError> {
    r.read_exact(buf).map_err(|e| {
        if e.kind() == std::io::ErrorKind::UnexpectedEof {
            WavError::TooShort {
                expected,
                actual: 0,
            }
            .into()
        } else {
            wav_io_err(e)
        }
    })
}

fn parse_fmt_chunk(buf: &[u8; 16]) -> Result<(WavFormat, u16, u32, u16, u16), AudioError> {
    let format = match u16::from_le_bytes([buf[0], buf[1]]) {
        1 => WavFormat::Pcm,
        3 => WavFormat::IeeeFloat,
        other => return Err(WavError::UnsupportedFormat(other).into()),
    };
    let channels = u16::from_le_bytes([buf[2], buf[3]]);
    if channels == 0 {
        return Err(WavError::InvalidChannelCount(0).into());
    }
    let sr = u32::from_le_bytes([buf[4], buf[5], buf[6], buf[7]]);
    if sr == 0 {
        return Err(WavError::InvalidSampleRate(0).into());
    }
    let byte_rate = u32::from_le_bytes([buf[8], buf[9], buf[10], buf[11]]);
    let align = u16::from_le_bytes([buf[12], buf[13]]);
    let bits = u16::from_le_bytes([buf[14], buf[15]]);
    let valid = matches!(
        (format, bits),
        (WavFormat::Pcm, 8 | 16 | 24 | 32) | (WavFormat::IeeeFloat, 32 | 64)
    );
    if !valid {
        return Err(WavError::InvalidBitsPerSample { format, bits }.into());
    }
    let exp_align = channels
        .checked_mul(bits / 8)
        .ok_or(WavError::InvalidBlockAlign {
            expected: u16::MAX,
            actual: align,
        })?;
    if align != exp_align {
        return Err(WavError::InvalidBlockAlign {
            expected: exp_align,
            actual: align,
        }
        .into());
    }
    let exp_rate = sr
        .checked_mul(u32::from(align))
        .ok_or(WavError::InvalidByteRate {
            expected: u32::MAX,
            actual: byte_rate,
        })?;
    if byte_rate != exp_rate {
        return Err(WavError::InvalidByteRate {
            expected: exp_rate,
            actual: byte_rate,
        }
        .into());
    }
    Ok((format, channels, sr, align, bits))
}

#[inline]
fn decode_wav_sample(format: WavFormat, bits: u16, b: &[u8]) -> Result<f32, AudioError> {
    let raw = match (format, bits) {
        (WavFormat::Pcm, 8) => (f32::from(b[0]) - 128.0) / 128.0,
        (WavFormat::Pcm, 16) => f32::from(i16::from_le_bytes([b[0], b[1]])) / 32_768.0,
        (WavFormat::Pcm, 24) => {
            let v = i32::from(b[0]) | (i32::from(b[1]) << 8) | (i32::from(b[2]) << 16);
            ((v << 8) >> 8) as f32 / 8_388_608.0
        }
        (WavFormat::Pcm, 32) => {
            i32::from_le_bytes([b[0], b[1], b[2], b[3]]) as f32 / 2_147_483_648.0
        }
        (WavFormat::IeeeFloat, 32) => f32::from_le_bytes([b[0], b[1], b[2], b[3]]),
        (WavFormat::IeeeFloat, 64) => {
            f64::from_le_bytes([b[0], b[1], b[2], b[3], b[4], b[5], b[6], b[7]]) as f32
        }
        (fmt, bits) => return Err(WavError::InvalidBitsPerSample { format: fmt, bits }.into()),
    };
    Ok(if raw.is_finite() {
        canonicalize_f32(raw.clamp(-1.0, 1.0))
    } else {
        0.0
    })
}

impl Clone for SoftwareMixerBackend {
    fn clone(&self) -> Self {
        Self {
            sample_rate: self.sample_rate,
            max_voices: self.max_voices,
            assets: self.assets.clone(),
            bus_gains: self.bus_gains.clone(),
            bus_reverb_sends: self.bus_reverb_sends.clone(),
            listener: self.listener,
            current_bgm: self.current_bgm.clone(),
            next_handle: self.next_handle,
            next_voice_seq: self.next_voice_seq,
            voices: self.voices.clone(),
            voice_meta: self.voice_meta.clone(),
            steal_stats: self.steal_stats,
            reverb: self.reverb.clone(),
            reverb_room_size: self.reverb_room_size,
            reverb_damping: self.reverb_damping,
            bgm_ducker: self.bgm_ducker,
            sidechain_enabled: self.sidechain_enabled,
            master_filter: self.master_filter,
            master_filter_enabled: self.master_filter_enabled,
            adaptive: self.adaptive.clone(),
            streaming_bgm: None,
            stream_scratch: Vec::new(),
        }
    }
}

impl fmt::Debug for SoftwareMixerBackend {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("SoftwareMixerBackend")
            .field("sample_rate", &self.sample_rate)
            .field("max_voices", &self.max_voices)
            .field("assets_count", &self.assets.len())
            .field("current_bgm", &self.current_bgm)
            .field("active_voices", &self.voices.len())
            .field("master_filter_enabled", &self.master_filter_enabled)
            .field("has_streaming_bgm", &self.streaming_bgm.is_some())
            .finish()
    }
}

impl SoftwareMixerBackend {
    /// Attaches or clears the active ring-buffered [`StreamingAudioTrack`] routed to the BGM bus.
    pub fn set_streaming_bgm(&mut self, track: Option<StreamingAudioTrack>) {
        match track {
            Some(track) => {
                self.current_bgm = Some(track.track_id().to_owned());
                self.streaming_bgm = Some(track);
            }
            None => {
                if let Some(prev) = self.streaming_bgm.take()
                    && self.current_bgm.as_deref() == Some(prev.track_id())
                {
                    self.current_bgm = None;
                }
                self.stream_scratch.clear();
            }
        }
    }

    /// Returns a shared reference to the currently attached streaming BGM track, if any.
    #[must_use]
    pub const fn streaming_bgm(&self) -> Option<&StreamingAudioTrack> {
        self.streaming_bgm.as_ref()
    }

    /// Returns a mutable reference to the currently attached streaming BGM track, if any.
    pub fn streaming_bgm_mut(&mut self) -> Option<&mut StreamingAudioTrack> {
        self.streaming_bgm.as_mut()
    }

    /// Applies bus gains, master low-pass cutoff, and reverb wet send from a [`MixerSnapshot`].
    pub fn apply_snapshot(&mut self, snapshot: &MixerSnapshot) {
        let snap = snapshot.sanitized();
        self.set_bus_gain(AudioBus::Master, snap.master_gain);
        self.set_bus_gain(AudioBus::Bgm, snap.bgm_gain);
        self.set_bus_gain(AudioBus::Sfx, snap.sfx_gain);
        self.set_bus_gain(AudioBus::Ui, snap.ui_gain);
        if snap.lowpass_cutoff_hz >= 19_999.0 {
            self.set_master_low_pass(None);
        } else {
            self.set_master_low_pass(Some(snap.lowpass_cutoff_hz));
        }
        self.reverb
            .set_params(self.reverb_room_size, self.reverb_damping, snap.reverb_wet);
    }

    /// Evaluates `blend.current()` and applies the interpolated [`MixerSnapshot`] to this mixer.
    pub fn apply_snapshot_blend(&mut self, blend: &AudioBusSnapshotBlend) {
        let current = blend.current();
        self.apply_snapshot(&current);
    }

    /// Renders `out_interleaved.len() / 2` stereo frames into `out_interleaved`
    /// (`[L0, R0, L1, R1, ...]`).
    pub fn render_frames(&mut self, out_interleaved: &mut [f32]) {
        let frame_count = out_interleaved.len() / 2;
        if out_interleaved.len() % 2 == 1 {
            out_interleaved[out_interleaved.len() - 1] = 0.0;
        }
        let master_gain = self.bus_gain(AudioBus::Master);
        let bgm_gain = self.bus_gain(AudioBus::Bgm);
        let sfx_gain = self.bus_gain(AudioBus::Sfx);
        let ui_gain = self.bus_gain(AudioBus::Ui);
        let bgm_send = self.bus_reverb_send(AudioBus::Bgm);
        let sfx_send = self.bus_reverb_send(AudioBus::Sfx);
        let ui_send = self.bus_reverb_send(AudioBus::Ui);

        let mut offset = 0usize;
        while offset < frame_count {
            let chunk_frames = (frame_count - offset).min(DEFAULT_STREAM_CHUNK_FRAMES);
            self.pull_streaming_bgm_chunk(chunk_frames);

            for local_idx in 0..chunk_frames {
                let frame_idx = offset + local_idx;
                let layer_gains = self.adaptive.next_frame_gains();
                let (mut bgm_l, mut bgm_r) = if self.streaming_bgm.is_some() {
                    (
                        self.stream_scratch[local_idx * 2],
                        self.stream_scratch[local_idx * 2 + 1],
                    )
                } else {
                    (0.0f32, 0.0f32)
                };
                let (mut sfx_l, mut sfx_r) = (0.0f32, 0.0f32);
                let (mut ui_l, mut ui_r) = (0.0f32, 0.0f32);
                let (mut direct_master_l, mut direct_master_r) = (0.0f32, 0.0f32);

                for (voice, meta) in self.voices.iter_mut().zip(self.voice_meta.iter_mut()) {
                    let (raw_l, raw_r, finished) = sample_voice(voice);
                    if finished {
                        voice.stop_after_fade = true;
                        voice.fade_gain = 0.0;
                        continue;
                    }
                    let adaptive_mult = match voice.adaptive_layer {
                        Some(layer) if layer < ADAPTIVE_LAYER_COUNT => layer_gains[layer],
                        _ => 1.0,
                    };
                    let v_gain = voice.fade_gain * adaptive_mult;
                    let (sl, sr) = meta.process_sample(
                        raw_l * voice.gain_l * v_gain,
                        raw_r * voice.gain_r * v_gain,
                    );
                    match voice.bus {
                        AudioBus::Bgm => {
                            bgm_l += sl;
                            bgm_r += sr;
                        }
                        AudioBus::Sfx => {
                            sfx_l += sl;
                            sfx_r += sr;
                        }
                        AudioBus::Ui => {
                            ui_l += sl;
                            ui_r += sr;
                        }
                        AudioBus::Master => {
                            direct_master_l += sl;
                            direct_master_r += sr;
                        }
                    }
                    voice.advance_fade();
                }

                self.retain_voices(|v| !v.stop_after_fade || v.fade_gain > 0.0);
                sfx_l *= sfx_gain;
                sfx_r *= sfx_gain;
                ui_l *= ui_gain;
                ui_r *= ui_gain;

                let duck = if self.sidechain_enabled {
                    self.bgm_ducker.process_gain(sfx_l, sfx_r)
                } else {
                    1.0
                };
                bgm_l *= bgm_gain * duck;
                bgm_r *= bgm_gain * duck;

                let send_l = bgm_l * bgm_send + sfx_l * sfx_send + ui_l * ui_send;
                let send_r = bgm_r * bgm_send + sfx_r * sfx_send + ui_r * ui_send;
                let (wet_l, wet_r) = self.reverb.process_send(send_l, send_r);

                let mut out_l = (direct_master_l + bgm_l + sfx_l + ui_l + wet_l) * master_gain;
                let mut out_r = (direct_master_r + bgm_r + sfx_r + ui_r + wet_r) * master_gain;

                if self.master_filter_enabled {
                    let (fl, fr) = self.master_filter.process_stereo(out_l, out_r);
                    out_l = fl;
                    out_r = fr;
                }

                out_interleaved[frame_idx * 2] = soft_limit(out_l);
                out_interleaved[frame_idx * 2 + 1] = soft_limit(out_r);
            }
            offset += chunk_frames;
        }
    }

    /// Convenience helper allocating and returning `frames * 2` interleaved stereo `f32` samples.
    #[must_use]
    pub fn render_stereo(&mut self, frames: usize) -> Vec<f32> {
        let mut buf = vec![0.0f32; frames.saturating_mul(2)];
        self.render_frames(&mut buf);
        buf
    }

    fn pull_streaming_bgm_chunk(&mut self, frames: usize) {
        let Some(track) = self.streaming_bgm.as_mut() else {
            return;
        };
        let samples = frames.saturating_mul(2);
        if self.stream_scratch.len() < samples {
            self.stream_scratch.resize(samples, 0.0);
        }
        if track
            .pop_mixed_into(&mut self.stream_scratch[..samples], self.sample_rate)
            .is_err()
        {
            self.stream_scratch[..samples].fill(0.0);
        }
    }
}
