//! Bounded, deterministic script key-value store with canonical `BLAKE3` state hashing.
//!
//! Enforces strict per-key, per-value, entry-count, and total-byte caps so guest scripts
//! cannot cause unbounded allocations or non-deterministic rollback state growth.

use std::collections::BTreeMap;

use serde::{Deserialize, Deserializer, Serialize, Serializer};
use thiserror::Error;

/// Maximum number of distinct keys retained in a [`ScriptKvStore`].
pub const MAX_KV_ENTRIES: usize = 256;

/// Maximum UTF-8 byte length of a single key in a [`ScriptKvStore`].
pub const MAX_KV_KEY_BYTES: usize = 64;

/// Maximum byte length of a single value in a [`ScriptKvStore`].
pub const MAX_KV_VALUE_BYTES: usize = 1024;

/// Maximum total byte footprint (`sum(key.len() + value.len())`) in a [`ScriptKvStore`].
pub const MAX_KV_TOTAL_BYTES: usize = 65_536;

/// Canonical binary framing magic matching `viewer/src/engine/scriptBridge/kvStore.ts`.
pub const KV_CANONICAL_MAGIC: [u8; 4] = *b"AKV1";

/// Errors returned by [`ScriptKvStore::script_kv_set`] and validated deserialization.
#[derive(Clone, Debug, Eq, PartialEq, Error, Serialize, Deserialize)]
pub enum ScriptKvError {
    /// Attempted to insert an empty (`""`) key.
    #[error("script kv key must not be empty")]
    EmptyKey,
    /// Key UTF-8 length exceeded [`MAX_KV_KEY_BYTES`].
    #[error("script kv key length {key_bytes} exceeds max {max_bytes} bytes")]
    KeyTooLong {
        /// Actual key byte length.
        key_bytes: usize,
        /// Configured key byte cap ([`MAX_KV_KEY_BYTES`]).
        max_bytes: usize,
    },
    /// Value byte length exceeded [`MAX_KV_VALUE_BYTES`].
    #[error("script kv value length {value_bytes} exceeds max {max_bytes} bytes")]
    ValueTooLarge {
        /// Actual value byte length.
        value_bytes: usize,
        /// Configured value byte cap ([`MAX_KV_VALUE_BYTES`]).
        max_bytes: usize,
    },
    /// Inserting a new key would exceed [`MAX_KV_ENTRIES`].
    #[error("script kv entry count would exceed max {max_entries}")]
    EntryCapExceeded {
        /// Configured entry count cap ([`MAX_KV_ENTRIES`]).
        max_entries: usize,
    },
    /// Inserting or updating an entry would exceed [`MAX_KV_TOTAL_BYTES`].
    #[error("script kv total bytes {next_total_bytes} exceeds max {max_total_bytes}")]
    TotalBytesCapExceeded {
        /// Resulting total bytes if the write were applied.
        next_total_bytes: usize,
        /// Configured total byte cap ([`MAX_KV_TOTAL_BYTES`]).
        max_total_bytes: usize,
    },
}

/// Deterministic, bounded key-value store exposed to scripting runtimes.
///
/// Entries are ordered in a [`BTreeMap`] by UTF-8 byte order. [`Self::total_bytes`] tracks
/// `sum(key.len() + value.len())` and is kept strictly synchronized across inserts, updates,
/// removals, clears, and deserialization.
#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct ScriptKvStore {
    entries: BTreeMap<String, Vec<u8>>,
    total_bytes: usize,
}

impl ScriptKvStore {
    /// Creates an empty [`ScriptKvStore`].
    #[must_use]
    pub const fn new() -> Self {
        Self {
            entries: BTreeMap::new(),
            total_bytes: 0,
        }
    }

    /// Reads the value associated with `key`, if present.
    #[must_use]
    pub fn script_kv_get(&self, key: &str) -> Option<&[u8]> {
        self.entries.get(key).map(Vec::as_slice)
    }

    /// Inserts or replaces `key` with `value`, enforcing all caps atomically.
    ///
    /// Returns the previous value when overwriting an existing key, or `None` for a new key.
    /// On error, the store is left completely unmodified.
    pub fn script_kv_set(
        &mut self,
        key: &str,
        value: Vec<u8>,
    ) -> Result<Option<Vec<u8>>, ScriptKvError> {
        if key.is_empty() {
            return Err(ScriptKvError::EmptyKey);
        }
        let key_bytes = key.len();
        if key_bytes > MAX_KV_KEY_BYTES {
            return Err(ScriptKvError::KeyTooLong {
                key_bytes,
                max_bytes: MAX_KV_KEY_BYTES,
            });
        }
        let value_bytes = value.len();
        if value_bytes > MAX_KV_VALUE_BYTES {
            return Err(ScriptKvError::ValueTooLarge {
                value_bytes,
                max_bytes: MAX_KV_VALUE_BYTES,
            });
        }

        let existing_value_len = self.entries.get(key).map(Vec::len);
        if existing_value_len.is_none() && self.entries.len() >= MAX_KV_ENTRIES {
            return Err(ScriptKvError::EntryCapExceeded {
                max_entries: MAX_KV_ENTRIES,
            });
        }

        let next_total_bytes = match existing_value_len {
            Some(prev_len) => self
                .total_bytes
                .saturating_sub(prev_len)
                .checked_add(value_bytes),
            None => self
                .total_bytes
                .checked_add(key_bytes)
                .and_then(|n| n.checked_add(value_bytes)),
        }
        .unwrap_or(usize::MAX);

        if next_total_bytes > MAX_KV_TOTAL_BYTES {
            return Err(ScriptKvError::TotalBytesCapExceeded {
                next_total_bytes,
                max_total_bytes: MAX_KV_TOTAL_BYTES,
            });
        }

        self.total_bytes = next_total_bytes;
        Ok(self.entries.insert(key.to_owned(), value))
    }

    /// Removes `key` from the store, returning its previous value if present.
    pub fn script_kv_remove(&mut self, key: &str) -> Option<Vec<u8>> {
        let removed = self.entries.remove(key)?;
        let freed = key.len().saturating_add(removed.len());
        self.total_bytes = self.total_bytes.saturating_sub(freed);
        Some(removed)
    }

    /// Returns the number of stored entries.
    #[must_use]
    pub fn len(&self) -> usize {
        self.entries.len()
    }

    /// Returns `true` when the store contains no entries.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }

    /// Returns the tracked total byte footprint (`sum(key.len() + value.len())`).
    #[must_use]
    pub const fn total_bytes(&self) -> usize {
        self.total_bytes
    }

    /// Iterates over all stored keys in canonical sorted UTF-8 byte order.
    pub fn keys(&self) -> impl Iterator<Item = &str> {
        self.entries.keys().map(String::as_str)
    }

    /// Removes all entries and resets [`Self::total_bytes`] to zero.
    pub fn clear(&mut self) {
        self.entries.clear();
        self.total_bytes = 0;
    }

    /// Encodes this store in the canonical cross-target binary format (`AKV1`).
    ///
    /// Wire layout: `AKV1` (4B) + `entry_count: u32 LE` + for each entry in sorted UTF-8
    /// key order: `key_len: u32 LE` + `key_bytes` + `value_len: u32 LE` + `value_bytes`.
    #[must_use]
    pub fn canonical_bytes(&self) -> Vec<u8> {
        let estimated = KV_CANONICAL_MAGIC.len() + 4 + self.entries.len() * 8 + self.total_bytes;
        let mut out = Vec::with_capacity(estimated);
        out.extend_from_slice(&KV_CANONICAL_MAGIC);
        out.extend_from_slice(&(self.entries.len() as u32).to_le_bytes());
        for (key, value) in &self.entries {
            out.extend_from_slice(&(key.len() as u32).to_le_bytes());
            out.extend_from_slice(key.as_bytes());
            out.extend_from_slice(&(value.len() as u32).to_le_bytes());
            out.extend_from_slice(value);
        }
        out
    }

    /// Computes the deterministic 32-byte `BLAKE3` digest of [`Self::canonical_bytes`].
    #[must_use]
    pub fn state_hash(&self) -> [u8; 32] {
        let mut hasher = blake3::Hasher::new();
        hasher.update(&KV_CANONICAL_MAGIC);
        hasher.update(&(self.entries.len() as u32).to_le_bytes());
        for (key, value) in &self.entries {
            hasher.update(&(key.len() as u32).to_le_bytes());
            hasher.update(key.as_bytes());
            hasher.update(&(value.len() as u32).to_le_bytes());
            hasher.update(value);
        }
        *hasher.finalize().as_bytes()
    }
}

#[derive(Serialize, Deserialize)]
struct RawScriptKvStore {
    entries: BTreeMap<String, Vec<u8>>,
}

impl Serialize for ScriptKvStore {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        let raw = RawScriptKvStore {
            entries: self.entries.clone(),
        };
        raw.serialize(serializer)
    }
}

impl<'de> Deserialize<'de> for ScriptKvStore {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let raw = RawScriptKvStore::deserialize(deserializer)?;
        let mut store = Self::new();
        for (key, value) in raw.entries {
            store
                .script_kv_set(&key, value)
                .map_err(serde::de::Error::custom)?;
        }
        Ok(store)
    }
}
