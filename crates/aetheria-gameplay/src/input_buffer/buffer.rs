//! Tick-based action press buffering.

use std::collections::{BTreeMap, VecDeque};

use aetheria_math::Tick;

use super::tick_delta;
use serde::{Deserialize, Serialize};

/// Default inclusive forgiveness window (ticks) used by [`InputBuffer::new`].
pub const DEFAULT_INPUT_BUFFER_WINDOW_TICKS: u64 = 6;
/// Default maximum number of buffered presses retained by [`InputBuffer::new`].
pub const DEFAULT_MAX_BUFFERED_PRESSES: usize = 32;

/// Returns `true` when the inclusive `window_ticks` contains `press_tick`.
#[must_use]
fn within_window(window_ticks: u64, press_tick: Tick, current_tick: Tick) -> bool {
    tick_delta(current_tick, press_tick) <= window_ticks
}

/// Deterministic tick-based input buffer for "pressed slightly too early" actions.
///
/// A press recorded with [`buffer_action`](Self::buffer_action) remains valid
/// while `current_tick.saturating_sub(press_tick) <= window_ticks` (inclusive).
/// Multiple presses of the same action may be queued; [`consume`](Self::consume)
/// and [`peek`](Self::peek) prefer the most recent still-valid press.
///
/// Callers are expected to supply non-decreasing ticks. Tick arithmetic is
/// saturating, so out-of-order ticks or `u64::MAX` never panic or overflow.
/// Capacity is bounded by `max_entries` (clamped to at least `1`); when full,
/// the globally oldest press is evicted, breaking tick ties by the
/// lexicographically smallest action name.
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
pub struct InputBuffer {
    window_ticks: u64,
    max_entries: usize,
    entries: BTreeMap<String, VecDeque<Tick>>,
    len: usize,
}

impl InputBuffer {
    /// Creates an empty buffer with `window_ticks` forgiveness and
    /// [`DEFAULT_MAX_BUFFERED_PRESSES`] capacity.
    ///
    /// `window_ticks == 0` is valid and only allows same-tick consumption.
    #[must_use]
    pub fn new(window_ticks: u64) -> Self {
        Self::with_capacity(window_ticks, DEFAULT_MAX_BUFFERED_PRESSES)
    }

    /// Creates an empty buffer with an explicit total press capacity.
    ///
    /// `max_entries` is clamped to at least `1` so buffering never silently
    /// discards the press being recorded.
    #[must_use]
    pub fn with_capacity(window_ticks: u64, max_entries: usize) -> Self {
        Self {
            window_ticks,
            max_entries: max_entries.max(1),
            entries: BTreeMap::new(),
            len: 0,
        }
    }

    /// Returns the configured inclusive forgiveness window in ticks.
    #[must_use]
    pub const fn window_ticks(&self) -> u64 {
        self.window_ticks
    }

    /// Returns the effective maximum number of buffered presses.
    #[must_use]
    pub const fn max_entries(&self) -> usize {
        self.max_entries
    }

    /// Records a press of `action` at `tick`.
    ///
    /// Presses already expired relative to `tick` are pruned first so stale
    /// entries cannot evict live ones. Recording the same action twice at the
    /// same tick is a no-op. When capacity is reached, the oldest buffered
    /// press is evicted deterministically before inserting.
    pub fn buffer_action(&mut self, action: impl Into<String>, tick: Tick) {
        let action = action.into();
        self.prune(tick);

        if let Some(queue) = self.entries.get(&action)
            && queue.contains(&tick)
        {
            return;
        }

        while self.len >= self.max_entries {
            if !self.evict_oldest() {
                break;
            }
        }

        let queue = self.entries.entry(action).or_default();
        queue.push_back(tick);
        self.len += 1;
    }

    /// Returns the most recent still-valid press tick for `action`, if any.
    #[must_use]
    pub fn peek(&self, action: &str, current_tick: Tick) -> Option<Tick> {
        let queue = self.entries.get(action)?;
        queue
            .iter()
            .copied()
            .filter(|&press_tick| self.is_valid(press_tick, current_tick))
            .max()
    }

    /// Returns `true` when `action` has a press within the inclusive window.
    #[must_use]
    pub fn is_buffered(&self, action: &str, current_tick: Tick) -> bool {
        self.peek(action, current_tick).is_some()
    }

    /// Consumes the most recent still-valid press for `action`.
    ///
    /// Returns `true` and removes exactly one buffered press when found.
    /// Expired presses for `action` are discarded during the lookup. Other
    /// actions are left untouched.
    pub fn consume(&mut self, action: &str, current_tick: Tick) -> bool {
        let Some(queue) = self.entries.get_mut(action) else {
            return false;
        };

        let window_ticks = self.window_ticks;
        let before = queue.len();
        queue.retain(|&press_tick| within_window(window_ticks, press_tick, current_tick));
        self.len -= before - queue.len();

        let Some((latest_index, _)) = queue
            .iter()
            .enumerate()
            .filter(|&(_, &press_tick)| within_window(window_ticks, press_tick, current_tick))
            .max_by_key(|&(_, &press_tick)| press_tick)
        else {
            if queue.is_empty() {
                self.entries.remove(action);
            }
            return false;
        };

        queue.remove(latest_index);
        self.len -= 1;
        if queue.is_empty() {
            self.entries.remove(action);
        }
        true
    }

    /// Removes every press expired at `current_tick` across all actions.
    ///
    /// Returns the number of removed presses.
    pub fn prune(&mut self, current_tick: Tick) -> usize {
        let window_ticks = self.window_ticks;
        let mut removed = 0;
        self.entries.retain(|_, queue| {
            let before = queue.len();
            queue.retain(|&press_tick| within_window(window_ticks, press_tick, current_tick));
            removed += before - queue.len();
            !queue.is_empty()
        });
        self.len = self.len.saturating_sub(removed);
        removed
    }

    /// Removes all buffered presses for every action.
    pub fn clear(&mut self) {
        self.entries.clear();
        self.len = 0;
    }

    /// Returns the total number of stored presses (including not-yet-pruned
    /// expired entries).
    #[must_use]
    pub const fn len(&self) -> usize {
        self.len
    }

    /// Returns `true` when no press is stored for any action.
    #[must_use]
    pub const fn is_empty(&self) -> bool {
        self.len == 0
    }

    /// Returns the number of stored presses for a single action.
    #[must_use]
    pub fn len_for(&self, action: &str) -> usize {
        self.entries.get(action).map_or(0, VecDeque::len)
    }

    /// Returns `true` when `press_tick` is within the inclusive window.
    #[must_use]
    fn is_valid(&self, press_tick: Tick, current_tick: Tick) -> bool {
        within_window(self.window_ticks, press_tick, current_tick)
    }

    /// Evicts the globally oldest buffered press, ties broken by action name.
    fn evict_oldest(&mut self) -> bool {
        let mut victim: Option<(String, usize, Tick)> = None;
        for (action, queue) in &self.entries {
            for (index, &press_tick) in queue.iter().enumerate() {
                let replace = match &victim {
                    None => true,
                    // `BTreeMap` visits actions in sorted order, so keeping the
                    // first action on a tick tie is deterministic.
                    Some((_, _, oldest)) => press_tick < *oldest,
                };
                if replace {
                    victim = Some((action.clone(), index, press_tick));
                }
            }
        }
        let Some((action, index, _)) = victim else {
            return false;
        };
        let mut should_remove = false;
        if let Some(queue) = self.entries.get_mut(&action) {
            queue.remove(index);
            self.len = self.len.saturating_sub(1);
            should_remove = queue.is_empty();
        }
        if should_remove {
            self.entries.remove(&action);
        }
        true
    }
}

impl Default for InputBuffer {
    fn default() -> Self {
        Self::new(DEFAULT_INPUT_BUFFER_WINDOW_TICKS)
    }
}
