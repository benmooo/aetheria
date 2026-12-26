use aetheria_audio::{
    AudioBackend, AudioBus, AudioPlanner, AudioTableSpec, MusicIntensity, NullAudioBackend,
    SoftwareMixerBackend,
};
use aetheria_blueprint::{Tags, build_blueprint_sim};
use aetheria_math::{StateHash, Tick};
use aetheria_render::{
    DEFAULT_TICK_HZ, FrameClock, ParticleRingBuffer, PostFxConfig, PresentationState,
};
use aetheria_sim::{InputFrame, InputFrameV2, SimEvent, SimRunner, StepReport};
use aetheria_ui::{
    LayoutOptions, UiFocusEvent, UiFocusState, UiNavAction, UiScreenSpec, solve_layout,
};

use crate::input::{InputMapper, RawInputEvent};
use crate::project::{GameGenre, LoadedGameProject};
use crate::save::MetaSave;

use super::PlayerRuntime;
use super::defaults::{default_audio_table, default_hud_screen, default_locale_catalog};
use super::sinks::{PlayerAudioSink, PlayerRenderSink};
use super::types::{PlayerConfig, PlayerError, RenderBackendChoice};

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

    pub(super) fn player_pos(&self) -> Option<(f32, f32)> {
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
