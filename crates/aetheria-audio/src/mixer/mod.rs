//! Pure safe Rust stereo `f32` software audio mixer implementing [`AudioBackend`].
//!
//! Decodes WAV PCM assets, mixes active SFX/UI/BGM/adaptive-music voices with constant-power
//! stereo panning, Schroeder reverb send, SFX-keyed BGM sidechain ducking, and a configurable
//! master biquad filter (e.g., low-pass muffle when paused). 100% `wasm32`-clean with zero
//! `unsafe` code or audio-driver dependencies.

mod fx_ops;
mod mixer_impl;
mod render_ops;
mod streaming_ops;
mod synth_ops;
#[cfg(test)]
mod tests;
mod types;

pub use mixer_impl::SoftwareMixerBackend;
pub use streaming_ops::WavChunkStreamReader;
pub use types::{DEFAULT_MIXER_MAX_VOICES, DEFAULT_SAMPLE_RATE};
