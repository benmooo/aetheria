//! Data-driven, presentation-only audio abstraction, planner, schema validator,
//! pure-Rust WAV header parser, DSP effects, adaptive music controller, and stereo
//! software mixer.
//!
//! Strictly downstream of `aetheria-sim`: consumes read-only [`aetheria_sim::PresentationCue`]
//! values and never mutates simulation state or `BLAKE3` state hashes. Default builds have
//! zero audio-driver dependencies and compile cleanly for `wasm32-unknown-unknown`.

pub mod adaptive;
pub mod backend;
pub mod bus_graph;
mod bus_graph_mix;
pub mod bus_graph_types;
#[cfg(feature = "audio-codecs")]
pub mod codecs;
pub mod dsp;
pub mod mixer;
pub mod planner;
pub mod priority;
pub mod schema;
pub mod snapshots;
pub mod streaming;
pub mod synth;
pub mod wav;

pub use adaptive::{
    ADAPTIVE_LAYER_COUNT, AdaptiveLayerState, AdaptiveMusicConfig, AdaptiveMusicController,
    LayeringMode, MusicIntensity,
};
pub use backend::{
    AudioBackend, AudioBus, AudioError, AudioPlayRequest, NullAudioBackend, RecordedAudioEvent,
    VoiceHandle,
};
pub use bus_graph::{
    AudioBusGraph, AudioBusGraphError, AudioBusGraphSummary, AudioBusNode, AudioBusSend,
    DEFAULT_BGM_BUS_GAIN, DEFAULT_MASTER_BUS_GAIN, DEFAULT_SFX_BUS_GAIN, DEFAULT_UI_BUS_GAIN,
    MAX_BUS_GAIN,
};
#[cfg(feature = "audio-codecs")]
pub use codecs::{DecodedAudioPcm, decode_audio_bytes};
pub use dsp::{
    AudioEffectChain, AudioEffectStage, BiquadFilter, BiquadFilterKind, DelayLine, EqBand,
    EqBandKind, ParametricEq, SchroederReverb, SidechainDucker, StereoBiquadFilter, soft_limit,
};
pub use mixer::{DEFAULT_MIXER_MAX_VOICES, DEFAULT_SAMPLE_RATE, SoftwareMixerBackend};
pub use planner::{
    AudioPlanner, DEFAULT_GLOBAL_MAX_VOICES, DEFAULT_PRESENTATION_SEED, DEFAULT_VOICE_DURATION_MS,
    DropReason, PlanOutcome, PlannerStats,
};
pub use priority::{
    OCCLUSION_CLOSED_CUTOFF_HZ, OCCLUSION_MIN_GAIN, OCCLUSION_OPEN_CUTOFF_HZ, VoicePlayOptions,
    VoicePriority, VoiceRuntimeMeta, VoiceStealStats, occlusion_cutoff_hz,
    occlusion_gain_multiplier, sanitize_occlusion, select_steal_victim,
};
pub use schema::{
    AudioBusesSpec, AudioCueDef, AudioTableSpec, BgmTrackDef, audio_table_json_schema,
    parse_audio_table, validate_audio_table, validate_audio_table_with_manifest,
};
pub use snapshots::{AudioBusSnapshotBlend, MixerSnapshot};
#[cfg(feature = "audio-codecs")]
pub use streaming::SymphoniaStreamReader;
pub use streaming::{
    AudioStreamSource, DEFAULT_RING_CAPACITY_FRAMES, DEFAULT_STREAM_CHUNK_FRAMES,
    RingBufferedBgmStream, StreamingAudioTrack, WavChunkStreamReader,
};
pub use synth::{
    AdsrEnvelope, MAX_SYNTH_DURATION_MS, MAX_SYNTH_GAIN, MAX_SYNTH_SAMPLE_RATE,
    MIN_SYNTH_SAMPLE_RATE, ProceduralSynth, SynthWaveform, SynthesizedClip,
};
pub use wav::{WavError, WavFormat, WavInfo, parse_wav_header, wav_pcm_bytes};

/// Returns this crate's canonical workspace name.
pub const fn crate_name() -> &'static str {
    "aetheria-audio"
}
