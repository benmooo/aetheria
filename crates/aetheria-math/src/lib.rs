//! Deterministic math, tick clock, fixed-point scalars, canonical `libm` wrappers,
//! hierarchical `ChaCha8Rng` streams, and `BLAKE3` state hashing.

pub mod fixed;
pub mod float;
pub mod hash;
pub mod rng;
pub mod time;

pub use fixed::{BP_SCALE, BasisPoints, LOOT_WEIGHT_TOTAL, MILLICOIN_SCALE, Millicoin};
pub use float::{
    Vec2, acos_f32, acos_f64, asin_f32, asin_f64, atan_f32, atan_f64, atan2_f32, atan2_f64,
    canonicalize_f32, canonicalize_f64, cos_f32, cos_f64, exp_f32, exp_f64, hypot_f32, hypot_f64,
    ln_f32, ln_f64, log2_f32, log2_f64, log10_f32, log10_f64, powf_f32, powf_f64, sin_f32, sin_f64,
    tan_f32, tan_f64,
};
pub use hash::{StateHash, StateHashParseError, StateHasher};
pub use rng::{RNG_DOMAIN_TAG, RngStream, RngSubsystem, SCRIPT_STREAM_BASE};
pub use time::{DT_SECS, TICK_HZ, Tick};

/// Returns this crate's canonical workspace name.
pub const fn crate_name() -> &'static str {
    "aetheria-math"
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn crate_metadata_matches_workspace() {
        assert_eq!(TICK_HZ, 60);
        assert_eq!(crate_name(), "aetheria-math");
    }
}
