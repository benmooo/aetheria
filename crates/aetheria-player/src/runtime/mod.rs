//! Headless & live-ready [`PlayerRuntime`] tying together `FrameClock`, `SimWorld`,
//! downstream `PresentationState` + `ParticleRingBuffer`, `AudioPlanner` + pluggable
//! `AudioBackend`, declarative `aetheria-ui` overlay composition, and Tier-2/CPU rendering.
//!
//! Zero Director Console chrome is emitted. Meta-save settings and presentation state
//! are strictly excluded from simulation `BLAKE3` hashes.

mod core;
mod defaults;
mod presentation_audio;
mod scene_ui;
mod sinks;
mod types;

use aetheria_audio::{AudioBusSnapshotBlend, AudioPlanner, MusicIntensity};
use aetheria_math::StateHash;
use aetheria_perception::DrawList;
use aetheria_render::{
    ColorGradingConfig, FrameClock, ParticleRingBuffer, PresentationState, ScreenTransition,
    TilemapBatcher,
};
use aetheria_sim::{InputFrameV2, InvariantViolation, SimEvent, SimWorld};
use aetheria_ui::{LocaleCatalog, UiFocusState, UiScreenSpec};

use crate::input::InputMapper;
use crate::project::GameGenre;
use crate::save::MetaSave;

use sinks::{PlayerAudioSink, PlayerRenderSink};

pub use core::verify_save_isolation;
pub use defaults::{default_audio_table, default_hud_screen, default_locale_catalog};
pub use types::{
    PlayerConfig, PlayerError, PlayerTelemetry, RenderBackendChoice, RenderedPlayerFrame,
};

/// Thin playable shell binding simulation, clock, input, audio, UI, meta save, and renderer.
pub struct PlayerRuntime {
    pub(in crate::runtime) config: PlayerConfig,
    pub(in crate::runtime) game_id: String,
    pub(in crate::runtime) genre: GameGenre,
    pub(in crate::runtime) sim: SimWorld,
    pub(in crate::runtime) clock: FrameClock,
    pub(in crate::runtime) input: InputMapper,
    pub(in crate::runtime) presentation: PresentationState,
    pub(in crate::runtime) particles: ParticleRingBuffer,
    pub(in crate::runtime) audio_planner: AudioPlanner,
    pub(in crate::runtime) audio_backend: PlayerAudioSink,
    pub(in crate::runtime) active_music_intensity: MusicIntensity,
    pub(in crate::runtime) meta_save: MetaSave,
    pub(in crate::runtime) ui_screen: Option<UiScreenSpec>,
    pub(in crate::runtime) ui_locales: LocaleCatalog,
    pub(in crate::runtime) ui_focus: UiFocusState,
    pub(in crate::runtime) renderer: PlayerRenderSink,
    pub(in crate::runtime) last_step_events: Vec<SimEvent>,
    pub(in crate::runtime) last_violations: Vec<InvariantViolation>,
    pub(in crate::runtime) last_alpha: f32,
    pub(in crate::runtime) rendered_frames: u64,
    pub(in crate::runtime) last_sim_hash: StateHash,
    pub(in crate::runtime) prev_tick_draw_list: Option<DrawList>,
    pub(in crate::runtime) curr_tick_draw_list: Option<DrawList>,
    pub(in crate::runtime) last_input_v2: InputFrameV2,
    pub(in crate::runtime) audio_clock_ms: u64,
    pub(in crate::runtime) color_grading: ColorGradingConfig,
    pub(in crate::runtime) screen_transition: Option<ScreenTransition>,
    pub(in crate::runtime) tilemap_batcher: Option<TilemapBatcher>,
    pub(in crate::runtime) mixer_blend: AudioBusSnapshotBlend,
    pub(in crate::runtime) audio_snapshot_dirty: bool,
}
