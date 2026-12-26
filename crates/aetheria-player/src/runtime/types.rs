use aetheria_audio::{AudioError, DEFAULT_PRESENTATION_SEED};
use aetheria_blueprint::{BENCHMARK_SEED, BlueprintError};
use aetheria_math::StateHash;
use aetheria_render::{DEFAULT_MAX_CATCHUP_TICKS, PostFxConfig};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use thiserror::Error;

use crate::project::ProjectLoadError;

/// Preferred rendering backend for [`super::PlayerRuntime`].
#[derive(
    Copy,
    Clone,
    Debug,
    Default,
    Eq,
    PartialEq,
    Ord,
    PartialOrd,
    Hash,
    Serialize,
    Deserialize,
    JsonSchema,
)]
#[serde(rename_all = "lowercase")]
pub enum RenderBackendChoice {
    /// Use `wgpu` Tier-2 when compiled with `wgpu-backend` and an adapter exists, else CPU fallback.
    #[default]
    Auto,
    /// Force deterministic CPU `tiny-skia` software rasterizer.
    Cpu,
    /// Request `wgpu` Tier-2 renderer (falls back to CPU if unavailable or feature disabled).
    Wgpu,
}

/// Configuration for initializing a [`super::PlayerRuntime`] session.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct PlayerConfig {
    /// Level ID inside the embedded blueprint project (e.g., `"floor_01_hub"`).
    pub level_id: String,
    /// Deterministic simulation RNG seed.
    pub seed: u64,
    /// Target viewport width in pixels.
    pub width: u32,
    /// Target viewport height in pixels.
    pub height: u32,
    /// Rendering backend selection policy.
    pub backend: RenderBackendChoice,
    /// Lighting / bloom / tonemap preset.
    pub postfx: PostFxConfig,
    /// Fixed-timestep catch-up cap preventing spiral of death.
    pub max_catchup_ticks: u32,
    /// Presentation-only PRNG seed for cosmetic particles and audio jitter.
    pub presentation_seed: u64,
    /// Whether to PNG-encode rendered frames automatically.
    pub encode_png: bool,
}

impl Default for PlayerConfig {
    fn default() -> Self {
        Self {
            level_id: "floor_01_hub".to_string(),
            seed: BENCHMARK_SEED,
            width: 320,
            height: 240,
            backend: RenderBackendChoice::Auto,
            postfx: PostFxConfig::studio_default(),
            max_catchup_ticks: DEFAULT_MAX_CATCHUP_TICKS,
            presentation_seed: DEFAULT_PRESENTATION_SEED,
            encode_png: true,
        }
    }
}

/// Runtime errors returned by [`super::PlayerRuntime`].
#[derive(Debug, Error)]
pub enum PlayerError {
    /// Blueprint project compilation or level spawning failed.
    #[error("blueprint error: {0}")]
    Blueprint(#[from] BlueprintError),
    /// Rendering backend error.
    #[error("render error: {0}")]
    Render(#[from] aetheria_render::RenderError),
    /// Audio backend dispatch error.
    #[error("audio error: {0}")]
    Audio(#[from] AudioError),
    /// Invalid player configuration (e.g., zero dimensions).
    #[error("invalid player configuration: {0}")]
    InvalidConfig(String),
    /// Multi-game project loading or compilation failed.
    #[error("project load error: {0}")]
    ProjectLoad(#[from] ProjectLoadError),
}

/// Per-frame telemetry emitted by [`super::PlayerRuntime`] (strictly read-only).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct PlayerTelemetry {
    /// Current authoritative simulation tick.
    pub tick: u64,
    /// Hex-encoded canonical simulation `BLAKE3` state hash.
    pub sim_hash: String,
    /// Total rendered presentation frames emitted by this runtime.
    pub rendered_frames: u64,
    /// Interpolation alpha in `[0.0, 1.0)` reported by [`aetheria_render::FrameClock`].
    pub interpolation_alpha: f32,
    /// Active renderer backend label (e.g., `"cpu_tiny_skia"` or `"wgpu:Apple M4"`).
    pub active_backend: String,
    /// Total primitive count submitted to the backend for the last frame.
    pub primitives: u64,
    /// Logical draw calls reported by the backend for the last frame.
    pub draw_calls: u64,
    /// Currently alive cosmetic particles.
    pub active_particles: usize,
    /// Current decaying camera shake amplitude.
    pub shake_amplitude: f32,
    /// Cumulative SFX cues dispatched by [`aetheria_audio::AudioPlanner`].
    pub audio_sfx_played: u64,
    /// Cumulative cues dropped by debounce/range/voice-cap/mute/unknown rules.
    pub audio_cues_dropped: u64,
    /// Active declarative UI screen ID, if any.
    pub ui_screen_id: Option<String>,
    /// Currently focused UI widget ID, if any.
    pub ui_focused_widget: Option<String>,
    /// Percentage of the center gameplay safe zone occluded by visible UI widgets.
    pub ui_center_occlusion_pct: f32,
    /// Number of UI draw commands composited onto the last frame.
    pub ui_draw_cmds: usize,
}

/// Output frame produced by [`super::PlayerRuntime::advance_frame`] or [`super::PlayerRuntime::run_ticks`].
#[derive(Clone, Debug)]
pub struct RenderedPlayerFrame {
    /// Frame width in pixels.
    pub width: u32,
    /// Frame height in pixels.
    pub height: u32,
    /// Straight-alpha RGBA8 pixels (`width * height * 4`).
    pub rgba: Vec<u8>,
    /// Optional PNG-encoded frame bytes.
    pub png_bytes: Option<Vec<u8>>,
    /// Active renderer backend label.
    pub backend_label: String,
    /// Authoritative simulation `BLAKE3` state hash at frame completion.
    pub sim_hash: StateHash,
    /// Read-only runtime telemetry snapshot.
    pub telemetry: PlayerTelemetry,
}
