use std::collections::BTreeMap;
use std::sync::Arc;

use aetheria_math::canonicalize_f32;

use crate::adaptive::{AdaptiveMusicConfig, AdaptiveMusicController, MusicIntensity};
use crate::backend::{AudioBackend, AudioBus, AudioError, AudioPlayRequest, VoiceHandle};
use crate::bus_graph_mix::{LiveBusGraph, MixScratch};
use crate::dsp::{
    AudioEffectChain, BiquadFilterKind, SchroederReverb, SidechainDucker, StereoBiquadFilter,
};
use crate::priority::{
    VoicePlayOptions, VoicePriority, VoiceRuntimeMeta, VoiceSlotSpec, VoiceStealStats,
    push_voice_slot, retain_voice_slots,
};
use crate::streaming::StreamingAudioTrack;
use crate::wav::{parse_wav_header, wav_pcm_bytes};

use super::types::{
    ActiveVoice, DEFAULT_MIXER_MAX_VOICES, DEFAULT_SAMPLE_RATE, DecodedBuffer,
    decode_wav_to_stereo_f32, sanitize_unit,
};

/// Pure-Rust software mixer implementing [`AudioBackend`] and rendering stereo `f32` PCM.
pub struct SoftwareMixerBackend {
    pub(super) sample_rate: u32,
    pub(super) max_voices: usize,
    pub(super) assets: BTreeMap<String, DecodedBuffer>,
    pub(super) bus_gains: BTreeMap<AudioBus, f32>,
    pub(super) bus_reverb_sends: BTreeMap<AudioBus, f32>,
    pub(super) listener: [f32; 2],
    pub(super) current_bgm: Option<String>,
    pub(super) next_handle: u64,
    pub(super) next_voice_seq: u64,
    pub(super) voices: Vec<ActiveVoice>,
    pub(super) voice_meta: Vec<VoiceRuntimeMeta>,
    pub(super) steal_stats: VoiceStealStats,
    pub(super) reverb: SchroederReverb,
    pub(super) reverb_room_size: f32,
    pub(super) reverb_damping: f32,
    pub(super) bgm_ducker: SidechainDucker,
    pub(super) sidechain_enabled: bool,
    pub(super) master_filter: StereoBiquadFilter,
    pub(super) master_filter_enabled: bool,
    pub(super) adaptive: AdaptiveMusicController,
    pub(super) streaming_bgm: Option<StreamingAudioTrack>,
    pub(super) stream_scratch: Vec<f32>,
    pub(super) live_graph: Option<LiveBusGraph>,
    pub(super) live_graph_scratch: MixScratch,
    pub(super) master_effect_chain: Option<AudioEffectChain>,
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
            next_voice_seq: 1,
            voices: Vec::new(),
            voice_meta: Vec::new(),
            steal_stats: VoiceStealStats::default(),
            reverb: SchroederReverb::new(sr as f32),
            reverb_room_size: 0.78,
            reverb_damping: 0.30,
            bgm_ducker: SidechainDucker::new(sr as f32),
            sidechain_enabled: true,
            master_filter: StereoBiquadFilter::low_pass(
                sr as f32,
                650.0,
                core::f32::consts::FRAC_1_SQRT_2,
            ),
            master_filter_enabled: false,
            adaptive: AdaptiveMusicController::new(adaptive_cfg),
            streaming_bgm: None,
            stream_scratch: Vec::new(),
            live_graph: None,
            live_graph_scratch: MixScratch::new(0),
            master_effect_chain: None,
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
        self.reverb_room_size = if room_size.is_finite() {
            room_size.clamp(0.0, 0.94)
        } else {
            0.78
        };
        self.reverb_damping = if damping.is_finite() {
            damping.clamp(0.0, 0.99)
        } else {
            0.30
        };
        self.reverb
            .set_params(self.reverb_room_size, self.reverb_damping, wet_mix);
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
    pub fn register_stereo_pcm(
        &mut self,
        id: &str,
        sample_rate: u32,
        stereo_interleaved: Vec<f32>,
    ) {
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
        self.retain_voices(|v| v.adaptive_layer != Some(layer.index()));

        let handle = self.alloc_handle();
        let rate = f64::from(buffer.sample_rate) / f64::from(self.sample_rate);
        self.push_voice_with_options(
            ActiveVoice {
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
            },
            handle,
            VoicePlayOptions::new(VoicePriority::Critical, 0.0),
        );
        Ok(handle)
    }

    /// Plays an SFX cue with explicit [`VoicePriority`] and acoustic `occlusion` (`0.0..=1.0`).
    ///
    /// Returns `Ok(None)` if all active voices have strictly higher priority than `options.priority`.
    pub fn play_sfx_with_options(
        &mut self,
        cue: &AudioPlayRequest,
        options: VoicePlayOptions,
    ) -> Result<Option<VoiceHandle>, AudioError> {
        let buffer = self
            .assets
            .get(&cue.asset_id)
            .cloned()
            .ok_or_else(|| AudioError::UnknownAsset(cue.asset_id.clone()))?;
        let handle = self.alloc_handle();
        let voice = ActiveVoice::from_cue(buffer, cue, self.sample_rate);
        if self.push_voice_with_options(voice, handle, options) {
            Ok(Some(handle))
        } else {
            Ok(None)
        }
    }

    /// Updates live acoustic occlusion (`0.0..=1.0`) for an active voice handle.
    pub fn set_voice_occlusion(&mut self, handle: VoiceHandle, occlusion: f32) -> bool {
        let Some(m) = self.voice_meta.iter_mut().find(|m| m.handle == handle) else {
            return false;
        };
        m.set_occlusion(occlusion);
        true
    }

    /// Returns the current occlusion factor (`0.0..=1.0`) for an active voice handle.
    #[must_use]
    pub fn voice_occlusion(&self, handle: VoiceHandle) -> Option<f32> {
        self.voice_meta
            .iter()
            .find(|m| m.handle == handle)
            .map(|m| m.occlusion)
    }

    /// Returns the priority tier for an active voice handle.
    #[must_use]
    pub fn voice_priority(&self, handle: VoiceHandle) -> Option<VoicePriority> {
        self.voice_meta
            .iter()
            .find(|m| m.handle == handle)
            .map(|m| m.priority)
    }

    /// Returns active voice handles in deterministic slot order.
    #[must_use]
    pub fn active_voice_handles(&self) -> Vec<VoiceHandle> {
        self.voice_meta.iter().map(|m| m.handle).collect()
    }

    /// Returns cumulative voice stealing and priority-rejection counters.
    #[must_use]
    pub const fn steal_stats(&self) -> VoiceStealStats {
        self.steal_stats
    }

    fn alloc_handle(&mut self) -> VoiceHandle {
        let h = VoiceHandle(self.next_handle);
        self.next_handle = self.next_handle.saturating_add(1);
        h
    }

    pub(super) fn retain_voices(&mut self, keep: impl FnMut(&ActiveVoice) -> bool) {
        retain_voice_slots(&mut self.voices, &mut self.voice_meta, keep);
    }

    fn push_voice_with_options(
        &mut self,
        voice: ActiveVoice,
        handle: VoiceHandle,
        options: VoicePlayOptions,
    ) -> bool {
        let looping = voice.looping;
        push_voice_slot(
            &mut self.voices,
            &mut self.voice_meta,
            &mut self.next_voice_seq,
            &mut self.steal_stats,
            voice,
            VoiceSlotSpec {
                handle,
                looping,
                options,
                sample_rate: self.sample_rate,
                max_voices: self.max_voices,
            },
        )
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
        let opts = VoicePlayOptions::new(VoicePriority::Normal, 0.0);
        self.play_sfx_with_options(cue, opts)?
            .ok_or_else(|| AudioError::Backend("voice rejected by priority cap".to_owned()))
    }

    fn set_bgm(&mut self, track_id: &str, crossfade_ms: u32) -> Result<(), AudioError> {
        self.current_bgm = Some(track_id.to_owned());
        let fade_frames =
            ((f64::from(crossfade_ms) * 0.001) * f64::from(self.sample_rate)).round() as usize;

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
            self.streaming_bgm = None;
            let handle = self.alloc_handle();
            let rate = f64::from(buffer.sample_rate) / f64::from(self.sample_rate);
            let (fade_gain, fade_step_per_frame) = if fade_frames == 0 {
                (1.0, 0.0)
            } else {
                (0.0, 1.0 / fade_frames as f32)
            };
            self.push_voice_with_options(
                ActiveVoice {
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
                },
                handle,
                VoicePlayOptions::new(VoicePriority::Critical, 0.0),
            );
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
        self.voice_meta.clear();
        self.current_bgm = None;
        self.streaming_bgm = None;
        self.stream_scratch.clear();
        self.reverb.reset();
        self.bgm_ducker.reset();
        self.master_filter.reset();
        if let Some(chain) = self.master_effect_chain.as_mut() {
            chain.reset();
        }
    }
}
