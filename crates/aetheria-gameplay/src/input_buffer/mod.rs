//! Deterministic tick-based responsive-input helpers: action press buffering,
//! coyote-time tracking, and tap/hold/double-tap/chord gesture recognition.
//!
//! All state transitions are pure functions of the supplied [`aetheria_math::Tick`]
//! values and ordered collections (`BTreeMap`/`BTreeSet`/`VecDeque`), so replays
//! and snapshot/restore produce identical results across native and `wasm32` targets.

use aetheria_math::Tick;

mod buffer;
mod coyote;
mod gesture;

/// Returns `current_tick - earlier_tick` in ticks, saturating at zero.
#[must_use]
pub(crate) fn tick_delta(current_tick: Tick, earlier_tick: Tick) -> u64 {
    current_tick.as_u64().saturating_sub(earlier_tick.as_u64())
}

pub use buffer::{DEFAULT_INPUT_BUFFER_WINDOW_TICKS, DEFAULT_MAX_BUFFERED_PRESSES, InputBuffer};
pub use coyote::{CoyoteTimer, DEFAULT_COYOTE_TIMER_TICKS};
pub use gesture::{
    ActionGesture, ActionGestureConfig, ActionGestureEvent, ActionGestureKind,
    DEFAULT_CHORD_WINDOW_TICKS, DEFAULT_DOUBLE_TAP_WINDOW_TICKS, DEFAULT_HOLD_TICKS,
    DEFAULT_TAP_MAX_TICKS,
};
