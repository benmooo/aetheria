//! Signed-zero float normalization, canonical pure-Rust `libm` wrappers, and 2D vectors.

use core::ops::{Add, AddAssign, Div, DivAssign, Mul, MulAssign, Neg, Sub, SubAssign};

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

/// Normalizes `-0.0_f32` to `+0.0_f32` so equal zeros produce identical IEEE 754 bits.
#[inline]
pub fn canonicalize_f32(x: f32) -> f32 {
    if x == 0.0 { 0.0 } else { x }
}

/// Normalizes `-0.0_f64` to `+0.0_f64` so equal zeros produce identical IEEE 754 bits.
#[inline]
pub fn canonicalize_f64(x: f64) -> f64 {
    if x == 0.0 { 0.0 } else { x }
}

// ---------------------------------------------------------------------------
// Canonical pure-Rust `libm` wrappers (f32)
// ---------------------------------------------------------------------------

/// Deterministic sine via `libm::sinf`, with signed-zero normalization.
#[inline]
pub fn sin_f32(x: f32) -> f32 {
    canonicalize_f32(libm::sinf(x))
}

/// Deterministic cosine via `libm::cosf`, with signed-zero normalization.
#[inline]
pub fn cos_f32(x: f32) -> f32 {
    canonicalize_f32(libm::cosf(x))
}

/// Deterministic tangent via `libm::tanf`, with signed-zero normalization.
#[inline]
pub fn tan_f32(x: f32) -> f32 {
    canonicalize_f32(libm::tanf(x))
}

/// Deterministic arcsine via `libm::asinf`, with signed-zero normalization.
#[inline]
pub fn asin_f32(x: f32) -> f32 {
    canonicalize_f32(libm::asinf(x))
}

/// Deterministic arccosine via `libm::acosf`, with signed-zero normalization.
#[inline]
pub fn acos_f32(x: f32) -> f32 {
    canonicalize_f32(libm::acosf(x))
}

/// Deterministic arctangent via `libm::atanf`, with signed-zero normalization.
#[inline]
pub fn atan_f32(x: f32) -> f32 {
    canonicalize_f32(libm::atanf(x))
}

/// Deterministic four-quadrant arctangent via `libm::atan2f`, with signed-zero normalization.
#[inline]
pub fn atan2_f32(y: f32, x: f32) -> f32 {
    canonicalize_f32(libm::atan2f(y, x))
}

/// Deterministic exponential `e^x` via `libm::expf`, with signed-zero normalization.
#[inline]
pub fn exp_f32(x: f32) -> f32 {
    canonicalize_f32(libm::expf(x))
}

/// Deterministic natural logarithm via `libm::logf`, with signed-zero normalization.
#[inline]
pub fn ln_f32(x: f32) -> f32 {
    canonicalize_f32(libm::logf(x))
}

/// Deterministic base-2 logarithm via `libm::log2f`, with signed-zero normalization.
#[inline]
pub fn log2_f32(x: f32) -> f32 {
    canonicalize_f32(libm::log2f(x))
}

/// Deterministic base-10 logarithm via `libm::log10f`, with signed-zero normalization.
#[inline]
pub fn log10_f32(x: f32) -> f32 {
    canonicalize_f32(libm::log10f(x))
}

/// Deterministic floating-point power `x^y` via `libm::powf`, with signed-zero normalization.
#[inline]
pub fn powf_f32(x: f32, y: f32) -> f32 {
    canonicalize_f32(libm::powf(x, y))
}

/// Deterministic hypotenuse `sqrt(x^2 + y^2)` via `libm::hypotf`, with signed-zero normalization.
#[inline]
pub fn hypot_f32(x: f32, y: f32) -> f32 {
    canonicalize_f32(libm::hypotf(x, y))
}

// ---------------------------------------------------------------------------
// Canonical pure-Rust `libm` wrappers (f64)
// ---------------------------------------------------------------------------

/// Deterministic sine via `libm::sin`, with signed-zero normalization.
#[inline]
pub fn sin_f64(x: f64) -> f64 {
    canonicalize_f64(libm::sin(x))
}

/// Deterministic cosine via `libm::cos`, with signed-zero normalization.
#[inline]
pub fn cos_f64(x: f64) -> f64 {
    canonicalize_f64(libm::cos(x))
}

/// Deterministic tangent via `libm::tan`, with signed-zero normalization.
#[inline]
pub fn tan_f64(x: f64) -> f64 {
    canonicalize_f64(libm::tan(x))
}

/// Deterministic arcsine via `libm::asin`, with signed-zero normalization.
#[inline]
pub fn asin_f64(x: f64) -> f64 {
    canonicalize_f64(libm::asin(x))
}

/// Deterministic arccosine via `libm::acos`, with signed-zero normalization.
#[inline]
pub fn acos_f64(x: f64) -> f64 {
    canonicalize_f64(libm::acos(x))
}

/// Deterministic arctangent via `libm::atan`, with signed-zero normalization.
#[inline]
pub fn atan_f64(x: f64) -> f64 {
    canonicalize_f64(libm::atan(x))
}

/// Deterministic four-quadrant arctangent via `libm::atan2`, with signed-zero normalization.
#[inline]
pub fn atan2_f64(y: f64, x: f64) -> f64 {
    canonicalize_f64(libm::atan2(y, x))
}

/// Deterministic exponential `e^x` via `libm::exp`, with signed-zero normalization.
#[inline]
pub fn exp_f64(x: f64) -> f64 {
    canonicalize_f64(libm::exp(x))
}

/// Deterministic natural logarithm via `libm::log`, with signed-zero normalization.
#[inline]
pub fn ln_f64(x: f64) -> f64 {
    canonicalize_f64(libm::log(x))
}

/// Deterministic base-2 logarithm via `libm::log2`, with signed-zero normalization.
#[inline]
pub fn log2_f64(x: f64) -> f64 {
    canonicalize_f64(libm::log2(x))
}

/// Deterministic base-10 logarithm via `libm::log10`, with signed-zero normalization.
#[inline]
pub fn log10_f64(x: f64) -> f64 {
    canonicalize_f64(libm::log10(x))
}

/// Deterministic floating-point power `x^y` via `libm::pow`, with signed-zero normalization.
#[inline]
pub fn powf_f64(x: f64, y: f64) -> f64 {
    canonicalize_f64(libm::pow(x, y))
}

/// Deterministic hypotenuse `sqrt(x^2 + y^2)` via `libm::hypot`, with signed-zero normalization.
#[inline]
pub fn hypot_f64(x: f64, y: f64) -> f64 {
    canonicalize_f64(libm::hypot(x, y))
}

// ---------------------------------------------------------------------------
// Deterministic 2D Vector
// ---------------------------------------------------------------------------

/// 2D vector in Y-down world coordinates (`+X` East, `+Y` South).
#[derive(Copy, Clone, Debug, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct Vec2 {
    /// Horizontal component.
    pub x: f32,
    /// Vertical component.
    pub y: f32,
}

impl Vec2 {
    /// Zero vector `(0.0, 0.0)`.
    pub const ZERO: Self = Self { x: 0.0, y: 0.0 };

    /// Unit vector `(1.0, 1.0)`.
    pub const ONE: Self = Self { x: 1.0, y: 1.0 };

    /// Positive X basis vector `(1.0, 0.0)`.
    pub const X: Self = Self { x: 1.0, y: 0.0 };

    /// Positive Y basis vector `(0.0, 1.0)`.
    pub const Y: Self = Self { x: 0.0, y: 1.0 };

    /// Constructs a new vector.
    #[inline]
    pub const fn new(x: f32, y: f32) -> Self {
        Self { x, y }
    }

    /// Constructs a vector with both components set to `v`.
    #[inline]
    pub const fn splat(v: f32) -> Self {
        Self { x: v, y: v }
    }

    /// Returns `true` if both components are finite (`!NaN && !Inf`).
    #[inline]
    pub fn is_finite(self) -> bool {
        self.x.is_finite() && self.y.is_finite()
    }

    /// Returns a copy with `-0.0` components normalized to `+0.0`.
    #[inline]
    pub fn canonicalized(self) -> Self {
        Self {
            x: canonicalize_f32(self.x),
            y: canonicalize_f32(self.y),
        }
    }

    /// Dot product `self.x * rhs.x + self.y * rhs.y`.
    #[inline]
    pub fn dot(self, rhs: Self) -> f32 {
        canonicalize_f32(self.x * rhs.x + self.y * rhs.y)
    }

    /// 2D scalar cross product `self.x * rhs.y - self.y * rhs.x`.
    #[inline]
    pub fn cross(self, rhs: Self) -> f32 {
        canonicalize_f32(self.x * rhs.y - self.y * rhs.x)
    }

    /// Squared Euclidean length.
    #[inline]
    pub fn length_sq(self) -> f32 {
        self.dot(self)
    }

    /// Euclidean length computed deterministically via [`hypot_f32`].
    #[inline]
    pub fn length(self) -> f32 {
        hypot_f32(self.x, self.y)
    }

    /// Squared Euclidean distance between `self` and `rhs`.
    #[inline]
    pub fn distance_sq(self, rhs: Self) -> f32 {
        (self - rhs).length_sq()
    }

    /// Euclidean distance between `self` and `rhs` computed via [`hypot_f32`].
    #[inline]
    pub fn distance(self, rhs: Self) -> f32 {
        (self - rhs).length()
    }

    /// Attempts to normalize `self` to unit length, returning `None` if zero or non-finite.
    #[inline]
    pub fn try_normalize(self) -> Option<Self> {
        let len = self.length();
        if !len.is_finite() || len == 0.0 {
            return None;
        }
        let inv = 1.0 / len;
        let out = Self {
            x: canonicalize_f32(self.x * inv),
            y: canonicalize_f32(self.y * inv),
        };
        if out.is_finite() { Some(out) } else { None }
    }

    /// Normalizes `self` to unit length, returning [`Vec2::ZERO`] if zero or non-finite.
    #[inline]
    pub fn normalize(self) -> Self {
        self.try_normalize().unwrap_or(Self::ZERO)
    }

    /// Linearly interpolates between `self` and `rhs` by factor `t`.
    #[inline]
    pub fn lerp(self, rhs: Self, t: f32) -> Self {
        Self {
            x: canonicalize_f32(self.x + (rhs.x - self.x) * t),
            y: canonicalize_f32(self.y + (rhs.y - self.y) * t),
        }
    }

    /// Constructs a unit vector from an angle in radians using [`cos_f32`] and [`sin_f32`].
    #[inline]
    pub fn from_angle(radians: f32) -> Self {
        Self {
            x: cos_f32(radians),
            y: sin_f32(radians),
        }
    }

    /// Returns the vector's angle in radians via [`atan2_f32`].
    #[inline]
    pub fn angle(self) -> f32 {
        atan2_f32(self.y, self.x)
    }
}

impl Add for Vec2 {
    type Output = Self;

    #[inline]
    fn add(self, rhs: Self) -> Self {
        Self {
            x: self.x + rhs.x,
            y: self.y + rhs.y,
        }
    }
}

impl AddAssign for Vec2 {
    #[inline]
    fn add_assign(&mut self, rhs: Self) {
        self.x += rhs.x;
        self.y += rhs.y;
    }
}

impl Sub for Vec2 {
    type Output = Self;

    #[inline]
    fn sub(self, rhs: Self) -> Self {
        Self {
            x: self.x - rhs.x,
            y: self.y - rhs.y,
        }
    }
}

impl SubAssign for Vec2 {
    #[inline]
    fn sub_assign(&mut self, rhs: Self) {
        self.x -= rhs.x;
        self.y -= rhs.y;
    }
}

impl Neg for Vec2 {
    type Output = Self;

    #[inline]
    fn neg(self) -> Self {
        Self {
            x: -self.x,
            y: -self.y,
        }
    }
}

impl Mul<f32> for Vec2 {
    type Output = Self;

    #[inline]
    fn mul(self, rhs: f32) -> Self {
        Self {
            x: self.x * rhs,
            y: self.y * rhs,
        }
    }
}

impl MulAssign<f32> for Vec2 {
    #[inline]
    fn mul_assign(&mut self, rhs: f32) {
        self.x *= rhs;
        self.y *= rhs;
    }
}

impl Div<f32> for Vec2 {
    type Output = Self;

    #[inline]
    fn div(self, rhs: f32) -> Self {
        Self {
            x: self.x / rhs,
            y: self.y / rhs,
        }
    }
}

impl DivAssign<f32> for Vec2 {
    #[inline]
    fn div_assign(&mut self, rhs: f32) {
        self.x /= rhs;
        self.y /= rhs;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn signed_zero_canonicalization() {
        let neg_zero_32: f32 = -0.0;
        let pos_zero_32: f32 = 0.0;
        assert_ne!(neg_zero_32.to_bits(), pos_zero_32.to_bits());
        assert_eq!(
            canonicalize_f32(neg_zero_32).to_bits(),
            pos_zero_32.to_bits()
        );
        assert_eq!(
            canonicalize_f32(pos_zero_32).to_bits(),
            pos_zero_32.to_bits()
        );
        assert_eq!(canonicalize_f32(-1.5).to_bits(), (-1.5_f32).to_bits());
        assert!(canonicalize_f32(f32::NAN).is_nan());

        let neg_zero_64: f64 = -0.0;
        let pos_zero_64: f64 = 0.0;
        assert_ne!(neg_zero_64.to_bits(), pos_zero_64.to_bits());
        assert_eq!(
            canonicalize_f64(neg_zero_64).to_bits(),
            pos_zero_64.to_bits()
        );
        assert_eq!(
            canonicalize_f64(pos_zero_64).to_bits(),
            pos_zero_64.to_bits()
        );
        assert_eq!(canonicalize_f64(-2.25).to_bits(), (-2.25_f64).to_bits());
        assert!(canonicalize_f64(f64::NAN).is_nan());
    }

    #[test]
    fn libm_wrappers_produce_expected_values_and_normalize_zero() {
        assert_eq!(sin_f32(-0.0).to_bits(), 0.0_f32.to_bits());
        assert_eq!(cos_f32(0.0), 1.0);
        assert_eq!(tan_f32(-0.0).to_bits(), 0.0_f32.to_bits());
        assert_eq!(asin_f32(-0.0).to_bits(), 0.0_f32.to_bits());
        assert!((acos_f32(1.0)).abs() < 1e-6);
        assert_eq!(atan_f32(-0.0).to_bits(), 0.0_f32.to_bits());
        assert_eq!(atan2_f32(-0.0, 1.0).to_bits(), 0.0_f32.to_bits());
        assert_eq!(exp_f32(0.0), 1.0);
        assert_eq!(ln_f32(1.0).to_bits(), 0.0_f32.to_bits());
        assert_eq!(log2_f32(8.0), 3.0);
        assert_eq!(log10_f32(100.0), 2.0);
        assert_eq!(powf_f32(2.0, 10.0), 1024.0);
        assert_eq!(hypot_f32(3.0, 4.0), 5.0);

        assert_eq!(sin_f64(-0.0).to_bits(), 0.0_f64.to_bits());
        assert_eq!(cos_f64(0.0), 1.0);
        assert_eq!(tan_f64(-0.0).to_bits(), 0.0_f64.to_bits());
        assert_eq!(asin_f64(-0.0).to_bits(), 0.0_f64.to_bits());
        assert!((acos_f64(1.0)).abs() < 1e-12);
        assert_eq!(atan_f64(-0.0).to_bits(), 0.0_f64.to_bits());
        assert_eq!(atan2_f64(-0.0, 1.0).to_bits(), 0.0_f64.to_bits());
        assert_eq!(exp_f64(0.0), 1.0);
        assert_eq!(ln_f64(1.0).to_bits(), 0.0_f64.to_bits());
        assert_eq!(log2_f64(16.0), 4.0);
        assert_eq!(log10_f64(1000.0), 3.0);
        assert_eq!(powf_f64(3.0, 4.0), 81.0);
        assert_eq!(hypot_f64(5.0, 12.0), 13.0);
    }

    #[test]
    fn vec2_operations_and_canonicalization() {
        let v = Vec2::new(-0.0, -0.0).canonicalized();
        assert_eq!(v.x.to_bits(), 0.0_f32.to_bits());
        assert_eq!(v.y.to_bits(), 0.0_f32.to_bits());
        assert!(v.is_finite());
        assert!(!Vec2::new(f32::NAN, 0.0).is_finite());
        assert!(!Vec2::new(0.0, f32::INFINITY).is_finite());

        let a = Vec2::new(3.0, 4.0);
        assert_eq!(a.length_sq(), 25.0);
        assert_eq!(a.length(), 5.0);
        assert_eq!(a.dot(Vec2::X), 3.0);
        assert_eq!(a.cross(Vec2::Y), 3.0);
        assert_eq!(a.distance(Vec2::ZERO), 5.0);

        let n = a.normalize();
        assert!((n.x - 0.6).abs() < 1e-6);
        assert!((n.y - 0.8).abs() < 1e-6);
        assert_eq!(Vec2::ZERO.try_normalize(), None);
        assert_eq!(Vec2::ZERO.normalize(), Vec2::ZERO);
        assert_eq!(Vec2::new(f32::INFINITY, 1.0).try_normalize(), None);

        let lerp = Vec2::ZERO.lerp(Vec2::new(10.0, -20.0), 0.25);
        assert_eq!(lerp, Vec2::new(2.5, -5.0));

        let unit = Vec2::from_angle(0.0);
        assert_eq!(unit, Vec2::X);
        assert_eq!(unit.angle().to_bits(), 0.0_f32.to_bits());
    }

    #[test]
    fn vec2_postcard_round_trip() {
        let v = Vec2::new(12.5, -42.25);
        let bytes = postcard::to_allocvec(&v).expect("serialize Vec2");
        let v2: Vec2 = postcard::from_bytes(&bytes).expect("deserialize Vec2");
        assert_eq!(v, v2);
    }
}
