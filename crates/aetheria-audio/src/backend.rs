//! Backend-agnostic audio playback trait, request/handle types, and headless [`NullAudioBackend`].

use std::collections::BTreeMap;

use aetheria_math::canonicalize_f32;
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use thiserror::Error;

use crate::wav::{WavError, parse_wav_header};

/// Mixer bus routing target matching `tables/audio.toml`.
#[derive(
    Copy, Clone, Debug, Eq, PartialEq, Ord, PartialOrd, Hash, Serialize, Deserialize, JsonSchema,
)]
#[serde(rename_all = "lowercase")]
pub enum AudioBus {
    /// Master output bus controlling overall volume.
    Master,
    /// Looping background music bus.
    Bgm,
    /// World/gameplay sound effects bus.
    Sfx,
    /// Non-spatial user interface feedback bus.
    Ui,
}

/// Opaque handle returned when a backend accepts a playback request.
#[derive(
    Copy, Clone, Debug, Eq, PartialEq, Ord, PartialOrd, Hash, Serialize, Deserialize, JsonSchema,
)]
pub struct VoiceHandle(pub u64);

/// Errors emitted by audio asset loading, lookup, or backend dispatch.
#[derive(Clone, Debug, Eq, PartialEq, Error)]
pub enum AudioError {
    /// Referenced asset ID was not loaded into the backend.
    #[error("unknown audio asset `{0}`")]
    UnknownAsset(String),
    /// Referenced cue ID was not found in `tables/audio.toml`.
    #[error("unknown audio cue `{0}`")]
    UnknownCue(String),
    /// Referenced BGM track ID was not found in `tables/audio.toml`.
    #[error("unknown BGM track `{0}`")]
    UnknownTrack(String),
    /// Audio bytes failed format validation.
    #[error("invalid audio format: {0}")]
    InvalidFormat(#[from] WavError),
    /// A synthesis, routing, or configuration parameter failed validation.
    #[error("invalid audio parameter: {0}")]
    InvalidParameter(String),
    /// Backend-specific runtime error.
    #[error("audio backend error: {0}")]
    Backend(String),
}

/// Resolved playback parameters passed to [`AudioBackend::play_sfx`].
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct AudioPlayRequest {
    /// Source cue identifier from `tables/audio.toml`.
    pub cue_id: String,
    /// Content asset identifier from `assets/manifest.toml`.
    pub asset_id: String,
    /// Destination mixer bus.
    pub bus: AudioBus,
    /// Effective linear gain after bus scaling, intensity, and spatial attenuation.
    pub gain: f32,
    /// Playback speed/pitch multiplier (`1.0` = nominal).
    pub pitch: f32,
    /// Stereo pan in `[-1.0, 1.0]` (`-1.0` = hard left, `0.0` = center, `1.0` = hard right).
    pub pan: f32,
    /// Whether playback loops until stopped.
    pub looping: bool,
    /// Presentation clock timestamp in milliseconds when triggered.
    pub now_ms: u64,
    /// Optional originating simulation tick.
    pub tick: Option<u64>,
    /// Optional world coordinates where the cue originated.
    pub world_pos: Option<[f32; 2]>,
}

/// Structured audio event captured by [`NullAudioBackend`] for headless CI inspection.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
pub enum RecordedAudioEvent {
    /// `load_asset` was called.
    AssetLoaded {
        /// Loaded asset identifier.
        id: String,
        /// Byte length of the provided payload.
        bytes_len: usize,
    },
    /// `play_sfx` accepted a playback request.
    SfxPlayed {
        /// Assigned voice handle.
        handle: VoiceHandle,
        /// Playback request details.
        request: AudioPlayRequest,
    },
    /// `set_bgm` switched the active music track.
    BgmChanged {
        /// New track identifier.
        track_id: String,
        /// Crossfade duration in milliseconds.
        crossfade_ms: u32,
    },
    /// `set_bus_gain` updated a mixer bus gain.
    BusGainSet {
        /// Target bus.
        bus: AudioBus,
        /// Canonicalized linear gain.
        gain: f32,
    },
    /// `update_listener` updated listener coordinates.
    ListenerUpdated {
        /// Listener world X coordinate.
        x: f32,
        /// Listener world Y coordinate.
        y: f32,
    },
    /// `stop_all` halted all active voices.
    AllStopped,
}

/// Backend contract for audio decoding and playback (ADR-0009 §4).
pub trait AudioBackend: Send {
    /// Loads and registers raw encoded audio bytes under `id`.
    fn load_asset(&mut self, id: &str, bytes: &[u8]) -> Result<(), AudioError>;
    /// Plays a resolved one-shot or looping SFX request.
    fn play_sfx(&mut self, cue: &AudioPlayRequest) -> Result<VoiceHandle, AudioError>;
    /// Switches the active BGM track with the requested crossfade duration.
    fn set_bgm(&mut self, track_id: &str, crossfade_ms: u32) -> Result<(), AudioError>;
    /// Updates the linear gain of a mixer bus.
    fn set_bus_gain(&mut self, bus: AudioBus, gain: f32);
    /// Updates the 2D listener world coordinates.
    fn update_listener(&mut self, x: f32, y: f32);
    /// Immediately stops all playing voices.
    fn stop_all(&mut self);
}

/// Default zero-dependency, `wasm32`-clean audio backend for headless runs and CI assertions.
///
/// Records every asset load, SFX trigger, BGM transition, bus gain update, listener update,
/// and stop command in deterministic call order.
#[derive(Clone, Debug)]
pub struct NullAudioBackend {
    assets: BTreeMap<String, usize>,
    bus_gains: BTreeMap<AudioBus, f32>,
    listener: [f32; 2],
    current_bgm: Option<String>,
    next_handle: u64,
    events: Vec<RecordedAudioEvent>,
    validate_wav_on_load: bool,
}

impl Default for NullAudioBackend {
    fn default() -> Self {
        let mut bus_gains = BTreeMap::new();
        bus_gains.insert(AudioBus::Master, 1.0);
        bus_gains.insert(AudioBus::Bgm, 0.7);
        bus_gains.insert(AudioBus::Sfx, 0.9);
        bus_gains.insert(AudioBus::Ui, 0.8);
        Self {
            assets: BTreeMap::new(),
            bus_gains,
            listener: [0.0, 0.0],
            current_bgm: None,
            next_handle: 1,
            events: Vec::new(),
            validate_wav_on_load: false,
        }
    }
}

impl NullAudioBackend {
    /// Creates a new [`NullAudioBackend`] with default bus gains.
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// Enables strict WAV PCM header validation during [`AudioBackend::load_asset`].
    #[must_use]
    pub fn with_wav_validation(mut self) -> Self {
        self.validate_wav_on_load = true;
        self
    }

    /// Returns all recorded audio events in call order.
    #[must_use]
    pub fn events(&self) -> &[RecordedAudioEvent] {
        &self.events
    }

    /// Clears the recorded event log without unloading assets or resetting mixer state.
    pub fn clear_events(&mut self) {
        self.events.clear();
    }

    /// Returns the loaded asset map (`asset_id -> byte_length`).
    #[must_use]
    pub fn loaded_assets(&self) -> &BTreeMap<String, usize> {
        &self.assets
    }

    /// Returns the current linear gain for `bus`.
    #[must_use]
    pub fn bus_gain(&self, bus: AudioBus) -> f32 {
        self.bus_gains.get(&bus).copied().unwrap_or(1.0)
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

    /// Returns the number of recorded [`RecordedAudioEvent::SfxPlayed`] events.
    #[must_use]
    pub fn sfx_count(&self) -> usize {
        self.events
            .iter()
            .filter(|ev| matches!(ev, RecordedAudioEvent::SfxPlayed { .. }))
            .count()
    }
}

impl AudioBackend for NullAudioBackend {
    fn load_asset(&mut self, id: &str, bytes: &[u8]) -> Result<(), AudioError> {
        if self.validate_wav_on_load {
            let _ = parse_wav_header(bytes)?;
        }
        self.assets.insert(id.to_owned(), bytes.len());
        self.events.push(RecordedAudioEvent::AssetLoaded {
            id: id.to_owned(),
            bytes_len: bytes.len(),
        });
        Ok(())
    }

    fn play_sfx(&mut self, cue: &AudioPlayRequest) -> Result<VoiceHandle, AudioError> {
        let handle = VoiceHandle(self.next_handle);
        self.next_handle = self.next_handle.saturating_add(1);
        self.events.push(RecordedAudioEvent::SfxPlayed {
            handle,
            request: cue.clone(),
        });
        Ok(handle)
    }

    fn set_bgm(&mut self, track_id: &str, crossfade_ms: u32) -> Result<(), AudioError> {
        self.current_bgm = Some(track_id.to_owned());
        self.events.push(RecordedAudioEvent::BgmChanged {
            track_id: track_id.to_owned(),
            crossfade_ms,
        });
        Ok(())
    }

    fn set_bus_gain(&mut self, bus: AudioBus, gain: f32) {
        let clean = canonicalize_f32(if gain.is_finite() { gain.max(0.0) } else { 0.0 });
        self.bus_gains.insert(bus, clean);
        self.events
            .push(RecordedAudioEvent::BusGainSet { bus, gain: clean });
    }

    fn update_listener(&mut self, x: f32, y: f32) {
        let cx = canonicalize_f32(x);
        let cy = canonicalize_f32(y);
        self.listener = [cx, cy];
        self.events
            .push(RecordedAudioEvent::ListenerUpdated { x: cx, y: cy });
    }

    fn stop_all(&mut self) {
        self.current_bgm = None;
        self.events.push(RecordedAudioEvent::AllStopped);
    }
}
