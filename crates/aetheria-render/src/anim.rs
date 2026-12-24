//! Deterministic easing curves, scalar tweens, and animation state machine with frame-event hooks.

use std::collections::{BTreeMap, BTreeSet};
use std::f32::consts::TAU;

use aetheria_math::{canonicalize_f32, powf_f32, sin_f32};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

/// Deterministic easing curves for tweens, UI transitions, and cosmetic motion.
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
pub enum EaseCurve {
    /// Constant-rate linear interpolation.
    #[default]
    Linear,
    /// Smooth cubic acceleration and deceleration.
    EaseInOutCubic,
    /// Overshoots slightly past `1.0` before settling cleanly at `1.0`.
    EaseOutBack,
    /// Springy elastic oscillation settling at `1.0`.
    EaseOutElastic,
}

impl EaseCurve {
    /// Evaluates the curve at normalized progress `t` (clamped to `[0.0, 1.0]`).
    #[must_use]
    pub fn eval(self, t: f32) -> f32 {
        let u = if !t.is_finite() {
            if t.is_sign_positive() && t.is_infinite() {
                1.0
            } else {
                0.0
            }
        } else {
            t.clamp(0.0, 1.0)
        };

        let y = match self {
            Self::Linear => u,
            Self::EaseInOutCubic => {
                if u < 0.5 {
                    4.0 * u * u * u
                } else {
                    let k = -2.0 * u + 2.0;
                    1.0 - (k * k * k) * 0.5
                }
            }
            Self::EaseOutBack => {
                const C1: f32 = 1.701_58;
                const C3: f32 = C1 + 1.0;
                let k = u - 1.0;
                1.0 + C3 * k * k * k + C1 * k * k
            }
            Self::EaseOutElastic => {
                if u == 0.0 {
                    0.0
                } else if u == 1.0 {
                    1.0
                } else {
                    const C4: f32 = TAU / 3.0;
                    powf_f32(2.0, -10.0 * u) * sin_f32((u * 10.0 - 0.75) * C4) + 1.0
                }
            }
        };
        canonicalize_f32(y)
    }
}

/// Scalar tween interpolating from `from` to `to` over `duration` seconds using an [`EaseCurve`].
#[derive(Copy, Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct Tween {
    /// Start value at `progress == 0.0`.
    pub from: f32,
    /// Target value at `progress == 1.0`.
    pub to: f32,
    /// Total duration in seconds (`>= 0.0`).
    pub duration: f32,
    /// Elapsed time in seconds.
    pub elapsed: f32,
    /// Easing curve applied to normalized progress.
    pub curve: EaseCurve,
}

impl Tween {
    /// Creates a new tween starting at `elapsed = 0.0`.
    #[must_use]
    pub fn new(from: f32, to: f32, duration: f32, curve: EaseCurve) -> Self {
        Self {
            from: canonicalize_f32(from),
            to: canonicalize_f32(to),
            duration: if duration.is_finite() {
                canonicalize_f32(duration.max(0.0))
            } else {
                0.0
            },
            elapsed: 0.0,
            curve,
        }
    }

    /// Returns normalized elapsed progress in `[0.0, 1.0]`.
    #[must_use]
    pub fn progress(&self) -> f32 {
        if self.duration <= 0.0 {
            1.0
        } else {
            canonicalize_f32((self.elapsed / self.duration).clamp(0.0, 1.0))
        }
    }

    /// Returns `true` when the tween has reached or passed `duration`.
    #[must_use]
    pub fn is_finished(&self) -> bool {
        self.elapsed >= self.duration
    }

    /// Evaluates the current interpolated value.
    #[must_use]
    pub fn value(&self) -> f32 {
        let e = self.curve.eval(self.progress());
        canonicalize_f32(self.from + (self.to - self.from) * e)
    }

    /// Advances the tween by `dt_secs` and returns the updated value.
    pub fn advance(&mut self, dt_secs: f32) -> f32 {
        if dt_secs.is_finite() && dt_secs > 0.0 {
            self.elapsed = canonicalize_f32((self.elapsed + dt_secs).min(self.duration));
        }
        self.value()
    }

    /// Resets `elapsed` back to `0.0`.
    pub fn reset(&mut self) {
        self.elapsed = 0.0;
    }
}

/// Typed parameter stored inside [`AnimStateMachine`].
#[derive(Copy, Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
pub enum AnimParam {
    /// Boolean flag (e.g. `grounded`, `attacking`).
    Bool(bool),
    /// Signed integer parameter (e.g. `combo_step`).
    Int(i64),
    /// Floating-point scalar parameter (e.g. `speed`, `vy`).
    Float(f32),
}

/// Conditional guard governing an [`AnimTransition`].
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
pub enum AnimCondition {
    /// Matches when parameter `name` equals `value`.
    ParamEquals {
        /// Parameter key.
        name: String,
        /// Expected value.
        value: AnimParam,
    },
    /// Matches when float parameter `name` is strictly greater than `threshold`.
    FloatGreater {
        /// Parameter key.
        name: String,
        /// Threshold value.
        threshold: f32,
    },
    /// Matches when float parameter `name` is strictly less than `threshold`.
    FloatLess {
        /// Parameter key.
        name: String,
        /// Threshold value.
        threshold: f32,
    },
    /// Matches once a non-looping state has finished playing its final frame.
    StateFinished,
    /// Matches when a one-shot trigger `name` has been fired (consumed upon transition).
    Trigger {
        /// Trigger identifier.
        name: String,
    },
}

impl AnimCondition {
    fn matches(
        &self,
        params: &BTreeMap<String, AnimParam>,
        triggers: &BTreeSet<String>,
        state_finished: bool,
    ) -> bool {
        match self {
            Self::ParamEquals { name, value } => params.get(name) == Some(value),
            Self::FloatGreater { name, threshold } => match params.get(name) {
                Some(AnimParam::Float(v)) => *v > *threshold,
                _ => false,
            },
            Self::FloatLess { name, threshold } => match params.get(name) {
                Some(AnimParam::Float(v)) => *v < *threshold,
                _ => false,
            },
            Self::StateFinished => state_finished,
            Self::Trigger { name } => triggers.contains(name),
        }
    }
}

/// Directed transition rule between named states (`from == "*"` matches any state).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct AnimTransition {
    /// Source state name, or `"*"` for any-state transitions.
    pub from: String,
    /// Destination state name.
    pub to: String,
    /// Guard condition evaluated each [`AnimStateMachine::step`].
    pub condition: AnimCondition,
    /// Higher values win when multiple transitions match simultaneously.
    pub priority: i32,
}

/// Hook emitted when a state's playback reaches a specific 0-based frame index.
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct FrameEventHook {
    /// 0-based clip frame index triggering this event.
    pub frame: u32,
    /// Event identifier (e.g., `"footstep"`, `"slash_hit"`).
    pub event_id: String,
}

/// Definition of a named animation state.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct AnimStateDef {
    /// Unique state name inside the state machine.
    pub name: String,
    /// Underlying sprite clip identifier.
    pub clip_id: String,
    /// Total frame count in this state's clip (`>= 1`).
    pub frame_count: u32,
    /// Playback rate in frames per second (`> 0.0`).
    pub fps: f32,
    /// Loops continuously when `true`; clamps on final frame and marks finished when `false`.
    pub looping: bool,
    /// Optional frame-event hooks dispatched when playback crosses each frame.
    pub frame_events: Vec<FrameEventHook>,
}

/// Fired frame event returned from [`AnimStateMachine::step`].
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct AnimEvent {
    /// State that emitted the event.
    pub state: String,
    /// Frame index where the event fired.
    pub frame: u32,
    /// Hook event identifier.
    pub event_id: String,
}

/// Deterministic animation state machine with named states, prioritized conditional
/// transitions, one-shot triggers, and frame-event hooks.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct AnimStateMachine {
    states: BTreeMap<String, AnimStateDef>,
    transitions: Vec<AnimTransition>,
    params: BTreeMap<String, AnimParam>,
    triggers: BTreeSet<String>,
    current_state: String,
    state_time: f32,
    current_frame: u32,
    entry_events_emitted: bool,
    state_finished: bool,
}

impl AnimStateMachine {
    /// Creates a state machine starting in `initial_state`.
    #[must_use]
    pub fn new(initial_state: impl Into<String>) -> Self {
        Self {
            states: BTreeMap::new(),
            transitions: Vec::new(),
            params: BTreeMap::new(),
            triggers: BTreeSet::new(),
            current_state: initial_state.into(),
            state_time: 0.0,
            current_frame: 0,
            entry_events_emitted: false,
            state_finished: false,
        }
    }

    /// Registers or replaces a named animation state.
    pub fn add_state(&mut self, mut state: AnimStateDef) {
        state.frame_count = state.frame_count.max(1);
        state.fps = if state.fps.is_finite() {
            canonicalize_f32(state.fps.max(0.01))
        } else {
            1.0
        };
        self.states.insert(state.name.clone(), state);
    }

    /// Registers a conditional transition rule.
    pub fn add_transition(&mut self, transition: AnimTransition) {
        self.transitions.push(transition);
    }

    /// Sets a boolean parameter.
    pub fn set_bool(&mut self, name: impl Into<String>, value: bool) {
        self.params.insert(name.into(), AnimParam::Bool(value));
    }

    /// Sets an integer parameter.
    pub fn set_int(&mut self, name: impl Into<String>, value: i64) {
        self.params.insert(name.into(), AnimParam::Int(value));
    }

    /// Sets a floating-point parameter.
    pub fn set_float(&mut self, name: impl Into<String>, value: f32) {
        if value.is_finite() {
            self.params
                .insert(name.into(), AnimParam::Float(canonicalize_f32(value)));
        }
    }

    /// Fires a one-shot trigger consumed by the next matching [`AnimCondition::Trigger`].
    pub fn fire_trigger(&mut self, name: impl Into<String>) {
        self.triggers.insert(name.into());
    }

    /// Immediately transitions to `state_name` if it exists, resetting playback time to `0.0`.
    pub fn force_state(&mut self, state_name: &str) -> bool {
        if !self.states.contains_key(state_name) {
            return false;
        }
        self.current_state = state_name.to_string();
        self.state_time = 0.0;
        self.current_frame = 0;
        self.entry_events_emitted = false;
        self.state_finished = false;
        true
    }

    /// Active state name.
    #[must_use]
    pub fn current_state(&self) -> &str {
        &self.current_state
    }

    /// Underlying clip identifier for the active state, if registered.
    #[must_use]
    pub fn current_clip_id(&self) -> Option<&str> {
        self.states
            .get(&self.current_state)
            .map(|s| s.clip_id.as_str())
    }

    /// Current 0-based frame index inside the active state's clip.
    #[must_use]
    pub const fn current_frame(&self) -> u32 {
        self.current_frame
    }

    /// Elapsed playback time inside the active state (seconds).
    #[must_use]
    pub const fn state_time(&self) -> f32 {
        self.state_time
    }

    /// Returns `true` when a non-looping state has completed playback.
    #[must_use]
    pub const fn is_state_finished(&self) -> bool {
        self.state_finished
    }

    /// Advances playback by `dt_secs`, evaluates the highest-priority eligible transition,
    /// and returns all crossed frame events in chronological order.
    pub fn step(&mut self, dt_secs: f32) -> Vec<AnimEvent> {
        let mut events = Vec::new();
        let dt = if dt_secs.is_finite() && dt_secs > 0.0 {
            dt_secs
        } else {
            0.0
        };

        // 1. Emit frame-0 entry hooks on initial entry before advancing.
        if !self.entry_events_emitted {
            self.collect_frame_events(0, &mut events);
            self.entry_events_emitted = true;
        }

        // 2. Advance playback in the current state and fire crossed frame hooks.
        if dt > 0.0
            && let Some(state) = self.states.get(&self.current_state).cloned()
        {
            let prev_total = (self.state_time * state.fps).floor() as u64;
            self.state_time = canonicalize_f32(self.state_time + dt);
            let next_total = (self.state_time * state.fps).floor() as u64;
            let count = state.frame_count.max(1) as u64;

            if state.looping {
                self.current_frame = (next_total % count) as u32;
                let step_count = (next_total.saturating_sub(prev_total)).min(count * 4);
                for offset in 1..=step_count {
                    let frame = ((prev_total + offset) % count) as u32;
                    self.collect_frame_events(frame, &mut events);
                }
            } else {
                let last_frame = count - 1;
                let clamped_next = next_total.min(last_frame);
                self.current_frame = clamped_next as u32;
                if prev_total < last_frame {
                    let start = prev_total + 1;
                    for f in start..=clamped_next {
                        self.collect_frame_events(f as u32, &mut events);
                    }
                }
                if next_total >= count {
                    self.state_finished = true;
                }
            }
        }

        // 3. Pick the highest-priority eligible transition (tie-broken by declaration order).
        let mut best: Option<(usize, i32)> = None;
        for (idx, tr) in self.transitions.iter().enumerate() {
            let from_ok = tr.from == "*" || tr.from == self.current_state;
            if !from_ok || tr.to == self.current_state || !self.states.contains_key(&tr.to) {
                continue;
            }
            if !tr
                .condition
                .matches(&self.params, &self.triggers, self.state_finished)
            {
                continue;
            }
            match best {
                Some((_, best_prio)) if tr.priority <= best_prio => {}
                _ => best = Some((idx, tr.priority)),
            }
        }

        if let Some((idx, _)) = best {
            let tr = &self.transitions[idx];
            if let AnimCondition::Trigger { ref name } = tr.condition {
                self.triggers.remove(name);
            }
            self.current_state = tr.to.clone();
            self.state_time = 0.0;
            self.current_frame = 0;
            self.state_finished = false;
            self.entry_events_emitted = true;
            self.collect_frame_events(0, &mut events);
        }

        events
    }

    fn collect_frame_events(&self, frame: u32, out: &mut Vec<AnimEvent>) {
        if let Some(state) = self.states.get(&self.current_state) {
            for hook in &state.frame_events {
                if hook.frame == frame {
                    out.push(AnimEvent {
                        state: state.name.clone(),
                        frame,
                        event_id: hook.event_id.clone(),
                    });
                }
            }
        }
    }
}
