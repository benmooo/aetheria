use aetheria_audio::{
    AudioBackend, AudioBus, AudioBusSnapshotBlend, MixerSnapshot, MusicIntensity,
    SoftwareMixerBackend, StreamingAudioTrack,
};
use aetheria_render::{ColorGradingConfig, ScreenTransition, TilemapBatcher};

use super::PlayerRuntime;
use super::sinks::PlayerAudioSink;

impl PlayerRuntime {
    /// Replaces the active post-tonemap [`ColorGradingConfig`].
    pub fn set_color_grading(&mut self, grading: ColorGradingConfig) {
        self.color_grading = grading;
    }

    /// Returns the active [`ColorGradingConfig`].
    #[must_use]
    pub const fn color_grading(&self) -> &ColorGradingConfig {
        &self.color_grading
    }

    /// Sets or clears the full-screen [`ScreenTransition`] overlay.
    pub fn set_screen_transition(&mut self, transition: Option<ScreenTransition>) {
        self.screen_transition = transition;
    }

    /// Returns the active [`ScreenTransition`], if any.
    #[must_use]
    pub const fn screen_transition(&self) -> Option<&ScreenTransition> {
        self.screen_transition.as_ref()
    }

    /// Attaches or clears a chunked [`TilemapBatcher`] composited into rendered scenes.
    pub fn set_tilemap_batcher(&mut self, batcher: Option<TilemapBatcher>) {
        self.tilemap_batcher = batcher;
    }

    /// Returns the attached [`TilemapBatcher`], if any.
    #[must_use]
    pub const fn tilemap_batcher(&self) -> Option<&TilemapBatcher> {
        self.tilemap_batcher.as_ref()
    }

    /// Starts a smooth crossfade from the current mixer snapshot to `target` over `duration_ms`.
    pub fn transition_audio_snapshot(&mut self, target: MixerSnapshot, duration_ms: u32) {
        self.mixer_blend.start_transition(target, duration_ms);
        if duration_ms == 0 {
            self.apply_current_audio_snapshot();
            self.audio_snapshot_dirty = false;
        } else {
            self.audio_snapshot_dirty = true;
        }
    }

    /// Returns a shared reference to the [`AudioBusSnapshotBlend`] controller.
    #[must_use]
    pub const fn mixer_blend(&self) -> &AudioBusSnapshotBlend {
        &self.mixer_blend
    }

    /// Attaches or clears a ring-buffered [`StreamingAudioTrack`] on the attached
    /// [`SoftwareMixerBackend`] (no-op unless a software mixer is attached).
    pub fn set_streaming_bgm(&mut self, track: Option<StreamingAudioTrack>) {
        if let PlayerAudioSink::Software(mixer) = &mut self.audio_backend {
            mixer.set_streaming_bgm(track);
        }
    }

    /// Returns a shared reference to the active streaming BGM track, if a
    /// [`SoftwareMixerBackend`] is attached and streaming.
    #[must_use]
    pub fn streaming_bgm(&self) -> Option<&StreamingAudioTrack> {
        self.mixer().and_then(SoftwareMixerBackend::streaming_bgm)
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

    pub(super) fn step_audio_snapshot_blend(&mut self, dt_ms: u32) {
        let was_complete = self.mixer_blend.is_complete();
        let _ = self.mixer_blend.advance_ms(dt_ms);
        if !was_complete || self.audio_snapshot_dirty {
            self.apply_current_audio_snapshot();
            self.audio_snapshot_dirty = false;
        }
    }

    pub(super) fn apply_current_audio_snapshot(&mut self) {
        let snap = self.mixer_blend.current();
        self.audio_planner
            .set_bus_gain(AudioBus::Master, snap.master_gain);
        self.audio_planner
            .set_bus_gain(AudioBus::Bgm, snap.bgm_gain);
        self.audio_planner
            .set_bus_gain(AudioBus::Sfx, snap.sfx_gain);
        self.audio_planner.set_bus_gain(AudioBus::Ui, snap.ui_gain);

        match &mut self.audio_backend {
            PlayerAudioSink::Software(mixer) => {
                mixer.apply_snapshot_blend(&self.mixer_blend);
            }
            PlayerAudioSink::Null(_) | PlayerAudioSink::Custom(_) => {
                self.audio_backend
                    .set_bus_gain(AudioBus::Master, snap.master_gain);
                self.audio_backend
                    .set_bus_gain(AudioBus::Bgm, snap.bgm_gain);
                self.audio_backend
                    .set_bus_gain(AudioBus::Sfx, snap.sfx_gain);
                self.audio_backend.set_bus_gain(AudioBus::Ui, snap.ui_gain);
            }
        }
    }
}
