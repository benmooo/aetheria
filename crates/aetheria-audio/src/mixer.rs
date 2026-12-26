//! Pure safe Rust stereo `f32` software audio mixer implementing [`AudioBackend`].
//!
//! Decodes WAV PCM assets, mixes active SFX/UI/BGM/adaptive-music voices with constant-power
//! stereo panning, Schroeder reverb send, SFX-keyed BGM sidechain ducking, and a configurable
//! master biquad filter (e.g., low-pass muffle when paused). 100% `wasm32`-clean with zero
//! `unsafe` code or audio-driver dependencies.

use std::collections::BTreeMap;
use std::sync::Arc;

use aetheria_math::{canonicalize_f32, cos_f32, sin_f32};
use core::f32::consts::FRAC_PI_4;

use crate::adaptive::{
    ADAPTIVE_LAYER_COUNT, AdaptiveMusicConfig, AdaptiveMusicController, MusicIntensity,
};
use crate::backend::{AudioBackend, AudioBus, AudioError, AudioPlayRequest, VoiceHandle};
use crate::dsp::{
    BiquadFilterKind, SchroederReverb, SidechainDucker, StereoBiquadFilter, soft_limit,
};
use crate::wav::{WavError, WavFormat, WavInfo, parse_wav_header, wav_pcm_bytes};

/// Default stereo mixer output sample rate in Hz.
pub const DEFAULT_SAMPLE_RATE: u32 = 44_100;

/// Default hard cap on simultaneous active voices in [`SoftwareMixerBackend`].
pub const DEFAULT_MIXER_MAX_VOICES: usize = 64;

/// Decoded interleaved stereo `f32` audio buffer shared across playing voices.
#[derive(Clone, Debug)]
struct DecodedBuffer {
    sample_rate: u32,
    frames: usize,
    /// Interleaved `[L0, R0, L1, R1, ...]` normalized into `[-1.0, 1.0]`.
    samples: Arc<[f32]>,
}

#[derive(Clone, Debug)]
struct ActiveVoice {
    buffer: DecodedBuffer,
    bus: AudioBus,
    pos: f64,
    rate: f64,
    gain_l: f32,
    gain_r: f32,
    looping: bool,
    /// Optional adaptive music layer index (`0..4`).
    adaptive_layer: Option<usize>,
    /// Linear crossfade ramp gain (`0.0..=1.0`) for BGM transitions.
    fade_gain: f32,
    fade_step_per_frame: f32,
    stop_after_fade: bool,
}

/// Pure-Rust software mixer implementing [`AudioBackend`] and rendering stereo `f32` PCM.
#[derive(Clone, Debug)]
pub struct SoftwareMixerBackend {
    sample_rate: u32,
    max_voices: usize,
    assets: BTreeMap<String, DecodedBuffer>,
    bus_gains: BTreeMap<AudioBus, f32>,
    bus_reverb_sends: BTreeMap<AudioBus, f32>,
    listener: [f32; 2],
    current_bgm: Option<String>,
    next_handle: u64,
    voices: Vec<ActiveVoice>,
    reverb: SchroederReverb,
    bgm_ducker: SidechainDucker,
    sidechain_enabled: bool,
    master_filter: StereoBiquadFilter,
    master_filter_enabled: bool,
    adaptive: AdaptiveMusicController,
}

impl Default for SoftwareMixerBackend {
    fn default() -> Self {
        Self::new(DEFAULT_SAMPLE_RATE)
    }
}

impl SoftwareMixerBackend {
    /// Creates a new [`SoftwareMixerBackend`] rendering at `sample_rate` Hz.
    #[must_use]
    pub fn new(sample_rate: u32) -> Self {
        let sr = sample_rate.max(1_000);
        let mut bus_gains = BTreeMap::new();
        bus_gains.insert(AudioBus::Master, 1.0);
        bus_gains.insert(AudioBus::Bgm, 0.7);
        bus_gains.insert(AudioBus::Sfx, 0.9);
        bus_gains.insert(AudioBus::Ui, 0.8);

        let mut bus_reverb_sends = BTreeMap::new();
        bus_reverb_sends.insert(AudioBus::Master, 0.0);
        bus_reverb_sends.insert(AudioBus::Bgm, 0.08);
        bus_reverb_sends.insert(AudioBus::Sfx, 0.14);
        bus_reverb_sends.insert(AudioBus::Ui, 0.0);

        let adaptive_cfg = AdaptiveMusicConfig {
            sample_rate: sr,
            ..AdaptiveMusicConfig::default()
        };

        Self {
            sample_rate: sr,
            max_voices: DEFAULT_MIXER_MAX_VOICES,
            assets: BTreeMap::new(),
            bus_gains,
            bus_reverb_sends,
            listener: [0.0, 0.0],
            current_bgm: None,
            next_handle: 1,
            voices: Vec::new(),
            reverb: SchroederReverb::new(sr as f32),
            bgm_ducker: SidechainDucker::new(sr as f32),
            sidechain_enabled: true,
            master_filter: StereoBiquadFilter::low_pass(
                sr as f32,
                650.0,
                core::f32::consts::FRAC_1_SQRT_2,
            ),
            master_filter_enabled: false,
            adaptive: AdaptiveMusicController::new(adaptive_cfg),
        }
    }

    /// Overrides the maximum concurrent voice count.
    #[must_use]
    pub fn with_max_voices(mut self, max_voices: usize) -> Self {
        self.max_voices = max_voices.max(1);
        self
    }

    /// Returns the mixer output sample rate in Hz.
    #[must_use]
    pub const fn sample_rate(&self) -> u32 {
        self.sample_rate
    }

    /// Returns the number of currently active voices.
    #[must_use]
    pub fn active_voice_count(&self) -> usize {
        self.voices.len()
    }

    /// Returns the last recorded listener coordinates `[x, y]`.
    #[must_use]
    pub const fn listener(&self) -> [f32; 2] {
        self.listener
    }

    /// Returns the currently active BGM track identifier, if any.
    #[must_use]
    pub fn current_bgm(&self) -> Option<&str> {
        self.current_bgm.as_deref()
    }

    /// Returns the linear gain for `bus`.
    #[must_use]
    pub fn bus_gain(&self, bus: AudioBus) -> f32 {
        self.bus_gains.get(&bus).copied().unwrap_or(1.0)
    }

    /// Sets the Schroeder reverb send level (`0.0..=1.0`) for `bus`.
    pub fn set_bus_reverb_send(&mut self, bus: AudioBus, amount: f32) {
        let clean = sanitize_unit(amount);
        self.bus_reverb_sends.insert(bus, clean);
    }

    /// Returns the Schroeder reverb send level for `bus`.
    #[must_use]
    pub fn bus_reverb_send(&self, bus: AudioBus) -> f32 {
        self.bus_reverb_sends.get(&bus).copied().unwrap_or(0.0)
    }

    /// Configures Schroeder reverb room size, high-frequency damping, and wet return level.
    pub fn set_reverb_params(&mut self, room_size: f32, damping: f32, wet_mix: f32) {
        self.reverb.set_params(room_size, damping, wet_mix);
    }

    /// Enables or disables SFX-keyed sidechain ducking of the BGM bus.
    pub fn set_sidechain_enabled(&mut self, enabled: bool) {
        self.sidechain_enabled = enabled;
        if !enabled {
            self.bgm_ducker.reset();
        }
    }

    /// Configures the BGM sidechain ducker parameters.
    pub fn set_sidechain_params(
        &mut self,
        threshold: f32,
        depth: f32,
        attack_ms: f32,
        release_ms: f32,
    ) {
        self.bgm_ducker
            .set_params(threshold, depth, attack_ms, release_ms);
    }

    /// Returns the most recent sidechain ducking gain multiplier applied to the BGM bus.
    #[must_use]
    pub const fn sidechain_gain(&self) -> f32 {
        self.bgm_ducker.current_gain()
    }

    /// Enables a master low-pass filter (e.g., `Some(650.0)` for pause muffle), or bypasses it
    /// with `None`.
    pub fn set_master_low_pass(&mut self, cutoff_hz: Option<f32>) {
        match cutoff_hz {
            Some(cutoff) => {
                self.master_filter.configure(
                    BiquadFilterKind::LowPass,
                    cutoff,
                    core::f32::consts::FRAC_1_SQRT_2,
                );
                if !self.master_filter_enabled {
                    self.master_filter.reset();
                }
                self.master_filter_enabled = true;
            }
            None => {
                self.master_filter_enabled = false;
                self.master_filter.reset();
            }
        }
    }

    /// Enables a master high-pass filter at `cutoff_hz`.
    pub fn set_master_high_pass(&mut self, cutoff_hz: f32) {
        self.master_filter.configure(
            BiquadFilterKind::HighPass,
            cutoff_hz,
            core::f32::consts::FRAC_1_SQRT_2,
        );
        if !self.master_filter_enabled {
            self.master_filter.reset();
        }
        self.master_filter_enabled = true;
    }

    /// Returns `true` when the master biquad filter is engaged.
    #[must_use]
    pub const fn is_master_filter_enabled(&self) -> bool {
        self.master_filter_enabled
    }

    /// Returns a shared reference to the 4-layer [`AdaptiveMusicController`].
    #[must_use]
    pub const fn adaptive_music(&self) -> &AdaptiveMusicController {
        &self.adaptive
    }

    /// Returns a mutable reference to the 4-layer [`AdaptiveMusicController`].
    pub fn adaptive_music_mut(&mut self) -> &mut AdaptiveMusicController {
        &mut self.adaptive
    }

    /// Queues a beat-quantized transition on the built-in adaptive music controller.
    pub fn set_music_intensity(&mut self, intensity: MusicIntensity) {
        self.adaptive.set_target_intensity(intensity);
    }

    /// Registers an already-decoded interleaved stereo `f32` buffer under `id`.
    pub fn register_stereo_pcm(&mut self, id: &str, sample_rate: u32, stereo_interleaved: Vec<f32>) {
        let frames = stereo_interleaved.len() / 2;
        let trimmed = stereo_interleaved[..frames * 2].to_vec();
        self.assets.insert(
            id.to_owned(),
            DecodedBuffer {
                sample_rate: sample_rate.max(1),
                frames,
                samples: Arc::from(trimmed),
            },
        );
    }

    /// Decodes an OGG/Vorbis, MP3, FLAC, or WAV payload via `symphonia` (`audio-codecs`) and
    /// registers the normalized interleaved stereo `f32` PCM buffer under `asset_id`.
    #[cfg(feature = "audio-codecs")]
    pub fn register_audio_bytes(
        &mut self,
        asset_id: impl Into<String>,
        bytes: &[u8],
        hint_ext: Option<&str>,
    ) -> Result<(), AudioError> {
        let decoded = crate::codecs::decode_audio_bytes(bytes, hint_ext)?;
        let id = asset_id.into();
        self.register_stereo_pcm(&id, decoded.sample_rate, decoded.stereo_f32);
        Ok(())
    }

    /// Returns `true` if `id` is loaded in this mixer.
    #[must_use]
    pub fn has_asset(&self, id: &str) -> bool {
        self.assets.contains_key(id)
    }

    /// Binds a loaded asset as a synchronized looping stem for an adaptive music intensity layer.
    pub fn bind_adaptive_layer(
        &mut self,
        layer: MusicIntensity,
        asset_id: &str,
    ) -> Result<VoiceHandle, AudioError> {
        let buffer = self
            .assets
            .get(asset_id)
            .cloned()
            .ok_or_else(|| AudioError::UnknownAsset(asset_id.to_owned()))?;
        self.adaptive.set_layer_asset(layer, asset_id);

        // Replace any existing voice bound to this same adaptive layer.
        self.voices
            .retain(|v| v.adaptive_layer != Some(layer.index()));

        let handle = self.alloc_handle();
        let rate = f64::from(buffer.sample_rate) / f64::from(self.sample_rate);
        self.push_voice(ActiveVoice {
            buffer,
            bus: AudioBus::Bgm,
            pos: 0.0,
            rate,
            gain_l: 1.0,
            gain_r: 1.0,
            looping: true,
            adaptive_layer: Some(layer.index()),
            fade_gain: 1.0,
            fade_step_per_frame: 0.0,
            stop_after_fade: false,
        });
        Ok(handle)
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

        for frame_idx in 0..frame_count {
            let layer_gains = self.adaptive.next_frame_gains();
            let mut bgm_l = 0.0f32;
            let mut bgm_r = 0.0f32;
            let mut sfx_l = 0.0f32;
            let mut sfx_r = 0.0f32;
            let mut ui_l = 0.0f32;
            let mut ui_r = 0.0f32;
            let mut direct_master_l = 0.0f32;
            let mut direct_master_r = 0.0f32;

            for voice in &mut self.voices {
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
                let sl = raw_l * voice.gain_l * v_gain;
                let sr = raw_r * voice.gain_r * v_gain;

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

                if voice.fade_step_per_frame != 0.0 {
                    voice.fade_gain =
                        (voice.fade_gain + voice.fade_step_per_frame).clamp(0.0, 1.0);
                    if (voice.fade_step_per_frame > 0.0 && voice.fade_gain >= 1.0)
                        || (voice.fade_step_per_frame < 0.0 && voice.fade_gain <= 0.0)
                    {
                        voice.fade_step_per_frame = 0.0;
                    }
                }
            }

            self.voices.retain(|v| !v.stop_after_fade || v.fade_gain > 0.0);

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
    }

    /// Convenience helper allocating and returning `frames * 2` interleaved stereo `f32` samples.
    #[must_use]
    pub fn render_stereo(&mut self, frames: usize) -> Vec<f32> {
        let mut buf = vec![0.0f32; frames.saturating_mul(2)];
        self.render_frames(&mut buf);
        buf
    }

    fn alloc_handle(&mut self) -> VoiceHandle {
        let h = VoiceHandle(self.next_handle);
        self.next_handle = self.next_handle.saturating_add(1);
        h
    }

    fn push_voice(&mut self, voice: ActiveVoice) {
        if self.voices.len() >= self.max_voices {
            // Steal the oldest non-looping voice if available; otherwise the oldest voice.
            if let Some(pos) = self.voices.iter().position(|v| !v.looping) {
                self.voices.remove(pos);
            } else if !self.voices.is_empty() {
                self.voices.remove(0);
            }
        }
        self.voices.push(voice);
    }
}

impl AudioBackend for SoftwareMixerBackend {
    fn load_asset(&mut self, id: &str, bytes: &[u8]) -> Result<(), AudioError> {
        let info = parse_wav_header(bytes)?;
        let pcm = wav_pcm_bytes(bytes, &info)?;
        let decoded = decode_wav_to_stereo_f32(&info, pcm)?;
        self.assets.insert(id.to_owned(), decoded);
        Ok(())
    }

    fn play_sfx(&mut self, cue: &AudioPlayRequest) -> Result<VoiceHandle, AudioError> {
        let buffer = self
            .assets
            .get(&cue.asset_id)
            .cloned()
            .ok_or_else(|| AudioError::UnknownAsset(cue.asset_id.clone()))?;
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
        let rate = (f64::from(buffer.sample_rate) / f64::from(self.sample_rate)) * pitch;
        let handle = self.alloc_handle();

        self.push_voice(ActiveVoice {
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
        });
        Ok(handle)
    }

    fn set_bgm(&mut self, track_id: &str, crossfade_ms: u32) -> Result<(), AudioError> {
        self.current_bgm = Some(track_id.to_owned());
        let fade_frames = ((f64::from(crossfade_ms) * 0.001) * f64::from(self.sample_rate))
            .round() as usize;

        // Fade out existing non-adaptive BGM voices.
        for voice in &mut self.voices {
            if voice.bus == AudioBus::Bgm && voice.adaptive_layer.is_none() {
                if fade_frames == 0 {
                    voice.fade_gain = 0.0;
                    voice.stop_after_fade = true;
                } else {
                    voice.fade_step_per_frame = -(1.0 / fade_frames as f32);
                    voice.stop_after_fade = true;
                }
            }
        }

        // Start matching loaded asset if present.
        if let Some(buffer) = self.assets.get(track_id).cloned() {
            let handle = self.alloc_handle();
            let _ = handle;
            let rate = f64::from(buffer.sample_rate) / f64::from(self.sample_rate);
            let (fade_gain, fade_step_per_frame) = if fade_frames == 0 {
                (1.0, 0.0)
            } else {
                (0.0, 1.0 / fade_frames as f32)
            };
            self.push_voice(ActiveVoice {
                buffer,
                bus: AudioBus::Bgm,
                pos: 0.0,
                rate,
                gain_l: 1.0,
                gain_r: 1.0,
                looping: true,
                adaptive_layer: None,
                fade_gain,
                fade_step_per_frame,
                stop_after_fade: false,
            });
        }
        Ok(())
    }

    fn set_bus_gain(&mut self, bus: AudioBus, gain: f32) {
        let clean = canonicalize_f32(if gain.is_finite() {
            gain.clamp(0.0, 2.0)
        } else {
            0.0
        });
        self.bus_gains.insert(bus, clean);
    }

    fn update_listener(&mut self, x: f32, y: f32) {
        self.listener = [canonicalize_f32(x), canonicalize_f32(y)];
    }

    fn stop_all(&mut self) {
        self.voices.clear();
        self.current_bgm = None;
        self.reverb.reset();
        self.bgm_ducker.reset();
        self.master_filter.reset();
    }
}

fn sample_voice(voice: &mut ActiveVoice) -> (f32, f32, bool) {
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

fn decode_wav_to_stereo_f32(info: &WavInfo, pcm: &[u8]) -> Result<DecodedBuffer, AudioError> {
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
                    let v = i32::from_le_bytes([
                        pcm[off],
                        pcm[off + 1],
                        pcm[off + 2],
                        pcm[off + 3],
                    ]);
                    (v as f32) / 2_147_483_648.0
                }
                (WavFormat::IeeeFloat, 32) => f32::from_le_bytes([
                    pcm[off],
                    pcm[off + 1],
                    pcm[off + 2],
                    pcm[off + 3],
                ]),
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
fn sanitize_unit(value: f32) -> f32 {
    if value.is_finite() {
        canonicalize_f32(value.clamp(0.0, 1.0))
    } else {
        0.0
    }
}
