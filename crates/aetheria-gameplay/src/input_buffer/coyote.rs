//! Tick-based coyote-time tracking.

use aetheria_math::Tick;

use super::tick_delta;
use serde::{Deserialize, Serialize};

/// Default inclusive forgiveness window (ticks) used by [`CoyoteTimer::default`].
pub const DEFAULT_COYOTE_TIMER_TICKS: u64 = 6;

/// Deterministic tick-based coyote-time tracker.
///
/// While grounded, jumping is always available and every grounded update
/// refreshes the window. After leaving the ground, jumping remains available
/// for an inclusive `coyote_ticks` window:
/// `current_tick.saturating_sub(last_grounded_tick) <= coyote_ticks`.
/// A successful [`try_jump`](Self::try_jump) consumes the window until the
/// actor is grounded again.
#[derive(Copy, Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
pub struct CoyoteTimer {
    coyote_ticks: u64,
    grounded: bool,
    last_grounded_tick: Option<Tick>,
    jump_consumed: bool,
}

impl CoyoteTimer {
    /// Creates an airborne timer with `coyote_ticks` forgiveness and no
    /// remembered ground contact.
    #[must_use]
    pub const fn new(coyote_ticks: u64) -> Self {
        Self {
            coyote_ticks,
            grounded: false,
            last_grounded_tick: None,
            jump_consumed: false,
        }
    }

    /// Returns the configured inclusive coyote window in ticks.
    #[must_use]
    pub const fn coyote_ticks(&self) -> u64 {
        self.coyote_ticks
    }

    /// Returns whether the actor is currently grounded.
    #[must_use]
    pub const fn grounded(&self) -> bool {
        self.grounded
    }

    /// Records that the actor is grounded at `tick`, refreshing the window and
    /// re-arming jumping.
    pub fn on_grounded(&mut self, tick: Tick) {
        self.grounded = true;
        self.last_grounded_tick = Some(tick);
        self.jump_consumed = false;
    }

    /// Updates ground contact for `tick`.
    ///
    /// `true` behaves like [`on_grounded`](Self::on_grounded); `false` marks
    /// the actor airborne while retaining the last grounded tick for coyote
    /// calculations. Already-airborne updates leave the remembered tick alone.
    pub fn update_grounded(&mut self, grounded: bool, tick: Tick) {
        if grounded {
            self.on_grounded(tick);
        } else {
            self.grounded = false;
        }
    }

    /// Returns ticks elapsed since the last grounded update.
    ///
    /// Returns `None` when the actor has never been grounded. While grounded
    /// this is the age of the most recent grounded update.
    #[must_use]
    pub fn ticks_since_grounded(&self, current_tick: Tick) -> Option<u64> {
        self.last_grounded_tick
            .map(|grounded_tick| tick_delta(current_tick, grounded_tick))
    }

    /// Returns `true` while the coyote window is open (or grounded) and the
    /// jump has not been consumed.
    #[must_use]
    pub fn is_coyote_window_open(&self, current_tick: Tick) -> bool {
        if self.grounded {
            return !self.jump_consumed;
        }
        if self.jump_consumed {
            return false;
        }
        self.ticks_since_grounded(current_tick)
            .is_some_and(|elapsed| elapsed <= self.coyote_ticks)
    }

    /// Returns `true` when a jump may currently be performed.
    ///
    /// Equivalent to [`is_coyote_window_open`](Self::is_coyote_window_open).
    #[must_use]
    pub fn can_jump(&self, current_tick: Tick) -> bool {
        self.is_coyote_window_open(current_tick)
    }

    /// Consumes the jump opportunity if one is available.
    ///
    /// Returns `true` and marks the actor airborne with the coyote window
    /// consumed; subsequent calls return `false` until the next grounded
    /// update. Returns `false` without mutating state when no jump is allowed.
    pub fn try_jump(&mut self, current_tick: Tick) -> bool {
        if !self.can_jump(current_tick) {
            return false;
        }
        self.grounded = false;
        self.jump_consumed = true;
        true
    }

    /// Alias for [`try_jump`](Self::try_jump) that consumes the coyote window.
    pub fn consume(&mut self, current_tick: Tick) -> bool {
        self.try_jump(current_tick)
    }

    /// Closes the coyote window without reporting a jump (for example after a
    /// dash or knockback). Grounding again re-arms it.
    pub fn invalidate(&mut self) {
        self.grounded = false;
        self.jump_consumed = true;
    }

    /// Returns the timer to a fresh never-grounded state.
    pub fn reset(&mut self) {
        self.grounded = false;
        self.last_grounded_tick = None;
        self.jump_consumed = false;
    }
}

impl Default for CoyoteTimer {
    fn default() -> Self {
        Self::new(DEFAULT_COYOTE_TIMER_TICKS)
    }
}
