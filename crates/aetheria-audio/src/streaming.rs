//! Chunked, ring-buffered streaming audio readers and BGM playback state.
//!
//! Provides bounded-memory RIFF/WAVE streaming ([`WavChunkStreamReader`]) and, when `audio-codecs`
//! is enabled, incremental packet-by-packet `symphonia` decoding ([`SymphoniaStreamReader`]).

use std::fmt;

use aetheria_math::canonicalize_f32;

use crate::backend::AudioError;

pub use crate::mixer::WavChunkStreamReader;

#[cfg(feature = "audio-codecs")]
use std::io::Cursor;
#[cfg(feature = "audio-codecs")]
use symphonia::core::{
    audio::SampleBuffer,
    codecs::{CODEC_TYPE_NULL, Decoder, DecoderOptions},
    errors::Error as SymphoniaError,
    formats::{FormatOptions, FormatReader, SeekMode, SeekTo},
    io::{MediaSource, MediaSourceStream},
    meta::MetadataOptions,
    probe::Hint,
    units::Time,
};

/// Default number of stereo frames decoded per bounded streaming chunk.
pub const DEFAULT_STREAM_CHUNK_FRAMES: usize = 4096;

/// Default ring buffer capacity in stereo frames (`16,384` frames ~ 371 ms at 44.1 kHz).
pub const DEFAULT_RING_CAPACITY_FRAMES: usize = 16_384;

/// Pull-based interleaved stereo `f32` audio stream source.
pub trait AudioStreamSource: Send {
    /// Native sample rate of the decoded audio stream in Hz.
    fn sample_rate(&self) -> u32;
    /// Decodes up to `out_interleaved_stereo.len() / 2` stereo frames (`0` = EOF).
    fn read_frames(&mut self, out_interleaved_stereo: &mut [f32]) -> Result<usize, AudioError>;
    /// Rewinds the stream back to the first audio frame.
    fn seek_start(&mut self) -> Result<(), AudioError>;
}

/// Feature-gated (`audio-codecs`) incremental packet-by-packet `symphonia` decoder.
#[cfg(feature = "audio-codecs")]
pub struct SymphoniaStreamReader {
    format: Box<dyn FormatReader>,
    decoder: Box<dyn Decoder>,
    track_id: u32,
    sample_rate: u32,
    pending: Vec<f32>,
    pending_off: usize,
    eof: bool,
}

#[cfg(feature = "audio-codecs")]
impl fmt::Debug for SymphoniaStreamReader {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("SymphoniaStreamReader")
            .field("track_id", &self.track_id)
            .field("sample_rate", &self.sample_rate)
            .finish_non_exhaustive()
    }
}

#[cfg(feature = "audio-codecs")]
impl SymphoniaStreamReader {
    /// Creates an incremental `symphonia` stream reader over an owned encoded byte payload.
    pub fn from_bytes(bytes: Vec<u8>, hint_ext: Option<&str>) -> Result<Self, AudioError> {
        if bytes.is_empty() {
            return Err(AudioError::Backend("audio payload is empty".to_owned()));
        }
        Self::from_media_source(Box::new(Cursor::new(bytes)), hint_ext)
    }

    /// Creates an incremental `symphonia` stream reader from any [`MediaSource`].
    pub fn from_media_source(
        source: Box<dyn MediaSource>,
        hint_ext: Option<&str>,
    ) -> Result<Self, AudioError> {
        let mss = MediaSourceStream::new(source, Default::default());
        let mut hint = Hint::new();
        if let Some(ext) = hint_ext.map(|s| s.trim().trim_start_matches('.'))
            && !ext.is_empty()
        {
            hint.with_extension(ext);
        }
        let format = symphonia::default::get_probe()
            .format(
                &hint,
                mss,
                &FormatOptions::default(),
                &MetadataOptions::default(),
            )
            .map_err(|e| AudioError::Backend(format!("probe error: {e}")))?
            .format;
        let track = format
            .tracks()
            .iter()
            .find(|t| t.codec_params.codec != CODEC_TYPE_NULL)
            .ok_or_else(|| AudioError::Backend("no playable audio track".to_owned()))?;
        let (track_id, params) = (track.id, track.codec_params.clone());
        let sr = params
            .sample_rate
            .ok_or_else(|| AudioError::Backend("missing rate".to_owned()))?;
        let decoder = symphonia::default::get_codecs()
            .make(&params, &DecoderOptions::default())
            .map_err(|e| AudioError::Backend(format!("decoder init error: {e}")))?;
        Ok(Self {
            format,
            decoder,
            track_id,
            sample_rate: sr.max(1),
            pending: Vec::new(),
            pending_off: 0,
            eof: false,
        })
    }
}

#[cfg(feature = "audio-codecs")]
impl AudioStreamSource for SymphoniaStreamReader {
    fn sample_rate(&self) -> u32 {
        self.sample_rate
    }

    fn read_frames(&mut self, out_interleaved_stereo: &mut [f32]) -> Result<usize, AudioError> {
        let want = out_interleaved_stereo.len() / 2;
        if want == 0 {
            return Ok(0);
        }
        let mut written = (self.pending.len().saturating_sub(self.pending_off) / 2).min(want);
        if written > 0 {
            let end = self.pending_off + written * 2;
            out_interleaved_stereo[..written * 2]
                .copy_from_slice(&self.pending[self.pending_off..end]);
            self.pending_off = end;
        }
        if self.pending_off >= self.pending.len() {
            self.pending.clear();
            self.pending_off = 0;
        }
        while written < want && !self.eof {
            let pkt = match self.format.next_packet() {
                Ok(p) => p,
                Err(SymphoniaError::IoError(e))
                    if e.kind() == std::io::ErrorKind::UnexpectedEof =>
                {
                    self.eof = true;
                    break;
                }
                Err(SymphoniaError::ResetRequired) => {
                    self.decoder.reset();
                    continue;
                }
                Err(e) => return Err(AudioError::Backend(format!("packet error: {e}"))),
            };
            if pkt.track_id() != self.track_id {
                continue;
            }
            let decoded = match self.decoder.decode(&pkt) {
                Ok(b) => b,
                Err(SymphoniaError::DecodeError(_)) => continue,
                Err(SymphoniaError::IoError(e))
                    if e.kind() == std::io::ErrorKind::UnexpectedEof =>
                {
                    self.eof = true;
                    break;
                }
                Err(e) => return Err(AudioError::Backend(format!("decode error: {e}"))),
            };
            let spec = *decoded.spec();
            let ch = spec.channels.count();
            if ch == 0 {
                continue;
            }
            let mut sb = SampleBuffer::<f32>::new(decoded.capacity() as u64, spec);
            sb.copy_interleaved_ref(decoded);
            for frame in sb.samples().chunks_exact(ch) {
                let l = sanitize_sample(frame[0]);
                let r = if ch == 1 {
                    l
                } else {
                    sanitize_sample(frame[1])
                };
                if written < want {
                    out_interleaved_stereo[written * 2] = l;
                    out_interleaved_stereo[written * 2 + 1] = r;
                    written += 1;
                } else {
                    self.pending.extend_from_slice(&[l, r]);
                }
            }
        }
        Ok(written)
    }

    fn seek_start(&mut self) -> Result<(), AudioError> {
        self.pending.clear();
        self.pending_off = 0;
        self.eof = false;
        self.decoder.reset();
        let target = SeekTo::Time {
            time: Time::new(0, 0.0),
            track_id: Some(self.track_id),
        };
        self.format
            .seek(SeekMode::Accurate, target)
            .map_err(|e| AudioError::Backend(format!("symphonia seek error: {e}")))?;
        Ok(())
    }
}

/// Bounded circular stereo `f32` ring buffer pulling incremental chunks from an
/// [`AudioStreamSource`] with seamless looping and gain/fade envelopes.
pub struct RingBufferedBgmStream {
    source: Box<dyn AudioStreamSource>,
    ring: Vec<f32>,
    capacity_frames: usize,
    read_pos: usize,
    write_pos: usize,
    buffered_frames: usize,
    looped: bool,
    eof: bool,
    gain: f32,
    fade_gain: f32,
    fade_target: f32,
    fade_step: f32,
    scratch: Vec<f32>,
}

impl fmt::Debug for RingBufferedBgmStream {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("RingBufferedBgmStream")
            .field("capacity_frames", &self.capacity_frames)
            .field("buffered_frames", &self.buffered_frames)
            .finish_non_exhaustive()
    }
}

impl RingBufferedBgmStream {
    /// Creates a ring-buffered stream backed by `source` with fixed `capacity_frames` capacity.
    #[must_use]
    pub fn new(source: Box<dyn AudioStreamSource>, capacity_frames: usize) -> Self {
        let cap = capacity_frames.max(1);
        let chunk = DEFAULT_STREAM_CHUNK_FRAMES.min(cap);
        Self {
            source,
            ring: vec![0.0; cap.saturating_mul(2)],
            capacity_frames: cap,
            read_pos: 0,
            write_pos: 0,
            buffered_frames: 0,
            looped: true,
            eof: false,
            gain: 1.0,
            fade_gain: 1.0,
            fade_target: 1.0,
            fade_step: 0.0,
            scratch: vec![0.0; chunk.saturating_mul(2)],
        }
    }

    /// Returns the bounded ring buffer capacity in stereo frames.
    #[must_use]
    pub const fn capacity_frames(&self) -> usize {
        self.capacity_frames
    }
    /// Returns the number of stereo frames currently queued inside the ring buffer.
    #[must_use]
    pub const fn buffered_frames(&self) -> usize {
        self.buffered_frames
    }
    /// Returns the underlying stream's native sample rate in Hz.
    #[must_use]
    pub fn sample_rate(&self) -> u32 {
        self.source.sample_rate()
    }
    /// Returns `true` when the stream wraps seamlessly on EOF.
    #[must_use]
    pub const fn is_looped(&self) -> bool {
        self.looped
    }
    /// Configures whether EOF rewinds to the start (`true`) or stops (`false`).
    pub fn set_looped(&mut self, looped: bool) {
        self.looped = looped;
        if looped {
            self.eof = false;
        }
    }
    /// Returns `true` when a non-looped source reached EOF with zero buffered frames remaining.
    #[must_use]
    pub const fn is_eof(&self) -> bool {
        self.eof && self.buffered_frames == 0
    }
    /// Returns the stream linear gain (`0.0..=2.0`).
    #[must_use]
    pub const fn gain(&self) -> f32 {
        self.gain
    }
    /// Sets the stream linear gain (`0.0..=2.0`).
    pub fn set_gain(&mut self, gain: f32) {
        self.gain = if gain.is_finite() {
            canonicalize_f32(gain.clamp(0.0, 2.0))
        } else {
            0.0
        };
    }
    /// Starts a smooth fade from `fade_gain` to `target_gain` over `duration_frames` frames.
    pub fn fade_to(&mut self, target_gain: f32, duration_frames: usize) {
        let target = if target_gain.is_finite() {
            canonicalize_f32(target_gain.clamp(0.0, 2.0))
        } else {
            0.0
        };
        self.fade_target = target;
        if duration_frames == 0 {
            self.fade_gain = target;
            self.fade_step = 0.0;
        } else {
            self.fade_step = (target - self.fade_gain) / duration_frames as f32;
        }
    }
    /// Starts a fade-in from `0.0` to `1.0` over `duration_frames` frames.
    pub fn start_fade_in(&mut self, duration_frames: usize) {
        self.fade_gain = 0.0;
        self.fade_to(1.0, duration_frames);
    }

    /// Refills the ring buffer until at least `min_frames` (clamped to capacity) are buffered.
    pub fn refill(&mut self, min_frames: usize) -> Result<usize, AudioError> {
        let target = min_frames.min(self.capacity_frames);
        let mut added = 0usize;
        while self.buffered_frames < target && !self.eof {
            let ask = (target - self.buffered_frames)
                .min(self.scratch.len() / 2)
                .max(1);
            let mut got = self.source.read_frames(&mut self.scratch[..ask * 2])?;
            if got == 0 {
                if self.looped {
                    self.source.seek_start()?;
                    got = self.source.read_frames(&mut self.scratch[..ask * 2])?;
                }
                if got == 0 {
                    self.eof = true;
                    break;
                }
            }
            for i in 0..got {
                let (s, d) = (i * 2, self.write_pos * 2);
                self.ring[d] = self.scratch[s];
                self.ring[d + 1] = self.scratch[s + 1];
                self.write_pos = (self.write_pos + 1) % self.capacity_frames;
                self.buffered_frames += 1;
            }
            added += got;
        }
        Ok(added)
    }

    /// Pops up to `frames` buffered stereo frames (`frames * 2` interleaved samples).
    #[must_use]
    pub fn pop_stereo_frames(&mut self, frames: usize) -> Vec<f32> {
        let mut out = vec![0.0f32; frames.min(self.buffered_frames).saturating_mul(2)];
        let _ = self.pop_stereo_into(&mut out);
        out
    }

    /// Pops up to `out.len() / 2` stereo frames into `out`, returning frames popped.
    pub fn pop_stereo_into(&mut self, out: &mut [f32]) -> usize {
        let take = (out.len() / 2).min(self.buffered_frames);
        for i in 0..take {
            let (src, dst) = (self.read_pos * 2, i * 2);
            let mult = canonicalize_f32(self.gain * self.fade_gain);
            out[dst] = canonicalize_f32(self.ring[src] * mult);
            out[dst + 1] = canonicalize_f32(self.ring[src + 1] * mult);
            self.read_pos = (self.read_pos + 1) % self.capacity_frames;
            self.buffered_frames -= 1;
            if self.fade_step != 0.0 {
                self.fade_gain += self.fade_step;
                let done = (self.fade_step > 0.0 && self.fade_gain >= self.fade_target)
                    || (self.fade_step < 0.0 && self.fade_gain <= self.fade_target);
                if done {
                    self.fade_gain = self.fade_target;
                    self.fade_step = 0.0;
                }
            }
        }
        take
    }
}

/// High-level streaming BGM track pairing `track_id`, [`RingBufferedBgmStream`], and resampler.
#[derive(Debug)]
pub struct StreamingAudioTrack {
    track_id: String,
    ring: RingBufferedBgmStream,
    resample_pos: f64,
    prev_frame: [f32; 2],
    curr_frame: [f32; 2],
    primed: bool,
}

impl StreamingAudioTrack {
    /// Creates a [`StreamingAudioTrack`] with explicit ring buffer capacity in stereo frames.
    #[must_use]
    pub fn new(
        track_id: impl Into<String>,
        source: Box<dyn AudioStreamSource>,
        cap: usize,
    ) -> Self {
        Self {
            track_id: track_id.into(),
            ring: RingBufferedBgmStream::new(source, cap),
            resample_pos: 0.0,
            prev_frame: [0.0, 0.0],
            curr_frame: [0.0, 0.0],
            primed: false,
        }
    }
    /// Creates a [`StreamingAudioTrack`] using [`DEFAULT_RING_CAPACITY_FRAMES`].
    #[must_use]
    pub fn with_default_capacity(
        id: impl Into<String>,
        source: Box<dyn AudioStreamSource>,
    ) -> Self {
        Self::new(id, source, DEFAULT_RING_CAPACITY_FRAMES)
    }
    /// Returns the BGM track identifier.
    #[must_use]
    pub fn track_id(&self) -> &str {
        &self.track_id
    }
    /// Returns the source stream sample rate in Hz.
    #[must_use]
    pub fn source_sample_rate(&self) -> u32 {
        self.ring.sample_rate()
    }
    /// Returns the current buffered stereo frame count inside the ring buffer.
    #[must_use]
    pub const fn buffered_frames(&self) -> usize {
        self.ring.buffered_frames()
    }
    /// Returns the bounded ring buffer capacity in stereo frames.
    #[must_use]
    pub const fn capacity_frames(&self) -> usize {
        self.ring.capacity_frames()
    }
    /// Enables or disables seamless looping at stream EOF.
    pub fn set_looped(&mut self, looped: bool) {
        self.ring.set_looped(looped);
    }
    /// Sets the track linear gain (`0.0..=2.0`).
    pub fn set_gain(&mut self, gain: f32) {
        self.ring.set_gain(gain);
    }
    /// Starts a gain fade over `duration_frames` source frames.
    pub fn fade_to(&mut self, target_gain: f32, duration_frames: usize) {
        self.ring.fade_to(target_gain, duration_frames);
    }
    /// Returns `true` when non-looped playback reached EOF with zero buffered frames remaining.
    #[must_use]
    pub const fn is_eof(&self) -> bool {
        self.ring.is_eof()
    }

    /// Pulls `frames` interleaved stereo `f32` samples at `out_sample_rate`.
    pub fn pop_mixed_frames(&mut self, frames: usize, out_sr: u32) -> Result<Vec<f32>, AudioError> {
        let mut out = vec![0.0f32; frames.saturating_mul(2)];
        self.pop_mixed_into(&mut out, out_sr)?;
        Ok(out)
    }

    /// Pulls `out.len() / 2` stereo frames into `out` at `out_sample_rate`.
    pub fn pop_mixed_into(&mut self, out: &mut [f32], out_sr: u32) -> Result<(), AudioError> {
        let total = out.len() / 2;
        if total == 0 {
            return Ok(());
        }
        let (src_sr, dst_sr) = (self.ring.sample_rate().max(1), out_sr.max(1));
        let chunk_lim = self.ring.capacity_frames().min(DEFAULT_STREAM_CHUNK_FRAMES);
        if src_sr == dst_sr && !self.primed {
            let mut off = 0usize;
            while off < total {
                let want = (total - off).min(chunk_lim);
                self.ring.refill(want)?;
                let popped = self
                    .ring
                    .pop_stereo_into(&mut out[off * 2..(off + want) * 2]);
                if popped < want {
                    out[(off + popped) * 2..].fill(0.0);
                    break;
                }
                off += want;
            }
            return Ok(());
        }
        if !self.primed {
            self.ring.refill(chunk_lim.max(2))?;
            self.prev_frame = self.pull_one(chunk_lim)?;
            self.curr_frame = self.pull_one(chunk_lim)?;
            self.resample_pos = 0.0;
            self.primed = true;
        }
        let step = f64::from(src_sr) / f64::from(dst_sr);
        for i in 0..total {
            while self.resample_pos >= 1.0 {
                self.resample_pos -= 1.0;
                self.prev_frame = self.curr_frame;
                self.curr_frame = self.pull_one(chunk_lim)?;
            }
            let frac = self.resample_pos as f32;
            let l = self.prev_frame[0] + (self.curr_frame[0] - self.prev_frame[0]) * frac;
            let r = self.prev_frame[1] + (self.curr_frame[1] - self.prev_frame[1]) * frac;
            out[i * 2] = canonicalize_f32(l);
            out[i * 2 + 1] = canonicalize_f32(r);
            self.resample_pos += step;
        }
        Ok(())
    }

    fn pull_one(&mut self, refill_target: usize) -> Result<[f32; 2], AudioError> {
        if self.ring.buffered_frames() == 0 {
            self.ring.refill(refill_target)?;
        }
        let mut frame = [0.0f32; 2];
        let _ = self.ring.pop_stereo_into(&mut frame);
        Ok(frame)
    }
}

#[cfg(feature = "audio-codecs")]
#[inline]
fn sanitize_sample(sample: f32) -> f32 {
    if sample.is_finite() {
        canonicalize_f32(sample.clamp(-1.0, 1.0))
    } else {
        0.0
    }
}
