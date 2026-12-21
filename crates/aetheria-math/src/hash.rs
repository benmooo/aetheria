//! `BLAKE3`-backed deterministic state hashing with signed-zero float normalization.

use core::fmt;
use core::str::FromStr;

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use thiserror::Error;

use crate::float::{Vec2, canonicalize_f32, canonicalize_f64};

/// 256-bit `BLAKE3` state digest.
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
pub struct StateHash(pub [u8; 32]);

/// Error returned when parsing a [`StateHash`] from hexadecimal text.
#[derive(Clone, Debug, Eq, PartialEq, Error)]
pub enum StateHashParseError {
    /// Input string was not exactly 64 hex characters.
    #[error("invalid state hash length: expected 64 hex characters, got {0}")]
    InvalidLength(usize),
    /// Input string contained a non-hexadecimal character.
    #[error("invalid hex character at byte index {index}: {byte:#x}")]
    InvalidHexByte {
        /// Zero-based byte offset in the input string.
        index: usize,
        /// The offending byte.
        byte: u8,
    },
}

const HEX_LOWER: &[u8; 16] = b"0123456789abcdef";

#[inline]
fn decode_hex_nibble(byte: u8, index: usize) -> Result<u8, StateHashParseError> {
    match byte {
        b'0'..=b'9' => Ok(byte - b'0'),
        b'a'..=b'f' => Ok(byte - b'a' + 10),
        b'A'..=b'F' => Ok(byte - b'A' + 10),
        _ => Err(StateHashParseError::InvalidHexByte { index, byte }),
    }
}

impl StateHash {
    /// All-zero placeholder digest.
    pub const ZERO: Self = Self([0u8; 32]);

    /// Constructs a [`StateHash`] from raw digest bytes.
    #[inline]
    pub const fn from_bytes(bytes: [u8; 32]) -> Self {
        Self(bytes)
    }

    /// Returns the raw 32-byte digest.
    #[inline]
    pub const fn as_bytes(&self) -> &[u8; 32] {
        &self.0
    }

    /// Encodes the digest as a 64-character lowercase hexadecimal string.
    pub fn to_hex(&self) -> String {
        let mut out = String::with_capacity(64);
        for &byte in &self.0 {
            out.push(HEX_LOWER[(byte >> 4) as usize] as char);
            out.push(HEX_LOWER[(byte & 0x0f) as usize] as char);
        }
        out
    }

    /// Parses a 64-character hexadecimal string into a [`StateHash`].
    pub fn from_hex(s: &str) -> Result<Self, StateHashParseError> {
        let bytes = s.as_bytes();
        if bytes.len() != 64 {
            return Err(StateHashParseError::InvalidLength(bytes.len()));
        }
        let mut out = [0u8; 32];
        for (i, slot) in out.iter_mut().enumerate() {
            let hi = decode_hex_nibble(bytes[i * 2], i * 2)?;
            let lo = decode_hex_nibble(bytes[i * 2 + 1], i * 2 + 1)?;
            *slot = (hi << 4) | lo;
        }
        Ok(Self(out))
    }

    /// Returns the underlying `blake3::Hash`.
    #[inline]
    pub fn to_blake3(self) -> blake3::Hash {
        blake3::Hash::from_bytes(self.0)
    }
}

impl From<blake3::Hash> for StateHash {
    #[inline]
    fn from(hash: blake3::Hash) -> Self {
        Self(*hash.as_bytes())
    }
}

impl From<StateHash> for blake3::Hash {
    #[inline]
    fn from(hash: StateHash) -> Self {
        blake3::Hash::from_bytes(hash.0)
    }
}

impl From<[u8; 32]> for StateHash {
    #[inline]
    fn from(bytes: [u8; 32]) -> Self {
        Self(bytes)
    }
}

impl From<StateHash> for [u8; 32] {
    #[inline]
    fn from(hash: StateHash) -> Self {
        hash.0
    }
}

impl AsRef<[u8]> for StateHash {
    #[inline]
    fn as_ref(&self) -> &[u8] {
        &self.0
    }
}

impl fmt::Display for StateHash {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        for &byte in &self.0 {
            f.write_str(
                core::str::from_utf8(&[
                    HEX_LOWER[(byte >> 4) as usize],
                    HEX_LOWER[(byte & 0x0f) as usize],
                ])
                .unwrap_or("00"),
            )?;
        }
        Ok(())
    }
}

impl FromStr for StateHash {
    type Err = StateHashParseError;

    fn from_str(s: &str) -> Result<Self, Self::Err> {
        Self::from_hex(s)
    }
}

/// Deterministic incremental `BLAKE3` hasher that normalizes `-0.0` to `+0.0`
/// before hashing floating-point values.
#[derive(Clone, Debug)]
pub struct StateHasher {
    inner: blake3::Hasher,
}

impl Default for StateHasher {
    fn default() -> Self {
        Self::new()
    }
}

impl StateHasher {
    /// Creates a new empty [`StateHasher`].
    #[inline]
    pub fn new() -> Self {
        Self {
            inner: blake3::Hasher::new(),
        }
    }

    /// Feeds raw bytes into the digest.
    #[inline]
    pub fn update_bytes(&mut self, bytes: &[u8]) -> &mut Self {
        self.inner.update(bytes);
        self
    }

    /// Feeds a boolean as a single byte (`0` or `1`).
    #[inline]
    pub fn update_bool(&mut self, value: bool) -> &mut Self {
        self.inner.update(&[u8::from(value)]);
        self
    }

    /// Feeds a `u8`.
    #[inline]
    pub fn update_u8(&mut self, value: u8) -> &mut Self {
        self.inner.update(&[value]);
        self
    }

    /// Feeds a `u16` in little-endian byte order.
    #[inline]
    pub fn update_u16(&mut self, value: u16) -> &mut Self {
        self.inner.update(&value.to_le_bytes());
        self
    }

    /// Feeds a `u32` in little-endian byte order.
    #[inline]
    pub fn update_u32(&mut self, value: u32) -> &mut Self {
        self.inner.update(&value.to_le_bytes());
        self
    }

    /// Feeds a `u64` in little-endian byte order.
    #[inline]
    pub fn update_u64(&mut self, value: u64) -> &mut Self {
        self.inner.update(&value.to_le_bytes());
        self
    }

    /// Feeds an `i64` in little-endian byte order.
    #[inline]
    pub fn update_i64(&mut self, value: i64) -> &mut Self {
        self.inner.update(&value.to_le_bytes());
        self
    }

    /// Feeds a length-prefixed UTF-8 string (`u64` LE byte length + bytes).
    #[inline]
    pub fn update_str(&mut self, value: &str) -> &mut Self {
        self.update_u64(value.len() as u64);
        self.inner.update(value.as_bytes());
        self
    }

    /// Feeds an `f32` after signed-zero normalization (`-0.0` -> `+0.0`).
    #[inline]
    pub fn update_f32(&mut self, value: f32) -> &mut Self {
        self.inner.update(&canonicalize_f32(value).to_le_bytes());
        self
    }

    /// Feeds an `f64` after signed-zero normalization (`-0.0` -> `+0.0`).
    #[inline]
    pub fn update_f64(&mut self, value: f64) -> &mut Self {
        self.inner.update(&canonicalize_f64(value).to_le_bytes());
        self
    }

    /// Feeds a [`Vec2`] after signed-zero normalization of both components.
    #[inline]
    pub fn update_vec2(&mut self, value: Vec2) -> &mut Self {
        self.update_f32(value.x).update_f32(value.y)
    }

    /// Feeds an existing [`StateHash`].
    #[inline]
    pub fn update_hash(&mut self, hash: StateHash) -> &mut Self {
        self.inner.update(hash.as_bytes());
        self
    }

    /// Finalizes and returns the [`StateHash`].
    #[inline]
    pub fn finalize(&self) -> StateHash {
        StateHash::from(self.inner.finalize())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn state_hash_hex_round_trip_and_errors() {
        let mut h = StateHasher::new();
        h.update_bytes(b"aetheria");
        let digest = h.finalize();
        let hex = digest.to_hex();
        assert_eq!(hex.len(), 64);
        assert_eq!(format!("{digest}"), hex);
        assert_eq!(hex.parse::<StateHash>().expect("parse lower"), digest);
        assert_eq!(
            hex.to_ascii_uppercase()
                .parse::<StateHash>()
                .expect("parse upper"),
            digest
        );
        assert_eq!(
            StateHash::from_hex("abcd"),
            Err(StateHashParseError::InvalidLength(4))
        );
        let mut bad = hex.clone();
        bad.replace_range(0..1, "z");
        assert_eq!(
            StateHash::from_hex(&bad),
            Err(StateHashParseError::InvalidHexByte {
                index: 0,
                byte: b'z'
            })
        );
    }

    #[test]
    fn state_hasher_normalizes_signed_zero() {
        let mut h1 = StateHasher::new();
        h1.update_f32(-0.0)
            .update_f64(-0.0)
            .update_vec2(Vec2::new(-0.0, -0.0));

        let mut h2 = StateHasher::new();
        h2.update_f32(0.0).update_f64(0.0).update_vec2(Vec2::ZERO);

        assert_eq!(h1.finalize(), h2.finalize());
    }

    #[test]
    fn state_hasher_str_length_prefix_avoids_ambiguity() {
        let mut h1 = StateHasher::new();
        h1.update_str("ab").update_str("c");

        let mut h2 = StateHasher::new();
        h2.update_str("a").update_str("bc");

        assert_ne!(h1.finalize(), h2.finalize());
    }

    #[test]
    fn state_hash_postcard_round_trip() {
        let mut h = StateHasher::new();
        h.update_u64(42);
        let original = h.finalize();
        let bytes = postcard::to_allocvec(&original).expect("serialize StateHash");
        let decoded: StateHash = postcard::from_bytes(&bytes).expect("deserialize StateHash");
        assert_eq!(original, decoded);
    }
}
