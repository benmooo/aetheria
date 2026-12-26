//! Deterministic tick-driven keyframe animation tracks and timeline player.

use std::collections::BTreeMap;

use aetheria_math::canonicalize_f32;
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

/// Interpolation mode applied between a [`Keyframe`] and the following keyframe.
#[derive(Copy, Clone, Debug, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
pub enum TrackInterp {
    /// Holds the start keyframe value until the next keyframe tick.
    Step,
    /// Constant-rate linear interpolation between adjacent keyframes.
    #[default]
    Linear,
    /// Scalar cubic Bezier easing with normalized handle weights `(c1, c2)`.
    ///
    /// - `c1 = 1/3, c2 = 2/3` produces exact linear interpolation.
    /// - `c1 = 0.0, c2 = 1.0` produces exact smoothstep (`3u^2 - 2u^3`).
    CubicBezier {
        /// First normalized curve handle weight.
        c1: f32,
        /// Second normalized curve handle weight.
        c2: f32,
    },
}

impl TrackInterp {
    fn eval(self, v0: f32, v1: f32, u: f32) -> f32 {
        let clamped_u = u.clamp(0.0, 1.0);
        let value = match self {
            Self::Step => v0,
            Self::Linear => v0 + (v1 - v0) * clamped_u,
            Self::CubicBezier { c1, c2 } => {
                let h1 = if c1.is_finite() { c1 } else { 0.0 };
                let h2 = if c2.is_finite() { c2 } else { 1.0 };
                let inv = 1.0 - clamped_u;
                let eased = 3.0 * inv * inv * clamped_u * h1
                    + 3.0 * inv * clamped_u * clamped_u * h2
                    + clamped_u * clamped_u * clamped_u;
                v0 + (v1 - v0) * eased
            }
        };
        if value.is_finite() {
            canonicalize_f32(value)
        } else {
            0.0
        }
    }
}

/// Single scalar keyframe with optional event marker emitted when crossed.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct Keyframe {
    /// Tick index where this keyframe sits.
    pub tick: u64,
    /// Scalar value sampled at `tick`.
    pub value: f32,
    /// Interpolation curve applied from this keyframe toward the next keyframe.
    pub interp: TrackInterp,
    /// Optional event name emitted when playback crosses `tick`.
    pub event: Option<String>,
}

impl Keyframe {
    /// Creates a keyframe without an event marker.
    #[must_use]
    pub const fn new(tick: u64, value: f32, interp: TrackInterp) -> Self {
        Self {
            tick,
            value,
            interp,
            event: None,
        }
    }

    /// Attaches an event marker name to this keyframe.
    #[must_use]
    pub fn with_event(mut self, event: impl Into<String>) -> Self {
        self.event = Some(event.into());
        self
    }
}

/// Sorted sequence of scalar keyframes evaluated over deterministic simulation ticks.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct AnimationTrack {
    /// Unique track name inside a [`TimelinePlayer`].
    pub name: String,
    /// Total duration of the track in simulation ticks.
    pub duration_ticks: u64,
    /// Whether sampling and event firing wrap around `duration_ticks`.
    pub looping: bool,
    /// Keyframes maintained in ascending `tick` order.
    pub keyframes: Vec<Keyframe>,
}

impl AnimationTrack {
    /// Constructs a track and stably sorts `keyframes` by `tick`.
    #[must_use]
    pub fn new(
        name: impl Into<String>,
        duration_ticks: u64,
        looping: bool,
        mut keyframes: Vec<Keyframe>,
    ) -> Self {
        keyframes.sort_by_key(|kf| kf.tick);
        Self {
            name: name.into(),
            duration_ticks,
            looping,
            keyframes,
        }
    }

    /// Inserts a keyframe while keeping `keyframes` stably sorted by `tick`.
    pub fn add_keyframe(&mut self, keyframe: Keyframe) {
        let insert_idx = self
            .keyframes
            .partition_point(|kf| kf.tick <= keyframe.tick);
        self.keyframes.insert(insert_idx, keyframe);
    }

    /// Maps an unbounded playback tick into the track's local domain.
    #[must_use]
    pub const fn normalize_tick(&self, tick: u64) -> u64 {
        if self.duration_ticks == 0 {
            0
        } else if self.looping {
            tick % self.duration_ticks
        } else if tick > self.duration_ticks {
            self.duration_ticks
        } else {
            tick
        }
    }

    /// Samples the track scalar value at `tick`. Returns `0.0` if the track has no keyframes.
    #[must_use]
    pub fn sample_at(&self, tick: u64) -> f32 {
        let Some(first) = self.keyframes.first() else {
            return 0.0;
        };
        let Some(last) = self.keyframes.last() else {
            return 0.0;
        };

        let t = self.normalize_tick(tick);
        if t <= first.tick {
            return sanitize_sample(first.value);
        }
        if t >= last.tick {
            return sanitize_sample(last.value);
        }

        // Binary search for the first keyframe strictly after `t`.
        let next_idx = self.keyframes.partition_point(|kf| kf.tick <= t);
        let k0 = &self.keyframes[next_idx - 1];
        let k1 = &self.keyframes[next_idx];

        if t == k0.tick || k1.tick == k0.tick {
            return sanitize_sample(k0.value);
        }

        let u = (t - k0.tick) as f32 / (k1.tick - k0.tick) as f32;
        k0.interp
            .eval(sanitize_sample(k0.value), sanitize_sample(k1.value), u)
    }

    /// Collects event names from keyframes crossed in the half-open window `(prev_tick, curr_tick]`.
    #[must_use]
    pub fn events_between(&self, prev_tick: u64, curr_tick: u64) -> Vec<String> {
        if curr_tick <= prev_tick || self.keyframes.is_empty() {
            return Vec::new();
        }

        let mut events = Vec::new();
        if !self.looping || self.duration_ticks == 0 {
            for kf in &self.keyframes {
                if kf.tick > prev_tick
                    && kf.tick <= curr_tick
                    && let Some(ev) = &kf.event
                {
                    events.push(ev.clone());
                }
            }
            return events;
        }

        let dur = self.duration_ticks;
        let start_cycle = prev_tick / dur;
        let end_cycle = curr_tick / dur;
        let prev_mod = prev_tick % dur;
        let curr_mod = curr_tick % dur;

        if start_cycle == end_cycle {
            for kf in &self.keyframes {
                if kf.tick > prev_mod
                    && kf.tick <= curr_mod
                    && let Some(ev) = &kf.event
                {
                    events.push(ev.clone());
                }
            }
            return events;
        }

        // Tail of starting cycle: (prev_mod, dur]
        for kf in &self.keyframes {
            if kf.tick > prev_mod
                && kf.tick <= dur
                && let Some(ev) = &kf.event
            {
                events.push(ev.clone());
            }
        }

        // Complete intermediate cycles: [0, dur]
        let full_cycles = (end_cycle - start_cycle).saturating_sub(1);
        for _ in 0..full_cycles {
            for kf in &self.keyframes {
                if kf.tick <= dur
                    && let Some(ev) = &kf.event
                {
                    events.push(ev.clone());
                }
            }
        }

        // Head of ending cycle: [0, curr_mod]
        for kf in &self.keyframes {
            if kf.tick <= curr_mod
                && let Some(ev) = &kf.event
            {
                events.push(ev.clone());
            }
        }

        events
    }
}

fn sanitize_sample(value: f32) -> f32 {
    if value.is_finite() {
        canonicalize_f32(value)
    } else {
        0.0
    }
}

/// Multi-track deterministic timeline player backed by a `BTreeMap` for reproducible iteration.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct TimelinePlayer {
    /// Named animation tracks in deterministic lexicographical order.
    pub tracks: BTreeMap<String, AnimationTrack>,
    /// Current playback head in simulation ticks.
    pub current_tick: u64,
    /// Whether [`Self::step`] advances `current_tick` and emits events.
    pub playing: bool,
}

impl Default for TimelinePlayer {
    fn default() -> Self {
        Self::new()
    }
}

impl TimelinePlayer {
    /// Creates an empty playing timeline at tick `0`.
    #[must_use]
    pub fn new() -> Self {
        Self {
            tracks: BTreeMap::new(),
            current_tick: 0,
            playing: true,
        }
    }

    /// Inserts or replaces a track keyed by its `name`.
    pub fn insert_track(&mut self, track: AnimationTrack) {
        self.tracks.insert(track.name.clone(), track);
    }

    /// Removes and returns a track by name.
    pub fn remove_track(&mut self, name: &str) -> Option<AnimationTrack> {
        self.tracks.remove(name)
    }

    /// Returns a shared reference to a track by name.
    #[must_use]
    pub fn get_track(&self, name: &str) -> Option<&AnimationTrack> {
        self.tracks.get(name)
    }

    /// Resumes playback.
    pub fn play(&mut self) {
        self.playing = true;
    }

    /// Pauses playback.
    pub fn pause(&mut self) {
        self.playing = false;
    }

    /// Jumps the playback head directly to `tick` without firing intermediate events.
    pub fn seek(&mut self, tick: u64) {
        self.current_tick = tick;
    }

    /// Samples a named track at `current_tick`.
    #[must_use]
    pub fn sample(&self, track_name: &str) -> Option<f32> {
        self.tracks
            .get(track_name)
            .map(|track| track.sample_at(self.current_tick))
    }

    /// Advances playback by `delta_ticks` (when `playing == true`) and returns
    /// `(track_name, event_name)` pairs in deterministic track order.
    pub fn step(&mut self, delta_ticks: u64) -> Vec<(String, String)> {
        if !self.playing || delta_ticks == 0 {
            return Vec::new();
        }
        let prev = self.current_tick;
        let curr = self.current_tick.saturating_add(delta_ticks);
        self.current_tick = curr;

        let mut fired = Vec::new();
        for (name, track) in &self.tracks {
            for ev in track.events_between(prev, curr) {
                fired.push((name.clone(), ev));
            }
        }
        fired
    }
}
