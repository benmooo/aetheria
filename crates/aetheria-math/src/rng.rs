//! Hierarchical deterministic PRNG streams seeded via `BLAKE3` + `ChaCha8Rng`.

use core::ops::Range;

use rand_chacha::ChaCha8Rng;
use rand_core::{RngCore, SeedableRng};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use crate::fixed::BasisPoints;
use crate::time::Tick;

/// Domain-separation tag for RNG stream seed derivation (ADR-0002 §2).
pub const RNG_DOMAIN_TAG: &[u8; 15] = b"aetheria:rng:v1";

/// Base subsystem ID offset for Tier-2 script streams (`0x1000 + stream`).
pub const SCRIPT_STREAM_BASE: u32 = 0x1000;

/// Canonical subsystem identifiers providing domain-separated RNG streams.
#[derive(
    Copy, Clone, Debug, Eq, PartialEq, Ord, PartialOrd, Hash, Serialize, Deserialize, JsonSchema,
)]
pub enum RngSubsystem {
    /// Procedural room and prop generation (`1`).
    LevelGen,
    /// Drop table rolls (`2`).
    Loot,
    /// Enemy decision and patrol jitter (`3`).
    Ai,
    /// Crit, spread, and proc rolls (`4`).
    Combat,
    /// Tier-2 Wasm guest stream (`0x1000 + stream`).
    Script(u32),
    /// Non-authoritative cue hints (`99`).
    Cosmetic,
}

impl RngSubsystem {
    /// Returns the canonical wire/hash `u32` identifier for this subsystem.
    #[inline]
    pub const fn id(self) -> u32 {
        match self {
            Self::LevelGen => 1,
            Self::Loot => 2,
            Self::Ai => 3,
            Self::Combat => 4,
            Self::Script(stream) => SCRIPT_STREAM_BASE.wrapping_add(stream),
            Self::Cosmetic => 99,
        }
    }
}

/// Deterministic `ChaCha8Rng` stream bound to `(world_seed, subsystem, tick)`.
///
/// Seed formula:
/// `BLAKE3(b"aetheria:rng:v1" || world_seed_le || subsystem_id_le || tick_le)`
#[derive(Clone, Debug)]
pub struct RngStream {
    inner: ChaCha8Rng,
    world_seed: u64,
    subsystem: RngSubsystem,
    tick: Tick,
    draws: u64,
}

impl RngStream {
    /// Derives the 32-byte `BLAKE3` seed for `(world_seed, subsystem, tick)`.
    pub fn derive_seed(world_seed: u64, subsystem: RngSubsystem, tick: Tick) -> [u8; 32] {
        let mut hasher = blake3::Hasher::new();
        hasher.update(RNG_DOMAIN_TAG);
        hasher.update(&world_seed.to_le_bytes());
        hasher.update(&subsystem.id().to_le_bytes());
        hasher.update(&tick.as_u64().to_le_bytes());
        *hasher.finalize().as_bytes()
    }

    /// Creates a new deterministic stream for `(world_seed, subsystem, tick)`.
    pub fn new(world_seed: u64, subsystem: RngSubsystem, tick: Tick) -> Self {
        let seed = Self::derive_seed(world_seed, subsystem, tick);
        Self {
            inner: ChaCha8Rng::from_seed(seed),
            world_seed,
            subsystem,
            tick,
            draws: 0,
        }
    }

    /// Returns the world seed bound to this stream.
    #[inline]
    pub const fn world_seed(&self) -> u64 {
        self.world_seed
    }

    /// Returns the subsystem bound to this stream.
    #[inline]
    pub const fn subsystem(&self) -> RngSubsystem {
        self.subsystem
    }

    /// Returns the tick bound to this stream.
    #[inline]
    pub const fn tick(&self) -> Tick {
        self.tick
    }

    /// Returns the number of primitive draws consumed from this stream.
    #[inline]
    pub const fn draws(&self) -> u64 {
        self.draws
    }

    /// Returns the underlying `ChaCha8Rng` word position for exact rewind/checkpointing.
    #[inline]
    pub fn word_pos(&self) -> u128 {
        self.inner.get_word_pos()
    }

    /// Seeks the underlying `ChaCha8Rng` to a previously recorded word position.
    #[inline]
    pub fn set_word_pos(&mut self, pos: u128) {
        self.inner.set_word_pos(pos);
    }

    /// Draws the next uniformly distributed `u32`.
    #[inline]
    pub fn next_u32(&mut self) -> u32 {
        self.draws = self.draws.saturating_add(1);
        self.inner.next_u32()
    }

    /// Draws the next uniformly distributed `u64`.
    #[inline]
    pub fn next_u64(&mut self) -> u64 {
        self.draws = self.draws.saturating_add(1);
        self.inner.next_u64()
    }

    /// Draws a uniformly distributed `u32` in the half-open range `range.start..range.end`
    /// using unbiased rejection sampling.
    ///
    /// # Panics
    /// Panics if `range.start >= range.end`.
    pub fn gen_range_u32(&mut self, range: Range<u32>) -> u32 {
        assert!(
            range.start < range.end,
            "invalid empty range {}..{}",
            range.start,
            range.end
        );
        let span = range.end - range.start;
        let threshold = span.wrapping_neg() % span;
        loop {
            let value = self.next_u32();
            if value >= threshold {
                return range.start + (value % span);
            }
        }
    }

    /// Draws a uniformly distributed `i64` in the half-open range `range.start..range.end`
    /// using unbiased rejection sampling.
    ///
    /// # Panics
    /// Panics if `range.start >= range.end`.
    pub fn gen_range_i64(&mut self, range: Range<i64>) -> i64 {
        assert!(
            range.start < range.end,
            "invalid empty range {}..{}",
            range.start,
            range.end
        );
        let span = range.end.wrapping_sub(range.start) as u64;
        let threshold = span.wrapping_neg() % span;
        loop {
            let value = self.next_u64();
            if value >= threshold {
                return range.start.wrapping_add((value % span) as i64);
            }
        }
    }

    /// Draws uniformly distributed basis points in `0..max_exclusive`.
    ///
    /// For standard loot tables, pass `BasisPoints(LOOT_WEIGHT_TOTAL)`.
    ///
    /// # Panics
    /// Panics if `max_exclusive.raw() <= 0`.
    pub fn gen_basis_points(&mut self, max_exclusive: BasisPoints) -> BasisPoints {
        let upper = max_exclusive.raw();
        assert!(
            upper > 0,
            "max_exclusive basis points must be positive, got {upper}"
        );
        BasisPoints::new(self.gen_range_i64(0..upper))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::fixed::LOOT_WEIGHT_TOTAL;

    #[test]
    fn subsystem_ids_match_adr_0002() {
        assert_eq!(RngSubsystem::LevelGen.id(), 1);
        assert_eq!(RngSubsystem::Loot.id(), 2);
        assert_eq!(RngSubsystem::Ai.id(), 3);
        assert_eq!(RngSubsystem::Combat.id(), 4);
        assert_eq!(RngSubsystem::Script(0).id(), 0x1000);
        assert_eq!(RngSubsystem::Script(7).id(), 0x1007);
        assert_eq!(RngSubsystem::Cosmetic.id(), 99);
    }

    #[test]
    fn seed_derivation_matches_domain_formula() {
        let seed = 0xAE74_E21A_0000_0001_u64;
        let tick = Tick::new(42);
        let mut expected_hasher = blake3::Hasher::new();
        expected_hasher.update(b"aetheria:rng:v1");
        expected_hasher.update(&seed.to_le_bytes());
        expected_hasher.update(&4u32.to_le_bytes());
        expected_hasher.update(&42u64.to_le_bytes());
        assert_eq!(
            RngStream::derive_seed(seed, RngSubsystem::Combat, tick),
            *expected_hasher.finalize().as_bytes()
        );
    }

    #[test]
    fn streams_are_reproducible_and_independent() {
        let seed = 123_456;
        let tick = Tick::new(10);

        let mut a1 = RngStream::new(seed, RngSubsystem::Combat, tick);
        let mut a2 = RngStream::new(seed, RngSubsystem::Combat, tick);
        let seq1: Vec<u64> = (0..16).map(|_| a1.next_u64()).collect();
        let seq2: Vec<u64> = (0..16).map(|_| a2.next_u64()).collect();
        assert_eq!(seq1, seq2);
        assert_eq!(a1.draws(), 16);

        // Different subsystem -> independent stream
        let mut loot = RngStream::new(seed, RngSubsystem::Loot, tick);
        let loot_seq: Vec<u64> = (0..16).map(|_| loot.next_u64()).collect();
        assert_ne!(seq1, loot_seq);

        // Different tick -> independent stream
        let mut next_tick = RngStream::new(seed, RngSubsystem::Combat, tick.next());
        let next_tick_seq: Vec<u64> = (0..16).map(|_| next_tick.next_u64()).collect();
        assert_ne!(seq1, next_tick_seq);

        // Different script stream index -> independent stream
        let mut s0 = RngStream::new(seed, RngSubsystem::Script(0), tick);
        let mut s1 = RngStream::new(seed, RngSubsystem::Script(1), tick);
        assert_ne!(s0.next_u64(), s1.next_u64());
    }

    #[test]
    fn word_pos_rewind_reproduces_suffix() {
        let mut stream = RngStream::new(77, RngSubsystem::Ai, Tick::new(5));
        let _ = stream.next_u32();
        let _ = stream.next_u32();
        let saved_pos = stream.word_pos();
        let first_pass: Vec<u32> = (0..8).map(|_| stream.next_u32()).collect();

        stream.set_word_pos(saved_pos);
        let second_pass: Vec<u32> = (0..8).map(|_| stream.next_u32()).collect();
        assert_eq!(first_pass, second_pass);
    }

    #[test]
    fn bounded_ranges_and_basis_points_stay_in_bounds() {
        let mut stream = RngStream::new(999, RngSubsystem::Loot, Tick::new(1));
        for _ in 0..500 {
            let u = stream.gen_range_u32(10..20);
            assert!((10..20).contains(&u));

            let i = stream.gen_range_i64(-50..50);
            assert!((-50..50).contains(&i));

            let bp = stream.gen_basis_points(BasisPoints(LOOT_WEIGHT_TOTAL));
            assert!(bp.raw() >= 0 && bp.raw() < LOOT_WEIGHT_TOTAL);
        }

        // Full i64 span works without overflow
        let _ = stream.gen_range_i64(i64::MIN..i64::MAX);
    }

    #[test]
    fn subsystem_postcard_round_trip() {
        for sub in [
            RngSubsystem::LevelGen,
            RngSubsystem::Loot,
            RngSubsystem::Ai,
            RngSubsystem::Combat,
            RngSubsystem::Script(42),
            RngSubsystem::Cosmetic,
        ] {
            let bytes = postcard::to_allocvec(&sub).expect("serialize RngSubsystem");
            let decoded: RngSubsystem =
                postcard::from_bytes(&bytes).expect("deserialize RngSubsystem");
            assert_eq!(sub, decoded);
        }
    }

    #[test]
    #[should_panic(expected = "invalid empty range")]
    fn gen_range_u32_panics_on_empty_range() {
        let mut stream = RngStream::new(1, RngSubsystem::Combat, Tick::ZERO);
        let _ = stream.gen_range_u32(5..5);
    }

    #[test]
    #[should_panic(expected = "must be positive")]
    fn gen_basis_points_panics_on_non_positive_bound() {
        let mut stream = RngStream::new(1, RngSubsystem::Loot, Tick::ZERO);
        let _ = stream.gen_basis_points(BasisPoints::ZERO);
    }
}
