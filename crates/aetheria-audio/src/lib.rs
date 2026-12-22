//! Data-driven, presentation-only audio abstraction, planner, schema validator,
//! and pure-Rust WAV header parser.
//!
//! Strictly downstream of `aetheria-sim`: consumes read-only [`aetheria_sim::PresentationCue`]
//! values and never mutates simulation state or `BLAKE3` state hashes. Default builds have
//! zero audio-driver dependencies and compile cleanly for `wasm32-unknown-unknown`.

pub mod backend;
pub mod planner;
pub mod schema;
pub mod wav;

pub use backend::{
    AudioBackend, AudioBus, AudioError, AudioPlayRequest, NullAudioBackend, RecordedAudioEvent,
    VoiceHandle,
};
pub use planner::{
    AudioPlanner, DEFAULT_GLOBAL_MAX_VOICES, DEFAULT_PRESENTATION_SEED, DEFAULT_VOICE_DURATION_MS,
    DropReason, PlanOutcome, PlannerStats,
};
pub use schema::{
    AudioBusesSpec, AudioCueDef, AudioTableSpec, BgmTrackDef, audio_table_json_schema,
    parse_audio_table, validate_audio_table, validate_audio_table_with_manifest,
};
pub use wav::{WavError, WavFormat, WavInfo, parse_wav_header, wav_pcm_bytes};

/// Returns this crate's canonical workspace name.
pub const fn crate_name() -> &'static str {
    "aetheria-audio"
}
