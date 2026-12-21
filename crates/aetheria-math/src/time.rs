//! Fixed-rate discrete simulation clock types.

use core::fmt;

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

/// Fixed logical simulation tick rate (Hz).
pub const TICK_HZ: u32 = 60;

/// Logical fixed timestep in seconds corresponding to [`TICK_HZ`].
pub const DT_SECS: f32 = 1.0 / TICK_HZ as f32;

/// Monotonic discrete simulation tick counter.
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
pub struct Tick(pub u64);

impl Tick {
    /// Initial tick (`0`).
    pub const ZERO: Self = Self(0);

    /// Wraps a raw tick index.
    #[inline]
    pub const fn new(value: u64) -> Self {
        Self(value)
    }

    /// Returns the raw `u64` tick index.
    #[inline]
    pub const fn as_u64(self) -> u64 {
        self.0
    }

    /// Returns the next tick, saturating at `u64::MAX`.
    #[inline]
    pub const fn next(self) -> Self {
        Self(self.0.saturating_add(1))
    }

    /// Checked addition of `delta` ticks.
    #[inline]
    pub const fn checked_add(self, delta: u64) -> Option<Self> {
        match self.0.checked_add(delta) {
            Some(v) => Some(Self(v)),
            None => None,
        }
    }

    /// Checked subtraction of `delta` ticks.
    #[inline]
    pub const fn checked_sub(self, delta: u64) -> Option<Self> {
        match self.0.checked_sub(delta) {
            Some(v) => Some(Self(v)),
            None => None,
        }
    }

    /// Saturating addition of `delta` ticks.
    #[inline]
    pub const fn saturating_add(self, delta: u64) -> Self {
        Self(self.0.saturating_add(delta))
    }

    /// Saturating subtraction of `delta` ticks.
    #[inline]
    pub const fn saturating_sub(self, delta: u64) -> Self {
        Self(self.0.saturating_sub(delta))
    }
}

impl From<u64> for Tick {
    #[inline]
    fn from(value: u64) -> Self {
        Self(value)
    }
}

impl From<Tick> for u64 {
    #[inline]
    fn from(tick: Tick) -> Self {
        tick.0
    }
}

impl fmt::Display for Tick {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}", self.0)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn constants_match_60_hz() {
        assert_eq!(TICK_HZ, 60);
        assert_eq!(DT_SECS, 1.0 / 60.0);
        assert!(DT_SECS.is_finite());
    }

    #[test]
    fn tick_arithmetic_checked_and_saturating() {
        let t = Tick::new(10);
        assert_eq!(t.next(), Tick(11));
        assert_eq!(t.checked_add(5), Some(Tick(15)));
        assert_eq!(t.checked_sub(10), Some(Tick::ZERO));
        assert_eq!(t.checked_sub(11), None);
        assert_eq!(Tick(u64::MAX).checked_add(1), None);
        assert_eq!(Tick(u64::MAX).next(), Tick(u64::MAX));
        assert_eq!(Tick(u64::MAX).saturating_add(5), Tick(u64::MAX));
        assert_eq!(Tick(3).saturating_sub(5), Tick::ZERO);
        assert_eq!(format!("{t}"), "10");
        assert_eq!(u64::from(t), 10);
        assert_eq!(Tick::from(10), t);
    }

    #[test]
    fn tick_postcard_round_trip() {
        let original = Tick::new(12_345);
        let bytes = postcard::to_allocvec(&original).expect("serialize Tick");
        let decoded: Tick = postcard::from_bytes(&bytes).expect("deserialize Tick");
        assert_eq!(original, decoded);
    }
}
