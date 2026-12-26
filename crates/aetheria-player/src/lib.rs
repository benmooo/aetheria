//! Thin player runtime shell integrating fixed-timestep simulation (`FrameClock`),
//! platform-agnostic input mapping (`InputFrameV2`), isolated `*.save.json` meta
//! persistence, downstream presentation/particles, data-driven audio, declarative
//! HUD/UI overlay composition, and Tier-2/CPU rendering (ADR-0009 §2, §4, §5, §6).
//!
//! Zero Director Console debug chrome is emitted by this crate. Default features
//! remain 100% offline and `wasm32-unknown-unknown`-clean for `--lib`.

#[cfg(all(feature = "native-audio", not(target_arch = "wasm32")))]
pub mod audio_cpal;
#[cfg(all(feature = "gamepad", not(target_arch = "wasm32")))]
pub mod gamepad_gilrs;
pub mod host;
pub mod input;
pub mod project;
pub mod runtime;
pub mod save;
#[cfg(all(feature = "native-window", not(target_arch = "wasm32")))]
pub mod window_winit;

#[cfg(all(feature = "native-audio", not(target_arch = "wasm32")))]
pub use audio_cpal::{CpalAudioSink, DEFAULT_RING_BUFFER_MS, NoopAudioSink, StereoRingBuffer};
#[cfg(all(feature = "gamepad", not(target_arch = "wasm32")))]
pub use gamepad_gilrs::{
    DEFAULT_GAMEPAD_DEADZONE, GilrsGamepadPoller, map_gilrs_axis, map_gilrs_button,
};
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
#[cfg(all(feature = "native-window", not(target_arch = "wasm32")))]
pub use window_winit::{
    NativeWindowConfig, NativeWindowSummary, map_winit_keycode, normalize_aim_vector,
    run_native_window,
};

/// Returns this crate's canonical workspace name.
pub const fn crate_name() -> &'static str {
    "aetheria-player"
}
