//! Exact fixed-point scalar types for gameplay stats, loot weights, and economy.

use core::fmt;

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use crate::float::{canonicalize_f32, canonicalize_f64};

/// Number of basis points per whole unit (`100 bp = 1.00`).
pub const BP_SCALE: i64 = 100;

/// Required sum of weights in a loot drop table (`10_000 bp = 100.00%`).
pub const LOOT_WEIGHT_TOTAL: i64 = 10_000;

/// Number of millicoins per whole coin (`1000 millicoin = 1.000`).
pub const MILLICOIN_SCALE: i64 = 1_000;

/// Fixed-point scalar in basis points (`100 bp = 1.00`).
///
/// Used for authoritative health, stamina, damage, and loot table weights where
/// floating-point rounding drift is unacceptable.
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
pub struct BasisPoints(pub i64);

impl BasisPoints {
    /// `0.00`.
    pub const ZERO: Self = Self(0);

    /// `1.00` (`100 bp`).
    pub const ONE: Self = Self(BP_SCALE);

    /// Wraps a raw basis-point integer value.
    #[inline]
    pub const fn new(raw: i64) -> Self {
        Self(raw)
    }

    /// Returns the raw basis-point value.
    #[inline]
    pub const fn raw(self) -> i64 {
        self.0
    }

    /// Converts a whole integer into basis points (`whole * 100`).
    #[inline]
    pub const fn from_whole(whole: i64) -> Option<Self> {
        match whole.checked_mul(BP_SCALE) {
            Some(v) => Some(Self(v)),
            None => None,
        }
    }

    /// Checked addition.
    #[inline]
    pub const fn checked_add(self, rhs: Self) -> Option<Self> {
        match self.0.checked_add(rhs.0) {
            Some(v) => Some(Self(v)),
            None => None,
        }
    }

    /// Checked subtraction.
    #[inline]
    pub const fn checked_sub(self, rhs: Self) -> Option<Self> {
        match self.0.checked_sub(rhs.0) {
            Some(v) => Some(Self(v)),
            None => None,
        }
    }

    /// Checked multiplication by an integer scalar.
    #[inline]
    pub const fn checked_mul_scalar(self, scalar: i64) -> Option<Self> {
        match self.0.checked_mul(scalar) {
            Some(v) => Some(Self(v)),
            None => None,
        }
    }

    /// Checked division by an integer scalar (truncating toward zero).
    #[inline]
    pub const fn checked_div_scalar(self, scalar: i64) -> Option<Self> {
        match self.0.checked_div(scalar) {
            Some(v) => Some(Self(v)),
            None => None,
        }
    }

    /// Checked multiplication by a rational ratio `numer / denom` using `i128`
    /// intermediates to avoid overflow before dividing.
    #[inline]
    pub const fn checked_mul_ratio(self, numer: i64, denom: i64) -> Option<Self> {
        if denom == 0 {
            return None;
        }
        let prod = (self.0 as i128) * (numer as i128);
        let Some(quot) = prod.checked_div(denom as i128) else {
            return None;
        };
        if quot < i64::MIN as i128 || quot > i64::MAX as i128 {
            return None;
        }
        Some(Self(quot as i64))
    }

    /// Checked negation.
    #[inline]
    pub const fn checked_neg(self) -> Option<Self> {
        match self.0.checked_neg() {
            Some(v) => Some(Self(v)),
            None => None,
        }
    }

    /// Checked absolute value.
    #[inline]
    pub const fn checked_abs(self) -> Option<Self> {
        match self.0.checked_abs() {
            Some(v) => Some(Self(v)),
            None => None,
        }
    }

    /// Saturating addition.
    #[inline]
    pub const fn saturating_add(self, rhs: Self) -> Self {
        Self(self.0.saturating_add(rhs.0))
    }

    /// Saturating subtraction.
    #[inline]
    pub const fn saturating_sub(self, rhs: Self) -> Self {
        Self(self.0.saturating_sub(rhs.0))
    }

    /// Saturating multiplication by an integer scalar.
    #[inline]
    pub const fn saturating_mul_scalar(self, scalar: i64) -> Self {
        Self(self.0.saturating_mul(scalar))
    }

    /// Saturating negation.
    #[inline]
    pub const fn saturating_neg(self) -> Self {
        Self(self.0.saturating_neg())
    }

    /// Saturating absolute value.
    #[inline]
    pub const fn saturating_abs(self) -> Self {
        Self(self.0.saturating_abs())
    }

    /// Clamps `self` to `[min, max]`.
    #[inline]
    pub const fn clamp(self, min: Self, max: Self) -> Self {
        if self.0 < min.0 {
            min
        } else if self.0 > max.0 {
            max
        } else {
            self
        }
    }

    /// Returns `true` if strictly negative.
    #[inline]
    pub const fn is_negative(self) -> bool {
        self.0 < 0
    }

    /// Returns `true` if zero.
    #[inline]
    pub const fn is_zero(self) -> bool {
        self.0 == 0
    }

    /// Returns `true` if strictly positive.
    #[inline]
    pub const fn is_positive(self) -> bool {
        self.0 > 0
    }

    /// Converts to a signed-zero-normalized `f32` for display/rendering only.
    #[inline]
    pub fn to_f32(self) -> f32 {
        canonicalize_f32(self.0 as f32 / BP_SCALE as f32)
    }

    /// Converts to a signed-zero-normalized `f64` for display/rendering only.
    #[inline]
    pub fn to_f64(self) -> f64 {
        canonicalize_f64(self.0 as f64 / BP_SCALE as f64)
    }
}

impl From<i64> for BasisPoints {
    #[inline]
    fn from(raw: i64) -> Self {
        Self(raw)
    }
}

impl From<BasisPoints> for i64 {
    #[inline]
    fn from(bp: BasisPoints) -> Self {
        bp.0
    }
}

impl fmt::Display for BasisPoints {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let sign = if self.0 < 0 { "-" } else { "" };
        let abs = self.0.unsigned_abs();
        let whole = abs / (BP_SCALE as u64);
        let frac = abs % (BP_SCALE as u64);
        write!(f, "{sign}{whole}.{frac:02}")
    }
}

/// Fixed-point currency scalar in millicoins (`1000 millicoin = 1.000 coin`).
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
pub struct Millicoin(pub i64);

impl Millicoin {
    /// `0.000`.
    pub const ZERO: Self = Self(0);

    /// `1.000` (`1000` millicoins).
    pub const ONE: Self = Self(MILLICOIN_SCALE);

    /// Wraps a raw millicoin integer value.
    #[inline]
    pub const fn new(raw: i64) -> Self {
        Self(raw)
    }

    /// Returns the raw millicoin value.
    #[inline]
    pub const fn raw(self) -> i64 {
        self.0
    }

    /// Converts a whole coin count into millicoins (`whole * 1000`).
    #[inline]
    pub const fn from_whole(whole: i64) -> Option<Self> {
        match whole.checked_mul(MILLICOIN_SCALE) {
            Some(v) => Some(Self(v)),
            None => None,
        }
    }

    /// Checked addition.
    #[inline]
    pub const fn checked_add(self, rhs: Self) -> Option<Self> {
        match self.0.checked_add(rhs.0) {
            Some(v) => Some(Self(v)),
            None => None,
        }
    }

    /// Checked subtraction.
    #[inline]
    pub const fn checked_sub(self, rhs: Self) -> Option<Self> {
        match self.0.checked_sub(rhs.0) {
            Some(v) => Some(Self(v)),
            None => None,
        }
    }

    /// Checked multiplication by an integer scalar.
    #[inline]
    pub const fn checked_mul_scalar(self, scalar: i64) -> Option<Self> {
        match self.0.checked_mul(scalar) {
            Some(v) => Some(Self(v)),
            None => None,
        }
    }

    /// Checked division by an integer scalar (truncating toward zero).
    #[inline]
    pub const fn checked_div_scalar(self, scalar: i64) -> Option<Self> {
        match self.0.checked_div(scalar) {
            Some(v) => Some(Self(v)),
            None => None,
        }
    }

    /// Checked negation.
    #[inline]
    pub const fn checked_neg(self) -> Option<Self> {
        match self.0.checked_neg() {
            Some(v) => Some(Self(v)),
            None => None,
        }
    }

    /// Saturating addition.
    #[inline]
    pub const fn saturating_add(self, rhs: Self) -> Self {
        Self(self.0.saturating_add(rhs.0))
    }

    /// Saturating subtraction.
    #[inline]
    pub const fn saturating_sub(self, rhs: Self) -> Self {
        Self(self.0.saturating_sub(rhs.0))
    }

    /// Saturating multiplication by an integer scalar.
    #[inline]
    pub const fn saturating_mul_scalar(self, scalar: i64) -> Self {
        Self(self.0.saturating_mul(scalar))
    }

    /// Saturating negation.
    #[inline]
    pub const fn saturating_neg(self) -> Self {
        Self(self.0.saturating_neg())
    }

    /// Clamps `self` to `[min, max]`.
    #[inline]
    pub const fn clamp(self, min: Self, max: Self) -> Self {
        if self.0 < min.0 {
            min
        } else if self.0 > max.0 {
            max
        } else {
            self
        }
    }

    /// Returns `true` if strictly negative.
    #[inline]
    pub const fn is_negative(self) -> bool {
        self.0 < 0
    }

    /// Returns `true` if zero.
    #[inline]
    pub const fn is_zero(self) -> bool {
        self.0 == 0
    }

    /// Returns `true` if strictly positive.
    #[inline]
    pub const fn is_positive(self) -> bool {
        self.0 > 0
    }

    /// Converts to a signed-zero-normalized `f64` for display/rendering only.
    #[inline]
    pub fn to_f64(self) -> f64 {
        canonicalize_f64(self.0 as f64 / MILLICOIN_SCALE as f64)
    }
}

impl From<i64> for Millicoin {
    #[inline]
    fn from(raw: i64) -> Self {
        Self(raw)
    }
}

impl From<Millicoin> for i64 {
    #[inline]
    fn from(mc: Millicoin) -> Self {
        mc.0
    }
}

impl fmt::Display for Millicoin {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let sign = if self.0 < 0 { "-" } else { "" };
        let abs = self.0.unsigned_abs();
        let whole = abs / (MILLICOIN_SCALE as u64);
        let frac = abs % (MILLICOIN_SCALE as u64);
        write!(f, "{sign}{whole}.{frac:03}")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn basis_points_constants_and_display() {
        assert_eq!(BP_SCALE, 100);
        assert_eq!(LOOT_WEIGHT_TOTAL, 10_000);
        assert_eq!(BasisPoints::ONE, BasisPoints(100));
        assert_eq!(BasisPoints::from_whole(12), Some(BasisPoints(1_200)));
        assert_eq!(format!("{}", BasisPoints(1_250)), "12.50");
        assert_eq!(format!("{}", BasisPoints(-50)), "-0.50");
        assert_eq!(format!("{}", BasisPoints::ZERO), "0.00");
        assert_eq!(
            format!("{}", BasisPoints(i64::MIN)),
            "-92233720368547758.08"
        );
    }

    #[test]
    fn basis_points_checked_and_saturating_ops() {
        let a = BasisPoints(1_000);
        let b = BasisPoints(250);
        assert_eq!(a.checked_add(b), Some(BasisPoints(1_250)));
        assert_eq!(a.checked_sub(b), Some(BasisPoints(750)));
        assert_eq!(a.checked_mul_scalar(3), Some(BasisPoints(3_000)));
        assert_eq!(a.checked_div_scalar(4), Some(BasisPoints(250)));
        assert_eq!(a.checked_div_scalar(0), None);
        assert_eq!(a.checked_neg(), Some(BasisPoints(-1_000)));
        assert_eq!(BasisPoints(-1_000).checked_abs(), Some(BasisPoints(1_000)));
        assert_eq!(BasisPoints(i64::MIN).checked_neg(), None);
        assert_eq!(BasisPoints(i64::MIN).checked_abs(), None);
        assert_eq!(BasisPoints(i64::MAX).checked_add(BasisPoints(1)), None);
        assert_eq!(BasisPoints(i64::MIN).checked_sub(BasisPoints(1)), None);
        assert_eq!(BasisPoints::from_whole(i64::MAX), None);

        assert_eq!(
            BasisPoints(i64::MAX).saturating_add(BasisPoints(10)),
            BasisPoints(i64::MAX)
        );
        assert_eq!(
            BasisPoints(i64::MIN).saturating_sub(BasisPoints(10)),
            BasisPoints(i64::MIN)
        );
        assert_eq!(
            BasisPoints(i64::MAX).saturating_mul_scalar(2),
            BasisPoints(i64::MAX)
        );
        assert_eq!(
            BasisPoints(i64::MIN).saturating_neg(),
            BasisPoints(i64::MAX)
        );
        assert_eq!(
            BasisPoints(i64::MIN).saturating_abs(),
            BasisPoints(i64::MAX)
        );

        // Ratio multiplication uses i128 intermediate without overflowing i64
        assert_eq!(
            BasisPoints(i64::MAX / 2).checked_mul_ratio(2, 2),
            Some(BasisPoints(i64::MAX / 2))
        );
        assert_eq!(BasisPoints(1_000).checked_mul_ratio(1, 0), None);
        assert_eq!(BasisPoints(i64::MAX).checked_mul_ratio(2, 1), None);

        assert_eq!(
            BasisPoints(-5).clamp(BasisPoints::ZERO, BasisPoints(100)),
            BasisPoints::ZERO
        );
        assert_eq!(
            BasisPoints(150).clamp(BasisPoints::ZERO, BasisPoints(100)),
            BasisPoints(100)
        );
    }

    #[test]
    fn millicoin_checked_saturating_and_display() {
        assert_eq!(Millicoin::ONE, Millicoin(1_000));
        assert_eq!(Millicoin::from_whole(5), Some(Millicoin(5_000)));
        assert_eq!(format!("{}", Millicoin(1_234)), "1.234");
        assert_eq!(format!("{}", Millicoin(-5)), "-0.005");
        assert_eq!(format!("{}", Millicoin::ZERO), "0.000");

        let c = Millicoin(2_500);
        assert_eq!(c.checked_add(Millicoin(500)), Some(Millicoin(3_000)));
        assert_eq!(c.checked_sub(Millicoin(3_000)), Some(Millicoin(-500)));
        assert_eq!(c.checked_mul_scalar(2), Some(Millicoin(5_000)));
        assert_eq!(c.checked_div_scalar(0), None);
        assert_eq!(Millicoin(i64::MAX).checked_add(Millicoin(1)), None);
        assert_eq!(
            Millicoin(i64::MAX).saturating_add(Millicoin(1)),
            Millicoin(i64::MAX)
        );
        assert_eq!(
            Millicoin(i64::MIN).saturating_sub(Millicoin(1)),
            Millicoin(i64::MIN)
        );
        assert_eq!(Millicoin(i64::MIN).checked_neg(), None);
        assert_eq!(Millicoin(i64::MIN).saturating_neg(), Millicoin(i64::MAX));
    }

    #[test]
    fn fixed_point_postcard_round_trip() {
        let bp = BasisPoints(9_876);
        let bytes = postcard::to_allocvec(&bp).expect("serialize BasisPoints");
        let bp2: BasisPoints = postcard::from_bytes(&bytes).expect("deserialize BasisPoints");
        assert_eq!(bp, bp2);

        let mc = Millicoin(-42_001);
        let bytes = postcard::to_allocvec(&mc).expect("serialize Millicoin");
        let mc2: Millicoin = postcard::from_bytes(&bytes).expect("deserialize Millicoin");
        assert_eq!(mc, mc2);
    }

    #[test]
    fn fixed_point_to_float_normalizes_zero() {
        assert_eq!(BasisPoints::ZERO.to_f32().to_bits(), 0.0_f32.to_bits());
        assert_eq!(BasisPoints::ZERO.to_f64().to_bits(), 0.0_f64.to_bits());
        assert_eq!(Millicoin::ZERO.to_f64().to_bits(), 0.0_f64.to_bits());
    }
}
