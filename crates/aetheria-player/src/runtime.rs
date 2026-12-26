//! Headless & live-ready [`PlayerRuntime`] tying together `FrameClock`, `SimWorld`,
//! downstream `PresentationState` + `ParticleRingBuffer`, `AudioPlanner` + pluggable
//! `AudioBackend`, declarative `aetheria-ui` overlay composition, and Tier-2/CPU rendering.
//!
//! Zero Director Console chrome is emitted. Meta-save settings and presentation state
//! are strictly excluded from simulation `BLAKE3` hashes.

use std::collections::BTreeMap;

use aetheria_audio::{
    AudioBackend, AudioBus, AudioBusesSpec, AudioCueDef, AudioError, AudioPlanner,
    AudioPlayRequest, AudioTableSpec, BgmTrackDef, DEFAULT_PRESENTATION_SEED, MusicIntensity,
    NullAudioBackend, SoftwareMixerBackend, VoiceHandle,
};
use aetheria_blueprint::{
    BENCHMARK_SEED, BlueprintError, Health, Inventory, Stamina, Tags, build_blueprint_sim,
};
use aetheria_math::{StateHash, Tick, canonicalize_f32};
use aetheria_perception::{
    DigestConfig, DigestMode, DrawCmd, DrawLayer, DrawList, DrawShape, LayerMask, RectF32, Rgba8,
    build_draw_list, build_semantic_digest,
};
use aetheria_render::{
    DEFAULT_MAX_CATCHUP_TICKS, DEFAULT_TICK_HZ, FrameClock, ParticleRingBuffer, PostFxConfig,
    PresentationState, RenderBackend, RenderOutput, RenderTargetConfig, SoftwareDrawListBackend,
    interpolate_draw_lists,
};
#[cfg(feature = "wgpu-backend")]
use aetheria_render::{RenderScene, Tier2Backend};
use aetheria_sim::{
    InputFrame, InputFrameV2, InvariantViolation, SimEvent, SimRunner, SimWorld, StepReport,
};
use aetheria_ui::{
    LayoutOptions, LocaleCatalog, LocaleTable, UiDataContext, UiFocusEvent, UiFocusState,
    UiNavAction, UiScreenSpec, UiValidationConfig, parse_ui_screen_toml, solve_layout,
    validate_ui_screen,
};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use thiserror::Error;

use crate::input::{InputMapper, RawInputEvent};
use crate::project::{GameGenre, LoadedGameProject, ProjectLoadError};
use crate::save::MetaSave;

/// Preferred rendering backend for [`PlayerRuntime`].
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

/// Configuration for initializing a [`PlayerRuntime`] session.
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

/// Runtime errors returned by [`PlayerRuntime`].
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

/// Per-frame telemetry emitted by [`PlayerRuntime`] (strictly read-only).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct PlayerTelemetry {
    /// Current authoritative simulation tick.
    pub tick: u64,
    /// Hex-encoded canonical simulation `BLAKE3` state hash.
    pub sim_hash: String,
    /// Total rendered presentation frames emitted by this runtime.
    pub rendered_frames: u64,
    /// Interpolation alpha in `[0.0, 1.0)` reported by [`FrameClock`].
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
    /// Cumulative SFX cues dispatched by [`AudioPlanner`].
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

/// Output frame produced by [`PlayerRuntime::advance_frame`] or [`PlayerRuntime::run_ticks`].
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

/// Audio sink backing [`PlayerRuntime`], giving direct DSP/mixer access when using
/// [`SoftwareMixerBackend`] while remaining open to any custom [`AudioBackend`].
enum PlayerAudioSink {
    Null(NullAudioBackend),
    Software(Box<SoftwareMixerBackend>),
    Custom(Box<dyn AudioBackend>),
}

impl AudioBackend for PlayerAudioSink {
    fn load_asset(&mut self, id: &str, bytes: &[u8]) -> Result<(), AudioError> {
        match self {
            Self::Null(b) => b.load_asset(id, bytes),
            Self::Software(b) => b.load_asset(id, bytes),
            Self::Custom(b) => b.load_asset(id, bytes),
        }
    }

    fn play_sfx(&mut self, cue: &AudioPlayRequest) -> Result<VoiceHandle, AudioError> {
        match self {
            Self::Null(b) => b.play_sfx(cue),
            Self::Software(b) => b.play_sfx(cue),
            Self::Custom(b) => b.play_sfx(cue),
        }
    }

    fn set_bgm(&mut self, track_id: &str, crossfade_ms: u32) -> Result<(), AudioError> {
        match self {
            Self::Null(b) => b.set_bgm(track_id, crossfade_ms),
            Self::Software(b) => b.set_bgm(track_id, crossfade_ms),
            Self::Custom(b) => b.set_bgm(track_id, crossfade_ms),
        }
    }

    fn set_bus_gain(&mut self, bus: AudioBus, gain: f32) {
        match self {
            Self::Null(b) => b.set_bus_gain(bus, gain),
            Self::Software(b) => b.set_bus_gain(bus, gain),
            Self::Custom(b) => b.set_bus_gain(bus, gain),
        }
    }

    fn update_listener(&mut self, x: f32, y: f32) {
        match self {
            Self::Null(b) => b.update_listener(x, y),
            Self::Software(b) => b.update_listener(x, y),
            Self::Custom(b) => b.update_listener(x, y),
        }
    }

    fn stop_all(&mut self) {
        match self {
            Self::Null(b) => b.stop_all(),
            Self::Software(b) => b.stop_all(),
            Self::Custom(b) => b.stop_all(),
        }
    }
}

enum PlayerRenderSink {
    Cpu(SoftwareDrawListBackend),
    #[cfg(feature = "wgpu-backend")]
    Tier2(Box<Tier2Backend>),
}

impl PlayerRenderSink {
    fn new(config: &PlayerConfig) -> Self {
        let target = RenderTargetConfig {
            width: config.width,
            height: config.height,
            vsync: false,
            software_fallback: true,
        };
        match config.backend {
            RenderBackendChoice::Cpu => {
                Self::Cpu(SoftwareDrawListBackend::new(target).with_png_encoding(config.encode_png))
            }
            RenderBackendChoice::Auto | RenderBackendChoice::Wgpu => {
                #[cfg(feature = "wgpu-backend")]
                {
                    Self::Tier2(Box::new(Tier2Backend::new_with_fallback(
                        target,
                        config.postfx,
                    )))
                }
                #[cfg(not(feature = "wgpu-backend"))]
                {
                    Self::Cpu(
                        SoftwareDrawListBackend::new(target).with_png_encoding(config.encode_png),
                    )
                }
            }
        }
    }

    fn backend_label(&self) -> String {
        match self {
            Self::Cpu(_) => "cpu_tiny_skia".to_string(),
            #[cfg(feature = "wgpu-backend")]
            Self::Tier2(t2) => t2.backend_label(),
        }
    }

    fn set_postfx(&mut self, postfx: PostFxConfig) {
        #[cfg(feature = "wgpu-backend")]
        if let Self::Tier2(t2) = self {
            t2.set_postfx(postfx);
        }
        #[cfg(not(feature = "wgpu-backend"))]
        let _ = postfx;
    }

    fn render(
        &mut self,
        list: &DrawList,
        particles: &ParticleRingBuffer,
        _presentation: &PresentationState,
        postfx: &PostFxConfig,
    ) -> Result<RenderOutput, aetheria_render::RenderError> {
        match self {
            Self::Cpu(cpu) => {
                if postfx.enable_particles && particles.alive_count() > 0 {
                    let mut with_particles = list.clone();
                    append_particle_draw_cmds(&mut with_particles, particles);
                    cpu.render_draw_list(&with_particles)
                } else {
                    cpu.render_draw_list(list)
                }
            }
            #[cfg(feature = "wgpu-backend")]
            Self::Tier2(t2) => match t2.as_mut() {
                Tier2Backend::Wgpu(gpu) => {
                    let mut scene = RenderScene::from_draw_list(
                        list,
                        Some(_presentation),
                        postfx.enable_lighting,
                    );
                    if postfx.enable_particles {
                        scene.particle_instances =
                            particles.to_instances(DrawLayer::Sprites as u32);
                    }
                    gpu.render_scene(&scene)
                }
                Tier2Backend::Software(sw) => {
                    if postfx.enable_particles && particles.alive_count() > 0 {
                        let mut with_particles = list.clone();
                        append_particle_draw_cmds(&mut with_particles, particles);
                        sw.render_draw_list(&with_particles)
                    } else {
                        sw.render_draw_list(list)
                    }
                }
            },
        }
    }
}

/// Thin playable shell binding simulation, clock, input, audio, UI, meta save, and renderer.
pub struct PlayerRuntime {
    config: PlayerConfig,
    game_id: String,
    genre: GameGenre,
    sim: SimWorld,
    clock: FrameClock,
    input: InputMapper,
    presentation: PresentationState,
    particles: ParticleRingBuffer,
    audio_planner: AudioPlanner,
    audio_backend: PlayerAudioSink,
    active_music_intensity: MusicIntensity,
    meta_save: MetaSave,
    ui_screen: Option<UiScreenSpec>,
    ui_locales: LocaleCatalog,
    ui_focus: UiFocusState,
    renderer: PlayerRenderSink,
    last_step_events: Vec<SimEvent>,
    last_violations: Vec<InvariantViolation>,
    last_alpha: f32,
    rendered_frames: u64,
    last_sim_hash: StateHash,
    prev_tick_draw_list: Option<DrawList>,
    curr_tick_draw_list: Option<DrawList>,
    last_input_v2: InputFrameV2,
    audio_clock_ms: u64,
}

impl PlayerRuntime {
    /// Initializes a new [`PlayerRuntime`] with default HUD, audio table, locale catalog,
    /// and [`NullAudioBackend`].
    pub fn new(config: PlayerConfig, meta_save: MetaSave) -> Result<Self, PlayerError> {
        if config.width == 0 || config.height == 0 {
            return Err(PlayerError::InvalidConfig(format!(
                "viewport dimensions must be non-zero, got {}x{}",
                config.width, config.height
            )));
        }

        let sim = build_blueprint_sim(&config.level_id, config.seed, 60, 8)?;
        let last_sim_hash = sim.last_hash();
        let clock =
            FrameClock::new(DEFAULT_TICK_HZ).with_max_catchup_ticks(config.max_catchup_ticks);
        let input = InputMapper::default_roguelike(0)
            .with_bindings_override(meta_save.settings.bindings_override.clone());
        let presentation = PresentationState::new();
        let particles = ParticleRingBuffer::new(512, config.presentation_seed);
        let audio_planner = AudioPlanner::new(default_audio_table(), config.presentation_seed);
        let audio_backend = PlayerAudioSink::Null(NullAudioBackend::new());
        let ui_screen = Some(default_hud_screen());
        let ui_locales = default_locale_catalog();
        let renderer = PlayerRenderSink::new(&config);

        let mut runtime = Self {
            config,
            game_id: "crypt_roguelike".to_string(),
            genre: GameGenre::Roguelike,
            sim,
            clock,
            input,
            presentation,
            particles,
            audio_planner,
            audio_backend,
            active_music_intensity: MusicIntensity::Explore,
            meta_save,
            ui_screen,
            ui_locales,
            ui_focus: UiFocusState::new(),
            renderer,
            last_step_events: Vec::new(),
            last_violations: Vec::new(),
            last_alpha: 0.0,
            rendered_frames: 0,
            last_sim_hash,
            prev_tick_draw_list: None,
            curr_tick_draw_list: None,
            last_input_v2: InputFrameV2::neutral(0),
            audio_clock_ms: 0,
        };

        runtime.apply_save_settings();
        let initial_list = runtime.build_gameplay_draw_list();
        runtime.curr_tick_draw_list = Some(initial_list.clone());
        runtime.prev_tick_draw_list = Some(initial_list);
        runtime.ensure_ui_focus();
        Ok(runtime)
    }

    /// Initializes a [`PlayerRuntime`] from a pre-loaded multi-game [`LoadedGameProject`].
    ///
    /// Supports both top-down roguelike (`games/crypt_roguelike`) and 2D precision platformer
    /// (`games/skybound_platformer`) projects identically.
    pub fn from_loaded_project(
        mut config: PlayerConfig,
        loaded: LoadedGameProject,
        meta_save: MetaSave,
    ) -> Result<Self, PlayerError> {
        if config.width == 0 || config.height == 0 {
            return Err(PlayerError::InvalidConfig(format!(
                "viewport dimensions must be non-zero, got {}x{}",
                config.width, config.height
            )));
        }
        if !loaded.project.levels.contains_key(&config.level_id) {
            config.level_id = loaded.default_level_id.clone();
        }

        let sim = loaded.build_sim(&config.level_id, config.seed, 60, 8)?;
        let last_sim_hash = sim.last_hash();
        let clock =
            FrameClock::new(DEFAULT_TICK_HZ).with_max_catchup_ticks(config.max_catchup_ticks);
        let input = InputMapper::new(0, loaded.input_map.clone())
            .with_bindings_override(meta_save.settings.bindings_override.clone());
        let presentation = PresentationState::new();
        let particles = ParticleRingBuffer::new(512, config.presentation_seed);
        let audio_planner = AudioPlanner::new(loaded.audio_table, config.presentation_seed);
        let audio_backend = PlayerAudioSink::Null(NullAudioBackend::new());
        let ui_screen = Some(loaded.hud_screen);
        let ui_locales = loaded.locales;
        let renderer = PlayerRenderSink::new(&config);

        let mut runtime = Self {
            config,
            game_id: loaded.game_id,
            genre: loaded.genre,
            sim,
            clock,
            input,
            presentation,
            particles,
            audio_planner,
            audio_backend,
            active_music_intensity: MusicIntensity::Explore,
            meta_save,
            ui_screen,
            ui_locales,
            ui_focus: UiFocusState::new(),
            renderer,
            last_step_events: Vec::new(),
            last_violations: Vec::new(),
            last_alpha: 0.0,
            rendered_frames: 0,
            last_sim_hash,
            prev_tick_draw_list: None,
            curr_tick_draw_list: None,
            last_input_v2: InputFrameV2::neutral(0),
            audio_clock_ms: 0,
        };

        runtime.apply_save_settings();
        let initial_list = runtime.build_gameplay_draw_list();
        runtime.curr_tick_draw_list = Some(initial_list.clone());
        runtime.prev_tick_draw_list = Some(initial_list);
        runtime.ensure_ui_focus();
        Ok(runtime)
    }

    /// Loads an external game project directory (e.g., `games/crypt_roguelike` or
    /// `games/skybound_platformer`) and builds a ready-to-run [`PlayerRuntime`].
    #[cfg(not(target_arch = "wasm32"))]
    pub fn from_project_dir(
        config: PlayerConfig,
        dir: &std::path::Path,
        meta_save: MetaSave,
    ) -> Result<Self, PlayerError> {
        let loaded = LoadedGameProject::from_dir(dir)?;
        Self::from_loaded_project(config, loaded, meta_save)
    }

    /// Attaches a pure-Rust [`SoftwareMixerBackend`] enabling DSP effects, pause low-pass
    /// muffle, 4-layer adaptive music, and stereo `f32` PCM rendering.
    #[must_use]
    pub fn with_software_mixer(mut self, mixer: SoftwareMixerBackend) -> Self {
        self.audio_backend = PlayerAudioSink::Software(Box::new(mixer));
        self.apply_save_settings();
        self
    }

    /// Replaces the active audio backend (e.g., for testing or connecting a native driver)
    /// and re-applies mixer bus gains from `MetaSave.settings`.
    #[must_use]
    pub fn with_audio_backend(mut self, backend: Box<dyn AudioBackend>) -> Self {
        self.audio_backend = PlayerAudioSink::Custom(backend);
        self.apply_save_settings();
        self
    }

    /// Replaces the active `tables/audio.toml` plan spec and re-applies settings bus gains.
    #[must_use]
    pub fn with_audio_table(mut self, table: AudioTableSpec) -> Self {
        self.audio_planner = AudioPlanner::new(table, self.config.presentation_seed);
        self.apply_save_settings();
        self
    }

    /// Replaces the active declarative UI screen (`None` disables HUD/UI overlay).
    #[must_use]
    pub fn with_ui_screen(mut self, screen: Option<UiScreenSpec>) -> Self {
        self.set_ui_screen(screen);
        self
    }

    /// Replaces the active UI screen at runtime and re-validates keyboard/gamepad focus.
    pub fn set_ui_screen(&mut self, screen: Option<UiScreenSpec>) {
        self.ui_screen = screen;
        self.ui_focus = UiFocusState::new();
        self.ensure_ui_focus();
    }

    /// Updates post-processing configuration on the active renderer.
    pub fn set_postfx(&mut self, postfx: PostFxConfig) {
        self.config.postfx = postfx;
        self.renderer.set_postfx(postfx);
    }

    /// Returns the active [`PostFxConfig`].
    #[must_use]
    pub const fn postfx(&self) -> PostFxConfig {
        self.config.postfx
    }

    /// Returns the active viewport size `(width_px, height_px)`.
    #[must_use]
    pub const fn viewport_size(&self) -> (u32, u32) {
        (self.config.width, self.config.height)
    }

    /// Updates the logical/physical viewport size used for UI composition and camera framing.
    pub fn set_viewport_size(&mut self, width: u32, height: u32) {
        self.config.width = width.max(1);
        self.config.height = height.max(1);
    }

    /// Synchronizes non-authoritative preferences from [`MetaSave::settings`] to audio,
    /// input bindings, and UI locale without mutating simulation state.
    pub fn apply_save_settings(&mut self) {
        let s = self.meta_save.settings.normalized();
        self.audio_planner
            .set_bus_gain(AudioBus::Master, s.master_gain);
        self.audio_planner.set_bus_gain(AudioBus::Bgm, s.bgm_gain);
        self.audio_planner.set_bus_gain(AudioBus::Sfx, s.sfx_gain);
        self.audio_backend
            .set_bus_gain(AudioBus::Master, s.master_gain);
        self.audio_backend.set_bus_gain(AudioBus::Bgm, s.bgm_gain);
        self.audio_backend.set_bus_gain(AudioBus::Sfx, s.sfx_gain);
        self.input.set_bindings_override(s.bindings_override);
        self.ui_locales.primary_locale = s.locale;
    }

    /// Feeds a platform-agnostic input event into the [`InputMapper`].
    pub fn push_input_event(&mut self, event: &RawInputEvent) {
        self.input.apply_event(event);
    }

    /// Routes a keyboard/gamepad navigation event to the active UI screen focus graph.
    pub fn handle_ui_nav(&mut self, action: UiNavAction) -> Option<UiFocusEvent> {
        let screen = self.ui_screen.as_ref()?;
        let data = self.build_ui_data_context();
        let layout = solve_layout(
            screen,
            self.config.width,
            self.config.height,
            LayoutOptions {
                locale: self.ui_locales.primary(),
                fallback_locale: self.ui_locales.fallback(),
                data: Some(&data),
                focused_widget: self.ui_focus.focused_id.as_deref(),
                focused_slot: self.ui_focus.focused_slot,
            },
        );
        self.ui_focus.ensure_valid(screen, &layout);
        Some(self.ui_focus.handle_action(action, &layout))
    }

    /// Returns a shared reference to the current [`MetaSave`].
    #[must_use]
    pub const fn meta_save(&self) -> &MetaSave {
        &self.meta_save
    }

    /// Returns a mutable reference to [`MetaSave`] (call [`Self::apply_save_settings`] afterwards).
    pub fn meta_save_mut(&mut self) -> &mut MetaSave {
        &mut self.meta_save
    }

    /// Returns the most recently translated [`InputFrameV2`].
    #[must_use]
    pub const fn last_input_v2(&self) -> InputFrameV2 {
        self.last_input_v2
    }

    /// Returns the authoritative simulation `BLAKE3` state hash.
    #[must_use]
    pub const fn sim_hash(&self) -> StateHash {
        self.last_sim_hash
    }

    /// Returns the current authoritative simulation tick.
    #[must_use]
    pub fn tick(&self) -> Tick {
        self.sim.tick()
    }

    /// Returns the active renderer backend label.
    #[must_use]
    pub fn backend_label(&self) -> String {
        self.renderer.backend_label()
    }

    /// Returns a shared reference to the [`AudioPlanner`].
    #[must_use]
    pub const fn audio_planner(&self) -> &AudioPlanner {
        &self.audio_planner
    }

    /// Returns the active project `game_id`.
    #[must_use]
    pub fn game_id(&self) -> &str {
        &self.game_id
    }

    /// Returns the active project gameplay genre.
    #[must_use]
    pub const fn genre(&self) -> GameGenre {
        self.genre
    }

    /// Returns a read-only reference to the underlying ECS [`aetheria_ecs::World`].
    #[must_use]
    pub fn sim_world(&self) -> &aetheria_ecs::World {
        self.sim.world()
    }

    /// Returns simulation events emitted during the most recent fixed tick.
    #[must_use]
    pub fn last_step_events(&self) -> &[SimEvent] {
        &self.last_step_events
    }

    /// Returns a shared reference to the attached [`SoftwareMixerBackend`], if any.
    #[must_use]
    pub fn mixer(&self) -> Option<&SoftwareMixerBackend> {
        match &self.audio_backend {
            PlayerAudioSink::Software(mixer) => Some(mixer),
            _ => None,
        }
    }

    /// Returns a mutable reference to the attached [`SoftwareMixerBackend`], if any.
    pub fn mixer_mut(&mut self) -> Option<&mut SoftwareMixerBackend> {
        match &mut self.audio_backend {
            PlayerAudioSink::Software(mixer) => Some(mixer),
            _ => None,
        }
    }

    /// Engages or bypasses a master low-pass audio muffle filter (no-op unless a
    /// [`SoftwareMixerBackend`] is attached).
    pub fn set_master_low_pass(&mut self, cutoff_hz: Option<f32>) {
        if let PlayerAudioSink::Software(mixer) = &mut self.audio_backend {
            mixer.set_master_low_pass(cutoff_hz);
        }
    }

    /// Returns `true` when the attached [`SoftwareMixerBackend`] master filter is engaged.
    #[must_use]
    pub fn is_audio_muffled(&self) -> bool {
        self.mixer()
            .is_some_and(SoftwareMixerBackend::is_master_filter_enabled)
    }

    /// Routes an adaptive music intensity tier to the attached [`SoftwareMixerBackend`].
    pub fn set_music_intensity(&mut self, intensity: MusicIntensity) {
        self.active_music_intensity = intensity;
        if let PlayerAudioSink::Software(mixer) = &mut self.audio_backend {
            mixer.set_music_intensity(intensity);
        }
    }

    /// Returns the most recently routed adaptive music intensity tier.
    #[must_use]
    pub const fn active_music_intensity(&self) -> MusicIntensity {
        self.active_music_intensity
    }

    /// Renders `frames` interleaved stereo `f32` PCM frames when a [`SoftwareMixerBackend`]
    /// is attached.
    pub fn render_audio_frames(&mut self, frames: usize) -> Option<Vec<f32>> {
        match &mut self.audio_backend {
            PlayerAudioSink::Software(mixer) => Some(mixer.render_stereo(frames)),
            _ => None,
        }
    }

    /// Returns a shared reference to the presentation [`ParticleRingBuffer`].
    #[must_use]
    pub const fn particles(&self) -> &ParticleRingBuffer {
        &self.particles
    }

    /// Returns a shared reference to [`PresentationState`].
    #[must_use]
    pub const fn presentation(&self) -> &PresentationState {
        &self.presentation
    }

    /// Returns a shared reference to [`UiFocusState`].
    #[must_use]
    pub const fn ui_focus(&self) -> &UiFocusState {
        &self.ui_focus
    }

    /// Returns a shared reference to [`FrameClock`].
    #[must_use]
    pub const fn clock(&self) -> &FrameClock {
        &self.clock
    }

    /// Returns a mutable reference to [`FrameClock`].
    pub fn clock_mut(&mut self) -> &mut FrameClock {
        &mut self.clock
    }

    /// Advances the simulation by one fixed 60 Hz tick using the current mapped input state.
    pub fn step_tick(&mut self) -> Result<StepReport, PlayerError> {
        let input_v2 = self.input.to_input_frame_v2();
        self.last_input_v2 = input_v2;
        let sim_input = InputFrame::new(
            input_v2.player_id,
            input_v2.move_x,
            input_v2.move_y,
            input_v2.aim_x,
            input_v2.aim_y,
            (input_v2.action_bits & 0xFFFF) as u16,
        );

        let report = self.sim.step(&[sim_input]);
        self.last_sim_hash = report.hash;
        self.last_step_events = report.events.clone();
        self.last_violations = report.violations.clone();
        self.audio_clock_ms = self
            .audio_clock_ms
            .saturating_add(1_000 / u64::from(DEFAULT_TICK_HZ));

        // Strictly downstream cue routing: presentation, particles, audio.
        let cue_events = self.presentation.ingest_cues(&report.presentation_cues);
        for ev in &cue_events {
            self.particles.emit_from_cue_event(ev);
        }
        let (listener_x, listener_y) = self.player_pos().unwrap_or((0.0, 0.0));
        let _ = self.audio_planner.dispatch_cues(
            &mut self.audio_backend,
            &report.presentation_cues,
            listener_x,
            listener_y,
            self.audio_clock_ms,
        )?;

        self.prev_tick_draw_list = self.curr_tick_draw_list.take();
        self.curr_tick_draw_list = Some(self.build_gameplay_draw_list());
        Ok(report)
    }

    /// Advances the decoupled [`FrameClock`], fixed 60 Hz simulation ticks, presentation state,
    /// and particles WITHOUT running software RGBA/PNG rasterization (ideal for live GPU
    /// `WgpuSurfacePresenter` loops).
    pub fn step_simulation_frame(&mut self, frame_dt_ns: u64) -> Result<(u32, f32), PlayerError> {
        let (ticks_to_step, alpha) = self.clock.advance(frame_dt_ns);
        self.last_alpha = alpha;

        for _ in 0..ticks_to_step {
            let _ = self.step_tick()?;
        }

        let dt_secs = (frame_dt_ns as f64 / 1_000_000_000.0).min(0.25) as f32;
        let (target_x, target_y) = self.player_pos().unwrap_or((0.0, 0.0));
        self.presentation.advance_frame(target_x, target_y);
        self.particles.advance(dt_secs);

        Ok((ticks_to_step, alpha))
    }

    /// Builds an immutable [`RenderScene`] combining the interpolated gameplay `DrawList`,
    /// composited declarative UI overlay, dynamic lights, and cosmetic particles for direct
    /// swapchain presentation via [`aetheria_render::WgpuSurfacePresenter`].
    #[cfg(feature = "wgpu-backend")]
    #[must_use]
    pub fn build_live_render_scene(&self, interpolation_alpha: f32) -> RenderScene {
        let alpha = if interpolation_alpha.is_finite() {
            interpolation_alpha.clamp(0.0, 1.0)
        } else {
            self.last_alpha
        };
        let mut frame_list = match (&self.prev_tick_draw_list, &self.curr_tick_draw_list) {
            (Some(prev), Some(curr)) => interpolate_draw_lists(prev, curr, alpha),
            (None, Some(curr)) => curr.clone(),
            _ => self.build_gameplay_draw_list(),
        };

        if let Some(screen) = &self.ui_screen {
            let data = self.build_ui_data_context();
            let layout = solve_layout(
                screen,
                self.config.width,
                self.config.height,
                LayoutOptions {
                    locale: self.ui_locales.primary(),
                    fallback_locale: self.ui_locales.fallback(),
                    data: Some(&data),
                    focused_widget: self.ui_focus.focused_id.as_deref(),
                    focused_slot: self.ui_focus.focused_slot,
                },
            );
            let start_seq = frame_list
                .commands
                .last()
                .map_or(0, |cmd| cmd.seq.saturating_add(1));
            let ui_cmds = layout.to_perception_draw_cmds(start_seq);
            let sx = if self.config.width > 0 {
                frame_list.viewport.w / (self.config.width as f32)
            } else {
                1.0
            };
            let sy = if self.config.height > 0 {
                frame_list.viewport.h / (self.config.height as f32)
            } else {
                1.0
            };
            for mut cmd in ui_cmds {
                scale_ui_cmd_to_world(&mut cmd, &frame_list.viewport, sx, sy);
                frame_list.commands.push(cmd);
            }
        }

        let mut scene = RenderScene::from_draw_list(
            &frame_list,
            Some(&self.presentation),
            self.config.postfx.enable_lighting,
        );
        if self.config.postfx.enable_particles {
            scene.particle_instances = self.particles.to_instances(DrawLayer::Sprites as u32);
        }
        scene
    }

    /// Advances the decoupled [`FrameClock`] by `frame_dt_ns`, executes `0..=max_catchup_ticks`
    /// fixed ticks, updates downstream presentation/particles, composites the active UI overlay,
    /// and renders one player frame.
    pub fn advance_frame(&mut self, frame_dt_ns: u64) -> Result<RenderedPlayerFrame, PlayerError> {
        let _ = self.step_simulation_frame(frame_dt_ns)?;
        self.render_current_frame()
    }

    /// Runs an exact number of fixed simulation ticks (headless CLI/test convenience)
    /// and renders the resulting player frame.
    pub fn run_ticks(&mut self, ticks: u64) -> Result<RenderedPlayerFrame, PlayerError> {
        for _ in 0..ticks {
            let _ = self.step_tick()?;
            let (target_x, target_y) = self.player_pos().unwrap_or((0.0, 0.0));
            self.presentation.advance_frame(target_x, target_y);
            self.particles.advance(1.0 / DEFAULT_TICK_HZ as f32);
        }
        self.last_alpha = 0.0;
        self.render_current_frame()
    }

    /// Builds a read-only [`UiDataContext`] from the current [`aetheria_perception::SemanticDigest`]
    /// plus player HUD paths (`player.hp_bp`, `player.max_hp_bp`, `player.stamina_bp`, etc.).
    #[must_use]
    pub fn build_ui_data_context(&self) -> UiDataContext {
        let digest = build_semantic_digest(
            self.sim.world(),
            self.last_sim_hash,
            &self.last_step_events,
            &self.last_violations,
            DigestMode::Full,
            &DigestConfig::default(),
        );
        let mut ctx = UiDataContext::from_semantic_digest(&digest);
        ctx.set_path("player.tick", serde_json::json!(self.sim.tick().as_u64()));

        for (eid, tags) in self.sim.world().iter::<Tags>() {
            if !tags.contains("player") {
                continue;
            }
            if let Some(hp) = self.sim.world().get::<Health>(eid) {
                ctx.set_path("player.hp_bp", serde_json::json!(hp.hp_bp));
                ctx.set_path("player.max_hp_bp", serde_json::json!(hp.max_hp_bp));
            }
            if let Some(stam) = self.sim.world().get::<Stamina>(eid) {
                ctx.set_path("player.stamina_bp", serde_json::json!(stam.stamina_bp));
                ctx.set_path(
                    "player.max_stamina_bp",
                    serde_json::json!(stam.max_stamina_bp),
                );
            }
            if let Some(inv) = self.sim.world().get::<Inventory>(eid) {
                ctx.set_path("player.gold_bp", serde_json::json!(inv.gold_bp));
                ctx.set_path("player.keys_count", serde_json::json!(inv.keys.len()));
            }
            break;
        }
        ctx
    }

    /// Renders the current interpolated scene + composited declarative UI overlay.
    pub fn render_current_frame(&mut self) -> Result<RenderedPlayerFrame, PlayerError> {
        let base_list = match (&self.prev_tick_draw_list, &self.curr_tick_draw_list) {
            (Some(prev), Some(curr)) => interpolate_draw_lists(prev, curr, self.last_alpha),
            (None, Some(curr)) => curr.clone(),
            _ => self.build_gameplay_draw_list(),
        };

        let mut frame_list = base_list;
        let mut ui_screen_id = None;
        let mut ui_center_occlusion_pct = 0.0;
        let mut ui_draw_cmds = 0usize;

        if let Some(screen) = self.ui_screen.clone() {
            let data = self.build_ui_data_context();
            let layout = solve_layout(
                &screen,
                self.config.width,
                self.config.height,
                LayoutOptions {
                    locale: self.ui_locales.primary(),
                    fallback_locale: self.ui_locales.fallback(),
                    data: Some(&data),
                    focused_widget: self.ui_focus.focused_id.as_deref(),
                    focused_slot: self.ui_focus.focused_slot,
                },
            );
            let validation = validate_ui_screen(
                &screen,
                self.ui_locales.primary(),
                self.ui_locales.fallback(),
                UiValidationConfig {
                    viewport_w: self.config.width,
                    viewport_h: self.config.height,
                    center_zone_pct: 50,
                    max_center_occlusion_pct: 15.0,
                },
            );
            let start_seq = frame_list
                .commands
                .last()
                .map_or(0, |cmd| cmd.seq.saturating_add(1));
            let ui_cmds = layout.to_perception_draw_cmds(start_seq);
            ui_draw_cmds = ui_cmds.len();
            // For crisp HUD overlay parity, append directly after gameplay commands.
            // Map pixel coordinates into DrawList viewport space so CPU & GPU render identically.
            let sx = if self.config.width > 0 {
                frame_list.viewport.w / (self.config.width as f32)
            } else {
                1.0
            };
            let sy = if self.config.height > 0 {
                frame_list.viewport.h / (self.config.height as f32)
            } else {
                1.0
            };
            for mut cmd in ui_cmds {
                scale_ui_cmd_to_world(&mut cmd, &frame_list.viewport, sx, sy);
                frame_list.commands.push(cmd);
            }

            ui_screen_id = Some(screen.screen.id);
            ui_center_occlusion_pct = validation.center_occlusion_pct;
        }

        let output = self.renderer.render(
            &frame_list,
            &self.particles,
            &self.presentation,
            &self.config.postfx,
        )?;
        self.rendered_frames = self.rendered_frames.saturating_add(1);
        let backend_label = self.renderer.backend_label();
        let planner_stats = self.audio_planner.stats();
        let dropped = planner_stats
            .dropped_unknown
            .saturating_add(planner_stats.dropped_debounced)
            .saturating_add(planner_stats.dropped_voice_cap)
            .saturating_add(planner_stats.dropped_global_cap)
            .saturating_add(planner_stats.dropped_out_of_range)
            .saturating_add(planner_stats.dropped_muted);

        let telemetry = PlayerTelemetry {
            tick: self.sim.tick().as_u64(),
            sim_hash: self.last_sim_hash.to_hex(),
            rendered_frames: self.rendered_frames,
            interpolation_alpha: canonicalize_f32(self.last_alpha),
            active_backend: backend_label.clone(),
            primitives: output.stats.primitives,
            draw_calls: output.stats.draw_calls,
            active_particles: self.particles.alive_count(),
            shake_amplitude: self.presentation.shake_amplitude(),
            audio_sfx_played: planner_stats.played,
            audio_cues_dropped: dropped,
            ui_screen_id,
            ui_focused_widget: self.ui_focus.focused_id.clone(),
            ui_center_occlusion_pct,
            ui_draw_cmds,
        };

        Ok(RenderedPlayerFrame {
            width: output.width,
            height: output.height,
            rgba: output.rgba,
            png_bytes: output.png_bytes,
            backend_label,
            sim_hash: self.last_sim_hash,
            telemetry,
        })
    }

    fn build_gameplay_draw_list(&self) -> DrawList {
        let level = self.sim.project().levels.get(&self.config.level_id);
        // Zero Director Console debug chrome: only TILES + SPRITES.
        let gameplay_mask = LayerMask::TILES.union(LayerMask::SPRITES);
        build_draw_list(self.sim.world(), level, &[], gameplay_mask, None)
    }

    fn ensure_ui_focus(&mut self) {
        if let Some(screen) = self.ui_screen.as_ref() {
            let data = self.build_ui_data_context();
            let layout = solve_layout(
                screen,
                self.config.width,
                self.config.height,
                LayoutOptions {
                    locale: self.ui_locales.primary(),
                    fallback_locale: self.ui_locales.fallback(),
                    data: Some(&data),
                    focused_widget: self.ui_focus.focused_id.as_deref(),
                    focused_slot: self.ui_focus.focused_slot,
                },
            );
            self.ui_focus.ensure_valid(screen, &layout);
        }
    }

    fn player_pos(&self) -> Option<(f32, f32)> {
        for (eid, tags) in self.sim.world().iter::<Tags>() {
            if tags.contains("player")
                && let Some(tf) = self.sim.world().get::<aetheria_blueprint::Transform2D>(eid)
            {
                return Some((tf.x, tf.y));
            }
        }
        None
    }
}

/// Proves [`MetaSave`] mutations have zero effect on simulation `BLAKE3` state hashes.
///
/// Runs two independent headless [`PlayerRuntime`] instances with identical level, seed,
/// tick count, and input sequence while supplying `save_a` and `save_b`, returning both
/// final hashes `(hash_a, hash_b)`.
pub fn verify_save_isolation(
    level_id: &str,
    seed: u64,
    ticks: u64,
    save_a: &MetaSave,
    save_b: &MetaSave,
) -> Result<(StateHash, StateHash), PlayerError> {
    let run_one = |save: &MetaSave| -> Result<StateHash, PlayerError> {
        let cfg = PlayerConfig {
            level_id: level_id.to_string(),
            seed,
            width: 160,
            height: 120,
            backend: RenderBackendChoice::Cpu,
            postfx: PostFxConfig::crisp_debug(),
            encode_png: false,
            ..PlayerConfig::default()
        };
        let mut rt = PlayerRuntime::new(cfg, save.clone())?;
        // Feed deterministic inputs (movement + primary attack + dash).
        rt.push_input_event(&RawInputEvent::Key {
            code: "D".to_string(),
            pressed: true,
        });
        rt.push_input_event(&RawInputEvent::Key {
            code: "J".to_string(),
            pressed: true,
        });
        for t in 0..ticks {
            if t == ticks / 3 {
                rt.push_input_event(&RawInputEvent::Key {
                    code: "S".to_string(),
                    pressed: true,
                });
            }
            if t == (ticks * 2) / 3 {
                rt.push_input_event(&RawInputEvent::Key {
                    code: "D".to_string(),
                    pressed: false,
                });
            }
            let _ = rt.step_tick()?;
        }
        Ok(rt.sim_hash())
    };

    Ok((run_one(save_a)?, run_one(save_b)?))
}

/// Built-in `tables/audio.toml` matching all cues emitted by `aetheria-blueprint`.
#[must_use]
pub fn default_audio_table() -> AudioTableSpec {
    let mut cue = BTreeMap::new();
    cue.insert(
        "sfx_pulse_fire".to_string(),
        AudioCueDef {
            asset: "audio_pulse_fire".to_string(),
            bus: AudioBus::Sfx,
            gain: 0.85,
            pitch_jitter: 0.06,
            min_interval_ms: 35,
            max_voices: 4,
            spatial_falloff_radius: 280.0,
        },
    );
    cue.insert(
        "sfx_dash".to_string(),
        AudioCueDef {
            asset: "audio_dash".to_string(),
            bus: AudioBus::Sfx,
            gain: 0.8,
            pitch_jitter: 0.05,
            min_interval_ms: 60,
            max_voices: 2,
            spatial_falloff_radius: 240.0,
        },
    );
    cue.insert(
        "sfx_slime_hit".to_string(),
        AudioCueDef {
            asset: "audio_slime_hit".to_string(),
            bus: AudioBus::Sfx,
            gain: 0.9,
            pitch_jitter: 0.08,
            min_interval_ms: 40,
            max_voices: 4,
            spatial_falloff_radius: 280.0,
        },
    );
    cue.insert(
        "sfx_door_open".to_string(),
        AudioCueDef {
            asset: "audio_door_open".to_string(),
            bus: AudioBus::Sfx,
            gain: 0.95,
            pitch_jitter: 0.02,
            min_interval_ms: 100,
            max_voices: 2,
            spatial_falloff_radius: 320.0,
        },
    );
    cue.insert(
        "sfx_key_pickup".to_string(),
        AudioCueDef {
            asset: "audio_key_pickup".to_string(),
            bus: AudioBus::Ui,
            gain: 0.9,
            pitch_jitter: 0.0,
            min_interval_ms: 80,
            max_voices: 2,
            spatial_falloff_radius: 0.0,
        },
    );

    let mut bgm = BTreeMap::new();
    bgm.insert(
        "crypt_theme".to_string(),
        BgmTrackDef {
            asset: "audio_bgm_crypt".to_string(),
            bus: AudioBus::Bgm,
            gain: 0.65,
            looping: true,
            crossfade_ms: 600,
        },
    );

    AudioTableSpec {
        buses: AudioBusesSpec::default(),
        cue,
        bgm,
    }
}

/// Built-in crisp gameplay HUD matching Execution Spec §2.3 with zero center occlusion.
#[must_use]
pub fn default_hud_screen() -> UiScreenSpec {
    const HUD_TOML: &str = r##"
[screen]
id = "hud"
layer = "hud"
safe_margin_px = 8
blocks_gameplay_input = false

[[widget]]
id = "hp_bar"
kind = "bar"
anchor = "top_left"
offset = [8, 8]
size = [96, 10]
bind_value = "player.hp_bp"
bind_max = "player.max_hp_bp"
label_key = "hud.hp"
fg_hex = "#EF4444"
bg_hex = "#1E293B"
border_hex = "#475569"
border_px = 1

[[widget]]
id = "stamina_bar"
kind = "bar"
anchor = "top_left"
offset = [8, 22]
size = [72, 6]
bind_value = "player.stamina_bp"
bind_max = "player.max_stamina_bp"
fg_hex = "#38BDF8"
bg_hex = "#0F172A"

[[widget]]
id = "pause_hint"
kind = "label"
anchor = "top_right"
offset = [-8, 8]
text_key = "hud.pause_hint"
font_size_px = 7
fg_hex = "#E2E8F0"
"##;
    parse_ui_screen_toml(HUD_TOML).expect("built-in HUD TOML must parse cleanly")
}

/// Built-in localization catalog (`"en"` and `"zh-CN"`).
#[must_use]
pub fn default_locale_catalog() -> LocaleCatalog {
    let mut en = LocaleTable::new();
    en.insert("hud.hp", "HP");
    en.insert("hud.pause_hint", "ESC PAUSE");
    en.insert("menu.resume", "RESUME");
    en.insert("menu.quit", "QUIT");

    let mut zh = LocaleTable::new();
    zh.insert("hud.hp", "HP");
    zh.insert("hud.pause_hint", "ESC 暂停");
    zh.insert("menu.resume", "继续");
    zh.insert("menu.quit", "退出");

    let mut catalog = LocaleCatalog::new("en", "en");
    catalog.insert_table("en", en);
    catalog.insert_table("zh-CN", zh);
    catalog
}

fn append_particle_draw_cmds(list: &mut DrawList, particles: &ParticleRingBuffer) {
    let mut seq = list.commands.last().map_or(0, |c| c.seq.saturating_add(1));
    for p in particles.slots() {
        if !p.alive {
            continue;
        }
        let fade = (p.life / p.max_life.max(1e-4)).clamp(0.0, 1.0);
        let color = Rgba8::new(
            (p.color[0].clamp(0.0, 1.0) * 255.0) as u8,
            (p.color[1].clamp(0.0, 1.0) * 255.0) as u8,
            (p.color[2].clamp(0.0, 1.0) * 255.0) as u8,
            (p.color[3].clamp(0.0, 1.0) * fade * 255.0) as u8,
        );
        list.commands.push(DrawCmd {
            layer: DrawLayer::Sprites,
            z_order: 900,
            entity_id: None,
            seq,
            shape: DrawShape::FillCircle {
                cx: p.x,
                cy: p.y,
                radius: (p.radius * (0.4 + 0.6 * fade)).max(0.5),
                color,
            },
        });
        seq = seq.saturating_add(1);
    }
}

fn scale_ui_cmd_to_world(cmd: &mut DrawCmd, viewport: &RectF32, sx: f32, sy: f32) {
    match &mut cmd.shape {
        DrawShape::FillRect { rect, .. } | DrawShape::StrokeRect { rect, .. } => {
            rect.x = viewport.x + rect.x * sx;
            rect.y = viewport.y + rect.y * sy;
            rect.w *= sx;
            rect.h *= sy;
        }
        DrawShape::Label { x, y, .. } => {
            *x = viewport.x + *x * sx;
            *y = viewport.y + *y * sy;
        }
        DrawShape::FillCircle { cx, cy, radius, .. }
        | DrawShape::StrokeCircle { cx, cy, radius, .. } => {
            *cx = viewport.x + *cx * sx;
            *cy = viewport.y + *cy * sy;
            *radius *= sx.min(sy);
        }
        DrawShape::Line { x0, y0, x1, y1, .. } | DrawShape::Arrow { x0, y0, x1, y1, .. } => {
            *x0 = viewport.x + *x0 * sx;
            *y0 = viewport.y + *y0 * sy;
            *x1 = viewport.x + *x1 * sx;
            *y1 = viewport.y + *y1 * sy;
        }
    }
}
