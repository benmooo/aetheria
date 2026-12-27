//! Deterministic content-addressed asset packs (`.apkg`) and lightweight asset handles.
//!
//! An [`AssetPack`] stores named byte entries sorted canonically by path, deduplicates
//! identical payloads by `BLAKE3` digest, and encodes to a portable `.apkg` byte stream
//! consisting of a magic header, format version, sorted blob and manifest sections, and a
//! `BLAKE3` integrity footer. Encoding is a pure function of the entry set independent of
//! insertion order, and decoding rejects corrupt, truncated, unsorted, or mismatched packs.

use std::collections::{BTreeMap, BTreeSet};

use aetheria_math::StateHash;
use serde::{Deserialize, Serialize};

use crate::diagnostic::is_safe_relative_path;

mod error;
mod wire;

pub use error::AssetPackError;
use wire::Reader;

/// Magic bytes at the start of every canonical `.apkg` byte stream.
pub const ASSET_PACK_MAGIC: [u8; 4] = *b"APKG";

/// Current `.apkg` binary format version.
pub const ASSET_PACK_FORMAT_VERSION: u16 = 1;

/// Required header flags value for canonical packs.
pub const ASSET_PACK_FLAGS: u16 = 0;

/// Maximum number of manifest entries accepted in a pack.
pub const MAX_PACK_ENTRIES: usize = 1_000_000;

/// Maximum length in bytes of a normalized asset path.
pub const MAX_ASSET_PATH_LEN: usize = 1024;

/// Maximum length in bytes of an optional asset kind string.
pub const MAX_ASSET_KIND_LEN: usize = 256;

const FOOTER_LEN: usize = 32;
const HEADER_LEN: usize = 16;
const HEADER_PREFIX_LEN: usize = 8;
const BLOB_RECORD_MIN_LEN: usize = 32 + 4;
const ENTRY_RECORD_MIN_LEN: usize = 2 + 1 + 2 + 32 + 4;
const PATH_HASH_DOMAIN: &[u8] = b"aetheria.asset.path.v1\0";

/// Metadata for one named entry inside an [`AssetPack`].
#[derive(Clone, Debug, Eq, PartialEq, Ord, PartialOrd, Hash, Serialize, Deserialize)]
pub struct AssetPackEntry {
    /// Normalized project-relative asset path.
    pub path: String,
    /// Optional asset kind (for example `"texture"` or `"audio"`).
    pub kind: Option<String>,
    /// `BLAKE3` content hash addressing the payload blob.
    pub hash: StateHash,
    /// Payload length in bytes.
    pub size: u32,
}

/// Input record used to build an [`AssetPack`] from in-memory entries.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct AssetSource {
    /// Normalized project-relative asset path.
    pub path: String,
    /// Optional asset kind string.
    pub kind: Option<String>,
    /// Raw asset payload bytes.
    pub bytes: Vec<u8>,
}

impl AssetSource {
    /// Creates an untagged asset source from a path and payload bytes.
    pub fn new(path: impl Into<String>, bytes: impl Into<Vec<u8>>) -> Self {
        Self {
            path: path.into(),
            kind: None,
            bytes: bytes.into(),
        }
    }

    /// Sets the asset kind string for this source.
    #[must_use]
    pub fn with_kind(mut self, kind: impl Into<String>) -> Self {
        self.kind = Some(kind.into());
        self
    }
}

/// Deterministic, content-addressed collection of named asset payloads.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct AssetPack {
    entries: BTreeMap<String, AssetPackEntry>,
    blobs: BTreeMap<StateHash, Vec<u8>>,
    pack_hash: StateHash,
}

impl Default for AssetPack {
    fn default() -> Self {
        Self::new()
    }
}

impl AssetPack {
    /// Creates an empty asset pack with a valid canonical empty-pack digest.
    #[must_use]
    pub fn new() -> Self {
        let mut pack = Self {
            entries: BTreeMap::new(),
            blobs: BTreeMap::new(),
            pack_hash: StateHash::ZERO,
        };
        pack.recompute_pack_hash();
        pack
    }

    /// Builds a pack from an iterator of [`AssetSource`] records.
    ///
    /// Paths are validated and last-writer-wins applies to duplicate paths, matching
    /// repeated [`AssetPack::insert`] calls. Encoding is independent of input order for
    /// distinct paths.
    pub fn from_entries<I>(entries: I) -> Result<Self, AssetPackError>
    where
        I: IntoIterator<Item = AssetSource>,
    {
        let mut pack = Self::new();
        for source in entries {
            pack.insert_validated_no_rehash(&source.path, source.kind.as_deref(), &source.bytes)?;
        }
        pack.prune_unreferenced_blobs();
        pack.recompute_pack_hash();
        Ok(pack)
    }

    /// Inserts or replaces an asset path and returns the content hash of `bytes`.
    ///
    /// Identical payloads share a single stored blob. Replacing or removing content prunes
    /// blobs that are no longer referenced so the canonical encoding stays minimal.
    pub fn insert(
        &mut self,
        path: &str,
        kind: Option<&str>,
        bytes: &[u8],
    ) -> Result<StateHash, AssetPackError> {
        let hash = self.insert_validated_no_rehash(path, kind, bytes)?;
        self.prune_unreferenced_blobs();
        self.recompute_pack_hash();
        Ok(hash)
    }

    fn insert_validated_no_rehash(
        &mut self,
        path: &str,
        kind: Option<&str>,
        bytes: &[u8],
    ) -> Result<StateHash, AssetPackError> {
        validate_asset_path(path)?;
        if let Some(kind) = kind {
            validate_asset_kind(kind)?;
        }
        let max_payload = u32::MAX as usize;
        if bytes.len() > max_payload {
            return Err(AssetPackError::AssetTooLarge {
                path: path.to_string(),
                size: bytes.len(),
                limit: max_payload,
            });
        }
        if !self.entries.contains_key(path) && self.entries.len() >= MAX_PACK_ENTRIES {
            return Err(AssetPackError::TooManyEntries {
                limit: MAX_PACK_ENTRIES,
            });
        }
        let size = u32::try_from(bytes.len()).map_err(|_| AssetPackError::AssetTooLarge {
            path: path.to_string(),
            size: bytes.len(),
            limit: max_payload,
        })?;
        let hash = StateHash::from(blake3::hash(bytes));
        self.blobs.entry(hash).or_insert_with(|| bytes.to_vec());
        self.entries.insert(
            path.to_string(),
            AssetPackEntry {
                path: path.to_string(),
                kind: kind.map(str::to_string),
                hash,
                size,
            },
        );
        Ok(hash)
    }

    /// Removes an entry by path, pruning unreferenced blobs and rehashing the pack.
    pub fn remove(&mut self, path: &str) -> Option<AssetPackEntry> {
        let removed = self.entries.remove(path)?;
        self.prune_unreferenced_blobs();
        self.recompute_pack_hash();
        Some(removed)
    }

    /// Returns the manifest metadata for `path`.
    #[must_use]
    pub fn entry(&self, path: &str) -> Option<&AssetPackEntry> {
        self.entries.get(path)
    }

    /// Returns the raw payload bytes stored for `path`.
    #[must_use]
    pub fn get(&self, path: &str) -> Option<&[u8]> {
        let entry = self.entries.get(path)?;
        self.blobs.get(&entry.hash).map(Vec::as_slice)
    }

    /// Returns raw payload bytes addressed directly by content hash.
    #[must_use]
    pub fn blob(&self, hash: StateHash) -> Option<&[u8]> {
        self.blobs.get(&hash).map(Vec::as_slice)
    }

    /// Iterates manifest entries in canonical path order.
    pub fn entries(&self) -> impl Iterator<Item = &AssetPackEntry> {
        self.entries.values()
    }

    /// Returns the number of named manifest entries.
    #[must_use]
    pub fn len(&self) -> usize {
        self.entries.len()
    }

    /// Returns `true` when the pack has no manifest entries.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }

    /// Returns the number of deduplicated content blobs.
    #[must_use]
    pub fn blob_count(&self) -> usize {
        self.blobs.len()
    }

    /// Returns the total size in bytes of all deduplicated blobs.
    #[must_use]
    pub fn total_blob_bytes(&self) -> u64 {
        self.blobs.values().map(|bytes| bytes.len() as u64).sum()
    }

    /// Returns the sum of declared manifest entry sizes in bytes.
    #[must_use]
    pub fn total_entry_bytes(&self) -> u64 {
        self.entries.values().map(|e| u64::from(e.size)).sum()
    }

    /// Returns the canonical `BLAKE3` digest of the pack body, equal to its footer checksum.
    #[must_use]
    pub fn pack_hash(&self) -> StateHash {
        self.pack_hash
    }

    /// Encodes the pack into canonical `.apkg` bytes ending with a `BLAKE3` footer.
    #[must_use]
    pub fn encode(&self) -> Vec<u8> {
        let mut body = self.encode_body();
        let digest = blake3::hash(&body);
        body.extend_from_slice(digest.as_bytes());
        body
    }

    /// Decodes and validates a canonical `.apkg` byte stream.
    ///
    /// Rejects bad magic/version/flags, checksum mismatches, truncated or trailing bytes,
    /// unsorted or duplicate records, invalid paths/kinds, blob hash mismatches, missing
    /// blobs, size mismatches, and unreferenced blobs.
    pub fn decode(bytes: &[u8]) -> Result<Self, AssetPackError> {
        if bytes.len() < HEADER_LEN + FOOTER_LEN {
            return Err(AssetPackError::Truncated {
                offset: bytes.len(),
            });
        }
        if bytes[..4] != ASSET_PACK_MAGIC {
            return Err(AssetPackError::InvalidMagic);
        }
        let version = u16::from_le_bytes([bytes[4], bytes[5]]);
        if version != ASSET_PACK_FORMAT_VERSION {
            return Err(AssetPackError::UnsupportedVersion(version));
        }
        let flags = u16::from_le_bytes([bytes[6], bytes[7]]);
        if flags != ASSET_PACK_FLAGS {
            return Err(AssetPackError::UnsupportedFlags(flags));
        }

        let body = &bytes[..bytes.len() - FOOTER_LEN];
        let footer = &bytes[bytes.len() - FOOTER_LEN..];
        let computed = blake3::hash(body);
        if footer != computed.as_bytes() {
            let mut footer_bytes = [0_u8; 32];
            footer_bytes.copy_from_slice(footer);
            return Err(AssetPackError::ChecksumMismatch {
                expected: StateHash::from_bytes(footer_bytes),
                actual: StateHash::from(computed),
            });
        }

        let mut reader = Reader::new(body, HEADER_PREFIX_LEN);
        let blob_count = reader.read_u32()? as usize;
        let entry_count = reader.read_u32()? as usize;
        if entry_count > MAX_PACK_ENTRIES {
            return Err(AssetPackError::TooManyEntries {
                limit: MAX_PACK_ENTRIES,
            });
        }
        if blob_count > reader.remaining() / BLOB_RECORD_MIN_LEN {
            return Err(AssetPackError::Truncated {
                offset: reader.offset(),
            });
        }

        let mut blobs = BTreeMap::new();
        let mut previous_hash: Option<StateHash> = None;
        for _ in 0..blob_count {
            let declared = reader.read_hash()?;
            if let Some(previous) = previous_hash
                && declared <= previous
            {
                return Err(AssetPackError::UnsortedBlobs(declared));
            }
            previous_hash = Some(declared);
            let data_len = reader.read_u32()? as usize;
            let data = reader.read_exact(data_len)?;
            let actual = StateHash::from(blake3::hash(data));
            if actual != declared {
                return Err(AssetPackError::BlobHashMismatch { declared, actual });
            }
            blobs.insert(declared, data.to_vec());
        }

        if entry_count > reader.remaining() / ENTRY_RECORD_MIN_LEN {
            return Err(AssetPackError::Truncated {
                offset: reader.offset(),
            });
        }

        let mut entries = BTreeMap::new();
        let mut referenced = BTreeSet::new();
        let mut previous_path: Option<String> = None;
        for _ in 0..entry_count {
            let path_offset = reader.offset();
            let path_len = reader.read_u16()? as usize;
            let path_bytes = reader.read_exact(path_len)?;
            let path = String::from_utf8(path_bytes.to_vec()).map_err(|_| {
                AssetPackError::InvalidUtf8 {
                    offset: path_offset,
                }
            })?;
            let kind_offset = reader.offset();
            let kind_len = reader.read_u16()? as usize;
            let kind_bytes = reader.read_exact(kind_len)?;
            let kind = if kind_len == 0 {
                None
            } else {
                Some(String::from_utf8(kind_bytes.to_vec()).map_err(|_| {
                    AssetPackError::InvalidUtf8 {
                        offset: kind_offset,
                    }
                })?)
            };
            validate_asset_path(&path)?;
            if let Some(kind) = kind.as_deref() {
                validate_asset_kind(kind)?;
            }
            if let Some(previous) = &previous_path
                && path <= *previous
            {
                return Err(AssetPackError::UnsortedEntries(path));
            }
            previous_path = Some(path.clone());
            let hash = reader.read_hash()?;
            let size = reader.read_u32()?;
            let Some(blob) = blobs.get(&hash) else {
                return Err(AssetPackError::MissingBlob { path, hash });
            };
            if blob.len() != size as usize {
                return Err(AssetPackError::SizeMismatch {
                    path,
                    declared: size,
                    actual: blob.len(),
                });
            }
            referenced.insert(hash);
            entries.insert(
                path.clone(),
                AssetPackEntry {
                    path,
                    kind,
                    hash,
                    size,
                },
            );
        }

        if reader.remaining() != 0 {
            return Err(AssetPackError::TrailingBytes(reader.remaining()));
        }
        for hash in blobs.keys() {
            if !referenced.contains(hash) {
                return Err(AssetPackError::UnusedBlob(*hash));
            }
        }

        Ok(Self {
            entries,
            blobs,
            pack_hash: StateHash::from(computed),
        })
    }

    fn prune_unreferenced_blobs(&mut self) {
        let referenced: BTreeSet<StateHash> =
            self.entries.values().map(|entry| entry.hash).collect();
        self.blobs.retain(|hash, _| referenced.contains(hash));
    }

    fn recompute_pack_hash(&mut self) {
        let body = self.encode_body();
        self.pack_hash = StateHash::from(blake3::hash(&body));
    }

    fn encode_body(&self) -> Vec<u8> {
        let mut out = Vec::new();
        out.extend_from_slice(&ASSET_PACK_MAGIC);
        out.extend_from_slice(&ASSET_PACK_FORMAT_VERSION.to_le_bytes());
        out.extend_from_slice(&ASSET_PACK_FLAGS.to_le_bytes());
        out.extend_from_slice(&(self.blobs.len() as u32).to_le_bytes());
        out.extend_from_slice(&(self.entries.len() as u32).to_le_bytes());
        for (hash, data) in &self.blobs {
            out.extend_from_slice(hash.as_bytes());
            out.extend_from_slice(&(data.len() as u32).to_le_bytes());
            out.extend_from_slice(data);
        }
        for entry in self.entries.values() {
            let path_bytes = entry.path.as_bytes();
            out.extend_from_slice(&(path_bytes.len() as u16).to_le_bytes());
            out.extend_from_slice(path_bytes);
            let kind_bytes = entry.kind.as_deref().unwrap_or("").as_bytes();
            out.extend_from_slice(&(kind_bytes.len() as u16).to_le_bytes());
            out.extend_from_slice(kind_bytes);
            out.extend_from_slice(entry.hash.as_bytes());
            out.extend_from_slice(&entry.size.to_le_bytes());
        }
        out
    }
}

/// Lightweight copyable handle to a loaded asset revision.
///
/// The handle stores the path digest, content hash, and per-path generation. A handle
/// obtained before a hot reload remains valid only while the path still resolves to the
/// same content hash and generation.
#[derive(Copy, Clone, Debug, Eq, PartialEq, Ord, PartialOrd, Hash, Serialize, Deserialize)]
pub struct AssetHandle {
    path_hash: StateHash,
    content_hash: StateHash,
    generation: u64,
}

impl AssetHandle {
    /// Creates a handle from its raw digest and generation parts.
    #[must_use]
    pub const fn from_parts(
        path_hash: StateHash,
        content_hash: StateHash,
        generation: u64,
    ) -> Self {
        Self {
            path_hash,
            content_hash,
            generation,
        }
    }

    /// Creates a handle for `path` with the given content hash and generation.
    #[must_use]
    pub fn for_path(path: &str, content_hash: StateHash, generation: u64) -> Self {
        Self {
            path_hash: Self::path_digest(path),
            content_hash,
            generation,
        }
    }

    /// Computes the deterministic domain-separated digest of an asset path.
    #[must_use]
    pub fn path_digest(path: &str) -> StateHash {
        let mut hasher = blake3::Hasher::new();
        hasher.update(PATH_HASH_DOMAIN);
        hasher.update(path.as_bytes());
        StateHash::from(hasher.finalize())
    }

    /// Returns the digest identifying the asset path.
    #[must_use]
    pub const fn path_hash(&self) -> StateHash {
        self.path_hash
    }

    /// Returns the content hash of the asset revision.
    #[must_use]
    pub const fn content_hash(&self) -> StateHash {
        self.content_hash
    }

    /// Returns the per-path revision generation at which this handle was issued.
    #[must_use]
    pub const fn generation(&self) -> u64 {
        self.generation
    }
}

fn validate_asset_path(path: &str) -> Result<(), AssetPackError> {
    let reject = |reason: &'static str| {
        Err(AssetPackError::InvalidPath {
            path: path.to_string(),
            reason,
        })
    };
    if path.is_empty() {
        return reject("path is empty");
    }
    if path.len() > MAX_ASSET_PATH_LEN {
        return reject("path exceeds maximum length");
    }
    if !is_safe_relative_path(path) {
        return reject("path escapes the asset root");
    }
    if path.contains('\\') {
        return reject("path must use forward slashes");
    }
    if path.ends_with('/') {
        return reject("path must name a file, not a directory");
    }
    for segment in path.split('/') {
        if segment.is_empty() {
            return reject("path contains an empty segment");
        }
        if segment == "." || segment == ".." {
            return reject("path contains a traversal segment");
        }
        if segment.chars().any(char::is_control) {
            return reject("path contains control characters");
        }
    }
    Ok(())
}

fn validate_asset_kind(kind: &str) -> Result<(), AssetPackError> {
    let reject = |reason: &'static str| {
        Err(AssetPackError::InvalidKind {
            kind: kind.to_string(),
            reason,
        })
    };
    if kind.is_empty() {
        return reject("kind is empty");
    }
    if kind.len() > MAX_ASSET_KIND_LEN {
        return reject("kind exceeds maximum length");
    }
    if kind.chars().any(char::is_control) {
        return reject("kind contains control characters");
    }
    Ok(())
}
