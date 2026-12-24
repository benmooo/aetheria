//! Thin player runtime shell integrating fixed-timestep simulation (`FrameClock`),
//! platform-agnostic input mapping (`InputFrameV2`), isolated `*.save.json` meta
//! persistence, downstream presentation/particles, data-driven audio, declarative
//! HUD/UI overlay composition, and Tier-2/CPU rendering (ADR-0009 §2, §4, §5, §6).
//!
//! Zero Director Console debug chrome is emitted by this crate. Default features
//! remain 100% offline and `wasm32-unknown-unknown`-clean for `--lib`.

pub mod host;
pub mod input;
pub mod project;
pub mod runtime;
pub mod save;

pub use host::{
    AudioOutputSink, DEFAULT_PAUSE_MUFFLE_CUTOFF_HZ, InteractivePlayerSession, NullWindowHost,
    RecordingAudioSink, WindowHost,
};
pub use input::{GamepadAxis, GamepadButton, InputMapper, MouseButton, RawInputEvent};
pub use project::{GameGenre, LoadedGameProject, ProjectLoadError, detect_genre};
pub use runtime::{
    PlayerConfig, PlayerError, PlayerRuntime, PlayerTelemetry, RenderBackendChoice,
    RenderedPlayerFrame, default_audio_table, default_hud_screen, default_locale_catalog,
    verify_save_isolation,
};
pub use save::{
    META_SAVE_SCHEMA_VERSION, META_SAVE_SUFFIX, MetaSave, PlayerSettings, SaveError, SaveStore,
    meta_save_json_schema,
};

/// Returns this crate's canonical workspace name.
pub const fn crate_name() -> &'static str {
    "aetheria-player"
}
