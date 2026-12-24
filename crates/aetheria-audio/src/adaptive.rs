//! Deterministic 4-layer adaptive music controller with beat-quantized crossfades.
//!
//! Pure presentation-layer logic (`libm`-backed equal-power fade curves, zero `unsafe`,
//! `wasm32-unknown-unknown`-compatible).

use aetheria_math::{canonicalize_f32, cos_f32, sin_f32};
use core::f32::consts::FRAC_PI_2;
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

/// Number of intensity layers managed by [`AdaptiveMusicController`].
pub const ADAPTIVE_LAYER_COUNT: usize = 4;

/// Discrete adaptive music intensity tiers ordered from calmest to highest energy.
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
#[serde(rename_all = "snake_case")]
pub enum MusicIntensity {
    /// Ambient exploration bed (layer 0).
    #[default]
    Explore = 0,
    /// Elevated alert/hazard pulse (layers 0..=1).
    Tension = 1,
    /// Active combat stems (layers 0..=2).
    Combat = 2,
    /// Peak boss/climax arrangement (layers 0..=3).
    Boss = 3,
}

impl MusicIntensity {
    /// All four intensity layers in ascending order.
    pub const ALL: [Self; ADAPTIVE_LAYER_COUNT] =
        [Self::Explore, Self::Tension, Self::Combat, Self::Boss];

    /// Returns the zero-based layer index in `0..4`.
    #[must_use]
    pub const fn index(self) -> usize {
        self as usize
    }

    /// Maps an index (`0..=3`, clamped above `3`) to its [`MusicIntensity`].
    #[must_use]
    pub const fn from_index(index: usize) -> Self {
        match index {
            0 => Self::Explore,
            1 => Self::Tension,
            2 => Self::Combat,
            _ => Self::Boss,
        }
    }

    /// Quantizes a normalized intensity value in `[0.0, 1.0]` to one of the 4 tiers.
    #[must_use]
    pub fn from_normalized(value: f32) -> Self {
        if !value.is_finite() || value <= 0.25 {
            Self::Explore
        } else if value <= 0.5 {
            Self::Tension
        } else if value <= 0.75 {
            Self::Combat
        } else {
            Self::Boss
        }
    }
}

/// Strategy describing which stems play for a given [`MusicIntensity`].
#[derive(
    Copy, Clone, Debug, Default, Eq, PartialEq, Ord, PartialOrd, Hash, Serialize, Deserialize,
)]
#[serde(rename_all = "snake_case")]
pub enum LayeringMode {
    /// Vertical stems: all layers `<= active_intensity` are audible simultaneously.
    #[default]
    Additive,
    /// Exclusive stems: only the active layer is audible.
    Exclusive,
}

/// Timing configuration for [`AdaptiveMusicController`].
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct AdaptiveMusicConfig {
    /// Track tempo in beats per minute (default `120.0`).
    pub bpm: f32,
    /// Number of beats per musical bar (default `4`).
    pub beats_per_bar: u32,
    /// Crossfade duration in beats once a transition begins on a beat boundary (default `1`).
    pub crossfade_beats: u32,
    /// Output sample rate in Hz (default `44_100`).
    pub sample_rate: u32,
}

impl Default for AdaptiveMusicConfig {
    fn default() -> Self {
        Self {
            bpm: 120.0,
            beats_per_bar: 4,
            crossfade_beats: 1,
            sample_rate: 44_100,
        }
    }
}

/// Per-layer metadata and smoothed gain state inside [`AdaptiveMusicController`].
#[derive(Clone, Debug, PartialEq)]
pub struct AdaptiveLayerState {
    /// Layer intensity tier.
    pub layer: MusicIntensity,
    /// Optional registered audio asset ID bound to this stem.
    pub asset_id: Option<String>,
    /// Current rendered linear gain in `[0.0, 1.0]`.
    pub current_gain: f32,
    /// Target linear gain at completion of the active transition.
    pub target_gain: f32,
}

/// Beat-quantized 4-layer adaptive music crossfade controller.
///
/// Queued intensity changes wait for the next beat boundary before initiating an
/// equal-power fade across `crossfade_beats` beats.
#[derive(Clone, Debug)]
pub struct AdaptiveMusicController {
    config: AdaptiveMusicConfig,
    mode: LayeringMode,
    frames_per_beat: u64,
    current_frame: u64,
    active_intensity: MusicIntensity,
    pending_intensity: Option<MusicIntensity>,
    fade_start_frame: Option<u64>,
    fade_duration_frames: u64,
    fade_from_gains: [f32; ADAPTIVE_LAYER_COUNT],
    fade_to_gains: [f32; ADAPTIVE_LAYER_COUNT],
    layers: [AdaptiveLayerState; ADAPTIVE_LAYER_COUNT],
}

impl AdaptiveMusicController {
    /// Creates a new controller initialized at [`MusicIntensity::Explore`].
    #[must_use]
    pub fn new(config: AdaptiveMusicConfig) -> Self {
        let bpm = if config.bpm.is_finite() {
            config.bpm.clamp(20.0, 300.0)
        } else {
            120.0
        };
        let sr = config.sample_rate.max(1_000);
        let clean_config = AdaptiveMusicConfig {
            bpm: canonicalize_f32(bpm),
            beats_per_bar: config.beats_per_bar.max(1),
            crossfade_beats: config.crossfade_beats.max(1),
            sample_rate: sr,
        };
        let frames_per_beat = ((f64::from(sr) * 60.0) / f64::from(bpm)).round().max(1.0) as u64;
        let fade_duration_frames =
            frames_per_beat.saturating_mul(u64::from(clean_config.crossfade_beats));
        let initial_targets = target_gains_for(MusicIntensity::Explore, LayeringMode::Additive);
        let layers = [
            AdaptiveLayerState {
                layer: MusicIntensity::Explore,
                asset_id: None,
                current_gain: initial_targets[0],
                target_gain: initial_targets[0],
            },
            AdaptiveLayerState {
                layer: MusicIntensity::Tension,
                asset_id: None,
                current_gain: initial_targets[1],
                target_gain: initial_targets[1],
            },
            AdaptiveLayerState {
                layer: MusicIntensity::Combat,
                asset_id: None,
                current_gain: initial_targets[2],
                target_gain: initial_targets[2],
            },
            AdaptiveLayerState {
                layer: MusicIntensity::Boss,
                asset_id: None,
                current_gain: initial_targets[3],
                target_gain: initial_targets[3],
            },
        ];

        Self {
            config: clean_config,
            mode: LayeringMode::Additive,
            frames_per_beat,
            current_frame: 0,
            active_intensity: MusicIntensity::Explore,
            pending_intensity: None,
            fade_start_frame: None,
            fade_duration_frames,
            fade_from_gains: initial_targets,
            fade_to_gains: initial_targets,
            layers,
        }
    }

    /// Selects additive (vertical layering) or exclusive stem switching mode.
    #[must_use]
    pub fn with_layering_mode(mut self, mode: LayeringMode) -> Self {
        self.set_layering_mode(mode);
        self
    }

    /// Updates the stem layering mode immediately.
    pub fn set_layering_mode(&mut self, mode: LayeringMode) {
        self.mode = mode;
        let targets = target_gains_for(self.active_intensity, mode);
        for (idx, &g) in targets.iter().enumerate() {
            self.layers[idx].target_gain = g;
            if self.fade_start_frame.is_none() {
                self.layers[idx].current_gain = g;
            }
        }
    }

    /// Assigns an audio asset ID to one of the 4 intensity stems.
    pub fn set_layer_asset(&mut self, layer: MusicIntensity, asset_id: impl Into<String>) {
        self.layers[layer.index()].asset_id = Some(asset_id.into());
    }

    /// Returns the asset ID bound to `layer`, if any.
    #[must_use]
    pub fn layer_asset(&self, layer: MusicIntensity) -> Option<&str> {
        self.layers[layer.index()].asset_id.as_deref()
    }

    /// Returns the active controller configuration.
    #[must_use]
    pub const fn config(&self) -> &AdaptiveMusicConfig {
        &self.config
    }

    /// Returns the number of audio frames per musical beat.
    #[must_use]
    pub const fn frames_per_beat(&self) -> u64 {
        self.frames_per_beat
    }

    /// Returns the current frame cursor.
    #[must_use]
    pub const fn current_frame(&self) -> u64 {
        self.current_frame
    }

    /// Returns the current whole beat index since start/reset.
    #[must_use]
    pub const fn current_beat(&self) -> u64 {
        self.current_frame / self.frames_per_beat
    }

    /// Returns the current bar index since start/reset.
    #[must_use]
    pub fn current_bar(&self) -> u64 {
        self.current_beat() / u64::from(self.config.beats_per_bar)
    }

    /// Returns the active (or most recently committed) intensity tier.
    #[must_use]
    pub const fn active_intensity(&self) -> MusicIntensity {
        self.active_intensity
    }

    /// Returns a pending beat-quantized transition target, if waiting for the next beat.
    #[must_use]
    pub const fn pending_intensity(&self) -> Option<MusicIntensity> {
        self.pending_intensity
    }

    /// Returns `true` when a crossfade ramp is actively in progress.
    #[must_use]
    pub const fn is_crossfading(&self) -> bool {
        self.fade_start_frame.is_some()
    }

    /// Returns the current linear gains for all 4 layers.
    #[must_use]
    pub fn layer_gains(&self) -> [f32; ADAPTIVE_LAYER_COUNT] {
        [
            self.layers[0].current_gain,
            self.layers[1].current_gain,
            self.layers[2].current_gain,
            self.layers[3].current_gain,
        ]
    }

    /// Returns immutable layer state snapshots.
    #[must_use]
    pub const fn layers(&self) -> &[AdaptiveLayerState; ADAPTIVE_LAYER_COUNT] {
        &self.layers
    }

    /// Requests a beat-quantized crossfade to `intensity`.
    ///
    /// If already on an exact beat boundary (`current_frame % frames_per_beat == 0`), the fade
    /// begins immediately on the next frame advance; otherwise it waits until the next beat.
    pub fn set_target_intensity(&mut self, intensity: MusicIntensity) {
        if intensity == self.active_intensity
            && self.pending_intensity.is_none()
            && self.fade_start_frame.is_none()
        {
            return;
        }
        if self.pending_intensity == Some(intensity) {
            return;
        }
        self.pending_intensity = Some(intensity);
    }

    /// Quantizes a normalized intensity value in `[0.0, 1.0]` and queues a transition.
    pub fn set_target_level(&mut self, normalized: f32) {
        self.set_target_intensity(MusicIntensity::from_normalized(normalized));
    }

    /// Immediately jumps all layer gains to `intensity` without waiting for a beat boundary.
    pub fn force_intensity_immediate(&mut self, intensity: MusicIntensity) {
        let targets = target_gains_for(intensity, self.mode);
        self.active_intensity = intensity;
        self.pending_intensity = None;
        self.fade_start_frame = None;
        self.fade_from_gains = targets;
        self.fade_to_gains = targets;
        for (idx, &g) in targets.iter().enumerate() {
            self.layers[idx].current_gain = g;
            self.layers[idx].target_gain = g;
        }
    }

    /// Resets clock cursor and layer gains to [`MusicIntensity::Explore`].
    pub fn reset(&mut self) {
        self.current_frame = 0;
        self.force_intensity_immediate(MusicIntensity::Explore);
    }

    /// Advances the controller by one sample frame and returns the updated `[f32; 4]` gains.
    pub fn next_frame_gains(&mut self) -> [f32; ADAPTIVE_LAYER_COUNT] {
        self.maybe_start_quantized_fade();
        self.update_active_fade();
        self.current_frame = self.current_frame.saturating_add(1);
        self.layer_gains()
    }

    /// Advances the controller by `frames` sample frames deterministically.
    pub fn advance_frames(&mut self, frames: u64) -> [f32; ADAPTIVE_LAYER_COUNT] {
        let mut remaining = frames;
        while remaining > 0 {
            let offset_in_beat = self.current_frame % self.frames_per_beat;
            let step = if self.pending_intensity.is_some() && offset_in_beat != 0 {
                remaining.min(self.frames_per_beat - offset_in_beat)
            } else if self.fade_start_frame.is_some() {
                let start = self.fade_start_frame.unwrap_or(self.current_frame);
                let end = start.saturating_add(self.fade_duration_frames);
                if self.current_frame >= end {
                    1
                } else {
                    remaining.min(end - self.current_frame)
                }
            } else {
                remaining
            };

            self.maybe_start_quantized_fade();
            self.update_active_fade();
            self.current_frame = self.current_frame.saturating_add(step);
            self.update_active_fade();
            remaining -= step;
        }
        self.layer_gains()
    }

    fn maybe_start_quantized_fade(&mut self) {
        let Some(target) = self.pending_intensity else {
            return;
        };
        if !self.current_frame.is_multiple_of(self.frames_per_beat) {
            return;
        }
        let target_gains = target_gains_for(target, self.mode);
        self.fade_from_gains = self.layer_gains();
        self.fade_to_gains = target_gains;
        self.active_intensity = target;
        self.pending_intensity = None;
        self.fade_start_frame = Some(self.current_frame);
        for (idx, &g) in target_gains.iter().enumerate() {
            self.layers[idx].target_gain = g;
        }
    }

    fn update_active_fade(&mut self) {
        let Some(start) = self.fade_start_frame else {
            return;
        };
        let elapsed = self.current_frame.saturating_sub(start);
        if elapsed >= self.fade_duration_frames {
            for idx in 0..ADAPTIVE_LAYER_COUNT {
                self.layers[idx].current_gain = self.fade_to_gains[idx];
            }
            self.fade_start_frame = None;
            return;
        }
        let progress = (elapsed as f32) / (self.fade_duration_frames.max(1) as f32);
        let theta = progress * FRAC_PI_2;
        let fade_out = cos_f32(theta);
        let fade_in = sin_f32(theta);
        for idx in 0..ADAPTIVE_LAYER_COUNT {
            let from = self.fade_from_gains[idx];
            let to = self.fade_to_gains[idx];
            let g = if (to - from).abs() < 1e-6 {
                to
            } else if to > from {
                from + (to - from) * fade_in
            } else {
                to + (from - to) * fade_out
            };
            self.layers[idx].current_gain = canonicalize_f32(g.clamp(0.0, 1.0));
        }
    }
}

const fn target_gains_for(
    intensity: MusicIntensity,
    mode: LayeringMode,
) -> [f32; ADAPTIVE_LAYER_COUNT] {
    let active = intensity.index();
    match mode {
        LayeringMode::Additive => [
            1.0,
            if active >= 1 { 1.0 } else { 0.0 },
            if active >= 2 { 1.0 } else { 0.0 },
            if active >= 3 { 1.0 } else { 0.0 },
        ],
        LayeringMode::Exclusive => [
            if active == 0 { 1.0 } else { 0.0 },
            if active == 1 { 1.0 } else { 0.0 },
            if active == 2 { 1.0 } else { 0.0 },
            if active == 3 { 1.0 } else { 0.0 },
        ],
    }
}
