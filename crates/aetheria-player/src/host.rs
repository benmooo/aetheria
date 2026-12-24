//! Platform-agnostic desktop/web host abstractions (`WindowHost`, `AudioOutputSink`)
//! and [`InteractivePlayerSession`] driving fixed-step live gameplay, input injection,
//! pause/resume with low-pass audio muffle, adaptive music intensity routing, and
//! `MetaSave` slot persistence.

use std::collections::VecDeque;

use aetheria_audio::{AudioError, DEFAULT_SAMPLE_RATE, MusicIntensity};
use aetheria_blueprint::{Health, Tags};
use aetheria_math::canonicalize_f32;
use aetheria_render::DEFAULT_TICK_HZ;

use crate::input::{InputMapper, RawInputEvent};
use crate::runtime::{PlayerError, PlayerRuntime, RenderedPlayerFrame};
use crate::save::{SaveError, SaveStore};

/// Default master low-pass cutoff frequency (Hz) engaged while the session is paused.
pub const DEFAULT_PAUSE_MUFFLE_CUTOFF_HZ: f32 = 650.0;

/// Platform-agnostic windowing/presentation contract for hosting [`InteractivePlayerSession`].
///
/// Implement this trait with `winit`, SDL, or browser canvas bindings without pulling
/// external windowing crates into `aetheria-player`.
pub trait WindowHost {
    /// Drains queued raw input events since the last frame.
    fn poll_events(&mut self) -> Vec<RawInputEvent>;

    /// Presents a newly rendered RGBA8 frame to the window surface.
    fn present_frame(&mut self, frame: &RenderedPlayerFrame) -> Result<(), PlayerError>;

    /// Returns the host surface size `(width_px, height_px)`.
    fn viewport_size(&self) -> (u32, u32) {
        (320, 240)
    }

    /// Returns `true` when the user requested closing the window.
    fn should_close(&self) -> bool {
        false
    }

    /// Updates the window title when supported by the host platform.
    fn set_title(&mut self, _title: &str) {}
}

/// Platform-agnostic stereo `f32` PCM audio callback sink (e.g., `cpal`, WebAudio, or ring buffer).
pub trait AudioOutputSink {
    /// Returns the sink sample rate in Hz.
    fn sample_rate(&self) -> u32;

    /// Accepts interleaved stereo `f32` PCM samples (`[L0, R0, L1, R1, ...]`).
    fn write_stereo_f32(&mut self, interleaved_pcm: &[f32]) -> Result<(), AudioError>;

    /// Returns the nominal number of stereo frames to render per fixed simulation tick.
    fn frames_per_tick(&self, tick_hz: u32) -> usize {
        (self.sample_rate() / tick_hz.max(1)).max(1) as usize
    }
}

/// Headless [`WindowHost`] queueing scripted input events and tracking presented frames.
#[derive(Clone, Debug, Default)]
pub struct NullWindowHost {
    queued_events: VecDeque<RawInputEvent>,
    viewport: (u32, u32),
    close_requested: bool,
    title: String,
    presented_frames: u64,
    last_frame_hash: Option<String>,
}

impl NullWindowHost {
    /// Creates a headless window host reporting `width x height`.
    #[must_use]
    pub const fn new(width: u32, height: u32) -> Self {
        Self {
            queued_events: VecDeque::new(),
            viewport: (width, height),
            close_requested: false,
            title: String::new(),
            presented_frames: 0,
            last_frame_hash: None,
        }
    }

    /// Enqueues a synthetic raw input event to be drained on the next `pump_frame`.
    pub fn push_event(&mut self, event: RawInputEvent) {
        self.queued_events.push_back(event);
    }

    /// Requests session shutdown on the next host loop check.
    pub fn request_close(&mut self) {
        self.close_requested = true;
    }

    /// Returns the total number of presented frames.
    #[must_use]
    pub const fn presented_frames(&self) -> u64 {
        self.presented_frames
    }

    /// Returns the last presented window title.
    #[must_use]
    pub fn title(&self) -> &str {
        &self.title
    }

    /// Returns the hex `sim_hash` of the last presented frame.
    #[must_use]
    pub fn last_frame_hash(&self) -> Option<&str> {
        self.last_frame_hash.as_deref()
    }
}

impl WindowHost for NullWindowHost {
    fn poll_events(&mut self) -> Vec<RawInputEvent> {
        self.queued_events.drain(..).collect()
    }

    fn present_frame(&mut self, frame: &RenderedPlayerFrame) -> Result<(), PlayerError> {
        self.presented_frames = self.presented_frames.saturating_add(1);
        self.last_frame_hash = Some(frame.telemetry.sim_hash.clone());
        Ok(())
    }

    fn viewport_size(&self) -> (u32, u32) {
        self.viewport
    }

    fn should_close(&self) -> bool {
        self.close_requested
    }

    fn set_title(&mut self, title: &str) {
        self.title = title.to_string();
    }
}

/// Headless [`AudioOutputSink`] capturing rendered stereo `f32` PCM buffers for inspection.
#[derive(Clone, Debug)]
pub struct RecordingAudioSink {
    sample_rate: u32,
    samples: Vec<f32>,
    max_samples: usize,
}

impl Default for RecordingAudioSink {
    fn default() -> Self {
        Self::new(DEFAULT_SAMPLE_RATE, 44_100 * 4)
    }
}

impl RecordingAudioSink {
    /// Creates a new recording sink capped at `max_samples` interleaved floats.
    #[must_use]
    pub fn new(sample_rate: u32, max_samples: usize) -> Self {
        Self {
            sample_rate: sample_rate.max(1_000),
            samples: Vec::new(),
            max_samples: max_samples.max(2),
        }
    }

    /// Returns captured interleaved stereo `f32` samples.
    #[must_use]
    pub fn samples(&self) -> &[f32] {
        &self.samples
    }

    /// Clears captured samples.
    pub fn clear(&mut self) {
        self.samples.clear();
    }

    /// Computes RMS energy across captured samples.
    #[must_use]
    pub fn rms(&self) -> f32 {
        if self.samples.is_empty() {
            return 0.0;
        }
        let sum_sq: f64 = self
            .samples
            .iter()
            .map(|&s| f64::from(s) * f64::from(s))
            .sum();
        canonicalize_f32((sum_sq / self.samples.len() as f64).sqrt() as f32)
    }
}

impl AudioOutputSink for RecordingAudioSink {
    fn sample_rate(&self) -> u32 {
        self.sample_rate
    }

    fn write_stereo_f32(&mut self, interleaved_pcm: &[f32]) -> Result<(), AudioError> {
        let remaining = self.max_samples.saturating_sub(self.samples.len());
        let to_copy = remaining.min(interleaved_pcm.len());
        self.samples.extend_from_slice(&interleaved_pcm[..to_copy]);
        Ok(())
    }
}

/// High-level live host session wrapping [`PlayerRuntime`] with pause muffle,
/// adaptive music intensity routing, input dispatch, and `MetaSave` slot persistence.
pub struct InteractivePlayerSession {
    runtime: PlayerRuntime,
    paused: bool,
    pause_muffle_cutoff_hz: f32,
    auto_pause_toggle: bool,
    music_intensity: MusicIntensity,
    audio_sample_rate: u32,
    #[cfg(not(target_arch = "wasm32"))]
    save_store: Option<SaveStore>,
}

impl InteractivePlayerSession {
    /// Creates a new live session wrapping `runtime` and configuring `audio_sample_rate`.
    #[must_use]
    pub fn new(runtime: PlayerRuntime, audio_sample_rate: u32) -> Self {
        Self {
            runtime,
            paused: false,
            pause_muffle_cutoff_hz: DEFAULT_PAUSE_MUFFLE_CUTOFF_HZ,
            auto_pause_toggle: true,
            music_intensity: MusicIntensity::Explore,
            audio_sample_rate: audio_sample_rate.max(1_000),
            #[cfg(not(target_arch = "wasm32"))]
            save_store: None,
        }
    }

    /// Configures the master low-pass filter cutoff frequency (Hz) used while paused.
    #[must_use]
    pub fn with_pause_muffle_cutoff_hz(mut self, cutoff_hz: f32) -> Self {
        if cutoff_hz.is_finite() {
            self.pause_muffle_cutoff_hz = canonicalize_f32(cutoff_hz.clamp(80.0, 12_000.0));
        }
        if self.paused {
            self.runtime
                .set_master_low_pass(Some(self.pause_muffle_cutoff_hz));
        }
        self
    }

    /// Controls whether pressing `Escape` / `P` / `GamepadButton::Start` automatically toggles pause.
    #[must_use]
    pub const fn with_auto_pause_toggle(mut self, enabled: bool) -> Self {
        self.auto_pause_toggle = enabled;
        self
    }

    /// Attaches a native `*.save.json` slot store for atomic persistence.
    #[cfg(not(target_arch = "wasm32"))]
    #[must_use]
    pub fn with_save_store(mut self, store: SaveStore) -> Self {
        self.save_store = Some(store);
        self
    }

    /// Replaces the attached native `*.save.json` slot store.
    #[cfg(not(target_arch = "wasm32"))]
    pub fn set_save_store(&mut self, store: Option<SaveStore>) {
        self.save_store = store;
    }

    /// Returns a shared reference to the inner [`PlayerRuntime`].
    #[must_use]
    pub const fn runtime(&self) -> &PlayerRuntime {
        &self.runtime
    }

    /// Returns a mutable reference to the inner [`PlayerRuntime`].
    pub fn runtime_mut(&mut self) -> &mut PlayerRuntime {
        &mut self.runtime
    }

    /// Returns `true` when gameplay simulation is paused and audio low-pass muffle is engaged.
    #[must_use]
    pub const fn is_paused(&self) -> bool {
        self.paused
    }

    /// Returns the configured pause muffle low-pass cutoff frequency in Hz.
    #[must_use]
    pub const fn pause_muffle_cutoff_hz(&self) -> f32 {
        self.pause_muffle_cutoff_hz
    }

    /// Returns the last routed [`MusicIntensity`].
    #[must_use]
    pub const fn music_intensity(&self) -> MusicIntensity {
        self.music_intensity
    }

    /// Sets the pause state and toggles the master low-pass audio muffle filter immediately.
    pub fn set_paused(&mut self, paused: bool) {
        self.paused = paused;
        if paused {
            self.runtime
                .set_master_low_pass(Some(self.pause_muffle_cutoff_hz));
        } else {
            self.runtime.set_master_low_pass(None);
        }
    }

    /// Toggles pause state and returns the new value.
    pub fn toggle_pause(&mut self) -> bool {
        let next = !self.paused;
        self.set_paused(next);
        next
    }

    /// Injects a single raw input event into the session.
    ///
    /// When `auto_pause_toggle` is enabled, `Escape`/`Start` presses toggle pause + muffle.
    /// While paused, discrete navigation events route to the active UI focus graph instead
    /// of advancing gameplay movement.
    pub fn inject_input(&mut self, event: &RawInputEvent) {
        if self.auto_pause_toggle && is_pause_toggle_event(event) {
            self.toggle_pause();
            return;
        }
        if self.paused {
            if let Some(nav) = InputMapper::ui_nav_from_event(event) {
                let _ = self.runtime.handle_ui_nav(nav);
            }
            return;
        }
        self.runtime.push_input_event(event);
    }

    /// Evaluates current gameplay state (enemy count, player HP ratio, recent combat events)
    /// and updates the attached adaptive music controller target intensity.
    pub fn route_music_intensity(&mut self) -> MusicIntensity {
        let world = self.runtime.sim_world();
        let mut enemy_count = 0usize;
        let mut hp_ratio = 1.0f32;

        for (eid, tags) in world.iter::<Tags>() {
            if tags.contains("enemy") {
                enemy_count = enemy_count.saturating_add(1);
            } else if tags.contains("boss") {
                enemy_count = enemy_count.saturating_add(10);
            }
            if tags.contains("player")
                && let Some(hp) = world.get::<Health>(eid)
                && hp.max_hp_bp > 0
            {
                hp_ratio = (hp.hp_bp.max(0) as f32) / (hp.max_hp_bp as f32);
            }
        }

        let recent_combat = self.runtime.last_step_events().iter().any(|ev| {
            matches!(
                ev.kind.as_str(),
                "damage_applied" | "enemy_killed" | "projectile_spawned" | "player_hit"
            )
        });

        let target = if enemy_count >= 10 || hp_ratio < 0.25 {
            MusicIntensity::Boss
        } else if recent_combat || (enemy_count >= 2 && hp_ratio < 0.75) {
            MusicIntensity::Combat
        } else if enemy_count > 0 || hp_ratio < 0.9 {
            MusicIntensity::Tension
        } else {
            MusicIntensity::Explore
        };

        self.music_intensity = target;
        self.runtime.set_music_intensity(target);
        target
    }

    /// Atomically persists the active [`crate::MetaSave`] to the configured save slot.
    #[cfg(not(target_arch = "wasm32"))]
    pub fn persist_save(&self) -> Result<(), SaveError> {
        let Some(store) = &self.save_store else {
            return Ok(());
        };
        store.save_atomic(self.runtime.meta_save())
    }

    /// Runs one complete live host frame: polls inputs, steps simulation when unpaused,
    /// routes adaptive music intensity, renders stereo `f32` PCM to `sink`, and presents
    /// the rendered RGBA8 frame to `host`.
    pub fn pump_frame<W: WindowHost, A: AudioOutputSink>(
        &mut self,
        host: &mut W,
        sink: &mut A,
        frame_dt_ns: u64,
    ) -> Result<RenderedPlayerFrame, PlayerError> {
        let events = host.poll_events();
        for ev in &events {
            self.inject_input(ev);
        }

        let frame = if self.paused {
            self.runtime.render_current_frame()?
        } else {
            let f = self.runtime.advance_frame(frame_dt_ns)?;
            let _ = self.route_music_intensity();
            f
        };

        let dt_secs = (frame_dt_ns as f64 / 1_000_000_000.0).clamp(0.0, 0.25);
        let audio_frames = ((dt_secs * f64::from(self.audio_sample_rate)).round() as usize)
            .max(sink.frames_per_tick(DEFAULT_TICK_HZ));
        if let Some(pcm) = self.runtime.render_audio_frames(audio_frames) {
            sink.write_stereo_f32(&pcm)?;
        }

        host.present_frame(&frame)?;
        Ok(frame)
    }
}

fn is_pause_toggle_event(event: &RawInputEvent) -> bool {
    match event {
        RawInputEvent::Key {
            code,
            pressed: true,
        } => matches!(code.as_str(), "Escape" | "Esc" | "P" | "KeyP"),
        RawInputEvent::GamepadButton {
            button: crate::input::GamepadButton::Start,
            pressed: true,
        } => true,
        _ => false,
    }
}
