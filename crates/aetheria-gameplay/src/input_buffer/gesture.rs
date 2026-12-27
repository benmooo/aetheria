//! Deterministic tap/hold/double-tap/chord gesture recognition.

use std::collections::{BTreeMap, BTreeSet};

use aetheria_math::Tick;

use super::tick_delta;
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use crate::error::GameplayError;

/// Default continuous-hold threshold (ticks) for [`ActionGesture`].
pub const DEFAULT_HOLD_TICKS: u64 = 20;
/// Default maximum press duration (ticks) still classified as a tap.
pub const DEFAULT_TAP_MAX_TICKS: u64 = 6;
/// Default inclusive window (ticks) between two tap releases for a double-tap.
pub const DEFAULT_DOUBLE_TAP_WINDOW_TICKS: u64 = 12;
/// Default inclusive window (ticks) between presses that may form a chord.
pub const DEFAULT_CHORD_WINDOW_TICKS: u64 = 0;

/// Gesture classification emitted by [`ActionGesture`].
#[derive(
    Copy, Clone, Debug, Eq, PartialEq, Ord, PartialOrd, Hash, Serialize, Deserialize, JsonSchema,
)]
pub enum ActionGestureKind {
    /// A short press released within `tap_max_ticks`.
    Tap,
    /// A continuous press that crossed `hold_ticks`.
    Hold,
    /// A tap whose release fell within the double-tap window of the prior tap.
    DoubleTap,
    /// Two or more actions pressed near-simultaneously within `chord_window_ticks`.
    Chord,
}

/// Configuration for [`ActionGesture`] gesture thresholds (all in ticks).
#[derive(Copy, Clone, Debug, Eq, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct ActionGestureConfig {
    /// Continuous hold duration required before emitting [`ActionGestureKind::Hold`].
    pub hold_ticks: u64,
    /// Maximum press-to-release duration still classified as a tap (inclusive).
    pub tap_max_ticks: u64,
    /// Inclusive window between consecutive tap releases for a double-tap.
    pub double_tap_window_ticks: u64,
    /// Inclusive window between action press ticks that may form a chord.
    pub chord_window_ticks: u64,
}

impl Default for ActionGestureConfig {
    fn default() -> Self {
        Self {
            hold_ticks: DEFAULT_HOLD_TICKS,
            tap_max_ticks: DEFAULT_TAP_MAX_TICKS,
            double_tap_window_ticks: DEFAULT_DOUBLE_TAP_WINDOW_TICKS,
            chord_window_ticks: DEFAULT_CHORD_WINDOW_TICKS,
        }
    }
}

impl ActionGestureConfig {
    /// Validates gesture configuration.
    ///
    /// `hold_ticks` must be at least `1` so a fresh press does not immediately
    /// classify as a hold. Zero is allowed for the other windows (zero tap
    /// maximum accepts same-tick taps; zero double-tap/chord windows require
    /// the release/press ticks to coincide exactly).
    pub fn validate(&self) -> Result<(), GameplayError> {
        if self.hold_ticks == 0 {
            return Err(GameplayError::InvalidConfig {
                field: "action_gesture.hold_ticks".to_string(),
                reason: "must be >= 1".to_string(),
            });
        }
        Ok(())
    }
}

/// Deterministic gesture event emitted by [`ActionGesture::step`].
#[derive(
    Clone, Debug, Eq, PartialEq, Ord, PartialOrd, Hash, Serialize, Deserialize, JsonSchema,
)]
pub struct ActionGestureEvent {
    /// Primary action associated with the event.
    pub action: String,
    /// Detected gesture kind.
    pub kind: ActionGestureKind,
    /// Tick at which the gesture was detected.
    pub tick: Tick,
    /// Partner action for [`ActionGestureKind::Chord`], otherwise `None`.
    pub partner: Option<String>,
}

#[derive(Clone, Debug, Default, Eq, PartialEq)]
struct GestureActionState {
    pressed_tick: Option<Tick>,
    hold_emitted: bool,
    chord_emitted: bool,
    tap_suppressed: bool,
    last_tap_release_tick: Option<Tick>,
}

/// Stateful deterministic recognizer for tap, hold, double-tap, and chord gestures.
///
/// Feed the set of currently held actions to [`step`](Self::step) once per
/// tick (actions absent from the slice are considered released). Input order is
/// irrelevant: actions are deduplicated and processed in canonical sorted order,
/// and returned events are sorted by `(action, kind, partner)`.
///
/// Gesture rules:
/// - **Hold**: emitted once per press on the first step where the action has
///   been held for `>= hold_ticks`; no tap is emitted when that press releases.
/// - **Tap**: emitted on release when the press lasted `<= tap_max_ticks`, no
///   hold was emitted, and the press was not part of a chord. A double-tap
///   sequence emits `Tap` and additionally `DoubleTap` on the second tap; the
///   pairing is then consumed so a third tap starts a new pair.
/// - **DoubleTap**: emitted alongside the second tap when the release tick is
///   within the inclusive `double_tap_window_ticks` of the prior tap release.
///   A release that does not qualify as a tap clears the pending tap.
/// - **Chord**: active actions whose press ticks lie within the inclusive
///   `chord_window_ticks` of the earliest unchorded press are grouped. Each
///   member of a group of two or more emits one `Chord` event at the detection
///   tick, with `partner` set to the first other action in sorted order. Each
///   press can belong to at most one chord, and chord members do not emit taps
///   for that press. Presses observed on ticks separated by missing steps are
///   timed by tick difference.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct ActionGesture {
    config: ActionGestureConfig,
    actions: BTreeMap<String, GestureActionState>,
}

impl ActionGesture {
    /// Creates a gesture recognizer after validating `config`.
    pub fn new(config: ActionGestureConfig) -> Result<Self, GameplayError> {
        config.validate()?;
        Ok(Self {
            config,
            actions: BTreeMap::new(),
        })
    }

    /// Returns the active gesture configuration.
    #[must_use]
    pub const fn config(&self) -> &ActionGestureConfig {
        &self.config
    }

    /// Clears all tracked presses, pending taps, and chord state.
    pub fn reset(&mut self) {
        self.actions.clear();
    }

    /// Advances gesture recognition to `tick` with the currently held actions.
    ///
    /// Returns canonically sorted events detected at this step.
    pub fn step(&mut self, active_actions: &[String], tick: Tick) -> Vec<ActionGestureEvent> {
        let active: BTreeSet<String> = active_actions.iter().cloned().collect();
        let mut events = Vec::new();

        // 1. Releases: actions tracked as pressed but absent from `active`.
        let released: Vec<String> = self
            .actions
            .iter()
            .filter(|(name, state)| state.pressed_tick.is_some() && !active.contains(name.as_str()))
            .map(|(name, _)| name.clone())
            .collect();

        for name in released {
            if let Some(state) = self.actions.get_mut(&name)
                && let Some(pressed_tick) = state.pressed_tick.take()
            {
                let duration = tick_delta(tick, pressed_tick);
                let is_tap = !state.hold_emitted
                    && !state.tap_suppressed
                    && duration <= self.config.tap_max_ticks;
                if is_tap {
                    events.push(ActionGestureEvent {
                        action: name.clone(),
                        kind: ActionGestureKind::Tap,
                        tick,
                        partner: None,
                    });
                    let double_tap = state.last_tap_release_tick.is_some_and(|previous| {
                        tick_delta(tick, previous) <= self.config.double_tap_window_ticks
                    });
                    if double_tap {
                        events.push(ActionGestureEvent {
                            action: name.clone(),
                            kind: ActionGestureKind::DoubleTap,
                            tick,
                            partner: None,
                        });
                        state.last_tap_release_tick = None;
                    } else {
                        state.last_tap_release_tick = Some(tick);
                    }
                } else {
                    state.last_tap_release_tick = None;
                }
                state.hold_emitted = false;
                state.chord_emitted = false;
                state.tap_suppressed = false;
            }
        }

        // 2. Presses and holds for currently active actions.
        for name in &active {
            let state = self.actions.entry(name.clone()).or_default();
            if state.pressed_tick.is_none() {
                state.pressed_tick = Some(tick);
                state.hold_emitted = false;
                state.chord_emitted = false;
                state.tap_suppressed = false;
            }
            if let Some(pressed_tick) = state.pressed_tick
                && !state.hold_emitted
                && tick_delta(tick, pressed_tick) >= self.config.hold_ticks
            {
                events.push(ActionGestureEvent {
                    action: name.clone(),
                    kind: ActionGestureKind::Hold,
                    tick,
                    partner: None,
                });
                state.hold_emitted = true;
            }
        }

        // 3. Chords among active presses that have not already chorded.
        let mut unchorded: Vec<(Tick, String)> = self
            .actions
            .iter()
            .filter(|(name, state)| active.contains(name.as_str()) && !state.chord_emitted)
            .filter_map(|(name, state)| {
                state
                    .pressed_tick
                    .map(|pressed_tick| (pressed_tick, name.clone()))
            })
            .collect();
        unchorded.sort();

        let mut chorded: Vec<(String, String)> = Vec::new();
        let mut cursor = 0;
        while cursor < unchorded.len() {
            let (anchor_tick, _) = unchorded[cursor];
            let mut end = cursor + 1;
            while end < unchorded.len()
                && tick_delta(unchorded[end].0, anchor_tick) <= self.config.chord_window_ticks
            {
                end += 1;
            }
            if end - cursor >= 2 {
                let mut members: Vec<String> = unchorded[cursor..end]
                    .iter()
                    .map(|(_, name)| name.clone())
                    .collect();
                members.sort();
                for (index, member) in members.iter().enumerate() {
                    let partner = if index == 0 {
                        members[1].clone()
                    } else {
                        members[0].clone()
                    };
                    chorded.push((member.clone(), partner));
                }
            }
            cursor = end;
        }

        for (member, partner) in chorded {
            if let Some(state) = self.actions.get_mut(&member) {
                state.chord_emitted = true;
                state.tap_suppressed = true;
            }
            events.push(ActionGestureEvent {
                action: member,
                kind: ActionGestureKind::Chord,
                tick,
                partner: Some(partner),
            });
        }

        events.sort_by(|a, b| {
            a.action
                .cmp(&b.action)
                .then_with(|| a.kind.cmp(&b.kind))
                .then_with(|| a.partner.cmp(&b.partner))
        });
        events
    }
}
