//! Pure safe Rust deterministic DSP building blocks for presentation-only audio mixing.
//!
//! Uses `aetheria_math` (`libm`-backed) transcendentals and canonicalized floats so output
//! buffers are reproducible across native and `wasm32-unknown-unknown` targets with zero
//! `unsafe` code.

use aetheria_math::canonicalize_f32;

mod chain;
mod delay;
mod eq;
mod filters;
mod reverb;
#[cfg(test)]
mod tests;

pub use chain::{AudioEffectChain, AudioEffectStage};
pub use delay::DelayLine;
pub use eq::{EqBand, EqBandKind, ParametricEq};
pub use filters::{BiquadFilter, BiquadFilterKind, StereoBiquadFilter};
pub use reverb::{SchroederReverb, SidechainDucker, soft_limit};

pub(super) const MIN_SAMPLE_RATE_HZ: f32 = 1_000.0;
pub(super) const DENORMAL_FLOOR: f32 = 1.0e-24;

#[inline]
pub(super) fn sanitize_sample_rate(sample_rate: f32) -> f32 {
    if sample_rate.is_finite() {
        canonicalize_f32(sample_rate.max(MIN_SAMPLE_RATE_HZ))
    } else {
        44_100.0
    }
}

#[inline]
pub(super) fn flush_denormal(value: f32) -> f32 {
    if !value.is_finite() || value.abs() < DENORMAL_FLOOR {
        0.0
    } else {
        canonicalize_f32(value)
    }
}
