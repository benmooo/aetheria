//! Deterministic presentation-only audio planner.
//!
//! Consumes read-only [`PresentationCue`]s alongside listener coordinates and a caller-supplied
//! millisecond timestamp, applying bus gains, `min_interval_ms` debounce, `max_voices` polyphony
//! caps, 2D spatial distance attenuation + stereo pan, and presentation-only seeded `pitch_jitter`.

use std::collections::BTreeMap;

use aetheria_math::{canonicalize_f32, hypot_f32};
use aetheria_sim::PresentationCue;
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use crate::backend::{AudioBackend, AudioBus, AudioError, AudioPlayRequest, VoiceHandle};
use crate::schema::AudioTableSpec;

/// Default seed for presentation-only pitch jitter (decoupled from `aetheria_math::RngStream`).
pub const DEFAULT_PRESENTATION_SEED: u64 = 0xAE74_A0D1_0000_0001;

/// Default estimated voice lifetime in milliseconds when asset duration is not registered.
pub const DEFAULT_VOICE_DURATION_MS: u64 = 500;

/// Default global cap on concurrent active voices across all cues.
pub const DEFAULT_GLOBAL_MAX_VOICES: usize = 32;

/// Reason a [`PresentationCue`] did not produce an [`AudioPlayRequest`].
#[derive(
    Copy, Clone, Debug, Eq, PartialEq, Ord, PartialOrd, Hash, Serialize, Deserialize, JsonSchema,
)]
#[serde(rename_all = "snake_case")]
pub enum DropReason {
    /// Cue ID is not present in `tables/audio.toml` (e.g., a visual-only cue).
    UnknownCue,
    /// Rejected by the cue's `min_interval_ms` debounce window.
    Debounced,
    /// Rejected because the cue already has `max_voices` active.
    VoiceCapExceeded,
    /// Rejected because the global voice limit is saturated.
    GlobalVoiceCapExceeded,
    /// Rejected because the cue is at or beyond `spatial_falloff_radius`.
    OutOfRange,
    /// Rejected because effective gain evaluated to `0.0`.
    Muted,
}

/// Outcome of planning a single [`PresentationCue`].
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
pub enum PlanOutcome {
    /// Cue passed all gating rules and should be sent to an [`AudioBackend`].
    Play(AudioPlayRequest),
    /// Cue was suppressed for the reported reason.
    Drop {
        /// Identifier of the dropped cue.
        cue_id: String,
        /// Suppression reason.
        reason: DropReason,
    },
}

/// Cumulative counters tracking planner decisions for inspection and telemetry.
#[derive(Clone, Debug, Default, Eq, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct PlannerStats {
    /// Total cues planned to play.
    pub played: u64,
    /// Cues dropped because they were not declared in `tables/audio.toml`.
    pub dropped_unknown: u64,
    /// Cues dropped by `min_interval_ms` debounce.
    pub dropped_debounced: u64,
    /// Cues dropped by per-cue `max_voices`.
    pub dropped_voice_cap: u64,
    /// Cues dropped by global voice cap.
    pub dropped_global_cap: u64,
    /// Cues dropped because distance >= `spatial_falloff_radius`.
    pub dropped_out_of_range: u64,
    /// Cues dropped because effective gain was zero.
    pub dropped_muted: u64,
}

/// Deterministic, presentation-only audio cue planner.
#[derive(Clone, Debug)]
pub struct AudioPlanner {
    table: AudioTableSpec,
    bus_gains: BTreeMap<AudioBus, f32>,
    asset_durations_ms: BTreeMap<String, u64>,
    last_played_ms: BTreeMap<String, u64>,
    active_voices: BTreeMap<String, Vec<u64>>,
    listener: [f32; 2],
    presentation_seed: u64,
    trigger_seq: u64,
    default_voice_duration_ms: u64,
    global_max_voices: usize,
    stats: PlannerStats,
}

impl AudioPlanner {
    /// Creates a new [`AudioPlanner`] from `table` and a presentation-only PRNG seed.
    #[must_use]
    pub fn new(table: AudioTableSpec, presentation_seed: u64) -> Self {
        let mut bus_gains = BTreeMap::new();
        bus_gains.insert(
            AudioBus::Master,
            sanitize_gain(table.buses.gain_for(AudioBus::Master)),
        );
        bus_gains.insert(
            AudioBus::Bgm,
            sanitize_gain(table.buses.gain_for(AudioBus::Bgm)),
        );
        bus_gains.insert(
            AudioBus::Sfx,
            sanitize_gain(table.buses.gain_for(AudioBus::Sfx)),
        );
        bus_gains.insert(
            AudioBus::Ui,
            sanitize_gain(table.buses.gain_for(AudioBus::Ui)),
        );
        Self {
            table,
            bus_gains,
            asset_durations_ms: BTreeMap::new(),
            last_played_ms: BTreeMap::new(),
            active_voices: BTreeMap::new(),
            listener: [0.0, 0.0],
            presentation_seed,
            trigger_seq: 0,
            default_voice_duration_ms: DEFAULT_VOICE_DURATION_MS,
            global_max_voices: DEFAULT_GLOBAL_MAX_VOICES,
            stats: PlannerStats::default(),
        }
    }

    /// Overrides the fallback voice duration used for `max_voices` expiration tracking.
    #[must_use]
    pub const fn with_voice_duration_ms(mut self, duration_ms: u64) -> Self {
        self.default_voice_duration_ms = duration_ms;
        self
    }

    /// Overrides the global concurrent voice limit across all cues.
    #[must_use]
    pub const fn with_global_max_voices(mut self, max_voices: usize) -> Self {
        self.global_max_voices = max_voices;
        self
    }

    /// Registers a known duration (in milliseconds) for an audio asset ID so voice caps
    /// expire accurately for that asset.
    pub fn register_asset_duration_ms(&mut self, asset_id: impl Into<String>, duration_ms: u64) {
        self.asset_durations_ms.insert(asset_id.into(), duration_ms);
    }

    /// Returns a reference to the backing [`AudioTableSpec`].
    #[must_use]
    pub const fn table(&self) -> &AudioTableSpec {
        &self.table
    }

    /// Returns the last known listener coordinates `[x, y]`.
    #[must_use]
    pub const fn listener(&self) -> [f32; 2] {
        self.listener
    }

    /// Updates the cached listener coordinates.
    pub fn set_listener(&mut self, x: f32, y: f32) {
        self.listener = [canonicalize_f32(x), canonicalize_f32(y)];
    }

    /// Returns the effective runtime linear gain for `bus`.
    #[must_use]
    pub fn bus_gain(&self, bus: AudioBus) -> f32 {
        self.bus_gains.get(&bus).copied().unwrap_or(1.0)
    }

    /// Overrides a runtime mixer bus gain (e.g., from user settings / meta save).
    pub fn set_bus_gain(&mut self, bus: AudioBus, gain: f32) {
        self.bus_gains.insert(bus, sanitize_gain(gain));
    }

    /// Returns the presentation-only jitter seed.
    #[must_use]
    pub const fn presentation_seed(&self) -> u64 {
        self.presentation_seed
    }

    /// Returns cumulative planner statistics.
    #[must_use]
    pub const fn stats(&self) -> &PlannerStats {
        &self.stats
    }

    /// Removes all voices whose expiration timestamp is `<= now_ms`.
    pub fn prune_expired(&mut self, now_ms: u64) {
        self.active_voices.retain(|_, expiries| {
            expiries.retain(|&expires_at| expires_at > now_ms);
            !expiries.is_empty()
        });
    }

    /// Returns the number of currently active voices at `now_ms`.
    #[must_use]
    pub fn active_voice_count(&self, now_ms: u64) -> usize {
        self.active_voices
            .values()
            .flat_map(|v| v.iter())
            .filter(|&&expires_at| expires_at > now_ms)
            .count()
    }

    /// Returns the number of currently active voices for `cue_id` at `now_ms`.
    #[must_use]
    pub fn active_cue_voices(&self, cue_id: &str, now_ms: u64) -> usize {
        self.active_voices.get(cue_id).map_or(0, |expiries| {
            expiries
                .iter()
                .filter(|&&expires_at| expires_at > now_ms)
                .count()
        })
    }

    /// Clears all tracked active voices (e.g., after `AudioBackend::stop_all`).
    pub fn stop_all(&mut self) {
        self.active_voices.clear();
    }

    /// Resets voice tracking, debounce history, jitter sequence counter, and statistics.
    pub fn reset(&mut self) {
        self.active_voices.clear();
        self.last_played_ms.clear();
        self.trigger_seq = 0;
        self.stats = PlannerStats::default();
    }

    /// Evaluates a single [`PresentationCue`] against `table`, listener `(listener_x, listener_y)`,
    /// and `now_ms` without mutating any simulation state.
    pub fn plan_cue(
        &mut self,
        cue: &PresentationCue,
        listener_x: f32,
        listener_y: f32,
        now_ms: u64,
    ) -> PlanOutcome {
        self.set_listener(listener_x, listener_y);
        self.prune_expired(now_ms);

        let Some(def) = self.table.cue.get(&cue.cue_id).cloned() else {
            self.stats.dropped_unknown = self.stats.dropped_unknown.saturating_add(1);
            return PlanOutcome::Drop {
                cue_id: cue.cue_id.clone(),
                reason: DropReason::UnknownCue,
            };
        };

        // 1. Debounce gate (`min_interval_ms`).
        if def.min_interval_ms > 0
            && let Some(&prev_ms) = self.last_played_ms.get(&cue.cue_id)
            && now_ms.saturating_sub(prev_ms) < u64::from(def.min_interval_ms)
        {
            self.stats.dropped_debounced = self.stats.dropped_debounced.saturating_add(1);
            return PlanOutcome::Drop {
                cue_id: cue.cue_id.clone(),
                reason: DropReason::Debounced,
            };
        }

        // 2. Global polyphony cap.
        let total_active = self.active_voice_count(now_ms);
        if total_active >= self.global_max_voices {
            self.stats.dropped_global_cap = self.stats.dropped_global_cap.saturating_add(1);
            return PlanOutcome::Drop {
                cue_id: cue.cue_id.clone(),
                reason: DropReason::GlobalVoiceCapExceeded,
            };
        }

        // 3. Per-cue polyphony cap (`max_voices`).
        let cue_active = self.active_cue_voices(&cue.cue_id, now_ms);
        if cue_active >= (def.max_voices as usize) {
            self.stats.dropped_voice_cap = self.stats.dropped_voice_cap.saturating_add(1);
            return PlanOutcome::Drop {
                cue_id: cue.cue_id.clone(),
                reason: DropReason::VoiceCapExceeded,
            };
        }

        // 4. Spatial distance attenuation & stereo pan (using deterministic `aetheria_math::hypot_f32`).
        let (attenuation, pan, world_pos) = if def.spatial_falloff_radius > 0.0 {
            let cx = canonicalize_f32(cue.x);
            let cy = canonicalize_f32(cue.y);
            let dx = cx - self.listener[0];
            let dy = cy - self.listener[1];
            let dist = hypot_f32(dx, dy);
            if !dist.is_finite() || dist >= def.spatial_falloff_radius {
                self.stats.dropped_out_of_range = self.stats.dropped_out_of_range.saturating_add(1);
                return PlanOutcome::Drop {
                    cue_id: cue.cue_id.clone(),
                    reason: DropReason::OutOfRange,
                };
            }
            let linear = (1.0 - dist / def.spatial_falloff_radius).clamp(0.0, 1.0);
            let atten = linear * linear;
            let pan = (dx / def.spatial_falloff_radius).clamp(-1.0, 1.0);
            (atten, canonicalize_f32(pan), Some([cx, cy]))
        } else {
            (1.0, 0.0, None)
        };

        // 5. Effective linear gain (`master * bus * cue.gain * intensity * attenuation`).
        let master_gain = self.bus_gain(AudioBus::Master);
        let bus_gain = match def.bus {
            AudioBus::Master => 1.0,
            other => self.bus_gain(other),
        };
        let intensity = if cue.intensity.is_finite() {
            cue.intensity.clamp(0.0, 2.0)
        } else {
            1.0
        };
        let effective_gain = canonicalize_f32(
            (master_gain * bus_gain * def.gain * intensity * attenuation).clamp(0.0, 2.0),
        );
        if effective_gain <= 0.0 {
            self.stats.dropped_muted = self.stats.dropped_muted.saturating_add(1);
            return PlanOutcome::Drop {
                cue_id: cue.cue_id.clone(),
                reason: DropReason::Muted,
            };
        }

        // 6. Presentation-only seeded pitch jitter.
        let pitch = self.sample_pitch(def.pitch_jitter);

        // 7. Commit debounce timestamp and voice expiry.
        let duration_ms = self
            .asset_durations_ms
            .get(&def.asset)
            .copied()
            .unwrap_or(self.default_voice_duration_ms);
        self.last_played_ms.insert(cue.cue_id.clone(), now_ms);
        self.active_voices
            .entry(cue.cue_id.clone())
            .or_default()
            .push(now_ms.saturating_add(duration_ms));
        self.stats.played = self.stats.played.saturating_add(1);

        PlanOutcome::Play(AudioPlayRequest {
            cue_id: cue.cue_id.clone(),
            asset_id: def.asset,
            bus: def.bus,
            gain: effective_gain,
            pitch,
            pan,
            looping: false,
            now_ms,
            tick: Some(cue.tick.as_u64()),
            world_pos,
        })
    }

    /// Plans a batch of [`PresentationCue`]s in order for the given listener position and timestamp.
    pub fn plan_cues(
        &mut self,
        cues: &[PresentationCue],
        listener_x: f32,
        listener_y: f32,
        now_ms: u64,
    ) -> Vec<PlanOutcome> {
        cues.iter()
            .map(|cue| self.plan_cue(cue, listener_x, listener_y, now_ms))
            .collect()
    }

    /// Plans a batch of cues and dispatches every accepted [`AudioPlayRequest`] to `backend`.
    pub fn dispatch_cues<B: AudioBackend>(
        &mut self,
        backend: &mut B,
        cues: &[PresentationCue],
        listener_x: f32,
        listener_y: f32,
        now_ms: u64,
    ) -> Result<Vec<VoiceHandle>, AudioError> {
        backend.update_listener(listener_x, listener_y);
        let outcomes = self.plan_cues(cues, listener_x, listener_y, now_ms);
        let mut handles = Vec::new();
        for outcome in outcomes {
            if let PlanOutcome::Play(req) = outcome {
                handles.push(backend.play_sfx(&req)?);
            }
        }
        Ok(handles)
    }

    /// Starts or crossfades a declared BGM track on `backend`.
    pub fn trigger_bgm<B: AudioBackend>(
        &self,
        backend: &mut B,
        track_id: &str,
    ) -> Result<(), AudioError> {
        let Some(def) = self.table.bgm.get(track_id) else {
            return Err(AudioError::UnknownTrack(track_id.to_owned()));
        };
        backend.set_bgm(track_id, def.crossfade_ms)
    }

    fn sample_pitch(&mut self, pitch_jitter: f32) -> f32 {
        let seq = self.trigger_seq;
        self.trigger_seq = self.trigger_seq.saturating_add(1);
        if !pitch_jitter.is_finite() || pitch_jitter <= 0.0 {
            return 1.0;
        }
        let mixed = splitmix64(self.presentation_seed ^ seq.wrapping_mul(0x9E37_79B9_7F4A_7C15));
        // Map top 24 bits uniformly into [0.0, 1.0), then bipolar [-1.0, 1.0).
        let unit = ((mixed >> 40) as f32) / ((1u32 << 24) as f32);
        let bipolar = unit * 2.0 - 1.0;
        canonicalize_f32((1.0 + bipolar * pitch_jitter).max(0.01))
    }
}

fn sanitize_gain(gain: f32) -> f32 {
    if gain.is_finite() {
        canonicalize_f32(gain.clamp(0.0, 2.0))
    } else {
        0.0
    }
}

/// Pure, deterministic SplitMix64 mixing function for presentation-only jitter.
#[inline]
const fn splitmix64(mut x: u64) -> u64 {
    x = x.wrapping_add(0x9E37_79B9_7F4A_7C15);
    x = (x ^ (x >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
    x = (x ^ (x >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
    x ^ (x >> 31)
}
